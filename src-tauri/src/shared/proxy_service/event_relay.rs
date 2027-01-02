//! sing-box 1.14+ 官方 gRPC API 事件中继
//!
//! 通过 4 个 gRPC server-streaming 订阅替代之前 4 个独立 WebSocket：
//! - `SubscribeStatus`     → 流量（traffic-data）+ 内存（合并到 status）+ goroutines
//! - `SubscribeLog`        → 日志（log-data，含 level）
//! - `SubscribeConnections`→ 连接事件（connections-data）
//! - `SubscribeGroups`     → 代理组快照（groups-data）
//!
//! 启动时由 `start_event_relay` 创建后台 task，停止内核时由 `cleanup_event_relay_tasks` 终止。
//!
//! ## 两端共用
//!
//! 中继逻辑只依赖 `singbox_api` 的协议层，**与内核怎么连无关**——
//! 调用方把已经建好的 [`ApiClientHandle`] 传进来即可：
//!
//! - 桌面端：外置进程的 TCP 端口 + gRPC-Web；
//! - 移动端：进程内 libbox 的 `command.sock` + 原生 gRPC。
//!
//! 因此这一层**两端是同一份代码**，只有「谁来建 handle」不同。

use futures::FutureExt;
#[cfg(desktop)]
use futures::StreamExt;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tracing::{debug, error, info, warn};

use super::connection_state::{ConnectionTracker, ConnectionsPayload};
use crate::singbox_api::{ApiClientHandle, Groups, Log, Service, ServiceStreamKind, Status};

/// 全局通知：清理事件中继任务时通过此 Notify 让所有 task 退出
/// 用 `Arc` 包裹：服务状态中继需要把停止信号 move 进 `'static` 的子 task，
/// 而 `Notify` 本身不是 `Clone`，只能靠 `Arc` 共享。
pub static SHOULD_STOP_EVENTS: tokio::sync::OnceCell<Arc<Notify>> =
    tokio::sync::OnceCell::const_new();

/// 当前活跃的事件中继 task 句柄
pub static RELAY_TASKS: std::sync::OnceLock<Mutex<Vec<JoinHandle<()>>>> =
    std::sync::OnceLock::new();

/// 清理纪元：`cleanup_event_relay_tasks` 每执行一次 +1。
/// `start_websocket_relay` 在 spawn 与注册句柄之间存在窗口，若并发的 cleanup
/// 恰好落在该窗口内，新 task 既收不到 notify 也不在句柄表里，会泄漏成重复事件流。
/// start 通过在注册完成后复查纪元来堵住这个窗口（见 start_websocket_relay）。
static RELAY_EPOCH: AtomicU64 = AtomicU64::new(0);

fn tasks_vec() -> &'static Mutex<Vec<JoinHandle<()>>> {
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

/// 启动 4 个 gRPC 订阅并把消息作为 Tauri 事件转发给前端
///
/// `handle` 由调用方构造（桌面端 = gRPC-Web over TCP，移动端 = 原生 gRPC over
/// unix socket）——中继本身与传输无关。
pub async fn start_event_relay(
    app_handle: AppHandle,
    handle: ApiClientHandle,
) -> Result<(), String> {
    cleanup_event_relay_tasks().await;
    let epoch_after_cleanup = RELAY_EPOCH.load(Ordering::Relaxed);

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

    // 4) SubscribeGroups 持续订阅:URLTest 测速完成后 / SelectOutbound 切换节点 /
    // SetGroupExpand 折叠展开时,sing-box 都会推一帧新的 Groups(含 url_test_delay),
    // 转 `groups-data` 事件给前端,代理页延迟才会实时刷新。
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
    // 由这里 abort 自己刚 spawn 的 4 个 task（只动本地句柄，不碰句柄表，
    // 避免误杀并发启动的另一代任务），避免同一内核出现两代中继重复 emit 事件。
    if RELAY_EPOCH.load(Ordering::Relaxed) != epoch_after_cleanup {
        warn!("事件中继启动期间发生并发清理，中止本次启动的 4 个中继 task");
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

/// server-streaming 重连退避:连续失败时指数增加(2s → 4s → 8s → ... → 30s),
/// 成功接收一条消息后重置。避免内核启动 / 端口未就绪时日志刷屏。
struct RelayBackoff {
    current_ms: u64,
    consecutive_failures: u64,
    successes: u64,
}

impl RelayBackoff {
    fn new() -> Self {
        Self {
            current_ms: 2_000,
            consecutive_failures: 0,
            successes: 0,
        }
    }
    /// 失败一次:sleep 当前延迟后翻倍(最大 30s),累计失败 +1
    async fn sleep(&mut self) {
        tokio::time::sleep(Duration::from_millis(self.current_ms)).await;
        self.consecutive_failures += 1;
        self.current_ms = (self.current_ms * 2).min(30_000);
    }
    /// 成功接收一条消息:重置延迟到 2s,累计成功 +1
    fn reset(&mut self) {
        self.current_ms = 2_000;
        self.consecutive_failures = 0;
        self.successes += 1;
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

fn emit_groups(app: &AppHandle, groups: &Groups) {
    // 直接 emit 后端解出来的 Groups 结构(snake_case 字段名),前端负责按需转换。
    // SubscribeGroups 在以下情况都会推新 frame:URLTest 测速完成 / SelectOutbound 切换 /
    // SetGroupExpand 折叠展开,前端实时收到。
    //
    // debug 级诊断:每帧的 group 数 + items 总数 + 分类计数(成功 / 失败 / 未测),
    // 排查"测速后没刷新"或"全部失败"时能直接看出 relay 链路是否在推送,以及测速
    // 结果的分布。失败 = urlTestTime > 0 但 urlTestDelay == 0(sing-box 1.14 URLTest
    // 失败时调 DeleteURLTestHistory,history 不存在时 proto 默认 0)。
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

fn emit_connections(app: &AppHandle, payload: &ConnectionsPayload) {
    // 状态聚合与字段映射在 connection_state::ConnectionTracker（纯逻辑，有单测）；
    // 这里只负责把完整快照通过 Tauri event 推给前端。
    if let Err(e) = app.emit("connections-data", &payload) {
        warn!("emit connections-data failed: {}", e);
    }
}

// ============================================================================
// Mihomo（Clash REST API）事件中继
// ============================================================================

/// 启动 Mihomo 事件中继：轮询连接/流量与代理组，并通过 WebSocket 订阅日志。
///
/// 复用与 sing-box 中继相同的 Tauri 事件名与载荷结构，前端事件层无需区分内核。
#[cfg(desktop)]
pub async fn start_mihomo_event_relay(app_handle: AppHandle, api_port: u16) -> Result<(), String> {
    cleanup_event_relay_tasks().await;
    let epoch_after_cleanup = RELAY_EPOCH.load(Ordering::Relaxed);
    let notify = SHOULD_STOP_EVENTS
        .get_or_init(|| async { Arc::new(Notify::new()) })
        .await;

    super::mihomo_api::mark_started_now();

    // 与 sing-box 对齐的首帧基线：清空日志、服务状态空快照
    let _ = app_handle.emit("log-reset", serde_json::json!({ "defaultLevel": "info" }));
    let _ = app_handle.emit("services-data", serde_json::json!({ "services": [] }));

    let conn_app = app_handle.clone();
    let conn_notify = Arc::clone(notify);
    let conn_task = tokio::spawn(async move {
        run_mihomo_connections_relay(conn_app, api_port, conn_notify).await;
    });
    let conn_abort = conn_task.abort_handle();

    let groups_app = app_handle.clone();
    let groups_notify = Arc::clone(notify);
    let groups_task = tokio::spawn(async move {
        run_mihomo_groups_relay(groups_app, api_port, groups_notify).await;
    });
    let groups_abort = groups_task.abort_handle();

    let log_app = app_handle.clone();
    let log_notify = Arc::clone(notify);
    let log_task = tokio::spawn(async move {
        run_mihomo_log_relay(log_app, api_port, log_notify).await;
    });
    let log_abort = log_task.abort_handle();

    let memory_app = app_handle.clone();
    let memory_notify = Arc::clone(notify);
    let memory_task = tokio::spawn(async move {
        run_mihomo_memory_relay(memory_app, api_port, memory_notify).await;
    });
    let memory_abort = memory_task.abort_handle();

    if let Ok(mut tasks) = tasks_vec().lock() {
        tasks.push(conn_task);
        tasks.push(groups_task);
        tasks.push(log_task);
        tasks.push(memory_task);
    }

    if RELAY_EPOCH.load(Ordering::Relaxed) != epoch_after_cleanup {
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

#[cfg(desktop)]
async fn run_mihomo_connections_relay(app: AppHandle, api_port: u16, notify: Arc<Notify>) {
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
                let payload = super::mihomo_api::connections_from_value(&value);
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

#[cfg(desktop)]
async fn run_mihomo_groups_relay(app: AppHandle, api_port: u16, notify: Arc<Notify>) {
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
                let groups = super::mihomo_api::groups_from_proxies(&value);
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

#[cfg(desktop)]
async fn run_mihomo_log_relay(app: AppHandle, api_port: u16, notify: Arc<Notify>) {
    let url = format!("ws://127.0.0.1:{}/logs?level=info", api_port);
    let mut backoff = RelayBackoff::new();
    loop {
        if notify.notified().now_or_never().is_some() {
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
            let next = stream.next();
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
#[cfg(desktop)]
async fn run_mihomo_memory_relay(app: AppHandle, api_port: u16, notify: Arc<Notify>) {
    let url = format!("ws://127.0.0.1:{}/memory", api_port);
    let mut backoff = RelayBackoff::new();
    loop {
        if notify.notified().now_or_never().is_some() {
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
            let next = stream.next();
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
