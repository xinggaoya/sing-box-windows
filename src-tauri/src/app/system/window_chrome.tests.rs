use super::*;

#[test]
fn macos_uses_native_window_controls() {
    assert_eq!(window_control_mode("macos"), WindowControlMode::Native);
}

#[test]
fn non_macos_uses_custom_window_controls() {
    for os in ["windows", "linux", "unknown", ""] {
        assert_eq!(
            window_control_mode(os),
            WindowControlMode::Custom,
            "os={os}"
        );
    }
}

#[test]
fn mode_label_is_stable_protocol() {
    assert_eq!(
        window_control_mode_label(WindowControlMode::Native),
        "native"
    );
    assert_eq!(
        window_control_mode_label(WindowControlMode::Custom),
        "custom"
    );
}

#[test]
fn macos_steps_keep_required_order() {
    assert_eq!(
        chrome_steps("macos"),
        vec![
            ChromeStep::EnableNativeDecorations,
            ChromeStep::ApplyOverlayTitleBar,
            ChromeStep::HideWindowTitle,
        ]
    );
}

#[test]
fn windows_and_linux_keep_current_behavior() {
    assert!(chrome_steps("windows").is_empty());
    assert!(chrome_steps("linux").is_empty());
}
