use super::*;

#[test]
fn probe_script_targets_the_requested_process() {
    let script = build_powershell_process_probe_script("sing-box");
    assert!(script.contains("'sing-box'"));
    assert!(script.contains(POWERSHELL_FOUND_MARKER));
}

#[test]
fn probe_script_escapes_single_quotes() {
    // 进程名里出现单引号时必须转义，否则会破坏 PowerShell 脚本结构
    let script = build_powershell_process_probe_script("we'ird");
    assert!(script.contains("'we''ird'"));
}

#[test]
fn marker_output_is_detected() {
    assert!(output_contains_found_marker(POWERSHELL_FOUND_MARKER));
    assert!(output_contains_found_marker(&format!(
        "some noise\n{POWERSHELL_FOUND_MARKER}\n"
    )));
}

#[test]
fn profile_noise_alone_is_not_a_hit() {
    // issue #64 的实际场景：PowerShell profile 打印横幅，但目标进程并不存在
    let profile_noise = "oh-my-posh banner line\nWindows PowerShell\n";
    assert!(!output_contains_found_marker(profile_noise));
    assert!(!output_contains_found_marker(""));
}

#[test]
fn marker_must_be_a_whole_line() {
    // profile 脚本恰好打印了含标记的句子时不应误判
    assert!(!output_contains_found_marker(&format!(
        "some text {POWERSHELL_FOUND_MARKER} tail"
    )));
}

#[test]
fn marker_line_with_bom_is_still_detected() {
    // PowerShell 可能输出 UTF-8 BOM
    assert!(output_contains_found_marker(&format!(
        "\u{feff}{POWERSHELL_FOUND_MARKER}\r\n"
    )));
}

#[test]
fn test_create_hidden_command() {
    let cmd = create_hidden_command("echo");
    #[cfg(target_os = "windows")]
    {
        // 在Windows平台上，验证命令可以被创建
        assert_eq!(cmd.get_program(), "echo");
    }
    #[cfg(not(target_os = "windows"))]
    {
        // 在非Windows平台上，只是验证命令可以被创建
        assert_eq!(cmd.get_program(), "echo");
    }
}

#[test]
fn test_create_hidden_async_command() {
    let _cmd = create_hidden_async_command("echo");
    // 只是验证命令可以被创建，不检查内部属性
    // tokio::process::Command 没有提供 get_program 方法
}

#[cfg(target_os = "windows")]
#[test]
fn test_windows_commands() {
    // 显式指向本模块内的 `windows` 辅助模块，避免与同名外部 crate 冲突
    use super::windows::*;

    let _tasklist = create_tasklist_command();
    let _taskkill = create_taskkill_command();
    let _wmic = create_wmic_command();
}
