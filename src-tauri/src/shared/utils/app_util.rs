use crate::constants::messages;
use std::path::PathBuf;
use std::sync::OnceLock;
use tracing::error;

/// 工作目录覆盖（由平台壳在启动时注入）。
///
/// 桌面端不需要覆盖——各平台的数据目录规则由本模块自己算。
/// 安卓端**必须**覆盖：`dirs::cache_dir()` 落在缓存目录，
/// 系统随时可以清空，配置与数据库会一起丢。应用的持久化目录是
/// `context.filesDir`（Tauri 的 `app.path().app_data_dir()` 即指向它）。
static WORK_DIR_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// 注入工作目录（仅首次生效）。
///
/// 返回 false 表示已经有值了——重复注入通常是 bug，调用方应当发现它。
pub fn set_work_dir_override(dir: PathBuf) -> bool {
    WORK_DIR_OVERRIDE.set(dir).is_ok()
}

/// 工作目录是否已被外部覆盖。
pub fn has_work_dir_override() -> bool {
    WORK_DIR_OVERRIDE.get().is_some()
}

/// 按平台规则解析工作目录（不含覆盖值）。
fn resolve_work_dir() -> PathBuf {
    if cfg!(target_os = "windows") {
        // Windows: %LOCALAPPDATA%\sing-box-windows
        std::env::var("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("sing-box-windows"))
            .unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData\sing-box-windows"))
    } else if cfg!(target_os = "linux") {
        // Linux: ~/.local/share/sing-box-windows
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("sing-box-windows")
    } else if cfg!(target_os = "macos") {
        // macOS: ~/Library/Application Support/sing-box-windows
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("sing-box-windows")
    } else {
        // 其他系统使用默认缓存目录
        dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("sing-box-windows")
    }
}

// 获取工作目录（同步版本）
pub fn get_work_dir_sync() -> String {
    let cache_dir = if let Some(dir) = WORK_DIR_OVERRIDE.get() {
        dir.clone()
    } else {
        resolve_work_dir()
    };

    // 确保目录存在
    if let Err(e) = std::fs::create_dir_all(&cache_dir) {
        error!("{}: {}", messages::ERR_CREATE_DIR_FAILED, e);
    }

    cache_dir.to_str().unwrap_or(".").to_string()
}

/// 获取工作目录
pub async fn get_work_dir() -> String {
    let cache_dir = if let Some(dir) = WORK_DIR_OVERRIDE.get() {
        dir.clone()
    } else {
        resolve_work_dir()
    };

    // 确保目录存在
    if let Err(e) = tokio::fs::create_dir_all(&cache_dir).await {
        error!("{}: {}", messages::ERR_CREATE_DIR_FAILED, e);
    }

    cache_dir.to_str().unwrap_or(".").to_string()
}

/// 获取服务路径
pub fn get_service_path() -> PathBuf {
    // 获取可执行程序路径
    let exe_path = std::env::current_exe().expect("无法获取可执行程序路径");
    let work_dir = exe_path
        .parent()
        .expect("无法获取可执行程序父目录")
        .to_str()
        .expect("无法将父目录路径转换为字符串");

    // 根据平台确定可执行文件名
    let service_name = if cfg!(target_os = "windows") {
        "sing-box-service.exe"
    } else {
        "sing-box-service"
    };

    PathBuf::from(&work_dir)
        .join("src")
        .join("config")
        .join(service_name)
}

#[cfg(test)]
#[path = "app_util.tests.rs"]
mod tests;
