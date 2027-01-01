//! 内核状态查询与网络质量测试
//!
//! 存活判定统一走 `kernel_service::health`（端口 > 托管句柄 > 平台扫描），
//! 不在本模块自行判断「进程是否在跑」。API 就绪探测按当前活跃内核分发：
//! sing-box 走 gRPC `GetVersion`，Mihomo 走 REST `/version`。

use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::singbox_api::NetworkQualityTestRequest;
use kernel_contract::{capabilities_for, KernelKind};
use tauri::AppHandle;

use super::grpc_bridge::make_handle_async;
use super::mihomo_api;

/// 网络质量测试（unary：TCP RTT + 上下行带宽 + 延迟）
#[tauri::command]
pub async fn network_quality_test(
    app_handle: AppHandle,
    request: Option<NetworkQualityTestRequest>,
) -> Result<crate::singbox_api::NetworkQualityResult, String> {
    if mihomo_api::is_active(&app_handle).await {
        return Err("当前 Mihomo 内核不支持网络质量测试".to_string());
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    let request = request.unwrap_or_default();
    handle
        .network_quality_test_with_options(&request)
        .await
        .map_err(|e| format!("网络质量测试失败: {}", e))
}

/// STUN / NAT 类型探测（`StartSTUNTest` server-streaming 取最终帧）。
#[tauri::command]
pub async fn stun_test(
    app_handle: AppHandle,
    server: Option<String>,
    outbound_tag: Option<String>,
) -> Result<crate::singbox_api::StunTestResult, String> {
    if mihomo_api::is_active(&app_handle).await {
        return Err("当前 Mihomo 内核不支持 STUN 测试".to_string());
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    handle
        .stun_test(
            server.as_deref().unwrap_or_default(),
            outbound_tag.as_deref().unwrap_or_default(),
        )
        .await
        .map_err(|e| format!("STUN 测试失败: {}", e))
}

/// 获取内核完整状态。
#[tauri::command]
pub async fn kernel_get_status_enhanced_v2(
    app_handle: AppHandle,
) -> Result<serde_json::Value, String> {
    use crate::shared::system::kernel_health as health;
    use crate::shared::system::kernel_state::KERNEL_STATE;
    use std::time::Duration;

    // 1) 从 db 读端口、活跃内核与已缓存版本
    let (api_port, proxy_port, recorded_kernel_version, active_kernel) =
        match db_get_app_config(app_handle.clone()).await {
            Ok(c) => {
                let kind = KernelKind::parse(&c.active_kernel);
                (
                    crate::shared::system::proxy_runtime::active_api_port(c.api_port),
                    c.proxy_port,
                    c.installed_kernel_version.filter(|v| !v.is_empty()),
                    kind,
                )
            }
            Err(e) => {
                tracing::warn!("status_v2: db_get_app_config failed: {}", e);
                return Ok(serde_json::json!({
                    "process_running": false, "api_ready": false, "websocket_ready": false,
                    "kernel_state": "stopped",
                    "error": format!("获取 app config 失败: {}", e),
                }));
            }
        };

    // 2) 统一健康探测（端口 > 托管句柄 > 平台扫描）
    let health = match crate::shared::system::kernel_runtime::kernel_runtime(&app_handle) {
        Ok(runtime) => runtime.health(&app_handle).await,
        Err(e) => {
            tracing::warn!("status_v2: 取内核运行时失败: {}", e);
            None
        }
    }
    .unwrap_or(health::KernelHealth {
        process_running: false,
        api_ready: false,
        proxy_port_open: false,
        source: health::HealthSource::None,
    });

    let process_running = health.is_running();
    let api_port_open = health.api_ready;
    let proxy_port_open = health.proxy_port_open;

    // 3) API 版本探测：按内核类型分派
    let (api_ready, kernel_state_str, error_msg, version, api_version) = if process_running {
        match active_kernel {
            KernelKind::Mihomo => {
                let probe =
                    tokio::time::timeout(Duration::from_secs(2), mihomo_api::version(&app_handle))
                        .await;
                match probe {
                    Ok(Ok(v)) => (true, "running".to_string(), None, Some(v), None),
                    Ok(Err(e)) => (
                        false,
                        "starting".to_string(),
                        Some(format!("Mihomo API 探测失败: {}", e)),
                        None,
                        None,
                    ),
                    Err(_) => (
                        false,
                        "starting".to_string(),
                        Some("Mihomo API 探测超时(2s)".to_string()),
                        None,
                        None,
                    ),
                }
            }
            KernelKind::SingBox => {
                let handle = match make_handle_async(app_handle.clone()).await {
                    Err(e) => {
                        tracing::warn!("status_v2: make_handle_async failed: {}", e);
                        return Ok(serde_json::json!({
                            "process_running": true,
                            "api_ready": false,
                            "websocket_ready": false,
                            "kernel_state": "starting",
                            "error": format!("创建 gRPC 句柄失败: {}", e),
                        }));
                    }
                    Ok(v) => v.0,
                };
                let probe =
                    tokio::time::timeout(Duration::from_secs(2), handle.get_version()).await;
                match probe {
                    Ok(Ok((v, api))) => {
                        if !crate::singbox_api::is_supported_api_version(api) {
                            tracing::warn!(
                                "内核 gRPC API 版本 {} 低于最低支持版本 {}，部分功能不可用",
                                api,
                                crate::singbox_api::MIN_API_VERSION
                            );
                        } else if api > crate::singbox_api::LATEST_VERIFIED_API_VERSION {
                            tracing::warn!(
                                "内核 gRPC API 版本 {} 高于已核对版本 {}，可能存在尚未适配的变更",
                                api,
                                crate::singbox_api::LATEST_VERIFIED_API_VERSION
                            );
                        }
                        (true, "running".to_string(), None, Some(v), Some(api))
                    }
                    Ok(Err(e)) => (
                        false,
                        "starting".to_string(),
                        Some(format!("gRPC 探测失败: {}", e)),
                        None,
                        None,
                    ),
                    Err(_) => (
                        false,
                        "starting".to_string(),
                        Some("gRPC 探测超时(2s)".to_string()),
                        None,
                        None,
                    ),
                }
            }
        }
    } else {
        (false, "stopped".to_string(), None, None, None)
    };

    tracing::info!(
        "[STATUS_V2] kernel={} api_port={} open={} | proxy_port={} open={} | process_running={} | source={}",
        active_kernel.as_str(),
        api_port,
        api_port_open,
        proxy_port,
        proxy_port_open,
        process_running,
        health.source.as_str()
    );

    // 4) 同步 readiness
    let mut readiness = KERNEL_STATE.get_readiness();
    readiness.process_alive = process_running;
    readiness.api_ready = api_ready;

    // 5) 安装态（文件层）与启动失败诊断
    let installation =
        crate::shared::system::kernel_installation::probe_installation_light_with_for(
            active_kernel,
            recorded_kernel_version,
        );

    Ok(serde_json::json!({
        "process_running": process_running,
        "api_ready": api_ready,
        "websocket_ready": api_ready,
        "version": version,
        "api_version": api_version,
        "api_supported": api_version.map(crate::singbox_api::is_supported_api_version),
        "active_kernel": active_kernel.as_str(),
        "capabilities": capabilities_for(active_kernel),
        "installed": installation.state.is_installed(),
        "installed_version": installation.version,
        "install_state": installation.state,
        "startup_diagnosis": KERNEL_STATE.get_startup_diagnosis(),
        "error": error_msg,
        "kernel_state": kernel_state_str,
        "readiness": {
            "process_alive": readiness.process_alive,
            "api_ready": readiness.api_ready,
            "relay_ready": readiness.relay_ready,
        }
    }))
}
