//! 内核状态查询与网络质量测试。
//!
//! 存活判定统一走 `kernel_runtime::health`（端口 > 托管句柄 > 平台扫描），
//! 不在本模块自行判断「进程是否在跑」。API 就绪探测与网络质量测试
//! 按活跃内核委托给 [`super::adapter`]（sing-box 走 gRPC，Mihomo 走 REST / 代理解析）。

use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::singbox_api::{NetworkQualityResult, NetworkQualityTestRequest, StunTestResult};
use kernel_contract::{capabilities_for, KernelKind};
use std::time::Duration;
use tauri::AppHandle;

use super::adapter::{active_adapter, adapter_for};

/// 网络质量测试（unary：TCP RTT + 上下行带宽 + 延迟）
#[tauri::command]
pub async fn network_quality_test(
    app_handle: AppHandle,
    request: Option<NetworkQualityTestRequest>,
) -> Result<NetworkQualityResult, String> {
    let request = request.unwrap_or_default();
    active_adapter(&app_handle)
        .await?
        .network_quality_test(&app_handle, request)
        .await
}

/// STUN / NAT 类型探测（sing-box 原生；不支持的内核返回明确错误）
#[tauri::command]
pub async fn stun_test(
    app_handle: AppHandle,
    server: Option<String>,
    outbound_tag: Option<String>,
) -> Result<StunTestResult, String> {
    active_adapter(&app_handle)
        .await?
        .stun_test(&app_handle, server, outbound_tag)
        .await
}

/// 获取内核完整状态。
#[tauri::command]
pub async fn kernel_get_status_enhanced_v2(
    app_handle: AppHandle,
) -> Result<serde_json::Value, String> {
    use crate::shared::system::kernel_health as health;
    use crate::shared::system::kernel_state::KERNEL_STATE;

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

    // 3) API 版本探测：按活跃内核委托给适配器
    let (api_ready, kernel_state_str, error_msg, version, api_version) = if process_running {
        match adapter_for(active_kernel) {
            Ok(adapter) => {
                let probe =
                    tokio::time::timeout(Duration::from_secs(2), adapter.probe_api(&app_handle))
                        .await;
                match probe {
                    Ok(Ok(probe)) => (
                        true,
                        "running".to_string(),
                        None,
                        Some(probe.version),
                        probe.api_version,
                    ),
                    Ok(Err(e)) => (false, "starting".to_string(), Some(e), None, None),
                    Err(_) => (
                        false,
                        "starting".to_string(),
                        Some(format!("{} 探测超时(2s)", adapter.probe_label())),
                        None,
                        None,
                    ),
                }
            }
            Err(e) => (false, "starting".to_string(), Some(e), None, None),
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
