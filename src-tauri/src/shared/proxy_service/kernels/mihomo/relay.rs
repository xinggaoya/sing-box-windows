//! Mihomo 事件中继：轮询连接/流量与代理组，并通过 WebSocket 订阅日志与内存。
//!
//! 复用与 sing-box 中继相同的 Tauri 事件名与载荷结构，前端事件层无需区分内核。

use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;
use tracing::{info, warn};

use super::api;
use crate::shared::proxy_service::event_relay::{
    emit_connections, emit_groups, tasks_vec, RelayBackoff, RELAY_EPOCH, SHOULD_STOP_EVENTS,
};

/// 启动 Mihomo 事件中继：4 个后台任务（连接/流量、代理组、日志 WS、内存 WS）。
pub(super) async fn start(app_handle: AppHandle, api_port: u16) -> Result<(), String> {
    crate::shared::proxy_service::event_relay::cleanup_event_relay_tasks().await;
    let epoch_after_cleanup = RELAY_EPOCH.load(std::sync::atomic::Ordering::Relaxed);
    let notify = SHOULD_STOP_EVENTS
        .get_or_init(|| async { Arc::new(Notify::new()) })
        .await;

    api::mark_started_now();

    // 与 sing-box 对齐的首帧基线：清空日志、服务状态空快照
    let _ = app_handle.emit("log-reset", serde_json::json!({ "defaultLevel": "info" }));
    let _ = app_handle.emit("services-data", serde_json::json!({ "services": [] }));

    let conn_app = app_handle.clone();
    let conn_notify = Arc::clone(notify);
    let conn_task = tokio::spawn(async move {
        run_connections_relay(conn_app, api_port, conn_notify).await;
    });
    let conn_abort = conn_task.abort_handle();

    let groups_app = app_handle.clone();
    let groups_notify = Arc::clone(notify);
    let groups_task = tokio::spawn(async move {
        run_groups_relay(groups_app, api_port, groups_notify).await;
    });
    let groups_abort = groups_task.abort_handle();

    let log_app = app_handle.clone();
    let log_notify = Arc::clone(notify);
    let log_task = tokio::spawn(async move {
        run_log_relay(log_app, api_port, log_notify).await;
    });
    let log_abort = log_task.abort_handle();

    let memory_app = app_handle.clone();
    let memory_notify = Arc::clone(notify);
    let memory_task = tokio::spawn(async move {
        run_memory_relay(memory_app, api_port, memory_notify).await;
    });
    let memory_abort = memory_task.abort_handle();

    if let Ok(mut tasks) = tasks_vec().lock() {
        tasks.push(conn_task);
        tasks.push(groups_task);
        tasks.push(log_task);
        tasks.push(memory_task);
    }

    if RELAY_EPOCH.load(std::sync::atomic::Ordering::Relaxed) != epoch_after_cleanup {
        warn!("Mihomo 事件中继启动期间发生并发清理，中止本次启动的任务");
        conn_abort.abort();
        groups_abort.abort();
        log_abort.abort();
        memory_abort.abort();
        return Ok(());
    }

    info!("Mihomo 事件中继已启动（connections / groups / logs / memory）");
    Ok(())
}

async fn run_connections_relay(app: AppHandle, api_port: u16, notify: Arc<Notify>) {
    let url = format!("http://127.0.0.1:{}/connections", api_port);
    let client = crate::shared::utils::http_client::get_client();
    let mut previous_up: i64 = 0;
    let mut previous_down: i64 = 0;
    let mut first_tick = true;
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = notify.notified() => break,
            _ = ticker.tick() => {
                let Ok(response) = client.get(&url).timeout(Duration::from_secs(2)).send().await else {
                    continue;
                };
                if !response.status().is_success() {
                    continue;
                }
                let Ok(value) = response.json::<serde_json::Value>().await else {
                    continue;
                };
                let payload = api::connections_from_value(&value);
                // 首帧只建立基线，不把内核启动以来的累计流量当成瞬时速率。
                let (up_delta, down_delta) = if first_tick {
                    (0, 0)
                } else {
                    (
                        payload.upload_total.saturating_sub(previous_up).max(0),
                        payload.download_total.saturating_sub(previous_down).max(0),
                    )
                };
                first_tick = false;
                previous_up = payload.upload_total;
                previous_down = payload.download_total;
                let traffic = serde_json::json!({
                    "up": up_delta,
                    "down": down_delta,
                    "totalUp": previous_up,
                    "totalDown": previous_down,
                });
                let _ = app.emit("traffic-data", traffic);
                emit_connections(&app, &payload);
            }
        }
    }
}

async fn run_groups_relay(app: AppHandle, api_port: u16, notify: Arc<Notify>) {
    let url = format!("http://127.0.0.1:{}/proxies", api_port);
    let client = crate::shared::utils::http_client::get_client();
    let mut last_snapshot = String::new();
    let mut ticker = tokio::time::interval(Duration::from_millis(1500));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = notify.notified() => break,
            _ = ticker.tick() => {
                let Ok(response) = client.get(&url).timeout(Duration::from_secs(2)).send().await else {
                    continue;
                };
                if !response.status().is_success() {
                    continue;
                }
                let Ok(value) = response.json::<serde_json::Value>().await else {
                    continue;
                };
                let groups = api::groups_from_proxies(&value);
                let Ok(snapshot) = serde_json::to_string(&groups) else {
                    continue;
                };
                if snapshot != last_snapshot {
                    last_snapshot = snapshot;
                    emit_groups(&app, &groups);
                }
            }
        }
    }
}

async fn run_log_relay(app: AppHandle, api_port: u16, notify: Arc<Notify>) {
    let url = format!("ws://127.0.0.1:{}/logs?level=info", api_port);
    let mut backoff = RelayBackoff::new();
    loop {
        if futures::FutureExt::now_or_never(notify.notified()).is_some() {
            break;
        }
        let connect = tokio_tungstenite::connect_async(&url);
        tokio::pin!(connect);
        let connection = tokio::select! {
            _ = notify.notified() => break,
            result = &mut connect => result,
        };
        let Ok((mut stream, _)) = connection else {
            backoff.sleep().await;
            continue;
        };
        backoff.reset();
        loop {
            let next = futures::StreamExt::next(&mut stream);
            tokio::pin!(next);
            let message = tokio::select! {
                _ = notify.notified() => return,
                message = &mut next => message,
            };
            match message {
                Some(Ok(tokio_tungstenite::tungstenite::Message::Text(text))) => {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text.as_str()) {
                        let level = value
                            .get("type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("info")
                            .to_ascii_lowercase();
                        let payload = value
                            .get("payload")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        if !payload.is_empty() {
                            let message = serde_json::json!({
                                "type": level,
                                "payload": crate::shared::utils::ansi::strip_ansi(payload),
                            });
                            let _ = app.emit("log-data", message);
                        }
                    }
                }
                Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(_)) => break,
            }
        }
        backoff.sleep().await;
    }
}

/// Mihomo 内存使用中继：订阅 `WS /memory`，映射为 sing-box 同名的 `memory-data`。
///
/// 首页「内存」与连接页都消费 `memory-data`；Mihomo 的 REST 没有内存字段，
/// 只有这条 WebSocket 流，不订阅的话界面会一直显示 0 B。
async fn run_memory_relay(app: AppHandle, api_port: u16, notify: Arc<Notify>) {
    let url = format!("ws://127.0.0.1:{}/memory", api_port);
    let mut backoff = RelayBackoff::new();
    loop {
        if futures::FutureExt::now_or_never(notify.notified()).is_some() {
            break;
        }
        let connect = tokio_tungstenite::connect_async(&url);
        tokio::pin!(connect);
        let connection = tokio::select! {
            _ = notify.notified() => break,
            result = &mut connect => result,
        };
        let Ok((mut stream, _)) = connection else {
            backoff.sleep().await;
            continue;
        };
        backoff.reset();
        loop {
            let next = futures::StreamExt::next(&mut stream);
            tokio::pin!(next);
            let message = tokio::select! {
                _ = notify.notified() => return,
                message = &mut next => message,
            };
            match message {
                Some(Ok(tokio_tungstenite::tungstenite::Message::Text(text))) => {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text.as_str()) {
                        let payload = serde_json::json!({
                            "inuse": value.get("inuse").and_then(serde_json::Value::as_u64).unwrap_or(0),
                            "oslimit": value.get("oslimit").and_then(serde_json::Value::as_u64).unwrap_or(0),
                        });
                        let _ = app.emit("memory-data", payload);
                    }
                }
                Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(_)) => break,
            }
        }
        backoff.sleep().await;
    }
}
