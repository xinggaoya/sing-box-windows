//! 子进程命令的平台化配置（桌面与安卓共用）。
//!
//! ## 为什么放在共享层
//!
//! 「起子进程时不要弹黑窗」是**跨平台通用需求**，不是桌面专属：
//! 安卓端同样要起 `sing-box check` 校验配置，而
//! [`crate::shared::config_validator`] 必须能调用它。
//!
//! 实现上只有 Windows 需要动作（`CREATE_NO_WINDOW`），
//! Unix 平台是 no-op——所以用**参数 + 条件编译**，而不是平台 trait。
//!
//! 桌面端原先的 `desktop::platform::configure_std_command` 已改为从这里重导出，
//! 调用点无需改动。

// `creation_flags` 是 Windows 专属的扩展方法，需要引入 CommandExt。
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

/// 为标准库进程命令设置平台特定的配置（Windows 下隐藏控制台窗口）。
pub fn configure_std_command(command: &mut std::process::Command) {
    #[cfg(target_os = "windows")]
    {
        command.creation_flags(crate::constants::process::CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = command;
    }
}

/// 为 tokio 进程命令设置平台特定的配置（Windows 下隐藏控制台窗口）。
pub fn configure_process_command(command: &mut tokio::process::Command) {
    #[cfg(target_os = "windows")]
    {
        command.creation_flags(crate::constants::process::CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = command;
    }
}
