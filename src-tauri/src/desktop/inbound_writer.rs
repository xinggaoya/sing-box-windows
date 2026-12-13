//! 入站写入与 OS 代理控制（桌面专属）
//!
//! 桌面端在共享层的 [`crate::shared::system::proxy_runtime`] 之上补两件事：
//!
//! 1. **系统代理开关**：Windows 写注册表 / WinHTTP，macOS 写网络设置；
//! 2. **Tauri 命令入口**：`set_system_proxy` / `set_manual_proxy` / `set_tun_proxy`。
//!
//! 「怎么生成 inbound、怎么写配置文件」在共享层——安卓端同样要用。

use crate::constants::network_config;
use crate::desktop::utils::proxy_util::{disable_system_proxy, enable_system_proxy};
use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::shared::system::os_proxy::OsProxyController;
use crate::shared::system::proxy_runtime::{
    update_dns_strategy, write_inbounds_to_config, ProxyRuntimeState,
};
use singbox_core::model::state_model::DEFAULT_BYPASS_LIST;
use singbox_core::tun_profile::TunProxyOptions;
use tauri::AppHandle;
use tracing::{info, warn};

/// 桌面端系统代理控制器：直接改操作系统设置。
#[derive(Debug, Default, Clone, Copy)]
pub struct DesktopOsProxyController;

impl OsProxyController for DesktopOsProxyController {
    fn apply(&self, state: &ProxyRuntimeState) {
        if state.system_proxy_enabled {
            let normalized_bypass = state.normalized_bypass();
            match enable_system_proxy(
                network_config::DEFAULT_CLASH_API_ADDRESS,
                state.proxy_port,
                Some(normalized_bypass.as_str()),
            ) {
                Ok(()) => info!(
                    "系统代理已启用，端口 {}，绕过列表: {}",
                    state.proxy_port, normalized_bypass
                ),
                Err(e) => warn!("设置系统代理失败: {}", e),
            }
        } else if let Err(err) = disable_system_proxy() {
            warn!("关闭系统代理失败: {}", err);
        }
    }
}

async fn load_allow_lan_access(app_handle: &AppHandle) -> bool {
    db_get_app_config(app_handle.clone())
        .await
        .map(|config| config.allow_lan_access)
        .unwrap_or(false)
}

/// 写 inbound 配置并应用系统代理（桌面端组合动作）。
pub async fn apply_proxy_runtime_state(
    app_handle: &AppHandle,
    state: &ProxyRuntimeState,
    os_proxy: &dyn OsProxyController,
) -> Result<(), String> {
    write_inbounds_to_config(app_handle, state).await?;
    os_proxy.apply(state);
    Ok(())
}

#[tauri::command]
pub async fn set_system_proxy(
    app_handle: AppHandle,
    port: u16,
    system_proxy_bypass: Option<String>,
) -> Result<(), String> {
    let allow_lan_access = load_allow_lan_access(&app_handle).await;
    let runtime_state = ProxyRuntimeState {
        proxy_port: port,
        allow_lan_access,
        system_proxy_enabled: true,
        tun_enabled: false,
        system_proxy_bypass: system_proxy_bypass.unwrap_or_else(|| DEFAULT_BYPASS_LIST.to_string()),
        tun_options: TunProxyOptions::default(),
    };
    apply_proxy_runtime_state(&app_handle, &runtime_state, &DesktopOsProxyController).await
}

#[tauri::command]
pub async fn set_manual_proxy(app_handle: AppHandle, port: u16) -> Result<(), String> {
    let allow_lan_access = load_allow_lan_access(&app_handle).await;
    let runtime_state = ProxyRuntimeState {
        proxy_port: port,
        allow_lan_access,
        system_proxy_enabled: false,
        tun_enabled: false,
        system_proxy_bypass: DEFAULT_BYPASS_LIST.to_string(),
        tun_options: TunProxyOptions::default(),
    };
    apply_proxy_runtime_state(&app_handle, &runtime_state, &DesktopOsProxyController).await
}

#[tauri::command]
pub async fn set_tun_proxy(
    app_handle: AppHandle,
    port: u16,
    tun_options: Option<TunProxyOptions>,
) -> Result<(), String> {
    let allow_lan_access = load_allow_lan_access(&app_handle).await;
    let runtime_state = ProxyRuntimeState {
        proxy_port: port,
        allow_lan_access,
        system_proxy_enabled: false,
        tun_enabled: true,
        system_proxy_bypass: DEFAULT_BYPASS_LIST.to_string(),
        tun_options: tun_options.unwrap_or_default(),
    };
    apply_proxy_runtime_state(&app_handle, &runtime_state, &DesktopOsProxyController).await
}

#[tauri::command]
pub async fn toggle_ip_version(app_handle: AppHandle, prefer_ipv6: bool) -> Result<(), String> {
    info!(
        "开始切换IP版本模式: {}",
        if prefer_ipv6 { "IPv6优先" } else { "仅IPv4" }
    );
    update_dns_strategy(&app_handle, prefer_ipv6).await?;
    info!(
        "✅ IP版本模式已成功切换为: {}",
        if prefer_ipv6 { "IPv6优先" } else { "仅IPv4" }
    );
    Ok(())
}
