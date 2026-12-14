//! `singbox-core`：与平台无关的 sing-box 配置业务逻辑。
//!
//! ## 这个 crate 装什么
//!
//! - [`model`]：应用配置模型（`AppConfig` / `Subscription` / 自定义规则等）与实体模型。
//! - [`tun_profile`]：TUN 适配器的参数归一化与 inbound 渲染。
//! - [`config`]：sing-box 配置的**生成 / 补丁 / 校验前置**逻辑（不含内核进程调用）。
//! - [`subscription`]：订阅内容解析（sing-box JSON / Clash YAML / URI 列表 / base64）。
//! - [`platform`]：平台差异的参数化表达（[`platform::PlatformProfile`]），
//!   供桌面 / 安卓 / 将来的 iOS 各自构造后注入共享层。
//!
//! ## 这个 crate 不装什么（硬约束）
//!
//! 不得引入 `tauri` / `sqlx` / `reqwest` / `tokio`：桌面端与移动端要共用同一份
//! 模型与配置生成逻辑，一旦沾上桌面运行时依赖，移动端就无法复用。
//!
//! 平台相关的信息（内核工作目录、rule-set 本地缓存目录等）通过
//! [`config::GenPaths`] **注入**，而不是在 crate 内部去读全局状态。

pub mod config;
pub mod model;
pub mod platform;
pub mod subscription;
pub mod tun_profile;
