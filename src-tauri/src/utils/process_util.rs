//! 进程工具函数
//!
//! 提供跨平台的进程创建辅助函数，确保 Windows 下不显示控制台窗口。

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(not(target_os = "windows"))]
use std::os::unix::prelude::CommandExt;

/// 创建隐藏窗口的命令
///
/// # Arguments
///
/// * `program` - 要执行的程序
///
/// # Returns
///
/// 返回配置好的 `std::process::Command`，Windows下会隐藏控制台窗口
pub fn create_hidden_command(program: &str) -> std::process::Command {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = std::process::Command::new(program);
        cmd.creation_flags(crate::app::constants::core::process::CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new(program)
    }
}

/// 创建隐藏窗口的异步命令
///
/// # Arguments
///
/// * `program` - 要执行的程序
///
/// # Returns
///
/// 返回配置好的 `tokio::process::Command`，Windows下会隐藏控制台窗口
pub fn create_hidden_async_command(program: &str) -> tokio::process::Command {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = tokio::process::Command::new(program);
        cmd.creation_flags(crate::app::constants::core::process::CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    {
        tokio::process::Command::new(program)
    }
}

/// 为现有命令设置隐藏窗口标志
///
/// 这是一个辅助函数，用于确保现有的命令不会显示控制台窗口
///
/// # Arguments
///
/// * `cmd` - 可变的命令引用
///
/// # Examples
///
/// ```
/// use app_lib::utils::process_util::ensure_hidden_window;
///
/// let mut cmd = std::process::Command::new("tasklist");
/// ensure_hidden_window(&mut cmd);
/// ```
pub fn ensure_hidden_window<T: CommandExt>(cmd: &mut T) {
    #[cfg(target_os = "windows")]
    cmd.creation_flags(crate::app::constants::core::process::CREATE_NO_WINDOW);

    // 在非Windows平台上，这个函数是空操作，但参数仍然是有用的
    #[cfg(not(target_os = "windows"))]
    let _ = cmd; // 避免未使用参数的警告
}

/// PowerShell 进程探测的「命中标记」。
///
/// ## 为什么用标记，而不是「stdout 非空」
///
/// Windows PowerShell 会**自动加载用户 profile 脚本**
/// （`Microsoft.PowerShell_profile.ps1`）：主题工具（oh-my-posh / starship）、
/// conda 初始化、PATH 修改等都会往 stdout 打印内容。
///
/// 实测（issue #64）：用户装有 oh-my-posh 时，
/// `powershell -Command "Get-Process | Where-Object {...}"` 的 stdout 里会多出
/// profile 的横幅行，于是「stdout 非空」这个判据把**根本没有内核进程**
/// 的机器判成「内核正在运行」，进而报出
/// 「检测到非托管内核进程 sing-box.exe 正在运行，尝试强制停止后继续启动」——
/// 而任务管理器里根本没有 sing-box，端口也没被占用。
///
/// 因此探测脚本改为：命中才打印一个专用标记，其余输出（含 profile 噪音）一律忽略。
pub const POWERSHELL_FOUND_MARKER: &str = "__PROCESS_FOUND__";

/// 构造 PowerShell 进程探测脚本：命中目标进程名时打印标记，未命中时**无任何输出**。
///
/// - `process_name` 应为**不含扩展名**的进程名（如 `sing-box`）。
/// - 单引号在 PowerShell 里是字符串定界符，脚本内以 `''` 转义，
///   防止进程名里出现引号时破坏脚本结构。
pub fn build_powershell_process_probe_script(process_name: &str) -> String {
    let escaped = process_name.replace('\'', "''");
    format!(
        "$p = Get-Process -Name '{escaped}' -ErrorAction SilentlyContinue; if ($p) {{ '{marker}' }}",
        escaped = escaped,
        marker = POWERSHELL_FOUND_MARKER
    )
}

/// 判断 PowerShell 探测输出里是否包含命中标记。
///
/// 只认**整行等于标记**的行，避免 profile 脚本恰好打印了含标记的句子时误判。
pub fn output_contains_found_marker(output: &str) -> bool {
    output
        .lines()
        .any(|line| line.trim().trim_matches('\u{feff}') == POWERSHELL_FOUND_MARKER)
}

/// Windows 系统进程创建辅助函数
///
/// 专门用于Windows系统命令，确保隐藏控制台窗口
#[cfg(target_os = "windows")]
pub mod windows {
    use super::*;

    /// 创建 tasklist 命令
    pub fn create_tasklist_command() -> tokio::process::Command {
        create_hidden_async_command("tasklist")
    }

    /// 创建 taskkill 命令
    pub fn create_taskkill_command() -> tokio::process::Command {
        create_hidden_async_command("taskkill")
    }

    /// 创建 wmic 命令
    pub fn create_wmic_command() -> tokio::process::Command {
        create_hidden_async_command("wmic")
    }

    /// 创建 cmd 命令
    pub fn create_cmd_command() -> tokio::process::Command {
        create_hidden_async_command("cmd")
    }

    /// 创建 wscript 命令
    pub fn create_wscript_command() -> std::process::Command {
        create_hidden_command("wscript")
    }
}

#[cfg(test)]
#[path = "process_util.tests.rs"]
mod tests;
