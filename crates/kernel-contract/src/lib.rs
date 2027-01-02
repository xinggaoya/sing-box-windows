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
    pub const ALL: [KernelKind; 2] = [KernelKind::SingBox, KernelKind::Mihomo];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SingBox => "sing-box",
            Self::Mihomo => "mihomo",
        }
    }

    /// 宽松解析：空值/未知值回落默认内核，引导文案不会因为脏数据启动失败。
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "mihomo" | "clash-meta" | "clash" => Self::Mihomo,
            _ => Self::SingBox,
        }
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
        .into_iter()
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
    fn descriptors_cover_every_supported_kernel() {
        let all = descriptors();
        assert_eq!(all.len(), KernelKind::ALL.len());
        for kind in KernelKind::ALL {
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
    }

    #[test]
    fn executable_names_are_platform_specific() {
        assert_eq!(KernelKind::SingBox.executable_name(true), "sing-box.exe");
        assert_eq!(KernelKind::Mihomo.executable_name(false), "mihomo");
        assert_eq!(KernelKind::Mihomo.config_file_name(), "config.yaml");
    }
}
