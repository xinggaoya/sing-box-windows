//! 跨平台 TUN 特权辅助服务客户端与安装/卸载器。
//!
//! 三端统一设计：
//! - macOS：root LaunchDaemon + Unix socket（/var/run/...sock）
//! - Linux：systemd system unit + Unix socket（/run/...sock）
//! - Windows：Windows Service (SCM) + Named Pipe（\\.\pipe\cn.moncn.singbox.tun-helper）
//!
//! GUI 始终普通权限，不保存系统密码，也不以管理员身份重启整个应用。
//! 服务只运行安装时复制到 root/admin 目录的内核副本；TUN 会话与一条 IPC 连接绑定，
//! 连接断开（GUI 退出或崩溃）即由服务停止并回收内核。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tracing::{info, warn};

pub const SERVICE_LABEL: &str = "cn.moncn.singbox.tun-helper";
pub const HELPER_PROTOCOL_VERSION: u32 = 2;
pub const HELPER_VERSION: &str = "0.1.0";
pub const NOT_READY_MARKER: &str = "TUN_SERVICE_NOT_READY";

#[cfg(windows)]
pub const HELPER_BINARY_NAME: &str = "singbox-tun-helper.exe";
#[cfg(not(windows))]
pub const HELPER_BINARY_NAME: &str = "singbox-tun-helper";

#[cfg(target_os = "macos")]
pub const HELPER_DIR: &str = "/Library/PrivilegedHelperTools/cn.moncn.singbox";
#[cfg(target_os = "macos")]
pub const HELPER_LAUNCHD_PLIST: &str = "/Library/LaunchDaemons/cn.moncn.singbox.tun-helper.plist";
#[cfg(target_os = "macos")]
pub const HELPER_SOCKET_PATH: &str = "/var/run/cn.moncn.singbox.tun-helper.sock";
#[cfg(target_os = "macos")]
pub const HELPER_LOG_PATH: &str = "/Library/Logs/cn.moncn.singbox-tun-helper.log";

#[cfg(target_os = "linux")]
pub const HELPER_DIR: &str = "/usr/local/lib/cn.moncn.singbox-tun-helper";
#[cfg(target_os = "linux")]
pub const HELPER_UNIT_PATH: &str = "/etc/systemd/system/cn.moncn.singbox.tun-helper.service";
#[cfg(target_os = "linux")]
pub const HELPER_SOCKET_PATH: &str = "/run/cn.moncn.singbox.tun-helper.sock";

#[cfg(windows)]
const WINDOWS_PIPE_PATH: &str = r"\\.\pipe\cn.moncn.singbox.tun-helper";

#[cfg(not(windows))]
const STDERR_FILE_NAME: &str = "sing-box-stderr.log";
#[cfg(windows)]
const STDERR_FILE_NAME: &str = "sing-box-stderr.log";

#[derive(Debug, Deserialize)]
struct HelperReply {
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    protocol: Option<u32>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    kernel_sha256: Option<String>,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    running: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct HelperPing {
    pub protocol: u32,
    pub version: String,
    pub kernel_sha256: String,
}

#[derive(Debug, Serialize)]
struct HelperRequest<'a> {
    action: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    config_path: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    work_dir: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel: Option<&'a str>,
}

trait Duplex: Read + Write + Send + Sync {}
impl<T: Read + Write + Sync + Send> Duplex for T {}

fn connect_transport() -> Result<Box<dyn Duplex>, String> {
    #[cfg(unix)]
    {
        let stream = std::os::unix::net::UnixStream::connect(HELPER_SOCKET_PATH).map_err(|e| {
            format!(
                "{}: 无法连接 TUN 辅助服务 ({}): {}",
                NOT_READY_MARKER, HELPER_SOCKET_PATH, e
            )
        })?;
        stream
            .set_read_timeout(Some(Duration::from_secs(8)))
            .map_err(|e| format!("设置 TUN 辅助服务读取超时失败: {}", e))?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|e| format!("设置 TUN 辅助服务写入超时失败: {}", e))?;
        Ok(Box::new(stream))
    }
    #[cfg(windows)]
    {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            // FILE_FLAG_OVERLAPPED 不启用；阻塞句柄即可
            .open(WINDOWS_PIPE_PATH)
            .map_err(|e| {
                format!(
                    "{}: 无法连接 TUN 辅助服务 ({}): {}",
                    NOT_READY_MARKER, WINDOWS_PIPE_PATH, e
                )
            })?;
        let _ = std::marker::PhantomData::<fn()>;
        Ok(Box::new(file))
    }
}

fn read_reply(reader: &mut BufReader<Box<dyn Duplex>>) -> Result<HelperReply, String> {
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| format!("读取 TUN 辅助服务响应失败: {}", e))?;
    if n == 0 {
        return Err("TUN 辅助服务已关闭连接".to_string());
    }
    serde_json::from_str::<HelperReply>(line.trim())
        .map_err(|e| format!("解析 TUN 辅助服务响应失败: {}", e))
}

fn write_request(
    reader: &mut BufReader<Box<dyn Duplex>>,
    request: &HelperRequest<'_>,
) -> Result<(), String> {
    let mut payload =
        serde_json::to_vec(request).map_err(|e| format!("序列化 TUN 辅助服务请求失败: {}", e))?;
    payload.push(b'\n');
    let writer = reader.get_mut();
    writer
        .write_all(&payload)
        .and_then(|_| writer.flush())
        .map_err(|e| format!("发送 TUN 辅助服务请求失败: {}", e))
}

fn one_shot(request: &HelperRequest<'_>) -> Result<HelperReply, String> {
    let transport = connect_transport()?;
    let mut reader = BufReader::new(transport);
    write_request(&mut reader, request)?;
    read_reply(&mut reader)
}

pub fn ping_helper_for(kind: kernel_contract::KernelKind) -> Result<HelperPing, String> {
    let reply = one_shot(&HelperRequest {
        action: "ping",
        config_path: None,
        work_dir: None,
        kernel: Some(kind.as_str()),
    })?;
    if !reply.ok {
        return Err(reply
            .error
            .unwrap_or_else(|| "TUN 辅助服务 ping 被拒绝".to_string()));
    }
    Ok(HelperPing {
        protocol: reply.protocol.unwrap_or(0),
        version: reply.version.unwrap_or_default(),
        kernel_sha256: reply.kernel_sha256.unwrap_or_default(),
    })
}

pub fn ping_helper() -> Result<HelperPing, String> {
    ping_helper_for(crate::shared::system::kernel_selection::cached_kind())
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|e| format!("无法读取内核文件 {}: {}", path.display(), e))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| format!("读取内核文件失败: {}", e))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// 服务已安装、运行中，且其 root/admin 副本与当前应用内核一致。
pub fn helper_ready_for_current_kernel() -> bool {
    let kind = crate::shared::system::kernel_selection::cached_kind();
    let kernel_path = crate::constants::paths::get_kernel_path_for(kind);
    let Ok(expected_sha) = sha256_file(&kernel_path) else {
        return false;
    };
    match ping_helper_for(kind) {
        Ok(ping) => {
            ping.protocol == HELPER_PROTOCOL_VERSION
                && ping.version == HELPER_VERSION
                && ping.kernel_sha256 == expected_sha
        }
        Err(_) => false,
    }
}

pub fn helper_binary_source() -> Result<PathBuf, String> {
    let current_exe =
        std::env::current_exe().map_err(|e| format!("无法定位当前应用可执行文件: {}", e))?;
    let candidate = current_exe.with_file_name(HELPER_BINARY_NAME);
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err(format!(
        "找不到 TUN 辅助服务可执行文件（应与应用同目录）: {}",
        candidate.display()
    ))
}

const WINDOWS_INSTALL_LOG_NAME: &str = "tun-helper-install.log";

#[cfg(windows)]
fn windows_install_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("cn.moncn.singbox")
}

#[cfg(windows)]
fn windows_install_log_tail() -> Option<String> {
    let path = windows_install_dir().join(WINDOWS_INSTALL_LOG_NAME);
    let content = fs::read_to_string(&path).ok()?;
    let lines: Vec<&str> = content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }
    let start = lines.len().saturating_sub(6);
    Some(lines[start..].join(" | "))
}

/// 服务是否已注册到系统服务管理器。
///
/// Windows 必须查 SCM 注册状态而不是看安装目录：安装目录可能残留
/// （卸载失败、手动删除服务等），按目录判断会让启动阶段反复判定
/// 「已安装但未就绪」并触发提权安装。
pub fn service_registered() -> bool {
    #[cfg(target_os = "macos")]
    {
        Path::new(HELPER_LAUNCHD_PLIST).exists() || Path::new(HELPER_DIR).exists()
    }
    #[cfg(target_os = "linux")]
    {
        Path::new(HELPER_UNIT_PATH).exists() || Path::new(HELPER_DIR).exists()
    }
    #[cfg(windows)]
    {
        windows_service_exists()
    }
}

#[cfg(windows)]
fn windows_service_exists() -> bool {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS,
    };

    // SAFETY: 仅以 SC_MANAGER_CONNECT 打开本机 SCM 并查询服务是否存在；
    // 失败（含服务不存在）都返回 false，打开的句柄在返回前关闭。
    unsafe {
        let Ok(scm) = OpenSCManagerW(None, None, SC_MANAGER_CONNECT) else {
            return false;
        };
        let name = HSTRING::from(SERVICE_LABEL);
        let exists = match OpenServiceW(scm, PCWSTR(name.as_ptr()), SERVICE_QUERY_STATUS) {
            Ok(service) => {
                let _ = CloseServiceHandle(service);
                true
            }
            Err(_) => false,
        };
        let _ = CloseServiceHandle(scm);
        exists
    }
}

/// 无提权尝试启动已注册但未运行的服务。
///
/// 安装脚本会给当前用户 SID 授予 `SERVICE_START | SERVICE_QUERY_STATUS`，
/// 因此服务被系统或安全软件终止后，应用可以在不弹 UAC 的情况下把它拉起来。
#[cfg(windows)]
fn try_start_existing_service() -> bool {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, StartServiceW, SC_MANAGER_CONNECT,
        SERVICE_QUERY_STATUS, SERVICE_START,
    };

    // SAFETY: 只请求 SERVICE_START | SERVICE_QUERY_STATUS 权限，不修改服务配置；
    // 失败（权限不足 / 服务不存在 / 已在运行）返回 false，不弹任何授权窗口。
    unsafe {
        let Ok(scm) = OpenSCManagerW(None, None, SC_MANAGER_CONNECT) else {
            return false;
        };
        let name = HSTRING::from(SERVICE_LABEL);
        let started = match OpenServiceW(
            scm,
            PCWSTR(name.as_ptr()),
            SERVICE_START | SERVICE_QUERY_STATUS,
        ) {
            Ok(service) => {
                let ok = StartServiceW(service, None).is_ok();
                let _ = CloseServiceHandle(service);
                ok
            }
            Err(_) => false,
        };
        let _ = CloseServiceHandle(scm);
        started
    }
}

#[cfg(not(windows))]
fn try_start_existing_service() -> bool {
    false
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn applescript_quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// 构造 Windows 提权执行器命令（外层 PowerShell，非提权）。
///
/// 注意事项（踩过的坑）：
/// - 不能用 `Start-Process ... -PassThru | ForEach-Object { exit $_.ExitCode }`：
///   Windows PowerShell 5.1 中 `-PassThru` 进入管道后 `-Wait` 不再等待，`ExitCode` 为空，
///   外层会以 0 退出，导致调用方误判成功并立刻删除临时脚本，提权子进程随后启动时脚本已不存在。
/// - 必须显式 `$process.WaitForExit()` 再取 `ExitCode`。
/// - 不能用环境变量传递脚本路径：提权子进程不继承调用方的自定义环境变量。
#[cfg(windows)]
pub fn build_windows_elevation_command(script_path: &Path) -> String {
    let script = ps_quote(&script_path.to_string_lossy());
    format!(
        r#"$ErrorActionPreference = 'Stop'
try {{
    $scriptPath = {script}
    $arguments = @('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File', ('"' + $scriptPath + '"'))
    $elevated = Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -ArgumentList $arguments -PassThru -ErrorAction Stop
    $elevated.WaitForExit()
    exit $elevated.ExitCode
}} catch {{
    $nativeCode = 0
    if ($_.Exception -is [System.ComponentModel.Win32Exception]) {{
        $nativeCode = $_.Exception.NativeErrorCode
    }} elseif ($_.Exception.InnerException -is [System.ComponentModel.Win32Exception]) {{
        $nativeCode = $_.Exception.InnerException.NativeErrorCode
    }}
    if ($nativeCode -eq 1223) {{ exit 1223 }}
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}}
"#,
        script = script,
    )
}

pub fn build_macos_admin_applescript(shell_command: &str) -> String {
    // AppleScript 的 do shell script 需要字符串字面量：必须包住双引号，否则会报
    // “未知符号（unknown token）”语法错误。
    format!(
        "do shell script \"{}\" with administrator privileges",
        applescript_quote(shell_command)
    )
}

// ---------------------------------------------------------------------------
// 纯脚本生成器（三端都在当前平台可单测）
// ---------------------------------------------------------------------------

pub fn build_macos_install_script(
    helper_source: &Path,
    kernel_source: &Path,
    owner_uid: u32,
    owner_gid: u32,
) -> String {
    build_macos_install_script_with_kernels(
        helper_source,
        &[kernel_source.to_path_buf()],
        owner_uid,
        owner_gid,
    )
}

pub fn build_macos_install_script_with_kernels(
    helper_source: &Path,
    kernels: &[PathBuf],
    owner_uid: u32,
    owner_gid: u32,
) -> String {
    let helper_dst = format!("{}/{}", HELPER_DIR_MAC, HELPER_BINARY_NAME_MAC);
    let kernel_install_lines = kernels
        .iter()
        .map(|kernel_source| {
            let name = kernel_source
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "sing-box".to_string());
            let kernel_dst = format!("{}/{}", HELPER_DIR_MAC, name);
            format!(
                "install -o root -g wheel -m 0755 {} {}",
                shell_quote(&kernel_source.to_string_lossy()),
                shell_quote(&kernel_dst)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{helper}</string>
        <string>--serve</string>
        <string>--owner-uid</string>
        <string>{uid}</string>
        <string>--owner-gid</string>
        <string>{gid}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>ProcessType</key>
    <string>Background</string>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
</dict>
</plist>
"#,
        label = SERVICE_LABEL,
        helper = helper_dst,
        uid = owner_uid,
        gid = owner_gid,
        log = HELPER_LOG_PATH_MAC,
    );
    format!(
        r#"#!/bin/sh
set -eu
label={label_q}
plist_path={plist_q}
helper_dir={dir_q}
launchctl bootout "system/$label" >/dev/null 2>&1 || true
sleep 0.2
rm -rf "$helper_dir"
install -d -o root -g wheel -m 0755 "$helper_dir"
install -o root -g wheel -m 0755 {helper_src_q} {helper_dst_q}
{kernel_install_lines}
cat > "$plist_path" <<'SINGBOX_TUN_HELPER_PLIST'
{plist}SINGBOX_TUN_HELPER_PLIST
chown root:wheel "$plist_path"
chmod 0644 "$plist_path"
attempt=1
while [ "$attempt" -le 4 ]; do
  if launchctl bootstrap system "$plist_path" >/dev/null 2>&1; then
    break
  fi
  launchctl bootout "system/$label" >/dev/null 2>&1 || true
  sleep 0.25
  attempt=$((attempt + 1))
done
launchctl enable "system/$label" >/dev/null 2>&1 || true
launchctl kickstart -k "system/$label" >/dev/null 2>&1 || true
"#,
        label_q = shell_quote(SERVICE_LABEL),
        plist_q = shell_quote(HELPER_PLIST_PATH_MAC),
        dir_q = shell_quote(HELPER_DIR_MAC),
        helper_src_q = shell_quote(&helper_source.to_string_lossy()),
        helper_dst_q = shell_quote(&helper_dst),
        kernel_install_lines = kernel_install_lines,
        plist = plist,
    )
}

const HELPER_DIR_MAC: &str = "/Library/PrivilegedHelperTools/cn.moncn.singbox";
const HELPER_PLIST_PATH_MAC: &str = "/Library/LaunchDaemons/cn.moncn.singbox.tun-helper.plist";
const HELPER_LOG_PATH_MAC: &str = "/Library/Logs/cn.moncn.singbox-tun-helper.log";
const HELPER_BINARY_NAME_MAC: &str = "singbox-tun-helper";

pub fn build_macos_uninstall_script() -> String {
    format!(
        r#"#!/bin/sh
set -eu
label={label_q}
plist_path={plist_q}
helper_dir={dir_q}
launchctl bootout "system/$label" >/dev/null 2>&1 || true
sleep 0.2
rm -f "$plist_path"
rm -rf "$helper_dir"
rm -f /var/run/cn.moncn.singbox.tun-helper.sock /var/run/cn.moncn.singbox.tun-config-*.json
"#,
        label_q = shell_quote(SERVICE_LABEL),
        plist_q = shell_quote(HELPER_PLIST_PATH_MAC),
        dir_q = shell_quote(HELPER_DIR_MAC),
    )
}

const LINUX_HELPER_DIR: &str = "/usr/local/lib/cn.moncn.singbox-tun-helper";
const LINUX_UNIT_PATH: &str = "/etc/systemd/system/cn.moncn.singbox.tun-helper.service";
const LINUX_SOCKET_PATH: &str = "/run/cn.moncn.singbox.tun-helper.sock";

pub fn build_linux_install_script(
    helper_source: &Path,
    kernel_source: &Path,
    owner_uid: u32,
    owner_gid: u32,
) -> String {
    build_linux_install_script_with_kernels(
        helper_source,
        &[kernel_source.to_path_buf()],
        owner_uid,
        owner_gid,
    )
}

pub fn build_linux_install_script_with_kernels(
    helper_source: &Path,
    kernels: &[PathBuf],
    owner_uid: u32,
    owner_gid: u32,
) -> String {
    let helper_dst = format!("{}/singbox-tun-helper", LINUX_HELPER_DIR);
    let kernel_install_lines = kernels
        .iter()
        .map(|kernel_source| {
            let name = kernel_source
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "sing-box".to_string());
            let kernel_dst = format!("{}/{}", LINUX_HELPER_DIR, name);
            format!(
                "install -o root -g root -m 0755 {} {}",
                shell_quote(&kernel_source.to_string_lossy()),
                shell_quote(&kernel_dst)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let unit = format!(
        r#"[Unit]
Description=sing-box TUN helper
After=local-fs.target

[Service]
Type=simple
ExecStart={helper} --serve --owner-uid {uid} --owner-gid {gid}
Restart=always
RestartSec=1

[Install]
WantedBy=multi-user.target
"#,
        helper = helper_dst,
        uid = owner_uid,
        gid = owner_gid,
    );
    format!(
        r#"#!/bin/sh
set -eu
label={label_q}
unit_path={unit_q}
helper_dir={dir_q}
systemctl stop "$label.service" >/dev/null 2>&1 || true
systemctl disable "$label.service" >/dev/null 2>&1 || true
rm -rf "$helper_dir"
install -d -o root -g root -m 0755 "$helper_dir"
install -o root -g root -m 0755 {helper_src_q} {helper_dst_q}
{kernel_install_lines}
cat > "$unit_path" <<'SINGBOX_TUN_HELPER_UNIT'
{unit}SINGBOX_TUN_HELPER_UNIT
chown root:root "$unit_path"
chmod 0644 "$unit_path"
systemctl daemon-reload
systemctl enable "$label.service" >/dev/null 2>&1 || true
systemctl restart "$label.service"
"#,
        label_q = shell_quote(SERVICE_LABEL),
        unit_q = shell_quote(LINUX_UNIT_PATH),
        dir_q = shell_quote(LINUX_HELPER_DIR),
        helper_src_q = shell_quote(&helper_source.to_string_lossy()),
        helper_dst_q = shell_quote(&helper_dst),
        kernel_install_lines = kernel_install_lines,
        unit = unit,
    )
}

pub fn build_linux_uninstall_script() -> String {
    format!(
        r#"#!/bin/sh
set -eu
label={label_q}
unit_path={unit_q}
helper_dir={dir_q}
systemctl stop "$label.service" >/dev/null 2>&1 || true
systemctl disable "$label.service" >/dev/null 2>&1 || true
rm -f "$unit_path"
rm -rf "$helper_dir"
rm -f {socket_q} /run/cn.moncn.singbox.tun-helper.kernel.pid /run/cn.moncn.singbox.tun-config-*.json
systemctl daemon-reload >/dev/null 2>&1 || true
"#,
        label_q = shell_quote(SERVICE_LABEL),
        unit_q = shell_quote(LINUX_UNIT_PATH),
        dir_q = shell_quote(LINUX_HELPER_DIR),
        socket_q = shell_quote(LINUX_SOCKET_PATH),
    )
}

pub fn build_windows_install_script(
    helper_source: &Path,
    kernel_source: &Path,
    install_dir: &Path,
    owner_sid: &str,
) -> String {
    build_windows_install_script_with_kernels(
        helper_source,
        &[kernel_source.to_path_buf()],
        install_dir,
        owner_sid,
    )
}

pub fn build_windows_install_script_with_kernels(
    helper_source: &Path,
    kernels: &[PathBuf],
    install_dir: &Path,
    owner_sid: &str,
) -> String {
    let helper_dst = install_dir.join("singbox-tun-helper.exe");
    let binary_path = format!(
        "\"{}\" --service --owner-sid {}",
        helper_dst.display(),
        owner_sid
    );
    let mut kernel_vars = String::new();
    let mut copy_lines = String::new();
    for (index, kernel_source) in kernels.iter().enumerate() {
        let name = kernel_source
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "sing-box.exe".to_string());
        let dst = install_dir.join(name);
        kernel_vars.push_str(&format!(
            "$kernel{index}Dst = {}\n$kernel{index}Src = {}\n",
            ps_quote(&dst.to_string_lossy()),
            ps_quote(&kernel_source.to_string_lossy()),
        ));
        copy_lines.push_str(&format!(
            "            Copy-Item -LiteralPath $kernel{index}Src -Destination $kernel{index}Dst -Force\n"
        ));
    }
    format!(
        r#"$ErrorActionPreference = 'Stop'
$serviceName = {service_q}
$helperDir = {dir_q}
$helperDst = {helper_dst_q}
{kernel_vars}$binaryPath = {binary_q}
$ownerSid = {owner_sid_q}
$logPath = Join-Path $helperDir {log_name_q}
function Fail([string]$message) {{
    try {{
        New-Item -ItemType Directory -Force -Path $helperDir | Out-Null
        Add-Content -LiteralPath $logPath -Value ('[' + (Get-Date -Format o) + '] ' + $message) -Encoding UTF8
    }} catch {{}}
    [Console]::Error.WriteLine($message)
    exit 1
}}
try {{
    $existing = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
    if ($existing) {{
        Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
        & sc.exe delete $serviceName | Out-Null
        Start-Sleep -Milliseconds 600
    }}
    New-Item -ItemType Directory -Force -Path $helperDir | Out-Null
    Set-Content -LiteralPath $logPath -Value ('[' + (Get-Date -Format o) + '] install start') -Encoding UTF8
    $copied = $false
    for ($i = 0; $i -lt 10; $i++) {{
        try {{
            Copy-Item -LiteralPath {helper_src_q} -Destination $helperDst -Force
{copy_lines}            $copied = $true
            break
        }} catch {{
            Start-Sleep -Milliseconds 400
        }}
    }}
    if (-not $copied) {{ throw 'Failed to copy TUN helper files (target may still be locked by running service)' }}
    & icacls $helperDir /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' ('*' + $ownerSid + ':(OI)(CI)RX') | Out-Null
    if ($LASTEXITCODE -ne 0) {{ throw ('icacls failed with exit code ' + $LASTEXITCODE) }}
    $created = $false
    $lastError = $null
    for ($i = 0; $i -lt 10; $i++) {{
        try {{
            New-Service -Name $serviceName -BinaryPathName $binaryPath -DisplayName 'sing-box TUN Helper' -StartupType Automatic | Out-Null
            $created = $true
            break
        }} catch {{
            $lastError = $_
            Start-Sleep -Milliseconds 500
        }}
    }}
    if (-not $created) {{ throw ('Failed to create Windows TUN helper service: ' + ($lastError | Out-String).Trim()) }}
    # 进程意外退出时由 SCM 自动重启，避免下次启动因服务停止而重新提权安装。
    & sc.exe failure $serviceName 'reset=' '86400' 'actions=' 'restart/3000/restart/3000/restart/3000' | Out-Null
    & sc.exe failureflag $serviceName '1' | Out-Null
    # 允许安装时绑定的桌面用户启动/查询服务（无需管理员权限即可拉起被停止的服务）。
    $serviceSddl = 'D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRP;;;' + $ownerSid + ')'
    & sc.exe sdset $serviceName $serviceSddl | Out-Null
    Start-Service -Name $serviceName
    $status = (Get-Service -Name $serviceName).Status
    if ($status.ToString() -ne 'Running') {{ throw ('Windows TUN helper service is not running: ' + $status) }}
    Add-Content -LiteralPath $logPath -Value ('[' + (Get-Date -Format o) + '] install ok') -Encoding UTF8
    exit 0
}} catch {{
    Fail (($_ | Out-String).Trim())
}}
"#,
        service_q = ps_quote(SERVICE_LABEL),
        dir_q = ps_quote(&install_dir.to_string_lossy()),
        helper_dst_q = ps_quote(&helper_dst.to_string_lossy()),
        kernel_vars = kernel_vars,
        copy_lines = copy_lines,
        binary_q = ps_quote(&binary_path),
        owner_sid_q = ps_quote(owner_sid),
        log_name_q = ps_quote(WINDOWS_INSTALL_LOG_NAME),
        helper_src_q = ps_quote(&helper_source.to_string_lossy()),
    )
}

pub fn build_windows_uninstall_script(install_dir: &Path) -> String {
    format!(
        r#"$ErrorActionPreference = 'Continue'
$serviceName = {service_q}
$helperDir = {dir_q}
$existing = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
if ($existing) {{
    Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
    & sc.exe delete $serviceName | Out-Null
    for ($i = 0; $i -lt 20; $i++) {{
        if (-not (Get-Service -Name $serviceName -ErrorAction SilentlyContinue)) {{ break }}
        Start-Sleep -Milliseconds 250
    }}
}}
for ($i = 0; $i -lt 10; $i++) {{
    if (-not (Test-Path -LiteralPath $helperDir)) {{ break }}
    Remove-Item -LiteralPath $helperDir -Recurse -Force -ErrorAction SilentlyContinue
    if (-not (Test-Path -LiteralPath $helperDir)) {{ break }}
    Start-Sleep -Milliseconds 300
}}
"#,
        service_q = ps_quote(SERVICE_LABEL),
        dir_q = ps_quote(&install_dir.to_string_lossy()),
    )
}

// ---------------------------------------------------------------------------
// 提权执行（仅目标平台编译）
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn run_admin_script(script: &str, action: &str) -> Result<(), String> {
    let script_path = std::env::temp_dir().join(format!(
        "singbox-tun-service-{}-{}.sh",
        action,
        std::process::id()
    ));
    fs::write(&script_path, script).map_err(|e| format!("写入服务脚本失败: {}", e))?;
    let shell_command = format!("/bin/sh {}", shell_quote(&script_path.to_string_lossy()));
    let apple_script = build_macos_admin_applescript(&shell_command);
    let output = Command::new("osascript")
        .arg("-e")
        .arg(&apple_script)
        .output();
    let _ = fs::remove_file(&script_path);
    let output = output.map_err(|e| format!("执行 osascript 失败: {}", e))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stderr.contains("User canceled") || stderr.contains("-128") {
        return Err("已取消管理员授权".to_string());
    }
    Err(format!("服务操作失败: {}", stderr))
}

#[cfg(target_os = "linux")]
fn run_admin_script(script: &str, action: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let script_path = std::env::temp_dir().join(format!(
        "singbox-tun-service-{}-{}.sh",
        action,
        std::process::id()
    ));
    fs::write(&script_path, script).map_err(|e| format!("写入服务脚本失败: {}", e))?;
    let _ = fs::set_permissions(&script_path, fs::Permissions::from_mode(0o700));
    let mut last_error = String::new();
    for tool in ["pkexec", "gksu", "kdesudo"] {
        if which::which(tool).is_err() {
            continue;
        }
        let output = Command::new(tool).arg("/bin/sh").arg(&script_path).output();
        match output {
            Ok(output) if output.status.success() => {
                let _ = fs::remove_file(&script_path);
                return Ok(());
            }
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                last_error = format!("{} 退出码 {:?}: {}", tool, output.status.code(), stderr);
                if output.status.code() == Some(126) || output.status.code() == Some(127) {
                    let _ = fs::remove_file(&script_path);
                    return Err("已取消管理员授权或认证失败".to_string());
                }
            }
            Err(err) => last_error = format!("执行 {} 失败: {}", tool, err),
        }
    }
    let _ = fs::remove_file(&script_path);
    if last_error.is_empty() {
        Err("未找到可用的提权工具 (pkexec/gksu/kdesudo)".to_string())
    } else {
        Err(format!("服务操作失败: {}", last_error))
    }
}

#[cfg(windows)]
fn current_user_sid() -> Result<String, String> {
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value",
    ]);
    crate::desktop::platform::configure_std_command(&mut cmd);
    let output = cmd
        .output()
        .map_err(|e| format!("获取当前用户 SID 失败: {}", e))?;
    if !output.status.success() {
        return Err(format!(
            "获取当前用户 SID 失败: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let sid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !sid.starts_with("S-1-") || !sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!("当前用户 SID 格式无效: {}", sid));
    }
    Ok(sid)
}

#[cfg(windows)]
fn run_admin_script(script: &str, action: &str) -> Result<(), String> {
    let script_path = std::env::temp_dir().join(format!(
        "singbox-tun-service-{}-{}.ps1",
        action,
        std::process::id()
    ));
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(script.as_bytes());
    fs::write(&script_path, bytes).map_err(|e| format!("写入服务脚本失败: {}", e))?;
    let outer = build_windows_elevation_command(&script_path);
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &outer,
    ]);
    crate::desktop::platform::configure_std_command(&mut cmd);
    // 外层命令内部显式 WaitForExit，所以此处返回时提权子进程已经结束，可以安全删除临时脚本。
    let output = cmd.output();
    let _ = fs::remove_file(&script_path);
    let output = output.map_err(|e| format!("执行 powershell 提权失败: {}", e))?;
    if output.status.success() {
        return Ok(());
    }
    let code = output.status.code();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let lower = stderr.to_lowercase();
    if code == Some(1223)
        || lower.contains("canceled")
        || lower.contains("cancelled")
        || lower.contains("1223")
        || lower.contains("用户取消")
    {
        return Err("已取消管理员授权".to_string());
    }
    let mut message = format!(
        "服务操作失败（退出码 {}）",
        code.map(|value| value.to_string())
            .unwrap_or_else(|| "未知".to_string())
    );
    if !stderr.is_empty() {
        message.push_str(&format!(": {}", stderr));
    }
    if action == "install" {
        if let Some(log_tail) = windows_install_log_tail() {
            message.push_str(&format!("；安装日志: {}", log_tail));
        }
    }
    Err(message)
}

fn wait_until_ready(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let kind = crate::shared::system::kernel_selection::cached_kind();
    while Instant::now() < deadline {
        if let Ok(ping) = ping_helper_for(kind) {
            if ping.protocol == HELPER_PROTOCOL_VERSION && ping.version == HELPER_VERSION {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

fn install_service_blocking() -> Result<(), String> {
    let kernels: Vec<PathBuf> = kernel_contract::KernelKind::ALL
        .iter()
        .copied()
        .map(crate::constants::paths::get_kernel_path_for)
        .filter(|path| path.is_file())
        .collect();
    if kernels.is_empty() {
        return Err("未检测到任何已安装的内核，无法安装 TUN 辅助服务".to_string());
    }
    let helper_source = helper_binary_source()?;
    #[cfg(target_os = "macos")]
    let script = build_macos_install_script_with_kernels(
        &helper_source,
        &kernels,
        nix::unistd::getuid().as_raw(),
        nix::unistd::getgid().as_raw(),
    );
    #[cfg(target_os = "linux")]
    let script = build_linux_install_script_with_kernels(
        &helper_source,
        &kernels,
        nix::unistd::getuid().as_raw(),
        nix::unistd::getgid().as_raw(),
    );
    #[cfg(windows)]
    let script = {
        let sid = current_user_sid()?;
        build_windows_install_script_with_kernels(
            &helper_source,
            &kernels,
            &windows_install_dir(),
            &sid,
        )
    };
    info!("准备安装/更新 TUN 辅助服务（将弹出一次管理员授权）");
    run_admin_script(&script, "install")?;
    if wait_until_ready(Duration::from_secs(6)) {
        Ok(())
    } else {
        Err("TUN 辅助服务安装后未就绪，请检查服务日志或系统策略".to_string())
    }
}

fn uninstall_service_blocking() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let script = build_macos_uninstall_script();
    #[cfg(target_os = "linux")]
    let script = build_linux_uninstall_script();
    #[cfg(windows)]
    let script = build_windows_uninstall_script(&windows_install_dir());
    info!("准备卸载 TUN 辅助服务（将弹出一次管理员授权）");
    run_admin_script(&script, "uninstall")?;
    Ok(())
}

/// 服务已注册但当前不响应时，尝试无提权直接启动并等待就绪。
///
/// 成功启动且与当前内核一致才返回 true；服务在响应但版本/内核副本过期、
/// 尚未注册或无权限启动时返回 false，由调用方决定是否走提权安装。
async fn try_start_and_wait_ready() -> bool {
    if ping_helper().is_ok() {
        return false;
    }
    if !service_registered() {
        return false;
    }
    let started = tokio::task::spawn_blocking(try_start_existing_service)
        .await
        .unwrap_or(false);
    if !started {
        return false;
    }
    let ready = tokio::task::spawn_blocking(|| wait_until_ready(Duration::from_secs(3)))
        .await
        .unwrap_or(false);
    ready && helper_ready_for_current_kernel()
}

pub async fn ensure_installed() -> Result<bool, String> {
    if helper_ready_for_current_kernel() {
        return Ok(true);
    }
    // 服务只是被停止（系统或安全软件终止）时先尝试无提权启动，避免不必要的 UAC；
    // 未注册或内核/版本过期仍走下面的提权安装流程。
    if try_start_and_wait_ready().await {
        return Ok(true);
    }
    // 当前活跃内核不存在时提权安装也无法让 helper 副本通过校验，
    // 直接报错而不是弹一次注定失败的授权窗。
    let active_kernel = crate::constants::paths::get_kernel_path();
    if !active_kernel.is_file() {
        return Err(format!(
            "当前内核未安装，无法准备 TUN 辅助服务: {}",
            active_kernel.display()
        ));
    }
    tokio::task::spawn_blocking(install_service_blocking)
        .await
        .map_err(|e| format!("安装 TUN 辅助服务任务异常: {}", e))??;
    if helper_ready_for_current_kernel() {
        Ok(true)
    } else {
        // 极少数并发更新场景：重装一次再校验
        tokio::task::spawn_blocking(install_service_blocking)
            .await
            .map_err(|e| format!("安装 TUN 辅助服务任务异常: {}", e))??;
        if helper_ready_for_current_kernel() {
            Ok(true)
        } else {
            Err("TUN 辅助服务已安装但未与当前内核保持一致，请重试".to_string())
        }
    }
}

/// 启动期静默恢复：只尝试无提权启动已注册但未运行的服务。
///
/// 不安装、不更新、不弹授权窗。服务未注册（未启用过 TUN 或已卸载）、
/// 版本/内核副本过期时返回 false，交给用户开启 TUN 时的显式授权流程处理。
pub async fn recover_installed_service() -> Result<bool, String> {
    if helper_ready_for_current_kernel() {
        return Ok(false);
    }
    Ok(try_start_and_wait_ready().await)
}

pub async fn uninstall_service() -> Result<(), String> {
    tokio::task::spawn_blocking(uninstall_service_blocking)
        .await
        .map_err(|e| format!("卸载 TUN 辅助服务任务异常: {}", e))??;
    Ok(())
}

/// 由服务托管的 TUN 内核会话。连接断开即租约结束，服务会停止并回收内核。
pub struct HelperSession {
    reader: BufReader<Box<dyn Duplex>>,
    pid: u32,
    stderr_path: PathBuf,
}

impl HelperSession {
    pub fn start_for_kernel(
        kind: kernel_contract::KernelKind,
        config_path: &Path,
        work_dir: &Path,
    ) -> Result<Self, String> {
        let transport = connect_transport()?;
        let mut reader = BufReader::new(transport);
        let config_str = config_path.to_string_lossy().to_string();
        let work_str = work_dir.to_string_lossy().to_string();
        let request = HelperRequest {
            action: "start",
            config_path: Some(&config_str),
            work_dir: Some(&work_str),
            kernel: Some(kind.as_str()),
        };
        write_request(&mut reader, &request)?;
        let reply = read_reply(&mut reader)?;
        if !reply.ok {
            return Err(reply
                .error
                .unwrap_or_else(|| "TUN 辅助服务启动内核被拒绝".to_string()));
        }
        let pid = reply
            .pid
            .ok_or_else(|| "TUN 辅助服务未返回内核 PID".to_string())?;
        let stderr_path = work_dir.join(STDERR_FILE_NAME);
        Ok(Self {
            reader,
            pid,
            stderr_path,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn is_running(&mut self) -> bool {
        let request = HelperRequest {
            action: "status",
            config_path: None,
            work_dir: None,
            kernel: None,
        };
        if write_request(&mut self.reader, &request).is_err() {
            return false;
        }
        match read_reply(&mut self.reader) {
            Ok(reply) if reply.ok => reply.running.unwrap_or(false) && reply.pid == Some(self.pid),
            _ => false,
        }
    }

    pub fn stop(&mut self) -> Result<(), String> {
        let request = HelperRequest {
            action: "stop",
            config_path: None,
            work_dir: None,
            kernel: None,
        };
        write_request(&mut self.reader, &request)?;
        let reply = read_reply(&mut self.reader)?;
        if reply.ok {
            Ok(())
        } else {
            Err(reply
                .error
                .unwrap_or_else(|| "TUN 辅助服务停止内核失败".to_string()))
        }
    }

    pub fn read_stderr_tail(&self) -> Option<String> {
        let content = fs::read_to_string(&self.stderr_path).ok()?;
        let lines: Vec<&str> = content.lines().collect();
        let start = lines.len().saturating_sub(200);
        let tail = lines[start..].join("\n");
        if tail.trim().is_empty() {
            None
        } else {
            Some(tail)
        }
    }
}

pub async fn cleanup_legacy_kernels() {
    let result = tokio::task::spawn_blocking(|| {
        one_shot(&HelperRequest {
            action: "cleanup",
            config_path: None,
            work_dir: None,
            kernel: None,
        })
    })
    .await;
    match result {
        Ok(Ok(reply)) if reply.ok => {}
        Ok(Ok(reply)) => warn!(
            "清理旧版 TUN 内核失败: {}",
            reply.error.unwrap_or_else(|| "未知错误".to_string())
        ),
        Ok(Err(err)) => warn!("清理旧版 TUN 内核失败: {}", err),
        Err(err) => warn!("清理旧版 TUN 内核任务异常: {}", err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_sh_syntax(script: &str, tag: &str) {
        if !cfg!(unix) {
            let _ = (script, tag);
            return;
        }
        let path = std::env::temp_dir().join(format!(
            "sbw-service-script-{}-{}.sh",
            tag,
            std::process::id()
        ));
        fs::write(&path, script).unwrap();
        let status = Command::new("/bin/sh")
            .arg("-n")
            .arg(&path)
            .status()
            .unwrap();
        let _ = fs::remove_file(&path);
        assert!(status.success(), "{} script has shell syntax errors", tag);
    }

    #[test]
    fn macos_scripts_are_valid_and_quote_paths() {
        let script = build_macos_install_script(
            Path::new("/Applications/My App.app/Contents/MacOS/singbox-tun-helper"),
            Path::new("/Users/a b/Library/Application Support/sing-box-windows/sing-box/sing-box"),
            501,
            20,
        );
        assert!(script.contains("'/Applications/My App.app/Contents/MacOS/singbox-tun-helper'"));
        assert!(script.contains("<string>501</string>"));
        assert!(script.contains("launchctl bootstrap system \"$plist_path\""));
        assert!(script.contains("SINGBOX_TUN_HELPER_PLIST"));
        assert_sh_syntax(&script, "mac-install");
        assert_sh_syntax(&build_macos_uninstall_script(), "mac-uninstall");
        let apple = build_macos_admin_applescript("/bin/sh '/tmp/x sh.sh'");
        assert_eq!(
            apple,
            "do shell script \"/bin/sh '/tmp/x sh.sh'\" with administrator privileges"
        );
        assert_eq!(applescript_quote("a\"b\\c"), "a\\\"b\\\\c");
    }

    #[test]
    fn linux_scripts_are_valid_and_install_systemd_unit() {
        let script = build_linux_install_script(
            Path::new("/opt/app/singbox-tun-helper"),
            Path::new("/home/u/.local/share/sing-box-windows/sing-box/sing-box"),
            1000,
            1000,
        );
        assert!(script.contains("ExecStart=/usr/local/lib/cn.moncn.singbox-tun-helper/singbox-tun-helper --serve --owner-uid 1000 --owner-gid 1000"));
        assert!(script.contains("systemctl enable \"$label.service\""));
        assert!(script.contains("SINGBOX_TUN_HELPER_UNIT"));
        assert_sh_syntax(&script, "linux-install");
        assert_sh_syntax(&build_linux_uninstall_script(), "linux-uninstall");
    }

    #[test]
    fn windows_scripts_escape_paths_and_register_service() {
        let script = build_windows_install_script(
            Path::new(r"C:\Program Files\App\singbox-tun-helper.exe"),
            Path::new(r"C:\Users\O'Brien\AppData\Local\sing-box-windows\sing-box\sing-box.exe"),
            Path::new(r"C:\ProgramData\cn.moncn.singbox"),
            "S-1-5-21-1-2-3-1001",
        );
        assert!(script.contains("New-Service -Name $serviceName"));
        assert!(script.contains("--owner-sid S-1-5-21-1-2-3-1001"));
        assert!(script.contains(
            "'C:\\Users\\O''Brien\\AppData\\Local\\sing-box-windows\\sing-box\\sing-box.exe'"
        ));
        assert!(script.contains("Start-Service -Name $serviceName"));
        assert!(script.contains("*S-1-5-18:(OI)(CI)F"));
        assert!(script.contains("*S-1-5-32-544:(OI)(CI)F"));
        assert!(script.contains("tun-helper-install.log"));
        assert!(script.contains("Fail (($_ | Out-String).Trim())"));
        assert!(script.contains(
            "sc.exe failure $serviceName 'reset=' '86400' 'actions=' 'restart/3000/restart/3000/restart/3000'"
        ));
        assert!(script.contains("sc.exe failureflag $serviceName '1'"));
        assert!(script.contains("sc.exe sdset $serviceName $serviceSddl"));
        assert!(script.contains("(A;;CCLCSWRP;;;' + $ownerSid + ')"));
        let uninstall =
            build_windows_uninstall_script(Path::new(r"C:\ProgramData\cn.moncn.singbox"));
        assert!(uninstall.contains("sc.exe delete $serviceName"));
        assert!(uninstall.contains("Remove-Item -LiteralPath $helperDir -Recurse -Force"));
        assert!(uninstall.contains("Test-Path -LiteralPath $helperDir"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_elevation_command_waits_and_propagates_exit_code() {
        let command = build_windows_elevation_command(Path::new(
            r"C:\Users\O'Brien\AppData\Local\Temp\singbox-tun-service-install-1.ps1",
        ));
        assert!(command.contains("$elevated.WaitForExit()"));
        assert!(command.contains("exit $elevated.ExitCode"));
        assert!(!command.contains("ForEach-Object"));
        assert!(command.contains("$nativeCode -eq 1223"));
        assert!(command.contains("InnerException.NativeErrorCode"));
        assert!(command.contains(
            "$scriptPath = 'C:\\Users\\O''Brien\\AppData\\Local\\Temp\\singbox-tun-service-install-1.ps1'"
        ));
    }
}
