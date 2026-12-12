//! 存储层：SQLite + 应用配置持久化（桌面与安卓共用）。
//!
//! 模型（`AppConfig` / `CustomRule`）已迁移到 `singbox-core`，
//! 调用方直接 `use singbox_core::model::…`，这里**不再做再导出**。

pub mod database;
pub mod enhanced_storage_service;
pub mod error;
