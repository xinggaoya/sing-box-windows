//! 代理运行态与入站配置写入（桌面与安卓共用）。
//!
//! ## 职责边界
//!
//! 「把代理模式翻译成 sing-box inbound 配置并落盘」是**平台无关**的——
//! 桌面端写到活动配置文件，安卓端走 libbox 的同一套配置语义。
//! 而「把代理开关应用到操作系统」（Windows 系统代理 / macOS 网络设置）
//! 是**桌面专属**，由 [`crate::shared::system::os_proxy::OsProxyController`] 注入。
//!
//! 这条边界很重要：「写配置」是启动前的行为，「问运行中的内核」是启动后的行为，
//! 混在一起时很容易在重启路径上写出半新半旧的配置。

use crate::constants::{config, messages, network_config, paths};
use crate::shared::proxy_service::custom_rule_crud::reapply_custom_rules;
use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::shared::system::config_service;
use crate::shared::utils::config_util::ConfigUtil;
use singbox_core::model::entity::config_model;
use singbox_core::model::state_model::DEFAULT_BYPASS_LIST;
use singbox_core::tun_profile::{TunProfile, TunProxyOptions};
use std::fs;
use std::net::TcpListener;
use std::sync::atomic::{AtomicU16, Ordering};
use tauri::AppHandle;
use tracing::{info, warn};

/// 当前实际运行的 API 端口（0 表示未选择/已停止）。
/// 配置里的 `api_port` 保持用户设置不变；若该端口刚被上一内核留在 TIME_WAIT，
/// 启动时会临时选一个空闲端口，等原端口恢复后自动回到用户配置端口。
static ACTIVE_API_PORT: AtomicU16 = AtomicU16::new(0);

pub fn active_api_port(configured: u16) -> u16 {
    let active = ACTIVE_API_PORT.load(Ordering::SeqCst);
    if active == 0 {
        configured
    } else {
        active
    }
}

pub fn set_active_api_port(port: u16) {
    ACTIVE_API_PORT.store(port, Ordering::SeqCst);
}

/// 返回本次启动可用的 API 端口：优先使用用户配置端口；若不可绑定（常见于上一内核
/// 退出后本机回环连接的 TIME_WAIT），自动分配一个空闲回环端口作为本次运行端口。
pub fn resolve_available_api_port(configured: u16, proxy_port: u16) -> u16 {
    if TcpListener::bind(("127.0.0.1", configured)).is_ok() {
        return configured;
    }
    for _ in 0..16 {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) {
            if let Ok(addr) = listener.local_addr() {
                let port = addr.port();
                if port != proxy_port && port != configured {
                    info!(
                        "API 端口 {} 暂不可用（可能处于 TIME_WAIT），本次改用临时空闲端口 {}",
                        configured, port
                    );
                    return port;
                }
            }
        }
    }
    configured
}

/// 代理运行态：决定生成哪一套 inbound。
#[derive(Debug, Clone)]
pub struct ProxyRuntimeState {
    /// 代理入站端口
    pub proxy_port: u16,
    /// 是否允许局域网访问
    pub allow_lan_access: bool,
    /// 是否启用系统代理
    pub system_proxy_enabled: bool,
    /// 是否启用 TUN
    pub tun_enabled: bool,
    /// 系统代理绕过列表
    pub system_proxy_bypass: String,
    /// TUN 选项
    pub tun_options: TunProxyOptions,
}

impl ProxyRuntimeState {
    /// 运行态对应的代理模式标识。
    pub fn derived_mode(&self) -> String {
        if self.tun_enabled {
            "tun".to_string()
        } else if self.system_proxy_enabled {
            "system".to_string()
        } else {
            "manual".to_string()
        }
    }

    /// 归一化后的系统代理绕过列表（空值回落到默认列表）。
    pub fn normalized_bypass(&self) -> String {
        let bypass = self.system_proxy_bypass.trim();
        if bypass.is_empty() {
            DEFAULT_BYPASS_LIST.to_string()
        } else {
            bypass.to_string()
        }
    }
}

/// 监听地址：允许局域网访问时监听所有网卡，否则只监听本机。
fn resolve_proxy_listen_address(state: &ProxyRuntimeState) -> &'static str {
    if state.allow_lan_access {
        network_config::DEFAULT_LISTEN_ADDRESS
    } else {
        network_config::DEFAULT_CLASH_API_ADDRESS
    }
}

/// 按运行态生成 inbound 配置（TUN / 混合 / 普通 HTTP 三选一）。
pub fn build_inbounds_for_state(state: &ProxyRuntimeState) -> Vec<config_model::Inbound> {
    if state.tun_enabled {
        let mut inbounds =
            TunProfile::from_options(&state.tun_options, None).to_inbounds(state.proxy_port);
        if let Some(mixed) = inbounds.get_mut(0) {
            mixed.listen = Some(resolve_proxy_listen_address(state).to_string());
            mixed.set_system_proxy = None;
        }
        return inbounds;
    }

    vec![config_model::Inbound {
        r#type: config::DEFAULT_INBOUND_TYPE.to_string(),
        tag: config::DEFAULT_INBOUND_TAG.to_string(),
        listen: Some(resolve_proxy_listen_address(state).to_string()),
        interface_name: None,
        listen_port: Some(state.proxy_port),
        address: None,
        auto_route: None,
        strict_route: None,
        stack: None,
        mtu: None,
        route_address: None,
        route_exclude_address: None,
        set_system_proxy: None,
        dns_mode: None,
    }]
}

/// 把运行态对应的 inbound 写进活动配置文件。
pub async fn write_inbounds_to_config(
    app_handle: &AppHandle,
    state: &ProxyRuntimeState,
) -> Result<(), String> {
    config_service::ensure_singbox_config(app_handle)
        .await
        .map_err(|e| format!("准备配置失败: {}", e))?;

    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;

    let config_path = if let Some(path_str) = app_config.active_config_path {
        std::path::PathBuf::from(path_str)
    } else {
        paths::get_config_dir().join("config.json")
    };

    let config_path_str = config_path
        .to_str()
        .ok_or_else(|| "配置文件路径包含无效字符".to_string())?;

    let mut json_util = ConfigUtil::new(config_path_str)
        .map_err(|e| format!("{}: {}", messages::ERR_CONFIG_READ_FAILED, e))?;

    let inbounds = build_inbounds_for_state(state);
    json_util.update_key(
        vec!["inbounds"],
        serde_json::to_value(inbounds).map_err(|e| format!("序列化配置失败: {}", e))?,
    );
    json_util
        .save_to_file()
        .map_err(|e| format!("{}: {}", messages::ERR_CONFIG_READ_FAILED, e))?;

    // 入站改写会整份重写活动配置文件 → 补一次自定义规则注入。
    // 注入失败只 warn：端口/入口变更本身是成功的，不能因为规则注入失败而失败。
    if let Err(e) = reapply_custom_rules(app_handle).await {
        warn!("重新应用自定义规则失败（不影响入站写入）: {}", e);
    }

    Ok(())
}

/// 改写活动配置里的 DNS 解析策略（IP 版本偏好）。
pub async fn update_dns_strategy(app_handle: &AppHandle, prefer_ipv6: bool) -> Result<(), String> {
    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    let config_path = if let Some(path_str) = app_config.active_config_path {
        std::path::PathBuf::from(path_str)
    } else {
        paths::get_config_dir().join("config.json")
    };

    let content =
        fs::read_to_string(&config_path).map_err(|e| format!("读取配置文件失败: {}", e))?;
    let mut config: serde_json::Value =
        serde_json::from_str(&content).map_err(|e| format!("解析配置文件失败: {}", e))?;

    let strategy_value = if prefer_ipv6 {
        "prefer_ipv6"
    } else {
        "ipv4_only"
    };

    // sing-box 1.12+ 已废弃顶层 `dns.strategy` 与 per-server `strategy`
    // （settings_patch 会把旧字段删掉）。IP 版本偏好现在只存在两处：
    //   1. dns.servers[].domain_resolver 对象内的 strategy
    //   2. route.default_domain_resolver 对象内的 strategy
    // 这里同步更新已存在的这两类对象；不凭空创建 default_domain_resolver
    // （缺 server 字段可能过不了内核校验——本应用生成的配置都带完整对象）。
    let mut updated = 0;
    if let Some(servers) = config
        .get_mut("dns")
        .and_then(|dns| dns.get_mut("servers"))
        .and_then(|s| s.as_array_mut())
    {
        for server in servers.iter_mut() {
            let Some(server_obj) = server.as_object_mut() else {
                continue;
            };
            // 清理历史版本写入的废弃 per-server strategy
            server_obj.remove("strategy");
            if let Some(dr) = server_obj.get_mut("domain_resolver") {
                if let Some(dr_obj) = dr.as_object_mut() {
                    dr_obj.insert(
                        "strategy".to_string(),
                        serde_json::Value::String(strategy_value.to_string()),
                    );
                    updated += 1;
                }
            }
        }
    }
    if let Some(dns_obj) = config.get_mut("dns").and_then(|dns| dns.as_object_mut()) {
        dns_obj.remove("strategy");
    }
    if let Some(ddr) = config
        .get_mut("route")
        .and_then(|route| route.get_mut("default_domain_resolver"))
        .and_then(|ddr| ddr.as_object_mut())
    {
        ddr.insert(
            "strategy".to_string(),
            serde_json::Value::String(strategy_value.to_string()),
        );
        updated += 1;
    }
    if updated == 0 {
        warn!(
            "配置中不存在 domain_resolver 对象，IP 版本偏好仅在下次配置再生时生效（persisted prefer_ipv6={})",
            prefer_ipv6
        );
    }

    let serialized =
        serde_json::to_string_pretty(&config).map_err(|e| format!("序列化配置失败: {}", e))?;
    fs::write(&config_path, serialized).map_err(|e| format!("保存配置文件失败: {}", e))?;

    // 同上：DNS 策略改写整份重写了活动配置文件 → 补一次自定义规则注入。
    if let Err(e) = reapply_custom_rules(app_handle).await {
        warn!("重新应用自定义规则失败（不影响 DNS 策略切换）: {}", e);
    }
    Ok(())
}

/// 切换 IP 版本偏好（IPv6 优先 / 仅 IPv4）。
///
/// 实现完全跨平台（只改活动配置文件里的 DNS 策略），因此放在共享层，
/// 桌面端与移动端共用同一个命令。
#[tauri::command]
pub async fn toggle_ip_version(app_handle: AppHandle, prefer_ipv6: bool) -> Result<(), String> {
    tracing::info!(
        "开始切换IP版本模式: {}",
        if prefer_ipv6 { "IPv6优先" } else { "仅IPv4" }
    );
    update_dns_strategy(&app_handle, prefer_ipv6).await?;
    tracing::info!(
        "✅ IP版本模式已成功切换为: {}",
        if prefer_ipv6 { "IPv6优先" } else { "仅IPv4" }
    );
    Ok(())
}
