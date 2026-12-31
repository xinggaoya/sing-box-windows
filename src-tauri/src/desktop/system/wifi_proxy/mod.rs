//! Windows Wi-Fi 自动切换代理服务。
//!
//! 职责划分：
//! - [`probe`]：原生 WLAN 状态探测与系统事件监听（Windows 走动态加载 `wlanapi.dll`，
//!   不静态链接，避免无无线服务组件的系统启动缺 DLL；非 Windows 返回 `Unsupported`）。
//! - [`monitor`]：事件驱动 + 低频兜底的后台监听循环、断连防抖、边沿触发（尊重用户手动覆盖）、
//!   启动期停核门禁与代理动作执行器（直连/代理模式、启停内核、系统代理开关）。
//! - [`commands`]：供前端设置页调用的 4 个桌面端 Tauri 命令。

pub mod commands;
pub mod monitor;
pub mod probe;

#[cfg(target_os = "windows")]
mod probe_windows;

pub use monitor::{should_suppress_kernel_autostart, start_wifi_monitor};
