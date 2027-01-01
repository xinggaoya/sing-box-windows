//! Mihomo 原生配置存储与运行时叠加。
//!
//! - 订阅侧：Clash/Mihomo 订阅内容直接保存为 `*.mihomo.yaml`（与 sing-box JSON 并列）；
//!   只有订阅源不提供原生 Clash 配置时，才回退到 `mihomo-core::compile_config` 生成一次。
//! - 启动侧：始终从原生订阅 YAML 复制并叠加应用运行时设置（端口、TUN、缺省 DNS、
//!   自定义规则）到 `<work>/mihomo/config.yaml`，订阅原生文件保持不变。

use crate::constants::paths;
use crate::shared::storage::enhanced_storage_service::{db_get_app_config, get_enhanced_storage};
use crate::shared::utils::file_util::backup_existing_config;
use kernel_contract::KernelKind;
use mihomo_core::{NativeRuntimeOptions, PreparedNativeConfig};
use serde_json::Value;
use singbox_core::model::custom_rule::{CustomRule, STORAGE_KEY};
use singbox_core::model::state_model::AppConfig;
use singbox_core::tun_profile::TunProxyOptions;
use std::path::{Path, PathBuf};
use tauri::AppHandle;
use tracing::{info, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeArtifactSource {
    /// 订阅内容本身就是 Clash/Mihomo YAML，直接落盘。
    Subscription,
    /// 订阅源不提供 Clash YAML（如仅 URI / sing-box JSON），回退编译生成。
    ConvertedFallback,
}

/// 由主配置（sing-box JSON）路径推导 Mihomo 原生配置路径：
/// `subscription-x.json` → `subscription-x.mihomo.yaml`。
pub fn mihomo_native_path_for(primary_config_path: &Path) -> PathBuf {
    let stem = primary_config_path
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".to_string());
    primary_config_path
        .parent()
        .map(|parent| parent.join(format!("{}.mihomo.yaml", stem)))
        .unwrap_or_else(|| PathBuf::from(format!("{}.mihomo.yaml", stem)))
}

fn resolve_primary_config_path(active_config_path: Option<&str>) -> PathBuf {
    match active_config_path {
        Some(path) if !path.trim().is_empty() => PathBuf::from(path.trim()),
        _ => paths::get_kernel_config_path_for(KernelKind::SingBox),
    }
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {}", e))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, content).map_err(|e| format!("写入临时配置失败: {}", e))?;
    if let Err(first) = std::fs::rename(&tmp, path) {
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        std::fs::rename(&tmp, path)
            .map_err(|second| format!("替换配置失败: {} (首次: {})", second, first))?;
    }
    Ok(())
}

/// 写入订阅对应的 Mihomo 原生 YAML。
///
/// `native_source` 为订阅返回的 Clash/Mihomo 原文（可选）；若不是原生 Clash 配置则
/// 回退到由生成的 sing-box 配置编译一次，确保任何订阅都能在 Mihomo 下运行。
pub async fn write_native_subscription_config(
    primary_path: &Path,
    native_source: Option<&str>,
    singbox_config: &Value,
    app_config: &AppConfig,
) -> Result<NativeArtifactSource, String> {
    let native_path = mihomo_native_path_for(primary_path);
    if let Some(source) = native_source {
        if mihomo_core::is_native_subscription_yaml(source) {
            mihomo_core::parse_yaml(source)?;
            let _ = backup_existing_config(&native_path);
            let content = format!("{}\n", source.trim_start_matches('\u{feff}').trim());
            write_atomic(&native_path, &content)?;
            info!(
                "Mihomo 原生订阅配置已保存（直接使用 Clash YAML，无转换）: {}",
                native_path.display()
            );
            return Ok(NativeArtifactSource::Subscription);
        }
    }

    let compiled = mihomo_core::compile_config(singbox_config, app_config)?;
    let _ = backup_existing_config(&native_path);
    write_atomic(&native_path, &compiled.yaml)?;
    warn!(
        "订阅源未提供原生 Clash YAML，已回退编译 Mihomo 配置: {} 个节点 / {} 个分组",
        compiled.proxy_count, compiled.group_count
    );
    Ok(NativeArtifactSource::ConvertedFallback)
}

fn tun_options_from_app_config(app_config: &AppConfig) -> TunProxyOptions {
    TunProxyOptions {
        ipv4_address: app_config.tun_ipv4.clone(),
        ipv6_address: app_config.tun_ipv6.clone(),
        mtu: app_config.tun_mtu,
        auto_route: app_config.tun_auto_route,
        strict_route: app_config.tun_strict_route,
        stack: app_config.tun_stack.clone(),
        enable_ipv6: app_config.tun_enable_ipv6,
        route_exclude_address: app_config.tun_route_exclude_address.clone(),
        interface_name: None,
        dns_mode: app_config.tun_dns_mode.clone(),
    }
}

async fn ensure_native_source(app_config: &AppConfig) -> Result<(PathBuf, PathBuf), String> {
    let primary_path = resolve_primary_config_path(app_config.active_config_path.as_deref());
    let native_path = mihomo_native_path_for(&primary_path);
    if native_path.exists() {
        return Ok((primary_path, native_path));
    }
    if primary_path.exists() {
        let content = std::fs::read_to_string(&primary_path)
            .map_err(|e| format!("读取活动配置失败: {}", e))?;
        let singbox: Value =
            serde_json::from_str(&content).map_err(|e| format!("解析活动配置失败: {}", e))?;
        let compiled = mihomo_core::compile_config(&singbox, app_config)?;
        let _ = backup_existing_config(&native_path);
        write_atomic(&native_path, &compiled.yaml)?;
        warn!(
            "旧订阅没有 Mihomo 原生配置，已按 sing-box 配置生成一次兼容副本: {}",
            native_path.display()
        );
        return Ok((primary_path, native_path));
    }
    Err(format!(
        "活动配置文件不存在，无法准备 Mihomo 配置: {}",
        primary_path.display()
    ))
}

async fn load_custom_rules(app_handle: &AppHandle) -> Vec<CustomRule> {
    let Ok(storage) = get_enhanced_storage(app_handle).await else {
        return Vec::new();
    };
    storage
        .load_generic_config::<Vec<CustomRule>>(STORAGE_KEY)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
async fn prepare_with_config(
    app_handle: &AppHandle,
    app_config: AppConfig,
    proxy_port: u16,
    api_port: u16,
    allow_lan: bool,
    prefer_ipv6: bool,
    tun_enabled: bool,
    tun_options: &TunProxyOptions,
) -> Result<PreparedNativeConfig, String> {
    let (_, native_path) = ensure_native_source(&app_config).await?;
    let source_yaml = std::fs::read_to_string(&native_path)
        .map_err(|e| format!("读取 Mihomo 原生配置失败: {}", e))?;
    let custom_rules = load_custom_rules(app_handle).await;
    let runtime = NativeRuntimeOptions::new(
        proxy_port,
        api_port,
        allow_lan,
        prefer_ipv6,
        app_config.clash_mode.as_str(),
        tun_enabled,
        tun_options,
    );
    let prepared = mihomo_core::prepare_native_runtime_config(
        &source_yaml,
        &app_config,
        &runtime,
        &custom_rules,
    )?;

    let runtime_path = paths::get_kernel_config_path_for(KernelKind::Mihomo);
    write_atomic(&runtime_path, &prepared.yaml)?;
    for warning in &prepared.warnings {
        warn!("[mihomo-native] {}", warning);
    }
    info!(
        "Mihomo 运行时配置已生成: 源={} 规则={} 条（自定义 {} 条，{}，{}） -> {}",
        native_path.display(),
        prepared.rule_count,
        prepared.injected_custom_rules,
        if prepared.generated_groups {
            "补齐默认分组"
        } else {
            "沿用订阅分组"
        },
        if prepared.generated_rules {
            "补齐默认规则"
        } else {
            "沿用订阅规则"
        },
        runtime_path.display()
    );
    Ok(prepared)
}

/// 启动 Mihomo 前按本次解析出的运行态生成 `<work>/mihomo/config.yaml`。
#[allow(clippy::too_many_arguments)]
pub async fn prepare_mihomo_runtime_config(
    app_handle: &AppHandle,
    proxy_port: u16,
    api_port: u16,
    allow_lan: bool,
    prefer_ipv6: bool,
    tun_enabled: bool,
    tun_options: &TunProxyOptions,
) -> Result<PreparedNativeConfig, String> {
    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    prepare_with_config(
        app_handle,
        app_config,
        proxy_port,
        api_port,
        allow_lan,
        prefer_ipv6,
        tun_enabled,
        tun_options,
    )
    .await
}

/// 校验/预览路径：按已保存的 AppConfig 生成运行时配置（不改变运行态）。
pub async fn prepare_mihomo_runtime_preview(
    app_handle: &AppHandle,
) -> Result<PreparedNativeConfig, String> {
    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    let tun = tun_options_from_app_config(&app_config);
    let proxy_port = app_config.proxy_port;
    let api_port = app_config.api_port;
    let allow_lan = app_config.allow_lan_access;
    let prefer_ipv6 = app_config.prefer_ipv6;
    let tun_enabled = app_config.tun_enabled;
    prepare_with_config(
        app_handle,
        app_config,
        proxy_port,
        api_port,
        allow_lan,
        prefer_ipv6,
        tun_enabled,
        &tun,
    )
    .await
}

/// 订阅回滚时同步恢复 Mihomo 原生 YAML 备份；没有备份则删除，等待下次按 JSON 兼容生成。
pub fn rollback_native_subscription_config(primary_path: &Path) {
    let native_path = mihomo_native_path_for(primary_path);
    let backup = native_path.with_extension("bak");
    if backup.exists() {
        if let Err(e) = std::fs::copy(&backup, &native_path) {
            warn!("恢复 Mihomo 原生配置备份失败: {}", e);
        }
    } else if native_path.exists() {
        let _ = std::fs::remove_file(&native_path);
    }
}

/// 删除订阅时一并清理同源 Mihomo 原生配置与备份。
pub fn remove_native_subscription_config(primary_path: &Path) {
    let native_path = mihomo_native_path_for(primary_path);
    let _ = std::fs::remove_file(&native_path);
    let _ = std::fs::remove_file(native_path.with_extension("bak"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_native_path_beside_primary_json() {
        assert_eq!(
            mihomo_native_path_for(Path::new("C:/work/subscription-1.json")),
            PathBuf::from("C:/work/subscription-1.mihomo.yaml")
        );
        assert_eq!(
            mihomo_native_path_for(Path::new("C:/work/config.json")),
            PathBuf::from("C:/work/config.mihomo.yaml")
        );
    }
}
