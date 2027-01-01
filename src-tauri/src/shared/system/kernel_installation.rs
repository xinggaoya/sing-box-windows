//! 内核安装态与目录探测（文件层事实）。
//!
//! 「已安装」与「正在运行」相互独立：
//! - 轻量探测只查文件 + 已缓存版本，随状态轮询返回；
//! - 完整探测才执行内核版本命令，用于启动、下载后和手动检查。
//!
//! 多内核下每个内核有独立目录与版本读取参数，互不覆盖。

use crate::constants::{common::messages, paths};
use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config, db_save_app_config_internal,
};
use crate::shared::system::kernel_selection;
use crate::shared::system::kernel_version::extract_clean_version;
use kernel_contract::{capabilities_for, descriptor_for, KernelKind};
use std::path::Path;
use tauri::AppHandle;
use tracing::{info, warn};

pub use kernel_contract::{InstallState, KernelCatalog, KernelCatalogEntry, KernelInstallation};

/// 纯函数判定安装态
pub(crate) fn classify(
    file_exists: bool,
    had_recorded_version: bool,
    version_readable: bool,
) -> InstallState {
    if file_exists {
        if version_readable {
            InstallState::Installed
        } else {
            InstallState::Unreadable
        }
    } else if had_recorded_version {
        InstallState::FileLost
    } else {
        InstallState::Missing
    }
}

/// 执行内核二进制读取版本号（按内核类型选择参数）。
pub async fn read_version_from_binary_for(
    kind: KernelKind,
    kernel_path: &Path,
) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(kernel_path);
    match kind {
        KernelKind::SingBox => {
            cmd.arg("version");
        }
        KernelKind::Mihomo => {
            cmd.arg("-v");
        }
    }

    #[cfg(target_os = "windows")]
    cmd.creation_flags(crate::constants::core::process::CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("{}: {}", messages::ERR_VERSION_CHECK_FAILED, e))?;

    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        let error = error.trim();
        return Err(if error.is_empty() {
            messages::ERR_GET_VERSION_FAILED.to_string()
        } else {
            format!("{}: {}", messages::ERR_GET_VERSION_FAILED, error)
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let mut version = extract_clean_version(&stdout);
    if version.is_empty() {
        version = extract_clean_version(&stderr);
    }
    if version.is_empty() {
        // mihomo `-v` 输出：`Mihomo Meta v1.19.36 ...`，兜底取含数字的版本 token。
        version = stdout
            .split_whitespace()
            .find(|token| {
                token
                    .trim_start_matches('v')
                    .chars()
                    .any(|ch| ch.is_ascii_digit())
                    && token.chars().any(|ch| ch == '.')
            })
            .map(|token| token.trim_start_matches('v').to_string())
            .unwrap_or_default();
    }
    Ok(version)
}

/// 兼容旧路径：读取 sing-box 版本号。
pub async fn read_version_from_binary(kernel_path: &Path) -> Result<String, String> {
    read_version_from_binary_for(KernelKind::SingBox, kernel_path).await
}

async fn recorded_version(app_handle: &AppHandle) -> Option<String> {
    match db_get_app_config(app_handle.clone()).await {
        Ok(config) => config.installed_kernel_version.filter(|v| !v.is_empty()),
        Err(e) => {
            warn!("读取已安装内核版本记录失败: {}", e);
            None
        }
    }
}

/// 把探测到的版本号回写数据库（仅对当前活跃内核调用，记录归属由 kernel 字段保证）。
async fn persist_version(app_handle: &AppHandle, kind: KernelKind, version: &str) {
    if kind != kernel_selection::cached_kind() {
        return;
    }
    if let Ok(mut config) = db_get_app_config(app_handle.clone()).await {
        if config.installed_kernel_version.as_deref() == Some(version)
            && config.active_kernel == kind.as_str()
        {
            return;
        }
        config.installed_kernel_version = Some(version.to_string());
        config.active_kernel = kind.as_str().to_string();
        if let Err(e) = db_save_app_config_internal(config, app_handle).await {
            warn!("保存已安装内核版本失败: {}", e);
        }
    }
}

/// 轻量探测：只查文件是否存在 + 已知版本记录，不执行任何子进程。
pub fn probe_installation_light_with_for(
    kind: KernelKind,
    recorded: Option<String>,
) -> KernelInstallation {
    let kernel_path = paths::get_kernel_path_for(kind);
    let file_exists = kernel_path.exists();
    let is_active = kind == kernel_selection::cached_kind();
    let recorded = if is_active {
        recorded.filter(|v| !v.is_empty())
    } else {
        None
    };

    let state = classify(
        file_exists,
        recorded.is_some(),
        file_exists && recorded.is_some(),
    );
    let version = if file_exists { recorded } else { None };

    KernelInstallation {
        kernel: kind.as_str().to_string(),
        state,
        version,
        detail: None,
        kernel_path: kernel_path.to_string_lossy().to_string(),
    }
}

pub fn probe_installation_light_with(recorded: Option<String>) -> KernelInstallation {
    probe_installation_light_with_for(kernel_selection::cached_kind(), recorded)
}

/// 轻量探测（自行读库版本记录）
pub async fn probe_installation_light(app_handle: &AppHandle) -> KernelInstallation {
    let recorded = recorded_version(app_handle).await;
    probe_installation_light_with(recorded)
}

/// 完整探测指定内核：必要时执行一次版本命令。
///
/// `is_active` 为真时允许读写数据库中的版本缓存；切换目录或展示非活跃内核时仍执行二进制探测。
pub async fn probe_installation_for_with(
    app_handle: &AppHandle,
    kind: KernelKind,
    is_active: bool,
    recorded: Option<String>,
) -> KernelInstallation {
    let kernel_path = paths::get_kernel_path_for(kind);
    let file_exists = kernel_path.exists();
    let recorded = if is_active {
        recorded.filter(|v| !v.is_empty())
    } else {
        None
    };

    if !file_exists {
        let state = classify(false, recorded.is_some(), false);
        let detail = if state == InstallState::FileLost {
            Some(messages::ERR_KERNEL_FILE_LOST.to_string())
        } else {
            None
        };
        return KernelInstallation {
            kernel: kind.as_str().to_string(),
            state,
            version: None,
            detail,
            kernel_path: kernel_path.to_string_lossy().to_string(),
        };
    }

    // 完整探测以二进制实际版本为准（不相信旧缓存）：内核切换/前端自动保存竞态
    // 可能让缓存版本残留成另一个内核的版本；文件存在时重新读取并回写缓存。
    match read_version_from_binary_for(kind, &kernel_path).await {
        Ok(version) if !version.is_empty() => {
            info!("探测到已安装内核版本: {} ({})", version, kind.as_str());
            if is_active {
                persist_version(app_handle, kind, &version).await;
            }
            KernelInstallation {
                kernel: kind.as_str().to_string(),
                state: classify(true, false, true),
                version: Some(version),
                detail: None,
                kernel_path: kernel_path.to_string_lossy().to_string(),
            }
        }
        Ok(_) => KernelInstallation {
            kernel: kind.as_str().to_string(),
            state: classify(true, false, false),
            version: None,
            detail: Some(messages::ERR_GET_VERSION_FAILED.to_string()),
            kernel_path: kernel_path.to_string_lossy().to_string(),
        },
        Err(e) => {
            warn!("内核文件存在但无法读取版本: {}", e);
            KernelInstallation {
                kernel: kind.as_str().to_string(),
                state: classify(true, false, false),
                version: None,
                detail: Some(e),
                kernel_path: kernel_path.to_string_lossy().to_string(),
            }
        }
    }
}

/// 完整探测当前活跃内核。
pub async fn probe_installation(app_handle: &AppHandle) -> KernelInstallation {
    let kind = kernel_selection::cached_kind();
    let recorded = recorded_version(app_handle).await;
    probe_installation_for_with(app_handle, kind, true, recorded).await
}

/// 完整探测指定内核（供目录展示）。
pub async fn probe_installation_for(
    app_handle: &AppHandle,
    kind: KernelKind,
) -> KernelInstallation {
    let recorded = recorded_version(app_handle).await;
    let is_active = kind == kernel_selection::cached_kind();
    probe_installation_for_with(app_handle, kind, is_active, recorded).await
}

/// 构建当前平台可见的内核目录。
pub async fn build_kernel_catalog(app_handle: &AppHandle, desktop: bool) -> KernelCatalog {
    let active = if desktop {
        kernel_selection::cached_kind()
    } else {
        KernelKind::SingBox
    };
    let mut kernels = Vec::new();
    for kind in KernelKind::ALL {
        if !desktop && kind != KernelKind::SingBox {
            continue;
        }
        let descriptor = descriptor_for(kind);
        let installation = probe_installation_for(app_handle, kind).await;
        kernels.push(KernelCatalogEntry {
            id: kind,
            name: descriptor.name,
            vendor: descriptor.vendor,
            description: descriptor.description,
            repository: descriptor.repository,
            config_file_name: descriptor.config_file_name,
            capabilities: capabilities_for(kind),
            active: kind == active,
            installed: installation.state.is_installed(),
            install_state: installation.state,
            installed_version: installation.version,
            kernel_path: installation.kernel_path,
        });
    }
    KernelCatalog {
        active_kernel: active,
        kernels,
    }
}

/// 查询指定内核的安装态（省略 `kernel` 时查询当前活跃内核）。
#[tauri::command]
pub async fn get_kernel_installation(
    app_handle: AppHandle,
    kernel: Option<String>,
) -> Result<KernelInstallation, String> {
    match kernel {
        Some(raw) => {
            let kind = KernelKind::parse(&raw);
            #[cfg(not(desktop))]
            {
                if kind != KernelKind::SingBox {
                    return Err("当前平台仅支持 sing-box 内核".to_string());
                }
            }
            Ok(probe_installation_for(&app_handle, kind).await)
        }
        None => Ok(probe_installation(&app_handle).await),
    }
}

/// 查询内核目录与各内核安装态。
#[tauri::command]
pub async fn get_kernel_catalog(app_handle: AppHandle) -> Result<KernelCatalog, String> {
    Ok(build_kernel_catalog(&app_handle, cfg!(desktop)).await)
}

#[cfg(test)]
#[path = "kernel_installation.tests.rs"]
mod tests;
