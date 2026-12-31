//! 桌面专属的系统服务：托盘后台任务、提权、系统代理、窗口装饰、应用内更新。

pub mod background_tasks;
pub mod elevation;
pub mod sudo_service;
pub mod system_service;
pub mod tun_service;
pub mod wifi_proxy;
pub mod window_chrome;
