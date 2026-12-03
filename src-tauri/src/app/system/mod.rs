// System services module
// Contains system-level functionality and update management
//
// ⚠️ **本文件当前不参与编译**：模块树是在 `src/app/mod.rs` 里用内联
// `pub mod system { … }` 声明的（Rust 不会再去加载 `system/mod.rs`）。
// 新增 system 模块请改 `src/app/mod.rs` 的内联声明，否则改动不会生效。

pub mod backup_service;
pub mod background_tasks;
pub mod system_service;
pub mod update_service;
pub mod config_service;
pub mod startup_refresh_service;
pub mod sudo_service;

pub use backup_service::*;
pub use background_tasks::*;
pub use system_service::*;
pub use update_service::*;
pub use config_service::*;
pub use startup_refresh_service::*;
pub use sudo_service::*;
