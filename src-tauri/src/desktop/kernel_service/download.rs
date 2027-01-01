use super::archive;
use crate::constants::paths;
use crate::desktop::kernel_auto_manage::auto_manage_with_saved_config;
use crate::desktop::kernel_service::runtime::stop_kernel;
use crate::desktop::kernel_service::status::is_kernel_running_ref;
use crate::desktop::kernel_service::versioning::{get_latest_kernel_version_for, get_system_arch};
use crate::desktop::kernel_service::PROCESS_MANAGER;
use crate::shared::storage::enhanced_storage_service::{
    db_get_app_config, db_save_app_config_internal,
};
use crate::shared::system::kernel_selection;
use crate::shared::utils::http_client;
use futures::StreamExt;
use kernel_contract::KernelKind;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};
use tauri::Manager;
use tauri::{AppHandle, Emitter, WebviewWindow};
use tokio::fs::File;
use tokio::io::{AsyncWriteExt, BufWriter};
use tracing::{info, warn};

/// 只保留实测可用的镜像；`gh-proxy.com` 优先，`v6.gh-proxy.com` 常出现
/// 返回 200 后不发送数据或长时间卡住的情况，作为后备。直连 GitHub 放最后。
const MIRROR_PREFIXES: [&str; 4] = [
    "https://gh-proxy.com/",
    "https://v6.gh-proxy.com/",
    "https://ghfast.top/",
    "https://ghproxy.net/",
];

/// 单个下载源等待响应头的上限；超时立即切换下一个源，避免在一个失效镜像上卡 5 分钟。
const SOURCE_RESPONSE_TIMEOUT: Duration = Duration::from_secs(12);
/// 已开始接收响应体后，两次数据块之间的最大空闲时间。
const SOURCE_IDLE_TIMEOUT: Duration = Duration::from_secs(15);
/// 非最后一个源在前 12 秒内至少要有约 32 KB/s 的平均速度，否则切换。
const SLOW_SOURCE_GRACE: Duration = Duration::from_secs(12);
const SLOW_SOURCE_MIN_BYTES: u64 = 384 * 1024;
/// 下载阶段映射到总进度条的 0~90%，解压阶段 92%，完成 100%。
const DOWNLOAD_STAGE_MAX_PROGRESS: f64 = 90.0;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(150);

/// 生成指定内核的发布包文件名与下载地址。
pub(crate) fn kernel_asset(
    kind: KernelKind,
    version: &str,
    platform: &str,
    arch: &str,
) -> Result<(String, Vec<String>), String> {
    let version = version.trim().trim_start_matches('v');
    let (filename, repo_path) = match kind {
        KernelKind::SingBox => {
            let filename = if platform == "windows" {
                format!("sing-box-{}-windows-{}.zip", version, arch)
            } else if platform == "darwin" {
                format!("sing-box-{}-darwin-{}.tar.gz", version, arch)
            } else {
                format!("sing-box-{}-linux-{}.tar.gz", version, arch)
            };
            (filename, "SagerNet/sing-box")
        }
        KernelKind::Mihomo => {
            let filename = if platform == "windows" {
                format!("mihomo-windows-{}-v{}.zip", arch, version)
            } else if platform == "darwin" {
                format!("mihomo-darwin-{}-v{}.gz", arch, version)
            } else {
                format!("mihomo-linux-{}-v{}.gz", arch, version)
            };
            (filename, "MetaCubeX/mihomo")
        }
    };
    let tag = format!("v{}", version.trim_start_matches('v'));
    let release_path = format!(
        "https://github.com/{}/releases/download/{}/{}",
        repo_path, tag, filename
    );
    let mut urls: Vec<String> = MIRROR_PREFIXES
        .iter()
        .map(|prefix| format!("{}{}", prefix, release_path))
        .collect();
    // 原始 GitHub 作为最后回退；即使前面镜像很慢也至少保留可用下载路径。
    urls.push(release_path);
    Ok((filename, urls))
}

fn platform_name() -> Result<&'static str, String> {
    if cfg!(target_os = "windows") {
        Ok("windows")
    } else if cfg!(target_os = "linux") {
        Ok("linux")
    } else if cfg!(target_os = "macos") {
        Ok("darwin")
    } else {
        Err("当前平台不支持".to_string())
    }
}

fn fallback_version(kind: KernelKind) -> &'static str {
    match kind {
        KernelKind::SingBox => "1.14.4",
        KernelKind::Mihomo => "1.19.36",
    }
}

#[tauri::command]
pub async fn download_kernel(
    app_handle: AppHandle,
    version: Option<String>,
    kernel: Option<String>,
) -> Result<(), String> {
    let kind = kernel
        .as_deref()
        .map(KernelKind::parse)
        .unwrap_or_else(kernel_selection::cached_kind);
    info!(
        "开始下载内核 {} (指定版本: {:?})...",
        kind.as_str(),
        version
    );

    let window = app_handle
        .get_webview_window("main")
        .ok_or("无法获取主窗口")?;

    let _ = window.emit(
        "kernel-download-progress",
        json!({
            "status": "downloading",
            "progress": 0,
            "message": "开始下载内核..."
        }),
    );

    let platform = platform_name()?;
    let arch = get_system_arch();
    info!("检测到平台: {}, 架构: {}", platform, arch);

    let version = match version {
        Some(v) if !v.trim().is_empty() => v.trim().trim_start_matches('v').to_string(),
        _ => match get_latest_kernel_version_for(kind).await {
            Ok(v) => {
                info!("获取到最新版本号: {}", v);
                v
            }
            Err(e) => {
                let fallback = fallback_version(kind).to_string();
                warn!("获取最新版本失败: {}, 使用默认版本 {}", e, fallback);
                fallback
            }
        },
    };

    let (filename, download_urls) = kernel_asset(kind, &version, platform, arch)?;

    info!("内核: {}, 版本: {}", kind.as_str(), version);
    info!("文件名: {}", filename);
    info!("主要下载 URL: {}", download_urls[0]);

    let kernel_dir = paths::get_kernel_work_dir_for(kind);
    // 使用独立临时目录，避免污染主目录以及混淆旧文件搜索
    let temp_update_dir = kernel_dir.join("update_temp");

    if let Err(e) = std::fs::create_dir_all(&temp_update_dir) {
        return Err(format!("创建临时更新目录失败: {}", e));
    }
    if let Ok(entries) = std::fs::read_dir(&temp_update_dir) {
        for entry in entries.flatten() {
            if let Err(e) = if entry.path().is_dir() {
                std::fs::remove_dir_all(entry.path())
            } else {
                std::fs::remove_file(entry.path())
            } {
                warn!("清理临时目录失败: {}", e);
            }
        }
    }

    let download_path = temp_update_dir.join(&filename);

    let _ = window.emit(
        "kernel-download-progress",
        json!({
            "status": "downloading",
            "progress": 0,
            "message": "正在下载内核文件..."
        }),
    );

    for (index, download_url) in download_urls.iter().enumerate() {
        let is_last_source = index == download_urls.len() - 1;
        info!(
            "尝试第 {}/{} 个下载源: {}",
            index + 1,
            download_urls.len(),
            download_url
        );
        let _ = window.emit(
            "kernel-download-progress",
            json!({
                "status": "downloading",
                "progress": 0,
                "message": format!("正在连接下载源 {}/{}...", index + 1, download_urls.len())
            }),
        );

        match download_file(download_url, &download_path, &window, !is_last_source).await {
            Ok(_) => {
                info!("下载成功，使用下载源: {}", download_url);
                break;
            }
            Err(e) => {
                let error_details = format!("下载源 {} 失败: {}", index + 1, e);
                warn!("{}", error_details);
                let _ = std::fs::remove_file(&download_path);

                if !is_last_source {
                    let _ = window.emit(
                        "kernel-download-progress",
                        json!({
                            "status": "downloading",
                            "progress": 0,
                            "message": format!("{} - 尝试下一个下载源...", error_details)
                        }),
                    );
                    continue;
                }

                let final_error = "所有下载源都已失败。请检查网络连接或稍后重试。".to_string();
                let _ = window.emit(
                    "kernel-download-progress",
                    json!({
                        "status": "error",
                        "progress": 0,
                        "message": final_error
                    }),
                );
                let _ = std::fs::remove_dir_all(&temp_update_dir);
                return Err(final_error);
            }
        }
    }

    if !download_path.exists() {
        let _ = std::fs::remove_dir_all(&temp_update_dir);
        return Err("下载的文件不存在".to_string());
    }

    // 只有正在运行的正是目标内核时才需要停机替换；更新另一个未运行的内核不应中断当前网络。
    let active_kind = kernel_selection::cached_kind();
    let was_running_before_update =
        active_kind == kind && is_kernel_running_ref(&app_handle).await.unwrap_or(false);
    if was_running_before_update {
        info!("内核更新前检测到正在运行，先尝试停止以便替换");
        for i in 0..5 {
            let _ = stop_kernel(Some(&app_handle)).await;
            if !is_kernel_running_ref(&app_handle).await.unwrap_or(true) {
                info!("内核已成功停止");
                break;
            }
            warn!("停止内核尝试 {} 失败，等待重试...", i + 1);
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if is_kernel_running_ref(&app_handle).await.unwrap_or(false) {
            warn!("几次尝试后内核仍在运行，尝试强制终止进程...");
            if let Err(e) = PROCESS_MANAGER
                .kill_existing_processes(Some(&app_handle))
                .await
            {
                warn!("强制终止内核进程失败: {}", e);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    let _ = window.emit(
        "kernel-download-progress",
        json!({
            "status": "extracting",
            "progress": 92,
            "message": "正在解压内核文件..."
        }),
    );

    let executable_name = kind.executable_name(cfg!(target_os = "windows"));
    let lower = filename.to_ascii_lowercase();
    let extract_dir = temp_update_dir.join("extract");
    if let Err(e) = std::fs::create_dir_all(&extract_dir) {
        let _ = std::fs::remove_dir_all(&temp_update_dir);
        return Err(format!("创建解压目录失败: {}", e));
    }
    let found_executable_path = if lower.ends_with(".gz") && !lower.ends_with(".tar.gz") {
        let output = extract_dir.join(executable_name);
        if let Err(e) = archive::decompress_gzip(&download_path, &output).await {
            let _ = std::fs::remove_dir_all(&temp_update_dir);
            return Err(format!("解压内核文件失败: {}", e));
        }
        output
    } else {
        if let Err(e) = archive::extract(&download_path, &extract_dir).await {
            let _ = window.emit(
                "kernel-download-progress",
                json!({
                    "status": "error",
                    "progress": 0,
                    "message": format!("解压文件失败: {}", e)
                }),
            );
            let _ = std::fs::remove_dir_all(&temp_update_dir);
            return Err(format!("解压文件失败: {}", e));
        }
        match archive::find_executable_for_kernel(&extract_dir, kind).await {
            Ok(path) => path,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&temp_update_dir);
                return Err(error.to_string());
            }
        }
    };
    let _ = std::fs::remove_file(&download_path);

    let target_executable_path = paths::get_kernel_path_for(kind);
    info!(
        "准备迁移新内核文件从 {:?} 到 {:?}",
        found_executable_path, target_executable_path
    );

    if target_executable_path.exists() {
        let old_executable_path = if cfg!(target_os = "windows") {
            target_executable_path.with_extension("exe.old")
        } else {
            target_executable_path.with_extension("old")
        };
        if old_executable_path.exists() {
            let _ = std::fs::remove_file(&old_executable_path);
        }
        if let Err(e) = std::fs::rename(&target_executable_path, &old_executable_path) {
            warn!("重命名旧文件失败: {}, 尝试直接删除...", e);
            if let Err(e) = std::fs::remove_file(&target_executable_path) {
                let _ = std::fs::remove_dir_all(&temp_update_dir);
                return Err(format!(
                    "无法删除或重命名旧内核文件 (可能正在使用?): {}. 请尝试手动停止内核或重启应用。",
                    e
                ));
            }
        } else {
            info!("旧内核文件已重命名为: {:?}", old_executable_path);
        }
    }

    if let Err(_e) = std::fs::rename(&found_executable_path, &target_executable_path) {
        if let Err(copy_err) = std::fs::copy(&found_executable_path, &target_executable_path) {
            let _ = std::fs::remove_dir_all(&temp_update_dir);
            return Err(format!("复制新内核文件失败: {}", copy_err));
        }
    }
    info!("成功部署新内核文件: {:?}", target_executable_path);
    let _ = std::fs::remove_dir_all(&temp_update_dir);

    if cfg!(target_os = "linux") || cfg!(target_os = "macos") {
        if let Err(e) = archive::set_executable_permission(&target_executable_path) {
            warn!("设置执行权限失败: {}, 将继续...", e);
        }
    }

    let _ = window.emit(
        "kernel-download-progress",
        json!({
            "status": "completed",
            "progress": 100,
            "message": "内核下载完成！"
        }),
    );

    if was_running_before_update {
        info!("内核更新完成，自动重新启动内核");
        auto_manage_with_saved_config(&app_handle, true, "kernel-update").await;
    }

    if active_kind == kind {
        if let Ok(mut config) = db_get_app_config(app_handle.clone()).await {
            config.installed_kernel_version = Some(version);
            if let Err(e) = db_save_app_config_internal(config, &app_handle).await {
                warn!("保存内核版本信息失败: {}", e);
            } else {
                info!("已更新数据库中的已安装内核版本信息");
            }
        }
    }

    Ok(())
}

async fn download_file(
    url: &str,
    path: &Path,
    window: &WebviewWindow,
    reject_slow_source: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let client = http_client::profile_client(http_client::ClientProfile::LongDownload);

    info!("开始下载: {}", url);
    let response = tokio::time::timeout(SOURCE_RESPONSE_TIMEOUT, client.get(url).send())
        .await
        .map_err(|_| {
            format!(
                "连接或等待响应超时（{}s）",
                SOURCE_RESPONSE_TIMEOUT.as_secs()
            )
        })??;

    if !response.status().is_success() {
        return Err(format!("HTTP 错误: {}", response.status()).into());
    }

    let total_size = response.content_length();
    let mut downloaded = 0u64;
    let file = File::create(path).await?;
    let mut writer = BufWriter::with_capacity(256 * 1024, file);
    let mut stream = response.bytes_stream();

    let started_at = Instant::now();
    let mut last_emit_at: Option<Instant> = None;
    let mut last_sample_at = started_at;
    let mut last_sample_bytes = 0u64;
    let mut speed_bps = 0.0_f64;

    loop {
        let next = tokio::time::timeout(SOURCE_IDLE_TIMEOUT, stream.next())
            .await
            .map_err(|_| format!("下载停滞超过 {}s", SOURCE_IDLE_TIMEOUT.as_secs()))?;
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk?;
        writer.write_all(&chunk).await?;

        downloaded += chunk.len() as u64;
        let now = Instant::now();

        if reject_slow_source
            && downloaded < SLOW_SOURCE_MIN_BYTES
            && started_at.elapsed() >= SLOW_SOURCE_GRACE
        {
            return Err(format!(
                "下载速度过慢（{} / {}s）",
                format_byte_size(downloaded),
                SLOW_SOURCE_GRACE.as_secs()
            )
            .into());
        }

        let sample_elapsed = now.duration_since(last_sample_at).as_secs_f64();
        if sample_elapsed >= 0.25 {
            let instant = (downloaded - last_sample_bytes) as f64 / sample_elapsed;
            speed_bps = if speed_bps > 0.0 {
                speed_bps * 0.6 + instant * 0.4
            } else {
                instant
            };
            last_sample_at = now;
            last_sample_bytes = downloaded;
        }

        let complete = total_size.is_some_and(|total| total > 0 && downloaded >= total);
        let due = last_emit_at
            .is_none_or(|instant| now.duration_since(instant) >= PROGRESS_EMIT_INTERVAL);
        if due || complete {
            last_emit_at = Some(now);
            emit_download_progress(
                window,
                download_progress_percent(downloaded, total_size),
                downloaded,
                total_size,
                speed_bps,
            );
            if complete {
                break;
            }
        }
    }

    writer.flush().await?;
    if speed_bps <= 0.0 {
        let elapsed = started_at.elapsed().as_secs_f64();
        if elapsed > 0.0 {
            speed_bps = downloaded as f64 / elapsed;
        }
    }
    emit_download_progress(
        window,
        DOWNLOAD_STAGE_MAX_PROGRESS as u32,
        downloaded,
        total_size,
        speed_bps,
    );
    Ok(())
}

/// 人类可读的字节单位（与前端 `formatBytes` 保持相同 1024 进制）。
fn format_byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{} B", bytes);
    }
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit_index = 0usize;
    while value >= 1024.0 && unit_index < UNITS.len() - 1 {
        value /= 1024.0;
        unit_index += 1;
    }
    format!("{:.2} {}", value, UNITS[unit_index])
}

fn download_progress_percent(downloaded: u64, total_size: Option<u64>) -> u32 {
    match total_size {
        Some(total) if total > 0 => ((downloaded.min(total) as f64 / total as f64)
            * DOWNLOAD_STAGE_MAX_PROGRESS)
            .round() as u32,
        _ => 0,
    }
}

fn emit_download_progress(
    window: &WebviewWindow,
    progress: u32,
    downloaded: u64,
    total_size: Option<u64>,
    speed_bps: f64,
) {
    let speed = speed_bps.max(0.0).round() as u64;
    let speed_text = format!("{}/s", format_byte_size(speed));
    let message = match total_size {
        Some(total) if total > 0 => format!(
            "下载中... {} / {} · {}",
            format_byte_size(downloaded),
            format_byte_size(total),
            speed_text
        ),
        _ => format!(
            "下载中... {} · {}",
            format_byte_size(downloaded),
            speed_text
        ),
    };
    let _ = window.emit(
        "kernel-download-progress",
        json!({
            "status": "downloading",
            "progress": progress,
            "message": message,
            "downloaded_bytes": downloaded,
            "total_bytes": total_size.unwrap_or(0),
            "speed_bps": speed,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singbox_asset_keeps_legacy_names() {
        let (name, urls) = kernel_asset(KernelKind::SingBox, "1.14.4", "windows", "amd64").unwrap();
        assert_eq!(name, "sing-box-1.14.4-windows-amd64.zip");
        assert!(urls.iter().any(|url| url.ends_with(
            "https://github.com/SagerNet/sing-box/releases/download/v1.14.4/sing-box-1.14.4-windows-amd64.zip"
        )));
    }

    #[test]
    fn kernel_asset_prefers_working_mirror_and_keeps_github_fallback() {
        let (_, urls) = kernel_asset(KernelKind::Mihomo, "1.19.36", "windows", "amd64").unwrap();
        assert!(urls[0].starts_with("https://gh-proxy.com/"));
        assert!(urls.last().unwrap().starts_with("https://github.com/"));
        assert!(!urls
            .iter()
            .any(|url| url.contains("fastgit") || url.contains("fgit")));
        assert!(urls.iter().any(|url| url.contains("ghproxy.net")));
    }

    #[test]
    fn format_byte_size_uses_human_readable_units() {
        assert_eq!(format_byte_size(0), "0 B");
        assert_eq!(format_byte_size(512), "512 B");
        assert_eq!(format_byte_size(1024), "1.00 KB");
        assert_eq!(format_byte_size(2_146_304), "2.05 MB");
        assert_eq!(format_byte_size(24_829_029), "23.68 MB");
        assert_eq!(format_byte_size(1024 * 1024 * 1024), "1.00 GB");
    }

    #[test]
    fn download_progress_maps_to_first_ninety_percent() {
        assert_eq!(download_progress_percent(5, Some(10)), 45);
        assert_eq!(download_progress_percent(10, Some(10)), 90);
        assert_eq!(download_progress_percent(20, Some(10)), 90);
        assert_eq!(download_progress_percent(1024, None), 0);
        assert_eq!(download_progress_percent(1024, Some(0)), 0);
    }

    #[test]
    fn mihomo_asset_matches_release_naming() {
        let (name, urls) = kernel_asset(KernelKind::Mihomo, "1.19.36", "windows", "amd64").unwrap();
        assert_eq!(name, "mihomo-windows-amd64-v1.19.36.zip");
        assert!(urls.iter().any(|url| url.ends_with(
            "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/mihomo-windows-amd64-v1.19.36.zip"
        )));

        let (linux_name, _) =
            kernel_asset(KernelKind::Mihomo, "1.19.36", "linux", "amd64").unwrap();
        assert_eq!(linux_name, "mihomo-linux-amd64-v1.19.36.gz");
        let (mac_name, _) =
            kernel_asset(KernelKind::Mihomo, "v1.19.36", "darwin", "arm64").unwrap();
        assert_eq!(mac_name, "mihomo-darwin-arm64-v1.19.36.gz");
    }
}
