//! gRPC API 桥接（sing-box 1.14+ 官方 `type: api`）
//!
//! 把 20 余条前端命令映射到 sing-box 官方 gRPC 方法。所有命令都需要先拿到
//! [`ApiClientHandle`]（按 db 中的 `api_port` 组装），因此统一经 [`make_handle_async`]。

use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::singbox_api::{ApiClientConfig, ApiClientHandle, Groups};
use std::sync::{Arc, LazyLock};
use tauri::AppHandle;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

/// 停止内核期间的 API 闸门：停止前取得写锁等待在途请求结束，并阻止新请求
/// 在内核退出前建立 gRPC 连接（否则内核先关闭连接会在 API 端口留下 TIME_WAIT，
/// 导致关闭 TUN 后新内核无法立即绑定同一端口）。
static API_DRAIN_LOCK: LazyLock<Arc<RwLock<()>>> = LazyLock::new(|| Arc::new(RwLock::new(())));

pub(crate) async fn begin_api_drain() -> OwnedRwLockWriteGuard<()> {
    Arc::clone(&API_DRAIN_LOCK).write_owned().await
}

/// 异步获取 gRPC 客户端句柄。
///
/// ## 两端的差别只有「怎么建连」
///
/// - 桌面端：外置内核的 TCP 端口 + **gRPC-Web**（`ApiClientHandle::new`）；
/// - 移动端：进程内 libbox 的 `command.sock` unix socket + **原生 gRPC**
///   （`ApiClientHandle::with_transport` + `GrpcNativeTransport`）。
///
/// 方法名、protobuf 编解码、响应类型与订阅循环在两端**完全共用**——
/// 这正是把传输层做成 trait 的收益。
pub(super) async fn make_handle_async(
    app_handle: AppHandle,
) -> Result<(ApiClientHandle, ApiClientConfig, OwnedRwLockReadGuard<()>), String> {
    // 读守卫跟随返回值：调用方的 gRPC 请求结束前一直持有，停止内核时写锁会等待它们完成。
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
        // 移动端：进程内 libbox 的命令通道（unix socket）+ 原生 gRPC。
        // 具体怎么拿到通道由 `mobile::commands` 按平台分派，
        // 这一层不需要知道当前是安卓还是 iOS。
        let transport = crate::mobile::commands::native_transport(&app_handle).await?;
        ApiClientHandle::with_transport(config.clone(), transport).map_err(|e| e.to_string())?
    };

    Ok((handle, config, request_guard))
}

/// 获取 sing-box 内核版本号
#[tauri::command]
pub async fn get_kernel_version(app_handle: AppHandle) -> Result<String, String> {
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
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .select_outbound(&group, &proxy)
        .await
        .map_err(|e| format!("切换节点失败: {}", e))
}

/// 触发整组测速（URLTest）
/// sing-box 1.14 的 URLTest 是 server-streaming,unary 触发后不等结果。
/// 测速过程通过 URLTestProgress stream 推送,完成后 SubscribeGroups 也会推一帧新 Groups
/// (由 groups relay 监听并 emit 给前端)。
#[tauri::command]
pub async fn url_test(app_handle: AppHandle, group: String) -> Result<(), String> {
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .url_test(&group)
        .await
        .map_err(|e| format!("触发测速失败: {}", e))
}

/// 关闭所有连接
#[tauri::command]
pub async fn close_all_connections(app_handle: AppHandle) -> Result<(), String> {
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .close_all_connections()
        .await
        .map_err(|e| format!("关闭所有连接失败: {}", e))
}

/// 关闭单个连接
#[tauri::command]
pub async fn close_connection(app_handle: AppHandle, id: String) -> Result<(), String> {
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
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_clash_mode_status()
        .await
        .map_err(|e| format!("获取 Clash 模式失败: {}", e))
}

/// 运行时切换 Clash 模式
#[tauri::command]
pub async fn set_clash_mode(app_handle: AppHandle, mode: String) -> Result<(), String> {
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .set_clash_mode(&mode)
        .await
        .map_err(|e| format!("切换 Clash 模式失败: {}", e))
}

/// 设置组展开状态（持久化到内核）
#[tauri::command]
pub async fn set_group_expand(
    app_handle: AppHandle,
    group: String,
    is_expand: bool,
) -> Result<(), String> {
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .set_group_expand(&group, is_expand)
        .await
        .map_err(|e| format!("设置组展开状态失败: {}", e))
}

/// 获取内核启动时间戳（秒）
#[tauri::command]
pub async fn get_started_at(app_handle: AppHandle) -> Result<i64, String> {
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_started_at()
        .await
        .map_err(|e| format!("获取启动时间失败: {}", e))
}

// ============ sing-box 1.14+ 新增 gRPC API 桥接 ============

/// 获取所有出站快照（SubscribeOutbounds 首帧）
/// 数据源用于恢复代理提供者 / 全量出站列表 UI 与按延迟排序
///
/// ⚠️ 上游 `daemon.StartedService` **没有** `GetServices` unary 方法，
/// 服务状态只能从 `SubscribeTailscaleStatus` / `SubscribeUSBIPServerStatus` /
/// `SubscribeOpenConnectStatus` / `SubscribeOpenVPNStatus` 四条 server-streaming 读，
/// 由事件中继聚合成 `services-data` 事件推给前端（见 `kernel_service/event.rs`）。
/// 因此这里**不再提供** `get_services` 命令——保留一个必然失败或恒空的接口
/// 只会让 UI 展示假数据。
///
/// 数据源（每条流推的是该类型的全量快照）：
/// - `TailscaleStatusUpdate{ endpoints }` → `TailscaleEndpointStatus`
/// - `USBIPServerStatusUpdate{ servers }` → `USBIPServerStatus`
/// - `OpenConnectStatusUpdate{ endpoints }` → `OpenConnectEndpointStatus`
/// - `OpenVPNStatusUpdate{ endpoints }` → `OpenVPNEndpointStatus`
#[tauri::command]
pub async fn get_outbounds(
    app_handle: AppHandle,
) -> Result<crate::singbox_api::OutboundList, String> {
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_outbounds()
        .await
        .map_err(|e| format!("获取出站列表失败: {}", e))
}

/// 获取已弃用字段告警（GetDeprecatedWarnings）
/// 内核启动后调用，提示配置中将在 1.16 被移除的字段（主要是用户手改的自定义配置）
#[tauri::command]
pub async fn get_deprecated_warnings(
    app_handle: AppHandle,
) -> Result<crate::singbox_api::DeprecatedWarnings, String> {
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_deprecated_warnings()
        .await
        .map_err(|e| format!("获取弃用告警失败: {}", e))
}

/// 清空内核侧日志缓冲（ClearLogs）。
///
/// 内核会通过 `SubscribeLog` 推送 `reset=true` 帧，前端随之清空本地列表。
#[tauri::command]
pub async fn clear_logs(app_handle: AppHandle) -> Result<(), String> {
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
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .get_default_log_level()
        .await
        .map_err(|e| format!("获取默认日志级别失败: {}", e))
}

/// 探测 sing-box 服务运行状态（SubscribeServiceStatus 首帧）
/// 这是 1.14 替代 `experimental.clash_api` HTTP `/version` 的官方方式，
/// 返回 { status, errorMessage }，status 取值 idle/starting/started/stopping/fatal。
#[tauri::command]
pub async fn probe_service_status(
    app_handle: AppHandle,
) -> Result<crate::singbox_api::ServiceStatusSnapshot, String> {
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
