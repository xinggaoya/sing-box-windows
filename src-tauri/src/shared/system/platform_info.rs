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
    /// 是否能**下载并安装**更新包（当前仅桌面 Windows 有安装器）
    ///
    /// 注意与 [supports_update_check] 区分：检查更新、拉取 Release Notes、
    /// 打开发布页在所有桌面平台都可用，只有「下载安装」是 Windows 独有。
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
}

/// 取当前平台的完整信息与能力开关。
pub fn current_platform_info() -> PlatformInfo {
    let platform = platform_identifier().to_string();
    let is_mobile = is_mobile_platform();
    PlatformInfo {
        arch: system_arch().to_string(),
        supports_in_app_update: platform == "windows",
        supports_update_check: !is_mobile,
        supports_system_proxy: !is_mobile,
        supports_privilege_escalation: !is_mobile,
        supports_tray: !is_mobile,
        supports_window_controls: !is_mobile,
        supports_kernel_management: !is_mobile,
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
    fn capabilities_are_consistent() {
        let info = current_platform_info();
        // 移动端一律不支持：系统代理 / 提权 / 托盘 / 窗口按钮
        assert_eq!(info.supports_system_proxy, !info.is_mobile);
        assert_eq!(info.supports_privilege_escalation, !info.is_mobile);
        assert_eq!(info.supports_tray, !info.is_mobile);
        assert_eq!(info.supports_window_controls, !info.is_mobile);
        assert_eq!(info.supports_kernel_management, !info.is_mobile);
        // 应用内更新当前只有 Windows 支持
        assert_eq!(info.supports_in_app_update, info.platform == "windows");
        assert_eq!(info.supports_update_check, !info.is_mobile);
    }
}
