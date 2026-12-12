//! 桌面端当前运行时的路径参数（注入给共享核心的配置生成逻辑）。
//!
//! 共享核心 `singbox-core` 不读桌面端的全局状态：内核工作目录与 rule-set 本地缓存目录
//! 由这里按当前运行时构造后注入，保证配置生成结果与搬迁前完全一致：
//!
//! - 内核工作目录：`paths::get_kernel_work_dir()`（恒有值）；
//! - rule-set 本地缓存目录：`rule_set_cache_service::cache_dir()`，
//!   **未初始化时为 `None`**（例如单测环境），此时配置里不写 `initial_path`。

use crate::app::constants::paths;
use crate::shared::system::rule_set_cache_service;
use singbox_core::config::GenPaths;

/// 按桌面端当前运行时状态构造 [`GenPaths`]。
pub fn default_gen_paths() -> GenPaths {
    GenPaths {
        kernel_work_dir: Some(paths::get_kernel_work_dir()),
        rule_set_cache_dir: rule_set_cache_service::cache_dir().cloned(),
    }
}
