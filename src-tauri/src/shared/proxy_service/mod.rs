//! 代理服务（桌面与安卓共用部分）。
//!
//! - [`grpc_bridge`]：前端命令 → sing-box 1.14 官方 gRPC API 的桥接
//! - [`status`]：内核状态快照与网络质量测试
//! - [`custom_rule_crud`]：自定义规则的增删改查（走「写配置 + 重启内核」）
//! - [`route_rule_reader`]：读活动配置文件的 `route.rules` 展示运行时路由规则
//! - [`platform_policy`]：按平台给出策略差异
//!
//! ⚠️ Tauri 的 `#[tauri::command]` 会生成 `__cmd__xxx` 辅助符号，
//! **不会**被 glob 再导出传递，因此 `lib.rs` 中的命令注册直接引用子模块路径
//! （如 `proxy_service::grpc_bridge::get_groups`），而非经本文件转发。

pub mod connection_state;
pub mod custom_rule_crud;
pub mod event_relay;
pub mod grpc_bridge;
pub mod mihomo_api;
pub mod platform_policy;
pub mod route_rule_reader;
pub mod status;
