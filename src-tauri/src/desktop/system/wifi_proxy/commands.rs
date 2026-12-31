//! Windows Wi-Fi 自动切换代理 Tauri 命令。

use super::monitor::{
    evaluate_and_apply, load_wifi_proxy_config, persist_wifi_proxy_config,
    query_current_wifi_status,
};
use singbox_core::model::wifi_proxy::{WifiProxyConfig, WifiStatus};
use tauri::AppHandle;

/// 获取当前保存的 Wi-Fi 自动切换代理配置。
#[tauri::command]
pub async fn get_wifi_proxy_config(app_handle: AppHandle) -> Result<WifiProxyConfig, String> {
    load_wifi_proxy_config(&app_handle).await
}

/// 保存 Wi-Fi 自动切换代理配置；启用时立即按当前 Wi-Fi 执行一次求值与切换，
/// 并返回最新 Wi-Fi 状态快照。
#[tauri::command]
pub async fn save_wifi_proxy_config(
    app_handle: AppHandle,
    config: WifiProxyConfig,
) -> Result<WifiStatus, String> {
    let saved = persist_wifi_proxy_config(&app_handle, config).await?;
    if saved.enabled {
        Ok(evaluate_and_apply(&app_handle, true, true, "config-saved").await)
    } else {
        Ok(query_current_wifi_status().await)
    }
}

/// 探测当前 Windows Wi-Fi 状态与已保存 Wi-Fi 列表。
#[tauri::command]
pub async fn get_wifi_status() -> Result<WifiStatus, String> {
    Ok(query_current_wifi_status().await)
}

/// 立即按当前 Wi-Fi 重新评估并执行代理切换规则。
#[tauri::command]
pub async fn apply_wifi_proxy_policy(app_handle: AppHandle) -> Result<WifiStatus, String> {
    Ok(evaluate_and_apply(&app_handle, true, true, "manual-apply").await)
}
