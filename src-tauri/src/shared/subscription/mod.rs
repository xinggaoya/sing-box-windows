//! 订阅服务：订阅下载、解析、切换、回滚（桌面与安卓共用）。
//!
//! 订阅内容解析（Clash YAML / base64 / URI）已迁移到 `singbox-core`
//! （`singbox_core::subscription::parser`），这里只做「下载 + 落盘 + 切内核」。

pub mod subscription_service;
