//! Windows 平台实现

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

use tracing::{info, warn};

/// 检测进程是否运行（Windows）
pub async fn platform_is_process_running(process_name: &str) -> Result<bool, String> {
    let process_lower = process_name.to_ascii_lowercase();

    // 方法1: 使用 tasklist
    let mut cmd = tokio::process::Command::new("tasklist");
    cmd.args([
        "/FI",
        &format!("IMAGENAME eq {}", process_name),
        "/FO",
        "CSV",
        "/NH",
    ]);
    platform_configure_process_command(&mut cmd);

    if let Ok(output) = cmd.output().await {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            let parts: Vec<&str> = line
                .split('"')
                .filter(|s| !s.is_empty() && *s != ",")
                .collect();
            if let Some(image_name) = parts.first() {
                if image_name.to_ascii_lowercase() == process_lower {
                    info!("通过tasklist检测到进程: {}", image_name);
                    return Ok(true);
                }
            }
        }
    }

    // 方法2: 使用 PowerShell
    //
    // ⚠️ 必须带 `-NoProfile`：Windows PowerShell 会自动加载用户 profile 脚本
    // （主题工具 / conda 初始化 / PATH 修改等），profile 的任何一行输出都会
    // 让 stdout 非空。早期实现用「stdout 非空」当作「进程存在」的判据，
    // 于是装有 oh-my-posh 的机器上，**根本没有内核进程**也会被判成
    // 「内核正在运行」，报出「检测到非托管内核进程 sing-box.exe 正在运行」
    // （issue #64）。
    //
    // 同时改为「命中才打印专用标记」：脚本未命中时无任何输出，
    // profile 噪音再也不会被误当成命中信号。
    let mut cmd = tokio::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &crate::desktop::utils::process_util::build_powershell_process_probe_script(
            process_name.trim_end_matches(".exe"),
        ),
    ]);
    platform_configure_process_command(&mut cmd);

    if let Ok(output) = cmd.output().await {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if crate::desktop::utils::process_util::output_contains_found_marker(&stdout) {
            info!("通过PowerShell检测到进程: {}", process_name);
            return Ok(true);
        }
    }

    Ok(false)
}

/// 杀死指定名称的进程（Windows）
pub async fn platform_kill_processes_by_name(process_name: &str) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new("taskkill");
    cmd.args(["/F", "/IM", process_name]);
    platform_configure_process_command(&mut cmd);

    match cmd.output().await {
        Ok(output) => {
            if output.status.success() {
                info!("成功终止进程: {}", process_name);
                Ok(())
            } else {
                let stderr = String::from_utf8_lossy(&output.stderr);
                if stderr.contains("not found") || stderr.contains("没有找到") {
                    Ok(())
                } else {
                    Err(format!("终止进程失败: {}", stderr))
                }
            }
        }
        Err(e) => Err(format!("执行taskkill失败: {}", e)),
    }
}

/// 杀死指定 PID 的进程（Windows）
pub fn platform_kill_process_by_pid(pid: u32) -> Result<(), String> {
    let mut cmd = std::process::Command::new("taskkill");
    cmd.args(["/F", "/PID", &pid.to_string()]);
    platform_configure_std_command(&mut cmd);

    let output = cmd
        .output()
        .map_err(|e| format!("执行taskkill失败: {}", e))?;

    if output.status.success() {
        info!("成功终止进程 PID: {}", pid);
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("终止进程失败: {}", stderr))
    }
}

/// 获取系统架构（Windows）
pub fn platform_get_system_arch() -> &'static str {
    // x64 应用在 Windows ARM 上运行时，编译目标仍是 x86_64，需要读取宿主架构。
    let native_arch = std::env::var("PROCESSOR_ARCHITEW6432")
        .ok()
        .or_else(|| std::env::var("PROCESSOR_ARCHITECTURE").ok());
    if let Some(arch) = native_arch.as_deref() {
        if arch.eq_ignore_ascii_case("arm64") || arch.eq_ignore_ascii_case("aarch64") {
            return "arm64";
        }
        if arch.eq_ignore_ascii_case("amd64") || arch.eq_ignore_ascii_case("x86_64") {
            return "amd64";
        }
        if arch.eq_ignore_ascii_case("x86") || arch.eq_ignore_ascii_case("i386") {
            return "386";
        }
    }

    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "x86" => "386",
        "aarch64" => "arm64",
        _ => "amd64",
    }
}

/// 获取平台名称（Windows）
pub fn platform_get_platform_name() -> &'static str {
    "windows"
}

/// 获取内核可执行文件名（Windows）
pub fn platform_get_kernel_executable_name() -> &'static str {
    "sing-box.exe"
}

/// 获取系统运行时间（Windows）
pub async fn platform_get_system_uptime_ms() -> Result<u64, String> {
    let mut cmd = tokio::process::Command::new("powershell");
    cmd.args([
        // `-NoProfile` 同样必要：profile 脚本的输出会污染 stdout，
        // 而下面要把整段 stdout 解析成一个数字。
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "(Get-Date) - (Get-CimInstance -ClassName Win32_OperatingSystem).LastBootUpTime | Select-Object -ExpandProperty TotalMilliseconds"
    ]);
    platform_configure_process_command(&mut cmd);

    match cmd.output().await {
        Ok(output) => {
            if output.status.success() {
                // stdout 可能含 profile 噪音行，只取**第一个能解析成数字**的行。
                let uptime_ms = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .find_map(|line| line.trim().parse::<f64>().ok())
                    .unwrap_or(0.0);
                Ok(uptime_ms as u64)
            } else {
                warn!("PowerShell获取系统时间失败，使用备用方法");
                Ok(std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64)
            }
        }
        Err(e) => {
            warn!("无法获取系统运行时间: {}", e);
            Ok(0)
        }
    }
}

/// 配置 tokio 进程命令（Windows）
pub fn platform_configure_process_command(command: &mut tokio::process::Command) {
    #[cfg(target_os = "windows")]
    {
        command.creation_flags(crate::constants::process::CREATE_NO_WINDOW);
    }
}

/// 配置标准库进程命令（Windows）
pub fn platform_configure_std_command(command: &mut std::process::Command) {
    #[cfg(target_os = "windows")]
    {
        command.creation_flags(crate::constants::process::CREATE_NO_WINDOW);
    }
}
