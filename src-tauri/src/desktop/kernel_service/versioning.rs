use crate::constants::{common::messages, paths};
use crate::shared::utils::http_client;
use serde::Deserialize;
use std::process::Command;
use tauri::AppHandle;
use tracing::{info, warn};

/// GitHub 镜像前缀。直连 api.github.com 在国内常超时，按顺序回退到各加速镜像。
///
/// 此前「最新版本」与「版本列表」两个函数各写了一份完全相同的 4 元素数组，
/// 增删镜像必须改两处，漏改会导致某个功能走不到新镜像。
const GITHUB_MIRROR_PREFIXES: [&str; 4] = [
    "", // 直连
    "https://v6.gh-proxy.com/",
    "https://gh-proxy.com/",
    "https://ghfast.top/",
];

/// 按镜像顺序拼出候选 URL 列表（直连优先，然后逐个镜像回退）
fn github_api_candidates(path: &str) -> Vec<String> {
    GITHUB_MIRROR_PREFIXES
        .iter()
        .map(|prefix| format!("{}https://api.github.com{}", prefix, path))
        .collect()
}

pub(super) async fn get_latest_kernel_version_for(
    kind: kernel_contract::KernelKind,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    #[derive(Deserialize)]
    struct GitHubRelease {
        tag_name: String,
    }

    let client = http_client::profile_client(http_client::ClientProfile::GitHubApi);

    let path = format!("/repos/{}/releases/latest", kind.repository());
    let api_urls = github_api_candidates(&path);

    for (index, api_url) in api_urls.iter().enumerate() {
        info!("尝试第 {} 个 API 源获取版本: {}", index + 1, api_url);

        match client.get(api_url).send().await {
            Ok(response) => {
                if response.status().is_success() {
                    let release: GitHubRelease = response.json().await?;
                    let tag_name = release.tag_name;

                    let version = if let Some(stripped) = tag_name.strip_prefix('v') {
                        stripped.to_string()
                    } else {
                        tag_name
                    };

                    info!("成功获取版本号: {} (来源: {})", version, api_url);
                    return Ok(version);
                } else {
                    warn!(
                        "API 返回错误状态: {} (来源: {})",
                        response.status(),
                        api_url
                    );
                }
            }
            Err(e) => {
                warn!("API 请求失败: {} (来源: {})", e, api_url);
            }
        }
    }

    Err("所有 API 源都获取版本失败".into())
}

pub(super) async fn get_kernel_releases_for(
    kind: kernel_contract::KernelKind,
) -> Result<Vec<String>, Box<dyn std::error::Error + Send + Sync>> {
    #[derive(Deserialize)]
    struct GitHubRelease {
        tag_name: String,
        prerelease: bool,
    }

    let client = http_client::profile_client(http_client::ClientProfile::GitHubApi);

    let path = format!("/repos/{}/releases", kind.repository());
    let api_urls = github_api_candidates(&path);

    for (index, api_url) in api_urls.iter().enumerate() {
        info!("尝试第 {} 个 API 源获取版本列表: {}", index + 1, api_url);

        match client.get(api_url).send().await {
            Ok(response) => {
                if response.status().is_success() {
                    let releases: Vec<GitHubRelease> = response.json().await?;
                    let versions: Vec<String> = releases
                        .into_iter()
                        .filter(|r| !r.prerelease) // Filter out GitHub pre-releases
                        .map(|r| {
                            if let Some(stripped) = r.tag_name.strip_prefix('v') {
                                stripped.to_string()
                            } else {
                                r.tag_name
                            }
                        })
                        .filter(|v| {
                            let lower = v.to_lowercase();
                            !lower.contains("rc")
                                && !lower.contains("beta")
                                && !lower.contains("alpha")
                        })
                        .collect();

                    info!(
                        "成功获取版本列表（已过滤正式版），共 {} 个版本 (来源: {})",
                        versions.len(),
                        api_url
                    );
                    return Ok(versions);
                } else {
                    warn!(
                        "API 返回错误状态: {} (来源: {})",
                        response.status(),
                        api_url
                    );
                }
            }
            Err(e) => {
                warn!("API 请求失败: {} (来源: {})", e, api_url);
            }
        }
    }

    Err("所有 API 源都获取版本列表失败".into())
}

#[tauri::command]
pub async fn check_kernel_version(
    app_handle: AppHandle,
    kernel: Option<String>,
) -> Result<String, String> {
    let kind = kernel
        .as_deref()
        .map(kernel_contract::KernelKind::parse)
        .unwrap_or_else(crate::shared::system::kernel_selection::cached_kind);

    // 1) 两个内核都支持内嵌资源自愈：本地文件缺失时从随包资源恢复
    let kernel_path = paths::get_kernel_path_for(kind);
    if !kernel_path.exists() {
        let _ =
            crate::desktop::kernel_service::embedded::ensure_embedded_kernel_for(&app_handle, kind)
                .await;
    }

    // 2) 统一走安装态探测：文件在不在、版本读不读得到、历史上装过没有。
    let installation =
        crate::shared::system::kernel_installation::probe_installation_for(&app_handle, kind).await;

    use crate::shared::system::kernel_installation::InstallState;
    match installation.state {
        InstallState::Installed => Ok(installation.version.unwrap_or_default()),
        InstallState::Unreadable => Err(installation
            .detail
            .unwrap_or_else(|| messages::ERR_GET_VERSION_FAILED.to_string())),
        InstallState::FileLost => Err(messages::ERR_KERNEL_FILE_LOST.to_string()),
        InstallState::Missing => Err(messages::ERR_KERNEL_NOT_FOUND.to_string()),
    }
}

/// 启动前配置门禁：按当前活跃内核校验对应配置文件（校验逻辑在各自适配器里）。
pub async fn check_config_validity(
    app_handle: AppHandle,
    config_path: String,
) -> Result<(), String> {
    crate::shared::proxy_service::adapter::active_adapter(&app_handle)
        .await?
        .validate_config(&app_handle, &config_path)
        .await
}

pub(super) fn get_system_arch() -> &'static str {
    if let Ok(force_arch) = std::env::var("SING_BOX_FORCE_ARCH") {
        info!("用户手动指定架构: {}", force_arch);
        return match force_arch.as_str() {
            "amd64" | "x86_64" => "amd64",
            "386" | "i386" => "386",
            "arm64" | "aarch64" => "arm64",
            "armv5" => "armv5",
            _ => "amd64",
        };
    }

    info!("Rust ARCH 常量: {}", std::env::consts::ARCH);

    if cfg!(target_os = "windows") {
        crate::desktop::platform::get_system_arch()
    } else if cfg!(target_os = "linux") {
        let mut detected_arch = "amd64";

        if let Ok(output) = Command::new("uname").arg("-m").output() {
            if let Ok(arch_str) = String::from_utf8(output.stdout) {
                let arch = arch_str.trim();
                info!("uname -m 输出: '{}'", arch);

                detected_arch = match arch {
                    "x86_64" | "amd64" => "amd64",
                    "i386" | "i486" | "i586" | "i686" => "386",
                    "aarch64" | "arm64" => "arm64",
                    "armv7l" | "armv6l" => "armv5",
                    _ => match std::env::consts::ARCH {
                        "x86_64" => "amd64",
                        "x86" => "386",
                        "aarch64" => "arm64",
                        _ => "amd64",
                    },
                };
                info!("通过 uname 检测到的架构: {}", detected_arch);
            }
        } else {
            info!("uname 命令执行失败，使用 Rust ARCH 常量");
        }

        if detected_arch == "amd64" && std::env::consts::ARCH != "x86_64" {
            detected_arch = match std::env::consts::ARCH {
                "x86_64" => "amd64",
                "x86" => "386",
                "aarch64" => "arm64",
                "arm" => "armv5",
                _ => "amd64",
            };
            info!("通过 Rust ARCH 常量检测到的架构: {}", detected_arch);
        }

        detected_arch
    } else if cfg!(target_os = "macos") {
        let mut detected_arch = "amd64";

        if let Ok(output) = Command::new("uname").arg("-m").output() {
            if let Ok(arch_str) = String::from_utf8(output.stdout) {
                let arch = arch_str.trim();
                info!("uname -m 输出: '{}'", arch);

                detected_arch = match arch {
                    "x86_64" | "amd64" => "amd64",
                    "i386" | "i486" | "i586" | "i686" => "386",
                    "aarch64" | "arm64" => "arm64",
                    "armv7l" | "armv6l" => "armv5",
                    _ => match std::env::consts::ARCH {
                        "x86_64" => "amd64",
                        "x86" => "386",
                        "aarch64" => "arm64",
                        _ => "amd64",
                    },
                };
                info!("通过 uname 检测到的架构: {}", detected_arch);
            }
        } else {
            info!("uname 命令执行失败，使用 Rust ARCH 常量");
        }

        if detected_arch == "amd64" && std::env::consts::ARCH != "x86_64" {
            detected_arch = match std::env::consts::ARCH {
                "x86_64" => "amd64",
                "x86" => "386",
                "aarch64" => "arm64",
                "arm" => "armv5",
                _ => "amd64",
            };
            info!("通过 Rust ARCH 常量检测到的架构: {}", detected_arch);
        }

        detected_arch
    } else {
        info!("其他平台，使用默认架构 amd64");
        "amd64"
    }
}

#[tauri::command]
pub async fn get_latest_kernel_version_cmd(kernel: Option<String>) -> Result<String, String> {
    let kind = kernel
        .as_deref()
        .map(kernel_contract::KernelKind::parse)
        .unwrap_or_else(crate::shared::system::kernel_selection::cached_kind);
    get_latest_kernel_version_for(kind)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_kernel_releases_cmd(kernel: Option<String>) -> Result<Vec<String>, String> {
    let kind = kernel
        .as_deref()
        .map(kernel_contract::KernelKind::parse)
        .unwrap_or_else(crate::shared::system::kernel_selection::cached_kind);
    get_kernel_releases_for(kind)
        .await
        .map_err(|e| e.to_string())
}
