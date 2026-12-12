pub mod database;
pub mod enhanced_storage_service;
pub mod error;

// 已迁移到 `singbox-core` 的模型：这里只做再导出，
// 保证既有的 `app::storage::state_model::*` / `app::storage::custom_rule::*` 路径不变，
// 调用方无需修改 import。
pub use singbox_core::model::custom_rule;
pub use singbox_core::model::state_model;

// 重新导出新模型
pub use database::*;
pub use error::*;
pub use singbox_core::model::state_model::*;

// 重新导出新服务
pub use enhanced_storage_service::*;
