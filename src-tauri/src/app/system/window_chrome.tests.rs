use super::*;

#[test]
fn decorated_window_uses_native_window_controls() {
    assert_eq!(window_control_mode_for(true), WindowControlMode::Native);
}

#[test]
fn undecorated_window_falls_back_to_custom_controls() {
    assert_eq!(window_control_mode_for(false), WindowControlMode::Custom);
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
