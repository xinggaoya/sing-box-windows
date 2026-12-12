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
pub mod event;
pub mod guard;
pub mod health;
pub mod import;
pub mod installation;
pub mod log_rotation;
pub mod orchestrator;
pub mod runtime;
pub mod state;
pub mod status;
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
pub use state::{KernelRuntimeConfig, KernelState, KernelStateManager, KERNEL_STATE};
pub use status::{
    get_system_uptime, is_kernel_running, is_kernel_running_ref, kernel_check_health,
    kernel_check_health_ref,
};
pub use versioning::{check_config_validity, check_kernel_version, get_latest_kernel_version_cmd};
