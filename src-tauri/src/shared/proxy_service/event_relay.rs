//! 事件中继公共运行时（任务表 / 停止通知 / 重连退避 / 统一事件发射）。
//!
//! 各内核的事件中继实现位于 `kernels/<id>/relay.rs`：
//! - sing-box：gRPC server-streaming（`kernels/singbox/relay.rs`）；
//! - Mihomo：Clash REST 轮询 + WebSocket（`kernels/mihomo/relay.rs`）。
//!
//! 两套中继共用同一组 Tauri 事件名与载荷结构，前端事件层无需区分内核：
//! `traffic-data` / `memory-data` / `log-data` / `log-reset` / `connections-data`
//! / `groups-data` / `services-data`。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tracing::{debug, warn};

use super::connection_state::ConnectionsPayload;
use crate::singbox_api::{ApiClientHandle, Groups};

/// 全局通知：清理事件中继任务时通过此 Notify 让所有 task 退出。
/// 用 `Arc` 包裹：服务状态中继需要把停止信号 move 进 `'static` 的子 task，
/// 而 `Notify` 本身不是 `Clone`，只能靠 `Arc` 共享。
pub(super) static SHOULD_STOP_EVENTS: tokio::sync::OnceCell<Arc<Notify>> =
    tokio::sync::OnceCell::const_new();

/// 当前活跃的事件中继 task 句柄
pub(super) static RELAY_TASKS: std::sync::OnceLock<Mutex<Vec<JoinHandle<()>>>> =
    std::sync::OnceLock::new();

/// 清理纪元：`cleanup_event_relay_tasks` 每执行一次 +1。
/// start 在 spawn 与注册句柄之间存在窗口，若并发的 cleanup 恰好落在该窗口内，
/// 新 task 既收不到 notify 也不在句柄表里，会泄漏成重复事件流。
/// start 通过在注册完成后复查纪元来堵住这个窗口。
pub(super) static RELAY_EPOCH: AtomicU64 = AtomicU64::new(0);

pub(super) fn tasks_vec() -> &'static Mutex<Vec<JoinHandle<()>>> {
    RELAY_TASKS.get_or_init(|| Mutex::new(Vec::new()))
}

pub async fn cleanup_event_relay_tasks() {
    // 先递增纪元再清理，保证 start 侧"注册后复查纪元"能观察到本次清理。
    RELAY_EPOCH.fetch_add(1, Ordering::Relaxed);
    if let Some(notify) = SHOULD_STOP_EVENTS.get() {
        notify.notify_waiters();
    }
    let mut handles = Vec::new();
    if let Some(tasks) = RELAY_TASKS.get() {
        if let Ok(mut tasks) = tasks.lock() {
            for task in tasks.drain(..) {
                task.abort();
                handles.push(task);
            }
        }
    }
    // abort 只是投递取消信号；必须等待任务真正 drop，gRPC 客户端连接才会关闭。
    // 否则随后立刻终止内核会让内核先关闭连接并在 API 端口留下 TIME_WAIT，导致
    // 关闭 TUN 切回本地内核时 12081 端口 bind: address already in use。
    let count = handles.len();
    let started = std::time::Instant::now();
    for task in handles {
        let _ = tokio::time::timeout(std::time::Duration::from_millis(500), task).await;
    }
    tracing::info!(
        "事件中继清理完成: aborted {} tasks in {}ms",
        count,
        started.elapsed().as_millis()
    );
}

/// sing-box 中继启动入口（移动端 Android 通过原生传输层直接调用）。
pub async fn start_event_relay(
    app_handle: AppHandle,
    handle: ApiClientHandle,
) -> Result<(), String> {
    super::kernels::singbox::relay::start(app_handle, handle).await
}

/// server-streaming / 轮询重连退避：连续失败时指数增加（2s → 4s → 8s → ... → 30s），
/// 成功接收一条消息后重置。避免内核启动 / 端口未就绪时日志刷屏。
pub(super) struct RelayBackoff {
    pub(super) current_ms: u64,
    pub(super) consecutive_failures: u64,
    pub(super) successes: u64,
}

impl RelayBackoff {
    pub(super) fn new() -> Self {
        Self {
            current_ms: 2_000,
            consecutive_failures: 0,
            successes: 0,
        }
    }
    /// 失败一次：sleep 当前延迟后翻倍（最大 30s），累计失败 +1
    pub(super) async fn sleep(&mut self) {
        tokio::time::sleep(Duration::from_millis(self.current_ms)).await;
        self.consecutive_failures += 1;
        self.current_ms = (self.current_ms * 2).min(30_000);
    }
    /// 成功接收一条消息：重置延迟到 2s，累计成功 +1
    pub(super) fn reset(&mut self) {
        self.current_ms = 2_000;
        self.consecutive_failures = 0;
        self.successes += 1;
    }
}

pub(super) fn emit_groups(app: &AppHandle, groups: &Groups) {
    // 直接 emit 后端解出来的 Groups 结构（snake_case 字段名），前端负责按需转换。
    // SubscribeGroups 在以下情况都会推新 frame：URLTest 测速完成 / SelectOutbound 切换 /
    // SetGroupExpand 折叠展开，前端实时收到。
    //
    // debug 级诊断：每帧的 group 数 + items 总数 + 分类计数（成功 / 失败 / 未测），
    // 排查"测速后没刷新"或"全部失败"时能直接看出 relay 链路是否在推送，以及测速
    // 结果的分布。失败 = urlTestTime > 0 但 urlTestDelay == 0。
    if tracing::enabled!(tracing::Level::DEBUG) {
        let total_items: usize = groups.group.iter().map(|g| g.items.len()).sum();
        let with_delay: usize = groups
            .group
            .iter()
            .flat_map(|g| g.items.iter())
            .filter(|it| it.url_test_delay > 0)
            .count();
        let with_failure: usize = groups
            .group
            .iter()
            .flat_map(|g| g.items.iter())
            .filter(|it| it.url_test_time > 0 && it.url_test_delay == 0)
            .count();
        let untested = total_items.saturating_sub(with_delay + with_failure);
        debug!(
            "groups-data emit: groups={} items={} (ok={} failed={} untested={})",
            groups.group.len(),
            total_items,
            with_delay,
            with_failure,
            untested
        );
    }
    if let Err(e) = app.emit("groups-data", groups) {
        warn!("emit groups-data failed: {}", e);
    }
}

pub(super) fn emit_connections(app: &AppHandle, payload: &ConnectionsPayload) {
    // 状态聚合与字段映射在 connection_state::ConnectionTracker（sing-box）/ mihomo_api
    // （Mihomo，纯逻辑有单测）；这里只负责把完整快照通过 Tauri event 推给前端。
    if let Err(e) = app.emit("connections-data", payload) {
        warn!("emit connections-data failed: {}", e);
    }
}
