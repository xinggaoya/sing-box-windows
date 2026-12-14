//! **共享层**：桌面端与安卓端共用的业务逻辑。
//!
//! 子项目②起，安卓端（Tauri 移动目标）会直接引用这一层——
//! 订阅下载与解析、配置生成与校验、自定义规则、存储与备份、
//! 内核 gRPC 桥接都在这里，**两端各只有一份实现**。
//!
//! 桌面专属的部分（托盘、窗口装饰、外置内核进程管理、提权、进程工具）
//! 在 `crate::desktop`。
//!
//! ## 平台差异如何隔离
//!
//! 本层**不允许**出现 `crate::desktop::*` 的引用——安卓目标编译时不应
//! 连带编译托盘 / 窗口装饰 / 外置内核 / 提权 / Windows 平台扫描。
//!
//! 差异通过三种方式表达：
//!
//! | 方式 | 用在哪 | 例子 |
//! | --- | --- | --- |
//! | **参数** | 配置生成 | [`singbox_core::config::GenPaths`]、`PlatformProfile` |
//! | **trait 注入** | 需要宿主能力的动作 | [`system::kernel_runtime::KernelRuntime`］（内核怎么跑）、[`system::os_proxy::OsProxyController`]（系统代理怎么开关） |
//! | **纯函数下沉** | 平台无关的判定逻辑 | [`system::kernel_health`]（存活判定）、[`system::kernel_installation`]（安装态）、[`system::kernel_state`]（状态机） |
//!
//! trait 实现由各平台壳在 `setup` 里注册（`app.manage(...)`）：
//! 桌面端注册 `DesktopKernelRuntime` / `DesktopOsProxyController`，
//! 安卓端（子项目②）注册自己的实现。
//!
//! ⚠️ **新增代码不要在本层引用 `crate::desktop::*`**。

pub mod config_validator;
pub mod proxy_service;
pub mod storage;
pub mod subscription;
pub mod system;
pub mod utils;
