//! Windows Wi-Fi 自动切换代理后台监听与动作执行器。
//!
//! ## 核心行为保证
//!
//! 1. **边沿触发（尊重手动覆盖）**：只在 Wi-Fi 观察状态实际变化（切换 SSID、连入/断开 Wi-Fi）、
//!    启动首次评估、或用户显式保存/点击「立即应用」时执行切换。若用户在同一个 Wi-Fi 下手动
//!    开关代理或切换模式，后台监听不会把用户的手动操作改回去。
//! 2. **防抖**：Wi-Fi 断开信号等待 `DISCONNECT_DEBOUNCE_MS`（1500ms）后再次探测，
//!    避免 2.4G/5G 漫游切换 AP 时误判断网。
//! 3. **关闭零开销**：总开关关闭时自动注销原生 WLAN 通知句柄并挂起等待配置变更信号，
//!    不轮询、不占 CPU。

use super::probe::{probe_wifi, WifiProbeSnapshot};
use crate::constants::paths;
use crate::desktop::kernel_service::runtime::{
    apply_proxy_settings, orchestrated_start_kernel, orchestrated_stop_kernel, ProxyOverrides,
};
use crate::desktop::kernel_service::status::is_kernel_running_ref;
use crate::desktop::utils::proxy_util::disable_system_proxy;
use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config_internal, db_save_app_config_internal, get_enhanced_storage,
};
use crate::shared::subscription::subscription_service::mode::toggle_proxy_mode_impl;
use crate::shared::system::kernel_state::KERNEL_STATE;
use singbox_core::model::wifi_proxy::{
    evaluate_wifi_policy, WifiDecision, WifiProbeState, WifiProxyAction, WifiProxyConfig,
    WifiStatus, WIFI_PROXY_STORAGE_KEY,
};
use std::sync::{LazyLock, RwLock};
use tauri::{AppHandle, Emitter};
use tokio::sync::{Mutex, Notify};
use tracing::{info, warn};

/// 前端订阅的 Wi-Fi 状态/切换结果事件名（与 `src/constants/events.ts` 对齐）。
pub const EVENT_WIFI_PROXY_STATUS_CHANGED: &str = "wifi-proxy-status-changed";

/// 事件驱动之外的低频兜底巡检间隔（应对 WlanSvc 重启、休眠唤醒、热插拔无线网卡）。
#[cfg(target_os = "windows")]
const FALLBACK_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);
/// 连接事件后的短暂稳定延迟（合并连续 ACM 回调）。
#[cfg(target_os = "windows")]
const CONNECT_SETTLE_DELAY: std::time::Duration = std::time::Duration::from_millis(400);
/// 断开事件后的防抖延迟（过滤 2.4G/5G 漫游瞬断）。
#[cfg(target_os = "windows")]
const DISCONNECT_DEBOUNCE_DELAY: std::time::Duration = std::time::Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq)]
enum ObservedWifiKey {
    Connected(String),
    Disconnected,
    Unavailable,
}

impl ObservedWifiKey {
    fn from_snapshot(snapshot: &WifiProbeSnapshot) -> Self {
        match (snapshot.state, snapshot.current_ssid.as_deref()) {
            (WifiProbeState::Connected, Some(ssid)) => Self::Connected(ssid.to_string()),
            (WifiProbeState::Disconnected, _) => Self::Disconnected,
            _ => Self::Unavailable,
        }
    }
}

#[derive(Debug, Default)]
struct MonitorRuntimeState {
    last_observed: Option<ObservedWifiKey>,
    last_applied_target: Option<String>,
    last_applied_ssid: Option<String>,
    last_error: Option<String>,
    #[cfg(target_os = "windows")]
    monitor_started: bool,
}

static MONITOR_STATE: LazyLock<RwLock<MonitorRuntimeState>> =
    LazyLock::new(|| RwLock::new(MonitorRuntimeState::default()));
static APPLY_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static CONFIG_CHANGED_NOTIFY: LazyLock<Notify> = LazyLock::new(Notify::new);

fn with_runtime_read<T>(f: impl FnOnce(&MonitorRuntimeState) -> T) -> T {
    let guard = MONITOR_STATE
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&guard)
}

fn with_runtime_write<T>(f: impl FnOnce(&mut MonitorRuntimeState) -> T) -> T {
    let mut guard = MONITOR_STATE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut guard)
}

fn derive_proxy_mode(system_proxy_enabled: bool, tun_enabled: bool) -> String {
    if tun_enabled {
        "tun".to_string()
    } else if system_proxy_enabled {
        "system".to_string()
    } else {
        "manual".to_string()
    }
}

/// 读取持久化的 Wi-Fi 自动切换策略（不存在时返回默认值）。
pub async fn load_wifi_proxy_config(app: &AppHandle) -> Result<WifiProxyConfig, String> {
    let storage = get_enhanced_storage(app)
        .await
        .map_err(|e| format!("初始化存储失败: {}", e))?;
    let loaded: Option<WifiProxyConfig> = storage
        .load_generic_config(WIFI_PROXY_STORAGE_KEY)
        .await
        .map_err(|e| format!("读取 Wi-Fi 自动切换配置失败: {}", e))?;
    Ok(loaded.unwrap_or_default().normalized())
}

/// 保存归一化后的 Wi-Fi 自动切换策略并通知后台监听循环。
pub async fn persist_wifi_proxy_config(
    app: &AppHandle,
    config: WifiProxyConfig,
) -> Result<WifiProxyConfig, String> {
    let normalized = config.normalized();
    let storage = get_enhanced_storage(app)
        .await
        .map_err(|e| format!("初始化存储失败: {}", e))?;
    storage
        .save_generic_config(WIFI_PROXY_STORAGE_KEY, &normalized)
        .await
        .map_err(|e| format!("保存 Wi-Fi 自动切换配置失败: {}", e))?;

    if !normalized.enabled {
        with_runtime_write(|state| {
            state.last_observed = None;
            state.last_applied_target = None;
            state.last_applied_ssid = None;
            state.last_error = None;
        });
    }

    CONFIG_CHANGED_NOTIFY.notify_one();
    Ok(normalized)
}

/// 组装包含当前探测快照与最近一次自动切换结果的 [`WifiStatus`]。
pub fn build_wifi_status(snapshot: WifiProbeSnapshot) -> WifiStatus {
    let (last_applied_target, last_applied_ssid, last_error) = with_runtime_read(|state| {
        (
            state.last_applied_target.clone(),
            state.last_applied_ssid.clone(),
            state.last_error.clone(),
        )
    });

    WifiStatus {
        state: snapshot.state,
        current_ssid: snapshot.current_ssid,
        saved_ssids: snapshot.saved_ssids,
        last_applied_target,
        last_applied_ssid,
        message: snapshot.message.or(last_error),
    }
}

/// 探测当前完整 Wi-Fi 状态（含已保存 Wi-Fi 列表，供前端展示）。
pub async fn query_current_wifi_status() -> WifiStatus {
    let snapshot = probe_wifi(true).await;
    build_wifi_status(snapshot)
}

/// 应用启动期门禁：若已启用 Wi-Fi 启停内核策略且当前 Wi-Fi 命中「关闭代理」，
/// 返回 `true` 通知启动链跳过 `auto_manage_kernel`，避免启动后立刻停核造成闪烁。
pub async fn should_suppress_kernel_autostart(app: &AppHandle) -> bool {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        false
    }

    #[cfg(target_os = "windows")]
    {
        let _guard = APPLY_LOCK.lock().await;
        let config = match load_wifi_proxy_config(app).await {
            Ok(cfg) => cfg,
            Err(err) => {
                warn!("启动期读取 Wi-Fi 策略失败，跳过启停门禁: {}", err);
                return false;
            }
        };

        if !config.enabled || config.action != WifiProxyAction::KernelPower {
            return false;
        }

        let snapshot = probe_wifi(false).await;
        let decision =
            evaluate_wifi_policy(&config, snapshot.state, snapshot.current_ssid.as_deref());
        if decision != WifiDecision::DisableProxy {
            return false;
        }

        let observed = ObservedWifiKey::from_snapshot(&snapshot);
        if let Err(err) = disable_system_proxy() {
            warn!("Wi-Fi 启动停核门禁清理系统代理失败: {}", err);
        }

        with_runtime_write(|state| {
            state.last_observed = Some(observed);
            state.last_applied_target = decision.as_target_label().map(str::to_string);
            state.last_applied_ssid = snapshot.current_ssid.clone();
            state.last_error = None;
        });

        info!(
            "当前 Wi-Fi ({:?}) 命中停核规则，启动期跳过自动拉起内核",
            snapshot.current_ssid
        );
        true
    }
}

/// 执行单次 Wi-Fi 策略求值与代理切换。
///
/// - `force = false`：边沿触发模式，仅在观察到的 Wi-Fi 状态变化时才动作；
/// - `force = true`：强制按当前 Wi-Fi 立即执行一次（用于用户保存配置或点击「立即应用」）。
pub async fn evaluate_and_apply(
    app: &AppHandle,
    force: bool,
    include_saved: bool,
    reason: &str,
) -> WifiStatus {
    let _guard = APPLY_LOCK.lock().await;
    let snapshot = probe_wifi(include_saved).await;

    let config = match load_wifi_proxy_config(app).await {
        Ok(cfg) => cfg,
        Err(err) => {
            warn!("读取 Wi-Fi 自动切换配置失败({}): {}", reason, err);
            with_runtime_write(|state| state.last_error = Some(err));
            return build_wifi_status(snapshot);
        }
    };

    if !config.enabled {
        return build_wifi_status(snapshot);
    }

    let observed = ObservedWifiKey::from_snapshot(&snapshot);
    if !force {
        let unchanged = with_runtime_read(|state| state.last_observed.as_ref() == Some(&observed));
        if unchanged {
            return build_wifi_status(snapshot);
        }
    }

    let decision = evaluate_wifi_policy(&config, snapshot.state, snapshot.current_ssid.as_deref());
    with_runtime_write(|state| {
        state.last_observed = Some(observed);
    });

    if decision == WifiDecision::NoChange {
        let status = build_wifi_status(snapshot);
        let _ = app.emit(EVENT_WIFI_PROXY_STATUS_CHANGED, &status);
        return status;
    }

    info!(
        "Wi-Fi 自动切换触发({})：state={:?}, ssid={:?}, action={:?}, decision={:?}",
        reason, snapshot.state, snapshot.current_ssid, config.action, decision
    );

    match execute_decision(app, &config, decision).await {
        Ok(()) => {
            with_runtime_write(|state| {
                state.last_applied_target = decision.as_target_label().map(str::to_string);
                state.last_applied_ssid = snapshot.current_ssid.clone();
                state.last_error = None;
            });
        }
        Err(err) => {
            warn!("Wi-Fi 自动切换执行失败({}): {}", reason, err);
            with_runtime_write(|state| {
                state.last_error = Some(err);
            });
        }
    }

    let status = build_wifi_status(snapshot);
    let _ = app.emit(EVENT_WIFI_PROXY_STATUS_CHANGED, &status);
    status
}

async fn execute_decision(
    app: &AppHandle,
    config: &WifiProxyConfig,
    decision: WifiDecision,
) -> Result<(), String> {
    match config.action {
        WifiProxyAction::ClashMode => apply_clash_mode_decision(app, config, decision).await,
        WifiProxyAction::KernelPower => apply_kernel_power_decision(app, decision).await,
        WifiProxyAction::SystemProxy => apply_system_proxy_decision(app, decision).await,
    }
}

async fn apply_clash_mode_decision(
    app: &AppHandle,
    config: &WifiProxyConfig,
    decision: WifiDecision,
) -> Result<(), String> {
    let target_mode = match decision {
        WifiDecision::EnableProxy => config.effective_proxy_clash_mode(),
        WifiDecision::DisableProxy => "direct",
        WifiDecision::NoChange => return Ok(()),
    };

    toggle_proxy_mode_impl(app.clone(), target_mode.to_string()).await?;
    if let Err(err) = crate::desktop::tray::refresh_runtime_state_from_backend(app, false).await {
        warn!("Wi-Fi 切换 clash_mode 后刷新托盘状态失败: {}", err);
    }
    Ok(())
}

async fn apply_kernel_power_decision(
    app: &AppHandle,
    decision: WifiDecision,
) -> Result<(), String> {
    match decision {
        WifiDecision::NoChange => Ok(()),
        WifiDecision::DisableProxy => {
            let running = is_kernel_running_ref(app).await.unwrap_or(false)
                || KERNEL_STATE.get_state().is_running();
            if running {
                let result = orchestrated_stop_kernel(app.clone()).await?;
                if !result
                    .get("success")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    let msg = result
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("按 Wi-Fi 策略停止内核失败");
                    return Err(msg.to_string());
                }
            } else if let Err(err) = disable_system_proxy() {
                warn!("内核已停止，Wi-Fi 清理系统代理失败: {}", err);
            }
            if let Err(err) =
                crate::desktop::tray::refresh_runtime_state_from_backend(app, true).await
            {
                warn!("Wi-Fi 停核后刷新托盘失败: {}", err);
            }
            Ok(())
        }
        WifiDecision::EnableProxy => {
            let running = is_kernel_running_ref(app).await.unwrap_or(false);
            if !running {
                if !paths::get_kernel_path().exists() {
                    return Err("未检测到 sing-box 内核文件，无法按 Wi-Fi 策略启动内核".to_string());
                }
                let result =
                    orchestrated_start_kernel(app.clone(), ProxyOverrides::default()).await?;
                if !result
                    .get("success")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    let msg = result
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("按 Wi-Fi 策略启动内核失败");
                    return Err(msg.to_string());
                }
            }
            if let Err(err) =
                crate::desktop::tray::refresh_runtime_state_from_backend(app, true).await
            {
                warn!("Wi-Fi 启核后刷新托盘失败: {}", err);
            }
            Ok(())
        }
    }
}

async fn apply_system_proxy_decision(
    app: &AppHandle,
    decision: WifiDecision,
) -> Result<(), String> {
    let target_enabled = match decision {
        WifiDecision::EnableProxy => true,
        WifiDecision::DisableProxy => false,
        WifiDecision::NoChange => return Ok(()),
    };

    let result = apply_proxy_settings(app.clone(), Some(target_enabled), None).await?;
    if !result
        .get("success")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        let msg = result
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("按 Wi-Fi 策略应用系统代理失败");
        return Err(msg.to_string());
    }

    let mut app_config = db_get_app_config_internal(app).await?;
    if app_config.system_proxy_enabled != target_enabled {
        app_config.system_proxy_enabled = target_enabled;
        app_config.proxy_mode =
            derive_proxy_mode(app_config.system_proxy_enabled, app_config.tun_enabled);
        db_save_app_config_internal(app_config, app).await?;
    }

    if let Err(err) = crate::desktop::tray::refresh_runtime_state_from_backend(app, true).await {
        warn!("Wi-Fi 切换系统代理后刷新托盘失败: {}", err);
    }
    Ok(())
}

/// 启动 Windows Wi-Fi 变更后台监听任务（幂等，只启动一次）。
pub async fn start_wifi_monitor(app: &AppHandle) {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
    }

    #[cfg(target_os = "windows")]
    {
        let already_started = with_runtime_write(|state| {
            if state.monitor_started {
                true
            } else {
                state.monitor_started = true;
                false
            }
        });
        if already_started {
            return;
        }

        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            run_windows_wifi_monitor_loop(app_handle).await;
        });
    }
}

#[cfg(target_os = "windows")]
async fn run_windows_wifi_monitor_loop(app: AppHandle) {
    use super::probe::{subscribe_wifi_notifications, WifiChangeSignal};
    use tokio::sync::mpsc;

    info!("Windows Wi-Fi 自动切换监听任务已启动");

    loop {
        let enabled = match load_wifi_proxy_config(&app).await {
            Ok(cfg) => cfg.enabled,
            Err(err) => {
                warn!("读取 Wi-Fi 自动切换配置失败，稍后重试: {}", err);
                tokio::time::sleep(FALLBACK_POLL_INTERVAL).await;
                continue;
            }
        };

        if !enabled {
            // 功能未开启：零轮询、不持有 WLAN 通知句柄，等待配置变更通知唤醒。
            CONFIG_CHANGED_NOTIFY.notified().await;
            continue;
        }

        // 启动或重新启用后执行一次初始求值（若启动期已由停核门禁处理过同 SSID，边沿触发会自动去重）。
        let _ = evaluate_and_apply(&app, false, false, "monitor-init").await;

        let (tx, mut rx) = mpsc::channel::<WifiChangeSignal>(8);
        let mut subscription = match subscribe_wifi_notifications(tx.clone()).await {
            Ok(sub) => {
                info!("已注册 Windows 原生 WLAN ACM 变更通知");
                Some(sub)
            }
            Err(err) => {
                warn!("注册 Windows WLAN 通知失败，降级为低频轮询: {}", err);
                None
            }
        };

        loop {
            tokio::select! {
                _ = CONFIG_CHANGED_NOTIFY.notified() => {
                    match load_wifi_proxy_config(&app).await {
                        Ok(cfg) if !cfg.enabled => {
                            info!("Wi-Fi 自动切换已关闭，暂停 WLAN 监听");
                            break;
                        }
                        _ => {}
                    }
                }
                maybe_signal = rx.recv() => {
                    let Some(signal) = maybe_signal else {
                        break;
                    };
                    // 合并短时间内连续到达的多个 ACM 通知。
                    let mut latest = signal;
                    while let Ok(next) = rx.try_recv() {
                        latest = next;
                    }
                    let delay = match latest {
                        WifiChangeSignal::Disconnected => DISCONNECT_DEBOUNCE_DELAY,
                        WifiChangeSignal::Connected | WifiChangeSignal::TopologyChanged => CONNECT_SETTLE_DELAY,
                    };
                    tokio::time::sleep(delay).await;
                    while rx.try_recv().is_ok() {}
                    let _ = evaluate_and_apply(&app, false, false, "wlan-notification").await;
                }
                _ = tokio::time::sleep(FALLBACK_POLL_INTERVAL) => {
                    // 若此前注册通知失败（例如 WlanSvc 尚未就绪或刚插入 USB 无线网卡），尝试补注册。
                    if subscription.is_none() {
                        if let Ok(sub) = subscribe_wifi_notifications(tx.clone()).await {
                            info!("Windows WLAN 通知重连成功");
                            subscription = Some(sub);
                        }
                    }
                    let _ = evaluate_and_apply(&app, false, false, "fallback-poll").await;
                }
            }
        }

        if let Some(sub) = subscription {
            sub.close().await;
        }
    }
}
