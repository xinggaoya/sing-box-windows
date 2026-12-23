//! 窗口原生外观适配
//!
//! 三平台的窗口装饰并不相同，改动前必须先弄清现状（实测结论见
//! `docs/window-chrome-design.md`）：
//!
//! - **macOS**：构建期配置为**系统原生 Overlay 标题栏**（`tauri.macos.conf.json`
//!   里 `decorations: true` + `titleBarStyle: "Overlay"` + `hiddenTitle: true`），
//!   内容延伸到标题栏下，左上角是系统红绿灯，并保留原生圆角与投影。
//! - **Windows**：维持无边框自绘顶栏。实测 Windows 侧 tao 即使无边框也
//!   保留 `WS_CAPTION`，Win11 因此自动给出原生圆角与 DWM 阴影。
//! - **Linux**：无边框自绘顶栏，构建期配置为**透明窗口**（`tauri.linux.conf.json`
//!   里 `transparent: true`），窗口底色与圆角由页面 CSS 用 `clip-path` 画出
//!   （见 `src/assets/main.css`），不再依赖 Wayland 合成器 / X11 WM 的差异。
//!
//! ⚠️ **不要在运行时用 `set_decorations(true)` 切换 macOS 窗口样式**：tao 的
//! `set_style_mask_async` 走 GCD 主队列**延迟生效**，而随后的
//! `set_title_bar_style(Overlay)` 会读取**当时**的 style mask 并立即写回，
//! 两步之间存在竞态 —— 最终 mask 会丢掉 `FullSizeContentView`，
//! 窗口退化成普通标题栏（内容不再延伸到标题栏下）。
//! 正确做法是**建窗时一次成型**（`tauri.macos.conf.json`）。
//!
//! ⚠️ **窗口装饰不能被窗口状态插件持久化 / 恢复**：`tauri-plugin-window-state`
//! 默认连 `decorated` 一起保存与还原。旧版本（macOS 还是无边框时）留下的
//! `.window-state.json` 里 `decorated: false` 会在启动时触发
//! `set_decorations(false)`，把建窗期配好的原生 Overlay 标题栏重置回无边框
//! —— 红绿灯、原生圆角与阴影全部消失。故注册该插件时必须用
//! [`persisted_window_state_flags`] 排除 `StateFlags::DECORATIONS`。

/// 窗口控制按钮（最小化 / 最大化 / 关闭）由谁提供。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowControlMode {
    /// 系统原生窗口按钮（macOS 红绿灯）
    Native,
    /// 前端自绘窗口按钮（Windows / Linux）
    Custom,
}

/// 窗口是否带系统标题栏 → 窗口控制模式。
///
/// 判定依据是窗口**实际**的装饰状态，而不是「当前平台是不是 macOS」——
/// 万一平台专属配置缺失（窗口建成无边框），必须回退成自绘按钮，
/// 否则用户既没有红绿灯、也没有关闭入口。
pub fn window_control_mode_for(has_system_titlebar: bool) -> WindowControlMode {
    if has_system_titlebar {
        WindowControlMode::Native
    } else {
        WindowControlMode::Custom
    }
}

/// 窗口控制模式 → 前端协议字符串。
///
/// 这两个字符串是前后端之间的契约，改动会让前端判断失效。
pub fn window_control_mode_label(mode: WindowControlMode) -> &'static str {
    match mode {
        WindowControlMode::Native => "native",
        WindowControlMode::Custom => "custom",
    }
}

/// 探测窗口实际的窗口控制模式。
///
/// `is_decorated()` 反映的是窗口的装饰标志（macOS 上即建窗时的
/// `decorations`），因此 macOS 的原生标题栏由构建期配置决定；
/// Windows / Linux 是无边框窗口 → 一律 `Custom`。
pub fn detect_window_control_mode(window: &tauri::WebviewWindow) -> WindowControlMode {
    window_control_mode_for(window.is_decorated().unwrap_or(false))
}

/// `tauri-plugin-window-state` 允许持久化 / 恢复的标志。
///
/// 必须排除 `StateFlags::DECORATIONS`：窗口装饰由各平台构建期配置决定
/// （macOS 原生 Overlay、Windows/Linux 无边框），不是可持久化的窗口状态。
/// 旧版本保存的 `decorated: false` 一旦被还原，`set_decorations(false)`
/// 会把 macOS 的原生标题栏重置回无边框，红绿灯与原生圆角/阴影全部丢失。
pub fn persisted_window_state_flags() -> tauri_plugin_window_state::StateFlags {
    use tauri_plugin_window_state::StateFlags;
    StateFlags::all() & !StateFlags::DECORATIONS
}

/// 窗口原生化的实际结果，供 Tauri command 读取。
#[derive(Debug, Clone, Copy)]
pub struct WindowChromeState {
    pub mode: WindowControlMode,
}

/// 告诉前端窗口按钮由系统提供还是需要自绘。
///
/// 状态未注册时 Tauri 会返回错误而不是给出错误结论；前端据此回退为
/// 「自绘窗口按钮」（自绘按钮一定可用），绝不能让窗口既没有红绿灯、
/// 也没有关闭按钮。
#[tauri::command]
pub fn get_window_control_mode(state: tauri::State<'_, WindowChromeState>) -> String {
    window_control_mode_label(state.mode).to_string()
}

#[cfg(test)]
#[path = "window_chrome.tests.rs"]
mod tests;
