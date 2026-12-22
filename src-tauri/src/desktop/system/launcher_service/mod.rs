//! Windows 高优先级开机启动（启动器服务，参考 Wallpaper Engine 架构）。
//!
//! 职责边界：
//! - 服务只负责在用户登录（`WTS_SESSION_LOGON`）时把 GUI 拉进会话；
//! - 内核仍由 GUI 托管（不做 TUN-11 的 B2 服务托管内核）；
//! - 提权规则跟随 `startup_preferences.json` 的 `tun_enabled`；
//! - 服务二进制是主程序 exe 的一份拷贝，放在受保护的
//!   `%ProgramFiles%\sing-box-windows-launcher\` 目录下，以 LocalSystem 运行。
//!
//! 非 Windows 桌面平台仍注册同名 Tauri 命令以保持桌面命令集一致：
//! `launcher_service_status` 返回 `supported = false`，其余返回 `Err("unsupported")`。

pub mod model;

#[cfg(target_os = "windows")]
mod windows;

pub use model::LauncherServiceStatus;

/// 在 `main.rs` 里、`app_lib::run()` 之前分流 CLI 特殊模式。
///
/// 返回 `Some(exit_code)` 表示已作为服务或提权 helper 执行完毕，调用方应直接
/// `std::process::exit(exit_code)`，绝不能再进入 Tauri / single-instance 插件。
pub fn run_special_mode_if_requested() -> Option<i32> {
    #[cfg(target_os = "windows")]
    {
        let args: Vec<String> = std::env::args().collect();
        match model::parse_special_mode(&args) {
            Ok(Some(mode)) => Some(windows::run_special_mode(mode)),
            Ok(None) => None,
            Err(err) => {
                windows::log::log_line("ERROR", &format!("解析特殊启动参数失败: {}", err));
                Some(model::EXIT_BAD_ARGS)
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// 后端启动完成后（存储已初始化）执行的收尾逻辑。
///
/// 1. 用当前配置刷新一次 `startup_preferences.json`，确保 `tun_enabled` 已写入；
/// 2. 若当前进程已提权、本用户已注册服务、且 `needs_upgrade` 为真，静默升级服务拷贝。
///    注意：`exe_path_matches == false` 时不自动修复，交由 UI「修复」按钮触发。
pub async fn on_app_started<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    #[cfg(target_os = "windows")]
    {
        windows::on_app_started(app).await;
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
    }
}

/// 查询当前用户的启动器服务状态。
#[tauri::command]
pub async fn launcher_service_status(
    app: tauri::AppHandle,
) -> Result<LauncherServiceStatus, String> {
    #[cfg(target_os = "windows")]
    {
        windows::query_status(&app)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Ok(LauncherServiceStatus::unsupported())
    }
}

/// 为当前用户启用（或修复/升级）高优先级开机启动服务，并移除 HKCU Run 项。
#[tauri::command]
pub async fn launcher_service_enable(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows::enable_for_current_user(&app).await
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported".to_string())
    }
}

/// 为当前用户停用高优先级开机启动服务，若 `auto_start_app` 为真则恢复 HKCU Run 项。
#[tauri::command]
pub async fn launcher_service_disable(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows::disable_for_current_user(&app).await
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Err("unsupported".to_string())
    }
}
