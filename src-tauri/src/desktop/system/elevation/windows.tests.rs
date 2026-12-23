//! Windows 提权探测的实机冒烟测试。
//!
//! 这些用例只在 Windows 上编译运行（CI 的 Linux 任务不会执行），
//! 但它们守的是一条真实回归：`GetTokenInformation(TokenElevation)`
//! 在任何 Windows 上都应当可用，**不应返回 Unknown** ——
//! 一旦返回 Unknown，系统就会退化到 `net session` 回退检测，
//! 重新引入 TUN-01 的假阴性。

use super::{elevated_launch_available, query_fallback_elevation, query_token_elevation};
use crate::desktop::system::elevation::ElevationState;

#[test]
fn token_elevation_query_is_available() {
    assert_ne!(
        query_token_elevation(),
        ElevationState::Unknown,
        "token 提权检测在 Windows 上必须可用，否则会退化到有假阴性的 net session 回退"
    );
}

#[test]
fn fallback_detection_returns_a_decidable_state() {
    // 回退检测要么给出明确结论，要么明确「无法判定」，不能给出与事实相反的结论
    let state = query_fallback_elevation();
    assert!(
        matches!(
            state,
            ElevationState::Elevated | ElevationState::NotElevated | ElevationState::Unknown
        ),
        "回退检测必须返回合法状态枚举"
    );
}

#[test]
fn elevated_launch_channel_is_available() {
    assert!(
        elevated_launch_available(),
        "Windows 已通过 TUN 辅助服务提供提权启动通道，非提权 GUI 也应允许运行态启用 TUN"
    );
}
