//! sing-box 配置的生成 / 补丁 / 渲染逻辑。
//!
//! - [`common`]：共享常量与 DNS server 构造等公共工具。
//! - [`config_intent`]：把 [`crate::model::AppConfig`] 翻译成"配置语义"（`ConfigIntent`）。
//! - [`config_render`]：把 `ConfigIntent` 渲染成 JSON 片段。
//! - [`config_rules`]：DNS / 路由规则的构建。
//! - [`config_generator`]：从零生成一份完整配置。
//! - [`settings_patch`]：在已有配置上按 `ConfigIntent` 打补丁。
//! - [`ownership`]：标记"哪些字段归本程序所有"。
//! - [`paths`]：路径注入（[`GenPaths`]），替代原先直接读取桌面端全局状态的做法。

pub mod common;
pub mod config_generator;
pub mod config_intent;
pub mod config_render;
pub mod config_rules;
mod config_schema;
pub mod ownership;
pub mod paths;
pub mod settings_patch;

pub use paths::GenPaths;

#[cfg(test)]
#[path = "platform_profile.tests.rs"]
mod platform_profile_tests;
