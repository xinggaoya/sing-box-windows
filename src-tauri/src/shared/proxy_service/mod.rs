//! 代理服务（桌面与安卓共用部分）。
//!
//! - [`adapter`]：内核适配器契约（按活跃内核分派控制面/诊断/启动钩子）
//! - [`commands`]：统一 Tauri 命令门面（委托给活跃内核适配器）
//! - [`kernels`]：各内核的适配器实现（`singbox/`、`mihomo/`）
//! - [`event_relay`]：事件中继公共运行时（任务表/停止/退避/统一事件发射）
//! - [`status`]：内核状态快照与网络质量测试
//! - [`custom_rule_crud`]：自定义规则的增删改查（走「写配置 + 重启内核」）
//! - [`route_rule_reader`]：读活动配置文件的 `route.rules` 展示运行时路由规则
//! - [`platform_policy`]：按平台给出策略差异
//!
//! ⚠️ Tauri 的 `#[tauri::command]` 会生成 `__cmd__xxx` 辅助符号，
//! **不会**被 glob 再导出传递，因此 `lib.rs` 中的命令注册直接引用子模块路径
//! （如 `proxy_service::commands::get_groups`），而非经本文件转发。
//!
//! 新增内核的接入清单见 `docs/multi-kernel-architecture.md`。

pub mod adapter;
pub mod commands;
pub mod connection_state;
pub mod custom_rule_crud;
pub mod event_relay;
pub mod kernels;
pub mod platform_policy;
pub mod route_rule_reader;
pub mod status;
