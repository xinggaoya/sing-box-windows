//! 应用配置模型与实体模型。
//!
//! 这些结构体是前后端共享的事实来源（`ts-rs` 会把它们导出到
//! `src/types/generated/`），因此**不得**依赖任何平台运行时。

pub mod custom_rule;
pub mod entity;
pub mod state_model;
pub mod wifi_proxy;

pub use custom_rule::CustomRule;
pub use state_model::{
    AppConfig, LocaleConfig, StartupPreferences, Subscription, ThemeConfig, UpdateConfig,
    WindowConfig,
};
pub use wifi_proxy::{
    evaluate_wifi_policy, WifiDecision, WifiDisconnectedAction, WifiProbeState, WifiProxyAction,
    WifiProxyConfig, WifiRuleMode, WifiStatus, WIFI_PROXY_STORAGE_KEY,
};
