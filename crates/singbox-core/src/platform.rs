//! 平台差异的**参数化**表达。
//!
//! ## 为什么是参数而不是条件编译
//!
//! 本仓库最终要同时承载桌面（Windows / Linux / macOS）、安卓与将来的 iOS。
//! 三者的业务逻辑（订阅解析、配置生成、内核控制、订阅编排）**完全共用**，
//! 差别只在少数几个可枚举的事实：
//!
//! - 应用数据目录在哪；
//! - 要不要在 sing-box 配置里写 `services: [{ type: "api" }]`；
//! - TUN 适配器的接口名是什么；
//! - 默认 DNS 用哪几个。
//!
//! 这些事实用**参数**（[`PlatformProfile`]）表达，而不是 `#[cfg(target_os = …)]`：
//! 条件编译会把「同一套逻辑」分裂成「每个平台一份副本」，
//! 那正是本轮重构要消灭的东西（安卓与桌面曾各写一遍订阅解析与配置生成）。
//!
//! 平台壳（`src-tauri/src/desktop/`、`src-tauri/src/mobile/`）负责构造
//! [`PlatformProfile`]，共享层只消费它。
//!
//! ## 与 [`crate::config::GenPaths`] 的关系
//!
//! [`GenPaths`](crate::config::GenPaths) 是「**这一次**生成配置需要的路径参数」
//! （内核工作目录、rule-set 缓存目录——两者都可能尚未就绪，故为 `Option`）。
//! [`AppPaths`] 是「**这个平台**的应用目录布局」，是更稳定的那一层。
//! [`PlatformProfile`] 把两者与其它平台事实放在一起，由调用方组装成 `GenPaths` 传给生成器。

use std::path::PathBuf;

/// 本项目支持的平台。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    /// 桌面：Windows / Linux / macOS。内核是**外置进程**，通过
    /// `services: [{ type: "api" }]` 暴露 gRPC-Web（HTTP/1.1）。
    Desktop,
    /// 安卓：内核是**进程内 libbox**（`command.sock` + 原生 gRPC），
    /// 由 `VpnService` 承载 TUN。
    Android,
    /// iOS：内核是进程内 libbox（与安卓同构），但 TUN 由 NetworkExtension 承载。
    ///
    /// 本仓库当前**不实现** iOS（无 NetworkExtension、无 Xcode 工程），
    /// 这里只留落点：任何需要「移动端」语义的分支都应写成
    /// `matches!(profile.platform, Platform::Android | Platform::Ios)`，
    /// 而不是 `target_os = "android"`。
    Ios,
}

impl Platform {
    /// 是否是「进程内内核」的移动端平台。
    ///
    /// 进程内内核通过 `command.sock` 说**原生 gRPC**（不是 gRPC-Web），
    /// 因此不需要在配置里写 `services: [{ type: "api" }]`。
    pub fn is_embedded_kernel(self) -> bool {
        matches!(self, Platform::Android | Platform::Ios)
    }

    /// 人类可读的平台名（用于日志与诊断）。
    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Desktop => "desktop",
            Platform::Android => "android",
            Platform::Ios => "ios",
        }
    }
}

/// 应用目录布局。
///
/// 桌面端用「安装目录 + 工作目录」的既有布局；移动端用**应用私有目录**
/// （Android 的 `context.filesDir` / iOS 的 Application Support）——
/// 移动端的系统会清理缓存目录，所以可持久化数据必须落在私有目录里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// 应用数据根目录（数据库、旧应用迁移数据等）。
    pub data_dir: PathBuf,
    /// 订阅配置目录（`config-*.json` 落在这里）。
    pub config_dir: PathBuf,
    /// 日志目录。
    pub log_dir: PathBuf,
    /// rule-set 本地缓存目录。桌面端在缓存服务初始化前是 `None`
    /// （此时配置里不写 `initial_path`）；移动端随应用目录一起就绪。
    pub rule_set_cache_dir: Option<PathBuf>,
    /// 内核可执行文件路径。桌面端是随包发布的二进制；
    /// 移动端是**进程内 libbox**，没有独立可执行文件，故为 `None`。
    pub kernel_path: Option<PathBuf>,
}

impl Default for AppPaths {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::new(),
            config_dir: PathBuf::new(),
            log_dir: PathBuf::new(),
            rule_set_cache_dir: None,
            kernel_path: None,
        }
    }
}

/// 平台差异的参数集合。
///
/// 由各平台壳构造后注入共享层；共享层**只读**它，不判断 `target_os`。
///
/// ⚠️ 这里只放**平台特有**的事实。用户可配的东西（DNS、测速地址、分组策略）
/// 仍然由 `AppConfig` 决定——否则会出现「两处真相」：
/// 一处是 `AppConfig`，一处是 profile，改一处忘另一处。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformProfile {
    /// 平台标识。
    pub platform: Platform,
    /// 应用目录布局。
    pub paths: AppPaths,
    /// 是否在 sing-box 配置里写 `services: [{ type: "api" }]`。
    ///
    /// 桌面端需要（外置内核靠它提供 gRPC-Web）；移动端不需要
    /// （进程内 libbox 自带 `CommandServer`，走 `command.sock`）。
    pub write_api_service: bool,
    /// TUN 适配器的接口名（平台提示）。
    ///
    /// ⚠️ 当前配置生成器**不消费**这个字段：桌面端由 `TunProfile` 自己
    /// 决定（Windows/Linux 固定 `singbox_tun`、macOS 交给系统）；
    /// 移动端写不写都行 —— libbox / NetworkExtension 由系统创建接口
    /// （`tun0` / `utunN`），会忽略 `interface_name`。
    ///
    /// 保留它只是为了给后续平台（如需要显式命名接口的实现）一个落点。
    pub tun_interface_name: Option<String>,
}

impl PlatformProfile {
    /// 桌面端 profile 的默认值。
    ///
    /// ⚠️ 这些值必须与搬迁前的桌面行为**逐字一致**——
    /// 配置生成的黄金样本（`config/testdata/config_golden/`）就是靠它守住的。
    pub fn desktop() -> Self {
        Self {
            platform: Platform::Desktop,
            paths: AppPaths::default(),
            write_api_service: true,
            tun_interface_name: None,
        }
    }

    /// 移动端 profile 的默认值（进程内内核）。
    ///
    /// `tun_interface_name` 留 `None`：接口由系统创建，名字由系统决定，
    /// 配置里的 `interface_name` 会被 libbox 忽略。
    pub fn mobile(platform: Platform) -> Self {
        Self {
            platform,
            paths: AppPaths::default(),
            write_api_service: false,
            tun_interface_name: None,
        }
    }

    /// 指定 TUN 接口名（移动端由 `VpnService` / NetworkExtension 决定）。
    pub fn with_tun_interface_name(mut self, name: Option<String>) -> Self {
        self.tun_interface_name = name;
        self
    }

    /// 是否需要写 `services: [{ type: "api" }]`。
    pub fn writes_api_service(&self) -> bool {
        self.write_api_service
    }

    /// 是否**必须**有 TUN inbound。
    ///
    /// 移动端没有系统代理，VPN 的唯一流量入口就是 TUN：
    /// 配置里没有 `tun`，libbox 就不会回调 `PlatformInterface.openTun`，
    /// `VpnService`/`NetworkExtension` 也就不会 `establish()` ——
    /// 界面显示「已连接」、内核也在跑，但设备流量完全不经过代理。
    ///
    /// 所以这是平台**事实**，不是用户选项：移动端用户的 `tun_enabled`
    /// 无论是什么值，生成/补丁出的配置都必须带 TUN。
    pub fn requires_tun(&self) -> bool {
        self.platform.is_embedded_kernel()
    }

    /// 平台强制使用的 TUN 协议栈；`None` 表示尊重用户配置。
    ///
    /// 移动端必须是 `gvisor`：
    ///
    /// - `system` / `mixed` 的 **TCP** 走「内核 socketpair + 监听端口转发」，
    ///   依赖 TUN 地址在本机路由表中可达。Android 的 VpnService 路由由系统
    ///   与 `route_exclude_address` 共同决定，实测该转发链路不可用，
    ///   TCP 连接全部超时；
    /// - 只有 **UDP/QUIC** 走 gVisor 的部分仍然可用，于是表现为
    ///   「浏览器（QUIC）能上，微信等 TCP 应用完全没网」；
    /// - 移动端即使设置里保存了 `system` / `mixed`，也不会生效 ——
    ///   这里必须以平台事实覆盖，不能把它当成可选项。
    ///
    /// 这是平台事实，不是对 `AppConfig` 的二次解释：生成、补丁、
    /// 以及已有 `tun` inbound 的归一化都必须以它为准。
    pub fn forced_tun_stack(&self) -> Option<&'static str> {
        if self.platform.is_embedded_kernel() {
            Some("gvisor")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_is_not_embedded_kernel() {
        // 桌面端是外置进程，靠 `services: [{type:"api"}]` 提供 gRPC-Web
        assert!(!Platform::Desktop.is_embedded_kernel());
    }

    #[test]
    fn mobile_platforms_are_embedded_kernel() {
        // 安卓与 iOS 都是进程内 libbox → 走 command.sock 的原生 gRPC
        assert!(Platform::Android.is_embedded_kernel());
        assert!(Platform::Ios.is_embedded_kernel());
    }

    #[test]
    fn platform_names_are_stable() {
        // 这些名字会进日志与诊断文案，改动等于换 API
        assert_eq!(Platform::Desktop.as_str(), "desktop");
        assert_eq!(Platform::Android.as_str(), "android");
        assert_eq!(Platform::Ios.as_str(), "ios");
    }

    #[test]
    fn desktop_profile_writes_api_service_and_leaves_tun_to_system() {
        let profile = PlatformProfile::desktop();
        assert!(profile.writes_api_service());
        // 桌面端 TUN 接口名由系统分配 → None
        assert_eq!(profile.tun_interface_name, None);
        assert_eq!(profile.platform, Platform::Desktop);
    }

    #[test]
    fn mobile_profile_does_not_write_api_service() {
        // 进程内 libbox 自带 CommandServer，不需要 services:[api]
        let profile = PlatformProfile::mobile(Platform::Android);
        assert!(!profile.writes_api_service());
        assert_eq!(profile.platform, Platform::Android);

        // iOS 同样不写
        assert!(!PlatformProfile::mobile(Platform::Ios).writes_api_service());
    }

    #[test]
    fn mobile_profile_carries_tun_interface_name() {
        // 移动端 TUN 接口名由 VpnService 决定，必须能注入
        let profile = PlatformProfile::mobile(Platform::Android)
            .with_tun_interface_name(Some("tun0".to_string()));
        assert_eq!(profile.tun_interface_name.as_deref(), Some("tun0"));
    }
}
