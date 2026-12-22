//! 启动器服务的纯逻辑模型与跨平台可测函数。

use serde::Serialize;
use singbox_core::model::StartupPreferences;
use ts_rs::TS;

/// Windows 服务名。
pub const SERVICE_NAME: &str = "SingBoxWindowsLauncher";
/// Windows 服务显示名。
pub const SERVICE_DISPLAY_NAME: &str = "sing-box-windows Launcher";
/// Windows 服务描述（中英双语）。
pub const SERVICE_DESCRIPTION: &str =
    "在用户登录时高优先级启动 sing-box-windows / Starts sing-box-windows early at user logon.";
/// 受保护的服务安装目录名（与 MSI 默认目录 `sing-box-windows` 区分开）。
pub const SERVICE_INSTALL_DIR_NAME: &str = "sing-box-windows-launcher";
/// 服务拷贝可执行文件名。
pub const SERVICE_EXE_NAME: &str = "sing-box-windows-launcher.exe";
/// HKLM 注册表路径（普通用户可读）。
pub const REG_BASE_KEY: &str = r"SOFTWARE\cn.moncn.singbox\LauncherService";
/// HKLM 子键：记录服务拷贝的版本号。
pub const REG_VALUE_INSTALLED_VERSION: &str = "InstalledVersion";
/// HKLM 子键：记录服务拷贝 exe 的 SHA-256（十六进制小写）。
pub const REG_VALUE_INSTALLED_EXE_SHA256: &str = "InstalledExeSha256";
/// HKLM 子键：各用户注册信息容器。
pub const REG_SUBKEY_USERS: &str = "Users";
/// HKLM 用户子键：注册时 GUI 的 exe 路径。
pub const REG_VALUE_EXE_PATH: &str = "ExePath";
/// HKLM 用户子键：用户 `startup_preferences.json` 路径。
pub const REG_VALUE_PREFERENCES_PATH: &str = "PreferencesPath";

/// 服务入口 CLI 参数。
pub const ARG_SERVICE: &str = "--launcher-service";
/// 安装/升级 helper CLI 参数。
pub const ARG_INSTALL: &str = "--launcher-service-install";
/// 卸载 helper CLI 参数。
pub const ARG_UNINSTALL: &str = "--launcher-service-uninstall";
/// 服务拉起 GUI 时附加的标记参数。
pub const ARG_LAUNCHED_BY_SERVICE: &str = "--launched-by-service";
/// GUI 自启标记参数（与 `tauri_plugin_autostart` 保持一致）。
pub const ARG_AUTOSTART: &str = "--autostart";
/// 用户拒绝 UAC 授权时返回的稳定错误码（供前端识别为 info 提示）。
pub const ERR_UAC_CANCELLED: &str = "LAUNCHER_SERVICE_UAC_CANCELLED";

/// Helper 退出码约定。
pub const EXIT_OK: i32 = 0;
pub const EXIT_BAD_ARGS: i32 = 2;
pub const EXIT_COPY_FAILED: i32 = 3;
pub const EXIT_SCM_FAILED: i32 = 4;
pub const EXIT_REGISTRY_FAILED: i32 = 5;
pub const EXIT_OTHER: i32 = 6;

/// `main.rs` 识别的特殊启动模式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecialMode {
    Service,
    Install {
        sid: String,
        exe: String,
        prefs: String,
    },
    Uninstall {
        sid: String,
        if_registered: bool,
    },
}

/// 解析命令行参数中的启动器服务特殊模式。
///
/// 约定：
/// - `args[0]` 为可执行文件路径（跳过）；
/// - 只要包含 `--launcher-service` / `--launcher-service-install` /
///   `--launcher-service-uninstall` 之一，就进入对应模式；
/// - 未包含任何特殊标记时返回 `Ok(None)`，正常启动 GUI。
pub fn parse_special_mode(args: &[String]) -> Result<Option<SpecialMode>, String> {
    let tail = if args.is_empty() { &[] } else { &args[1..] };

    if tail.iter().any(|a| a == ARG_SERVICE) {
        return Ok(Some(SpecialMode::Service));
    }

    if tail.iter().any(|a| a == ARG_INSTALL) {
        let sid = require_flag_value(tail, "--sid")?;
        let exe = require_flag_value(tail, "--exe")?;
        let prefs = require_flag_value(tail, "--prefs")?;
        return Ok(Some(SpecialMode::Install { sid, exe, prefs }));
    }

    if tail.iter().any(|a| a == ARG_UNINSTALL) {
        let sid = require_flag_value(tail, "--sid")?;
        let if_registered = tail.iter().any(|a| a == "--if-registered");
        return Ok(Some(SpecialMode::Uninstall { sid, if_registered }));
    }

    Ok(None)
}

fn require_flag_value(args: &[String], flag: &str) -> Result<String, String> {
    let pos = args
        .iter()
        .position(|a| a == flag)
        .ok_or_else(|| format!("缺少参数 {}", flag))?;
    let val = args
        .get(pos + 1)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("参数 {} 缺少取值", flag))?;
    Ok(val.to_string())
}

/// 构造 `CreateProcessAsUserW` 使用的带引号 GUI 命令行。
pub fn build_gui_command_line(exe: &str) -> String {
    let trimmed = exe.trim().trim_matches('"');
    format!(
        "\"{}\" {} {}",
        trimmed, ARG_AUTOSTART, ARG_LAUNCHED_BY_SERVICE
    )
}

/// 去掉 Windows extended-length 路径前缀（`\\?\`）并规范化用于比较。
pub fn normalize_windows_path(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    let without_prefix = if let Some(rest) = trimmed.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", rest)
    } else if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        trimmed.to_string()
    };
    without_prefix.replace('/', r"\").to_ascii_lowercase()
}

/// 不区分大小写且忽略 `\\?\` 前缀比较两个 Windows 路径。
pub fn paths_equal_ignore_case(a: &str, b: &str) -> bool {
    normalize_windows_path(a) == normalize_windows_path(b)
}

/// 登录会话拉起决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchDecision {
    Skip(&'static str),
    Launch { elevated: bool },
}

/// 根据注册状态、用户偏好、exe 存在性与去重结果决定是否拉起 GUI。
///
/// 偏好文件缺失或解析失败时（`prefs == None`）按默认值处理：
/// `auto_start_app = true, tun_enabled = false`（普通权限拉起）。
pub fn decide_launch(
    registered: bool,
    prefs: Option<&StartupPreferences>,
    exe_exists: bool,
    already_running: bool,
) -> LaunchDecision {
    if !registered {
        return LaunchDecision::Skip("not-registered");
    }
    if let Some(p) = prefs {
        if !p.auto_start_app {
            return LaunchDecision::Skip("auto-start-disabled");
        }
    }
    if !exe_exists {
        return LaunchDecision::Skip("exe-missing");
    }
    if already_running {
        return LaunchDecision::Skip("already-running");
    }
    let elevated = prefs.map(|p| p.tun_enabled).unwrap_or(false);
    LaunchDecision::Launch { elevated }
}

/// 清理失效注册前等待的宽限时间（秒），避免升级覆盖的短暂窗口误删。
pub const PRUNE_GRACE_SECS: u64 = 30;

/// 是否应当清理某条用户注册记录。
///
/// 只有当 `ExePath` 首次检查不存在且宽限期后复核仍不存在时才清理。
/// （不能要求父目录也不存在，因为 `%LOCALAPPDATA%\sing-box-windows` 同时是工作目录，
/// 卸载时通常会保留 logs/ / sing-box/ / update.exe。）
pub fn should_prune(exe_exists_now: bool, exe_exists_after_grace: bool) -> bool {
    !exe_exists_now && !exe_exists_after_grace
}

/// 映射 helper 进程退出码为可读错误文案。
pub fn describe_helper_exit_code(code: u32) -> String {
    match code as i32 {
        EXIT_BAD_ARGS => "启动器服务参数无效".to_string(),
        EXIT_COPY_FAILED => "复制启动器服务程序到 Program Files 失败".to_string(),
        EXIT_SCM_FAILED => "操作 Windows 服务管理器（SCM）失败".to_string(),
        EXIT_REGISTRY_FAILED => "写入或删除启动器服务注册表信息失败".to_string(),
        _ => format!("启动器服务 helper 执行失败（退出码 {}）", code),
    }
}

/// 暴露给前端的启动器服务状态。
#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[ts(
    export,
    export_to = "../../src/types/generated/LauncherServiceStatus.ts"
)]
pub struct LauncherServiceStatus {
    pub supported: bool,
    pub service_installed: bool,
    pub service_running: bool,
    pub registered_for_current_user: bool,
    pub exe_path_matches: bool,
    pub installed_version: Option<String>,
    pub needs_upgrade: bool,
}

impl LauncherServiceStatus {
    pub fn unsupported() -> Self {
        Self {
            supported: false,
            service_installed: false,
            service_running: false,
            registered_for_current_user: false,
            exe_path_matches: false,
            installed_version: None,
            needs_upgrade: false,
        }
    }
}

/// 服务拉起 GUI 后观察其存活的秒数。
pub const LAUNCH_WATCH_SECS: u64 = 60;
/// 拉起失败或早期非零退出时的重试退避（秒）。
pub const LAUNCH_RETRY_DELAYS_SECS: [u64; 3] = [10, 20, 30];

/// 单次尝试拉起 GUI 的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchOutcome {
    Skipped,
    Failed,
    Running,
    ExitedEarly(u32),
}

/// 根据单次拉起结果与当前重试下标（首轮结束后为 0）返回下一次重试等待秒数。
///
/// 仅在 `Failed`（`CreateProcessAsUserW` 失败）或 `ExitedEarly(code != 0)` 时重试；
/// `ExitedEarly(0)` 视为正常退出（例如单实例转发），不再重试。
pub fn next_retry_delay(outcome: &LaunchOutcome, attempt_index: usize) -> Option<u64> {
    match outcome {
        LaunchOutcome::Failed | LaunchOutcome::ExitedEarly(1..=u32::MAX) => {
            LAUNCH_RETRY_DELAYS_SECS.get(attempt_index).copied()
        }
        LaunchOutcome::Skipped | LaunchOutcome::Running | LaunchOutcome::ExitedEarly(0) => None,
    }
}

/// 由系统事实计算 `LauncherServiceStatus`（纯函数，便于单测）。
#[allow(clippy::too_many_arguments)]
pub fn compute_status(
    supported: bool,
    service_installed: bool,
    service_running: bool,
    service_exe_exists: bool,
    registered_exe_path: Option<&str>,
    current_exe_path: Option<&str>,
    installed_version: Option<&str>,
    current_app_version: &str,
    installed_exe_sha256: Option<&str>,
    current_exe_sha256: Option<&str>,
) -> LauncherServiceStatus {
    if !supported {
        return LauncherServiceStatus::unsupported();
    }

    let registered_for_current_user = service_installed && registered_exe_path.is_some();
    let exe_path_matches = match (registered_exe_path, current_exe_path) {
        (Some(reg), Some(cur)) => paths_equal_ignore_case(reg, cur),
        _ => false,
    };
    let installed_version = installed_version
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let version_differs = installed_version
        .as_deref()
        .map(|v| v != current_app_version)
        .unwrap_or(true);
    let hash_differs = match (
        installed_exe_sha256
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        current_exe_sha256.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(installed), Some(current)) => !installed.eq_ignore_ascii_case(current),
        _ => true,
    };
    let needs_upgrade =
        service_installed && (!service_exe_exists || version_differs || hash_differs);

    LauncherServiceStatus {
        supported: true,
        service_installed,
        service_running,
        registered_for_current_user,
        exe_path_matches,
        installed_version,
        needs_upgrade,
    }
}

#[cfg(test)]
#[path = "model.tests.rs"]
mod tests;
