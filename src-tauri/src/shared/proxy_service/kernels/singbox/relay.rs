//! sing-box 事件中继（官方 gRPC server-streaming）。
//!
//! 通过 5 个 gRPC server-streaming 订阅替代独立 WebSocket：
//! - `SubscribeStatus`     → 流量（traffic-data）+ 内存（memory-data）
//! - `SubscribeLog`        → 日志（log-data，含 level）
//! - `SubscribeConnections`→ 连接事件（connections-data）
//! - `SubscribeGroups`     → 代理组快照（groups-data）
//! - 服务状态四条流（Tailscale / USBIP / OpenConnect / OpenVPN）→ services-data
//!
//! ## 两端共用
//!
//! 中继逻辑只依赖 `singbox_api` 的协议层，**与内核怎么连无关**——
//! 调用方把已经建好的 [`ApiClientHandle`] 传进来即可：
//! - 桌面端：外置进程的 TCP 端口 + gRPC-Web；
//! - 移动端：进程内 libbox 的 `command.sock` + 原生 gRPC。

use futures::FutureExt;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;
use tracing::{error, info, warn};

use super::super::super::connection_state::ConnectionTracker;
use super::super::super::event_relay::{
    emit_connections, emit_groups, tasks_vec, RelayBackoff, RELAY_EPOCH, SHOULD_STOP_EVENTS,
};
use crate::singbox_api::{ApiClientHandle, Log, Service, ServiceStreamKind, Status};

/// 启动 5 条 gRPC 订阅并把消息作为 Tauri 事件转发给前端。
pub(crate) async fn start(app_handle: AppHandle, handle: ApiClientHandle) -> Result<(), String> {
    crate::shared::proxy_service::event_relay::cleanup_event_relay_tasks().await;
    let epoch_after_cleanup = RELAY_EPOCH.load(std::sync::atomic::Ordering::Relaxed);

    let notify = SHOULD_STOP_EVENTS
        .get_or_init(|| async { Arc::new(Notify::new()) })
        .await;

    let status_handle = handle.clone();
    let status_app = app_handle.clone();
    let status_task = tokio::spawn(async move {
        run_status_relay(status_app, status_handle, notify).await;
    });
    let status_abort = status_task.abort_handle();

    let log_handle = handle.clone();
    let log_app = app_handle.clone();
    let log_task = tokio::spawn(async move {
        run_log_relay(log_app, log_handle, notify).await;
    });
    let log_abort = log_task.abort_handle();

    let conn_handle = handle.clone();
    let conn_app = app_handle.clone();
    let conn_task = tokio::spawn(async move {
        run_connections_relay(conn_app, conn_handle, notify).await;
    });
    let conn_abort = conn_task.abort_handle();

    // 4) SubscribeGroups 持续订阅：URLTest 测速完成后 / SelectOutbound 切换节点 /
    // SetGroupExpand 折叠展开时，sing-box 都会推一帧新的 Groups（含 url_test_delay），
    // 转 `groups-data` 事件给前端，代理页延迟才会实时刷新。
    let groups_handle = handle.clone();
    let groups_app = app_handle.clone();
    let groups_task = tokio::spawn(async move {
        run_groups_relay(groups_app, groups_handle, notify).await;
    });
    let groups_abort = groups_task.abort_handle();

    // 5) 服务状态（Tailscale / USBIP / OpenConnect / OpenVPN）：
    //    上游没有 `GetServices` unary 方法，只能从四条 server-streaming 里读。
    //    四条流各自推**该类型的全量快照**，因此收到一帧就用它**替换**该类型的旧条目，
    //    再把四类合并后 emit `services-data` 给前端。
    let services_handle = handle.clone();
    let services_app = app_handle.clone();
    let services_task = tokio::spawn(async move {
        run_services_relay(services_app, services_handle, Arc::clone(notify)).await;
    });
    let services_abort = services_task.abort_handle();

    if let Ok(mut tasks) = tasks_vec().lock() {
        tasks.push(status_task);
        tasks.push(log_task);
        tasks.push(conn_task);
        tasks.push(groups_task);
        // services_task 也必须入表：否则内核停止时 cleanup_event_relay_tasks
        // 拿不到它的句柄，只靠 notify_waiters 唤醒——若它当时还在建流阶段，
        // 通知会丢失，旧中继残留并继续推过期的 services-data。
        tasks.push(services_task);
    }

    // 并发 cleanup 可能在"spawn 完 → 句柄注册完"的窗口内执行：那批 task 当时
    // 尚未注册，cleanup 的 drain 拿不到句柄，notify_waiters 也唤醒不了还在
    // connect 阶段的 task。注册完成后复查纪元，若期间发生过 cleanup，
    // 由这里 abort 自己刚 spawn 的 5 个 task（只动本地句柄，不碰句柄表，
    // 避免误杀并发启动的另一代任务），避免同一内核出现两代中继重复 emit 事件。
    if RELAY_EPOCH.load(std::sync::atomic::Ordering::Relaxed) != epoch_after_cleanup {
        warn!("事件中继启动期间发生并发清理，中止本次启动的 5 个中继 task");
        status_abort.abort();
        log_abort.abort();
        conn_abort.abort();
        groups_abort.abort();
        services_abort.abort();
        return Ok(());
    }

    info!("gRPC 事件中继已启动（5 个 server-streaming）");
    Ok(())
}

/// 服务状态聚合中继：订阅四条服务状态流，合并后 emit `services-data`。
///
/// 每条流推送的是**该类型的全量快照**，所以收到一帧就用它整体替换该类型的旧条目；
/// 四类之间互不影响，最终列表按 (type, name) 排序保证前端渲染顺序稳定。
struct AbortChildren(Vec<tokio::task::AbortHandle>);
impl Drop for AbortChildren {
    fn drop(&mut self) {
        for child in &self.0 {
            child.abort();
        }
    }
}

async fn run_services_relay(app: AppHandle, handle: ApiClientHandle, notify: Arc<Notify>) {
    let state: Arc<Mutex<BTreeMap<String, Vec<Service>>>> = Arc::new(Mutex::new(BTreeMap::new()));
    // 用 Drop guard 保存子任务 abort handle：父任务被 abort 时普通 JoinHandle 只会 detach，
    // 子任务会继续持有 gRPC 客户端连接并阻塞内核 API 端口释放。
    let mut children = AbortChildren(Vec::new());

    // 主动补发一帧**空快照**：上游四条流目前会推首帧，但首帧可能晚于前端监听注册；
    // 若不在中继启动时先推一次，前端会一直停在「等待内核推送服务状态…」，无法区分
    // 「内核确实没有这类服务」与「还没收到推送」。
    emit_services(&app, &state);

    for kind in [
        ServiceStreamKind::Tailscale,
        ServiceStreamKind::Usbip,
        ServiceStreamKind::OpenConnect,
        ServiceStreamKind::OpenVpn,
    ] {
        let state = Arc::clone(&state);
        let app = app.clone();
        let handle = handle.clone();
        let notify = Arc::clone(&notify);
        let child_join = tokio::spawn(async move {
            let mut backoff = RelayBackoff::new();
            loop {
                if notify.notified().now_or_never().is_some() {
                    break;
                }
                match handle.subscribe_services(kind).await {
                    Ok(mut sub) => loop {
                        // 先把 `notified()` 固定到本轮循环内：`tokio::select!` 会在
                        // 作用域结束时 drop 各个 future，直接写 `notify.notified()`
                        // 会让借用逃出循环（owned Notify 的场景）。
                        let notified = notify.notified();
                        tokio::pin!(notified);
                        tokio::select! {
                            _ = &mut notified => {
                                sub.close().await;
                                return;
                            }
                            msg = sub.next() => match msg {
                                Ok(Some(services)) => {
                                    backoff.reset();
                                    {
                                        let mut map = lock_state(&state);
                                        map.insert(kind.service_type().to_string(), services);
                                    }
                                    emit_services(&app, &state);
                                }
                                Ok(None) => {
                                    warn!(
                                        "{} 流结束 (累计成功 {}/失败 {}), 退避 {}ms 后重连",
                                        kind.method(),
                                        backoff.successes,
                                        backoff.consecutive_failures,
                                        backoff.current_ms
                                    );
                                    sub.close().await;
                                    backoff.sleep().await;
                                    break;
                                }
                                Err(e) => {
                                    error!(
                                        "{} 流错误: {}, 退避 {}ms 后重连 (累计成功 {}/失败 {})",
                                        kind.method(),
                                        e,
                                        backoff.current_ms,
                                        backoff.successes,
                                        backoff.consecutive_failures
                                    );
                                    sub.close().await;
                                    backoff.sleep().await;
                                    break;
                                }
                            }
                        }
                    },
                    Err(e) => {
                        error!(
                            "{} 连接失败: {}, 退避 {}ms 后重连",
                            kind.method(),
                            e,
                            backoff.current_ms
                        );
                        backoff.sleep().await;
                    }
                }
            }
        });
        children.0.push(child_join.abort_handle());
        if let Ok(mut tasks) = tasks_vec().lock() {
            tasks.push(child_join);
        }
    }

    // 主 task：等停止通知后终止所有子 task。
    //
    // 同时**定期补发当前快照**（默认 30s 一次）：事件是边沿触发的，
    // 上游不会为「晚注册」的订阅者补发历史帧。若只在建流时补发一次，
    // 前端若在那之后才挂上监听（应用启动竞态 / 页面后开）就永远收不到，
    // 界面会一直停在「等待内核推送服务状态…」。服务状态本身极少变化，
    // 30 秒一次的开销可以忽略（4 条 HTTP 长连接本来就常驻）。
    let mut ticker = tokio::time::interval(Duration::from_secs(SERVICES_SNAPSHOT_INTERVAL_SECS));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = notify.notified() => break,
            _ = ticker.tick() => {
                emit_services(&app, &state);
            }
        }
    }
    drop(children);
}

/// 服务状态快照的补发间隔（秒）
const SERVICES_SNAPSHOT_INTERVAL_SECS: u64 = 30;

/// 取共享状态的锁；锁 poisoned 时取回内部值而不是 panic。
fn lock_state(
    state: &Arc<Mutex<BTreeMap<String, Vec<Service>>>>,
) -> std::sync::MutexGuard<'_, BTreeMap<String, Vec<Service>>> {
    match state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// 把四类服务状态合并成一个列表并 emit `services-data`。
fn emit_services(app: &AppHandle, state: &Arc<Mutex<BTreeMap<String, Vec<Service>>>>) {
    let mut services: Vec<Service> = {
        let map = lock_state(state);
        map.values().flatten().cloned().collect()
    };
    services.sort_by(|a, b| {
        (a.r#type.clone(), a.name.clone()).cmp(&(b.r#type.clone(), b.name.clone()))
    });
    let payload = crate::singbox_api::types::ServiceList { services };
    if let Err(e) = app.emit("services-data", &payload) {
        warn!("emit services-data failed: {}", e);
    }
}

async fn run_status_relay(app: AppHandle, handle: ApiClientHandle, notify: &Arc<Notify>) {
    let mut backoff = RelayBackoff::new();
    loop {
        if notify.notified().now_or_never().is_some() {
            break;
        }
        match handle.subscribe_status(1_000_000_000).await {
            Ok(mut sub) => loop {
                tokio::select! {
                    _ = notify.notified() => {
                        sub.close().await;
                        return;
                    }
                    msg = sub.next() => match msg {
                        Ok(Some(status)) => {
                            backoff.reset();
                            emit_traffic_and_memory(&app, &status)
                        }
                        Ok(None) => {
                            warn!(
                                "SubscribeStatus 流结束 (累计成功 {}/失败 {}), 退避 {}ms 后重连",
                                backoff.successes, backoff.consecutive_failures, backoff.current_ms
                            );
                            sub.close().await;
                            backoff.sleep().await;
                            break;
                        }
                        Err(e) => {
                            error!(
                                "SubscribeStatus 流错误: {}, 退避 {}ms 后重连 (累计成功 {}/失败 {})",
                                e, backoff.current_ms, backoff.successes, backoff.consecutive_failures
                            );
                            sub.close().await;
                            backoff.sleep().await;
                            break;
                        }
                    }
                }
            },
            Err(e) => {
                error!(
                    "SubscribeStatus 连接失败: {}, 退避 {}ms 后重连 (累计成功 {}/失败 {})",
                    e, backoff.current_ms, backoff.successes, backoff.consecutive_failures
                );
                backoff.sleep().await;
            }
        }
    }
}

async fn run_log_relay(app: AppHandle, handle: ApiClientHandle, notify: &Arc<Notify>) {
    let mut backoff = RelayBackoff::new();
    loop {
        if notify.notified().now_or_never().is_some() {
            break;
        }
        match handle.subscribe_log().await {
            Ok(mut sub) => loop {
                tokio::select! {
                    _ = notify.notified() => {
                        sub.close().await;
                        return;
                    }
                    msg = sub.next() => match msg {
                        Ok(Some(log)) => {
                            backoff.reset();
                            emit_log(&app, &log)
                        }
                        Ok(None) => {
                            warn!(
                                "SubscribeLog 流结束 (累计成功 {}/失败 {}), 退避 {}ms 后重连",
                                backoff.successes, backoff.consecutive_failures, backoff.current_ms
                            );
                            sub.close().await;
                            backoff.sleep().await;
                            break;
                        }
                        Err(e) => {
                            error!(
                                "SubscribeLog 流错误: {}, 退避 {}ms 后重连 (累计成功 {}/失败 {})",
                                e, backoff.current_ms, backoff.successes, backoff.consecutive_failures
                            );
                            sub.close().await;
                            backoff.sleep().await;
                            break;
                        }
                    }
                }
            },
            Err(e) => {
                error!(
                    "SubscribeLog 连接失败: {}, 退避 {}ms 后重连 (累计成功 {}/失败 {})",
                    e, backoff.current_ms, backoff.successes, backoff.consecutive_failures
                );
                backoff.sleep().await;
            }
        }
    }
}

async fn run_connections_relay(app: AppHandle, handle: ApiClientHandle, notify: &Arc<Notify>) {
    let mut backoff = RelayBackoff::new();
    loop {
        if notify.notified().now_or_never().is_some() {
            break;
        }
        // 1.14+: interval_nanos=0 表示事件驱动（仅连接变化时推送），避免 1s 轮询的全量快照流量
        match handle.subscribe_connections(0).await {
            Ok(mut sub) => {
                // 每条流都从一份新的聚合状态开始：首次 reset 帧会给出基线，
                // 重连后旧状态不能残留（内核可能已经重启）。
                let mut tracker = ConnectionTracker::new();
                loop {
                    tokio::select! {
                        _ = notify.notified() => {
                            sub.close().await;
                            return;
                        }
                        msg = sub.next() => match msg {
                            Ok(Some(events)) => {
                                backoff.reset();
                                let payload = tracker.apply(&events);
                                emit_connections(&app, &payload)
                            }
                            Ok(None) => {
                                warn!(
                                    "SubscribeConnections 流结束 (累计成功 {}/失败 {}), 退避 {}ms 后重连",
                                    backoff.successes, backoff.consecutive_failures, backoff.current_ms
                                );
                                sub.close().await;
                                backoff.sleep().await;
                                break;
                            }
                            Err(e) => {
                                error!(
                                    "SubscribeConnections 流错误: {}, 退避 {}ms 后重连 (累计成功 {}/失败 {})",
                                    e, backoff.current_ms, backoff.successes, backoff.consecutive_failures
                                );
                                sub.close().await;
                                backoff.sleep().await;
                                break;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                error!(
                    "SubscribeConnections 连接失败: {}, 退避 {}ms 后重连 (累计成功 {}/失败 {})",
                    e, backoff.current_ms, backoff.successes, backoff.consecutive_failures
                );
                backoff.sleep().await;
            }
        }
    }
}

fn emit_traffic_and_memory(app: &AppHandle, status: &Status) {
    if status.traffic_available {
        let payload = serde_json::json!({
            "up": status.uplink,
            "down": status.downlink,
        });
        if let Err(e) = app.emit("traffic-data", payload) {
            warn!("emit traffic-data failed: {}", e);
        }
    }
    let mem_payload = serde_json::json!({
        "inuse": status.memory,
        "oslimit": 0u64,
    });
    if let Err(e) = app.emit("memory-data", mem_payload) {
        warn!("emit memory-data failed: {}", e);
    }
}

fn emit_log(app: &AppHandle, log: &Log) {
    if log.reset {
        // 上游在首次订阅、内核重启、ClearLogs 后会推 reset=true 的帧。
        // 通知前端先清空本地日志，否则重连时历史日志会重复叠加、清空内核日志也无效果。
        let payload = serde_json::json!({
            "defaultLevel": log.default_level.map(|level| format!("{:?}", level).to_lowercase()),
        });
        if let Err(e) = app.emit("log-reset", payload) {
            warn!("emit log-reset failed: {}", e);
        }
    }
    for entry in &log.messages {
        // 剥离 ANSI 转义序列（issue #78）：上游内核写日志时带了颜色控制码
        // （`ESC[37m` / `ESC[38;5;<n>m` / `ESC[0m`），原样透传会让 GUI 日志页
        // 出现 `[37mDEBU[0m` 这类乱码。上游 `log.disable_color` 是 `json:"-"`
        // 不参与配置解析，**无法**通过生成配置关闭，只能在接收侧剥离。
        //
        // 放在后端 emit 处（而非前端 store）是为了让列表、复制、导出、
        // 搜索过滤全部拿到同一份干净文本。
        let payload = serde_json::json!({
            "type": format!("{:?}", entry.level).to_lowercase(),
            "payload": crate::shared::utils::ansi::strip_ansi(&entry.message),
        });
        if let Err(e) = app.emit("log-data", payload) {
            warn!("emit log-data failed: {}", e);
        }
    }
}

async fn run_groups_relay(app: AppHandle, handle: ApiClientHandle, notify: &Arc<Notify>) {
    let mut backoff = RelayBackoff::new();
    loop {
        if notify.notified().now_or_never().is_some() {
            break;
        }
        match handle.subscribe_groups().await {
            Ok(mut sub) => loop {
                tokio::select! {
                    _ = notify.notified() => {
                        sub.close().await;
                        return;
                    }
                    msg = sub.next() => match msg {
                        Ok(Some(groups)) => {
                            backoff.reset();
                            emit_groups(&app, &groups)
                        }
                        Ok(None) => {
                            warn!(
                                "SubscribeGroups 流结束 (累计成功 {}/失败 {}), 退避 {}ms 后重连",
                                backoff.successes, backoff.consecutive_failures, backoff.current_ms
                            );
                            sub.close().await;
                            backoff.sleep().await;
                            break;
                        }
                        Err(e) => {
                            error!(
                                "SubscribeGroups 流错误: {}, 退避 {}ms 后重连 (累计成功 {}/失败 {})",
                                e, backoff.current_ms, backoff.successes, backoff.consecutive_failures
                            );
                            sub.close().await;
                            backoff.sleep().await;
                            break;
                        }
                    }
                }
            },
            Err(e) => {
                error!("SubscribeGroups 连接失败: {}", e);
                backoff.sleep().await;
            }
        }
    }
}
