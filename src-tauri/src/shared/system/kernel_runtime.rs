//! 内核运行时能力抽象（共享层 ↔ 平台壳的接缝）。
//!
//! ## 为什么需要它
//!
//! 共享层要做的事（订阅切换后拉起内核、写入站配置、判断内核是否在跑）在
//! **桌面端与安卓端是两套完全不同的实现**：
//!
//! | | 桌面端 | 安卓端 |
//! | --- | --- | --- |
//! | 内核形态 | 外置 `sing-box` 进程 | 进程内 libbox（`libbox.aar`） |
//! | 启停 | `ProcessManager` 拉起 / 结束子进程 | Kotlin VPN 层持有内核 |
//! | 入站配置 | 改写活动配置文件 | 更新 libbox 配置 |
//! | 存活判定 | 端口探测 + 托管句柄 + 平台进程扫描 | libbox 句柄 + gRPC 端口 |
//!
//! 如果共享层直接调用桌面实现，安卓目标就会被迫连带编译托盘 / 窗口装饰 /
//! 提权 / Windows 平台扫描——与「依赖按平台拆分」的设计决定冲突。
//!
//! 所以这里定义 **trait**，由各平台壳注入实现：共享层只表达「要内核做什么」，
//! 不关心「内核怎么跑」。
//!
//! ## 注入方式
//!
//! 通过 Tauri 的状态管理（`app.manage(...)` / `app.state::<...>()`）：
//! - 桌面端在 `lib.rs` 的 setup 里注册 [`DesktopKernelRuntime`]；
//! - 安卓端（子项目②）注册自己的实现。
//!
//! 这样两端共用同一份业务代码，也不需要条件编译。

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use crate::shared::system::kernel_health::KernelHealth;
use crate::shared::system::kernel_installation::KernelInstallation;
use kernel_contract::KernelKind;

/// 共享层持有的内核运行时实现。
pub type SharedKernelRuntime = Arc<dyn KernelRuntime>;

/// 按订阅首选内核调整活跃内核的结果。
#[derive(Debug, Clone)]
pub struct KernelSelectionOutcome {
    pub active_kernel: KernelKind,
    /// 是否真正发生了内核切换（目标与当前一致或平台不支持时为 false）。
    pub switched: bool,
}

/// 内核运行时能力。
///
/// 实现方负责「怎么跑」，调用方只表达「要什么」。
pub trait KernelRuntime: Send + Sync {
    /// 内核健康快照（端口探测 + 平台特有证据）。
    ///
    /// 返回 `None` 表示本平台无法给出健康结论（例如安卓端 libbox 尚未启动）。
    ///
    /// 端口探测本身在共享层（[`crate::shared::system::kernel_health`]），
    /// 平台差异只在「平台特有证据」：桌面端是托管进程句柄 + 系统进程扫描，
    /// 安卓端是 libbox 句柄。
    fn health(&self, app: &AppHandle) -> BoxFuture<'_, Option<KernelHealth>>;

    /// 内核安装态（文件层事实）。
    fn installation(&self, app: &AppHandle) -> BoxFuture<'_, KernelInstallation>;

    /// 用已保存的配置自动管理内核（必要时启动 / 重启）。
    ///
    /// `force_restart` 为真时即使内核在跑也要重启；`reason` 只用于日志。
    fn auto_manage(&self, app: &AppHandle, force_restart: bool, reason: &str) -> BoxFuture<'_, ()>;

    /// 激活订阅前按订阅首选内核调整活跃内核。
    ///
    /// 桌面端会停止正在运行的旧内核并落库新选择（不负责拉起，由随后的配置应用流程启动）；
    /// 移动端仅支持 sing-box，Mihomo 偏好会保持当前内核不变。
    fn select_kernel(
        &self,
        app: &AppHandle,
        target: KernelKind,
    ) -> BoxFuture<'_, Result<KernelSelectionOutcome, String>>;
}

/// 共享层使用的 future 别名（与 `singbox-api` 的 `BoxFuture` 同一形状）。
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// 从 `AppHandle` 取内核运行时实现。
///
/// 未注册时返回明确错误——而不是 panic 或静默降级，
/// 否则「忘记注入」会变成一个难以定位的线上问题。
pub fn kernel_runtime(app: &AppHandle) -> Result<SharedKernelRuntime, String> {
    app.try_state::<SharedKernelRuntime>()
        .map(|state| state.inner().clone())
        .ok_or_else(|| "内核运行时未初始化（平台壳未注册 KernelRuntime 实现）".to_string())
}

/// 取内核运行时实现，未注册时退化为 `None`。
///
/// 用于「拿不到就算了」的可选路径（如健康探测）。
pub fn kernel_runtime_opt(app: &AppHandle) -> Option<SharedKernelRuntime> {
    app.try_state::<SharedKernelRuntime>()
        .map(|state| state.inner().clone())
}

/// 用已保存的配置自动管理内核（必要时启动 / 重启）。
///
/// 共享层统一入口：具体怎么启停由平台壳注入的实现决定
/// （桌面端拉起外置进程，安卓端更新进程内 libbox）。
///
/// 未注册实现时只告警、不中断业务流程——自动管理是「尽力而为」的辅助动作，
/// 不该让一次订阅保存直接失败。
pub async fn auto_manage_kernel(app: &AppHandle, force_restart: bool, reason: &str) {
    match kernel_runtime(app) {
        Ok(runtime) => runtime.auto_manage(app, force_restart, reason).await,
        Err(e) => {
            tracing::warn!("跳过内核自动管理({}): {}", reason, e);
        }
    }
}

/// 按订阅首选内核调整活跃内核（平台壳实现具体切换方式）。
pub async fn select_kernel(
    app: &AppHandle,
    target: KernelKind,
) -> Result<KernelSelectionOutcome, String> {
    kernel_runtime(app)?.select_kernel(app, target).await
}
