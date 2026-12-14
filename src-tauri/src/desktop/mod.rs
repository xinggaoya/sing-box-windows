//! **桌面专属层**：托盘、窗口装饰、外置内核进程管理、提权、平台工具。
//!
//! 这一层**不与安卓端共用**——安卓端（Tauri 移动目标）没有托盘、
//! 没有外置内核进程、没有窗口装饰、提权模型也不同。
//! 两端都要用的业务逻辑在 `crate::shared`。
//!
//! 平台差异（Windows / Linux / macOS）在本层的 `platform` 子模块里实现，
//! 共享层通过参数（而不是条件编译）接收差异。

pub mod inbound_writer;
pub mod kernel_auto_manage;
pub mod kernel_runtime;
pub mod kernel_service;
pub mod platform;
pub mod process;
pub mod system;
pub mod tray;
pub mod utils;
