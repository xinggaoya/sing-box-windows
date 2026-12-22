//! Windows 启动器服务实现汇总。

pub mod elevate;
pub mod helper;
pub mod log;
pub mod registry;
pub mod scm;
pub mod service_main;
pub mod session_launch;

use super::model::{
    compute_status, LauncherServiceStatus, SpecialMode, ARG_INSTALL, ARG_UNINSTALL,
};
use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config_internal, save_startup_preferences_sync, startup_preferences_path,
};
use tauri_plugin_autostart::ManagerExt;

/// 分流执行服务入口或提权 helper 模式。
pub fn run_special_mode(mode: SpecialMode) -> i32 {
    match mode {
        SpecialMode::Service => service_main::run_service_dispatcher(),
        SpecialMode::Install { sid, exe, prefs } => helper::run_install(&sid, &exe, &prefs),
        SpecialMode::Uninstall { sid, if_registered } => helper::run_uninstall(&sid, if_registered),
    }
}

/// 按 64 KiB 分块计算文件 SHA-256（十六进制小写）。
pub fn file_sha256_hex(path: &std::path::Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Some(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// 在独立隐藏进程中延迟删除目录（替代 `MoveFileExW(MOVEFILE_DELAY_UNTIL_REBOOT)`，
/// 避免服务卸载后又立即重装时，重启把新拷贝的服务 exe 误删）。
pub fn spawn_delayed_dir_cleanup(dir: &std::path::Path, delay_secs: u32) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const DETACHED_PROCESS: u32 = 0x0000_0008;

    let cmd_arg = format!(
        "\"ping -n {n} 127.0.0.1 >nul & rmdir /s /q \"{dir}\"\"",
        n = delay_secs.saturating_add(1),
        dir = dir.display()
    );
    if let Err(err) = Command::new("cmd.exe")
        .args(["/d", "/s", "/c"])
        .raw_arg(cmd_arg)
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .spawn()
    {
        log::log_line(
            "WARN",
            &format!("启动延迟目录清理进程失败 dir={:?}: {}", dir, err),
        );
    }
}

/// 查询当前用户的启动器服务状态（非提权可读）。
pub fn query_status<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
) -> Result<LauncherServiceStatus, String> {
    let sid = session_launch::current_user_sid()?;
    let (service_installed, service_running) = scm::query_service_state();
    let service_exe_exists = scm::service_exe_path().map(|p| p.exists()).unwrap_or(false);
    let installed_version = registry::read_installed_version();
    let installed_exe_sha256 = registry::read_installed_exe_sha256();
    let user_entry = registry::read_user_entry(&sid);
    let current_exe_path = std::env::current_exe().ok();
    let current_exe_sha256 = current_exe_path.as_deref().and_then(file_sha256_hex);
    let current_exe = current_exe_path.map(|p| p.to_string_lossy().to_string());

    Ok(compute_status(
        true,
        service_installed,
        service_running,
        service_exe_exists,
        user_entry.as_ref().map(|e| e.exe_path.as_str()),
        current_exe.as_deref(),
        installed_version.as_deref(),
        env!("CARGO_PKG_VERSION"),
        installed_exe_sha256.as_deref(),
        current_exe_sha256.as_deref(),
    ))
}

/// 启用（或修复/升级）当前用户的启动器服务，成功后移除 HKCU Run 项。
pub async fn enable_for_current_user<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<(), String> {
    let sid = session_launch::current_user_sid()?;
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("获取当前程序路径失败: {}", e))?
        .to_string_lossy()
        .to_string();
    let prefs_path = startup_preferences_path(app).to_string_lossy().to_string();

    // 在拉起提权 helper 之前先刷一次偏好文件，保证 tun_enabled 等字段最新。
    if let Ok(config) = db_get_app_config_internal(app).await {
        if let Err(err) = save_startup_preferences_sync(app, &config) {
            tracing::warn!(
                "启用启动器服务前刷新 startup_preferences.json 失败: {}",
                err
            );
        }
    }

    let args = vec![
        ARG_INSTALL.to_string(),
        "--sid".to_string(),
        sid,
        "--exe".to_string(),
        current_exe.clone(),
        "--prefs".to_string(),
        prefs_path,
    ];
    elevate::run_elevated_self_and_wait(&args).await?;

    // 与 HKCU Run 项互斥：服务启用成功后立即移除 Run 项。
    match app.autolaunch().disable() {
        Ok(()) => tracing::info!("启用启动器服务后已移除 HKCU Run 项"),
        Err(err) => tracing::warn!("启用启动器服务后移除 HKCU Run 项失败: {}", err),
    }

    Ok(())
}

/// 停用当前用户的启动器服务，若 `auto_start_app == true` 则恢复 HKCU Run 项。
pub async fn disable_for_current_user<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<(), String> {
    let sid = session_launch::current_user_sid()?;
    let args = vec![ARG_UNINSTALL.to_string(), "--sid".to_string(), sid];
    elevate::run_elevated_self_and_wait(&args).await?;

    let should_restore_run = db_get_app_config_internal(app)
        .await
        .map(|cfg| cfg.auto_start_app)
        .unwrap_or(false);
    if should_restore_run {
        match app.autolaunch().enable() {
            Ok(()) => tracing::info!("停用启动器服务后已恢复 HKCU Run 项（auto_start_app=true）"),
            Err(err) => tracing::warn!("停用启动器服务后恢复 HKCU Run 项失败: {}", err),
        }
    } else {
        tracing::info!("停用启动器服务：auto_start_app=false，不恢复 HKCU Run 项");
    }

    Ok(())
}

/// 启动后收尾：
/// 1. 刷新一次 `startup_preferences.json`（补齐 `tun_enabled`）；
/// 2. 若已提权、当前用户已注册、且 `needs_upgrade == true`，静默升级服务拷贝。
///    不自动修复 `exe_path_matches == false`，交给 UI 修复按钮。
pub async fn on_app_started<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    if let Ok(config) = db_get_app_config_internal(app).await {
        if let Err(err) = save_startup_preferences_sync(app, &config) {
            tracing::warn!("启动时刷新 startup_preferences.json 失败: {}", err);
        }
    }

    if !crate::desktop::system::elevation::is_elevated() {
        return;
    }

    let status = match query_status(app) {
        Ok(status) => status,
        Err(err) => {
            tracing::warn!("启动时查询启动器服务状态失败: {}", err);
            return;
        }
    };

    if status.registered_for_current_user && status.needs_upgrade && status.exe_path_matches {
        tracing::info!(
            "检测到启动器服务需要升级（已安装 {:?} -> 当前 {}），已提权状态下静默更新",
            status.installed_version,
            env!("CARGO_PKG_VERSION")
        );
        if let Err(err) = enable_for_current_user(app).await {
            tracing::warn!("静默升级启动器服务失败: {}", err);
        }
    }
}
