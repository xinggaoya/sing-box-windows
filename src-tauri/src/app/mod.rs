// App module - Main application services
pub mod constants;
pub mod storage; // 重新启用存储模块

// sing-box 1.14+ 官方 gRPC API 客户端（替代 experimental.clash_api）
// gRPC 客户端已独立成 crate（`singbox-api`），这里转出以保持既有路径可用。
pub use singbox_api;

// sing-box 配置生成与设置同步
pub mod singbox;

// Core services
pub mod core {
    pub mod kernel_auto_manage;
    pub mod kernel_service;
    pub mod proxy_service;
    // TUN profile 已迁移到 `singbox-core`；这里只做再导出，
    // 保证既有的 `app::core::tun_profile::*` 路径不变，调用方无需修改 import。
    pub use singbox_core::tun_profile;
}

// Network services
pub mod network {
    pub mod subscription_service;
}

// System services
pub mod system {
    pub mod background_tasks;
    pub mod backup_service;
    pub mod config_service;
    pub mod elevation;
    pub mod rule_set_cache_service;
    pub mod startup_refresh_service;
    pub mod startup_restore_service;
    pub mod sudo_service;
    pub mod system_service;
    pub mod update_service;
    pub mod window_chrome;
}

// Tray services
pub mod tray;

// Re-exports for backward compatibility
pub use core::kernel_auto_manage;
pub use core::kernel_service;
pub use core::proxy_service;
pub use network::subscription_service;
pub use system::background_tasks;
pub use system::backup_service;
pub use system::config_service;
pub use system::startup_refresh_service;
pub use system::startup_restore_service;
pub use system::system_service;
pub use system::update_service;
pub use tray as tray_service;

// Re-export storage service
pub use storage::*; // 重新启用存储模块

// Re-export constants for backward compatibility
pub use constants::common::log;
pub use constants::common::messages;
pub use constants::core::config;
pub use constants::core::paths;
pub use constants::core::process;
pub use constants::network::api;
pub use constants::network::network_config;
pub use constants::system::registry;
