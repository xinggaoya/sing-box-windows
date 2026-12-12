// Core services module
// Contains kernel and proxy management functionality

pub mod kernel_service;
pub mod kernel_auto_manage;
pub mod proxy_service;

// TUN profile 已迁移到 `singbox-core`；这里只做再导出，
// 保证既有的 `app::core::tun_profile::*` 路径不变，调用方无需修改 import。
pub use singbox_core::tun_profile;
