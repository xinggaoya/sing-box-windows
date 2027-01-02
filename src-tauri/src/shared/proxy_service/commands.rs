//! 内核控制 API 命令门面。
//!
//! 命令签名与前端既有调用保持不变；按活跃内核分派统一委托给
//! [`super::adapter::KernelAdapter`]，本模块不再包含内核判断。
//! 内核实现见 `kernels/singbox/`（gRPC）与 `kernels/mihomo/`（Clash REST）。

use crate::singbox_api::{
    ClashModeStatus, DeprecatedWarnings, Groups, LogLevel, OutboundList, ServiceStatusSnapshot,
};
use tauri::AppHandle;

use super::adapter::active_adapter;
pub use super::kernels::singbox::begin_api_drain;

/// 获取内核版本号
#[tauri::command]
pub async fn get_kernel_version(app_handle: AppHandle) -> Result<String, String> {
    active_adapter(&app_handle)
        .await?
        .version(&app_handle)
        .await
}

/// 获取所有节点组（一次快照）
#[tauri::command]
pub async fn get_groups(app_handle: AppHandle) -> Result<Groups, String> {
    active_adapter(&app_handle).await?.groups(&app_handle).await
}

/// 切换代理节点
#[tauri::command]
pub async fn select_outbound(
    app_handle: AppHandle,
    group: String,
    proxy: String,
) -> Result<(), String> {
    active_adapter(&app_handle)
        .await?
        .select_outbound(&app_handle, &group, &proxy)
        .await
}

/// 触发整组测速（URLTest）
#[tauri::command]
pub async fn url_test(app_handle: AppHandle, group: String) -> Result<(), String> {
    active_adapter(&app_handle)
        .await?
        .url_test(&app_handle, &group)
        .await
}

/// 单节点延迟测试（仅支持该能力的内核可用，见能力矩阵 `node_delay_test`）
#[tauri::command]
pub async fn proxy_delay(app_handle: AppHandle, proxy: String) -> Result<i32, String> {
    active_adapter(&app_handle)
        .await?
        .proxy_delay(&app_handle, &proxy)
        .await
}

/// 关闭所有连接
#[tauri::command]
pub async fn close_all_connections(app_handle: AppHandle) -> Result<(), String> {
    active_adapter(&app_handle)
        .await?
        .close_all_connections(&app_handle)
        .await
}

/// 关闭单个连接
#[tauri::command]
pub async fn close_connection(app_handle: AppHandle, id: String) -> Result<(), String> {
    active_adapter(&app_handle)
        .await?
        .close_connection(&app_handle, &id)
        .await
}

/// 获取 Clash 模式状态（mode_list + current_mode）
#[tauri::command]
pub async fn get_clash_mode_status(app_handle: AppHandle) -> Result<ClashModeStatus, String> {
    active_adapter(&app_handle)
        .await?
        .clash_mode_status(&app_handle)
        .await
}

/// 运行时切换 Clash 模式
#[tauri::command]
pub async fn set_clash_mode(app_handle: AppHandle, mode: String) -> Result<(), String> {
    active_adapter(&app_handle)
        .await?
        .set_clash_mode(&app_handle, &mode)
        .await
}

/// 设置组展开状态（不支持的内核为空操作，由前端本地持久化）
#[tauri::command]
pub async fn set_group_expand(
    app_handle: AppHandle,
    group: String,
    is_expand: bool,
) -> Result<(), String> {
    active_adapter(&app_handle)
        .await?
        .set_group_expand(&app_handle, &group, is_expand)
        .await
}

/// 获取内核启动时间戳（秒）
#[tauri::command]
pub async fn get_started_at(app_handle: AppHandle) -> Result<i64, String> {
    active_adapter(&app_handle)
        .await?
        .started_at(&app_handle)
        .await
}

/// 获取所有出站快照
#[tauri::command]
pub async fn get_outbounds(app_handle: AppHandle) -> Result<OutboundList, String> {
    active_adapter(&app_handle)
        .await?
        .outbounds(&app_handle)
        .await
}

/// 获取已弃用字段告警
#[tauri::command]
pub async fn get_deprecated_warnings(app_handle: AppHandle) -> Result<DeprecatedWarnings, String> {
    active_adapter(&app_handle)
        .await?
        .deprecated_warnings(&app_handle)
        .await
}

/// 清空内核侧日志缓冲（无服务端缓冲的内核由前端清空）
#[tauri::command]
pub async fn clear_logs(app_handle: AppHandle) -> Result<(), String> {
    active_adapter(&app_handle)
        .await?
        .clear_logs(&app_handle)
        .await
}

/// 获取内核当前默认日志级别
#[tauri::command]
pub async fn get_default_log_level(app_handle: AppHandle) -> Result<LogLevel, String> {
    active_adapter(&app_handle)
        .await?
        .default_log_level(&app_handle)
        .await
}

/// 探测内核服务运行状态
#[tauri::command]
pub async fn probe_service_status(app_handle: AppHandle) -> Result<ServiceStatusSnapshot, String> {
    active_adapter(&app_handle)
        .await?
        .probe_service_status(&app_handle)
        .await
}

/// 兼容占位：gRPC API 时代"API token"概念被 `secret` 取代，恒返回空串
#[tauri::command]
pub fn get_api_token() -> String {
    String::new()
}
