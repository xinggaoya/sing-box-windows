//! 主窗口创建、显隐、关闭与托盘后台模式

use super::super::model::{events, TrayCloseBehavior, TrayNavigatePayload};
use super::runtime_state::{refresh_runtime_state_from_backend, with_state_read, with_state_write};

use std::sync::OnceLock;
use std::thread::ThreadId;

use tauri::{AppHandle, Emitter, Manager, WebviewWindow, WebviewWindowBuilder};
use tracing::warn;

/// 应用主线程（事件循环所在线程）的 id。
///
/// **`WebviewWindowBuilder::build()` 只能在事件循环所在线程调用。**
/// 在其他线程创建 WebView 时，tao 会把任务投递回主线程并等待，
/// 而若该线程本身正被主线程以 `join()` 等待，两边就互相等待 —— 主线程永久卡死：
/// 窗口不出现、托盘不再响应、右键菜单也弹不出来（主线程不再处理
/// `Shell_NotifyIcon` 的消息）。
static MAIN_THREAD_ID: OnceLock<ThreadId> = OnceLock::new();

/// 记录主线程 id。必须在 `run()` 的第一行调用（此时仍在主线程）。
pub fn mark_main_thread() {
    let _ = MAIN_THREAD_ID.set(std::thread::current().id());
}

fn is_main_thread() -> bool {
    MAIN_THREAD_ID
        .get()
        .map(|id| *id == std::thread::current().id())
        .unwrap_or(false)
}

pub(super) fn create_main_window(app: &AppHandle) -> Result<(), String> {
    let window_config = app
        .config()
        .app
        .windows
        .iter()
        .find(|config| config.label == "main")
        .cloned()
        .ok_or_else(|| "未找到主窗口配置".to_string())?;

    // 只在主线程调用（由 `show_main_window_on_main` 保证）。
    WebviewWindowBuilder::from_config(app, &window_config)
        .map_err(|e| format!("创建主窗口构建器失败: {}", e))?
        .build()
        .map(|_| ())
        .map_err(|e| format!("重建主窗口失败: {}", e))
}

pub(super) fn ensure_main_window(app: &AppHandle) -> Result<(WebviewWindow, bool), String> {
    if let Some(window) = app.get_webview_window("main") {
        return Ok((window, false));
    }

    create_main_window(app)?;
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "重建主窗口后未找到实例".to_string())?;
    Ok((window, true))
}

/// 显示（必要时重建）主窗口。
///
/// 托盘事件与窗口事件本来就跑在主线程；而 `tray_show_main_window` 这类
/// async 命令在 tokio 线程执行 —— 后者必须把整段「建窗 + 显示 + 聚焦」
/// 调度回主线程，不能在这里建窗，更不能等主线程。
pub fn show_main_window(app: &AppHandle, emit_events: bool) -> Result<(), String> {
    if is_main_thread() {
        return show_main_window_on_main(app, emit_events);
    }

    let app_handle = app.clone();
    app_handle
        .clone()
        .run_on_main_thread(move || {
            if let Err(err) = show_main_window_on_main(&app_handle, emit_events) {
                warn!("恢复主窗口失败: {}", err);
            }
        })
        .map_err(|e| format!("调度主窗口恢复失败: {}", e))
}

/// 把「显示（必要时重建）主窗口」投递到事件循环任务队列，不阻塞当前线程。
///
/// 用于运行在 Win32 同步消息回调里的入口（如 single-instance 的 `WM_COPYDATA`）。
/// `show_main_window` 在主线程上会直接建窗，而在跨进程 `SendMessage` 的处理栈里
/// 创建 WebView2 会卡死在嵌套消息泵上，主线程永久卡住（窗口不出现、托盘无响应）。
/// 新线程只负责调用 `run_on_main_thread` 经事件循环代理排队，绝不 `join()` 主线程。
pub fn defer_show_main_window(app: &AppHandle, emit_events: bool) {
    let app_handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name("show-main-window".into())
        .spawn(move || {
            if let Err(err) = show_main_window(&app_handle, emit_events) {
                warn!("调度恢复主窗口失败: {}", err);
            }
        });
    if let Err(err) = spawned {
        warn!("创建恢复主窗口线程失败: {}", err);
    }
}

fn show_main_window_on_main(app: &AppHandle, emit_events: bool) -> Result<(), String> {
    let (main_window, recreated) = ensure_main_window(app)?;

    let _ = main_window.unminimize();
    main_window
        .show()
        .map_err(|e| format!("显示主窗口失败: {}", e))?;
    main_window
        .set_focus()
        .map_err(|e| format!("聚焦主窗口失败: {}", e))?;

    with_state_write(|state| {
        state.set_window_visible(true);
        state.keep_alive_without_windows = false;
        state.allow_app_exit = false;
        if !recreated {
            state.pending_restore_route = None;
        }
    });

    if emit_events {
        let route = with_state_read(|state| state.last_visible_route.clone());
        let route = if route.trim().is_empty() {
            "/".to_string()
        } else {
            route
        };

        let _ = app.emit(events::ACTION_SHOW_WINDOW, ());
        if recreated {
            with_state_write(|state| {
                state.set_pending_restore_route(&route);
            });
        } else {
            let _ = app.emit(
                events::ACTION_NAVIGATE_LAST_ROUTE,
                TrayNavigatePayload { path: route },
            );
        }
    }

    Ok(())
}

pub fn hide_main_window(app: &AppHandle, emit_events: bool) -> Result<(), String> {
    let main_window = app
        .get_webview_window("main")
        .ok_or_else(|| "未找到主窗口".to_string())?;

    main_window
        .hide()
        .map_err(|e| format!("隐藏主窗口失败: {}", e))?;

    with_state_write(|state| {
        state.set_window_visible(false);
        state.allow_app_exit = false;
    });

    if emit_events {
        let _ = app.emit(events::ACTION_HIDE_WINDOW, ());
    }

    refresh_runtime_state_in_background(app);

    Ok(())
}

pub fn close_main_window(app: &AppHandle) -> Result<(), String> {
    match with_state_read(|state| state.close_behavior) {
        TrayCloseBehavior::Hide => hide_main_window(app, true),
        TrayCloseBehavior::Lightweight => destroy_main_window_for_tray(app),
    }
}

pub fn enter_startup_background_mode(app: &AppHandle, lightweight: bool) -> Result<(), String> {
    if !lightweight {
        return hide_main_window(app, false);
    }

    destroy_main_window_for_tray(app)
}

pub fn consume_pending_restore_route() -> Option<TrayNavigatePayload> {
    with_state_write(|state| {
        state
            .take_pending_restore_route()
            .map(|path| TrayNavigatePayload { path })
    })
}

pub fn should_prevent_exit() -> bool {
    with_state_read(|state| state.keep_alive_without_windows && !state.allow_app_exit)
}

pub(super) fn destroy_main_window_for_tray(app: &AppHandle) -> Result<(), String> {
    let main_window = app
        .get_webview_window("main")
        .ok_or_else(|| "未找到主窗口".to_string())?;
    let route = with_state_read(|state| state.last_visible_route.clone());

    with_state_write(|state| {
        state.set_window_visible(false);
        state.keep_alive_without_windows = true;
        state.allow_app_exit = false;
        state.set_pending_restore_route(&route);
    });

    if let Err(err) = main_window.destroy() {
        with_state_write(|state| {
            state.keep_alive_without_windows = false;
        });
        return Err(format!("销毁主窗口失败: {}", err));
    }

    refresh_runtime_state_in_background(app);

    Ok(())
}

pub(super) fn refresh_runtime_state_in_background(app: &AppHandle) {
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = refresh_runtime_state_from_backend(&app_handle, true).await {
            warn!("窗口关闭后刷新托盘运行态失败: {}", err);
        }
    });
}
