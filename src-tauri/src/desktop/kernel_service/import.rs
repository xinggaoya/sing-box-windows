use super::archive;
use crate::constants::paths;
use crate::desktop::kernel_auto_manage::auto_manage_with_saved_config;
use crate::desktop::kernel_service::runtime::stop_kernel;
use crate::desktop::kernel_service::status::is_kernel_running_ref;
use crate::desktop::kernel_service::PROCESS_MANAGER;
use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config, db_save_app_config_internal,
};
use crate::shared::system::kernel_selection;
use crate::shared::system::kernel_version::extract_clean_version;
use kernel_contract::KernelKind;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::AppHandle;
use tokio::process::Command;
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize)]
pub struct KernelImportResult {
    pub imported_version: String,
    pub restarted: bool,
    pub backup_path: Option<String>,
    pub message: String,
}

#[tauri::command]
pub fn pick_kernel_import_file() -> Result<Option<String>, String> {
    let file = rfd::FileDialog::new()
        .set_title("选择内核文件（可执行文件或压缩包）")
        .pick_file();
    Ok(file.map(|p| p.to_string_lossy().to_string()))
}

/// 导入内核文件（支持可执行文件或 zip / tar.gz / tgz / tar / gz）。
#[tauri::command]
pub async fn import_kernel_executable(
    app_handle: AppHandle,
    file_path: String,
    kernel: Option<String>,
) -> Result<KernelImportResult, String> {
    let kind = kernel
        .as_deref()
        .map(KernelKind::parse)
        .unwrap_or_else(kernel_selection::cached_kind);
    let raw_path = file_path.trim();
    if raw_path.is_empty() {
        return Err("请选择要导入的内核文件".to_string());
    }

    let selected_path = PathBuf::from(raw_path);
    if !selected_path.exists() {
        return Err(format!("文件不存在: {}", selected_path.to_string_lossy()));
    }
    if !selected_path.is_file() {
        return Err("请选择文件而不是目录".to_string());
    }

    let kernel_dir = paths::get_kernel_work_dir_for(kind);
    tokio::fs::create_dir_all(&kernel_dir)
        .await
        .map_err(|e| format!("创建内核目录失败: {}", e))?;

    let temp_dir = kernel_dir.join(format!("manual-import-{}", now_timestamp_secs()));
    tokio::fs::create_dir_all(&temp_dir)
        .await
        .map_err(|e| format!("创建临时目录失败: {}", e))?;

    let result = import_kernel_executable_inner(&app_handle, kind, &selected_path, &temp_dir).await;

    if let Err(e) = tokio::fs::remove_dir_all(&temp_dir).await {
        warn!("清理临时导入目录失败 {:?}: {}", temp_dir, e);
    }

    result
}

async fn import_kernel_executable_inner(
    app_handle: &AppHandle,
    kind: KernelKind,
    selected_path: &Path,
    temp_dir: &Path,
) -> Result<KernelImportResult, String> {
    let source_binary_path = resolve_kernel_binary_source(selected_path, temp_dir, kind).await?;
    let staged_binary_path = stage_kernel_binary(&source_binary_path, temp_dir, kind).await?;
    let imported_version = validate_kernel_binary(&staged_binary_path, kind).await?;

    let kernel_path = paths::get_kernel_path_for(kind);
    let active_kind = kernel_selection::cached_kind();
    let was_running_before_import =
        active_kind == kind && is_kernel_running_ref(app_handle).await.unwrap_or(false);
    if was_running_before_import {
        stop_running_kernel_for_replace(app_handle).await?;
    }

    let backup_path = replace_installed_kernel(&staged_binary_path, &kernel_path).await?;

    let restarted = if was_running_before_import {
        auto_manage_with_saved_config(app_handle, true, "kernel-manual-import").await;
        let restarted = wait_kernel_running(app_handle, Duration::from_secs(10)).await;

        if !restarted {
            if let Some(path) = backup_path.as_deref() {
                warn!("新内核重启失败，尝试回滚到旧内核: {}", path);
                restore_kernel_from_backup(&kernel_path, Path::new(path)).await?;
                auto_manage_with_saved_config(app_handle, true, "kernel-manual-import-rollback")
                    .await;
            }
            return Err("新内核导入成功但重启失败，已自动回滚到旧内核".to_string());
        }

        true
    } else {
        false
    };

    if active_kind == kind {
        if let Ok(mut app_config) = db_get_app_config(app_handle.clone()).await {
            app_config.installed_kernel_version = Some(imported_version.clone());
            if let Err(e) = db_save_app_config_internal(app_config, app_handle).await {
                warn!("保存导入后的内核版本失败: {}", e);
            }
        }
    }

    Ok(KernelImportResult {
        imported_version: imported_version.clone(),
        restarted,
        backup_path,
        message: format!(
            "{} 内核导入成功，版本 {}{}",
            kind.display_name(),
            imported_version,
            if restarted {
                "，已自动重启内核"
            } else {
                ""
            }
        ),
    })
}

fn now_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_else(|_| Duration::from_secs(0))
        .as_secs()
}

fn is_archive_file(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.ends_with(".zip")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar")
        || lower.ends_with(".gz")
}

async fn resolve_kernel_binary_source(
    selected_path: &Path,
    temp_dir: &Path,
    kind: KernelKind,
) -> Result<PathBuf, String> {
    if !is_archive_file(selected_path) {
        return Ok(selected_path.to_path_buf());
    }

    let extract_dir = temp_dir.join("extract");
    let lower = selected_path.to_string_lossy().to_ascii_lowercase();
    if lower.ends_with(".gz") && !lower.ends_with(".tar.gz") {
        let output = extract_dir.join(kind.executable_name(cfg!(target_os = "windows")));
        archive::decompress_gzip(selected_path, &output)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(output);
    }

    archive::extract(selected_path, &extract_dir)
        .await
        .map_err(|e| e.to_string())?;
    archive::find_executable_for_kernel(&extract_dir, kind)
        .await
        .map_err(|e| e.to_string())
}

async fn stage_kernel_binary(
    source_binary_path: &Path,
    temp_dir: &Path,
    kind: KernelKind,
) -> Result<PathBuf, String> {
    let staged_path = temp_dir.join(kind.executable_name(cfg!(target_os = "windows")));
    if source_binary_path != staged_path {
        tokio::fs::copy(source_binary_path, &staged_path)
            .await
            .map_err(|e| format!("复制导入文件失败: {}", e))?;
    }
    archive::set_executable_permission(&staged_path).map_err(|e| e.to_string())?;
    Ok(staged_path)
}

async fn validate_kernel_binary(binary_path: &Path, kind: KernelKind) -> Result<String, String> {
    let mut cmd = Command::new(binary_path);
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
        .map_err(|e| format!("执行内核版本校验失败: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("内核版本校验失败: {}", stderr));
    }

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let merged = format!("{}\n{}", stdout, stderr).to_ascii_lowercase();

    let mut version = extract_clean_version(&stdout);
    if version.is_empty() {
        version = extract_clean_version(&stderr);
    }
    if version.is_empty() {
        version = stdout
            .split_whitespace()
            .find(|token| token.contains('.') && token.chars().any(|ch| ch.is_ascii_digit()))
            .map(|token| token.trim_start_matches('v').to_string())
            .unwrap_or_default();
    }

    let file_name_hint = binary_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase())
        .map(|lower| match kind {
            KernelKind::SingBox => lower.contains("sing-box"),
            KernelKind::Mihomo => lower.contains("mihomo") || lower.contains("clash"),
        })
        .unwrap_or(false);
    let output_hint = match kind {
        KernelKind::SingBox => merged.contains("sing-box"),
        KernelKind::Mihomo => merged.contains("mihomo") || merged.contains("clash"),
    };

    if version.is_empty() || (!output_hint && !file_name_hint) {
        return Err(format!("选中的文件不是有效的 {} 内核", kind.display_name()));
    }

    Ok(version)
}

async fn stop_running_kernel_for_replace(app_handle: &AppHandle) -> Result<(), String> {
    info!("检测到内核正在运行，准备停止以执行手动导入替换");

    for attempt in 1..=5 {
        let _ = stop_kernel(Some(app_handle)).await;
        if !is_kernel_running_ref(app_handle).await.unwrap_or(true) {
            info!("内核已停止，可继续替换");
            return Ok(());
        }
        warn!("第 {} 次停止内核后仍在运行，准备重试", attempt);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    warn!("常规停止失败，尝试强制终止残留进程");
    PROCESS_MANAGER
        .kill_existing_processes(Some(app_handle))
        .await
        .map_err(|e| format!("强制终止内核进程失败: {}", e))?;

    tokio::time::sleep(Duration::from_millis(500)).await;
    if is_kernel_running_ref(app_handle).await.unwrap_or(false) {
        return Err("无法停止当前内核进程，已中止导入".to_string());
    }

    Ok(())
}

async fn replace_installed_kernel(
    staged_binary_path: &Path,
    kernel_path: &Path,
) -> Result<Option<String>, String> {
    if let Some(parent) = kernel_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("创建内核目录失败: {}", e))?;
    }

    let backup_path = if kernel_path.exists() {
        let backup = build_backup_path(kernel_path)?;
        if backup.exists() {
            tokio::fs::remove_file(&backup)
                .await
                .map_err(|e| format!("清理旧备份失败: {}", e))?;
        }
        tokio::fs::rename(kernel_path, &backup)
            .await
            .map_err(|e| format!("备份旧内核失败: {}", e))?;
        Some(backup)
    } else {
        None
    };

    if let Err(err) = move_file_with_fallback(staged_binary_path, kernel_path).await {
        if let Some(backup) = backup_path.as_ref() {
            let _ = restore_kernel_from_backup(kernel_path, backup).await;
        }
        return Err(format!("替换内核文件失败: {}", err));
    }

    Ok(backup_path.map(|p| p.to_string_lossy().to_string()))
}

fn build_backup_path(kernel_path: &Path) -> Result<PathBuf, String> {
    let file_name = kernel_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "目标内核文件名无效".to_string())?;
    let parent = kernel_path
        .parent()
        .ok_or_else(|| "目标内核目录无效".to_string())?;
    Ok(parent.join(format!("{}.bak-import-{}", file_name, now_timestamp_secs())))
}

async fn move_file_with_fallback(from: &Path, to: &Path) -> Result<(), String> {
    match tokio::fs::rename(from, to).await {
        Ok(_) => Ok(()),
        Err(_) => {
            tokio::fs::copy(from, to)
                .await
                .map_err(|e| format!("复制文件失败: {}", e))?;
            tokio::fs::remove_file(from)
                .await
                .map_err(|e| format!("清理临时文件失败: {}", e))?;
            Ok(())
        }
    }
}

async fn restore_kernel_from_backup(kernel_path: &Path, backup_path: &Path) -> Result<(), String> {
    if !backup_path.exists() {
        return Err("回滚失败：未找到备份内核".to_string());
    }

    if kernel_path.exists() {
        tokio::fs::remove_file(kernel_path)
            .await
            .map_err(|e| format!("回滚失败：删除新内核失败: {}", e))?;
    }

    move_file_with_fallback(backup_path, kernel_path).await
}

async fn wait_kernel_running(app_handle: &AppHandle, timeout: Duration) -> bool {
    let start = tokio::time::Instant::now();
    while start.elapsed() < timeout {
        if is_kernel_running_ref(app_handle).await.unwrap_or(false) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    false
}
