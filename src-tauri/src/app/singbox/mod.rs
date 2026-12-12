//! sing-box 配置相关的公共逻辑
//!
//! 这里集中放置“配置生成 / 设置同步 / 节点注入”等能力，避免散落在订阅模块里做模板替换。

// 核心的生成 / 补丁逻辑已迁移到 `singbox-core`；这里只做再导出，
// 保证既有的 `app::singbox::common::*` 等路径不变，调用方无需修改 import。
pub use singbox_core::config::{
    common, config_generator, config_intent, config_render, config_rules, ownership, settings_patch,
};

// 路径注入（内核工作目录 / rule-set 缓存目录）：由桌面端按当前运行时状态构造。
pub mod gen_paths;

pub mod config_validator;
