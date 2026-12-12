// App module - Main application services
//
// ⚠️ 本模块正在被拆分为 `crate::shared`（桌面与安卓共用）与
//    `crate::desktop`（桌面专属）两层；共享部分已迁出，
//    桌面专属部分将在下一步迁入 `crate::desktop`，之后本模块整体删除。

pub mod constants;
pub mod singbox;

// sing-box 1.14+ 官方 gRPC API 客户端（替代 experimental.clash_api）
// gRPC 客户端已独立成 crate（`singbox-api`），这里转出以保持既有路径可用。
pub use singbox_api;

// Core services
pub mod core {
    pub mod kernel_auto_manage;
    pub mod kernel_service;
    pub mod proxy_service;
}

// System services
pub mod system {
    pub mod elevation;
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
pub use system::system_service;
pub use system::update_service;
pub use tray as tray_service;

// Re-export constants for backward compatibility
pub use constants::common::log;
pub use constants::common::messages;
pub use constants::core::config;
pub use constants::core::paths;
pub use constants::core::process;
pub use constants::network::api;
pub use constants::network::network_config;
pub use constants::system::registry;
