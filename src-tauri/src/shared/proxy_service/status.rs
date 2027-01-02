//! 内核状态查询与网络质量测试
//!
//! 存活判定统一走 `kernel_service::health`（端口 > 托管句柄 > 平台扫描），
//! 不在本模块自行判断「进程是否在跑」。API 就绪探测按当前活跃内核分发：
//! sing-box 走 gRPC `GetVersion`，Mihomo 走 REST `/version`。

use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::singbox_api::{NetworkQualityResult, NetworkQualityTestRequest};
use kernel_contract::{capabilities_for, KernelKind};
use std::time::{Duration, Instant};
use tauri::AppHandle;

use super::grpc_bridge::make_handle_async;
use super::mihomo_api;

/// 网络质量测试（unary：TCP RTT + 上下行带宽 + 延迟）
#[tauri::command]
pub async fn network_quality_test(
    app_handle: AppHandle,
    request: Option<NetworkQualityTestRequest>,
) -> Result<NetworkQualityResult, String> {
    if mihomo_api::is_active(&app_handle).await {
        return mihomo_network_quality_test(app_handle, request.unwrap_or_default()).await;
    }
    let (handle, _, _request_guard) = make_handle_async(app_handle).await?;
    let request = request.unwrap_or_default();
    handle
        .network_quality_test_with_options(&request)
        .await
        .map_err(|e| format!("网络质量测试失败: {}", e))
}

const DOWNLOAD_TEST_URL: &str = "https://www.gstatic.com/webp/gallery/1.jpg";
const UPLOAD_TEST_URL: &str = "https://www.google.com/generate_204";
const UPLOAD_TEST_BYTES: usize = 256 * 1024;
const UPLOAD_ITERATIONS: usize = 4;
const DOWNLOAD_MAX_ITERATIONS: usize = 64;
const DOWNLOAD_REQUEST_TIMEOUT_SECS: u64 = 5;

/// Mihomo 的网络质量测试回退。
///
/// Mihomo 没有 sing-box 的 `StartNetworkQualityTest`，这里通过本地 mixed 入站
/// 做一次代理带宽测量：循环下载 Google 静态图片、向 Google 204 端点上传数据，
/// 记录首字节延迟与吞吐。选小文件循环而不是单个大文件，是为了在慢速/不稳定
/// 链路上也能拿到“已传输字节 / 已用时间”的部分结果。
/// `outboundTag` / `http3` / `serial` 暂不参与测量，结果按当前默认路由给出；
/// 精度字段填 0，表示不是内核原生测量。
async fn mihomo_network_quality_test(
    app_handle: AppHandle,
    request: NetworkQualityTestRequest,
) -> Result<NetworkQualityResult, String> {
    let config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("获取应用配置失败: {}", e))?;
    let proxy_url = format!("http://127.0.0.1:{}", config.proxy_port);
    let max_runtime = if request.max_runtime_seconds > 0 {
        (request.max_runtime_seconds as u64).clamp(5, 30)
    } else {
        10
    };
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(&proxy_url).map_err(|e| format!("构建测速代理失败: {}", e))?)
        // 客户端超时留出余量；真正的测量窗口由下面的 deadline 控制，
        // 这样慢速链路也能拿到“已传输字节 / 已用时间”的部分结果。
        .timeout(Duration::from_secs(max_runtime + 5))
        .connect_timeout(Duration::from_secs(5))
        .user_agent("sing-box-windows/network-quality")
        .build()
        .map_err(|e| format!("构建测速客户端失败: {}", e))?;

    let tcp_rtt_ms = measure_mihomo_rtt(&app_handle, &client).await;
    let (download_speed_bps, download_latency_ms) = measure_download(&client, max_runtime).await?;
    let (upload_speed_bps, upload_latency_ms) = measure_upload(&client, max_runtime).await?;

    Ok(NetworkQualityResult {
        tcp_rtt_ms,
        download_speed_bps,
        download_latency_ms,
        upload_speed_bps,
        upload_latency_ms,
        download_capacity_accuracy: 0,
        upload_capacity_accuracy: 0,
        download_latency_accuracy: 0,
        upload_latency_accuracy: 0,
    })
}

/// 优先用当前选中节点的 `/proxies/{name}/delay` 作为 TCP RTT；
/// 取不到具体节点时退化为一次代理 HTTP 请求的首包时间。
async fn measure_mihomo_rtt(app_handle: &AppHandle, client: &reqwest::Client) -> i32 {
    if let Ok(groups) = mihomo_api::groups(app_handle).await {
        let mut selected = groups
            .group
            .iter()
            .find(|group| group.selectable)
            .map(|group| group.selected.clone());
        let mut node = None;
        for _ in 0..4 {
            let Some(name) = selected.clone() else {
                break;
            };
            if let Some(group) = groups.group.iter().find(|group| group.tag == name) {
                selected = Some(group.selected.clone());
            } else {
                node = Some(name);
                break;
            }
        }
        if let Some(node) = node {
            let url = db_get_app_config(app_handle.clone())
                .await
                .map(|config| config.singbox_urltest_url)
                .unwrap_or_else(|_| "http://cp.cloudflare.com/generate_204".to_string());
            if let Ok(delay) = mihomo_api::proxy_delay(app_handle, &node, &url, 5_000).await {
                if delay > 0 {
                    return delay;
                }
            }
        }
    }

    let start = Instant::now();
    if client
        .get("https://www.gstatic.com/generate_204")
        .send()
        .await
        .is_ok()
    {
        return start.elapsed().as_millis().min(i32::MAX as u128) as i32;
    }
    0
}

async fn measure_download(
    client: &reqwest::Client,
    max_runtime: u64,
) -> Result<(i64, i32), String> {
    let start = Instant::now();
    let deadline = start + Duration::from_secs(max_runtime);
    let mut total_bytes: u64 = 0;
    let mut first_byte = 0i32;
    let mut last_error: Option<String> = None;

    for iteration in 0..DOWNLOAD_MAX_ITERATIONS {
        if Instant::now() >= deadline {
            break;
        }
        let request_start = Instant::now();
        match tokio::time::timeout(
            Duration::from_secs(DOWNLOAD_REQUEST_TIMEOUT_SECS),
            client.get(DOWNLOAD_TEST_URL).send(),
        )
        .await
        {
            Ok(Ok(response)) => {
                if let Err(error) = response.error_for_status_ref() {
                    last_error = Some(format!("下载测速失败: {}", error));
                    continue;
                }
                if iteration == 0 {
                    first_byte = request_start.elapsed().as_millis().min(i32::MAX as u128) as i32;
                }
                match tokio::time::timeout(
                    Duration::from_secs(DOWNLOAD_REQUEST_TIMEOUT_SECS),
                    response.bytes(),
                )
                .await
                {
                    Ok(Ok(bytes)) => total_bytes += bytes.len() as u64,
                    Ok(Err(error)) => last_error = Some(format!("读取测速数据失败: {}", error)),
                    Err(_) => last_error = Some("读取测速数据超时".to_string()),
                }
            }
            Ok(Err(error)) => last_error = Some(format!("下载测速失败: {}", error)),
            Err(_) => last_error = Some("下载测速请求超时".to_string()),
        }
    }

    if total_bytes == 0 {
        return Err(last_error.unwrap_or_else(|| "下载测速未收到数据".to_string()));
    }
    let elapsed = start.elapsed().as_secs_f64().max(0.001);
    Ok(((total_bytes as f64 * 8.0 / elapsed) as i64, first_byte))
}

async fn measure_upload(client: &reqwest::Client, _max_runtime: u64) -> Result<(i64, i32), String> {
    let body = vec![0u8; UPLOAD_TEST_BYTES];
    let mut total_bytes: u64 = 0;
    let mut total_elapsed_ms: u128 = 0;
    let mut first_byte = 0i32;
    let mut last_error: Option<String> = None;

    // 单次 256KB 上传在 Google 204 端点上稳定返回；重复 4 次降低瞬时抖动。
    for iteration in 0..UPLOAD_ITERATIONS {
        let start = Instant::now();
        let request = client
            .post(UPLOAD_TEST_URL)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(body.clone());
        match request.send().await {
            Ok(response) => {
                if let Err(error) = response.error_for_status_ref() {
                    last_error = Some(format!("上传测速失败: {}", error));
                    continue;
                }
                let elapsed = start.elapsed().as_millis().min(i32::MAX as u128) as i32;
                if iteration == 0 {
                    first_byte = elapsed;
                }
                total_elapsed_ms += start.elapsed().as_millis();
                total_bytes += UPLOAD_TEST_BYTES as u64;
            }
            Err(error) => {
                last_error = Some(format!("上传测速失败: {}", error));
            }
        }
    }

    if total_bytes == 0 {
        return Err(last_error.unwrap_or_else(|| "上传测速未收到响应".to_string()));
    }
    // 用“总上传字节 / 总耗时”估算；耗时按每次请求的墙钟时间累加。
    let elapsed = (total_elapsed_ms as f64 / 1000.0).max(0.001);
    Ok(((total_bytes as f64 * 8.0 / elapsed) as i64, first_byte))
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
