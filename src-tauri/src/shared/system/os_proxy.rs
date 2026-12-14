//! 系统代理控制能力（共享层 ↔ 平台壳的接缝）。
//!
//! 桌面端需要维护操作系统层面的代理开关（Windows 写注册表 / WinHTTP，
//! macOS 写网络设置）；安卓端走 VPN 层接管全部流量，**不需要**系统代理，
//! 因此注入一个空实现即可。
//!
//! 与 [`crate::shared::system::kernel_runtime`] 一样，这里用 trait 而不是
//! 条件编译：共享层只表达「把代理开关应用到系统」，不关心平台细节。

use std::sync::Arc;

use tauri::{AppHandle, Manager};

use crate::shared::system::proxy_runtime::ProxyRuntimeState;

/// 共享层持有的系统代理控制器。
pub type SharedOsProxyController = Arc<dyn OsProxyController>;

/// 系统代理控制能力。
pub trait OsProxyController: Send + Sync {
    /// 把代理运行态应用到操作系统。
    ///
    /// 实现方只报告日志、不向上抛错：系统代理开关失败不应让
    /// 「切换代理模式」整体失败（入站配置已经写好了）。
    fn apply(&self, state: &ProxyRuntimeState);
}

/// 什么都不做的实现（安卓端：VPN 层接管全部流量，不需要系统代理）。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopOsProxyController;

impl OsProxyController for NoopOsProxyController {
    fn apply(&self, _state: &ProxyRuntimeState) {}
}

/// 从 `AppHandle` 取系统代理控制器。
pub fn os_proxy_controller(app: &AppHandle) -> Result<SharedOsProxyController, String> {
    app.try_state::<SharedOsProxyController>()
        .map(|state| state.inner().clone())
        .ok_or_else(|| "系统代理控制器未初始化（平台壳未注册 OsProxyController 实现）".to_string())
}

/// 取系统代理控制器，未注册时退化为 `None`。
pub fn os_proxy_controller_opt(app: &AppHandle) -> Option<SharedOsProxyController> {
    app.try_state::<SharedOsProxyController>()
        .map(|state| state.inner().clone())
}
