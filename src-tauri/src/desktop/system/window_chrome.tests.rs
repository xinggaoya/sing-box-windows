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
fn window_state_never_persists_decorations() {
    use tauri_plugin_window_state::StateFlags;

    let flags = persisted_window_state_flags();
    assert!(
        !flags.contains(StateFlags::DECORATIONS),
        "window-state 插件不得恢复 decorations：旧缓存会覆盖 macOS 建窗期的原生 Overlay 标题栏"
    );
    // 只剥离装饰所有权，其余窗口状态仍照常保存 / 恢复
    assert!(flags.contains(StateFlags::SIZE));
    assert!(flags.contains(StateFlags::POSITION));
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
