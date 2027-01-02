//! 多内核适配契约。
//!
//! 这里只放与平台无关的内核标识、能力矩阵和目录/文件名约定：
//! - 配置生成留在各自的 `*-core` crate（`singbox-core` / `mihomo-core`）；
//! - 进程管理、下载与 API 适配留在桌面/共享运行时层。
//!
//! 新增内核时先在本 crate 注册 `KernelKind` 与 `capabilities_from`，
//! 再在运行时层提供对应的适配器，前端通过命令读取能力矩阵决定显隐。

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// 已适配的内核类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../../../src/types/generated/KernelKind.ts")]
pub enum KernelKind {
    #[default]
    #[serde(rename = "sing-box")]
    #[ts(rename = "sing-box")]
    SingBox,
    Mihomo,
}

impl KernelKind {
    /// 全部受支持的内核（新增内核时追加到这里，其余按内核分派的 `match` 会由编译器强制补全）。
    pub const ALL: &'static [KernelKind] = &[KernelKind::SingBox, KernelKind::Mihomo];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Mihomo => "mihomo",
        }
    }

    /// 严格解析：识别内核标识与历史别名，未知值返回错误（供切换内核等用户输入入口使用）。
    pub fn parse_strict(raw: &str) -> Result<Self, String> {
        let normalized = raw.trim().to_ascii_lowercase().replace('_', "-");
        match normalized.as_str() {
            "sing-box" | "singbox" => Ok(Self::SingBox),
            "mihomo" | "clash-meta" | "clash" => Ok(Self::Mihomo),
            _ => Err(format!("不支持的内核标识: {}", raw)),
        }
    }

    /// 宽松解析：空值/未知值回落默认内核，引导文案不会因为脏数据启动失败。
    ///
    /// 只在「读持久化/外部输入、必须继续启动」的边界使用；需要区分未知值的地方
    /// 用 [`Self::parse_strict`]。
    pub fn parse(raw: &str) -> Self {
        Self::parse_strict(raw).unwrap_or_default()
    }

    /// 在 [`KernelKind::ALL`] 中的位置（进程内缓存编码用）。
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|kind| *kind == self)
            .expect("KernelKind::ALL 必须覆盖所有内核变体")
    }

    /// 由 [`KernelKind::ALL`] 的位置还原内核，越界回落默认内核。
    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Mihomo => "Mihomo",
        }
    }

    pub fn work_subdir(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Mihomo => "mihomo",
        }
    }

    pub fn config_file_name(self) -> &'static str {
        match self {
            Self::SingBox => "config.json",
            Self::Mihomo => "config.yaml",
        }
    }

    /// 各平台发布包与安装目录使用的可执行文件名。
    pub fn executable_name(self, windows: bool) -> &'static str {
        match (self, windows) {
            (Self::SingBox, true) => "sing-box.exe",
            (Self::SingBox, false) => "sing-box",
            (Self::Mihomo, true) => "mihomo.exe",
            (Self::Mihomo, false) => "mihomo",
        }
    }

    pub fn repository(self) -> &'static str {
        match self {
            Self::SingBox => "SagerNet/sing-box",
            Self::Mihomo => "MetaCubeX/mihomo",
        }
    }

    /// 读取二进制版本号时传入的子命令参数。
    pub fn version_args(self) -> &'static [&'static str] {
        match self {
            Self::SingBox => &["version"],
            Self::Mihomo => &["-v"],
        }
    }

    /// 内嵌资源中版本文件名（随包资源的版本声明）。
    pub fn embedded_version_file_name(self) -> &'static str {
        match self {
            Self::SingBox => "version.txt",
            Self::Mihomo => "mihomo-version.txt",
        }
    }

    /// 获取不到最新版本时的默认下载版本。
    pub fn default_version(self) -> &'static str {
        match self {
            Self::SingBox => "1.14.4",
            Self::Mihomo => "1.19.36",
        }
    }

    /// 启动内核时的工作目录/配置文件参数。
    pub fn launch_args(self, work_dir: &str, config_path: &str) -> Vec<String> {
        match self {
            Self::SingBox => vec![
                "run".to_string(),
                "-D".to_string(),
                work_dir.to_string(),
                "-c".to_string(),
                config_path.to_string(),
            ],
            Self::Mihomo => vec![
                "-d".to_string(),
                work_dir.to_string(),
                "-f".to_string(),
                config_path.to_string(),
            ],
        }
    }

    /// 上游 Release 资产的文件名（`platform` 取 `windows` / `darwin` / `linux`）。
    pub fn release_asset_name(self, version: &str, platform: &str, arch: &str) -> Option<String> {
        let version = version.trim().trim_start_matches('v');
        match self {
            Self::SingBox => match platform {
                "windows" => Some(format!("sing-box-{}-windows-{}.zip", version, arch)),
                "darwin" => Some(format!("sing-box-{}-darwin-{}.tar.gz", version, arch)),
                "linux" => Some(format!("sing-box-{}-linux-{}.tar.gz", version, arch)),
                _ => None,
            },
            Self::Mihomo => match platform {
                "windows" => Some(format!("mihomo-windows-{}-v{}.zip", arch, version)),
                "darwin" => Some(format!("mihomo-darwin-{}-v{}.gz", arch, version)),
                "linux" => Some(format!("mihomo-linux-{}-v{}.gz", arch, version)),
                _ => None,
            },
        }
    }

    /// 发布包解压出的文件名是否可识别为该内核的可执行文件。
    ///
    /// Mihomo 的 Windows 发布包内文件名是 `mihomo-windows-<arch>.exe`，与安装目标名
    /// `mihomo.exe` 不一致；Unix 发布包为 `mihomo-<os>-<arch>`。
    pub fn matches_release_executable(self, file_name: &str, windows: bool) -> bool {
        if file_name == self.executable_name(windows) {
            return true;
        }
        match self {
            Self::SingBox => false,
            Self::Mihomo => {
                let lower = file_name.to_ascii_lowercase();
                if windows {
                    lower.starts_with("mihomo") && lower.ends_with(".exe")
                } else {
                    lower.starts_with("mihomo-") && !lower.contains('.')
                }
            }
        }
    }

    /// 手动导入校验时用于识别「是不是该内核二进制」的名称/输出了特征词。
    pub fn identity_markers(self) -> &'static [&'static str] {
        match self {
            Self::SingBox => &["sing-box"],
            Self::Mihomo => &["mihomo", "clash"],
        }
    }
}

/// 内核能力矩阵，前端按此显隐与置灰功能。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/KernelCapabilities.ts"
)]
pub struct KernelCapabilities {
    pub tun: bool,
    pub system_proxy: bool,
    pub url_test: bool,
    /// 单节点延迟测试：Mihomo 提供 `/proxies/{name}/delay`；sing-box 1.14 gRPC 没有对应 RPC。
    pub node_delay_test: bool,
    pub connections: bool,
    pub logs: bool,
    pub custom_rules: bool,
    pub route_rules: bool,
    /// 是否使用本程序的配置生成 / 高级参数编辑（sing-box 的 DNS、FakeDNS、TLS 等设置区）。
    pub config_profile_editor: bool,
    pub outbounds_overview: bool,
    pub quality_test: bool,
    pub stun_test: bool,
    pub service_endpoints: bool,
    pub mobile: bool,
    pub embedded_install: bool,
}

/// 内核静态描述（供目录接口与设置页展示）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/KernelDescriptor.ts")]
pub struct KernelDescriptor {
    pub id: KernelKind,
    pub name: String,
    pub vendor: String,
    pub description: String,
    pub repository: String,
    pub config_file_name: String,
    pub capabilities: KernelCapabilities,
}

pub fn capabilities_for(kind: KernelKind) -> KernelCapabilities {
    match kind {
        KernelKind::SingBox => KernelCapabilities {
            tun: true,
            system_proxy: true,
            url_test: true,
            node_delay_test: false,
            connections: true,
            logs: true,
            custom_rules: true,
            route_rules: true,
            config_profile_editor: true,
            outbounds_overview: true,
            quality_test: true,
            stun_test: true,
            service_endpoints: true,
            mobile: true,
            embedded_install: true,
        },
        KernelKind::Mihomo => KernelCapabilities {
            tun: true,
            system_proxy: true,
            url_test: true,
            node_delay_test: true,
            connections: true,
            logs: true,
            custom_rules: true,
            route_rules: true,
            config_profile_editor: false,
            outbounds_overview: true,
            quality_test: true,
            stun_test: false,
            service_endpoints: false,
            mobile: false,
            embedded_install: true,
        },
    }
}

pub fn descriptors() -> Vec<KernelDescriptor> {
    KernelKind::ALL
        .iter()
        .copied()
        .map(|kind| {
            let (vendor, description) = match kind {
                KernelKind::SingBox => (
                    "SagerNet",
                    "基于 sing-box 1.14+ 官方 gRPC API 的完整配置生成与运行适配",
                ),
                KernelKind::Mihomo => (
                    "MetaCubeX",
                    "Clash.Meta 内核，直接运行原生 YAML 配置并通过 Clash REST API 交互",
                ),
            };
            KernelDescriptor {
                id: kind,
                name: kind.display_name().to_string(),
                vendor: vendor.to_string(),
                description: description.to_string(),
                repository: kind.repository().to_string(),
                config_file_name: kind.config_file_name().to_string(),
                capabilities: capabilities_for(kind),
            }
        })
        .collect()
}

/// 内核安装态（文件层）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../src/types/generated/InstallState.ts")]
pub enum InstallState {
    Missing,
    FileLost,
    Installed,
    Unreadable,
}

impl InstallState {
    pub fn is_installed(&self) -> bool {
        matches!(self, InstallState::Installed | InstallState::Unreadable)
    }
}

/// 内核安装态探测结果。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/KernelInstallation.ts"
)]
pub struct KernelInstallation {
    pub kernel: String,
    pub state: InstallState,
    pub version: Option<String>,
    pub detail: Option<String>,
    pub kernel_path: String,
}

/// 多内核目录条目。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(
    export,
    export_to = "../../../src/types/generated/KernelCatalogEntry.ts"
)]
pub struct KernelCatalogEntry {
    pub id: KernelKind,
    pub name: String,
    pub vendor: String,
    pub description: String,
    pub repository: String,
    pub config_file_name: String,
    pub capabilities: KernelCapabilities,
    pub active: bool,
    pub installed: bool,
    pub install_state: InstallState,
    pub installed_version: Option<String>,
    pub kernel_path: String,
}

/// 当前环境支持的内核目录。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../src/types/generated/KernelCatalog.ts")]
pub struct KernelCatalog {
    pub active_kernel: KernelKind,
    pub kernels: Vec<KernelCatalogEntry>,
}

pub fn descriptor_for(kind: KernelKind) -> KernelDescriptor {
    descriptors()
        .into_iter()
        .find(|item| item.id == kind)
        .expect("KernelKind::ALL 与 descriptors 必须同步")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_normalizes_aliases_and_falls_back() {
        assert_eq!(KernelKind::parse("mihomo"), KernelKind::Mihomo);
        assert_eq!(KernelKind::parse(" Clash-Meta "), KernelKind::Mihomo);
        assert_eq!(KernelKind::parse("sing_box"), KernelKind::SingBox);
        assert_eq!(KernelKind::parse("unknown"), KernelKind::SingBox);
        assert_eq!(KernelKind::parse(""), KernelKind::SingBox);
    }

    #[test]
    fn strict_parse_accepts_known_aliases_and_rejects_unknown() {
        assert_eq!(
            KernelKind::parse_strict("sing-box").unwrap(),
            KernelKind::SingBox
        );
        assert_eq!(
            KernelKind::parse_strict("singbox").unwrap(),
            KernelKind::SingBox
        );
        assert_eq!(
            KernelKind::parse_strict("mihomo").unwrap(),
            KernelKind::Mihomo
        );
        assert_eq!(
            KernelKind::parse_strict("Clash-Meta").unwrap(),
            KernelKind::Mihomo
        );
        assert!(KernelKind::parse_strict("unknown-kernel").is_err());
    }

    #[test]
    fn index_roundtrips_every_kernel() {
        for (index, kind) in KernelKind::ALL.iter().copied().enumerate() {
            assert_eq!(kind.index(), index);
            assert_eq!(KernelKind::from_index(index), kind);
        }
        assert_eq!(KernelKind::from_index(usize::MAX), KernelKind::default());
    }

    #[test]
    fn release_assets_and_launch_args_are_kernel_specific() {
        assert_eq!(
            KernelKind::SingBox
                .release_asset_name("1.14.4", "windows", "amd64")
                .as_deref(),
            Some("sing-box-1.14.4-windows-amd64.zip")
        );
        assert_eq!(
            KernelKind::Mihomo
                .release_asset_name("v1.19.36", "darwin", "arm64")
                .as_deref(),
            Some("mihomo-darwin-arm64-v1.19.36.gz")
        );
        assert_eq!(
            KernelKind::SingBox.release_asset_name("1.0.0", "android", "arm64"),
            None
        );
        assert_eq!(
            KernelKind::Mihomo.launch_args("C:/work/mihomo", "C:/c.yaml"),
            vec!["-d", "C:/work/mihomo", "-f", "C:/c.yaml"]
        );
        assert_eq!(
            KernelKind::SingBox.launch_args("C:/work/sing-box", "C:/c.json"),
            vec!["run", "-D", "C:/work/sing-box", "-c", "C:/c.json"]
        );
        assert!(KernelKind::Mihomo.matches_release_executable("mihomo-windows-amd64.exe", true));
        assert!(!KernelKind::SingBox.matches_release_executable("mihomo-windows-amd64.exe", true));
        assert_eq!(KernelKind::Mihomo.version_args(), &["-v"]);
        assert_eq!(
            KernelKind::SingBox.embedded_version_file_name(),
            "version.txt"
        );
    }

    #[test]
    fn descriptors_cover_every_supported_kernel() {
        let all = descriptors();
        assert_eq!(all.len(), KernelKind::ALL.len());
        for &kind in KernelKind::ALL {
            assert_eq!(descriptor_for(kind).id, kind);
        }
    }

    #[test]
    fn mihomo_advertises_rest_capabilities_without_singbox_only_features() {
        let caps = capabilities_for(KernelKind::Mihomo);
        assert!(caps.tun && caps.url_test && caps.connections && caps.logs);
        assert!(caps.node_delay_test);
        // 网络质量测试由代理带宽测量回退提供；STUN / 服务端点仍是 sing-box 独有。
        assert!(caps.quality_test);
        assert!(!caps.stun_test && !caps.service_endpoints);
        assert!(caps.embedded_install);
        assert!(!caps.mobile);
        // 配置生成/高级参数编辑是 sing-box 专属能力。
        assert!(!caps.config_profile_editor);
        assert!(capabilities_for(KernelKind::SingBox).config_profile_editor);
    }

    #[test]
    fn executable_names_are_platform_specific() {
        assert_eq!(KernelKind::SingBox.executable_name(true), "sing-box.exe");
        assert_eq!(KernelKind::Mihomo.executable_name(false), "mihomo");
        assert_eq!(KernelKind::Mihomo.config_file_name(), "config.yaml");
    }
}
