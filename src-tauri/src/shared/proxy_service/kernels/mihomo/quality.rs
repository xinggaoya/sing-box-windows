//! Mihomo 网络质量测试回退实现。
//!
//! Mihomo 没有 sing-box 的 `StartNetworkQualityTest`，这里通过本地 mixed 入站
//! 做一次代理带宽测量：循环下载 Google 静态图片、向 Google 204 端点上传数据，
//! 记录首字节延迟与吞吐。选小文件循环而不是单个大文件，是为了在慢速/不稳定
//! 链路上也能拿到“已传输字节 / 已用时间”的部分结果。
//! `outboundTag` / `http3` / `serial` 暂不参与测量，结果按当前默认路由给出；
//! 精度字段填 0，表示不是内核原生测量。

use crate::shared::proxy_service::kernels::mihomo::api;
use crate::singbox_api::{NetworkQualityResult, NetworkQualityTestRequest};
use std::time::{Duration, Instant};
use tauri::AppHandle;

const DOWNLOAD_TEST_URL: &str = "https://www.gstatic.com/webp/gallery/1.jpg";
const UPLOAD_TEST_URL: &str = "https://www.google.com/generate_204";
const UPLOAD_TEST_BYTES: usize = 256 * 1024;
const UPLOAD_ITERATIONS: usize = 4;
const DOWNLOAD_MAX_ITERATIONS: usize = 64;
const DOWNLOAD_REQUEST_TIMEOUT_SECS: u64 = 5;

pub(super) async fn network_quality_test(
    app_handle: &AppHandle,
    request: NetworkQualityTestRequest,
) -> Result<NetworkQualityResult, String> {
    let config =
        crate::shared::storage::enhanced_storage_service::db_get_app_config(app_handle.clone())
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

    let tcp_rtt_ms = measure_rtt(app_handle, &client).await;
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
async fn measure_rtt(app_handle: &AppHandle, client: &reqwest::Client) -> i32 {
    if let Ok(groups) = api::groups(app_handle).await {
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
            let url = crate::shared::storage::enhanced_storage_service::db_get_app_config(
                app_handle.clone(),
            )
            .await
            .map(|config| config.singbox_urltest_url)
            .unwrap_or_else(|_| "http://cp.cloudflare.com/generate_204".to_string());
            if let Ok(delay) = api::proxy_delay(app_handle, &node, &url, 5_000).await {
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
