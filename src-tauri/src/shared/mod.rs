//! **共享层**：桌面端与安卓端共用的业务逻辑。
//!
//! 子项目②起，安卓端（Tauri 移动目标）会直接引用这一层——
//! 订阅下载与解析、配置生成与校验、自定义规则、存储与备份、
//! 内核 gRPC 桥接都在这里，**两端各只有一份实现**。
//!
//! 桌面专属的部分（托盘、窗口装饰、外置内核进程管理、提权、进程工具）
//! 在 `crate::desktop`。
//!
//! ## ⚠️ 当前仍依赖桌面专属能力（`crate::desktop::*`）——这是安卓端的**待解耦点**
//!
//! 本层目前有 **18 处**引用 `crate::desktop::*`（分布在 9 个文件里），分三类：
//!
//! | 位置 | 引用 | 性质 |
//! | --- | --- | --- |
//! | `system/config_service.rs` | `desktop::gen_paths` | 路径注入 |
//! | `storage/enhanced_storage_service.rs` | `desktop::gen_paths`、`desktop::kernel_auto_manage` | 路径注入 / 内核自动管理 |
//! | `subscription/subscription_service.rs` | `desktop::gen_paths`、`desktop::inbound_writer`、`desktop::kernel_auto_manage` | 路径注入 / 写 inbound / 内核自动管理 |
//! | `subscription/subscription_service/helpers.rs` | `desktop::inbound_writer::ProxyRuntimeState` | 写 inbound |
//! | `system/backup_service.rs` | `desktop::kernel_auto_manage` | 内核自动管理 |
//! | `system/background_tasks.rs` | `desktop::kernel_service::status`、`desktop::system::update_service` | 内核健康 / 应用内更新 |
//! | `proxy_service/status.rs` | `desktop::kernel_service::{PROCESS_MANAGER,health,state,installation}`、`desktop::platform::{is_process_running,get_kernel_executable_name}` | 内核进程状态 |
//! | `config_validator.rs` | `desktop::platform::configure_std_command` | **起子进程校验**（Windows 专属） |
//! | `subscription/subscription_service/parser_kernel_check.tests.rs` | `desktop::platform::configure_std_command` | 同上（仅测试） |
//! 分类：**路径注入**（`gen_paths`）、**写 inbound / 内核自动管理**（`inbound_writer`、
//! `kernel_auto_manage`）、**内核进程状态**（`kernel_service::*`、`platform::is_process_running`）、
//! **起子进程校验**（`platform::configure_std_command`，Windows 专属）、
//! **应用内更新**（`system::update_service`，安卓走应用商店不适用）。
//!
//! **子项目②（安卓打通）开工前必须把它们改成参数 / trait 注入**，
//! 否则安卓目标会连带编译 `desktop/`（托盘 / 窗口装饰 / 外置内核 / 提权 / Windows 平台扫描），
//! 与「依赖按平台拆分」的设计决定冲突。
//!
//! 改造方向（②的前置任务，不在①范围内）：把上述能力抽成 trait，
//! 由各平台壳注入实现；平台差异用**参数**表达
//! （见 `singbox_core::config::GenPaths`），而不是条件编译。
//!
//! ⚠️ 改造前**不要**新增对 `crate::desktop::*` 的引用。

pub mod config_validator;
pub mod proxy_service;
pub mod storage;
pub mod subscription;
pub mod system;
pub mod utils;
