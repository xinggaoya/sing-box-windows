//! 窗口原生外观适配
//!
//! 目标：macOS 使用系统原生 Overlay 标题栏（内容延伸到标题栏 + 红绿灯 +
//! 原生圆角/阴影/缩放动画）；Windows 与 Linux 维持现状 —— 实测二者本就是
//! 「系统原生 frame + 内容延伸到标题栏」（tao 在无边框模式下仍保留
//! `WS_CAPTION`，Win11 因此自动给出原生圆角与 DWM 阴影）。
//!
//! 详见 `docs/window-chrome-design.md`。

/// 窗口控制按钮（最小化 / 最大化 / 关闭）由谁提供。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowControlMode {
    /// 系统原生窗口按钮（macOS 红绿灯）
    Native,
    /// 前端自绘窗口按钮（Windows / Linux）
    Custom,
}

/// 平台 → 窗口控制模式。
///
/// 只有 macOS 有系统原生窗口按钮（红绿灯）；其余平台沿用前端自绘按钮。
/// 未知平台一律按 `Custom` 处理 —— 宁可多画三个自绘按钮，也不能让用户
/// 既没有红绿灯也没有关闭入口。
pub fn window_control_mode(target_os: &str) -> WindowControlMode {
    if target_os == "macos" {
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
