//! 活跃内核切换：同一时刻只运行一个内核，切换时先停旧内核、落库选择、再拉起新内核。
//!
//! 拉起失败会回滚到原内核并尽力恢复运行，避免“切过去之后整个网络断掉”。

use crate::desktop::kernel_service::runtime::{
    orchestrated_start_kernel, stop_kernel, ProxyOverrides,
};
use crate::desktop::kernel_service::status::is_kernel_running_ref;
use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config, db_save_app_config_internal,
};
use crate::shared::system::kernel_installation::{probe_installation_for, InstallState};
use crate::shared::system::kernel_runtime::KernelSelectionOutcome;
use crate::shared::system::kernel_selection;
use crate::shared::system::kernel_state::KERNEL_STATE;
use kernel_contract::KernelKind;
use serde_json::json;
use tauri::AppHandle;
use tracing::{info, warn};

struct PreparedKernelSwitch {
    changed: bool,
    was_running: bool,
    active_kernel: KernelKind,
    previous_kernel_raw: String,
    previous_kernel: KernelKind,
    previous_version: Option<String>,
    installed_version: Option<String>,
}

fn parse_strict_kernel(raw: &str) -> Result<KernelKind, String> {
    let normalized = raw.trim().to_ascii_lowercase().replace('_', "-");
    match normalized.as_str() {
        "sing-box" | "singbox" => Ok(KernelKind::SingBox),
        "mihomo" | "clash-meta" | "clash" => Ok(KernelKind::Mihomo),
        _ => Err(format!("不支持的内核标识: {}", raw)),
    }
}

async fn start_and_check(app_handle: &AppHandle) -> bool {
    match orchestrated_start_kernel(app_handle.clone(), ProxyOverrides::default()).await {
        Ok(value) => value
            .get("success")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        Err(err) => {
            warn!("切换内核后启动失败: {}", err);
            false
        }
    }
}

/// 停旧内核、落库新选择并刷新缓存；不负责拉起新内核。
async fn prepare_kernel_switch(
    app_handle: &AppHandle,
    target: KernelKind,
) -> Result<PreparedKernelSwitch, String> {
    let mut config = db_get_app_config(app_handle.clone())
        .await
        .map_err(|e| format!("读取应用配置失败: {}", e))?;
    let current = KernelKind::parse(&config.active_kernel);

    if current == target {
        if config.active_kernel != target.as_str() {
            config.active_kernel = target.as_str().to_string();
            db_save_app_config_internal(config.clone(), app_handle)
                .await
                .map_err(|e| format!("保存内核选择失败: {}", e))?;
        }
        kernel_selection::set_cached_kind(target);
        return Ok(PreparedKernelSwitch {
            changed: false,
            was_running: false,
            active_kernel: target,
            previous_kernel_raw: config.active_kernel,
            previous_kernel: current,
            previous_version: config.installed_kernel_version.clone(),
            installed_version: config.installed_kernel_version,
        });
    }

    let installation = probe_installation_for(app_handle, target).await;
    if installation.state != InstallState::Installed {
        let detail = installation
            .detail
            .unwrap_or_else(|| "内核文件不存在或无法执行".to_string());
        return Err(format!(
            "{} 内核未安装或不可用，请先下载或导入: {}",
            target.display_name(),
            detail
        ));
    }

    let was_running = is_kernel_running_ref(app_handle).await.unwrap_or(false)
        || KERNEL_STATE.get_state().is_running();
    info!(
        "切换内核: {} -> {} (was_running={})",
        current.as_str(),
        target.as_str(),
        was_running
    );

    if was_running {
        if let Err(err) = stop_kernel(Some(app_handle)).await {
            return Err(format!("停止当前内核失败，已取消切换: {}", err));
        }
    }

    let previous_kernel_raw = config.active_kernel.clone();
    let previous_version = config.installed_kernel_version.clone();
    config.active_kernel = target.as_str().to_string();
    config.installed_kernel_version = installation.version.clone();
    db_save_app_config_internal(config, app_handle)
        .await
        .map_err(|e| format!("保存内核选择失败: {}", e))?;
    kernel_selection::set_cached_kind(target);

    Ok(PreparedKernelSwitch {
        changed: true,
        was_running,
        active_kernel: target,
        previous_kernel_raw,
        previous_kernel: current,
        previous_version,
        installed_version: installation.version,
    })
}

/// 供共享层在应用订阅前切换首选内核：只停旧内核并落库，随后由配置应用流程拉起新内核。
pub(crate) async fn select_kernel_for_runtime(
    app_handle: &AppHandle,
    target: KernelKind,
) -> Result<KernelSelectionOutcome, String> {
    let prepared = prepare_kernel_switch(app_handle, target).await?;
    Ok(KernelSelectionOutcome {
        active_kernel: prepared.active_kernel,
        switched: prepared.changed,
    })
}

/// 切换当前用于运行的内核（要求目标内核已安装）。
#[tauri::command]
pub async fn set_active_kernel(
    app_handle: AppHandle,
    kernel: String,
) -> Result<serde_json::Value, String> {
    let target = parse_strict_kernel(&kernel)?;
    let prepared = prepare_kernel_switch(&app_handle, target).await?;

    if !prepared.changed {
        return Ok(json!({
            "success": true,
            "changed": false,
            "active_kernel": prepared.active_kernel.as_str(),
            "message": format!("当前已使用 {} 内核", prepared.active_kernel.display_name()),
        }));
    }

    if prepared.was_running {
        let started = start_and_check(&app_handle).await;
        if !started {
            warn!(
                "目标内核 {} 启动失败，回滚到 {}",
                target.as_str(),
                prepared.previous_kernel.as_str()
            );
            let _ = stop_kernel(Some(&app_handle)).await;
            if let Ok(mut config) = db_get_app_config(app_handle.clone()).await {
                config.active_kernel = prepared.previous_kernel_raw;
                config.installed_kernel_version = prepared.previous_version;
                if let Err(err) = db_save_app_config_internal(config, &app_handle).await {
                    warn!("回滚内核选择落库失败: {}", err);
                }
            }
            kernel_selection::set_cached_kind(prepared.previous_kernel);
            if let Err(err) = stop_kernel(Some(&app_handle)).await {
                warn!("回滚前停止目标内核失败: {}", err);
            }
            if start_and_check(&app_handle).await {
                info!(
                    "已回滚并恢复 {} 内核运行",
                    prepared.previous_kernel.as_str()
                );
            } else {
                warn!("回滚后重启原内核失败");
            }
            return Err(format!(
                "切换到 {} 内核失败，已回滚到 {}",
                target.display_name(),
                prepared.previous_kernel.display_name()
            ));
        }
    }

    let _ = prepared.installed_version;
    // TUN 辅助服务运行的是特权目录中的内核副本；切换后需要让服务与新内核保持一致，
    // 下次开启/重启 TUN 时由 ensure_tun_service 触发管理员更新。
    Ok(json!({
        "success": true,
        "changed": true,
        "active_kernel": target.as_str(),
        "restarted": prepared.was_running,
        "message": if prepared.was_running {
            format!("已切换到 {} 内核并重启", target.display_name())
        } else {
            format!("已切换到 {} 内核，下次启动生效", target.display_name())
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_parser_accepts_known_aliases_and_rejects_unknown() {
        assert_eq!(
            parse_strict_kernel("sing-box").unwrap(),
            KernelKind::SingBox
        );
        assert_eq!(parse_strict_kernel("mihomo").unwrap(), KernelKind::Mihomo);
        assert_eq!(
            parse_strict_kernel("Clash-Meta").unwrap(),
            KernelKind::Mihomo
        );
        assert!(parse_strict_kernel("unknown-kernel").is_err());
    }
}
