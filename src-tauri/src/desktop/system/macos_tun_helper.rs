//! macOS TUN 特权辅助服务客户端与安装器。
//!
//! 背景：macOS 之前复用 Linux 的 `sudo + 保存密码` 方案，带来三类结构性问题：
//! 1. GUI 会被以 root 身份重启（`osascript ... open`），导致数据文件归 root 且无法正常退出；
//! 2. root 内核进程无法被普通权限的 GUI 可靠终止，退出/切换 TUN 时残留内核；
//! 3. 系统密码被保存在应用数据库里，既不安全也不是 macOS 的权限模型。
//!
//! 现改由 root `LaunchDaemon` 托管一个最小 helper：
//! - GUI 永远以普通用户运行，不保存任何系统密码；
//! - helper 只运行 root 拥有的固定 `sing-box` 副本；
//! - TUN 会话与一条 Unix socket 连接绑定，连接断开（GUI 退出或崩溃）即停止内核。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tracing::{info, warn};

pub const HELPER_LABEL: &str = "cn.moncn.singbox.tun-helper";
pub const HELPER_DIR: &str = "/Library/PrivilegedHelperTools/cn.moncn.singbox";
pub const HELPER_BINARY_NAME: &str = "singbox-tun-helper";
pub const HELPER_KERNEL_NAME: &str = "sing-box";
pub const HELPER_PLIST_PATH: &str = "/Library/LaunchDaemons/cn.moncn.singbox.tun-helper.plist";
pub const HELPER_SOCKET_PATH: &str = "/var/run/cn.moncn.singbox.tun-helper.sock";
pub const HELPER_LOG_PATH: &str = "/Library/Logs/cn.moncn.singbox-tun-helper.log";
pub const HELPER_PROTOCOL_VERSION: u32 = 1;
pub const HELPER_VERSION: &str = "0.1.0";
pub const STDERR_FILE_NAME: &str = "sing-box-stderr.log";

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
}

fn connect_socket() -> Result<UnixStream, String> {
    let stream = UnixStream::connect(HELPER_SOCKET_PATH).map_err(|e| {
        format!(
            "MACOS_TUN_HELPER_NOT_READY: 无法连接 macOS TUN 辅助服务 ({}): {}",
            HELPER_SOCKET_PATH, e
        )
    })?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| format!("设置 helper 读取超时失败: {}", e))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| format!("设置 helper 写入超时失败: {}", e))?;
    Ok(stream)
}

fn read_reply(reader: &mut BufReader<UnixStream>) -> Result<HelperReply, String> {
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|e| format!("读取 helper 响应失败: {}", e))?;
    if n == 0 {
        return Err("helper 已关闭连接".to_string());
    }
    serde_json::from_str::<HelperReply>(line.trim())
        .map_err(|e| format!("解析 helper 响应失败: {}", e))
}

fn send_request(writer: &mut UnixStream, request: &HelperRequest<'_>) -> Result<(), String> {
    let mut payload =
        serde_json::to_vec(request).map_err(|e| format!("序列化 helper 请求失败: {}", e))?;
    payload.push(b'\n');
    writer
        .write_all(&payload)
        .and_then(|_| writer.flush())
        .map_err(|e| format!("发送 helper 请求失败: {}", e))
}

fn one_shot(request: &HelperRequest<'_>) -> Result<HelperReply, String> {
    let stream = connect_socket()?;
    let writer = stream
        .try_clone()
        .map_err(|e| format!("复制 helper 连接失败: {}", e))?;
    let mut reader = BufReader::new(stream);
    let mut writer = writer;
    send_request(&mut writer, request)?;
    read_reply(&mut reader)
}

pub fn ping_helper() -> Result<HelperPing, String> {
    let reply = one_shot(&HelperRequest {
        action: "ping",
        config_path: None,
        work_dir: None,
    })?;
    if !reply.ok {
        return Err(reply
            .error
            .unwrap_or_else(|| "helper ping 被拒绝".to_string()));
    }
    Ok(HelperPing {
        protocol: reply.protocol.unwrap_or(0),
        version: reply.version.unwrap_or_default(),
        kernel_sha256: reply.kernel_sha256.unwrap_or_default(),
    })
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

/// helper 是否已安装且其 root 副本与当前应用使用的内核一致。
pub fn helper_ready_for_current_kernel() -> bool {
    let kernel_path = crate::constants::paths::get_kernel_path();
    let Ok(expected_sha) = sha256_file(&kernel_path) else {
        return false;
    };
    match ping_helper() {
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
        "找不到 macOS TUN helper 可执行文件（应与应用同目录）: {}",
        candidate.display()
    ))
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn applescript_quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn build_install_script(
    helper_source: &Path,
    kernel_source: &Path,
    owner_uid: u32,
    owner_gid: u32,
) -> String {
    let helper_dst = format!("{}/{}", HELPER_DIR, HELPER_BINARY_NAME);
    let kernel_dst = format!("{}/{}", HELPER_DIR, HELPER_KERNEL_NAME);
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
        label = HELPER_LABEL,
        helper = helper_dst,
        uid = owner_uid,
        gid = owner_gid,
        log = HELPER_LOG_PATH,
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
install -o root -g wheel -m 0755 {kernel_src_q} {kernel_dst_q}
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
        label_q = shell_quote(HELPER_LABEL),
        plist_q = shell_quote(HELPER_PLIST_PATH),
        dir_q = shell_quote(HELPER_DIR),
        helper_src_q = shell_quote(&helper_source.to_string_lossy()),
        helper_dst_q = shell_quote(&helper_dst),
        kernel_src_q = shell_quote(&kernel_source.to_string_lossy()),
        kernel_dst_q = shell_quote(&kernel_dst),
        plist = plist,
    )
}

fn wait_until_ready(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(ping) = ping_helper() {
            if ping.protocol == HELPER_PROTOCOL_VERSION {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

/// 首次启用 TUN（或 helper / 内核更新）时安装 LaunchDaemon。
/// 只弹一次 macOS 管理员授权；不保存密码，也不重启 GUI。
pub fn install_helper_blocking() -> Result<(), String> {
    let kernel_source = crate::constants::paths::get_kernel_path();
    if !kernel_source.is_file() {
        return Err(format!(
            "内核文件不存在，无法安装 TUN 辅助服务: {}",
            kernel_source.display()
        ));
    }
    let helper_source = helper_binary_source()?;
    let owner_uid = nix::unistd::getuid().as_raw();
    let owner_gid = nix::unistd::getgid().as_raw();
    let script = build_install_script(&helper_source, &kernel_source, owner_uid, owner_gid);
    let script_path = std::env::temp_dir().join(format!(
        "singbox-tun-helper-install-{}.sh",
        std::process::id()
    ));
    fs::write(&script_path, script).map_err(|e| format!("写入 helper 安装脚本失败: {}", e))?;
    let quoted_script = shell_quote(&script_path.to_string_lossy());
    let shell_command = format!("/bin/sh {}", quoted_script);
    let apple_script = format!(
        "do shell script {} with administrator privileges",
        applescript_quote(&shell_command)
    );
    info!("准备安装 macOS TUN 辅助服务（将弹出一次管理员授权）");
    let output = Command::new("osascript")
        .arg("-e")
        .arg(&apple_script)
        .output();
    let _ = fs::remove_file(&script_path);
    let output = output.map_err(|e| format!("执行 osascript 失败: {}", e))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.contains("User canceled") || stderr.contains("-128") {
            return Err("已取消安装 macOS TUN 辅助服务".to_string());
        }
        return Err(format!(
            "安装 macOS TUN 辅助服务失败（退出码 {:?}）: {}",
            output.status.code(),
            stderr
        ));
    }
    if wait_until_ready(Duration::from_secs(5)) {
        info!("macOS TUN 辅助服务已就绪");
        Ok(())
    } else {
        let log_tail = fs::read_to_string(HELPER_LOG_PATH)
            .ok()
            .map(|content| {
                content
                    .lines()
                    .rev()
                    .take(5)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_default();
        Err(format!(
            "macOS TUN 辅助服务安装后未就绪（{}）。{}",
            HELPER_SOCKET_PATH, log_tail
        ))
    }
}

pub async fn ensure_installed() -> Result<bool, String> {
    if helper_ready_for_current_kernel() {
        return Ok(true);
    }
    tokio::task::spawn_blocking(install_helper_blocking)
        .await
        .map_err(|e| format!("安装 macOS TUN 辅助服务任务异常: {}", e))??;
    if helper_ready_for_current_kernel() {
        Ok(true)
    } else {
        // 已安装但内核副本与当前内核不一致（极少数并发更新场景）：重装一次。
        tokio::task::spawn_blocking(install_helper_blocking)
            .await
            .map_err(|e| format!("安装 macOS TUN 辅助服务任务异常: {}", e))??;
        if helper_ready_for_current_kernel() {
            Ok(true)
        } else {
            Err("macOS TUN 辅助服务已安装但未与当前内核保持一致，请重试".to_string())
        }
    }
}

/// 由 helper 托管的 TUN 内核会话。连接断开即租约结束，helper 会停止并回收内核。
pub struct HelperSession {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    pid: u32,
    stderr_path: PathBuf,
}

impl HelperSession {
    pub fn start(config_path: &Path, work_dir: &Path) -> Result<Self, String> {
        let stream = connect_socket()?;
        let writer = stream
            .try_clone()
            .map_err(|e| format!("复制 helper 连接失败: {}", e))?;
        let mut reader = BufReader::new(stream);
        let mut writer = writer;
        let config_str = config_path.to_string_lossy().to_string();
        let work_str = work_dir.to_string_lossy().to_string();
        let request = HelperRequest {
            action: "start",
            config_path: Some(&config_str),
            work_dir: Some(&work_str),
        };
        send_request(&mut writer, &request)?;
        let reply = read_reply(&mut reader)?;
        if !reply.ok {
            return Err(reply
                .error
                .unwrap_or_else(|| "helper 启动 TUN 内核被拒绝".to_string()));
        }
        let pid = reply
            .pid
            .ok_or_else(|| "helper 未返回内核 PID".to_string())?;
        let stderr_path = work_dir.join(STDERR_FILE_NAME);
        let _ = reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(8)));
        Ok(Self {
            reader,
            writer,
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
        };
        if send_request(&mut self.writer, &request).is_err() {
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
        };
        send_request(&mut self.writer, &request)?;
        let reply = read_reply(&mut self.reader)?;
        if reply.ok {
            Ok(())
        } else {
            Err(reply
                .error
                .unwrap_or_else(|| "helper 停止 TUN 内核失败".to_string()))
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

impl Drop for HelperSession {
    fn drop(&mut self) {
        use std::net::Shutdown;
        // 正常 stop 后这里只是关闭；异常路径（清理失败 / 任务取消）closes 连接即触发 helper 停止内核。
        let _ = self.writer.shutdown(Shutdown::Both);
    }
}

pub async fn cleanup_legacy_kernels() {
    let result = tokio::task::spawn_blocking(|| {
        one_shot(&HelperRequest {
            action: "cleanup",
            config_path: None,
            work_dir: None,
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

    #[test]
    fn install_script_quotes_paths_and_embeds_plist() {
        let script = build_install_script(
            Path::new("/Applications/My App.app/Contents/MacOS/singbox-tun-helper"),
            Path::new("/Users/a b/Library/Application Support/sing-box-windows/sing-box/sing-box"),
            501,
            20,
        );
        assert!(script.contains("'/Applications/My App.app/Contents/MacOS/singbox-tun-helper'"));
        assert!(script.contains(
            "'/Users/a b/Library/Application Support/sing-box-windows/sing-box/sing-box'"
        ));
        assert!(script.contains("<string>--owner-uid</string>"));
        assert!(script.contains("<string>501</string>"));
        assert!(script.contains("launchctl bootstrap system \"$plist_path\""));
        assert!(script.contains("SINGBOX_TUN_HELPER_PLIST"));
        let path = std::env::temp_dir().join(format!(
            "sbw-helper-script-syntax-{}.sh",
            std::process::id()
        ));
        std::fs::write(&path, &script).unwrap();
        let status = std::process::Command::new("/bin/sh")
            .arg("-n")
            .arg(&path)
            .status()
            .unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(status.success(), "install script has shell syntax errors");
    }

    #[test]
    fn applescript_quote_escapes_backslash_and_quote() {
        assert_eq!(applescript_quote("a\"b\\c"), "a\\\"b\\\\c");
    }
}
