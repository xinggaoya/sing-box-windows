//! sing-box 控制面 gRPC 客户端构造与 API 闸门。

use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::singbox_api::{ApiClientConfig, ApiClientHandle};
use std::sync::{Arc, LazyLock};
use tauri::AppHandle;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

/// 停止内核期间的 API 闸门：停止前取得写锁等待在途请求结束，并阻止新请求
/// 在内核退出前建立连接（避免连接先占用 API 端口导致 TIME_WAIT）。
static API_DRAIN_LOCK: LazyLock<Arc<RwLock<()>>> = LazyLock::new(|| Arc::new(RwLock::new(())));

pub async fn begin_api_drain() -> OwnedRwLockWriteGuard<()> {
    Arc::clone(&API_DRAIN_LOCK).write_owned().await
}

/// 异步获取 sing-box gRPC 客户端句柄。
///
/// 桌面端走 gRPC-Web（TCP 端口），移动端走原生 gRPC（`command.sock`）——
/// 传输差异由 `mobile::commands::native_transport` 注入，本函数两端共用。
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
