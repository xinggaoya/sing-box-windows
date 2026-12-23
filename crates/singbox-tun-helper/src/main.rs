//! 跨平台 TUN 特权 helper（macOS LaunchDaemon / Linux systemd / Windows Service）。
//!
//! 三端共用同一套 JSON-over-IPC 协议：
//! - macOS: LaunchDaemon + Unix socket（`/var/run/cn.moncn.singbox.tun-helper.sock`）
//! - Linux: systemd system unit + Unix socket（`/run/cn.moncn.singbox.tun-helper.sock`）
//! - Windows: Windows Service (SCM) + Named Pipe（`\\\\.\\pipe\\cn.moncn.singbox.tun-helper`）
//!
//! GUI 永远普通权限；helper 以 root / SYSTEM 运行，只执行 root/admin 目录下固定内核副本。
//! 启动请求所在连接即会话租约：连接断开（GUI 正常退出或崩溃）立即停止并回收内核。

#[cfg(unix)]
#[path = "unix_impl.rs"]
mod unix_platform;

#[cfg(windows)]
mod win_impl;

pub const PROTOCOL_VERSION: u32 = 1;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(unix)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version") {
        println!("{}", VERSION);
        return;
    }
    if let Err(err) = unix_platform::unix_impl::run() {
        eprintln!("[helper] fatal: {}", err);
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version") {
        println!("{}", VERSION);
        return;
    }
    if let Err(err) = win_impl::main_entry(args) {
        eprintln!("[helper] fatal: {}", err);
        std::process::exit(1);
    }
}

#[cfg(not(any(unix, windows)))]
fn main() {
    eprintln!("singbox-tun-helper is not supported on this platform");
    std::process::exit(1);
}
