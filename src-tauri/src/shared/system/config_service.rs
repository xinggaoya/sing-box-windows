use crate::constants::paths;
use crate::shared::proxy_service::custom_rule_crud::reapply_custom_rules_to;
use crate::shared::system::gen_paths::default_gen_paths;
use serde_json::json;
use serde_json::Map;
use serde_json::Value;
use singbox_core::config::common::{
    ensure_kernel_log_output, PRIVATE_IP_CIDRS, RS_GEOIP_PRIVATE, RS_GEOSITE_PRIVATE, TAG_DIRECT,
};
use singbox_core::config::config_generator;
use singbox_core::model::state_model::AppConfig;
use singbox_core::platform::{Platform, PlatformProfile};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{error, info, warn};

fn backup_corrupted_config(path: &Path) {
    if !path.exists() {
        return;
    }

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_else(|_| std::time::Duration::from_secs(0))
        .as_secs();
    let backup_path = path.with_extension(format!("bak-{}", timestamp));

    if let Err(e) = fs::rename(path, &backup_path) {
        warn!("备份损坏的配置失败: {}", e);
    } else {
        info!("已备份损坏的配置到 {:?}", backup_path);
    }
}

use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config, db_save_app_config_internal,
};
use tauri::AppHandle;

fn sanitize_file_name(raw: &str, default_name: &str) -> String {
    let mut sanitized: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();

    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        sanitized = default_name.to_string();
    }

    sanitized
}

fn normalize_active_config_local_path(raw_path: Option<&str>) -> (PathBuf, bool) {
    let root = paths::get_config_dir();
    let default_path = root.join("config.json");
    let configs_dir = root.join("configs");

    let Some(raw) = raw_path else {
        return (default_path, false);
    };

    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() {
        if candidate.starts_with(&root) {
            return (candidate, false);
        }

        let file_name = candidate
            .file_name()
            .map(|v| v.to_string_lossy().to_string())
            .unwrap_or_else(|| "config.json".to_string());
        let safe_name = sanitize_file_name(&file_name, "config.json");
        if safe_name.eq_ignore_ascii_case("config.json") {
            return (default_path, true);
        }
        return (configs_dir.join(safe_name), true);
    }

    let local_candidate = root.join(&candidate);
    if local_candidate.starts_with(&root) {
        return (local_candidate, true);
    }

    let file_name = candidate
        .file_name()
        .map(|v| v.to_string_lossy().to_string())
        .unwrap_or_else(|| "config.json".to_string());
    let safe_name = sanitize_file_name(&file_name, "config.json");
    if safe_name.eq_ignore_ascii_case("config.json") {
        (default_path, true)
    } else {
        (configs_dir.join(safe_name), true)
    }
}

/// 当前运行平台的配置 profile。
///
/// 平台差异只在这里**一处**落地：移动端不写 `services: [api]`
/// （安卓上 127.0.0.1 是跨应用共享的 loopback，写一个无鉴权的 gRPC 控制端口
/// 等于把内核的切出站 / 改配置能力开放给设备上任意应用）。
///
/// 桌面端返回 [`PlatformProfile::desktop`]，配置输出与整合前**逐字节相同**。
pub fn platform_profile() -> PlatformProfile {
    platform_profile_for(current_platform())
}

/// 按平台取配置 profile。
///
/// 拆出这个纯函数是为了让「移动端不写 api service」这条契约
/// 能在桌面 CI 上被测试到（桌面 CI 编译不出 Android target）。
pub fn platform_profile_for(platform: Platform) -> PlatformProfile {
    match platform {
        Platform::Android => PlatformProfile::mobile(Platform::Android),
        Platform::Ios => PlatformProfile::mobile(Platform::Ios),
        Platform::Desktop => PlatformProfile::desktop(),
    }
}

/// 当前编译目标的平台。
fn current_platform() -> Platform {
    #[cfg(target_os = "android")]
    {
        Platform::Android
    }
    #[cfg(target_os = "ios")]
    {
        Platform::Ios
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        Platform::Desktop
    }
}

fn write_default_config(path: &Path, app_config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {}", e))?;
        }
    }

    // 不再依赖打包资源中的 template.json：这里直接生成一份通用配置骨架。
    let config = config_generator::generate_base_config_with_profile(
        app_config,
        &default_gen_paths(),
        &platform_profile(),
    );
    let content =
        serde_json::to_string_pretty(&config).map_err(|e| format!("序列化默认配置失败: {}", e))?;
    fs::write(path, content).map_err(|e| format!("写入默认配置失败: {}", e))?;
    Ok(())
}

/// 尝试从同路径的 `.bak` 备份恢复配置（订阅配置写入时会维护该备份）。
/// 返回 `Ok(true)` 表示已成功恢复并可继续使用该配置文件。
fn try_restore_from_bak(path: &Path) -> Result<bool, String> {
    let backup = path.with_extension("bak");
    if !backup.exists() {
        return Ok(false);
    }

    let content = fs::read_to_string(&backup).map_err(|e| format!("读取备份配置失败: {}", e))?;
    if serde_json::from_str::<Value>(&content).is_err() {
        warn!("发现备份配置也不是有效 JSON，跳过恢复: {:?}", backup);
        return Ok(false);
    }

    fs::copy(&backup, path).map_err(|e| format!("从备份恢复配置失败: {}", e))?;
    info!("已从备份恢复配置: {:?} -> {:?}", backup, path);
    Ok(true)
}

async fn persist_active_config_path_if_missing(
    app_handle: &AppHandle,
    path: &Path,
) -> Result<(), String> {
    let mut app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;

    if app_config.active_config_path.is_none() {
        app_config.active_config_path = Some(path.to_string_lossy().to_string());
        db_save_app_config_internal(app_config, app_handle)
            .await
            .map_err(|e| format!("保存应用配置失败: {}", e))?;
    }

    Ok(())
}

/// 配置被恢复/重建之后补一次自定义规则注入。
///
/// 为什么要补：`.bak` 快照与默认模板都是"订阅写盘前"的内容，里面没有自定义规则；
/// 不补的话内核会带着"没有规则"的配置启动，而数据库里规则仍是启用状态 ——
/// 用户以为规则还在，实际早已失效。
///
/// 注入失败只 warn：配置本身已经恢复成功，不能因为规则注入失败而把启动流程带崩。
async fn reapply_custom_rules_after_write(app_handle: &AppHandle, config_path: &Path) {
    if let Err(e) = reapply_custom_rules_to(app_handle, config_path).await {
        warn!("恢复配置后重新注入自定义规则失败: {}", e);
    }
}

/// 移动端：清除活动配置里可能残留的 `type: "api"` service 条目。
///
/// 移动端生成的配置本来就不写 api service，但**历史配置**可能带着它：
///
/// - 桌面端写的配置被迁移过来；
/// - 早期移动端版本写的；
/// - 用户导入的第三方配置里就带着。
///
/// 安卓上 `127.0.0.1` 是全设备共享的 loopback，留着就等于开着一个
/// **无鉴权**的内核控制端口——设备上任意应用都能连上去切出站、断连接、改模式。
///
/// 桌面端直接跳过（行为零变化）。
async fn normalize_mobile_config(path: &Path, app_config: &AppConfig) -> Result<(), String> {
    if platform_profile().writes_api_service() {
        return Ok(());
    }
    let Ok(content) = fs::read_to_string(path) else {
        return Ok(());
    };
    let Ok(mut config) = serde_json::from_str::<Value>(&content) else {
        return Ok(());
    };

    // 1) 清掉残留的 gRPC-Web 控制端口（安卓上 127.0.0.1 跨应用共享）。
    let had_services = config.get("services").is_some();
    singbox_core::config::settings_patch::remove_api_service_entry(&mut config);

    // 2) 确保有 TUN inbound。
    //
    // 升级场景：修复前生成/导入的配置里没有 tun（移动端 UI 又不给开），
    // 直接启动会「显示已连接但流量不走代理」。这里按当前配置补一条。
    let intent = singbox_core::config::config_intent::ConfigIntent::from_app_config(app_config)
        .with_platform(&platform_profile());
    let tun_added = singbox_core::config::settings_patch::ensure_tun_inbound(&mut config, &intent);
    // 已有 TUN 的协议栈也要修正：历史移动端配置 / 第三方配置可能写着
    // `system` / `mixed`，它们在 Android 上 TCP 全部超时（只有 UDP/QUIC 可用）。
    let stack_fixed =
        singbox_core::config::settings_patch::force_tun_stack(&mut config, &intent.tun.stack);

    if !had_services && !tun_added && !stack_fixed {
        return Ok(());
    }
    let updated =
        serde_json::to_string_pretty(&config).map_err(|e| format!("序列化配置失败: {}", e))?;
    if updated == content {
        return Ok(());
    }
    fs::write(path, updated).map_err(|e| format!("写入配置失败: {}", e))?;
    tracing::info!(
        "已归一化移动端配置（清除 api service: {} / 补齐 tun inbound: {} / 修正 TUN 协议栈: {}）",
        had_services,
        tun_added,
        stack_fixed
    );
    Ok(())
}

pub async fn ensure_singbox_config(app_handle: &AppHandle) -> Result<(), String> {
    // 从数据库获取配置路径
    let mut app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;

    let (config_path, path_rewritten) =
        normalize_active_config_local_path(app_config.active_config_path.as_deref());
    if path_rewritten {
        let rewritten = config_path.to_string_lossy().to_string();
        warn!(
            "检测到跨机器或非托管配置路径，已重定位 active_config_path 到本机目录: {:?} -> {}",
            app_config.active_config_path, rewritten
        );
        app_config.active_config_path = Some(rewritten.clone());
        db_save_app_config_internal(app_config.clone(), app_handle)
            .await
            .map_err(|e| format!("保存重定位后的 active_config_path 失败: {}", e))?;
    }

    if !config_path.exists() {
        info!("sing-box 配置文件不存在，尝试从备份恢复: {:?}", config_path);
        if try_restore_from_bak(&config_path)? {
            normalize_mobile_config(&config_path, &app_config).await?;
            reapply_custom_rules_after_write(app_handle, &config_path).await;
            return Ok(());
        }

        // 关键修复：
        // 以前这里会直接把 active_config_path 重置为默认 `config.json`，导致“订阅选择”被悄悄改变，
        // 从而出现“内核运行配置与前端选中订阅不一致”的现象。
        // 现在优先在原路径恢复/写入默认模板，不主动切换 active_config_path（除非原本就没有设置）。
        info!("未找到可用备份，写入默认模板到: {:?}", config_path);
        write_default_config(&config_path, &app_config)?;
        persist_active_config_path_if_missing(app_handle, &config_path).await?;
        reapply_custom_rules_after_write(app_handle, &config_path).await;
        info!("已恢复 sing-box 配置（保持 active_config_path 不变）");
        return Ok(());
    }

    match fs::read_to_string(&config_path) {
        Ok(content) => {
            if serde_json::from_str::<Value>(&content).is_ok() {
                // 配置已存在且合法 → 不重新生成，但移动端要清掉残留的 api service
                normalize_mobile_config(&config_path, &app_config).await?;
                Ok(())
            } else {
                warn!("检测到 sing-box 配置损坏，正在恢复默认模板");
                backup_corrupted_config(&config_path);

                // 优先从 `.bak` 恢复（订阅配置文件通常会有可回滚的备份）
                if try_restore_from_bak(&config_path)? {
                    normalize_mobile_config(&config_path, &app_config).await?;
                    reapply_custom_rules_after_write(app_handle, &config_path).await;
                    return Ok(());
                }

                warn!("未找到可用备份，写入默认模板到: {:?}", config_path);
                write_default_config(&config_path, &app_config)?;
                persist_active_config_path_if_missing(app_handle, &config_path).await?;
                reapply_custom_rules_after_write(app_handle, &config_path).await;
                info!("已恢复 sing-box 配置（保持 active_config_path 不变）");
                Ok(())
            }
        }
        Err(e) => {
            warn!("读取 sing-box 配置失败: {}，尝试恢复默认模板", e);
            backup_corrupted_config(&config_path);
            if try_restore_from_bak(&config_path)? {
                normalize_mobile_config(&config_path, &app_config).await?;
                reapply_custom_rules_after_write(app_handle, &config_path).await;
                return Ok(());
            }

            warn!("未找到可用备份，写入默认模板到: {:?}", config_path);
            write_default_config(&config_path, &app_config)?;
            persist_active_config_path_if_missing(app_handle, &config_path).await?;
            reapply_custom_rules_after_write(app_handle, &config_path).await;
            info!("已恢复 sing-box 配置（保持 active_config_path 不变）");
            Ok(())
        }
    }
}

// 更新sing-box配置文件中的端口设置
// 更新sing-box配置文件中的端口设置
async fn update_singbox_config_ports(
    app_handle: &AppHandle,
    proxy_port: u16,
    api_port: u16,
) -> Result<(), Box<dyn Error>> {
    // 从数据库获取配置路径
    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;

    let config_path = if let Some(path_str) = app_config.active_config_path {
        std::path::PathBuf::from(path_str)
    } else {
        paths::get_config_dir().join("config.json")
    };

    // 检查配置文件是否存在
    if !config_path.exists() {
        info!("sing-box配置文件不存在，跳过更新");
        return Ok(());
    }

    info!(
        "正在更新sing-box配置文件中的端口设置: 代理端口={}, API端口={}",
        proxy_port, api_port
    );

    // 读取现有的配置文件
    let config_content = match fs::read_to_string(&config_path) {
        Ok(content) => content,
        Err(e) => {
            error!("读取sing-box配置失败: {}", e);
            return Err(Box::new(e));
        }
    };

    // 解析为JSON
    let mut config: Value = match serde_json::from_str(&config_content) {
        Ok(json) => json,
        Err(e) => {
            error!("解析sing-box配置JSON失败: {}", e);
            return Err(Box::new(e));
        }
    };

    // 修改API端口和代理端口
    if let Some(config_obj) = config.as_object_mut() {
        sanitize_geoip_private_rule_sets(config_obj);
        ensure_kernel_log_output(config_obj, Some(&paths::get_kernel_work_dir()));

        // 更新 sing-box 1.14+ 官方 gRPC API 服务（type=api）的监听端口。
        // 兼容两种结构：顶层 services 数组或实验性 experimental.api 兜底。
        if let Some(services) = config_obj
            .get_mut("services")
            .and_then(|v| v.as_array_mut())
        {
            for service in services.iter_mut() {
                if service.get("type").and_then(|t| t.as_str()) == Some("api") {
                    service
                        .as_object_mut()
                        .map(|obj| obj.insert("listen_port".to_string(), json!(api_port)));
                }
            }
        }

        // 修改入站端口（如果有inbounds）
        if let Some(inbounds) = config_obj.get_mut("inbounds") {
            if let Some(inbounds_array) = inbounds.as_array_mut() {
                for inbound in inbounds_array {
                    if let Some(inbound_obj) = inbound.as_object_mut() {
                        if inbound_obj.get("tag").and_then(|t| t.as_str()) == Some("mixed-in") {
                            inbound_obj.insert("listen_port".to_string(), json!(proxy_port));
                        }
                    }
                }
            }
        }
    }

    // 保存修改后的配置
    match fs::write(&config_path, serde_json::to_string_pretty(&config)?) {
        Ok(_) => {
            info!("已更新sing-box配置文件中的端口设置");
            // 端口改写整份重写了活动配置文件 → 补一次自定义规则注入。
            // 注入失败只 warn：端口更新本身已经成功，不能因此失败。
            if let Err(e) = reapply_custom_rules_to(app_handle, &config_path).await {
                warn!("重新注入自定义规则失败（不影响端口更新）: {}", e);
            }
            Ok(())
        }
        Err(e) => {
            error!("保存sing-box配置失败: {}", e);
            Err(Box::new(e))
        }
    }
}

// 更新sing-box配置文件中的端口设置（供外部调用）
// 更新sing-box配置文件中的端口设置（供外部调用）
#[tauri::command]
pub async fn update_singbox_ports(
    app_handle: AppHandle,
    proxy_port: u16,
    api_port: u16,
) -> Result<bool, String> {
    // 验证端口范围
    if proxy_port < 1024 || api_port < 1024 {
        return Err("端口号必须在1024-65535之间".to_string());
    }

    // 验证端口不冲突
    if proxy_port == api_port {
        return Err("代理端口和API端口不能相同".to_string());
    }

    // 更新sing-box配置文件中的端口设置
    match update_singbox_config_ports(&app_handle, proxy_port, api_port).await {
        Ok(_) => Ok(true),
        Err(e) => Err(format!("更新sing-box配置端口失败: {}", e)),
    }
}

fn sanitize_geoip_private_rule_sets(config_obj: &mut Map<String, Value>) {
    if let Some(route_obj) = config_obj.get_mut("route").and_then(|v| v.as_object_mut()) {
        if let Some(rule_sets) = route_obj.get_mut("rule_set").and_then(|v| v.as_array_mut()) {
            rule_sets.retain(|rs| rs.get("tag").and_then(|v| v.as_str()) != Some(RS_GEOIP_PRIVATE));
        }

        if let Some(rules) = route_obj.get_mut("rules").and_then(|v| v.as_array_mut()) {
            for rule in rules.iter_mut() {
                if let Some(rule_obj) = rule.as_object_mut() {
                    if let Some(rule_set) = rule_obj.get_mut("rule_set") {
                        match rule_set {
                            Value::String(tag) if tag == RS_GEOIP_PRIVATE => {
                                *rule_set = Value::String(RS_GEOSITE_PRIVATE.to_string());
                            }
                            Value::Array(arr) => {
                                let original_len = arr.len();
                                arr.retain(|v| v.as_str() != Some(RS_GEOIP_PRIVATE));
                                // 如果数组被清空，后续会在 retain 中移除此规则
                                if arr.is_empty() && original_len > 0 {
                                    rule_obj.remove("rule_set");
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            // 移除被清空 rule_set 的规则，避免生成无效条目
            rules.retain(|rule| {
                if let Some(obj) = rule.as_object() {
                    if let Some(Value::Array(arr)) = obj.get("rule_set") {
                        return !arr.is_empty();
                    }
                }
                true
            });

            ensure_private_ip_rule(rules);
        }
    }
}

fn ensure_private_ip_rule(rules: &mut Vec<Value>) {
    let has_private_rule = rules.iter().any(|rule| {
        rule.get("ip_cidr")
            .and_then(|v| v.as_array())
            .is_some_and(|cidrs| {
                // 只要已有规则包含了所有私网段，就视为已存在
                PRIVATE_IP_CIDRS
                    .iter()
                    .all(|cidr| cidrs.iter().any(|v| v.as_str() == Some(*cidr)))
            })
    });

    if !has_private_rule {
        rules.push(json!({
            "ip_cidr": PRIVATE_IP_CIDRS,
            "outbound": TAG_DIRECT
        }));
    }
}

#[cfg(test)]
#[path = "config_service.tests.rs"]
mod tests;

#[cfg(test)]
mod platform_profile_tests {
    use super::*;
    use singbox_core::config::config_intent::ConfigIntent;

    #[test]
    fn mobile_profile_does_not_write_api_service() {
        // 安卓上 127.0.0.1 是跨应用共享的 loopback，
        // 写一个无鉴权的 gRPC 控制端口等于把内核控制能力开放给设备上任意应用。
        for platform in [Platform::Android, Platform::Ios] {
            let profile = platform_profile_for(platform);
            assert!(
                !profile.writes_api_service(),
                "移动端 profile 不应写 api service"
            );

            // 补丁路径同样不能写
            let intent =
                ConfigIntent::from_app_config(&AppConfig::default()).with_platform(&profile);
            assert!(
                !intent.write_api_service,
                "移动端 intent 不应写 api service"
            );
        }
    }

    #[test]
    fn desktop_profile_writes_api_service() {
        let profile = platform_profile_for(Platform::Desktop);
        assert!(profile.writes_api_service());

        let intent = ConfigIntent::from_app_config(&AppConfig::default()).with_platform(&profile);
        assert!(intent.write_api_service, "桌面端必须保留 api service");
    }
}
