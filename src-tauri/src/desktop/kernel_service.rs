use crate::desktop::process::manager::ProcessManager;
use std::sync::Arc;

lazy_static::lazy_static! {
    // 共享层（status.rs 判断「内核是否由本程序托管」）也要读它，
    // 所以可见性从 pub(super) 放宽到 pub(crate)。
    pub(crate) static ref PROCESS_MANAGER: Arc<ProcessManager> =
        Arc::new(ProcessManager::new());
}

pub mod archive;
pub mod download;
pub mod embedded;
pub mod guard;
pub mod import;
pub mod log_rotation;
pub mod orchestrator;
pub mod runtime;
pub mod status;
pub mod switch;
pub mod utils;
pub mod versioning;

pub use download::download_kernel;
pub use import::{import_kernel_executable, pick_kernel_import_file};
pub use orchestrator::current_state_version;
pub use runtime::{
    apply_proxy_settings, kernel_restart_fast, kernel_start_enhanced, kernel_stop_enhanced,
    orchestrated_restart_kernel, orchestrated_start_kernel, orchestrated_stop_kernel,
    resolve_proxy_runtime_state, start_kernel_with_state, stop_kernel, ProxyOverrides,
    ResolvedProxyState,
};
// 内核状态机是平台无关的业务逻辑（启动尝试 / 就绪状态 / 诊断归因），已下沉到共享层。
pub use crate::shared::system::kernel_state::{
    KernelRuntimeConfig, KernelState, KernelStateManager, KERNEL_STATE,
};
pub use status::{
    get_system_uptime, is_kernel_running, is_kernel_running_ref, kernel_check_health,
    kernel_check_health_ref,
};
pub use switch::set_active_kernel;
pub use versioning::{check_config_validity, check_kernel_version, get_latest_kernel_version_cmd};
