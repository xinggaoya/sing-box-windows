//! 桌面专属的系统服务：托盘后台任务、提权、系统代理、窗口装饰、应用内更新。

pub mod background_tasks;
pub mod elevation;
#[cfg(target_os = "macos")]
pub mod macos_tun_helper;
pub mod sudo_service;
pub mod system_service;
pub mod window_chrome;
