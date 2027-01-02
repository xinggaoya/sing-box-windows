//! 内核控制 API 桥接。
//!
//! 根据当前活跃内核分发：
//! - sing-box：官方 1.14+ gRPC API（`type: "api"`，gRPC-Web / 原生 gRPC）；
//! - mihomo：Clash REST API（`external-controller`）。
//!
//! 两条链路的返回值统一映射为前端既有模型，命令签名保持不变。

use super::mihomo_api;
use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::singbox_api::{ApiClientConfig, ApiClientHandle, Groups};
use std::sync::{Arc, LazyLock};
use tauri::{AppHandle, Emitter};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

/// 停止内核期间的 API 闸门：停止前取得写锁等待在途请求结束，并阻止新请求
/// 在内核退出前建立连接（避免连接先占用 API 端口导致 TIME_WAIT）。
static API_DRAIN_LOCK: LazyLock<Arc<RwLock<()>>> = LazyLock::new(|| Arc::new(RwLock::new(())));

pub(crate) async fn begin_api_drain() -> OwnedRwLockWriteGuard<()> {
    Arc::clone(&API_DRAIN_LOCK).write_owned().await
}

/// 异步获取 sing-box gRPC 客户端句柄。
pub(super) async fn make_handle_async(
    app_handle: AppHandle,
) -> Result<(ApiClientHandle, ApiClientConfig, OwnedRwLockReadGuard<()>), String> {
    let request_guard = Arc::clone(&API_DRAIN_LOCK).read_owned().await;
    let app_config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    let config = ApiClientConfig::localhost(crate::shared::system::proxy_runtime::active_api_port(
        app_config.api_port,
    ));

    #[cfg(desktop)]
    let handle = ApiClientHandle::new(config.clone()).map_err(|e| e.to_string())?;

    #[cfg(not(desktop))]
    let handle = {
        let transport = crate::mobile::commands::native_transport(&app_handle).await?;
        ApiClientHandle::with_transport(config.clone(), transport).map_err(|e| e.to_string())?
    };

    Ok((handle, config, request_guard))
}

/// 获取内核版本号
#[tauri::command]
pub async fn get_kernel_version(app_handle: AppHandle) -> Result<String, String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::version(&app_handle).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_version()
        .await
        .map(|(v, _)| v)
        .map_err(|e| format!("获取内核版本失败: {}", e))
}

/// 获取所有节点组（一次快照）
#[tauri::command]
pub async fn get_groups(app_handle: AppHandle) -> Result<Groups, String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::groups(&app_handle).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_groups_snapshot()
        .await
        .map_err(|e| format!("获取节点组失败: {}", e))
}

/// 切换代理节点
#[tauri::command]
pub async fn select_outbound(
    app_handle: AppHandle,
    group: String,
    proxy: String,
) -> Result<(), String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::select_outbound(&app_handle, &group, &proxy).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .select_outbound(&group, &proxy)
        .await
        .map_err(|e| format!("切换节点失败: {}", e))
}

/// 触发整组测速（URLTest）
#[tauri::command]
pub async fn url_test(app_handle: AppHandle, group: String) -> Result<(), String> {
    if mihomo_api::is_active(&app_handle).await {
        let url = db_get_app_config(app_handle.clone())
            .await
            .map(|config| config.singbox_urltest_url)
            .unwrap_or_else(|_| "http://cp.cloudflare.com/generate_204".to_string());
        return mihomo_api::url_test(&app_handle, &group, &url, 5_000).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .url_test(&group)
        .await
        .map_err(|e| format!("触发测速失败: {}", e))
}

/// 单节点延迟测试（Mihomo `/proxies/{name}/delay`；sing-box gRPC 无对应 RPC）
#[tauri::command]
pub async fn proxy_delay(app_handle: AppHandle, proxy: String) -> Result<i32, String> {
    if mihomo_api::is_active(&app_handle).await {
        let url = db_get_app_config(app_handle.clone())
            .await
            .map(|config| config.singbox_urltest_url)
            .unwrap_or_else(|_| "http://cp.cloudflare.com/generate_204".to_string());
        return mihomo_api::proxy_delay(&app_handle, &proxy, &url, 5_000).await;
    }
    Err("当前 sing-box 内核不支持单节点延迟测试".to_string())
}

/// 关闭所有连接
#[tauri::command]
pub async fn close_all_connections(app_handle: AppHandle) -> Result<(), String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::close_all_connections(&app_handle).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .close_all_connections()
        .await
        .map_err(|e| format!("关闭所有连接失败: {}", e))
}

/// 关闭单个连接
#[tauri::command]
pub async fn close_connection(app_handle: AppHandle, id: String) -> Result<(), String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::close_connection(&app_handle, &id).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .close_connection(&id)
        .await
        .map_err(|e| format!("关闭连接失败: {}", e))
}

/// 获取 Clash 模式状态（mode_list + current_mode）
#[tauri::command]
pub async fn get_clash_mode_status(
    app_handle: AppHandle,
) -> Result<crate::singbox_api::ClashModeStatus, String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::clash_mode_status(&app_handle).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_clash_mode_status()
        .await
        .map_err(|e| format!("获取 Clash 模式失败: {}", e))
}

/// 运行时切换 Clash 模式
#[tauri::command]
pub async fn set_clash_mode(app_handle: AppHandle, mode: String) -> Result<(), String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::set_clash_mode(&app_handle, &mode).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .set_clash_mode(&mode)
        .await
        .map_err(|e| format!("切换 Clash 模式失败: {}", e))
}

/// 设置组展开状态（Mihomo 由前端本地持久化，无需写入内核）
#[tauri::command]
pub async fn set_group_expand(
    app_handle: AppHandle,
    group: String,
    is_expand: bool,
) -> Result<(), String> {
    if mihomo_api::is_active(&app_handle).await {
        let _ = (group, is_expand);
        return Ok(());
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .set_group_expand(&group, is_expand)
        .await
        .map_err(|e| format!("设置组展开状态失败: {}", e))
}

/// 获取内核启动时间戳（秒）
#[tauri::command]
pub async fn get_started_at(app_handle: AppHandle) -> Result<i64, String> {
    if mihomo_api::is_active(&app_handle).await {
        return Ok(mihomo_api::started_at());
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_started_at()
        .await
        .map_err(|e| format!("获取启动时间失败: {}", e))
}

// ============ sing-box 1.14+ 新增 API 桥接 ============

/// 获取所有出站快照
#[tauri::command]
pub async fn get_outbounds(
    app_handle: AppHandle,
) -> Result<crate::singbox_api::OutboundList, String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::outbounds(&app_handle).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_outbounds()
        .await
        .map_err(|e| format!("获取出站列表失败: {}", e))
}

/// 获取已弃用字段告警（GetDeprecatedWarnings）
#[tauri::command]
pub async fn get_deprecated_warnings(
    app_handle: AppHandle,
) -> Result<crate::singbox_api::DeprecatedWarnings, String> {
    if mihomo_api::is_active(&app_handle).await {
        return Ok(mihomo_api::deprecated_warnings());
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_deprecated_warnings()
        .await
        .map_err(|e| format!("获取弃用告警失败: {}", e))
}

/// 清空内核侧日志缓冲（Mihomo 无服务端日志缓冲，由前端清空）
#[tauri::command]
pub async fn clear_logs(app_handle: AppHandle) -> Result<(), String> {
    if mihomo_api::is_active(&app_handle).await {
        let _ = app_handle.emit("log-reset", serde_json::json!({ "defaultLevel": "info" }));
        return Ok(());
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .clear_logs()
        .await
        .map_err(|e| format!("清空内核日志失败: {}", e))
}

/// 获取内核当前默认日志级别（GetDefaultLogLevel）。
#[tauri::command]
pub async fn get_default_log_level(
    app_handle: AppHandle,
) -> Result<crate::singbox_api::LogLevel, String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::default_log_level(&app_handle).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_default_log_level()
        .await
        .map_err(|e| format!("获取默认日志级别失败: {}", e))
}

/// 探测内核服务运行状态
#[tauri::command]
pub async fn probe_service_status(
    app_handle: AppHandle,
) -> Result<crate::singbox_api::ServiceStatusSnapshot, String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_api::service_status(&app_handle).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .probe_service_status()
        .await
        .map_err(|e| format!("探测服务状态失败: {}", e))
}

/// 兼容占位：gRPC API 时代"API token"概念被 `secret` 取代，恒返回空串
#[tauri::command]
pub fn get_api_token() -> String {
    String::new()
}
