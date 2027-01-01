//! 桌面端的内核运行时实现。
//!
//! 桌面端的内核是**外置 sing-box 进程**：由 [`ProcessManager`] 托管，
//! 存活证据有三条（端口 > 托管句柄 > 系统进程扫描），
//! 启停由 [`crate::desktop::kernel_service::orchestrator`] 编排。
//!
//! 安卓端（子项目②）会换成进程内 libbox 的实现——共享层代码不变。

use crate::desktop::kernel_auto_manage::auto_manage_with_saved_config;
use crate::desktop::kernel_service::PROCESS_MANAGER;
use crate::desktop::platform;
use crate::shared::storage::enhanced_storage_service::db_get_app_config;
use crate::shared::system::kernel_health::{probe_kernel, KernelHealth, TcpPortProbe};
use crate::shared::system::kernel_installation::{probe_installation_light, KernelInstallation};
use crate::shared::system::kernel_runtime::{BoxFuture, KernelRuntime, KernelSelectionOutcome};
use kernel_contract::KernelKind;
use tauri::AppHandle;

/// 桌面端内核运行时。
#[derive(Debug, Default, Clone, Copy)]
pub struct DesktopKernelRuntime;

impl KernelRuntime for DesktopKernelRuntime {
    fn health(&self, app: &AppHandle) -> BoxFuture<'_, Option<KernelHealth>> {
        // 克隆成 owned：future 不再借用入参，生命周期与 &self 解耦
        let app = app.clone();
        Box::pin(async move {
            // 端口以数据库为准（UI 改端口后写 db，内核用新端口启动），
            // 读不到时退回默认端口——探测失败只影响状态展示，不该让整个命令失败。
            let (api_port, proxy_port) = match db_get_app_config(app.clone()).await {
                Ok(config) => (config.api_port, config.proxy_port),
                Err(e) => {
                    tracing::warn!("读取端口配置失败，按默认端口探测: {}", e);
                    (
                        crate::constants::network_config::DEFAULT_API_PORT,
                        singbox_core::model::state_model::AppConfig::default().proxy_port,
                    )
                }
            };

            // 平台特有证据：托管句柄 + 系统进程扫描
            let managed_running = PROCESS_MANAGER.is_running().await;
            let platform_scanned =
                platform::is_process_running(platform::get_kernel_executable_name())
                    .await
                    .unwrap_or(false);

            Some(
                probe_kernel(
                    api_port,
                    proxy_port,
                    TcpPortProbe,
                    managed_running,
                    platform_scanned,
                )
                .await,
            )
        })
    }

    fn installation(&self, app: &AppHandle) -> BoxFuture<'_, KernelInstallation> {
        let app = app.clone();
        Box::pin(async move { probe_installation_light(&app).await })
    }

    fn auto_manage(&self, app: &AppHandle, force_restart: bool, reason: &str) -> BoxFuture<'_, ()> {
        let app = app.clone();
        let reason = reason.to_string();
        Box::pin(async move {
            auto_manage_with_saved_config(&app, force_restart, &reason).await;
        })
    }

    fn select_kernel(
        &self,
        app: &AppHandle,
        target: KernelKind,
    ) -> BoxFuture<'_, Result<KernelSelectionOutcome, String>> {
        let app = app.clone();
        Box::pin(async move {
            crate::desktop::kernel_service::switch::select_kernel_for_runtime(&app, target).await
        })
    }
}
