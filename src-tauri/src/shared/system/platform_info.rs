//! 平台信息与前端能力开关（桌面与安卓共用）。
//!
//! ## 为什么放在共享层
//!
//! 前端需要知道「当前是不是移动端」，才能决定布局（底部 Tab vs 侧栏）、
//! 隐藏桌面专属入口（窗口按钮 / 系统代理 / 提权）、并切换内核控制路径
//! （桌面：外置进程；移动：进程内 libbox + VPN）。
//!
//! 这层以前在 `desktop::system::update_service` 里——那是**应用内更新**的模块，
//! 移动端不走应用商店更新，于是整个命令在安卓上不存在，前端连平台都问不到。
//! 现在平台探测与「应用内更新」彻底分开：探测在共享层，更新能力在桌面层。

use serde::Serialize;

/// 当前平台的稳定标识。
///
/// 直接取编译目标 OS：Windows → `windows`、macOS → `macos`、
/// Linux → `linux`、Android → `android`、iOS → `ios`。
pub fn platform_identifier() -> &'static str {
    std::env::consts::OS
}

/// 是否为移动端（安卓 / iOS）。
pub fn is_mobile_platform() -> bool {
    matches!(platform_identifier(), "android" | "ios")
}

/// 平台信息与能力开关。
#[derive(Debug, Clone, Serialize)]
pub struct PlatformInfo {
    /// 平台标识（`windows` / `macos` / `linux` / `android` / `ios`）
    pub platform: String,
    /// CPU 架构（`amd64` / `arm64` / `386` / `armv7`）
    pub arch: String,
    /// 是否为移动端
    pub is_mobile: bool,
    /// 是否能**下载并安装**更新包（Windows / Android / macOS）
    ///
    /// 注意与 [supports_update_check] 区分：检查更新、拉取 Release Notes、
    /// 打开发布页在所有桌面平台都可用；Windows / Android 下载后拉起安装器，
    /// macOS 下载 DMG 后自动挂载，由用户把应用拖入「应用程序」完成安装。
    pub supports_in_app_update: bool,
    /// 是否能检查更新（桌面端通用；移动端由应用商店 / GitHub Releases 负责）
    pub supports_update_check: bool,
    /// 是否支持系统代理开关（移动端由 VPN 接管全部流量，不需要）
    pub supports_system_proxy: bool,
    /// 是否需要提权（Windows 提权 / Unix sudo；移动端不需要）
    pub supports_privilege_escalation: bool,
    /// 是否支持托盘（移动端没有系统托盘）
    pub supports_tray: bool,
    /// 是否支持窗口最小化 / 最大化 / 关闭按钮（移动端由系统提供）
    pub supports_window_controls: bool,
    /// 是否支持下载 / 导入内核
    ///
    /// 移动端的内核以 AAR 形式内嵌在 APK 里，没有「下载 / 导入」的概念。
    pub supports_kernel_management: bool,
    /// 是否支持按 Wi-Fi SSID 自动切换代理状态（Windows 原生 WLAN 能力）
    pub supports_wifi_proxy_switch: bool,
}

/// 取当前平台的完整信息与能力开关。
pub fn current_platform_info() -> PlatformInfo {
    let platform = platform_identifier().to_string();
    let is_mobile = is_mobile_platform();
    PlatformInfo {
        arch: system_arch().to_string(),
        // Windows 拉起安装器；Android 走「下载 APK → 系统安装器」；
        // macOS 下载 DMG 后自动挂载（拖拽安装）；iOS 只能跳商店，不支持应用内安装。
        supports_in_app_update: matches!(platform.as_str(), "windows" | "android" | "macos"),
        // 两端都能检查更新：移动端检查到新版本后引导下载 APK。
        supports_update_check: true,
        supports_system_proxy: !is_mobile,
        supports_privilege_escalation: !is_mobile,
        supports_tray: !is_mobile,
        supports_window_controls: !is_mobile,
        supports_kernel_management: !is_mobile,
        supports_wifi_proxy_switch: platform == "windows",
        is_mobile,
        platform,
    }
}

/// 取当前 CPU 架构（归一化到前端与内核下载共用的命名）。
pub fn system_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "x86" => "386",
        "aarch64" => "arm64",
        "arm" => "armv7",
        other => other,
    }
}

/// 获取当前平台信息（简化版，兼容旧接口）。
#[tauri::command]
pub async fn get_platform_info() -> Result<String, String> {
    Ok(platform_identifier().to_string())
}

/// 获取平台能力开关。
///
/// 前端用它决定：移动端用底部 Tab 导航、隐藏系统代理 / 提权 / 窗口按钮，
/// 并把「连接」切到移动端的内核控制命令。
#[tauri::command]
pub async fn get_platform_capabilities() -> Result<PlatformInfo, String> {
    Ok(current_platform_info())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_platforms_are_detected() {
        // 编译目标是移动端时，is_mobile 必须为真
        let expected = matches!(platform_identifier(), "android" | "ios");
        assert_eq!(is_mobile_platform(), expected);
    }

    #[test]
    fn desktop_capabilities_are_all_available() {
        // 桌面端应当拥有全部桌面能力。
        //
        // 这里断言的是**具体平台的期望值**，而不是「等于取反后的 is_mobile」——
        // 后者与构造逻辑同义，恒真，测不出任何东西。
        let info = current_platform_info();
        if info.is_mobile {
            // 移动端由 VPN 接管全部流量，没有系统代理、没有提权、没有托盘
            assert!(!info.supports_system_proxy, "移动端不应有系统代理");
            assert!(!info.supports_privilege_escalation, "移动端不应提权");
            assert!(!info.supports_tray, "移动端不应有托盘");
            assert!(!info.supports_window_controls, "移动端不应有窗口按钮");
            assert!(!info.supports_kernel_management, "移动端不应能下载内核");
            assert!(
                info.supports_update_check,
                "移动端也要能检查更新（Android 下载 APK 后交给系统安装器）"
            );
        } else {
            assert!(info.supports_system_proxy, "桌面端应有系统代理");
            assert!(info.supports_privilege_escalation, "桌面端应支持提权");
            assert!(info.supports_tray, "桌面端应有托盘");
            assert!(info.supports_window_controls, "桌面端应有窗口按钮");
            assert!(info.supports_kernel_management, "桌面端应能下载内核");
            assert!(info.supports_update_check, "桌面端应能检查更新");
        }
    }

    #[test]
    fn in_app_update_supports_windows_macos_and_android() {
        // Windows 拉起安装器、Android 交系统安装器、macOS 挂载 DMG 由用户拖拽；
        // 「能否检查更新」所有平台都有（见上一个用例）。
        let info = current_platform_info();
        assert_eq!(
            info.supports_in_app_update,
            matches!(info.platform.as_str(), "windows" | "android" | "macos"),
            "Windows / Android / macOS 支持应用内下载安装"
        );
        if info.platform != "windows" && info.platform != "macos" && !info.is_mobile {
            assert!(info.supports_update_check, "其他桌面端仍应能检查更新");
        }
    }

    #[test]
    fn wifi_proxy_switch_is_windows_only() {
        let info = current_platform_info();
        assert_eq!(
            info.supports_wifi_proxy_switch,
            info.platform == "windows",
            "仅 Windows 支持按 Wi-Fi 自动切换代理"
        );
    }

    #[test]
    fn platform_identifier_is_known() {
        // 平台标识必须落在已知集合里——未知平台会让前端的能力开关全关，
        // 表现为「功能凭空消失」，很难排查。
        let platform = platform_identifier();
        assert!(
            ["windows", "macos", "linux", "android", "ios"].contains(&platform),
            "未知的平台标识：{}",
            platform
        );
    }
}

/// 详细平台信息（给设置页展示用）。
///
/// 纯信息查询，两端都可用——因此放在共享层而不是桌面层。
#[derive(Debug, Clone, serde::Serialize)]
pub struct PlatformDetailedInfo {
    /// 操作系统：windows / linux / macos / android / ios
    pub os: String,
    /// 架构：amd64 / arm64 / 386 / armv7
    pub arch: String,
    /// 显示名称：Windows x64、macOS Apple Silicon 等
    pub display_name: String,
}

impl PlatformDetailedInfo {
    /// 取当前平台的详细信息。
    pub fn current() -> Self {
        let os = std::env::consts::OS.to_string();
        let arch = system_arch().to_string();

        // 生成友好的显示名称
        let display_name = match (os.as_str(), arch.as_str()) {
            ("windows", "amd64") => "Windows x64".to_string(),
            ("windows", "386") => "Windows x86".to_string(),
            ("windows", "arm64") => "Windows ARM64".to_string(),
            ("linux", "amd64") => "Linux x64".to_string(),
            ("linux", "386") => "Linux x86".to_string(),
            ("linux", "arm64") => "Linux ARM64".to_string(),
            ("linux", "armv7") => "Linux ARM".to_string(),
            ("macos", "amd64") => "macOS Intel".to_string(),
            ("macos", "arm64") => "macOS Apple Silicon".to_string(),
            ("android", "arm64") => "Android ARM64".to_string(),
            ("android", "x86_64") => "Android x86_64".to_string(),
            ("ios", "arm64") => "iOS ARM64".to_string(),
            _ => format!("{} ({})", os, arch),
        };

        Self {
            os,
            arch,
            display_name,
        }
    }
}

/// 取当前平台的详细信息（操作系统 / 架构 / 显示名）。
#[tauri::command]
pub fn get_detailed_platform_info() -> Result<PlatformDetailedInfo, String> {
    Ok(PlatformDetailedInfo::current())
}
