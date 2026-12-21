//! Windows SCM 服务主循环（`--launcher-service`）。

use super::super::model::{
    next_retry_delay, should_prune, EXIT_OK, EXIT_SCM_FAILED, PRUNE_GRACE_SECS, SERVICE_NAME,
};
use super::{log, registry, scm, session_launch};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
    ServiceType, SessionChangeReason,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

define_windows_service!(ffi_service_main, service_main);

const EARLY_BOOT_RESCAN_MS: u64 = 180_000;

enum ServiceEvent {
    Stop,
    SessionLogon(u32),
    SessionLogoff(u32),
}

fn to_wide_null(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 安排文件或目录在下次重启时删除。
pub fn schedule_delete_on_reboot(path: &Path) {
    let wide = to_wide_null(&path.to_string_lossy());
    // SAFETY: `wide` 为 NUL 结尾宽字符串；`lpNewFileName` 为 null 表示重启时删除。
    unsafe {
        let _ = MoveFileExW(
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        );
    }
}

/// 清理已卸载用户的失效注册。若清理后无任何注册用户，返回 `true` 表示应自卸载。
fn prune_stale_users_and_check_empty() -> bool {
    let entries = registry::list_user_entries();
    let missing: Vec<(String, String)> = entries
        .into_iter()
        .filter_map(|(sid, entry)| {
            if !Path::new(&entry.exe_path).exists() {
                Some((sid, entry.exe_path))
            } else {
                None
            }
        })
        .collect();

    if !missing.is_empty() {
        log::log_line(
            "INFO",
            &format!(
                "发现 {} 条注册的 exe 不存在，{}s 后复核",
                missing.len(),
                PRUNE_GRACE_SECS
            ),
        );
        std::thread::sleep(Duration::from_secs(PRUNE_GRACE_SECS));

        for (sid, exe_path) in missing {
            let exists_after = Path::new(&exe_path).exists();
            if should_prune(false, exists_after) {
                log::log_line(
                    "INFO",
                    &format!("清理失效用户注册 sid={} exe={}", sid, exe_path),
                );
                let _ = registry::delete_user_entry(&sid);
            }
        }
    }

    !registry::has_any_user_entries()
}

/// 无任何已注册用户时执行自卸载（MSI 卸载无 hook 的兜底）。
fn self_uninstall() {
    log::log_line("INFO", "无已注册用户，启动器服务执行自卸载");
    let _ = registry::delete_base_key();
    if let Ok(exe) = scm::service_exe_path() {
        schedule_delete_on_reboot(&exe);
    }
    if let Ok(dir) = scm::service_install_dir() {
        schedule_delete_on_reboot(&dir);
    }
    if let Err(err) = scm::delete_self_service() {
        log::log_line("WARN", &format!("自卸载 DeleteService 失败: {}", err));
    }
}

fn spawn_launch_if_needed(handled: Arc<Mutex<HashSet<u32>>>, session_id: u32) {
    let should_run = {
        let Ok(mut set) = handled.lock() else {
            return;
        };
        set.insert(session_id)
    };
    if !should_run {
        return;
    }

    std::thread::spawn(move || {
        if prune_stale_users_and_check_empty() {
            self_uninstall();
            return;
        }
        let mut attempt = 0usize;
        loop {
            let outcome = session_launch::launch_for_session(session_id);
            match next_retry_delay(&outcome, attempt) {
                Some(delay_secs) => {
                    log::log_line(
                        "INFO",
                        &format!(
                            "session={} 第 {} 次重试将在 {}s 后进行",
                            session_id,
                            attempt + 1,
                            delay_secs
                        ),
                    );
                    std::thread::sleep(Duration::from_secs(delay_secs));
                    attempt += 1;
                }
                None => break,
            }
        }
    });
}

fn service_main(_arguments: Vec<OsString>) {
    if let Err(err) = run_service() {
        log::log_line("ERROR", &format!("启动器服务运行出错: {}", err));
    }
}

fn run_service() -> Result<(), String> {
    let (tx, rx) = mpsc::channel::<ServiceEvent>();
    let tx_handler = tx.clone();

    let status_handle = service_control_handler::register(
        SERVICE_NAME,
        move |control_event| -> ServiceControlHandlerResult {
            match control_event {
                ServiceControl::Stop | ServiceControl::Shutdown => {
                    let _ = tx_handler.send(ServiceEvent::Stop);
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                ServiceControl::SessionChange(param) => {
                    let session_id = param.notification.session_id;
                    match param.reason {
                        SessionChangeReason::SessionLogon => {
                            let _ = tx_handler.send(ServiceEvent::SessionLogon(session_id));
                        }
                        SessionChangeReason::SessionLogoff => {
                            let _ = tx_handler.send(ServiceEvent::SessionLogoff(session_id));
                        }
                        _ => {}
                    }
                    ServiceControlHandlerResult::NoError
                }
                _ => ServiceControlHandlerResult::NotImplemented,
            }
        },
    )
    .map_err(|e| format!("注册服务控制处理器失败: {}", e))?;

    let set_status = |state: ServiceState| {
        let controls_accepted = if state == ServiceState::Running {
            ServiceControlAccept::STOP
                | ServiceControlAccept::SHUTDOWN
                | ServiceControlAccept::SESSION_CHANGE
        } else {
            ServiceControlAccept::empty()
        };
        let status = ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        };
        let _ = status_handle.set_service_status(status);
    };

    set_status(ServiceState::Running);
    log::log_line("INFO", "启动器服务已进入 Running 状态");

    if prune_stale_users_and_check_empty() {
        self_uninstall();
        set_status(ServiceState::Stopped);
        return Ok(());
    }

    let handled_sessions: Arc<Mutex<HashSet<u32>>> = Arc::new(Mutex::new(HashSet::new()));

    // 开机早期补扫已登录会话（应对自动登录比服务先完成的竞态）。
    // SAFETY: `GetTickCount64` 无副作用且线程安全。
    let uptime_ms = unsafe { GetTickCount64() };
    if uptime_ms < EARLY_BOOT_RESCAN_MS {
        for session_id in session_launch::active_session_ids() {
            log::log_line(
                "INFO",
                &format!("开机早期补扫活跃会话 session={}", session_id),
            );
            spawn_launch_if_needed(Arc::clone(&handled_sessions), session_id);
        }
    }

    for event in rx {
        match event {
            ServiceEvent::Stop => {
                log::log_line("INFO", "收到 Stop/Shutdown 控制事件，服务退出");
                break;
            }
            ServiceEvent::SessionLogon(session_id) => {
                log::log_line("INFO", &format!("收到 SessionLogon session={}", session_id));
                spawn_launch_if_needed(Arc::clone(&handled_sessions), session_id);
            }
            ServiceEvent::SessionLogoff(session_id) => {
                if let Ok(mut set) = handled_sessions.lock() {
                    set.remove(&session_id);
                }
            }
        }
    }

    set_status(ServiceState::Stopped);
    Ok(())
}

/// SCM 分发入口。
pub fn run_service_dispatcher() -> i32 {
    match service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
        Ok(()) => EXIT_OK,
        Err(err) => {
            log::log_line("ERROR", &format!("service_dispatcher::start 失败: {}", err));
            EXIT_SCM_FAILED
        }
    }
}
