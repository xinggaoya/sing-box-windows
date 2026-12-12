//! **共享层**：桌面端与安卓端共用的业务逻辑。
//!
//! 子项目②起，安卓端（Tauri 移动目标）会直接引用这一层——
//! 订阅下载与解析、配置生成与校验、自定义规则、存储与备份、
//! 内核 gRPC 桥接都在这里，**两端各只有一份实现**。
//!
//! 桌面专属的部分（托盘、窗口装饰、外置内核进程管理、提权、进程工具）
//! 在 `crate::desktop`。
//!
//! ⚠️ 本层不得依赖桌面专属能力（`crate::desktop::*`）；
//!    平台差异用**参数**表达（见 `singbox_core::config::GenPaths`），
//!    而不是条件编译。

pub mod config_validator;
pub mod proxy_service;
pub mod storage;
pub mod subscription;
pub mod system;
pub mod utils;
