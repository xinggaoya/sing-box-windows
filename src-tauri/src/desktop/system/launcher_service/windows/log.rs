//! 启动器服务 / helper 专用文件日志。
//!
//! 绝不初始化全局 tracing subscriber，也不调用 `log_util`，
//! 避免服务或 helper 进程和主程序日志目录/插件产生耦合。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 1024 * 1024;

fn log_file_path() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join("sing-box-windows").join("launcher-service.log")
}

/// 追加写入一行日志；超过 1 MB 时先截断再写。
pub fn log_line(level: &str, message: &str) {
    let path = log_file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let truncate = fs::metadata(&path)
        .map(|m| m.len() >= MAX_LOG_BYTES)
        .unwrap_or(false);

    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .append(!truncate)
        .truncate(truncate)
        .open(&path);

    if let Ok(mut file) = file {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let pid = std::process::id();
        let _ = writeln!(file, "[{}][pid={}][{}] {}", ts, pid, level, message);
    }
}
