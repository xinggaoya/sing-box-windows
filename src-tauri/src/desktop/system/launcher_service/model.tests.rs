use super::*;

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn parse_special_mode_returns_none_for_normal_launch() {
    assert_eq!(parse_special_mode(&args(&["app.exe"])).unwrap(), None);
    assert_eq!(
        parse_special_mode(&args(&["app.exe", "--autostart"])).unwrap(),
        None
    );
}

#[test]
fn parse_special_mode_detects_service() {
    assert_eq!(
        parse_special_mode(&args(&["svc.exe", ARG_SERVICE])).unwrap(),
        Some(SpecialMode::Service)
    );
}

#[test]
fn parse_special_mode_detects_install() {
    let parsed = parse_special_mode(&args(&[
        "app.exe",
        ARG_INSTALL,
        "--sid",
        "S-1-5-21-1001",
        "--exe",
        r"C:\Apps\sing-box-windows.exe",
        "--prefs",
        r"C:\Data\startup_preferences.json",
    ]))
    .unwrap();

    assert_eq!(
        parsed,
        Some(SpecialMode::Install {
            sid: "S-1-5-21-1001".to_string(),
            exe: r"C:\Apps\sing-box-windows.exe".to_string(),
            prefs: r"C:\Data\startup_preferences.json".to_string(),
        })
    );
}

#[test]
fn parse_special_mode_rejects_missing_install_args() {
    assert!(parse_special_mode(&args(&["app.exe", ARG_INSTALL, "--sid", "S-1-5-21"])).is_err());
}

#[test]
fn parse_special_mode_detects_uninstall_with_optional_flag() {
    assert_eq!(
        parse_special_mode(&args(&["app.exe", ARG_UNINSTALL, "--sid", "current"])).unwrap(),
        Some(SpecialMode::Uninstall {
            sid: "current".to_string(),
            if_registered: false,
        })
    );
    assert_eq!(
        parse_special_mode(&args(&[
            "app.exe",
            ARG_UNINSTALL,
            "--sid",
            "current",
            "--if-registered"
        ]))
        .unwrap(),
        Some(SpecialMode::Uninstall {
            sid: "current".to_string(),
            if_registered: true,
        })
    );
}

#[test]
fn build_gui_command_line_quotes_path() {
    assert_eq!(
        build_gui_command_line(r"C:\Program Files\sing-box-windows\app.exe"),
        r#""C:\Program Files\sing-box-windows\app.exe" --autostart --launched-by-service"#
    );
    assert_eq!(
        build_gui_command_line(r#""C:\App\app.exe""#),
        r#""C:\App\app.exe" --autostart --launched-by-service"#
    );
}

#[test]
fn paths_equal_ignore_case_handles_verbatim_prefix() {
    assert!(paths_equal_ignore_case(
        r"\\?\C:\Users\Demo\App.exe",
        r"c:\users\demo\app.exe"
    ));
    assert!(!paths_equal_ignore_case(
        r"C:\Users\Demo\App.exe",
        r"C:\Program Files\App.exe"
    ));
}

#[test]
fn decide_launch_covers_all_branches() {
    let disabled = StartupPreferences {
        auto_start_app: false,
        tun_enabled: true,
        ..Default::default()
    };
    let normal = StartupPreferences {
        auto_start_app: true,
        tun_enabled: false,
        ..Default::default()
    };
    let tun = StartupPreferences {
        auto_start_app: true,
        tun_enabled: true,
        ..Default::default()
    };

    assert_eq!(
        decide_launch(false, Some(&tun), true, false),
        LaunchDecision::Skip("not-registered")
    );
    assert_eq!(
        decide_launch(true, Some(&disabled), true, false),
        LaunchDecision::Skip("auto-start-disabled")
    );
    assert_eq!(
        decide_launch(true, Some(&tun), false, false),
        LaunchDecision::Skip("exe-missing")
    );
    assert_eq!(
        decide_launch(true, Some(&tun), true, true),
        LaunchDecision::Skip("already-running")
    );
    assert_eq!(
        decide_launch(true, None, true, false),
        LaunchDecision::Launch { elevated: false }
    );
    assert_eq!(
        decide_launch(true, Some(&normal), true, false),
        LaunchDecision::Launch { elevated: false }
    );
    assert_eq!(
        decide_launch(true, Some(&tun), true, false),
        LaunchDecision::Launch { elevated: true }
    );
}

#[test]
fn should_prune_only_when_exe_missing_before_and_after_grace() {
    assert!(should_prune(false, false));
    assert!(!should_prune(false, true));
    assert!(!should_prune(true, false));
    assert!(!should_prune(true, true));
}

#[test]
fn compute_status_computes_registration_match_and_upgrade() {
    let status = compute_status(
        true,
        true,
        true,
        true,
        Some(r"C:\App\sing-box-windows.exe"),
        Some(r"\\?\c:\app\sing-box-windows.exe"),
        Some("2.6.2"),
        "2.6.3",
        Some("abc123"),
        Some("ABC123"),
    );
    assert!(status.supported);
    assert!(status.service_installed);
    assert!(status.service_running);
    assert!(status.registered_for_current_user);
    assert!(status.exe_path_matches);
    assert_eq!(status.installed_version.as_deref(), Some("2.6.2"));
    assert!(status.needs_upgrade);

    let same_version_and_hash = compute_status(
        true,
        true,
        false,
        true,
        Some(r"C:\Old\app.exe"),
        Some(r"C:\New\app.exe"),
        Some("2.6.3"),
        "2.6.3",
        Some("deadbeef"),
        Some("DEADBEEF"),
    );
    assert!(!same_version_and_hash.exe_path_matches);
    assert!(!same_version_and_hash.needs_upgrade);

    let missing_service_exe = compute_status(
        true,
        true,
        false,
        false,
        Some(r"C:\App\app.exe"),
        Some(r"C:\App\app.exe"),
        Some("2.6.3"),
        "2.6.3",
        Some("deadbeef"),
        Some("DEADBEEF"),
    );
    assert!(missing_service_exe.needs_upgrade);

    let same_version_diff_hash = compute_status(
        true,
        true,
        true,
        true,
        Some(r"C:\App\app.exe"),
        Some(r"C:\App\app.exe"),
        Some("2.6.3"),
        "2.6.3",
        Some("aaaa"),
        Some("bbbb"),
    );
    assert!(same_version_diff_hash.needs_upgrade);

    let missing_hash = compute_status(
        true,
        true,
        true,
        true,
        Some(r"C:\App\app.exe"),
        Some(r"C:\App\app.exe"),
        Some("2.6.3"),
        "2.6.3",
        None,
        Some("bbbb"),
    );
    assert!(missing_hash.needs_upgrade);

    let unsupported = compute_status(
        false,
        true,
        true,
        true,
        Some("a"),
        Some("a"),
        Some("1"),
        "1",
        Some("a"),
        Some("a"),
    );
    assert_eq!(unsupported, LauncherServiceStatus::unsupported());
}

#[test]
fn next_retry_delay_covers_all_outcomes_and_exhaustion() {
    assert_eq!(next_retry_delay(&LaunchOutcome::Skipped, 0), None);
    assert_eq!(next_retry_delay(&LaunchOutcome::Running, 0), None);
    assert_eq!(next_retry_delay(&LaunchOutcome::ExitedEarly(0), 0), None);

    assert_eq!(next_retry_delay(&LaunchOutcome::Failed, 0), Some(10));
    assert_eq!(next_retry_delay(&LaunchOutcome::Failed, 1), Some(20));
    assert_eq!(next_retry_delay(&LaunchOutcome::Failed, 2), Some(30));
    assert_eq!(next_retry_delay(&LaunchOutcome::Failed, 3), None);

    assert_eq!(
        next_retry_delay(&LaunchOutcome::ExitedEarly(101), 0),
        Some(10)
    );
    assert_eq!(
        next_retry_delay(&LaunchOutcome::ExitedEarly(2), 1),
        Some(20)
    );
    assert_eq!(
        next_retry_delay(&LaunchOutcome::ExitedEarly(1), 2),
        Some(30)
    );
    assert_eq!(next_retry_delay(&LaunchOutcome::ExitedEarly(1), 3), None);
}
