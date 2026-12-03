use super::*;

#[test]
fn macos_uses_native_window_controls() {
    assert_eq!(window_control_mode("macos"), WindowControlMode::Native);
}

#[test]
fn non_macos_uses_custom_window_controls() {
    for os in ["windows", "linux", "unknown", ""] {
        assert_eq!(window_control_mode(os), WindowControlMode::Custom, "os={os}");
    }
}

#[test]
fn mode_label_is_stable_protocol() {
    assert_eq!(window_control_mode_label(WindowControlMode::Native), "native");
    assert_eq!(window_control_mode_label(WindowControlMode::Custom), "custom");
}
