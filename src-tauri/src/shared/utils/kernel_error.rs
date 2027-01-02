//! 内核启动 / 停止错误的文案归因（纯字符串分类，桌面与移动端共用）。

/// 判断一段内核启动 / 停止错误详情是否属于「权限不足」。
///
/// TUN-05：权限类失败此前一律归类为 `KERNEL_START_FAILED` /
/// `KERNEL_PROCESS_EXITED_EARLY`，用户看不到「需要管理员权限」的提示，
/// 只知道「内核启动失败」，无从下手。
///
/// 覆盖三类来源：
/// - 操作系统层拒绝访问（`Access is denied` / `拒绝访问` / `0x80070005`）；
/// - 显式权限要求（`requires elevation` / `administrator privileges are required`）；
/// - 本项目自身的权限错误文案（`权限错误: ...`）。
pub fn is_permission_failure_detail(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();

    const OS_DENIAL_MARKERS: &[&str] = &[
        "access is denied",
        "permission denied",
        "operation not permitted",
        "0x80070005",
        "拒绝访问",
        "权限不足",
    ];

    const PRIVILEGE_REQUIREMENT_MARKERS: &[&str] = &[
        "requires elevation",
        "requires administrator",
        "administrator privileges",
        "must be run as administrator",
        "需要管理员权限",
    ];

    const PROJECT_MARKERS: &[&str] = &["权限错误"];

    OS_DENIAL_MARKERS
        .iter()
        .chain(PRIVILEGE_REQUIREMENT_MARKERS.iter())
        .chain(PROJECT_MARKERS.iter())
        .any(|marker| lower.contains(marker))
}

/// 按错误详情归类运行时启动失败的错误码。
pub fn classify_runtime_start_failure(detail: &str) -> &'static str {
    // TUN-05：权限类失败单独归类，前端才能提示「需要管理员权限」
    if is_permission_failure_detail(detail) {
        return "KERNEL_PERMISSION_DENIED";
    }
    if detail.contains("内核文件不存在") {
        "KERNEL_BINARY_MISSING"
    } else if detail.contains("配置文件不存在") {
        "KERNEL_CONFIG_MISSING"
    } else if detail.contains("配置")
        || detail.contains("legacy DNS servers")
        || detail.contains("domain strategy")
    {
        "KERNEL_CONFIG_INVALID"
    } else {
        "KERNEL_START_FAILED"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_markers_and_non_permission_details() {
        assert!(is_permission_failure_detail("终止进程失败: 拒绝访问。\r\n"));
        assert!(is_permission_failure_detail("Access is denied."));
        assert!(is_permission_failure_detail("需要管理员权限"));
        assert!(is_permission_failure_detail("failed: 0x80070005"));
        assert!(!is_permission_failure_detail("配置文件不存在"));
        assert!(!is_permission_failure_detail("API status 500"));
    }

    #[test]
    fn classify_runtime_failures() {
        assert_eq!(
            classify_runtime_start_failure("Access is denied."),
            "KERNEL_PERMISSION_DENIED"
        );
        assert_eq!(
            classify_runtime_start_failure("配置文件不存在: x"),
            "KERNEL_CONFIG_MISSING"
        );
        assert_eq!(
            classify_runtime_start_failure("配置校验失败"),
            "KERNEL_CONFIG_INVALID"
        );
        assert_eq!(
            classify_runtime_start_failure("unknown"),
            "KERNEL_START_FAILED"
        );
    }
}
