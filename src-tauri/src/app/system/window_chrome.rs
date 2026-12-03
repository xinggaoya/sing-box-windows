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

/// 窗口原生化的单个步骤（**顺序敏感**）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeStep {
    /// 打开系统窗口装饰（macOS：Borderless → Titled，恢复红绿灯与原生圆角/阴影）
    EnableNativeDecorations,
    /// 应用 Overlay 标题栏（内容延伸到标题栏下，红绿灯浮在内容上）
    ApplyOverlayTitleBar,
    /// 隐藏标题栏文字（只隐藏文字，红绿灯保留）
    HideWindowTitle,
}

/// 平台 → 需要执行的原生化步骤。
///
/// macOS 三步且**顺序不可颠倒**：`set_decorations(true)` 会把窗口的 style mask
/// 重置为 `Titled` 系并丢掉 `FullSizeContentView`，因此必须先开装饰、再设
/// Overlay、最后隐藏标题文字。
///
/// 其余平台返回空列表 —— Windows / Linux 维持现状（实测已是系统原生 frame +
/// 内容延伸到标题栏）。
pub fn chrome_steps(target_os: &str) -> Vec<ChromeStep> {
    match target_os {
        "macos" => vec![
            ChromeStep::EnableNativeDecorations,
            ChromeStep::ApplyOverlayTitleBar,
            ChromeStep::HideWindowTitle,
        ],
        _ => Vec::new(),
    }
}

/// 对当前平台的窗口执行原生化，返回实际达成的窗口控制模式。
///
/// 执行的就是 `chrome_steps()` 里那张被单测钉住的步骤表 —— 步骤表与运行时
/// 行为是同一份事实，不会出现「测试通过但实际顺序不同」。
pub fn apply_platform_window_chrome(
    window: &tauri::WebviewWindow,
) -> Result<WindowControlMode, String> {
    let steps = chrome_steps(std::env::consts::OS);
    if steps.is_empty() {
        return Ok(WindowControlMode::Custom);
    }

    for step in steps {
        match step {
            ChromeStep::EnableNativeDecorations => {
                if let Err(e) = window.set_decorations(true) {
                    return Err(format!("启用原生标题栏失败: {e}"));
                }
            }
            ChromeStep::ApplyOverlayTitleBar => {
                if let Err(e) = window.set_title_bar_style(tauri::TitleBarStyle::Overlay) {
                    // 回滚成无边框：否则会出现「红绿灯 + 自绘按钮」重复
                    let _ = window.set_decorations(false);
                    return Err(format!("设置 Overlay 标题栏失败: {e}"));
                }
            }
            ChromeStep::HideWindowTitle => {
                // 运行时没有 hidden_title API（只有创建期语义），用空标题等价替代：
                // 只隐藏标题文字，红绿灯与原生圆角/阴影不受影响。
                if let Err(e) = window.set_title("") {
                    tracing::warn!("隐藏窗口标题失败（不影响红绿灯）: {e}");
                }
            }
        }
    }

    Ok(WindowControlMode::Native)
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
