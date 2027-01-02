use super::*;
#[path = "../support/drive_gui.rs"]
mod drive;
use drive::{drive_gui, drive_mixed_gui};
#[path = "agent_key_ui.rs"]
mod agent_key_ui;
#[path = "diagnostic_insert.rs"]
mod diagnostic_insert;
#[path = "docker_unavailable.rs"]
mod docker_unavailable;
#[path = "mixed_drop_ui.rs"]
mod mixed_drop_ui;
#[path = "openrouter_ui.rs"]
mod openrouter_ui;
#[path = "recording_ui.rs"]
mod recording_ui;
#[path = "replay_controls.rs"]
mod replay_controls;
#[path = "select_all.rs"]
mod select_all;
#[path = "../support/native_gui.rs"]
mod shared;
#[path = "shared_compose.rs"]
mod shared_compose;
#[path = "sort_ui.rs"]
mod sort_ui;
#[path = "upload_folder_ui.rs"]
mod upload_folder_ui;
#[path = "windows_release_ui.rs"]
mod windows_release_ui;
use shared::run_gui;
#[path = "properties_ui.rs"]
mod properties_ui;

#[test]
#[ignore = "opens, compares, and applies a policy to saved SSH group Health reports offline"]
fn native_saved_group_health_reports_compare_offline() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("ssh-group-health-offline-ui.ps1", state.path());
}

#[test]
#[ignore = "opens and reranks a saved Docker usage snapshot without an SSH connection"]
fn native_saved_docker_usage_opens_offline() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("docker-usage-offline-ui.ps1", state.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks missing-tool guidance and retry on a live SSH connection"]
async fn native_diagnostic_tool_help_is_bound_to_the_reviewed_ssh_pane() {
    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("ssh-diagnostic-tools-ui.ps1", &ssh, state.path());
    for marker in ["profile-captured", "pcap-started", "syscall-started"] {
        assert!(!remote.path().join(marker).exists(), "unexpected {marker}");
    }
    assert_eq!(transports.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "round-trips syscall settings and reports, then repeats a stopped native SSH trace"]
async fn native_syscall_capture_reviews_stops_and_opens_the_verified_trace() {
    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, transports.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let started = remote.path().join("syscall-started");
    fs::write(
        state.path().join("syscall-start-marker"),
        started.to_str().unwrap(),
    )
    .unwrap();
    capture_process_fixture(remote.path());
    drive_mixed_gui("syscall-capture-ui.ps1", &ssh, state.path());
    let request = fs::read_to_string(started).unwrap();
    assert!(request.starts_with("capture 30 1048576 64 'all' '/home/test' '/bin/sh'"));
    assert!(request.ends_with("'one argument' '$literal' '--flag'"));
    for name in ["stopped capture.strace", "Repeated capture.strace"] {
        assert_eq!(fs::read(state.path().join(name)).unwrap(), SYSCALL_FIXTURE);
    }
    assert!(remote.path().join("syscall-verified").is_file());
    assert_eq!(transports.load(Ordering::Relaxed), 1);
    server.abort();
}

#[test]
#[ignore = "opens combined and per-process strace files and reviews grouped calls offline"]
fn native_syscall_trace_viewer_groups_calls_and_keeps_original_records() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("syscall-trace-view-ui.ps1", state.path());
}

#[test]
#[ignore = "opens individual calls at p95 and returns to the scoped syscall summary"]
fn native_syscall_summary_opens_calls_at_p95() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("syscall-tail-ui.ps1", state.path());
}

#[test]
#[ignore = "opens saved command reference pages by platform across a real Windows restart"]
fn native_saved_command_reference_pages_keep_their_platform_after_restart() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("command-reference-saved-pages-ui.ps1", state.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens the exact source-platform manual beside a retained SSH command without writing to the shell"]
async fn native_history_opens_the_source_platform_command_manual() {
    run_palette_fixture(
        "command-history-reference-ui.ps1",
        b"",
        Some(concat!(
            "\x1b]133;A\x07$ \x1b]133;B\x07custom-report report-argument\r\n",
            "\x1b]133;C\x07report output\r\n\x1b]133;D;0\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07sudo -n /usr/bin/git log -5 --review-token sample-word\r\n",
            "\x1b]133;C\x07retained git output\r\n\x1b]133;D;0\x07history-reference-ready\r\n",
        )),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens platform manuals from a long selected SSH command and retains ordinary reference search"]
async fn native_selected_terminal_command_resolves_a_subcommand_offline() {
    let history = format!(
        concat!(
            "\x1b[H\x1b[2J\x1b[3J",
            "\x1b]133;C;cmdline_url=sudo%20-n%20/usr/bin/git%20log%20--note%3Dprivate\x07",
            "earlier manual output\r\n{}\x1b]133;D;1\x07",
            "\x1b]133;C;cmdline_url=fleet-report%20--private\x07",
            "latest manual output\x1b]133;D;0\x07\r\n",
            "sudo -n /usr/bin/git log -5 --note={}/end\r\nfleet outage\r\nselection-reference-ready\r\n",
        ),
        "older rows\r\n".repeat(80),
        "r".repeat(108)
    );
    run_palette_fixture("selected-command-reference-ui.ps1", b"", Some(&history)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens an SSH manual from a PowerShell window-history search and restores its filtered result"]
async fn native_window_history_opens_the_selected_capture_and_manual() {
    let repeated = format!(
        "\x1b]133;B\x07test-log\r\n\x1b]133;C\x07trace-key first\r\n{}\r\nTRACE-KEY second\r\n\x1b]133;D;0\x07",
        "x".repeat(9000)
    );
    run_palette_fixture(
        "window-history-reference-ui.ps1",
        b"",
        Some(&(repeated + concat!(
            "\x1b]7;file://127.0.0.1/srv/Build%20Logs\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07git log -5\r\n",
            "\x1b]133;C\x07earlier output audit-token v\u{34f}isible literal=\\u{34f}\r\n\x1b]133;D;5\x07",
            "\x1b]7;file://foreign.invalid/srv/Build%20Logs/other\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07git show\r\n\x1b]133;C\x07foreign\r\n\x1b]133;D;0\x07",
            "\x1b]7;file:///srv/Build%20Logs/other\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07git status --branch\r\n\x1b]133;C\x07main\r\n\x1b]133;D;0\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07git status --short\r\n",
            "\x1b]133;C\x07latest output audit-token\r\n\x1b]133;D;2\x07",
            "\x1b]7;file://foreign.invalid/srv/Build%20Logs\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07git diff\r\n",
            "\x1b]133;C\x07successful output audit-token\r\n\x1b]133;D;0\x07",
            "\x1b]7;file:///srv/Build%20Logs/\x07",
            "\x1b]133;C;cmdline_url=build-demo\x07",
            "window-history-reference-ready\r\n",
        ))),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "follows offline See also links by platform and restores the previous manual search"]
async fn native_related_command_reference_preserves_platform_and_search() {
    run_palette_fixture(
        "related-command-reference-ui.ps1",
        b"",
        Some("related-reference-ready\r\n"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses the Windows Markdown picker to review and save a private command manual"]
async fn native_private_manual_import_edits_only_the_draft_until_save() {
    run_palette_fixture(
        "import-private-manual-ui.ps1",
        b"",
        Some("private-manual-ready\r\n"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "exports a private manual draft through the Windows Save dialog without updating the catalog"]
async fn native_private_manual_export_keeps_the_saved_manual_and_draft() {
    run_palette_fixture(
        "export-private-manual-ui.ps1",
        b"",
        Some("private-manual-export-ready\r\n"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews private manual removal, protects an external edit and shows its bundled fallback"]
async fn native_private_manual_removal_archives_and_restores_the_bundled_page() {
    run_palette_fixture(
        "remove-private-manual-ui.ps1",
        b"",
        Some("private-manual-removal-ready\r\n"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews older private manual archives and loads a selected draft without saving it"]
async fn native_private_manual_recovery_previews_and_restores_the_selected_archive() {
    run_palette_fixture(
        "recover-private-manual-ui.ps1",
        b"",
        Some("private-manual-recovery-ready\r\n"),
    )
    .await;
}

#[test]
#[ignore = "saves an offline manual example and recalls it in a real PowerShell pane"]
fn native_reference_examples_save_offline_and_require_explicit_shell_submit() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("command-reference-save-example-ui.ps1", state.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "switches between two isolated processes and checks opt-in drop-down minimization"]
async fn native_drop_down_auto_hide_only_minimizes_the_opted_in_terminal() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("drop-down-auto-hide-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "launches a named SSH drop-down with a global key and an independent PowerShell window"]
async fn native_drop_down_launch_keeps_the_height_and_the_normal_profile_placement() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("launch-drop-down-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "toggles drop-down, fullscreen and maximized layouts with live SSH and PowerShell"]
async fn native_drop_down_preserves_shells_and_restores_the_original_window() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("drop-down-window-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks that launch names and global keys stay on the initial SSH window"]
async fn native_launch_window_identity_and_shortcut_stay_with_the_original_session() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("launch-summon-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "sets, fires and clears a window shortcut with a live SSH session"]
async fn native_summon_window_shortcut_keeps_the_live_shell() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("summon-window-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "saves Windows profile shortcuts without connecting and starts the selected SSH and local profiles"]
async fn native_profile_shortcuts_open_only_the_selected_shell() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("profile-shortcuts-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "saves project shortcuts from live PowerShell and SSH folders and reopens each in a fresh process"]
async fn native_folder_shortcuts_reopen_the_reported_shell_directories() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::create_dir(remote.path().join("split-inputs")).unwrap();
    let exec = remote.path().join("workspace-exec.bin");
    fs::write(&exec, []).unwrap();
    drive_mixed_gui("folder-shortcuts-ui.ps1", &ssh, state.path());
    let expected =
        w11term::workspace::SshStartup::new(&ssh, "/srv/Pilot's Work".into(), String::new())
            .unwrap()
            .exec_request();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected);
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "duplicates SSH and PowerShell profiles in reported folders and checks new logins"]
async fn native_folder_profile_copies_reopen_without_changing_the_original() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::create_dir(remote.path().join("split-inputs")).unwrap();
    let exec = remote.path().join("workspace-exec.bin");
    fs::write(&exec, []).unwrap();
    drive_mixed_gui("folder-profile-copy-ui.ps1", &ssh, state.path());
    let expected =
        w11term::workspace::SshStartup::new(&ssh, "/srv/Pilot's Work".into(), String::new())
            .unwrap()
            .exec_request();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected);
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "chooses a local project from SSH, cancels, then opens a Windows PowerShell tab in the selected folder"]
async fn native_powershell_folder_picker_keeps_the_existing_ssh_login() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("powershell-folder-picker-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[test]
#[ignore = "compares the read-only File Explorer setting with the offline CLI without installing a shell verb"]
fn native_explorer_menu_settings_match_the_offline_cli() {
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    drive_gui("explorer-menu-ui.ps1", state.path());
}

#[test]
#[ignore = "reviews a saved comparison from a standalone window without launching a shell"]
fn native_saved_comparison_analyzes_just_the_visible_context_without_a_shell() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("saved-comparison-analysis-ui.ps1", state.path());
}

#[test]
#[ignore = "starts each saved diagnostics viewer without opening the configured startup profile"]
fn native_saved_diagnostics_open_directly_without_terminal_panes() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("diagnostic-launch-ui.ps1", state.path());
}

#[test]
#[ignore = "opens saved triage search matches without starting a shell"]
fn native_triage_search_opens_original_report_lines() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("triage-location-ui.ps1", state.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews and repeats packet captures, verifies saved reports, and opens a local viewer"]
async fn native_packet_capture_saves_verified_bytes_and_opens_wireshark() {
    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let started = remote.path().join("pcap-started");
    fs::write(remote.path().join("pcap-wait-for-stop"), []).unwrap();
    fs::write(
        state.path().join("pcap-start-marker"),
        started.to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("packet-capture-ui.ps1", &ssh, state.path());
    let request = fs::read_to_string(started).unwrap();
    assert!(request.contains("capture 'lo' 192 3 15 1024 yes '/dev/shm' 'udp and dst port 4321'"));
    assert!(request.contains(" w11term-ring-v1 2 "));
    assert!(remote.path().join("pcap-stopped").is_file());
    assert!(remote.path().join("pcap-verified").is_file());
    let mut expected = packet_ring_segment(1);
    expected.extend_from_slice(&packet_ring_segment(0)[24..]);
    for name in ["reviewed capture.pcap", "reused settings.pcap"] {
        assert_eq!(fs::read(state.path().join(name)).unwrap(), expected);
    }
    assert_eq!(transports.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews and launches a Linux command for CPU profiling from the Windows viewer"]
async fn native_cpu_launch_reviews_literal_arguments_and_saves_the_stopped_profile() {
    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    fs::write(remote.path().join("profile-wait-for-stop"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let marker = remote.path().join("profile-launched");
    fs::write(state.path().join("launch-marker"), marker.to_str().unwrap()).unwrap();
    fs::write(
        state.path().join("launch-wire"),
        remote.path().join("profile-launch-wire").to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("cpu-launch-ui.ps1", &ssh, state.path());
    assert!(marker.exists());
    assert_eq!(transports.load(Ordering::Relaxed), 1);
    assert_eq!(channels.load(Ordering::Relaxed), 6);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "records a reviewed CPU profile from the native Linux triage report"]
async fn native_cpu_profile_reviews_the_triage_connection_before_recording() {
    record_cpu_profile_from_triage(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "records a reviewed CPU profile from top when pidstat is missing"]
async fn native_cpu_profile_uses_top_when_pidstat_is_missing() {
    record_cpu_profile_from_triage(true).await;
}

fn capture_process_fixture(root: &std::path::Path) {
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        (
            "health-sample",
            "w11term-health-v1\nuptime\t100.5\nload\t0.1\t0.2\t0.3\ncpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\nend\n",
        ),
        (
            "health-process-sample",
            concat!(
                "process-units\t100.50\t100\t4096\n",
                "process-linked\t42\t1\t800\t20\t10\t256\tworker\n",
                "process-linked\t817\t1\t33\t10\t5\t512\tdaemon\n",
                "process-linked\t91\t1\t33\t10\t5\t300\thelper\n",
                "process-linked\t92\t1\t34\t10\t5\t300\thelper\n",
                "process-linked\t93\t1\t35\t10\t5\t300\thelper\n",
                "process-linked\t94\t1\t36\t10\t5\t300\thelper\n",
                "process-linked\t95\t1\t37\t10\t5\t300\thelper\n",
                "process-end\tcomplete\n",
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
}

async fn record_cpu_profile_from_triage(top_fallback: bool) {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let pidstat = STANDARD.encode(concat!(
        "09:40:00 UID PID %usr %system %guest %wait %CPU CPU Command\n",
        "09:40:01 1000 42 78.00 2.00 0.00 0.00 80.00 1 worker\n",
        "09:40:01 1000 80 1.00 0.00 0.00 0.00 1.00 1 helper\n",
        "09:40:02 1000 80 2.00 0.00 0.00 0.00 2.00 1 helper\n",
        "09:40:03 1000 42 0.00 0.00 0.00 0.00 0.00 1 worker\n",
    ));
    let top = if top_fallback {
        "42 worker 20 0 100m 48m 5m R 80.0 0.5 1:20.00 worker\n"
    } else {
        "99 worker 20 0 100m 48m 5m R 95.0 0.5 1:20.00 top-only\n"
    };
    let top = STANDARD.encode(format!(
        "top - 09:40:00 up 4 days, 1 user\n\nPID USER PR NI VIRT RES SHR S %CPU %MEM TIME+ COMMAND\n{top}"
    ));
    let pidstat_row = if top_fallback {
        "pidstat\t1000\t2000\t127\t\t".into()
    } else {
        format!("pidstat\t1000\t2000\t0\t{pidstat}\t")
    };
    let triage = TRIAGE_RESPONSE
        .replace("pidstat\t1000\t2000\t0\t\t", &pidstat_row)
        .replace(
            "top\t1000\t1010\t0\t\t",
            &format!("top\t1000\t1010\t0\t{top}\t"),
        );
    fs::write(remote.path().join("triage-response"), triage).unwrap();
    fs::write(remote.path().join("profile-wait-for-stop"), []).unwrap();
    fs::write(
        remote.path().join("profile-response"),
        concat!(
            "w11term-cpu-profile-v1\t800\td29ya2Vy\n",
            "w11term-cpu-profile-stopped-v1\n",
            " 42 22.01: cpu-clock:u:\n",
            "\t   deadbeef hot_loop (/tmp/worker)\n",
            "\t   12ab34cd main (/tmp/worker)\n\n",
            "\nw11term-cpu-profile-end\n",
        ),
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    let measurement = if top_fallback {
        "CPU in top snapshot"
    } else {
        "peak CPU"
    };
    fs::write(state.path().join("profile-measurement"), measurement).unwrap();
    let captured = remote.path().join("profile-captured");
    fs::write(
        state.path().join("capture-marker"),
        captured.to_str().unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("profile-ticks-path"),
        remote.path().join("profile-start-ticks").to_str().unwrap(),
    )
    .unwrap();
    capture_process_fixture(remote.path());
    drive_mixed_gui("capture-cpu-profile-ui.ps1", &ssh, state.path());
    assert!(captured.exists());
    assert!(!remote.path().join("syscall-started").exists());
    assert_eq!(transports.load(Ordering::Relaxed), 1);
    // Shell, triage, syscall process lookup and two inspections, then the
    // original CPU process lookup, three CPU reviews and one recording.
    assert_eq!(channels.load(Ordering::Relaxed), 10);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "captures a CPU profile over SSH and opens and exports it in the native graph viewer"]
async fn native_cpu_flame_graph_reopens_profiles_offline_and_exports_the_zoom() {
    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let hot_sample = concat!(
        " 42 22.01: cpu-clock:u:\n",
        "\t   deadbeef hot_loop (/tmp/worker)\n",
        "\t   12ab34cd main (/tmp/worker)\n\n",
    );
    let cold_sample = " 42 22.02: cpu-clock:u:    aa wait_for_work (/tmp/worker)\n";
    fs::write(
        remote.path().join("profile-response"),
        format!(
            "w11term-cpu-profile-v1\t800\td29ya2Vy\n{}{}\nw11term-cpu-profile-end\n",
            hot_sample.repeat(3),
            cold_sample,
        ),
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("cpu-flame-graph-ui.ps1", &ssh, state.path());
    assert_eq!(transports.load(Ordering::Relaxed), 1);
    assert_eq!(channels.load(Ordering::Relaxed), 3);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "waits for SSH Health thresholds from a background tab without opening the sidebar"]
async fn native_wait_for_ssh_health_keeps_the_exact_sample_and_focus() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    fs::write(root.join("health-mode"), "sample").unwrap();
    fs::write(root.join("health-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("wait-ssh-health-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    let trace = fs::read_to_string(root.join("health-trace")).unwrap();
    assert_eq!(
        trace.lines().filter(|l| l.starts_with("probe ")).count(),
        26
    );
    assert_eq!(trace.matches("process-probe ").count(), 1);
    assert_eq!(trace.matches("process-io-probe ").count(), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "pauses live Health on a new matching resource sample and resumes without rearming"]
async fn native_ssh_health_spike_watch_stops_at_the_first_matching_reading() {
    let trace = run_health_watch("ssh-health-spike-ui.ps1").await;
    assert!(!trace.contains("process-probe "));
    assert!(trace.matches("process-io-probe ").count() >= 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks available RAM limits, alert delivery and recovery on a live sidebar"]
async fn native_ssh_health_memory_watch_pauses_and_rearms() {
    let trace = run_health_watch("ssh-health-memory-threshold-ui.ps1").await;
    assert!(
        trace.contains("process-probe "),
        "Memory should stay expanded after rearming"
    );
    assert!(!trace.contains("process-io-probe "));
}

async fn run_health_watch(script: &str) -> String {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    fs::create_dir(root.join("health-samples")).unwrap();
    fs::write(root.join("health-mode"), "sequence").unwrap();
    fs::write(root.join("health-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui(script, &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    let trace = fs::read_to_string(root.join("health-trace")).unwrap();
    assert!(trace.lines().any(|l| l.starts_with("probe ")));
    server.abort();
    trace
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks disk busy thresholds on one SSH device and across all devices"]
async fn native_ssh_health_disk_busy_watch_keeps_device_identity() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    fs::create_dir(root.join("health-samples")).unwrap();
    fs::write(root.join("health-mode"), "hold").unwrap();
    fs::write(root.join("health-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-disk-watch-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens frozen recent history at CPU, RAM and pressure peaks from the live charts"]
async fn native_ssh_health_chart_peaks_choose_their_original_interval() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("pty-trace", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-chart-peaks-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    let trace = fs::read_to_string(root.join("health-trace")).unwrap();
    assert!(trace.contains("process-probe ") && !trace.contains("process-details "));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "inspects frozen process rankings at the actual CPU and RAM peaks"]
async fn native_ssh_health_peak_processes_follow_the_selected_interval() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("pty-trace", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    let provider = openrouter_ui::peak_process_reply(state.path());
    drive_mixed_gui("ssh-health-peak-processes-ui.ps1", &ssh, state.path());
    provider.join().unwrap();
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    let trace = fs::read_to_string(root.join("health-trace")).unwrap();
    assert!(trace.contains("process-probe ") && !trace.contains("process-details "));
    server.abort();
}

const SERVICE_FILTER_FIXTURE: &str = concat!(
    "w11term-systemd-services-v1\nloaded\n",
    "overlay-worker.service loaded active running Overlay worker\n",
    "z-restarted.service loaded active running Restarted worker\n",
    "a-once.service loaded active exited One shot\n",
    "bad.service loaded failed failed Broken worker\n",
    "starts\noverlay-worker.service 100\nz-restarted.service 200\nbad.service 300\n",
    "installed\noverlay-worker.service enabled enabled\nend\n",
);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares complete systemd inventories across filters and a rejected SSH refresh"]
async fn native_ssh_health_compares_service_inventories() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    capture_process_fixture(root);
    fs::write(root.join("services-mode"), "ok").unwrap();
    fs::write(root.join("services-trace"), []).unwrap();
    fs::write(root.join("log-history-mode"), "presets").unwrap();
    fs::write(root.join("log-history-trace"), []).unwrap();
    let initial = SERVICE_FILTER_FIXTURE
        .replace("a-once.service", "worker@demo.service")
        .replace("end\n", "steady.service enabled enabled\nend\n");
    fs::write(root.join("services-output"), initial).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    fs::write(
        state.path().join("refreshed-services"),
        concat!(
            "w11term-systemd-services-v1\nloaded\n",
            "overlay-worker.service loaded active running Overlay worker\n",
            "z-restarted.service loaded active running Restarted worker\n",
            "bad.service loaded active running Broken worker\n",
            "starts\noverlay-worker.service 100\nz-restarted.service 400\nbad.service 300\n",
            "installed\noverlay-worker.service enabled enabled\n",
            "steady.service disabled enabled\nnew.service enabled enabled\nend\n",
        ),
    )
    .unwrap();
    drive_mixed_gui("ssh-health-service-changes-ui.ps1", &ssh, state.path());
    let requests = fs::read_to_string(root.join("services-trace")).unwrap();
    // Initial list, new revision, rejected refresh, restored list. Back from
    // the bounded journal must not reread the inventory or load recent logs.
    assert_eq!(requests.lines().count(), 4, "{requests}");
    assert!(requests.lines().all(|line| line.starts_with("services ")));
    let history = fs::read_to_string(root.join("log-history-trace")).unwrap();
    assert_eq!(history.lines().count(), 1, "{history}");
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps the systemd timer filter and selected calendar across sibling SSH shells"]
async fn native_ssh_health_keeps_shared_timers() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    capture_process_fixture(root);
    // Worker runs sooner, but cache ran more recently.
    let cache = r#"{"unit":"cache-refresh.timer","next":1782864300000000,"last":1767225900000000,"activates":["cache.service"]}"#;
    let worker = r#"{"unit":"worker.timer","next":1782864000000000,"last":1767225600000000,"activates":["worker.service"]}"#;
    let timers = format!("[{cache},{worker}]");
    for (name, value) in [
        ("services-mode", "ok"),
        ("services-trace", ""),
        (
            "services-output",
            concat!(
                "w11term-systemd-services-v1\nloaded\nworker.service loaded active running Worker\n",
                "cache.service loaded active running Cache\ninstalled\ncache.service enabled enabled\nend\n",
            ),
        ),
        ("systemd-timers-mode", "ok"),
        ("systemd-timers-output", timers.as_str()),
        (
            "systemd-timer-files-output",
            "backup-inactive.timer disabled enabled\ncache-refresh.timer enabled enabled\n",
        ),
        ("systemd-timer-details-mode", "ok"),
        ("timer-calendar-mode", "ok"),
        ("timer-calendar-trace", ""),
        ("timer-control-mode", "hold"),
        ("timer-control-trace", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let properties = concat!(
        "Id=cache-refresh.timer\nLoadState=loaded\nDescription=Fixture cache schedule\n",
        "ActiveState=active\nSubState=waiting\nUnitFileState=enabled\n",
        "TimersCalendar={ OnCalendar=Mon *-*-* 02:00:00 America/Los_Angeles ; next_elapse=n/a }\n",
        "TimersCalendar={ OnCalendar=Sat *-*-* 04:00:00 ; next_elapse=n/a }\n",
    );
    fs::write(
        root.join("systemd-timer-details-output"),
        format!("[{cache}]\n--w11term-timer-properties--\n{properties}"),
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("ssh-health-shared-timers-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let reads = fs::read_to_string(root.join("services-trace")).unwrap();
    let kinds: Vec<_> = reads
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(
        kinds,
        [
            "services",
            "timers",
            "timer-scope",
            "timer-details",
            "services"
        ],
        "{reads}"
    );
    assert_eq!(
        fs::read_to_string(root.join("timer-calendar-trace"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    assert!(
        fs::read(root.join("timer-control-trace"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

fn prepare_shared_service_fixture(root: &Path, process: &str) {
    capture_process_fixture(root);
    let details = format!(
        "Id=worker@canonical.service\nNames=worker@canonical.service worker@demo.service\n\
         LoadState=loaded\nDescription=Background worker\nActiveState=active\n{process}"
    );
    for (name, value) in [
        ("services-mode", "ok"),
        ("services-trace", ""),
        ("service-details-mode", "ok"),
        (
            "services-output",
            concat!(
                "w11term-systemd-services-v1\nloaded\n",
                "worker@demo.service loaded active running Demo worker\n",
                "cache.service loaded active running Local cache\ninstalled\n",
                "worker@demo.service enabled enabled\nend\n",
            ),
        ),
        ("service-details-output", details.as_str()),
        (
            "service-dependencies-output",
            concat!(
                "Id=worker@canonical.service\nLoadState=loaded\n",
                "Requires=cache.service\nAfter=network.target cache.service\n",
            ),
        ),
        (
            "related-service-details-output",
            "Id=cache.service\nLoadState=loaded\nActiveState=active\nDescription=Fixture cache service\n",
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps systemd main process views and watches across sibling SSH shells"]
async fn native_ssh_health_keeps_shared_service_process() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    prepare_shared_service_fixture(
        root,
        "MainPID=42\nInvocationID=0123456789abcdef0123456789abcdef\n",
    );
    fixture_process_handles(root);
    fs::write(root.join("pty-trace"), []).unwrap();
    fs::write(root.join("service-main-process-mode"), "ok").unwrap();
    fs::write(root.join("process-memory-mode"), "full").unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui(
        "ssh-health-shared-service-process-ui.ps1",
        &ssh,
        state.path(),
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let trace = fs::read_to_string(root.join("services-trace")).unwrap();
    let kinds: Vec<_> = trace
        .lines()
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "services",
            "details",
            "main-process",
            "services",
            "details",
            "main-process",
            "services",
            "details",
            "main-process",
            "services",
        ],
        "{trace}"
    );
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 3);
    for shell in pty.lines().take(2) {
        assert_handle_channels(root, shell, 1);
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps inspected units and their filtered dependency path across shared SSH shells"]
async fn native_ssh_health_keeps_shared_service_dependencies() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    prepare_shared_service_fixture(root, "");
    fs::write(
        root.join("related-service-details-output"),
        concat!(
            "Id=cache.service\nLoadState=loaded\nActiveState=failed\nMainPID=0\nDescription=Fixture cache service\n",
            "Result=exit-code\nExecMainCode=1\nExecMainStatus=200\n",
            "StatusText=Cache = offline\u{202e}\nStatusErrno=2\nNeedDaemonReload=yes\n",
            "ExecMainStartTimestamp=Thu 2026-01-01 00:05:00 UTC\n",
            "ExecMainExitTimestamp=Wed 2026-07-01 00:05:00 UTC\n",
            "User=cache\nGroup=workers\nDynamicUser=yes\n",
            "MemoryCurrent=67108864\nMemoryPeak=104857600\nMemoryMax=268435456\nEffectiveMemoryMax=134217728\n",
            "MemoryHigh=100663296\nMemorySwapCurrent=0\nMemorySwapMax=0\n",
            "TasksCurrent=3\nTasksMax=10\nEffectiveTasksMax=6\n",
            "WorkingDirectory=/opt/cache service\nRootDirectory=\nRootImage=\n"
        ),
    ).unwrap();
    let working = root.join("opt/cache service");
    fs::write(root.join("timer-service-journal"), "Earlier cache run\n").unwrap();
    let windows = [
        "--since=@1767225750 --until=@1767226049.999999 --unit='cache.service'",
        "--since=@1782864150 --until=@1782864449.999999 --system -- _TRANSPORT=kernel",
        "--since=@1782864150 --until=@1782864449.999999 --system",
    ];
    fs::write(root.join("log-history-mode"), "journal-windows").unwrap();
    fs::write(root.join("log-history-trace"), "").unwrap();
    fs::write(root.join("log-history-journal-windows"), windows.join("\n")).unwrap();
    for (index, event) in [
        "2026-01-01T00:05:00+0000 cache: started\n",
        "2026-07-01T00:04:59+0000 kernel: memory pressure\n",
        "2026-07-01T00:05:01+0000 systemd: stopped cache\n",
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(
            root.join(format!("log-history-journal-window-{index}")),
            event,
        )
        .unwrap();
    }
    fs::create_dir_all(&working).unwrap();
    fs::write(working.join("cache.conf"), "cache configuration").unwrap();
    let exec = root.join("workspace-exec.bin");
    fs::write(&exec, []).unwrap();
    let listings = root.join("listing-trace");
    fs::write(&listings, []).unwrap();
    let transfers = root.join("transfer-trace");
    fs::write(&transfers, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-shared-dependencies-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let actual: Vec<_> = trace
        .lines()
        .map(|line| line.split_once("--output=short-iso ").unwrap().1)
        .collect();
    assert_eq!(actual, windows, "{trace}");
    let expected =
        w11term::workspace::SshStartup::new(&ssh, "/opt/cache service".into(), String::new())
            .unwrap()
            .exec_request();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected);
    assert!(
        fs::read_to_string(listings)
            .unwrap()
            .lines()
            .any(|row| row == "OPENDIR /opt/cache service")
    );
    let files = fs::read_to_string(transfers).unwrap();
    assert!(
        !files.contains("OPEN ") && !files.contains("WRITE"),
        "{files}"
    );
    let requests = fs::read_to_string(root.join("services-trace")).unwrap();
    let kinds: Vec<_> = requests
        .lines()
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    // No implicit reads while moving from shell to shell. Back refreshes
    // the list, and a separate login needs its own inventory.
    assert_eq!(
        kinds,
        [
            "services",
            "details",
            "dependencies",
            "related-details",
            "timer-journal",
            "related-details",
            "related-details",
            "services",
            "details",
            "services"
        ],
        "{requests}"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "follows sampled process parents and restores each child on a shared SSH connection"]
async fn native_ssh_health_inspects_parent_processes() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    capture_process_fixture(root);
    fs::write(root.join("pty-trace"), []).unwrap();
    fs::write(
        root.join("health-process-sample"),
        process_browser_sample(0),
    )
    .unwrap();
    fs::write(root.join("process-details-mode"), "parents").unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("process-check-peer"),
        root.to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("ssh-health-parent-process-ui.ps1", &ssh, state.path());
    assert!(root.join("checked-status").is_file());
    assert!(root.join("checked-io").is_file());
    let reads = fs::read_to_string(root.join("health-trace")).unwrap();
    // Each explicit inspection asks for the pinned PID and start ticks.
    // Neither switching shared shells nor Back should fetch details again.
    assert_eq!(
        reads
            .lines()
            .filter(|line| line.starts_with("process-details "))
            .count(),
        12,
        "{reads}"
    );
    assert_eq!(
        fs::read_to_string(root.join("pty-trace"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks live Health history and inventory filters on shared and independent SSH shells"]
async fn native_ssh_health_follows_shared_shells_only() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    fs::write(root.join("health-trace"), []).unwrap();
    fs::write(root.join("health-mode"), "sample").unwrap();
    fs::write(root.join("pty-trace"), []).unwrap();
    fs::write(
        root.join("health-process-sample"),
        process_browser_sample(0),
    )
    .unwrap();
    fs::write(root.join("services-mode"), "ok").unwrap();
    fs::write(root.join("services-trace"), []).unwrap();
    fs::write(root.join("services-output"), SERVICE_FILTER_FIXTURE).unwrap();
    write_docker_inventory(root);
    fs::write(root.join("docker-mode"), "ok").unwrap();
    fs::write(root.join("docker-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-split-ui.ps1", &ssh, state.path());
    // Each restored list uses its own filters but reads fresh rows.
    let requests = fs::read_to_string(root.join("services-trace")).unwrap();
    assert_eq!(requests.lines().count(), 5, "{requests}");
    let docker = fs::read_to_string(root.join("docker-trace")).unwrap();
    assert_eq!(docker.lines().count(), 4, "{docker}");
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    assert_eq!(
        fs::read_to_string(root.join("pty-trace"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "follows one system journal across shared shells and retires it on a separate login"]
async fn native_ssh_health_journal_follows_shared_shells_only() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    capture_process_fixture(root);
    for (name, value) in [
        ("pty-trace", ""),
        ("services-mode", "ok"),
        ("services-trace", ""),
        ("services-output", SERVICE_FILTER_FIXTURE),
        ("system-journal-mode", "ok"),
        ("system-journal-trace", ""),
        ("system-journal-output", "kernel: recent journal entry\n"),
        ("live-log-trace", ""),
        ("live-log-output", "kernel: before the split\n"),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-shared-journal-ui.ps1", &ssh, state.path());

    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 3);
    assert_follow_channels(root, pty.lines().next().unwrap(), 1);
    let recent = fs::read_to_string(root.join("system-journal-trace")).unwrap();
    assert_eq!(recent.lines().count(), 1, "{recent}");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps live and paused Docker activity on shared SSH shells only"]
async fn native_ssh_health_docker_activity_follows_shared_shells_only() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    capture_process_fixture(root);
    write_docker_inventory(root);
    for (name, value) in [
        ("pty-trace", ""),
        ("docker-mode", "ok"),
        ("docker-trace", ""),
        ("docker-events-mode", "ok"),
        ("docker-activity-mode", "ok"),
        ("docker-activity-trace", ""),
        ("docker-activity-live-output", ""),
        ("live-log-trace", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let initial = json!({
        "id":"edge-first", "kind":"network", "action":"connect", "scope":"local",
        "time":1782864300, "time_nano":1782864300000000000i64,
    });
    fs::write(root.join("docker-activity"), initial.to_string()).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-shared-activity-ui.ps1", &ssh, state.path());

    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 3);
    let recent = fs::read_to_string(root.join("docker-activity-trace")).unwrap();
    assert_eq!(recent.lines().count(), 1, "{recent}");
    // Neither the log drill-down nor the one-shot watch restarts the
    // stream. The test starts it once and explicitly resumes it three times.
    let live = fs::read_to_string(root.join("live-log-trace")).unwrap();
    let follows = live
        .lines()
        .filter(|line| line.starts_with("activity-follow "));
    assert_eq!(follows.count(), 4, "{live}");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks native resource trees and cancellation over a tool-only SSH channel"]
async fn native_ssh_health_samples_without_blocking_the_shell() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    fs::write(root.join("health-trace"), []).unwrap();
    fs::write(root.join("disk-trace"), []).unwrap();
    let logs = root.join("data archive/logs");
    fs::create_dir_all(&logs).unwrap();
    fs::write(logs.join("disk-scan-note.txt"), "log directory").unwrap();
    let working = root.join("work area");
    fs::create_dir_all(working.join("reports")).unwrap();
    fs::write(working.join("working-note.txt"), "working directory").unwrap();
    fs::write(working.join("reports/run.txt"), "nested report").unwrap();
    fs::write(root.join("pty-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read(state.path().join("Health worker.strace")).unwrap(),
        SYSCALL_FIXTURE
    );
    assert!(root.join("syscall-verified").is_file());
    assert!(
        fs::read_to_string(root.join("syscall-started"))
            .unwrap()
            .starts_with("capture-pid ")
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(
        fs::read_to_string(root.join("pty-trace"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps live and completed disk scans within one SSH transport"]
async fn native_ssh_health_keeps_shared_disk_scans() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for trace in ["health-trace", "disk-trace", "pty-trace"] {
        fs::write(root.join(trace), []).unwrap();
    }
    let exec = root.join("workspace-exec.bin");
    let inputs = root.join("split-inputs");
    fs::write(&exec, []).unwrap();
    fs::create_dir(&inputs).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-shared-disk-ui.ps1", &ssh, state.path());
    // The scan opens a third PTY on the original connection. Only the
    // explicit independent login at the end may start a second transport.
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let expected =
        w11term::workspace::SshStartup::new(&ssh, "/data archive/logs".into(), String::new())
            .unwrap()
            .exec_request();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected);
    let ptys = fs::read_to_string(root.join("pty-trace")).unwrap();
    let channels: Vec<_> = ptys.lines().collect();
    assert_eq!(channels.len(), 4, "{ptys}");
    assert_eq!(
        fs::read_to_string(inputs.join(channels[2])).unwrap(),
        "disk-shell-live"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "preserves a live systemd inventory reply while inspecting a saved SSH Health recording"]
async fn native_ssh_health_returns_to_the_completed_service_inventory() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, content) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nboot-id\t0b95c6a7-b869-42c8-9a3c-061d23ac6001\n",
                "uptime\t100.25\nload\t1.0\t0.5\t0.1\ncpu\tcpu\t50\t0\t0\t150\n",
                "memory\tMemTotal\t8192\nmemory\tMemFree\t4096\nmemory\tMemAvailable\t6144\nend\n",
            ),
        ),
        ("services-mode", "hold"),
        ("services-trace", ""),
        ("services-output", SERVICE_FILTER_FIXTURE),
    ] {
        fs::write(root.join(name), content).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-resume-inventory-ui.ps1", &ssh, state.path());
    let requests = fs::read_to_string(root.join("services-trace")).unwrap();
    // One held request, then fresh inventories on Back/reopen and Close/reopen.
    assert_eq!(requests.lines().count(), 3, "{requests}");
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

#[test]
#[ignore = "opens two saved process I/O histories and verifies their native comparison"]
fn native_saved_process_storage_histories_compare_on_one_scale() {
    use std::num::NonZeroU32;
    use w11term::ssh::health::{
        HISTORY_SLOTS,
        process_io::{
            StorageInterval,
            history::{Observation, Report, Status},
        },
    };

    let state = tempfile::tempdir().unwrap();
    let path = state.path();
    fs::write(path.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let earlier = chrono::DateTime::parse_from_rfc3339("2026-11-01T01:59:55-07:00").unwrap();
    let later = chrono::DateTime::parse_from_rfc3339("2026-11-01T01:00:10-08:00").unwrap();
    let observation = |time, read, write| {
        Some(Observation::new(
            time,
            StorageInterval {
                elapsed: Duration::from_secs(5),
                read,
                write,
            },
        ))
    };
    let mut before = std::array::from_fn(|_| None);
    before[HISTORY_SLOTS - 3] = observation(earlier, Some(1024), Some(2048));
    before[HISTORY_SLOTS - 1] = observation(later, Some(0), Some(3072));
    let mut after = std::array::from_fn(|_| None);
    after[HISTORY_SLOTS - 3] = observation(earlier, Some(1024), Some(2048));
    after[HISTORY_SLOTS - 2] = observation(later - chrono::Duration::seconds(5), None, Some(0));
    after[HISTORY_SLOTS - 1] = observation(later, Some(8192), Some(1024));
    for (name, host, user, pid, started, buckets) in [
        (
            "before.json",
            "before\u{202e}.example",
            "fixture\u{1b}",
            42,
            7,
            before,
        ),
        ("after.json", "after.example", "fixture", 84, 71, after),
    ] {
        Report::new(
            (host, user, 22),
            (NonZeroU32::new(pid).unwrap(), started),
            later,
            Status::Paused,
            buckets,
        )
        .write(fs::File::create(path.join(name)).unwrap())
        .unwrap();
    }
    openrouter_ui::with_approved_reviews(
        path,
        [concat!(
            "Ambiguous [sample:22]. Gap Before [sample:23]. ",
            "Compare Before [sample:24] and After [sample:23]."
        )],
        32 * 1024,
        |_, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3);
            let body = messages[1]["content"].as_str().unwrap();
            assert!(body.contains("Before [sample:24] 0 s | 5 | 0 | 3072"));
            assert!(body.contains("After [sample:23] 5 s | 5 | ? | 0"));
            assert!(!body.contains(".example") && !body.contains(".json"));
            assert!(!body.contains("2026-11"));
        },
        || drive_gui("ssh-process-storage-comparison-ui.ps1", path),
    );
}

#[test]
#[ignore = "checks and exports memory activity and disk timing budgets from the saved Health comparison UI"]
fn native_saved_ssh_health_history_checks_disk_timing_budgets() {
    let state = tempfile::tempdir().unwrap();
    let path = state.path();
    fs::write(path.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let boot = "0b95c6a7-b869-42c8-9a3c-061d23ac6001";
    for (name, wait, second_sequence, boot_id, timestamps) in [
        (
            "before.json",
            8333,
            8,
            boot,
            ["2026-11-01T08:59:45Z", "2026-11-01T08:59:50Z"],
        ),
        (
            "after.json",
            16000,
            11,
            boot,
            ["2026-11-01T09:00:00Z", "2026-11-01T09:00:05Z"],
        ),
        (
            "rebooted.json",
            16000,
            11,
            "0b95c6a7-b869-42c8-9a3c-061d23ac6002",
            ["2026-11-01T09:00:00Z", "2026-11-01T09:00:05Z"],
        ),
    ] {
        let buckets: Vec<_> = (0usize..24)
            .map(|index| {
                let interval = index.checked_sub(22);
                let peaks = interval.map(|_| {
                    let disk = |name, number, sequence| json!({
                        "name":name, "device_number":number, "device_sequence":sequence,
                        "busy_percent":10, "read_bytes_per_second":2048, "write_bytes_per_second":0,
                        "timing":{"read_wait_micros":wait,"write_wait_micros":0,"average_queue_thousandths":1500}
                    });
                    json!({
                        "cpu":{"logical_cpus":[]},
                        "memory":{"activity":{
                            "swap_in_millipages_per_second":if wait == 8333 { 400 } else { 1101 },
                            "major_millifaults_per_second":0
                        }}, "pressure":{"window_seconds":10},
                        "network":{"interfaces":[]},
                        "block_io":{"devices":[disk("nvme0n1","259:0",7),disk("sdb","8:16",second_sequence)]}
                    })
                });
                json!({
                    "seconds_before_latest_interval": (23 - index) * 5,
                    "last_sampled_at": interval.map(|index| timestamps[index]),
                    "peaks":peaks,
                })
            })
            .collect();
        let capture = json!({
            "kind":"w11term-ssh-health-history", "schema_version":1,
            "endpoint":{"host":"health-fixture.example","user":"test","port":2222},
            "boot_id":boot_id,
            "sampled_at":timestamps[1], "stale":false, "bucket_seconds":5, "buckets":buckets,
        });
        fs::write(path.join(name), serde_json::to_vec(&capture).unwrap()).unwrap();
    }
    drive_gui("ssh-disk-timing-budget-ui.ps1", path);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens the selected SSH Health comparison peak's time and boot on the matching pane"]
async fn native_ssh_health_comparison_peaks_open_the_matching_system_journal() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let (Source::Ssh(other), other_remote, _, other_server) = fixture_server(false).await else {
        unreachable!()
    };
    let other_root = other_remote.path();
    let other_window = "--since=@1782864315 --until=@1782864614.999999 --system --priority=warning --boot=0b95c6a7b86942c89a3c061d23ac6003";
    let other_kernel = format!("{other_window} -- _TRANSPORT=kernel");
    let other_service = "--since=@1782864315 --until=@1782864614.999999 --unit='worker@demo.service' --priority=err --boot=0b95c6a7b86942c89a3c061d23ac6003";
    fs::write(other_root.join("log-history-mode"), "journal-windows").unwrap();
    fs::write(other_root.join("log-history-trace"), "").unwrap();
    fs::write(other_root.join("pty-trace"), "").unwrap();
    fs::write(
        other_root.join("log-history-journal-windows"),
        [other_window, &other_kernel, other_service].join("\n"),
    )
    .unwrap();
    fs::write(
        other_root.join("log-history-journal-window-0"),
        "2026-07-01T00:07:45+0000 cross-host warning\n",
    )
    .unwrap();
    fs::write(
        other_root.join("log-history-journal-window-1"),
        "2026-07-01T00:07:45+0000 after kernel warning\n",
    )
    .unwrap();
    fs::write(
        other_root.join("log-history-journal-window-2"),
        "2026-07-01T00:07:45+0000 cross-host service event\n",
    )
    .unwrap();
    fs::write(root.join("log-history-mode"), "journal-windows").unwrap();
    fs::write(root.join("log-history-trace"), "").unwrap();
    fs::write(root.join("pty-trace"), "").unwrap();
    let windows = [
        "--since=@1782864300 --until=@1782864599.999999 --system --boot=0b95c6a7b86942c89a3c061d23ac6001",
        "--since=@1782864310 --until=@1782864609.999999 --system --boot=0b95c6a7b86942c89a3c061d23ac6002 -- _TRANSPORT=kernel",
        "--since=@1782864315 --until=@1782864614.999999 --system --boot=0b95c6a7b86942c89a3c061d23ac6002",
        "--since=@1782864305 --until=@1782864604.999999 --system --boot=0b95c6a7b86942c89a3c061d23ac6001",
        "--since=@1782864320 --until=@1782864619.999999 --system",
    ];
    let warning_window = "--since=@1782864305 --until=@1782864604.999999 --system --priority=warning --boot=0b95c6a7b86942c89a3c061d23ac6001";
    let kernel_window = format!("{warning_window} -- _TRANSPORT=kernel");
    let service_window = "--since=@1782864305 --until=@1782864604.999999 --unit='worker@demo.service' --priority=err --boot=0b95c6a7b86942c89a3c061d23ac6001";
    let scan_prefix = "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --no-pager --quiet --reverse --output=json --output-fields=_SYSTEMD_UNIT,UNIT,OBJECT_SYSTEMD_UNIT,COREDUMP_UNIT,_PID,_UID,MESSAGE_ID --lines=2049";
    let scans = [
        (
            root,
            "--since=@1782864305 --until=@1782864604.999999 --boot=0b95c6a7b86942c89a3c061d23ac6001",
            "baseline-only.service",
        ),
        (
            other_root,
            "--since=@1782864315 --until=@1782864614.999999 --boot=0b95c6a7b86942c89a3c061d23ac6003",
            "peer-only.service",
        ),
    ];
    for (path, range, unit) in scans {
        let records = [
            json!({"_SYSTEMD_UNIT":unit}),
            json!({"_SYSTEMD_UNIT":"worker@demo.service"}),
        ];
        fs::write(
            path.join("journal-services-command"),
            format!("{scan_prefix} {range}"),
        )
        .unwrap();
        fs::write(path.join("journal-services-trace"), "").unwrap();
        fs::write(
            path.join("journal-services-output"),
            records.map(|record| record.to_string()).join("\n"),
        )
        .unwrap();
    }
    fs::write(
        root.join("log-history-journal-windows"),
        windows
            .into_iter()
            .chain([warning_window, kernel_window.as_str(), service_window])
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-5"),
        "2026-07-01T00:07:35+0000 baseline warning\n",
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-6"),
        "2026-07-01T00:07:35+0000 before kernel warning\n",
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-7"),
        "2026-07-01T00:07:35+0000 baseline service event\n",
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-1"),
        "2026-07-01T00:07:40+0000 kernel: NVMe controller reset\n",
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-2"),
        "2026-07-01T00:07:45+0000 higher-load peak event\n2026-07-01T00:07:46+0000 shared peak event\n",
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-3"),
        "2026-07-01T00:07:35+0000 baseline-only peak event\n2026-07-01T00:07:36+0000 shared peak event\n",
    )
    .unwrap();

    let state = tempfile::tempdir().unwrap();
    for (name, times, wait, boot, port) in [
        (
            "before.json",
            ["2026-07-01T00:07:30.700Z", "2026-07-01T00:07:35.700Z"],
            8333,
            Some("0b95c6a7-b869-42c8-9a3c-061d23ac6001"),
            ssh.port,
        ),
        (
            "after.json",
            ["2026-07-01T00:07:40.400Z", "2026-07-01T00:07:45.400Z"],
            16000,
            Some("0b95c6a7-b869-42c8-9a3c-061d23ac6002"),
            ssh.port,
        ),
        (
            "legacy.json",
            ["2026-07-01T00:07:50.400Z", "2026-07-01T00:07:55.400Z"],
            12000,
            None,
            ssh.port,
        ),
        (
            "other-port.json",
            ["2026-07-01T00:07:40.400Z", "2026-07-01T00:07:45.400Z"],
            16000,
            Some("0b95c6a7-b869-42c8-9a3c-061d23ac6003"),
            other.port,
        ),
    ] {
        let buckets: Vec<_> = (0usize..24)
            .map(|index| {
                let interval = index.checked_sub(22);
                let peaks = interval.map(|index| json!({
                    "cpu":{"total_percent":50, "logical_cpus":[]},
                    "memory":{}, "pressure":{"window_seconds":10},
                    "network":{"interfaces":[]},
                    "block_io":{"devices":[{
                        "name":"nvme0n1", "device_number":"259:0", "device_sequence":7,
                        "busy_percent":10, "read_bytes_per_second":2048, "write_bytes_per_second":0,
                        "timing":{"read_wait_micros":if index == 0 { wait } else { 1000 }}
                    }]}
                }));
                json!({
                    "seconds_before_latest_interval": (23 - index) * 5,
                    "last_sampled_at": interval.map(|index| times[index]),
                    "peaks":peaks,
                })
            })
            .collect();
        let capture = json!({
            "kind":"w11term-ssh-health-history", "schema_version":1,
            "endpoint":{"host":ssh.host,"user":ssh.user,"port":port},
            "boot_id":boot,
            "sampled_at":times[1], "stale":false, "bucket_seconds":5, "buckets":buckets,
        });
        fs::write(
            state.path().join(name),
            serde_json::to_vec(&capture).unwrap(),
        )
        .unwrap();
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": {
            "palette-ssh": ssh, "peer-ssh": other,
            "Palette PowerShell": {"backend":"local","executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}
        }})).unwrap(),
    ).unwrap();
    drive_gui("ssh-health-comparison-peak-logs-ui.ps1", state.path());

    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 1);
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let (commands, channels): (Vec<_>, std::collections::BTreeSet<_>) = trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            (command, channel)
        })
        .unzip();
    assert_eq!(channels.len(), windows.len() + 3);
    let prefix = "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso";
    assert_eq!(
        commands,
        windows
            .into_iter()
            .chain([warning_window, kernel_window.as_str(), service_window])
            .map(|window| format!("{prefix} {window}"))
            .collect::<Vec<_>>()
    );
    let shell = fs::read_to_string(other_root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 1);
    let trace = fs::read_to_string(other_root.join("log-history-trace")).unwrap();
    let lines: Vec<_> = trace.lines().collect();
    assert_eq!(lines.len(), 3);
    for (line, expected) in lines
        .into_iter()
        .zip([other_window, &other_kernel, other_service])
    {
        let (channel, command) = line.split_once(' ').unwrap();
        assert_ne!(channel, shell.trim());
        assert_eq!(command, format!("{prefix} {expected}"));
    }
    for (path, range, _) in scans {
        let trace = fs::read_to_string(path.join("journal-services-trace")).unwrap();
        let shell = fs::read_to_string(path.join("pty-trace")).unwrap();
        let lines: Vec<_> = trace.lines().collect();
        assert_eq!(lines.len(), 1);
        let (channel, command) = lines[0].split_once(' ').unwrap();
        assert_ne!(channel, shell.trim());
        assert_eq!(command, format!("{scan_prefix} {range}"));
    }
    server.abort();
    other_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens system, kernel and service journals around storage peaks on the matching SSH pane"]
async fn native_ssh_process_storage_peaks_open_the_matching_system_journal() {
    use std::num::NonZeroU32;
    use w11term::ssh::health::{
        HISTORY_SLOTS,
        process_io::{
            StorageInterval,
            history::{Observation, Report, Status},
        },
    };

    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("system-journal-mode", "ok"),
        ("log-history-mode", "journal-windows"),
        (
            "log-history-journal-windows",
            "--since=@1767225900 --until=@1767226199.999999 --system\n\
             --since=@1767225900 --until=@1767226199.999999 --system -- _TRANSPORT=kernel\n\
             --since=@1767225900 --until=@1767226199.999999 --unit='retired@disk.service'\n\
             --since=@1767225905 --until=@1767226204.999999 --system\n\
             --since=@1782864305 --until=@1782864604.999999 --system\n",
        ),
        (
            "log-history-journal-window-0",
            "2026-01-01T00:07:35+0000 command window journal event\n",
        ),
        (
            "log-history-journal-window-1",
            "2026-01-01T00:07:35+0000 kernel: block device timeout\n",
        ),
        (
            "log-history-journal-window-2",
            "2026-01-01T00:07:35+0000 retired worker flushed writes\n",
        ),
        (
            "log-history-journal-window-3",
            "2026-01-01T00:07:35+0000 winter nonpeak interval\n",
        ),
        (
            "log-history-journal-window-4",
            "2026-07-01T00:07:35+0000 summer nonpeak interval\n",
        ),
        (
            "journal-services-command",
            "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --no-pager --quiet --reverse --output=json \
             --output-fields=_SYSTEMD_UNIT,UNIT,OBJECT_SYSTEMD_UNIT,COREDUMP_UNIT,_PID,_UID,MESSAGE_ID --lines=2049 \
             --since=@1767225900 --until=@1767226199.999999",
        ),
        ("journal-services-trace", ""),
        (
            "journal-services-output",
            "{\"_SYSTEMD_UNIT\":\"retired@disk.service\"}\n",
        ),
        ("services-mode", "sample"),
        (
            "services-output",
            "w11term-systemd-services-v1\nloaded\nworker@demo.service loaded active running Demo worker\ninstalled\nworker@demo.service enabled enabled\nend\n",
        ),
        ("log-history-trace", ""),
        ("pty-trace", ""),
        ("services-trace", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    let write_report = |name, port, time, rates: [(Option<u64>, Option<u64>); 2]| {
        let peak = chrono::DateTime::parse_from_rfc3339(time).unwrap();
        let mut buckets = std::array::from_fn(|_| None);
        for (index, (read, write)) in rates.into_iter().enumerate() {
            let sampled_at = peak + chrono::Duration::seconds(index as i64 * 5);
            buckets[HISTORY_SLOTS - 2 + index] = Some(Observation::new(
                sampled_at,
                StorageInterval {
                    elapsed: Duration::from_secs(5),
                    read,
                    write,
                },
            ));
        }
        let report = Report::new(
            (&ssh.host, &ssh.user, port),
            (NonZeroU32::new(42).unwrap(), 7),
            peak + chrono::Duration::seconds(5),
            Status::Stopped,
            buckets,
        );
        report
            .write(fs::File::create(state.path().join(name)).unwrap())
            .unwrap();
    };
    write_report(
        "before.json",
        ssh.port,
        "2026-07-01T00:07:30.400Z",
        [(Some(8192), None), (Some(1024), None)],
    );
    write_report(
        "other-port.json",
        ssh.port ^ 1,
        "2026-07-01T00:07:30.400Z",
        [(Some(1024), Some(1024)), (Some(512), Some(0))],
    );
    write_report(
        "after.json",
        ssh.port,
        "2026-01-01T00:07:30.700Z",
        [(None, Some(8192)), (None, Some(4096))],
    );
    drive_mixed_gui("ssh-process-storage-peak-logs-ui.ps1", &ssh, state.path());

    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 1);
    let current = fs::read_to_string(root.join("services-trace")).unwrap();
    assert_eq!(current.lines().count(), 1);
    assert_ne!(
        current.trim().strip_prefix("services ").unwrap(),
        shell.trim()
    );
    let scans = fs::read_to_string(root.join("journal-services-trace")).unwrap();
    assert_eq!(scans.lines().count(), 2);
    for scan in scans.lines() {
        assert_ne!(scan.split_once(' ').unwrap().0, shell.trim());
    }
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let commands: Vec<_> = trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            command
        })
        .collect();
    let journal = |since, until| {
        format!(
            "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --since=@{since} --until=@{until}.999999 --system"
        )
    };
    let summer = journal(1782864300, 1782864599);
    let winter = journal(1767225900, 1767226199);
    assert_eq!(
        commands,
        [
            summer.as_str(),
            &journal(1782864305, 1782864604),
            &journal(1767225905, 1767226204),
            &format!("{winter} -- _TRANSPORT=kernel"),
            &format!(
                "{} --unit='retired@disk.service'",
                winter.strip_suffix(" --system").unwrap()
            ),
            winter.as_str(),
        ]
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "records process storage rates through the real control pipe and SSH connection"]
async fn native_ssh_process_storage_can_record_and_check_the_result_with_health_closed() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for name in ["pty-trace", "process-storage-watch-trace"] {
        fs::write(root.join(name), "").unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-process-storage-record-ui.ps1", &ssh, state.path());
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 1);
    let trace = fs::read_to_string(root.join("process-storage-watch-trace")).unwrap();
    assert_eq!(trace.lines().count(), 7, "{trace}");
    assert!(
        trace.lines().all(|channel| channel != pty.trim()),
        "{trace}"
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

fn prepare_storage_inspector_fixture(root: &std::path::Path) {
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("pty-trace", ""),
        ("process-storage-watch-trace", ""),
        ("process-details-mode", "same-directory"),
        ("process-io-mode", "ok"),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nuptime\t100.00\nload\t0.1\t0.2\t0.3\n",
                "cpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\nend\n",
            ),
        ),
        (
            "health-process-sample",
            "process-units\t100.00\t100\t4096\nprocess-linked\t42\t1\t7\t4\t2\t14\tworker\nprocess-end\tcomplete\n",
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "records a process from SSH Health and inspects and saves it after a tab switch"]
async fn native_ssh_process_storage_recording_survives_leaving_the_inspector() {
    use std::{num::NonZeroU32, time::Duration};
    use w11term::ssh::health::{
        HISTORY_SLOTS,
        process_io::{
            StorageInterval,
            history::{Observation, Report, Status},
        },
    };

    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    prepare_storage_inspector_fixture(root);
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    let time = chrono::DateTime::parse_from_rfc3339("2026-11-01T01:00:08-08:00").unwrap();
    let mut buckets = std::array::from_fn(|_| None);
    buckets[HISTORY_SLOTS - 1] = Some(Observation::new(
        time,
        StorageInterval {
            elapsed: Duration::from_secs(5),
            read: Some(2048),
            write: Some(1024),
        },
    ));
    Report::new(
        ("baseline.example", "fixture", 2222),
        (NonZeroU32::new(84).unwrap(), 71),
        time,
        Status::Paused,
        buckets,
    )
    .write(fs::File::create(state.path().join("baseline storage.json")).unwrap())
    .unwrap();
    drive_mixed_gui("ssh-process-storage-recording-ui.ps1", &ssh, state.path());

    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 1);
    let trace = fs::read_to_string(root.join("process-storage-watch-trace")).unwrap();
    assert_eq!(trace.lines().count(), 3, "{trace}");
    assert!(
        trace.lines().all(|channel| channel != pty.trim()),
        "{trace}"
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens tabs and splits at inspected process and service directories without another login"]
async fn native_ssh_health_opens_process_directory_shells_on_the_same_login() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    prepare_shared_service_fixture(
        root,
        "MainPID=42\nInvocationID=0123456789abcdef0123456789abcdef\n",
    );
    prepare_storage_inspector_fixture(root);
    fs::write(root.join("process-details-mode"), "other-filesystem").unwrap();
    fs::write(root.join("service-main-process-mode"), "changed").unwrap();
    fs::create_dir_all(root.join("var/log")).unwrap();
    fs::write(root.join("var/log/my worker.log"), "argument log fixture\n").unwrap();
    fs::create_dir_all(root.join("usr/bin")).unwrap();
    for binary in ["worker", "service-worker"] {
        fs::write(root.join("usr/bin").join(binary), b"\x7fELF\0").unwrap();
    }
    let inputs = root.join("split-inputs");
    fs::create_dir(&inputs).unwrap();
    let exec = root.join("workspace-exec.bin");
    fs::write(&exec, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-process-shell-ui.ps1", &ssh, state.path());

    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    let log_directory = w11term::workspace::SshStartup::new(&ssh, "/var/log".into(), String::new())
        .unwrap()
        .exec_request();
    let expected = w11term::workspace::SshStartup::new(&ssh, "/work area".into(), String::new())
        .unwrap()
        .exec_request();
    assert_eq!(
        fs::read_to_string(exec).unwrap(),
        log_directory + &expected.repeat(4)
    );
    let ptys = fs::read_to_string(root.join("pty-trace")).unwrap();
    let streams: Vec<_> = ptys
        .lines()
        .map(|id| fs::read_to_string(inputs.join(id)).unwrap())
        .collect();
    assert_eq!(
        streams,
        [
            "report-currentparent-live",
            "argument-live",
            "process-live",
            "process-live-tab",
            "service-live",
            "service-live-below"
        ]
    );
    // One unavailable read and one explicit refresh per inspector. Switching
    // to the sibling shell must preserve the original inspection.
    for (trace, request) in [
        ("health-trace", "process-details "),
        ("services-trace", "main-process "),
    ] {
        let trace = fs::read_to_string(root.join(trace)).unwrap();
        assert_eq!(
            trace.lines().filter(|s| s.starts_with(request)).count(),
            2,
            "{trace}"
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps the process I/O inspector and watch across sibling SSH shells"]
async fn native_ssh_health_keeps_shared_process_io() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    prepare_storage_inspector_fixture(root);
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-shared-process-ui.ps1", &ssh, state.path());

    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let requests = fs::read_to_string(root.join("health-trace")).unwrap();
    let details = requests
        .lines()
        .filter(|s| s.starts_with("process-details "));
    assert_eq!(details.count(), 1, "{requests}");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "watches process memory on sibling SSH shells and stops on PID reuse"]
async fn native_ssh_health_watches_process_memory() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    prepare_storage_inspector_fixture(root);
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-memory-watch-ui.ps1", &ssh, state.path());

    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 3);
    let trace = fs::read_to_string(root.join("process-memory-trace")).unwrap();
    let count = |mode: &str| trace.lines().filter(|s| *s == mode).count();
    assert!(count("full") >= 3 && count("resident") >= 1, "{trace}");
    assert_eq!(count("changed"), 1, "{trace}");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "profiles a single current Linux thread and verifies its CPU capture report"]
async fn native_ssh_health_profiles_one_thread() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    prepare_storage_inspector_fixture(root);
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    fs::write(state.path().join("profile-thread"), []).unwrap();
    drive_mixed_gui("ssh-health-thread-trace-ui.ps1", &ssh, state.path());
    assert!(root.join("thread-profile-captured").is_file());
    assert!(!root.join("syscall-started").exists());
    assert!(!root.join("profile-captured").exists());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "traces a single current Linux thread and returns to its paused CPU history"]
async fn native_ssh_health_traces_one_thread() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    prepare_storage_inspector_fixture(root);
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-thread-trace-ui.ps1", &ssh, state.path());
    let args = fs::read_to_string(root.join("syscall-started")).unwrap();
    assert!(
        args.starts_with("capture-thread ") && args.ends_with("'43'"),
        "{args}"
    );
    assert!(root.join("syscall-verified").is_file());
    assert_eq!(
        fs::read(state.path().join("Health thread.strace")).unwrap(),
        thread_syscall_fixture()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "watches thread CPU over sibling SSH channels and isolates recycled TIDs"]
async fn native_ssh_health_watches_thread_cpu() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    prepare_storage_inspector_fixture(root);
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-thread-watch-ui.ps1", &ssh, state.path());

    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 3);
    let trace = fs::read_to_string(root.join("health-trace")).unwrap();
    let count = |prefix: &str| trace.lines().filter(|s| s.starts_with(prefix)).count();
    assert_eq!(count("process-details "), 1, "{trace}");
    assert!(count("thread-probe ") >= 3, "{trace}");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "watches verified process storage rates over a sibling SSH channel"]
async fn native_ssh_process_storage_history_pauses_resumes_and_stops_on_reuse() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    prepare_storage_inspector_fixture(root);
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    openrouter_ui::with_approved_reviews(
        state.path(),
        ["Gap [sample:23]. Write peak [sample:24]. Repeated [sample:24]."],
        32 * 1024,
        |_, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3);
            let body = messages[1]["content"].as_str().unwrap();
            assert!(body.contains("[sample:23] 5 s | No measured interval"));
            assert!(body.contains("[sample:24] 0 s | 5 | 0 | 3072"));
            assert!(!body.contains("127.0.0.1") && !body.contains(".json"));
            assert!(!body.contains("PID 42"));
        },
        || drive_mixed_gui("ssh-process-storage-watch-ui.ps1", &ssh, state.path()),
    );

    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 1);
    let shell = pty.trim();
    let trace = fs::read_to_string(root.join("process-storage-watch-trace")).unwrap();
    assert!(root.join("skipped-storage-watch").is_file());
    assert!(trace.lines().count() >= 8, "{trace}");
    assert!(trace.lines().all(|channel| channel != shell), "{trace}");
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives the native disk and process views with two Linux storage I/O samples"]
async fn native_ssh_health_ranks_process_storage_io_on_the_active_connection() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("pty-trace", ""),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nuptime\t100.00\nload\t0.1\t0.2\t0.3\n",
                "cpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\n",
                "block-io\t259\t0\tnvme0n1\t15\t100\t200\t8000\t7\n",
                "block-io-end\t100.00\tcomplete\nend\n",
            ),
        ),
        (
            "health-process-sample",
            "process-units\t105.00\t100\t4096\nprocess-linked\t42\t1\t7\t4\t2\t14\treader\nprocess-end\tcomplete\n",
        ),
        (
            "health-io-sample",
            concat!(
                "process-io-units\t100.00\t100\t4096\n",
                "process-io-linked\t42\t1\t7\t4\t2\t14\treader\t1000\t0\n",
                "process-io-linked\t60\t1\t8\t4\t2\t14\twriter\t0\t2000\n",
                "process-io-linked\t99\t1\t5\t4\t2\t14\thidden\t-\t-\n",
                "process-io-linked\t101\t1\t4\t4\t2\t14\told\t0\t0\n",
                "process-end\tcomplete\n"
            ),
        ),
        (
            "health-io-sample-next",
            concat!(
                "process-io-units\t105.00\t100\t4096\n",
                "process-io-linked\t42\t1\t7\t4\t2\t14\treader\t6120\t0\n",
                "process-io-linked\t60\t1\t8\t4\t2\t14\twriter\t0\t22480\n",
                "process-io-linked\t99\t1\t5\t4\t2\t14\thidden\t-\t-\n",
                "process-io-linked\t101\t1\t5\t4\t2\t14\treplacement\t99999\t99999\n",
                "process-end\tpartial\n"
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-process-storage-ui.ps1", &ssh, state.path());

    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    let shell_channels: Vec<_> = shell.lines().collect();
    assert_eq!(shell_channels.len(), 1, "{shell}");
    let trace = fs::read_to_string(root.join("health-trace")).unwrap();
    let storage_channels: Vec<_> = trace
        .lines()
        .filter_map(|line| line.strip_prefix("process-io-probe "))
        .collect();
    assert!(storage_channels.len() >= 2, "{trace}");
    assert!(!storage_channels.contains(&shell_channels[0]), "{trace}");
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews rolling pressure and timed stalls and stages summaries without sending shell input"]
async fn native_ssh_health_reviews_pressure_intervals() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("keyboard-input.bin", ""),
        ("scratchpad-exec", ""),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nuptime\t100.0\nload\t0.1\t0.2\t0.3\n",
                "cpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\n",
                "pressure\tcpu\tsome avg10=1.25 avg60=0.75 avg300=0.50 total=810151\n",
                "pressure\tcpu\tfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
                "pressure\tmemory\tsome avg10=0.09 avg60=0.10 avg300=0.11 total=230412\n",
                "pressure\tmemory\tfull avg10=0.04 avg60=0.03 avg300=0.00 total=100124\n",
                "pressure\tio\tsome avg10=1.21 avg60=1.00 avg300=0.99 total=2109876\n",
                "pressure\tio\tfull avg10=0.21 avg60=0.30 avg300=0.40 total=500123\n",
                "end\n"
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-pressure-checks-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    let sent = fs::read_to_string(root.join("scratchpad-exec")).unwrap();
    use w11term::ssh::{
        health::{PressureStalls, ResourceStalls},
        triage_intervals::PressureChecks,
    };
    let resource = || ResourceStalls {
        some: Some([0.; 3]),
        full: Some([0.; 3]),
    };
    let stalls = PressureStalls {
        cpu_some: Some([0.; 3]),
        memory: resource(),
        io: resource(),
    };
    let [a, b] = PressureChecks::available(&stalls).unwrap().commands();
    assert!(sent == format!("{a}\n{b}\n") || sent == format!("{b}\n{a}\n"));
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews CPU and memory checks from live histories and stages summaries without sending shell input"]
async fn native_ssh_health_reviews_cpu_and_memory_checks() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("keyboard-input.bin", ""),
        ("scratchpad-exec", ""),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nuptime\t100.0\nload\t0.1\t0.2\t0.3\n",
                "cpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\n",
                "end\n"
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-overview-checks-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    let sent = fs::read_to_string(root.join("scratchpad-exec")).unwrap();
    use w11term::ssh::triage_intervals::{CPU, LOADAVG, MEMINFO, MEMORY};
    assert_eq!(sent.lines().count(), 4);
    for expected in [LOADAVG, CPU, MEMINFO, MEMORY] {
        assert_eq!(sent.lines().filter(|line| *line == expected).count(), 1);
    }
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens two disk checks from a live block device history without sending shell input"]
async fn native_ssh_health_reviews_block_device_checks() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("keyboard-input.bin", ""),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nuptime\t100.0\nload\t0.1\t0.2\t0.3\n",
                "cpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\n",
                "network\teth0.25\t7\t400\t500\nnetwork\tany\t3\t100\t200\n",
                "network-end\t100.0\tcomplete\n",
                "block-io\t259\t1\tnvme0n1p1\t15\t100\t200\t8000\t7\n",
                "block-io\t8\t16\tsdb\t0\t0\t0\t0\t0\nblock-io-end\t100.0\tcomplete\nend\n"
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-block-checks-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert!(root.join("checked-queue").is_file());
    assert!(root.join("checked-storage").is_file());
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens two interface checks from a live network history without sending shell input"]
async fn native_ssh_health_reviews_network_interface_checks() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("keyboard-input.bin", ""),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nuptime\t100.0\nload\t0.1\t0.2\t0.3\n",
                "cpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\n",
                "network\teth0.25\t7\t400\t500\nnetwork\tany\t3\t100\t200\n",
                "network-end\t100.0\tcomplete\nend\n"
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-interface-checks-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert!(root.join("checked-link").is_file());
    assert!(root.join("checked-traffic").is_file());
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks SSH Health forwarding and capture scope and inspects a saved socket capture in place"]
async fn native_ssh_health_opens_packet_capture_on_the_selected_connection() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("pcap-review-trace", ""),
        ("forward-trace", ""),
        ("process-details-mode", "same-directory"),
        (
            "health-process-sample",
            "process-units\t100.0\t100\t4096\nprocess-linked\t42\t1\t7\t4\t2\t14\tworker\nprocess-end\tcomplete\n",
        ),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nuptime\t100.0\nload\t0.1\t0.2\t0.3\n",
                "cpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\n",
                "network\tlo\t1\t100\t200\nnetwork\teth0\t2\t400\t500\n",
                "network\tany\t3\t100\t200\nnetwork\t42\t4\t200\t300\n",
                "network-end\t100.0\tcomplete\nend\n"
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    let (port, service) = serve_forward_http(state.path(), root, 1).await;
    fs::write(root.join("process-handles-mode"), "ok").unwrap();
    fs::write(root.join("process-handles-trace"), []).unwrap();
    fs::write(root.join("process-handles-output"), format!(concat!(
        "w11term-health-process-handles-v5\x0090a364b8-a5d7-405f-8d04-920a94650d99\x004\x00complete\x0064\x00unlimited",
        "\x007\x00socket:[90]\x000:02:7:90\x008\x00socket:[91]\x000:02:7:91",
        "\x009\x00socket:[92]\x000:02:7:92\x0010\x00socket:[93]\x000:02:7:93",
        "\x00end\x00complete\x00little\x0042",
        "\x00tcp|90|0100007F:1F90|010200C0:C001|01",
        "\x00tcp|92|0100007F:{0:04X}|00000000:0000|0A",
        "\x00tcp|93|00000000:20FB|00000000:0000|0A\x00end\x00complete\x00",
    ), port)).unwrap();
    // Ethernet, IPv4 and one TCP ACK matching FD 7, 127.0.0.1:8080 to 192.0.2.1:49153.
    let mut capture = PCAP_FIXTURE[..32].to_vec();
    let frame = b"\x02\0\0\0\0\x01\x02\0\0\0\0\x02\x08\0\
        \x45\0\0\x28\0\x01\x40\0\x40\x06\xf9\xcc\x7f\0\0\x01\xc0\0\x02\x01\
        \x1f\x90\xc0\x01\0\0\0\x01\0\0\0\x01\x50\x10\xff\xff\x8f\x3e\0\0";
    capture.extend_from_slice(&(frame.len() as u32).to_le_bytes());
    capture.extend_from_slice(&(frame.len() as u32).to_le_bytes());
    capture.extend_from_slice(frame);
    fs::write(root.join("pcap-source"), &capture).unwrap();
    drive_mixed_gui("ssh-health-packet-capture-ui.ps1", &ssh, state.path());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), service)
            .await
            .unwrap()
            .unwrap(),
        [1]
    );
    let client = fs::read_to_string(state.path().join("client-ports")).unwrap();
    let client = client.trim().parse::<u16>().unwrap();
    assert_eq!(
        fs::read_to_string(root.join("forward-trace"))
            .unwrap()
            .trim(),
        format!("127.0.0.1:{port} 127.0.0.1:{client}")
    );
    let reviews = fs::read_to_string(root.join("pcap-review-trace")).unwrap();
    let inspections: Vec<_> = reviews.lines().collect();
    let [initial, filtered, edited, listener, socket, rechecked] = inspections.as_slice() else {
        panic!("Expected five explicit packet reviews and a final check at save: {reviews}");
    };
    assert!(listener.starts_with("inspect 'any' "), "{reviews}");
    let filter = format!(
        "ip and tcp and ((src host 127.0.0.1 and src port {port}) or (dst host 127.0.0.1 and dst port {port}))"
    );
    assert!(listener.contains(&filter), "{reviews}");
    assert!(
        listener.ends_with(" '' '' w11term-netns-v1 42"),
        "{reviews}"
    );
    assert_eq!(socket, rechecked, "{reviews}");
    for pinned in [initial, filtered] {
        assert!(pinned.starts_with("inspect 'lo' "), "{reviews}");
        assert!(pinned.ends_with(" w11term-ifindex-v1 1"), "{reviews}");
    }
    assert!(filtered.contains("'udp and dst port 4321'"), "{reviews}");
    assert!(edited.starts_with("inspect 'eth0' "), "{reviews}");
    assert!(edited.ends_with(" '' ''"), "{reviews}");
    assert!(socket.starts_with("inspect 'lo' "), "{reviews}");
    assert!(
        socket.contains("dst host 192.0.2.1 and dst port 49153"),
        "{reviews}"
    );
    assert!(socket.ends_with(" '' '' w11term-netns-v1 42"), "{reviews}");
    let started = fs::read_to_string(root.join("pcap-started")).unwrap();
    assert!(started.starts_with("capture 'lo' "), "{started}");
    assert!(started.ends_with(" w11term-netns-v1 42"), "{started}");
    assert!(root.join("pcap-verified").is_file());
    assert_eq!(fs::read(state.path().join("socket.pcap")).unwrap(), capture);
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "waits for a RustMUSH HUD field while the SSH shell remains interactive"]
async fn native_rustmush_tui_wait_uses_sibling_channels() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    for (name, value) in [
        ("session-channel-trace", ""),
        ("keyboard-input.bin", ""),
        ("quiet-resize", ""),
        (
            "tui-idle.json",
            r#"{"mode":"line","panels":{"connection":{"panelFeedCount":0}}}"#,
        ),
        (
            "tui-active.json",
            r#"{"mode":"tui","panels":{"connection":{"panelFeedCount":2}},"hud":{"locationText":"Port Watch Arrivals"}}"#,
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    drive_mixed_gui("rustmush-tui-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read(root.join("keyboard-input.bin")).unwrap(),
        b"shell-during-tui-wait"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "exports a frozen and a stale SSH Health reading through the native JSON save dialog"]
async fn native_ssh_health_snapshot_freezes_the_current_measurements() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let start = concat!(
        "w11term-health-v1\nboot-id\t0b95c6a7-b869-42c8-9a3c-061d23ac6001\n",
        "uptime\t100.25\nload\t1.0\t0.5\t0.1\n",
        "cpu\tcpu\t50\t0\t0\t150\ncpu\tcpu0\t50\t0\t0\t150\n",
        "memory\tMemTotal\t8192\nmemory\tMemFree\t4096\nmemory\tMemAvailable\t6144\n",
        "network\teth0\t2\t1024\t2048\t1\t3\t5\t7\nnetwork-end\t100.25\tcomplete\n",
        "block-io\t259\t0\tnvme0n1\t15\t100\t200\t8000\t7\t10\t100\t20\t200\t10000\nblock-io-end\t100.25\tcomplete\n",
        "end\n"
    );
    let selected = [
        concat!(
            "w11term-health-v1\nboot-id\t0b95c6a7-b869-42c8-9a3c-061d23ac6001\n",
            "uptime\t105.50\nload\t1.5\t0.5\t0.1\n",
            "cpu\tcpu\t100\t0\t0\t200\ncpu\tcpu0\t100\t0\t0\t200\n",
            "memory\tMemTotal\t8192\nmemory\tMemFree\t4096\nmemory\tMemAvailable\t6144\n",
            "pressure\tio\tsome avg10=2.50 avg60=1.00 avg300=0.25\n",
            "mount\t22\t/data\\040archive\txfs\t259:0\n",
            "mount\t24\t/backup"
        )
        .as_bytes(),
        b"\xff\text4\t8:0\n",
        concat!(
            "space\t10240\t5120\t5120\t/data archive\n",
            "network\teth0\t2\t11776\t2048\t3\t10\t5\t10\nnetwork-end\t105.50\tcomplete\n",
            "block-io\t259\t0\tnvme0n1\t15\t121\t242\t11150\t2\t13\t125\t27\t284\t23125\nblock-io-end\t105.50\tcomplete\n",
            "end\n"
        )
        .as_bytes(),
    ]
    .concat();
    let next = concat!(
        "w11term-health-v1\nboot-id\t0b95c6a7-b869-42c8-9a3c-061d23ac6001\n",
        "uptime\t110.75\nload\t4.0\t2.0\t0.1\n",
        "cpu\tcpu\t130\t0\t0\t300\nmemory\tMemTotal\t16384\nmemory\tMemFree\t8192\nend\n"
    );
    for (name, data) in [
        ("health-mode", b"sample".as_slice()),
        ("health-trace", b"".as_slice()),
        ("health-sample", start.as_bytes()),
        ("health-sample-selected", selected.as_slice()),
        ("health-sample-next", next.as_bytes()),
        ("health-process-sample", b"process-units\t100.25\t100\t4096\nprocess\t42\t7\t20\t10\t256\tworker\nprocess-end\tcomplete\n"),
        ("health-process-sample-selected", b"process-units\t105.50\t100\t4096\nprocess\t42\t7\t860\t10\t512\tworker\nprocess-end\tpartial\n"),
        ("health-process-sample-next", b"process-units\t110.75\t100\t4096\nprocess\t42\t11\t30\t10\t768\treplacement worker\nprocess-end\tcomplete\n"),
    ] {
        fs::write(root.join(name), data).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-snapshot-ui.ps1", &ssh, state.path());
    let read = |file: &str| -> serde_json::Value {
        serde_json::from_slice(&fs::read(state.path().join(file)).unwrap()).unwrap()
    };
    let report = read("selected-health.json");
    assert_eq!(report["kind"], "w11term-ssh-health");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["endpoint"]["host"], ssh.host);
    assert_eq!(report["endpoint"]["port"], ssh.port);
    assert_eq!(report["endpoint"]["user"], ssh.user);
    let time =
        chrono::DateTime::parse_from_rfc3339(report["sampled_at"].as_str().unwrap()).unwrap();
    assert_eq!(time.offset(), time.with_timezone(&chrono::Local).offset());
    assert!(report["previous_sampled_at"].as_str().is_some());
    assert_eq!(report["stale"], false);
    assert_eq!(report["uptime_seconds"], 105);
    assert_eq!(report["load_average"]["one_minute"], 1.5);
    assert_eq!(report["cpu"]["total_percent"], 50);
    assert_eq!(
        report["cpu"]["logical_cpus"][0],
        json!({"id": 0, "percent": 50})
    );
    assert_eq!(report["memory"]["total_bytes"], 8 * 1024 * 1024);
    assert_eq!(
        report["pressure"]["io_some_percent"],
        json!([2.5, 1.0, 0.25])
    );
    assert_eq!(report["mounts"][0]["path_bytes_base64"], "L2JhY2t1cP8=");
    assert_eq!(report["mounts"][1]["path"], "/data archive");
    assert_eq!(report["mounts"][1]["device_number"], "259:0");
    assert_eq!(report["mounts"][1]["space"]["available_bytes"], 5120);
    let disk = &report["block_io"]["devices"][0];
    assert_eq!(disk["in_flight"], 2);
    assert_eq!(
        disk["interval"],
        json!({
            "read_bytes_per_second": 2048,
            "write_bytes_per_second": 4096,
            "busy_percent": 60,
            "timing": {
                "read_wait_micros": 8333,
                "write_wait_micros": 12000,
                "average_queue_thousandths": 2500
            }
        })
    );
    let network = &report["network"]["interfaces"][0];
    assert_eq!(network["receive_bytes_per_second"], 2048);
    assert_eq!(network["transmit_bytes_per_second"], 0);
    assert_eq!(network["packet_problems"]["receive_drops"], 7);
    assert_eq!(report["processes"]["state"], "partial");
    assert_eq!(
        report["processes"]["entries"][0]["cpu_tenths_percent"],
        1600
    );

    let stale = read("stale-health.json");
    assert_eq!(stale["stale"], true);
    assert_eq!(stale["uptime_seconds"], 110);
    assert_eq!(stale["block_io"], serde_json::Value::Null);
    assert_eq!(stale["network"], serde_json::Value::Null);
    assert_eq!(
        stale["processes"]["entries"][0]["name"],
        "replacement worker"
    );
    assert_eq!(
        stale["processes"]["entries"][0]["cpu_tenths_percent"],
        serde_json::Value::Null
    );
    server.abort();
}

// A manual refresh and an automatic poll can arrive in either order. After
// the baseline, advance a second per probe with the same rates. PID 444 is
// always a newly started process and must not inherit the previous counters.
pub(super) fn process_browser_sample(step: u64) -> String {
    let helpers: String = (100..125)
        .map(|pid| {
            let (parent, started, name) = if pid == 124 {
                (222, 15, "Late audit task")
            } else {
                (0, 10, "helper")
            };
            format!("process-linked\t{pid}\t{parent}\t{started}\t1\t0\t2\t{name}\n")
        })
        .collect();
    let (process, coverage) = if step == 0 {
        ("40\t10\t0\t1024\told process\t10".to_owned(), "complete")
    } else {
        (
            format!("{}\t950\t0\t1024\treplacement process\t100", 59 + step),
            "partial",
        )
    };
    let uptime = 100 + step;
    let user_ticks = 20 + 150 * step;
    let system_ticks = 10 + 10 * step;
    let faults = 50 + 4 * step;
    format!(
        "process-units\t{uptime}.50\t100\t4096\n\
         process-linked\t42\t0\t7\t{user_ticks}\t{system_ticks}\t256\tworker alpha\t8\n\
         process-linked\t222\t42\t12\t25\t5\t128000\tworker beta\t{faults}\n\
         process-linked\t444\t0\t{process}\n\
         {helpers}process-end\t{coverage}\n"
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "finds a selected terminal PID in SSH Health without inspecting or capturing it"]
async fn native_selected_pid_filters_ssh_health_processes() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let root = remote.path();
    capture_process_fixture(root);
    for (name, value) in [
        ("keyboard-input.bin", ""),
        ("quiet-resize", ""),
        ("session-channel-trace", ""),
        ("copy-history.vt", "worker PID 42\r\nselected-pid-ready\r\n"),
        ("process-details-mode", "same-directory"),
        (
            "health-process-sample",
            concat!(
                "process-units\t100.50\t100\t4096\n",
                "process-linked\t42\t0\t7\t20\t10\t256\tworker\t0\tS\t1\n",
                "process-linked\t142\t0\t9850\t10\t5\t512\tworker\t0\tR\t24\n",
                "process-linked\t222\t42\t4050\t10\t5\t300\thelper\t0\tD\t8\n",
                "process-end\tcomplete\n",
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    fs::write(
        state.path().join("changed-rss"),
        concat!(
            "process-units\t105.50\t100\t4096\n",
            "process-linked\t42\t0\t7\t20\t10\t512\tworker\t0\tS\t1\n",
            "process-linked\t142\t0\t9850\t10\t5\t256\tworker\t0\tR\t24\n",
            "process-linked\t222\t42\t10300\t10\t5\t5000\treplacement\t0\tD\t8\n",
            "process-end\tcomplete\n",
        ),
    )
    .unwrap();
    drive_mixed_gui("selected-process-health-ui.ps1", &ssh, state.path());

    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    let health = fs::read_to_string(root.join("health-trace")).unwrap();
    assert!(
        health
            .lines()
            .any(|line| line.starts_with("process-probe "))
    );
    // The fixture accepts this inspection only for PID 42 at start tick 7.
    assert_eq!(
        health
            .lines()
            .filter(|line| line.starts_with("process-details "))
            .count(),
        1
    );
    let channels = fs::read_to_string(root.join("session-channel-trace")).unwrap();
    assert!(channels.lines().any(|line| line.starts_with("exec ")));
    for id in channels
        .lines()
        .filter_map(|line| line.strip_prefix("exec "))
    {
        assert!(
            health
                .lines()
                .any(|line| line.strip_prefix("probe ") == Some(id)
                    || line.strip_prefix("process-details ") == Some(id)),
            "unexpected command on channel {id}: {channels}, health probes: {health}"
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "filters SSH Health by a selected service, Docker ID or timer without opening a target"]
async fn native_selected_service_and_container_filter_ssh_health_inventory() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let short = "a1b2c3d4e5f6";
    let selected = format!("{short}{}", "0".repeat(52));
    let sibling = format!("f{short}{}", "0".repeat(51));
    let history = format!(
        "unit worker@blue.service\r\ncontainer {short}\r\ntimer Backup.timer\r\ninventory-ready\r\n"
    );
    let rows = [
        json!({"ID":selected,"Names":"web","Image":"nginx","State":"running","Status":"Up","Ports":""}),
        json!({"ID":sibling,"Names":"web-shadow","Image":"nginx","State":"running","Status":"Up","Ports":""}),
    ];
    fs::write(
        root.join("docker-list"),
        rows.map(|row| row.to_string()).join("\n"),
    )
    .unwrap();
    for (name, value) in [
        ("keyboard-input.bin", ""),
        ("quiet-resize", ""),
        ("session-channel-trace", ""),
        ("copy-history.vt", history.as_str()),
        ("services-mode", "ok"),
        ("services-trace", ""),
        (
            "services-output",
            concat!(
                "w11term-systemd-services-v1\nloaded\n",
                "worker@blue.service loaded active running Blue worker\n",
                "old-worker@blue.service loaded active running Previous worker\n",
                "installed\nworker@blue.service enabled enabled\n",
                "old-worker@blue.service enabled enabled\nend\n",
            ),
        ),
        ("systemd-timers-mode", "ok"),
        (
            "systemd-timers-output",
            r#"[{"unit":"old-Backup.timer","activates":"backup.service"}]"#,
        ),
        (
            "systemd-timer-files-output",
            "Backup.timer disabled disabled\n",
        ),
        ("docker-mode", "ok"),
        ("docker-id", selected.as_str()),
        ("docker-trace", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("selected-inventory-health-ui.ps1", &ssh, state.path());

    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    let services = fs::read_to_string(root.join("services-trace")).unwrap();
    let docker = fs::read_to_string(root.join("docker-trace")).unwrap();
    let channels = fs::read_to_string(root.join("session-channel-trace")).unwrap();
    let exec: Vec<_> = channels
        .lines()
        .filter_map(|line| line.strip_prefix("exec "))
        .collect();
    assert_eq!(
        exec.len(),
        3,
        "expected only three inventory reads: {channels}"
    );
    assert_eq!(
        services,
        format!(
            "services {}\ntimers {}\ntimer-scope {} installed\n",
            exec[0], exec[2], exec[2]
        )
    );
    assert_eq!(docker.lines().count(), 1, "{docker}");
    assert!(docker.starts_with(&format!(
        "{} LC_ALL=C docker container ls --all --no-trunc --format ",
        exec[1]
    )));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "browses, refreshes, and reviews a process for CPU profiling from SSH Health"]
async fn native_ssh_health_processes_filter_rank_and_refresh() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("pty-trace", ""),
        (
            "health-sample",
            "w11term-health-v1\nuptime\t100.5\nload\t0.1\t0.2\t0.3\ncpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\nend\n",
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    fs::write(
        root.join("health-process-sample"),
        process_browser_sample(0),
    )
    .unwrap();
    fs::write(root.join("profile-start-ticks"), "7").unwrap();
    fs::write(root.join("process-details-mode"), "same-directory").unwrap();
    fixture_process_handles(root);
    fs::write(
        root.join("process-handles-updated"),
        concat!(
            "w11term-health-process-handles-v5\x0090a364b8-a5d7-405f-8d04-920a94650d99\x004\x00complete\x00128\x00unlimited\x007\x00socket:[90]\x000:02:7:90",
            "\x003\x00/var/log/worker.log (deleted)\x0034:0100000:20:23",
            "\x0011\x00/var/log/session.log\x000:0100001:20:31",
            "\x008\x00socket:[91]\x000:02:7:91\x00end\x00complete\x00little\x0042",
            "\x00tcp|90|0100007F:1F90|010200C0:C001|08\x00end\x00complete\x00",
        ),
    )
    .unwrap();
    fs::create_dir(root.join("work area")).unwrap();
    fs::write(
        root.join("work area/working-note.txt"),
        "process directory fixture",
    )
    .unwrap();
    fs::write(root.join("process-service-current-start"), "7").unwrap();
    fs::write(root.join("services-mode"), "sample").unwrap();
    fs::write(root.join("services-trace"), "").unwrap();
    fs::write(
        root.join("journal-output"),
        "Confirmed worker service log\n",
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-processes-ui.ps1", &ssh, state.path());
    let toolbar_dpi = fs::read_to_string(state.path().join("process-toolbar-dpi")).unwrap();
    eprintln!("Narrow process toolbar verified at {toolbar_dpi} DPI");

    assert!(!root.join("profile-captured").exists());
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 1);
    let trace = fs::read_to_string(root.join("health-trace")).unwrap();
    let scans: Vec<_> = trace
        .lines()
        .filter_map(|line| line.strip_prefix("process-probe "))
        .collect();
    assert!(scans.len() >= 2, "{trace}");
    assert!(scans.into_iter().all(|channel| channel != pty.trim()));
    let details: Vec<_> = trace
        .lines()
        .filter_map(|line| line.strip_prefix("process-details "))
        .collect();
    assert_eq!(details.len(), 3, "{trace}");
    assert!(details.into_iter().all(|channel| channel != pty.trim()));
    assert_handle_channels(root, pty.trim(), 6);
    let watch = fs::read_to_string(root.join("descriptor-watch-trace")).unwrap();
    assert!(watch.lines().count() >= 2, "{watch}");
    assert!(
        watch.lines().all(|channel| channel != pty.trim()),
        "{watch}"
    );
    let locations = fs::read_to_string(root.join("process-handle-path-trace")).unwrap();
    assert_eq!(locations.lines().count(), 4, "{locations}");
    assert!(locations.lines().all(|channel| channel != pty.trim()));
    let services = fs::read_to_string(root.join("services-trace")).unwrap();
    let lookups: Vec<_> = services
        .lines()
        .filter_map(|line| line.strip_prefix("process-service "))
        .collect();
    assert_eq!(lookups.len(), 2, "{services}");
    assert!(lookups.iter().all(|lookup| lookup.ends_with(" 42 7")));
    let journals: Vec<_> = services
        .lines()
        .filter_map(|line| line.strip_prefix("journal "))
        .collect();
    assert_eq!(journals.len(), 1, "{services}");
    assert_ne!(journals[0], pty.trim());
    assert!(services.contains("--unit='worker@demo.service'"));
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews Linux triage from live SSH Health and returns to the same expanded history"]
async fn native_ssh_health_reviews_linux_triage() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    fs::write(root.join("health-mode"), "sample").unwrap();
    fs::write(root.join("health-trace"), []).unwrap();
    fs::write(root.join("keyboard-input.bin"), []).unwrap();
    fs::write(root.join("triage-response"), TRIAGE_RESPONSE).unwrap();
    fs::write(root.join("pcap-review-trace"), []).unwrap();
    fs::write(root.join("process-details-mode"), "same-directory").unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-triage-ui.ps1", &ssh, state.path());

    assert!(root.join("triage-command").is_file());
    let reviews = fs::read_to_string(root.join("pcap-review-trace")).unwrap();
    assert_eq!(reviews.lines().count(), 1, "{reviews}");
    assert!(!root.join("pcap-started").exists());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    let trace = fs::read_to_string(root.join("health-trace")).unwrap();
    let probes = trace
        .lines()
        .filter(|line| line.starts_with("probe "))
        .count();
    let details = trace
        .lines()
        .filter(|line| line.starts_with("process-details "))
        .count();
    assert_eq!(details, 1, "{trace}");
    // One PTY, one triage run, two interface listings and a review. No recording.
    assert_eq!(
        channels.load(Ordering::Relaxed),
        probes + details + 5,
        "{trace}"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a check window and a timed comparison reading in SSH journals"]
async fn native_linux_triage_opens_journals_at_the_selected_reading() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let state = tempfile::tempdir().unwrap();
    let response = |headings: &str, reading: &str| {
        let cpu = STANDARD.encode(format!("08:59:58 CPU {headings}\n{reading}\n"));
        TRIAGE_RESPONSE
            .replace("\t124\n", "\t0\n")
            .replace(
                "mpstat\t1000\t1010\t127\t\t\n",
                &format!("mpstat\t1000\t2000\t0\t{cpu}\t\n"),
            )
            .replace("\t1000\t", "\t1793523598000\t")
            .replace("\t1010\t", "\t1793523598010\t")
            .replace("\t2000\t", "\t1793523604000\t")
    };
    fs::write(
        root.join("triage-response"),
        response(
            "%usr %nice %sys %iowait %irq %soft %steal %guest %idle",
            "08:59:59 2 20 0 20 3 0 0 2 0 55",
        ),
    )
    .unwrap();
    fs::write(
        state.path().join("repeat"),
        response(
            "%usr %nice %sys %iowait %irq %soft %guest %gnice %steal %idle",
            "09:00:01 2 40 0 30 4 0 0 0 0 5 21",
        ),
    )
    .unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    fs::write(root.join("keyboard-input.bin"), []).unwrap();
    fs::write(root.join("log-history-mode"), "journal-windows").unwrap();
    fs::write(
        root.join("log-history-journal-windows"),
        concat!(
            "--since=@1793523598 --until=@1793523604.999999 --system\n",
            "--since=@1793523451 --until=@1793523750.999999 --system -- _TRANSPORT=kernel\n",
            "--since=@1793523598 --until=@1793523599.999999 --system\n",
            "--since=@1793523600 --until=@1793523601.999999 --system\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-0"),
        "2026-11-01T08:59:59+0000 fixture: check-window\n",
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-1"),
        concat!(
            "2026-11-01T08:59:59+0000 fixture: other-second\n",
            "2026-11-01T09:00:01+0000 fixture: selected-second\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-2"),
        "2026-11-01T08:59:59+0000 fixture: earlier cpu message\n",
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-3"),
        "2026-11-01T09:00:01+0000 fixture: later cpu message\n",
    )
    .unwrap();
    drive_mixed_gui("linux-triage-journals-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read_to_string(root.join("log-history-trace"))
            .unwrap()
            .lines()
            .count(),
        4
    );
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "collects a reviewed SSH triage report and reopens it without an SSH pane"]
async fn native_linux_triage_reviews_collects_and_reopens_a_report() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let uptime = STANDARD.encode("08:59:58 up 2 days, 1 user, load average: 0.00, 0.00, 0.00");
    let pidstat = STANDARD.encode(concat!(
        "08:59:58 UID PID %CPU Command\n",
        "08:59:59 0 77 160.0 root worker\n",
        "08:59:59 1000 32 40.0 render worker\n",
        "09:00:01 1000 36 20.0 render worker\n",
        "09:00:02 0 77 150.0 root worker\n",
    ));
    let mpstat = STANDARD.encode(concat!(
        "08:59:58 CPU %usr %nice %sys %iowait %irq %soft %steal %guest %gnice %idle\n",
        "08:59:59 2 20 0 20 3 0 0 2 0 0 55\n",
        "08:59:59 0 30 0 40 1 0 0 0 0 0 29\n",
        "09:00:01 2 10 0 10 6 0 0 4 0 0 70\n",
    ));
    let iostat = STANDARD.encode(concat!(
        "Device r/s await aqu-sz %util\n",
        "sda 3 2.00 0.50 20\n",
        "sdb 2 1.00 0.10 19\n",
    ));
    let interfaces = STANDARD.encode(concat!(
        "08:59:58 IFACE rxkB/s txkB/s\n",
        "08:59:59 br0 2.00 3.00\n",
        "08:59:59 eth0 2.00 20.00\n",
        "09:00:01 eth0 10.00 3.00\n",
        "Average: eth0 999.00 999.00\n",
    ));
    let stopped = TRIAGE_RESPONSE
        .replacen("\t124\n", "\t143\tstopped\n", 1)
        .replacen("dXB0aW1lCg==", &uptime, 1)
        .replacen(
            "mpstat\t1000\t1010\t127\t\t\n",
            &format!("mpstat\t1000\t2000\t0\t{mpstat}\t\n"),
            1,
        )
        .replacen(
            "pidstat\t1000\t2000\t0\t\t\n",
            &format!("pidstat\t1000\t2000\t0\t{pidstat}\t\n"),
            1,
        )
        .replacen("top\t1000\t1010\t0\t\t\n", "top\t1000\t1010\t127\t\t\n", 1)
        .replacen(
            "iostat\t1000\t2000\t0\t\t\n",
            &format!("iostat\t1000\t2000\t0\t{iostat}\t\n"),
            1,
        )
        .replacen(
            "sar-dev\t1000\t2000\t0\t\t\n",
            &format!("sar-dev\t1000\t2000\t0\t{interfaces}\t\n"),
            1,
        )
        .replace("\t1000\t", "\t1793523598000\t")
        .replace("\t1010\t", "\t1793523598010\t")
        .replace("\t2000\t", "\t1793523604000\t");
    let repeated_vmstat =
        STANDARD.encode("r b si so us sy id wa st\n23 1 0 0 95 4 1 0 0\n3 0 0 8 70 14 14 1 1\n");
    let repeated = stopped.replacen("\t143\tstopped\n", "\t0\n", 1).replace(
        "ciBiIHNpIHNvIHVzIHN5IGlkIHdhIHN0CjIzIDEgMCAwIDk1IDQgMSAwIDAKMyAwIDAgOCA0MCAxMiA0NiAxIDEK",
        &repeated_vmstat,
    );
    fs::write(remote.path().join("triage-response"), stopped).unwrap();
    fs::write(remote.path().join("triage-wait-for-stop"), []).unwrap();
    let wire = remote.path().join("keyboard-input.bin");
    fs::write(&wire, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("triage-repeat-response"), repeated).unwrap();
    let command = remote.path().join("triage-command");
    fs::write(
        state.path().join("triage-command-path"),
        command.to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("linux-triage-ui.ps1", &ssh, state.path());
    assert!(command.exists());
    assert_eq!(transports.load(Ordering::Relaxed), 2);
    assert_eq!(channels.load(Ordering::Relaxed), 4);
    assert!(fs::read(wire).unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks single and paired /proc evidence, the analysis draft and installation help"]
async fn native_linux_triage_shows_paired_fallback_for_missing_mpstat() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let samples = STANDARD.encode(concat!(
        "cpu 1 0 0 1 0 0 0 0 0 0\n",
        "cpu0 1 0 0 1 0 0 0 0 0 0\n",
        "cpu 4 0 0 2 0 0 0 0 0 0\n",
        "cpu0 4 0 0 2 0 0 0 0 0 0\n",
    ));
    let error = STANDARD.encode("mpstat: command not found\n");
    // The new process in capture_process_fixture has the same name and PID
    // as the recorded one but started later, at tick 800.
    capture_process_fixture(remote.path());
    fs::write(remote.path().join("process-details-mode"), "same-directory").unwrap();
    let processes =
        STANDARD.encode("proc-cpu-v1\t100\t5.00\t7.00\t42\n42\t7\t80\t10\t300\t40\tworker\n");
    let pid_error = STANDARD.encode("pidstat: command not found\n");
    let load = STANDARD.encode("1.25 0.75 0.50 2/120 188\n");
    let uptime_error = STANDARD.encode("uptime: command not found\n");
    let memory = STANDARD.encode(concat!(
        "MemTotal: 65536 kB\nMemAvailable: 49152 kB\n",
        "SwapTotal: 8192 kB\nSwapFree: 6144 kB\n",
    ));
    let free_error = STANDARD.encode("free: command not found\n");
    // br0 has the largest totals, lo the biggest delta. The busiest
    // non-loopback device changes rows between the two snapshots.
    let interfaces = STANDARD.encode(concat!(
        "Inter-| Receive | Transmit\n",
        "face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n",
        "eth0: 100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0\n",
        "lo: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
        "br0: 80000 100 0 0 0 0 0 0 80000 100 0 0 0 0 0 0\n",
        "Inter-| Receive | Transmit\n",
        "face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n",
        "lo: 9000 9 0 0 0 0 0 0 9000 9 0 0 0 0 0 0\n",
        "eth0: 1100 2 0 0 0 0 0 0 2200 4 0 0 0 0 0 0\n",
        "br0: 80100 101 0 0 0 0 0 0 80100 101 0 0 0 0 0 0\n",
    ));
    let sar_error = STANDARD.encode("sar: command not found\n");
    let response = TRIAGE_RESPONSE
        .replacen("\t2000\t124\n", "\t3000\t0\n", 1)
        .replace(
            "uptime\t1000\t1010\t0\tdXB0aW1lCg==\t\n",
            &format!("uptime\t1000\t1010\t127\t{load}\t{uptime_error}\t/proc/loadavg\n"),
        )
        .replace(
            "free\t1000\t1010\t0\t\t\n",
            &format!("free\t1000\t1010\t127\t{memory}\t{free_error}\t/proc/meminfo\n"),
        )
        .replace(
            "pidstat\t1000\t2000\t0\t\t\n",
            &format!("pidstat\t1000\t3000\t127\t{processes}\t{pid_error}\t/proc/PID/stat\n"),
        )
        .replace(
            "sar-dev\t1000\t2000\t0\t\t\n",
            &format!("sar-dev\t1000\t3000\t127\t{interfaces}\t{sar_error}\t/proc/net/dev\n"),
        )
        .replace("sar-tcp\t1000\t-\t-", "sar-tcp\t1000\t2000\t0")
        .replace(
            "mpstat\t1000\t1010\t127\t\t\n",
            &format!("mpstat\t1000\t3000\t127\t{samples}\t{error}\t/proc/stat\n"),
        );
    fs::write(remote.path().join("triage-response"), response).unwrap();
    fs::write(
        remote.path().join("missing-diagnostic-tool"),
        "mpstat sar strace",
    )
    .unwrap();
    fs::write(remote.path().join("pcap-review-trace"), []).unwrap();
    let wire = remote.path().join("keyboard-input.bin");
    fs::write(&wire, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("linux-triage-fallback-ui.ps1", &ssh, state.path());
    assert!(remote.path().join("triage-command").exists());
    assert!(remote.path().join("diagnostic-tool-inspection").exists());
    assert!(
        fs::read(remote.path().join("pcap-review-trace"))
            .unwrap()
            .is_empty()
    );
    assert!(!remote.path().join("pcap-started").exists());
    // Three PTYs, triage, two interface listings, two installation checks,
    // profile review and one details request. The process probes also
    // include automatic Health samples while the selected process is open.
    let trace = fs::read_to_string(remote.path().join("health-trace")).unwrap();
    let probes = trace
        .lines()
        .filter(|line| line.starts_with("probe "))
        .count();
    assert!(probes >= 3, "{trace}");
    assert_eq!(channels.load(Ordering::Relaxed), 10 + probes, "{trace}");
    assert!(!remote.path().join("profile-captured").exists());
    assert!(fs::read(wire).unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "collects partial Linux triage from two verified SSH panes without changing focus"]
async fn native_fleet_linux_triage_keeps_partial_reports_without_focus_changes() {
    let healthy_accepts = Arc::new(AtomicUsize::new(0));
    let refused_accepts = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(healthy), healthy_root, healthy_channels, healthy_server) =
        fixture_counting_accepts(false, 2, healthy_accepts.clone()).await
    else {
        unreachable!()
    };
    let (Source::Ssh(refused), _refused_root, refused_channels, refused_server) =
        fixture_counting_accepts(false, 2, refused_accepts.clone()).await
    else {
        unreachable!()
    };
    let response = TRIAGE_RESPONSE
        .replacen("\t124\n", "\t0\n", 1)
        .replace("sar-tcp\t1000\t-\t-\t\t\n", "sar-tcp\t1000\t1010\t0\t\t\n");
    fs::write(healthy_root.path().join("triage-response"), response).unwrap();
    let command = healthy_root.path().join("triage-command");
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("triage-command-path"),
        command.to_str().unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": {
            "healthy-ssh": healthy,
            "refused-ssh": refused,
            "Palette PowerShell": {
                "backend": "local", "executable": "powershell.exe", "args": ["-NoProfile", "-NoLogo"]
            }
        }}))
        .unwrap(),
    )
    .unwrap();
    drive_gui("fleet-linux-triage-ui.ps1", state.path());
    assert!(
        fs::read_to_string(command)
            .unwrap()
            .starts_with("/bin/sh -c '# w11term-linux-triage-v1")
    );
    assert_eq!(healthy_accepts.load(Ordering::Relaxed), 1);
    assert_eq!(refused_accepts.load(Ordering::Relaxed), 1);
    assert_eq!(healthy_channels.load(Ordering::Relaxed), 2);
    assert_eq!(refused_channels.load(Ordering::Relaxed), 2);
    healthy_server.abort();
    refused_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "collects reviewed Linux triage for the checked, shown SSH roster"]
async fn native_ssh_group_collects_reviewed_linux_triage_without_changing_the_roster() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, expected_connections, expected_channels) in [
        ("Fleet West", 1, 2),
        ("Fleet East", 2, 3),
        ("Witness", 1, 1),
    ] {
        let accepted = Arc::new(AtomicUsize::new(0));
        let (Source::Ssh(ssh), root, channels, server) =
            fixture_counting_accepts(false, expected_connections + 1, accepted.clone()).await
        else {
            unreachable!()
        };
        if name == "Fleet West" {
            let response = TRIAGE_RESPONSE
                .replacen("\t124\n", "\t0\n", 1)
                .replace("sar-tcp\t1000\t-\t-\t\t\n", "sar-tcp\t1000\t1010\t0\t\t\n");
            fs::write(root.path().join("triage-response"), response).unwrap();
            fs::write(
                state.path().join("triage-command-path"),
                root.path().join("triage-command").to_str().unwrap(),
            )
            .unwrap();
        } else if name == "Fleet East" {
            fs::write(root.path().join("exit-on-eot"), []).unwrap();
        }
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((
            name,
            root,
            accepted,
            channels,
            server,
            expected_connections,
            expected_channels,
        ));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-group-linux-triage-ui.ps1", state.path());
    for (name, root, accepted, channels, server, expected_connections, expected_channels) in peers {
        assert_eq!(
            root.path().join("triage-command").is_file(),
            name == "Fleet West"
        );
        assert_eq!(
            accepted.load(Ordering::Relaxed),
            expected_connections,
            "{name}"
        );
        assert_eq!(
            channels.load(Ordering::Relaxed),
            expected_channels,
            "{name}"
        );
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "edits a profile's jump route and authenticates with a browsed key and certificate"]
async fn native_profile_jump_editor_saves_and_connects_the_ordered_route() {
    use russh::keys::{Algorithm, PrivateKey, ssh_key::LineEnding};

    let (Source::Ssh(destination), _destination_root, shells, destination_server) =
        fixture_connections(false, 2).await
    else {
        unreachable!()
    };
    let (Source::Ssh(mut outer), outer_root, outer_shells, outer_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    let (Source::Ssh(mut inner), inner_root, inner_shells, inner_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    outer.user = "outer".into();
    inner.user = "inner".into();
    for (root, port) in [
        (outer_root.path(), inner.port),
        (inner_root.path(), destination.port),
    ] {
        fs::write(root.join("forward-port"), port.to_string()).unwrap();
        fs::write(root.join("forward-trace"), []).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    let key_directory = state.path().join("jump keys");
    fs::create_dir(&key_directory).unwrap();
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let pem = key.to_openssh(LineEnding::LF).unwrap();
    let key_path = key_directory.join("selected key");
    fs::write(&key_path, pem.as_bytes()).unwrap();
    let ca = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let mut certificate = russh::keys::ssh_key::certificate::Builder::new_with_random_nonce(
        &mut rand::rng(),
        key.public_key().key_data().clone(),
        0,
        u64::MAX,
    )
    .unwrap();
    certificate
        .cert_type(russh::keys::ssh_key::certificate::CertType::User)
        .unwrap();
    certificate.valid_principal(outer.user.as_str()).unwrap();
    let certificate = certificate.sign(&ca).unwrap().to_openssh().unwrap();
    fs::write(key_directory.join("selected key-cert.pub"), &certificate).unwrap();
    fs::write(
        outer_root.path().join("authorized-certificate"),
        &certificate,
    )
    .unwrap();
    fs::write(
        state.path().join("fixture-jumps.json"),
        serde_json::to_vec(&[&outer, &inner]).unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": {
            "palette-ssh": destination,
            "Outer gateway": outer,
            "Palette PowerShell": {"backend":"local", "executable":"powershell.exe"}
        }}))
        .unwrap(),
    )
    .unwrap();
    drive_gui("profile-jumps-ui.ps1", state.path());
    assert!(
        fs::read(&key_path).unwrap() == pem.as_bytes(),
        "the file picker modified the fixture key"
    );
    for (root, port) in [
        (outer_root.path(), inner.port),
        (inner_root.path(), destination.port),
    ] {
        let trace = fs::read_to_string(root.join("forward-trace")).unwrap();
        assert_eq!(trace.lines().count(), 1, "{trace}");
        assert!(trace.starts_with(&format!("127.0.0.1:{port} ")), "{trace}");
    }
    assert_eq!(outer_shells.load(Ordering::Relaxed), 0);
    assert_eq!(inner_shells.load(Ordering::Relaxed), 0);
    assert_eq!(shells.load(Ordering::Relaxed), 2);
    outer_server.abort();
    inner_server.abort();
    destination_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks persisted Follow Windows colors and reports against native UISettings"]
async fn native_follow_windows_profile_matches_the_host_and_can_be_overridden_live() {
    let (Source::Ssh(ssh), remote, shells, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::create_dir(remote.path().join("split-inputs")).unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("follow-windows-colors-ui.ps1", &ssh, state.path());
    assert_eq!(
        shells.load(Ordering::Relaxed),
        2,
        "one SSH shell per process"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "switches the base colors of a read-only SSH split with retained OSC overrides"]
async fn native_live_pane_scheme_preserves_remote_colors_input_and_profile() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), remote, shells, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    ssh.color_scheme = w11term::options::ColorScheme::OneHalfDark;
    let inputs = remote.path().join("split-inputs");
    fs::create_dir(&inputs).unwrap();
    fs::write(remote.path().join("pty-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("live-pane-colors-ui.ps1", &ssh, state.path());
    assert!(
        fs::read_dir(inputs).unwrap().next().is_none(),
        "a UI action sent shell input"
    );
    assert_eq!(
        shells.load(Ordering::Relaxed),
        3,
        "original, split and fresh profile"
    );
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        2,
        "one shared login and one fresh profile"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "creates an SSH profile and discards a pending jump edit in the native editor"]
async fn native_profile_setup_keeps_authentication_and_save_feedback_in_reach() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 7).await else {
        unreachable!()
    };
    let authenticated = remote.path().join("authenticated-users");
    fs::write(&authenticated, []).unwrap();
    fs::write(
        remote.path().join("fixture-links.json"),
        br#"{".":[".","/home/edited"]}"#,
    )
    .unwrap();
    let trace = remote.path().join("workspace-exec.bin");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("profile-setup-ui.ps1", &ssh, state.path());
    let startup =
        w11term::workspace::SshStartup::new(&ssh, "/srv/Pilot's Work".into(), String::new())
            .unwrap();
    assert_eq!(fs::read_to_string(trace).unwrap(), startup.exec_request());
    // Test the new profile, connect, test two drafts, then verify the first draft's home.
    assert_eq!(
        fs::read_to_string(authenticated).unwrap(),
        "test\ntest\nedited\ncopied\nedited\n"
    );
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "only the workspace command and explicit SFTP home lookup should open channels"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "sets per-profile defaults for command notifications on new SSH and local shells"]
async fn native_profile_command_notifications_apply_only_to_new_panes() {
    let (Source::Ssh(ssh), _remote, shells, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("profile-command-notifications-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "edits SSH and local profile schemes in WinUI and checks their restarted terminal PNGs"]
async fn native_profile_color_schemes_survive_restart_and_isolate_palette_resets() {
    let (Source::Ssh(ssh), _remote, shells, server) = fixture_connections(false, 3).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("profile-color-schemes-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 3);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "renders DEC reverse-screen changes in control PNGs from two live SSH panes"]
async fn native_reverse_screen_repaints_existing_text_and_isolates_ssh_panes() {
    let (Source::Ssh(ssh), _remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("dec-reverse-screen-ui.ps1", &ssh, state.path());
    let sizes: Value =
        serde_json::from_slice(&fs::read(state.path().join("sizes.json")).unwrap()).unwrap();
    let range = |index: u32, pixels: u32, cells: u32| index * pixels / cells;
    for (name, size, fg, bg) in [
        ("normal", "source", [255, 255, 0], [0, 0, 255]),
        ("reverse", "source", [0, 0, 255], [255, 255, 0]),
        ("restored", "source", [255, 255, 0], [0, 0, 255]),
        ("neighbor-before", "neighbor", [0, 255, 0], [255, 0, 0]),
        ("neighbor-during", "neighbor", [0, 255, 0], [255, 0, 0]),
        ("neighbor-after", "neighbor", [0, 255, 0], [255, 0, 0]),
    ] {
        let png = image::open(state.path().join(format!("{name}.png")))
            .unwrap()
            .into_rgb8();
        let (width, height) = png.dimensions();
        let cols = sizes[size]["cols"].as_u64().unwrap() as u32;
        let rows = sizes[size]["rows"].as_u64().unwrap() as u32;
        let sample = |col: u32, row: u32| {
            png.get_pixel(
                range(2 * col + 1, width, 2 * cols),
                range(2 * row + 1, height, 2 * rows),
            )
            .0
        };
        assert_eq!(sample(2, 4), bg, "{name} empty default cell");
        assert_eq!(sample(2, 1), fg, "{name} blank SGR 7 cell");
        assert_eq!(sample(2, 2), [255, 0, 255], "{name} explicit background");
        // The first eight existing H glyphs must still paint in the effective foreground.
        let ink = (0..range(1, height, rows)).any(|y| {
            (0..range(8, width, cols)).any(|x| {
                png.get_pixel(x, y)
                    .0
                    .iter()
                    .zip(fg)
                    .all(|(&a, b)| a.abs_diff(b) < 48)
            })
        });
        assert!(ink, "{name} unchanged glyphs did not redraw in {fg:?}");
    }
    assert_eq!(channels.load(Ordering::Relaxed), 2, "one shell per pane");
    server.abort();
}

async fn serve_forward_http(
    state: &std::path::Path,
    root: &std::path::Path,
    connections: usize,
) -> (u16, tokio::task::JoinHandle<Vec<usize>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let token = state.file_name().unwrap().to_str().unwrap().to_owned();
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    fs::write(root.join("forward-port"), port.to_string()).unwrap();
    fs::write(state.join("target-port"), port.to_string()).unwrap();
    fs::write(state.join("token"), &token).unwrap();
    // Accept only this fixture's small fixed HTTP request on each keep-alive connection.
    let service = tokio::spawn(async move {
        let mut clients = tokio::task::JoinSet::new();
        let request = format!("GET /{token} HTTP/1.1\r\nHost: fixture\r\n\r\n");
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{token}",
            token.len()
        );
        for _ in 0..connections {
            let (mut socket, address) = listener.accept().await.unwrap();
            assert!(address.ip().is_loopback());
            let (request, response) = (request.clone(), response.clone());
            clients.spawn(async move {
                let mut buf = vec![0; request.len()];
                let mut served = 0;
                while socket.read_exact(&mut buf).await.is_ok() {
                    assert_eq!(buf, request.as_bytes());
                    socket.write_all(response.as_bytes()).await.unwrap();
                    served += 1;
                }
                served
            });
        }
        let mut counts = Vec::new();
        while let Some(count) = clients.join_next().await {
            counts.push(count.unwrap());
        }
        counts.sort();
        counts
    });
    (port, service)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "manages two real loopback forwarding listeners across background SSH panes"]
async fn native_active_port_forwards_manages_background_listeners() {
    let (Source::Ssh(mut ssh), root, shells, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    ssh.player.reconnect = false;
    let state = tempfile::tempdir().unwrap();
    let (_, service) = serve_forward_http(state.path(), root.path(), 2).await;
    fs::write(root.path().join("disconnect-on-eot"), []).unwrap();
    drive_mixed_gui("active-port-forwards-ui.ps1", &ssh, state.path());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), service)
            .await
            .unwrap()
            .unwrap(),
        [1, 2]
    );
    assert_eq!(shells.load(Ordering::Relaxed), 2, "one shell per pane");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "restores and hands off an opted-in loopback forward across background SSH panes"]
async fn native_saved_forward_starts_and_restores_in_a_background_tab() {
    use w11term::options::LocalForwardPreset;

    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), root, shells, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!();
    };
    let state = tempfile::tempdir().unwrap();
    let (remote, service) = serve_forward_http(state.path(), root.path(), 5).await;
    let reserve = || std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let (automatic, manual, occupied) = (reserve(), reserve(), reserve());
    let port = |socket: &std::net::TcpListener| socket.local_addr().unwrap().port();
    for (label, socket, start_on_connect) in [
        ("automatic-port", &automatic, false),
        ("manual-port", &manual, false),
        ("occupied-port", &occupied, true),
    ] {
        let local = port(socket);
        fs::write(state.path().join(label), local.to_string()).unwrap();
        ssh.local_forwards.push(LocalForwardPreset {
            local_port: local.try_into().unwrap(),
            remote_port: remote.try_into().unwrap(),
            start_on_connect,
            name: None,
        });
    }
    let gate = root.path().join("keep-first-connection");
    fs::write(&gate, []).unwrap();
    fs::write(state.path().join("disconnect-gate"), gate.to_str().unwrap()).unwrap();
    fs::write(root.path().join("forward-trace"), []).unwrap();
    drop((automatic, manual));

    // Keep the conflicting port reserved through the failed retry. Release
    // it only when the GUI fixture is ready to retry on the same connection.
    let dir = state.path().to_owned();
    let release = tokio::spawn(async move {
        let requested = dir.join("release-port");
        while !requested.exists() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        drop(occupied);
        fs::write(dir.join("port-released"), []).unwrap();
    });
    drive_mixed_gui("auto-local-forwards-ui.ps1", &ssh, state.path());
    tokio::time::timeout(Duration::from_secs(5), release)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), service)
            .await
            .unwrap()
            .unwrap(),
        [1, 1, 1, 1, 2]
    );
    let origins = fs::read_to_string(state.path().join("client-ports")).unwrap();
    let trace = fs::read_to_string(root.path().join("forward-trace")).unwrap();
    assert_eq!(
        trace.lines().collect::<Vec<_>>(),
        origins
            .lines()
            .map(|source| format!("127.0.0.1:{remote} 127.0.0.1:{source}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 4);
    assert_eq!(shells.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses the real control pipe and loopback sockets across a background SSH reconnect"]
async fn native_control_local_forward_uses_the_requested_ssh_generation() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), root, shells, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!();
    };
    let state = tempfile::tempdir().unwrap();
    let (remote, service) = serve_forward_http(state.path(), root.path(), 2).await;
    let gate = root.path().join("keep-first-connection");
    fs::write(&gate, []).unwrap();
    fs::write(state.path().join("disconnect-gate"), gate.to_str().unwrap()).unwrap();
    fs::write(root.path().join("forward-trace"), []).unwrap();

    drive_mixed_gui("control-local-forwards-ui.ps1", &ssh, state.path());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), service)
            .await
            .unwrap()
            .unwrap(),
        [1, 1]
    );
    let source_ports = fs::read_to_string(state.path().join("client-ports")).unwrap();
    let requests = fs::read_to_string(root.path().join("forward-trace")).unwrap();
    assert_eq!(
        requests.lines().collect::<Vec<_>>(),
        source_ports
            .lines()
            .map(|source| format!("127.0.0.1:{remote} 127.0.0.1:{source}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    assert_eq!(shells.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "imports and edits loopback SSH forward presets and starts one only on explicit request"]
async fn native_imported_forward_preset_remains_inactive_across_save_open_and_reconnect() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), root, sessions, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let (remote, service) = serve_forward_http(state.path(), root.path(), 1).await;
    let reservation = || std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let (supported, rejected, manual) = (reservation(), reservation(), reservation());
    let (local, wildcard, manual_port) = (
        supported.local_addr().unwrap().port(),
        rejected.local_addr().unwrap().port(),
        manual.local_addr().unwrap().port(),
    );
    fs::write(state.path().join("config"), format!(
        "Host imported-loopback\n  HostName 127.0.0.1\n  User test\n  Port {}\n  LocalForward 127.0.0.1:{local} localhost:{remote}\n  LocalForward *:{wildcard} localhost:{remote}\n", ssh.port
    )).unwrap();
    fs::write(state.path().join("local-port"), local.to_string()).unwrap();
    fs::write(state.path().join("wildcard-port"), wildcard.to_string()).unwrap();
    fs::write(state.path().join("manual-port"), manual_port.to_string()).unwrap();
    let gate = root.path().join("keep-first-connection");
    fs::write(&gate, []).unwrap();
    fs::write(state.path().join("disconnect-gate"), gate.to_str().unwrap()).unwrap();
    for log in ["authenticated-users", "keyboard-input.bin", "forward-trace"] {
        fs::write(root.path().join(log), []).unwrap();
    }
    drop((supported, rejected, manual));
    drive_mixed_gui("import-forward-preset-ui.ps1", &ssh, state.path());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), service)
            .await
            .unwrap()
            .unwrap(),
        [1]
    );
    let origins = fs::read_to_string(state.path().join("client-ports")).unwrap();
    let source_port: u16 = origins.trim().parse().unwrap();
    let trace = fs::read_to_string(root.path().join("forward-trace")).unwrap();
    assert_eq!(
        trace.trim(),
        format!("127.0.0.1:{remote} 127.0.0.1:{source_port}")
    );
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        2,
        "only the open and its reconnect logged in"
    );
    assert_eq!(
        sessions.load(Ordering::Relaxed),
        2,
        "one shell per transport"
    );
    let users = fs::read_to_string(root.path().join("authenticated-users")).unwrap();
    assert_eq!(users.lines().collect::<Vec<_>>(), ["test", "test"]);
    assert!(
        fs::read(root.path().join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "forwards Windows loopback clients over an existing SSH transport beside PowerShell"]
async fn native_local_forward_stops_clients_and_expires_with_its_ssh_pane() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), root, sessions, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    ssh.player.reconnect = false;
    let state = tempfile::tempdir().unwrap();
    let (port, service) = serve_forward_http(state.path(), root.path(), 3).await;
    for file in [
        "forward-trace",
        "authenticated-users",
        "keyboard-input.bin",
        "disconnect-on-eot",
    ] {
        fs::write(root.path().join(file), []).unwrap();
    }
    let data = state.path().join("data");
    fs::create_dir(&data).unwrap();
    let workspace = json!({"active_tab":0,"tabs":[{"title":"Forwarded service","focused":1,
        "layout":{"type":"leaf","slot":1,"source":{"kind":"startup","value":{
            "connection":{"kind":"saved_profile","value":"palette-ssh"},
            "launch":{"host":"127.0.0.1","port":ssh.port,"user":"test","command":"echo forward-workspace"}
        }}}
    }]});
    fs::write(
        data.join("workspaces.json"),
        serde_json::to_vec(&json!({"version":1,"workspaces":{"forwarding":workspace}})).unwrap(),
    )
    .unwrap();
    fs::write(root.path().join("workspace-exec.bin"), []).unwrap();
    fs::write(
        state.path().join("refuse-flag"),
        root.path().join("forward-refuse").to_str().unwrap(),
    )
    .unwrap();
    fs::write(
        root.path().join("copy-history.vt"),
        format!("http://localhost:{port}/demo?q=a%20b#hash\r\nhttp://localhost:{port}/status\r\n"),
    )
    .unwrap();
    drive_mixed_gui("ssh-local-forward-ui.ps1", &ssh, state.path());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), service)
            .await
            .unwrap()
            .unwrap(),
        [1, 1, 3]
    );
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        2,
        "only the two explicitly opened SSH sessions authenticated"
    );
    assert_eq!(
        sessions.load(Ordering::Relaxed),
        2,
        "no extra shell channels"
    );
    let users = fs::read_to_string(root.path().join("authenticated-users")).unwrap();
    assert_eq!(users.lines().collect::<Vec<_>>(), ["test", "test"]);
    assert_eq!(
        fs::read(root.path().join("workspace-exec.bin")).unwrap(),
        b"echo forward-workspace"
    );
    let trace = fs::read_to_string(root.path().join("forward-trace")).unwrap();
    let origins: Vec<_> = trace
        .lines()
        .map(|line| {
            let (destination, origin) = line.split_once(' ').unwrap();
            assert_eq!(destination, format!("127.0.0.1:{port}"));
            origin.parse::<std::net::SocketAddr>().unwrap()
        })
        .collect();
    assert_eq!(
        origins.len(),
        4,
        "three working channels and one refused open"
    );
    let expected = fs::read_to_string(state.path().join("client-ports")).unwrap();
    assert_eq!(
        origins,
        expected
            .lines()
            .map(|line| format!("127.0.0.1:{line}")
                .parse::<std::net::SocketAddr>()
                .unwrap())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        fs::read(root.path().join("keyboard-input.bin")).unwrap(),
        b"ssh-forward-live\x04"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "manages a verified profile's read-only and writable folder consent with the native Windows folder picker"]
async fn native_shared_folders_keep_consent_bound_to_the_verified_ssh_profile() {
    let (Source::Ssh(mut ssh), remote, opens, server) = fixture_connections(false, 3).await else {
        unreachable!()
    };
    // Launch two intentionally disconnects before closing. Its automatic retry
    // must not take the third server connection reserved for the consent check.
    ssh.player.reconnect = false;
    let state = tempfile::tempdir().unwrap();
    let selected = state.path().join("Selected folder");
    fs::create_dir(&selected).unwrap();
    fs::write(selected.join("sample.txt"), b"unchanged").unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    fs::write(remote.path().join("disconnect-on-eot"), []).unwrap();
    drive_mixed_gui("folder-share-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read(trace).unwrap(),
        b"share-shell-before-restartshare-shell-after-restart\x04share-shell-after-revocation"
    );
    assert_eq!(fs::read(selected.join("sample.txt")).unwrap(), b"unchanged");
    assert_eq!(
        opens.load(Ordering::Relaxed),
        7,
        "three live shells and four refused mount attempts"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives the command palette across a loopback SSH session and a PowerShell tab"]
async fn native_command_palette_opens_powershell_and_restores_ssh_input() {
    run_palette_fixture("command-palette-ui.ps1", b"after", None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "returns to the same native PID editor after typing on the SSH canvas"]
async fn native_flame_graph_recovers_pid_focus_from_terminal() {
    run_palette_fixture("capture-drawer-focus-ui.ps1", b"canvas", None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews a portable workspace on startup without opening its panes or the default workspace"]
async fn native_workspace_file_opens_directly_into_import_review() {
    use w11term::{
        pane_layout::Layout,
        workspace::{SavedSource, Workspace, WorkspaceFile, WorkspaceStore},
    };

    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), _remote, _sessions, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let layout = |profile: &str| {
        Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| {
            Ok(SavedSource::SavedProfile(profile.into()))
        })
        .unwrap()
    };
    let portable_layout = |profile: &str, authentication: Authentication| {
        let mut inline = ssh.clone();
        inline.host_key = None;
        inline.set_authentication(authentication);
        Workspace::capture([(&Layout::Leaf(1), 1), (&Layout::Leaf(2), 2)], 0, |pane| {
            Ok(if pane == 1 {
                SavedSource::SavedProfile(profile.into())
            } else {
                SavedSource::Ssh(Box::new(inline.clone()))
            })
        })
        .unwrap()
    };
    let store = WorkspaceStore::new(state.path().join("data").join("workspaces.json"));
    store.save("Startup desk", &layout("Test SSH")).unwrap();
    let startup = store.entry("Startup desk").unwrap().identity;
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": {"Test SSH": ssh},
            "startup_profile": "Test SSH",
            "startup_workspace": startup,
        }))
        .unwrap(),
    )
    .unwrap();
    WorkspaceFile::new(
        "Portable cockpit".into(),
        portable_layout("Old SSH", Authentication::Agent),
    )
    .export(&state.path().join("shared cockpit.json"))
    .unwrap();

    drive_gui("workspace-file-launch-ui.ps1", state.path());
    assert_eq!(transports.load(Ordering::Relaxed), 0);
    assert_eq!(
        store.entry("Reviewed cockpit").unwrap().layout,
        portable_layout("Test SSH", Authentication::Password)
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "searches bookmarked SSH history using the native Windows command palette and UIA"]
async fn native_bookmark_search_reveals_the_selected_history_and_restores_input() {
    let mut history = format!(
        "Deploy Alpha checkpoint\r\nDeploy Omega checkpoint\x1b[8msecret\x1b[28m end {}\r\n",
        "z".repeat(224)
    );
    for row in 0..200 {
        history.push_str(&format!("deploy-log-{row:03}\r\n"));
    }
    history.push_str("deploy-stream-ready");
    run_palette_fixture(
        "scrollback-bookmark-ui.ps1",
        b"after-bookmark",
        Some(&history),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives pointer boundaries and capture across a live SSH and PowerShell split"]
async fn native_pixel_mouse_leave_follows_the_pointer_and_preserves_capture() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::write(
        remote.path().join("copy-history.vt"),
        b"\x1b[?1003h\x1b[?1016h\r\npixel-ready",
    )
    .unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    fs::write(state.path().join("trace-path"), trace.to_str().unwrap()).unwrap();
    drive_mixed_gui("pixel-pointer-leave-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "scrolls a live SSH pane via Windows UI Automation and its pointer rail beside PowerShell"]
async fn native_pane_scrollbar_tracks_async_ssh_output_without_moving_its_neighbor() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let numbered: Vec<_> = (0..200)
        .map(|i| {
            let marker = match i {
                0 => "\x1b]633;E;fixture build\x07\x1b]633;C\x07",
                145 => "\x1b]633;D;0\x07",
                _ => "",
            };
            format!("{marker}wire-{i:03}")
        })
        .collect();
    let initial = format!("\x1b[2J\x1b[H\x1b[3J{}", numbered.join("\r\n"));
    fs::write(remote.path().join("copy-history.vt"), initial).unwrap();
    fs::write(
        remote.path().join("deferred-output.vt"),
        b"\r\nwire-200\r\nwire-201\r\nwire-202",
    )
    .unwrap();
    let gate = remote.path().join("hold-shell-output");
    fs::write(&gate, []).unwrap();
    fs::write(state.path().join("output-gate"), gate.to_str().unwrap()).unwrap();
    fs::write(remote.path().join("kept.txt"), []).unwrap();
    fs::write(remote.path().join("knot.txt"), []).unwrap();
    let input = remote.path().join("keyboard-input.bin");
    fs::write(&input, []).unwrap();
    drive_mixed_gui("pane-scrollbar-ui.ps1", &ssh, state.path());
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one SSH shell and one SFTP subsystem"
    );
    assert_eq!(
        fs::read(input).unwrap(),
        b"\x1b[?1049h\x1b[Halternate-proof\x1b[?1049l"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reads back Direct2D Find and command-failure marks in a live SSH and PowerShell split"]
async fn native_find_scrollbar_marks_show_the_current_result_and_clear_with_find() {
    let lines = (0..201)
        .map(|row| match row {
            20 | 100 | 175 => format!("line {row:03} has a rail-witness"),
            40 | 135 => format!("\x1b]133;C\x07line {row:03} failed\x1b]133;D;17\x07"),
            60 => format!("\x1b]133;C;cmdline_url=report%20--all\x07line {row:03} succeeded"),
            61 => String::new(),
            62 => "end of output\x1b]133;D;0\x07".to_owned(),
            155 => format!("\x1b]133;C\x07line {row:03} unknown\x1b]133;D\x07"),
            196 => "\x1b]133;C;cmdline_url=older\x07line 196\x1b]133;D;0\x07".to_owned(),
            198 => "\x1b]133;C;cmdline_url=status%20--brief\x07line 198\x1b]133;D;0\x07".to_owned(),
            200 => "\x1b]133;A\x07line 200> \x1b]133;B\x07".to_owned(),
            _ => format!("line {row:03}"),
        })
        .collect::<Vec<_>>();
    let history = format!("\x1b[H\x1b[2J\x1b[3J{}", lines.join("\r\n"));
    run_palette_fixture(
        "find-scrollbar-marks-ui.ps1",
        concat!(
            "report --all",
            "\x1b[2K\x1b[1G\x1b]133;A\x07live> \x1b]133;B\x07", // explicit prompt redraw from the fixture
            "status --brief",
            "\x1b[?1049h\x1b[Halt-screen-ready\x1b[?1049lmark-search-closed",
        )
        .as_bytes(),
        Some(&history),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks word delimiters and wrapped word and line selection in a live SSH pane"]
async fn native_word_delimiters_update_reader_and_pointer_selection_in_running_ssh() {
    let fill = "x".repeat(100);
    let history = format!(
        "\r\nscope/srv/alpha/bin:tail;\r\nleft:Q{fill}Y{fill}Z:right\r\nword-fixture-ready\r\n"
    );
    run_palette_fixture("word-delimiters-ui.ps1", b"", Some(&history)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reads and waits for OSC 133 captures in a read-only, inactive SSH pane across a live reconnect"]
async fn native_control_history_keeps_command_ids_bound_to_the_ssh_connection() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let state = tempfile::tempdir().unwrap();
    let command = format!("show {} 界", "cmd".repeat(60));
    let output = format!("résultat-{}\r\n\r\nend", "out".repeat(60));
    let mut stream = format!(
        "\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07\x1b[31m{output}\x1b[0m\x1b]133;D;17\x07\r\n"
    );
    // A shell may omit both the command and its exit code. Empty captured
    // output still differs from output that has already fallen out of history.
    stream.push_str("\x1b]133;A\x07$ \x1b]133;C\x07\x1b]133;D\x07\r\n");
    stream.push_str("\x1b]133;A\x07$ \x1b]133;B\x07archived\r\n\x1b]133;C\x07");
    stream.push_str(&"older row\r\n".repeat(150));
    stream.push_str("\x1b[3J\x1b]133;D;3\x07\r\nhistory-one-ready\r\n");
    fs::write(remote.path().join("copy-history.vt"), stream).unwrap();
    fs::write(
        remote.path().join("deferred-output.vt"),
        format!(
            concat!(
                "\x1b]133;A\x07$ \x1b]133;B\x07background check\r\n\x1b]133;C\x07\x1b]133;D;0\x07\r\n",
                "\x1b]133;A\x07$ \x1b]133;B\x07{}\r\n\x1b]133;C\x07{}\x1b]133;D;6\x07\r\n"
            ),
            command, output,
        ),
    )
    .unwrap();
    fs::write(remote.path().join("hold-shell-output"), []).unwrap();
    fs::write(remote.path().join("keyboard-input.bin"), []).unwrap();
    fs::write(remote.path().join("keep-first-connection"), []).unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("replacement.vt"),
        b"\x1b]133;A\x07$ \x1b]133;B\x07replacement\r\n\x1b]133;C\x07second transport\x1b]133;D;0\x07\r\nhistory-two-ready\r\n",
    ).unwrap();
    drive_mixed_gui("control-command-history-ui.ps1", &ssh, state.path());
    eprintln!(
        "Command IDs on the original and reconnected SSH sessions: {}",
        fs::read_to_string(state.path().join("observed-command-ids")).unwrap()
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 2, "two SSH transports");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "one shell on each connection"
    );
    assert!(
        fs::read(remote.path().join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "filters OSC 133 and 633 command history through native controls and the CLI"]
async fn native_ssh_command_history_searches_and_copies_the_full_command() {
    let long = format!("deploy {} [Ångström]", "x".repeat(128));
    let encoded = percent_encoding::utf8_percent_encode(&long, percent_encoding::NON_ALPHANUMERIC);
    let line = "y".repeat(90);
    let mut stream = format!(
        "\x1b]133;A\x07$ \x1b]133;B\x07visible deployment prompt\r\n\
         \x1b]133;C;cmdline_url={encoded}\x07archived deploy output \x1b[32m[Ångström]\x1b[0m {line}\r\n\
         \r\nsecond\x1b[8msensitive\x1b[28mline\r\n\x1b]133;D;17\x07"
    );
    stream.push_str(concat!(
        "\x1b]633;A\x07$ \x1b]633;B\x07wrapped command\r\n",
        "\x1b]633;E;echo first\\x0a  echo second;fixture-nonce\x07\x1b]633;C\x07",
        "multiline output\r\n\x1b]633;D;0\x07"
    ));
    let successful_output = format!(
        "{}[Ångström] appears only in this output",
        "progress details for finding the final line beyond the preview\r\n".repeat(150),
    );
    for (command, output, status) in [
        ("deploy audit", "no status reported", ""),
        ("deploy retry", "retry failed", ";2"),
        ("check-status", successful_output.as_str(), ";0"),
    ] {
        stream.push_str(&format!("\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07{output}\r\n\x1b]133;D{status}\x07"));
    }
    for row in 0..64 {
        stream.push_str(&format!("newer-output-{row:03}\r\n"));
    }
    stream.push_str("history-search-ready\r\n");
    run_palette_fixture(
        "search-command-history-ui.ps1",
        b"deploy auditdeploy retry\x1b[?2004hhistory-paste-ready\r\n\x1b[200~deploy retry\x1b[201~history-resumed",
        Some(&stream),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews shell setup from command history and opens a fresh shell on the same SSH login"]
async fn native_history_opens_shell_setup_for_the_connected_profile() {
    history_shell_setup("command-history-setup-ui.ps1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks one-time shell setup on a direct SSH connection with no saved profile"]
async fn native_history_sets_up_an_unsaved_ssh_account_without_saving() {
    history_shell_setup("unsaved-ssh-setup-ui.ps1").await;
}

async fn history_shell_setup(script: &str) {
    use w11term::sftp::{DotfileBundle, DotfileShell};

    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let input = remote.path().join("keyboard-input.bin");
    fs::write(&input, []).unwrap();
    fs::write(remote.path().join("dotfiles-shell-probe"), "bash").unwrap();
    let channels = remote.path().join("session-channel-trace");
    fs::write(&channels, []).unwrap();
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    let review_tools = script == "unsaved-ssh-setup-ui.ps1";
    let shell = DotfileShell::Bash;
    let mut expected = DotfileBundle::shell_integration(shell).unwrap();
    let starter = expected.content_version(shell).unwrap();
    // Both setup paths start with managed fragments but missing startup
    // hooks. Installing the starter must preserve the existing settings.
    fs::write(remote.path().join("posix-rename-version"), "1").unwrap();
    let store = remote.path().join(".config/w11term/dotfiles");
    let hook = expected.bash.take().unwrap();
    expected.environment = Some("export KEEP_ENV=1\n".into());
    expected.bash = Some("PS1='keep> '\n".into());
    let previous = expected.content_version(shell).unwrap();
    let old = store.join(format!("bash-{previous}"));
    fs::create_dir_all(&old).unwrap();
    let [environment, prompt] = expected.normalized_fragments(shell).unwrap();
    fs::write(old.join("environment.sh"), environment).unwrap();
    fs::write(old.join("prompt.sh"), &prompt).unwrap();
    fs::write(store.join("bash-current"), format!("{previous}\n")).unwrap();
    expected.bash = Some(format!("{prompt}{hook}"));
    let login_shell = if review_tools { "fish" } else { "zsh" };
    fs::write(
        remote.path().join("login-shell-response"),
        format!("w11term-login-shell-v1\t{login_shell}\n"),
    )
    .unwrap();
    if review_tools {
        super::utilities::probe_response(remote.path(), "aarch64", "/", "/usr/bin");
        // Only the fresh shell will have the output gates armed by the UI test.
        let live_prompt = "\x1b]133;A\x07keep> \x1b]133;B\x07";
        fs::write(remote.path().join("deferred-output.vt"), live_prompt).unwrap();
        fs::write(
            remote.path().join("deferred-output-start.vt"),
            "echo marker-test\r\n\x1b]133;C\x07marker-test\r\n",
        )
        .unwrap();
        fs::write(
            remote.path().join("deferred-output-finish.vt"),
            format!("\x1b]133;D;0\x07{live_prompt}"),
        )
        .unwrap();
    } else {
        fs::write(remote.path().join("hold-shell-output"), []).unwrap();
        fs::write(
            remote.path().join("copy-history.vt"),
            b"history-ready\r\n\x1b]133;A\x07$ \x1b]133;B\x07",
        )
        .unwrap();
        fs::write(
            remote.path().join("deferred-output.vt"),
            b"echo marker-test\r\n\x1b]133;C\x07marker-test\r\n\x1b]133;D;0\x07",
        )
        .unwrap();
    }
    drive_mixed_gui(script, &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1, "unexpected SSH login");
    let probes = 1 + usize::from(review_tools);
    assert_eq!(
        opens.load(Ordering::Relaxed),
        3 + probes,
        "two shells, one shared SFTP channel and only the requested login shell and tool checks"
    );
    let trace = fs::read_to_string(channels).unwrap();
    assert_eq!(trace.matches("exec ").count(), probes);
    if review_tools {
        let probe = fs::read_to_string(remote.path().join("utility-probe-command")).unwrap();
        assert!(probe.contains("w11term-tools-v1"));
        assert!(!remote.path().join(".local").exists());
    }
    assert!(fs::read(input).unwrap().is_empty());
    for path in [".bashrc", ".profile"] {
        let startup = fs::read_to_string(remote.path().join(path)).unwrap();
        assert!(startup.contains("bash-current"), "missing hook in {path}");
    }
    let active = fs::read_to_string(store.join("bash-current")).unwrap();
    let id = active.strip_suffix('\n').unwrap();
    assert!(id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let local = state
        .path()
        .join("shell-integration")
        .join(format!("bash-{starter}.json"));
    let bundle = DotfileBundle::load(&local).unwrap();
    assert_eq!(bundle, DotfileBundle::shell_integration(shell).unwrap());
    expected.verify_version(shell, id).unwrap();
    let saved = DotfileBundle::load(&state.path().join("Installed Bash bundle.json")).unwrap();
    saved.verify_version(shell, id).unwrap();
    let [environment, prompt] = expected.normalized_fragments(shell).unwrap();
    let version = store.join(format!("bash-{id}"));
    assert_eq!(
        fs::read_to_string(version.join("environment.sh")).unwrap(),
        environment
    );
    assert_eq!(
        fs::read_to_string(version.join("prompt.sh")).unwrap(),
        prompt
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a shell beside a live SSH command and a tab at a running PowerShell command"]
async fn native_running_command_opens_shells_without_rerunning_the_command() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    let state = tempfile::tempdir().unwrap();
    let exec = root.join("workspace-exec.bin");
    let input = root.join("keyboard-input.bin");
    fs::write(&input, []).unwrap();
    fs::write(&exec, []).unwrap();
    fs::write(root.join("copy-history.vt"), concat!(
        "\x1b]7;file://127.0.0.1/srv/Pilot%27s%20Work%3B%23\x07",
        "\x1b]133;A\x07$ \x1b]133;B\x07build-release\r\n\x1b]133;C;cmdline_url=build-release\x07",
        "\x1b]7;file:///srv/later\x07live-build-ready\r\n",
    )).unwrap();
    drive_mixed_gui("running-shell-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    let expected =
        w11term::workspace::SshStartup::new(&ssh, "/srv/Pilot's Work;#".into(), String::new())
            .unwrap()
            .exec_request();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected);
    assert!(fs::read(input).unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "launches shells at recorded SSH and local command directories without repeating the command"]
async fn native_history_opens_shells_in_the_selected_command_directory() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let exec = remote.path().join("workspace-exec.bin");
    let input = remote.path().join("keyboard-input.bin");
    fs::write(&input, []).unwrap();
    fs::write(&exec, []).unwrap();
    fs::write(
        remote.path().join("copy-history.vt"),
        concat!(
            "\x1b]133;A\x07$ \x1b]133;B\x07no-cwd\r\n\x1b]133;C\x07result\r\n\x1b]133;D;0\x07",
            "\x1b]7;file://127.0.0.1/srv/Pilot%27s%20Work%3B%23\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07build-release\r\n\x1b]133;C\x07result\r\n",
            "\x1b]7;file:///srv/later\x07\x1b]133;D;0\x07",
            "\x1b]7;file://other.invalid/srv/invalid\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07other-host\r\n\x1b]133;C\x07result\r\n\x1b]133;D;0\x07",
            "\x1b]7;file:///srv/later\x07history-ready\r\n"
        ),
    )
    .unwrap();
    drive_mixed_gui("command-history-shell-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(opens.load(Ordering::Relaxed), 3);
    let expected =
        w11term::workspace::SshStartup::new(&ssh, "/srv/Pilot's Work;#".into(), String::new())
            .unwrap()
            .exec_request();
    // Pane history and window search must both send only the directory startup.
    assert_eq!(fs::read_to_string(exec).unwrap(), expected.repeat(2));
    assert_eq!(fs::read(input).unwrap(), b"parent-live");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "sorts actual shell captures by duration and checks their native timing details"]
async fn native_ssh_history_displays_timing_and_sorts_slowest_first() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    fs::write(remote.path().join("hold-shell-output"), []).unwrap();
    fs::write(
        remote.path().join("copy-history.vt"),
        b"\x1b]133;D;9\x07\x1b]133;A\x07$ \x1b]133;B\x07timing slow\r\n\x1b]133;C\x07timing-started\r\n",
    )
    .unwrap();
    fs::write(
        remote.path().join("deferred-output.vt"),
        b"\x1b]133;D;2\x07\x1b]133;A\x07$ \x1b]133;B\x07timing quick\r\n\x1b]133;C\x07done\r\n\x1b]133;D;0\x07timing-ready\r\n",
    )
    .unwrap();
    drive_mixed_gui("command-history-timing-ui.ps1", &ssh, state.path());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks a measured slowdown with identical SSH output and exit status"]
async fn native_history_checks_command_duration_limits() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    fs::write(remote.path().join("hold-shell-output"), []).unwrap();
    fs::write(
        remote.path().join("copy-history.vt"),
        concat!(
            "\x1b]133;D;9\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07timing run\r\n\x1b]133;C\x07timing-started\r\n\x1b]133;D;0\x07",
            "timing-held\r\n",
            "\x1b]133;A\x07$ \x1b]133;B\x07timing run\r\n\x1b]133;C\x07timing-started\r\n",
        ),
    ).unwrap();
    fs::write(
        remote.path().join("deferred-output.vt"),
        b"\x1b]133;D;0\x07timing-ready\r\n",
    )
    .unwrap();
    fs::write(remote.path().join("hold-shell-output-start"), []).unwrap();
    fs::write(
        remote.path().join("deferred-output-start.vt"),
        concat!(
            "\x1b]133;A\x07$ \x1b]133;B\x07timing run\r\n\x1b]133;C\x07timing-failed\r\n\x1b]133;D;9\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07timing run\r\n\x1b]133;C\x07timing-started\r\n\x1b]133;D;0\x07",
            "timing-latest\r\n",
        ),
    )
    .unwrap();
    drive_mixed_gui("duration-check-ui.ps1", &ssh, state.path());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares retained outputs across native SSH panes and exports the full changes"]
async fn native_history_compares_and_exports_two_shell_captures() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (label, output, exit) in [
        ("History before", "old result", 5),
        ("History after", "new result", 0),
    ] {
        let (Source::Ssh(ssh), root, _, task) = fixture_server(false).await else {
            unreachable!()
        };
        let earlier = if label == "History after" {
            concat!(
                "\x1b]133;A\x07$ \x1b]133;B\x07check result\r\n\x1b]133;C\x07healthy\r\n\x1b]133;D;0\x07",
                "\x1b]133;A\x07$ \x1b]133;B\x07check result\r\n\x1b]133;C\x07flaky\r\n\x1b]133;D;3\x07",
                "\x1b]133;A\x07$ \x1b]133;B\x07check another\r\n\x1b]133;C\x07unrelated\r\n\x1b]133;D;0\x07",
            )
        } else {
            ""
        };
        fs::write(
            root.path().join("copy-history.vt"),
            format!(
                "{earlier}\x1b]133;A\x07$ \x1b]133;B\x07check result\r\n\x1b]133;C\x07unchanged\r\n{output}\r\n\x1b]133;D;{exit}\x07capture-ready\r\n"
            ),
        )
        .unwrap();
        fs::write(root.path().join("keyboard-input.bin"), []).unwrap();
        profiles.insert(label.into(), serde_json::to_value(ssh).unwrap());
        peers.push((root, task));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("command-history-compare-ui.ps1", state.path());
    for (root, task) in peers {
        assert!(
            fs::read(root.path().join("keyboard-input.bin"))
                .unwrap()
                .is_empty()
        );
        task.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "samples focused and inactive GPU cursor cells in two native SSH panes"]
async fn native_focused_block_cursor_redraws_the_glyph_and_tracks_pane_focus() {
    let (Source::Ssh(ssh), _remote, shells, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("focused-block-cursor-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "samples a cursor cell on the focused native SSH canvas"]
async fn native_ssh_cursor_blinks_while_the_terminal_is_idle() {
    let (Source::Ssh(ssh), _remote, shells, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    // The input-recording fixture also prints every PTY resize. Keep this SSH
    // shell quiet so only the requested VT sequences can move the test cursor.
    drive_mixed_gui("cursor-blink-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "samples the visual bell outline on a muted SSH split beside another focused pane"]
async fn native_visual_bell_outlines_only_the_originating_pane() {
    let (Source::Ssh(mut ssh), _remote, shells, server) = fixture_server(false).await else {
        unreachable!()
    };
    ssh.player.mute = true;
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("visual-bell-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reads native pointer handles across two SSH splits and an alternate screen"]
async fn native_pointer_shape_is_scoped_to_the_hovered_ssh_pane() {
    let (Source::Ssh(ssh), _remote, shells, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("pointer-shape-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks the Health comparison toolbar and scrolling at the minimum sidebar width"]
async fn native_narrow_diagnostic_header_leaves_the_watch_results_reachable() {
    let state = tempfile::tempdir().unwrap();
    openrouter_ui::write_watch_review_archive(&state.path().join("comparison.json"));
    drive_gui("narrow-watch-header-ui.ps1", state.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "watches SSH output and silence in the background alongside real PowerShell"]
async fn native_output_alerts_are_one_shot_and_never_steal_focus() {
    let (Source::Ssh(ssh), remote, shells, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::create_dir(remote.path().join("split-inputs")).unwrap();
    fs::write(remote.path().join("notification-fixture"), []).unwrap();
    drive_mixed_gui("output-alerts-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "tracks unread notices across two SSH panes, zoom and a move to a PowerShell tab"]
async fn native_sidebar_alerts_stay_with_the_originating_pane() {
    let (Source::Ssh(ssh), remote, shells, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let traces = remote.path().join("split-inputs");
    fs::create_dir(&traces).unwrap();
    fs::write(remote.path().join("notification-fixture"), []).unwrap();
    drive_mixed_gui("tab-sidebar-alerts-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 2);
    // These are the only packets sent by the fixture. Merely browsing the
    // sidebar must never activate or dismiss any remote notification.
    let mut requests = fs::read_dir(traces)
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<Vec<_>>();
    requests.sort();
    assert_eq!(
        requests,
        [
            "notification-fixture:\x1b]99;i=one:a=report;Alpha\x1b\\\x1b]99;i=two:a=report;Beta\x1b\\",
            "notification-fixture:\x1b]99;i=one:a=report;Gamma\x1b\\",
        ]
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "activates Kitty notification buttons in a native inbox with two loopback SSH panes"]
async fn native_kitty_notifications_use_the_originating_ssh_pane() {
    let (Source::Ssh(ssh), remote, shells, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::create_dir(remote.path().join("split-inputs")).unwrap();
    fs::write(remote.path().join("notification-fixture"), []).unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("kitty-notification-ui.ps1", &ssh, state.path());
    assert_eq!(shells.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a background SSH command's original directory and returns to a filtered live picker"]
async fn native_running_command_directory_returns_to_live_search() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    fs::write(root.join("pty-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let project = root.join("srv/Project One");
    fs::create_dir_all(project.join("reports")).unwrap();
    fs::write(project.join("build.txt"), "source").unwrap();
    fs::write(project.join("reports/done.txt"), "report").unwrap();
    fs::write(root.join("keyboard-input.bin"), []).unwrap();
    fs::write(
        root.join("copy-history.vt"),
        concat!(
            "\x1b]7;file://127.0.0.1/srv/Project%20One\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07build\r\n\x1b]133;C;cmdline_url=build\x07",
            "\x1b]133;D;0\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07build\r\n\x1b]133;C;cmdline_url=build\x07",
            "\x1b]7;file:///changed\x07build-started part-A part-B\r\n",
        ),
    )
    .unwrap();
    // A new capture still matches the search but its directory belongs to another host.
    let replacement = concat!(
        "\x1b]133;D;0\x07\x1b]7;file://unrelated.example/srv/Project%20One\x07",
        // The newest matching completion has the same path but a foreign authority.
        "\x1b]133;A\x07$ \x1b]133;B\x07review\r\n\x1b]133;C\x07part-X\r\n\x1b]133;D;0\x07",
        "\x1b]133;A\x07$ \x1b]133;B\x07build faster:1ms\r\n",
        "\x1b]133;C;cmdline_url=build%20faster%3A1ms\x07replacement-started\r\n",
    );
    fs::write(state.path().join("replacement.vt"), replacement).unwrap();
    drive_mixed_gui("running-directory-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read(root.join("keyboard-input.bin")).unwrap(),
        replacement.as_bytes()
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 1, "one SSH transport");
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one shell and one SFTP channel"
    );
    let ptys = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(ptys.lines().count(), 1, "only the original shell has a PTY");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "watches OSC 133 commands in a background SSH tab while a real PowerShell stays active"]
async fn native_command_finish_is_one_shot_and_returns_to_the_same_ssh_pane() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let start = "\x1b]133;A\x07$ \x1b]133;B\x07build\r\n\x1b]133;C\x07";
    let command = "build v\u{200b}isible literal=\\u{200b}";
    let reported =
        percent_encoding::utf8_percent_encode(command, percent_encoding::NON_ALPHANUMERIC);
    fs::write(
        remote.path().join("copy-history.vt"),
        format!(
            "\x1b]7;file://127.0.0.1/srv/Project%20One\x07\x1b]133;A\x07$ \x1b]133;B\x07build\r\n\x1b]133;C;cmdline_url={reported}\x07command-started\r\n"
        ),
    )
    .unwrap();

    // The peer echoes these packets. Each witness is rendered after the OSC, so
    // the UI driver can check both positive and negative outcomes without sleeps.
    let mut packets = serde_json::Map::new();
    let mut expected = Vec::new();
    for (witness, prefix, completion) in [
        ("changed-folder", "\x1b]7;file:///srv/later\x07", ""),
        (
            "restored-folder",
            "\x1b]7;file:///srv/Project%20One/\x07",
            "",
        ),
        ("preview-update", "", ""),
        ("first-complete", "", "\x1b]133;D;17\x07"),
        ("not-rearmed", start, "\x1b]133;D;0\x07"),
        ("cancel-complete", start, "\x1b]133;D;9\x07"),
        ("next-complete", start, "\x1b]133;D\x07"),
        ("short-automatic-command", start, "\x1b]133;D;3\x07"),
        ("long-command-started", start, ""),
        ("long-command-finished", "", "\x1b]133;D;23\x07"),
        ("failure-rule-success", start, "\x1b]133;D;0\x07"),
        ("failure-rule-unknown", start, "\x1b]133;D\x07"),
        ("failure-rule-hit", start, "\x1b]133;D;42\x07"),
        ("failure-rule-disabled", start, "\x1b]133;D;55\x07"),
    ] {
        let bytes = format!("{prefix}{completion}{witness}\r\n");
        expected.extend_from_slice(bytes.as_bytes());
        packets.insert(witness.to_owned(), Value::String(bytes));
    }
    fs::write(
        state.path().join("commands.json"),
        serde_json::to_vec(&packets).unwrap(),
    )
    .unwrap();
    drive_mixed_gui("command-finish-ui.ps1", &ssh, state.path());
    expected.extend_from_slice(b"ssh-resumed");
    assert_eq!(fs::read(trace).unwrap(), expected);
    assert_eq!(opens.load(Ordering::Relaxed), 1, "one live shell channel");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "enables PowerShell shell integration in Settings and observes a real command beside SSH"]
async fn native_powershell_shell_integration_records_history_and_completion() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let command = format!("inspect-history {} window-remote-needle", "s".repeat(132));
    fs::create_dir(remote.path().join("remote history start")).unwrap();
    fs::create_dir(remote.path().join("remote history start/reports")).unwrap();
    fs::write(
        remote
            .path()
            .join("remote history start/reports/nested.txt"),
        b"nested report",
    )
    .unwrap();
    fs::write(
        remote.path().join("remote history start/history-proof"),
        b"original folder",
    )
    .unwrap();
    let encoded =
        percent_encoding::utf8_percent_encode(&command, percent_encoding::NON_ALPHANUMERIC);
    let padding = "background log line\r\n".repeat(480);
    fs::write(
        remote.path().join("copy-history.vt"),
        format!(
            "\x1b]7;file://127.0.0.1/remote%20history%20start\x07\x1b]133;A\x07$ \x1b]133;B\x07short display\r\n\x1b]133;C;cmdline_url={encoded}\x07{padding}remote result [42]\r\n\x1b]7;file://127.0.0.1/changed\x07\x1b]133;D;8\x07history ready\r\n"
        ),
    )
    .unwrap();
    drive_mixed_gui("powershell-integration-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(trace).unwrap(), b"neighbor-ok");
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one SSH shell and its SFTP subsystem"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens the reported PowerShell folder and reveals a diagnostic file beside a live SSH pane"]
async fn native_local_path_hint_selects_the_file_in_explorer() {
    run_palette_fixture("reveal-local-path-ui.ps1", b"ssh-neighbor-ok", None).await;
}

#[test]
#[ignore = "saves a live Windows PowerShell project, preserves its PID and reopens its original folder"]
fn native_saving_a_local_project_profile_keeps_the_running_shell() {
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    drive_gui("save-live-local-profile-ui.ps1", state.path());
}

#[test]
#[ignore = "checks local shell launch fields, validation, cancel and the fixed save bar at a small window size"]
fn native_local_profile_setup_keeps_save_and_feedback_visible() {
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    drive_gui("local-profile-setup-ui.ps1", state.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "duplicates, deletes and restores PowerShell profiles while SSH and a copied shell stay live"]
async fn native_local_profile_copy_delete_and_restore_defaults() {
    run_palette_fixture("local-profile-actions-ui.ps1", b"profile-actions-ok", None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps an open native tab menu actionable through SSH progress repaints"]
async fn native_open_caret_keeps_its_settings_item_while_the_header_repaints() {
    let mut expected = Vec::new();
    for percent in [20, 40, 60, 80] {
        expected.extend(format!("\x1b]9;4;1;{percent}\x07").bytes());
    }
    run_palette_fixture("caret-repaint-ui.ps1", &expected, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "zooms text in one split, preserves the adjacent shell and captures the adjusted font"]
async fn native_pane_text_size_preserves_the_neighbor_and_screenshot_grid() {
    run_palette_fixture("pane-text-size-ui.ps1", b"", None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "edits both profile types and checks native grid, pane reset and PNG over SSH and PowerShell"]
async fn native_profile_text_size_is_used_by_new_panes() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_connections(false, 3).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("profile-text-size-ui.ps1", &ssh, state.path());
    assert!(fs::read(trace).unwrap().is_empty());
    assert_eq!(opens.load(Ordering::Relaxed), 3);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens Files, Find, Commands, pane layout and Settings from native title-bar controls"]
async fn native_title_tools_follow_the_active_ssh_and_powershell_panes() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    fs::write(remote.path().join("title-tools.txt"), []).unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("title-tools-ui.ps1", &ssh, state.path());
    assert!(fs::read(trace).unwrap().is_empty());
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "one SSH shell and SFTP"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "switches between differently sized SSH and PowerShell profiles and checks launch placement"]
async fn native_window_placement_can_stay_fixed_across_profile_switches() {
    // All three launches need a real session, especially the one opening Health.
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 3).await else {
        unreachable!()
    };
    capture_process_fixture(remote.path());
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("tab-placement-ui.ps1", &ssh, state.path());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "browses mixed split panes in a background tab and preserves zoom and the original shells"]
async fn native_tab_sidebar_selects_zoomed_background_split_panes() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let folder = remote.path().join("srv/Build Logs");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("folder-witness.txt"), b"ready").unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::create_dir(state.path().join("data")).unwrap();
    drive_mixed_gui("tab-sidebar-panes-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1, "SSH logins");
    assert_eq!(channels.load(Ordering::Relaxed), 2, "shell and SFTP");
    assert_eq!(
        fs::read(trace).unwrap(),
        b"\x1b]7;file://127.0.0.1/srv/Build%20Logs\x07folder-ready\r\nsidebar-ssh/"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks the optional tab sidebar, keyboard focus and narrow-window fallback"]
async fn native_tab_sidebar_keeps_ssh_and_local_sessions_in_sync_with_the_strip() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("tab-sidebar-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(trace).unwrap(), b"sidebar-focus");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "selects tabs at opposite ends of an overflowing native title strip"]
async fn native_tab_search_reveals_the_selected_header_in_an_overflowing_strip() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    // Keep the resize messages from interleaving with the final typing
    // check. The test still verifies the UI selection, echo and SSH bytes.
    fs::write(remote.path().join("quiet-resize"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("tab-overflow-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(trace).unwrap(), b"still-focused");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses the native context menu to manage and bulk-close tabs around a background anchor"]
async fn native_tab_header_menu_targets_the_clicked_background_tab() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("tab-header-context-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(trace).unwrap(), b"\x1b]7;file://127.0.0.1/srv/Build%20Logs\x07folder-ready\r\n\x1b]7;file://foreign.invalid/srv/no\x07foreign-ready\r\nstill-in-ssh-after-close-right");
    assert_eq!(channels.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reorders saved SSH and local profiles in Settings and launches them from the native menu"]
async fn native_profile_order_survives_restart_and_launches_the_selected_backend() {
    run_palette_fixture("profile-order-ui.ps1", b"ordered-ssh", None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "searches native profiles for tabs and splits and revalidates the offered SSH endpoint"]
async fn native_profile_finder_matches_address_and_opens_ssh_and_powershell() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), _remote, channels, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    for number in 1..=18 {
        let label = format!("Fleet {number:02}");
        profiles.insert(
            label,
            json!({"host":format!("fleet-{number:02}.invalid"),"user":"ops","auth":"none"}),
        );
    }
    profiles.get_mut("Fleet 02").unwrap()["proxy_jump"] = json!([
        {"host":"entry.invalid", "user":"hop", "auth":"none"},
        {"host":"bastion.invalid", "user":"relay", "auth":"none"}
    ]);
    // A port can end in 01 even when the profile name doesn't. Include one
    // deterministically instead of relying on the loopback port assignment.
    profiles.get_mut("Fleet 03").unwrap()["port"] = json!(50001);
    profiles.get_mut("Fleet 04").unwrap()["user"] = json!("operator:fixture-hidden");
    profiles.insert("Fleet North".into(), serde_json::to_value(ssh).unwrap());
    profiles.insert(
        "Palette PowerShell".into(),
        json!({"backend":"local","executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}),
    );
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":profiles})).unwrap(),
    )
    .unwrap();

    drive_gui("profile-finder-ui.ps1", state.path());
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "only the two selected SSH shells"
    );
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        3,
        "two shells and one saved SSH sign-in test"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "verifies per-profile scrollback retention across a live SSH tab and two PowerShell processes"]
async fn native_profile_scrollback_limits_apply_to_new_panes_and_preserve_live_history() {
    let mut history = String::new();
    for row in 0..180 {
        history.push_str(&format!("ssh-row-{row:03}\r\n"));
    }
    history.push_str("ssh-history-ready\r\n");
    run_palette_fixture(
        "profile-scrollback-ui.ps1",
        b"history-focus-ok",
        Some(&history),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "clears only the focused SSH pane's retained history in a mixed SSH and PowerShell split"]
async fn native_clear_scrollback_preserves_the_ssh_prompt_and_neighboring_powershell_history() {
    let mut history = String::from("ssh-archived-order\r\n");
    for row in 0..140 {
        history.push_str(&format!("ssh-history-{row:03}\r\n"));
    }
    history.push_str("ssh-history-ready\r\n");
    run_palette_fixture(
        "clear-scrollback-ui.ps1",
        b"\x1b[?1049h\x1b[Halt-pilot\x1b[?1049l\r\nlive-heading\r\n\x1b]133;A\x07pilot> \x1b]133;B\x07status",
        Some(&history),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "locks, unlocks, and broadcasts input in a live SSH and PowerShell split through the native UI"]
async fn native_read_only_input_is_per_pane_in_a_mixed_split() {
    run_palette_fixture(
        "read-only-pane-ui.ps1",
        b"resumed'fanout-' + (40+7)\rraw-only",
        None,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "edits saved commands and inserts them into SSH and PowerShell through the native palette"]
async fn native_saved_commands_insert_into_the_focused_shell() {
    run_palette_fixture(
        "saved-commands-ui.ps1",
        b"\x1b[200~'saved-' + (40+7)\x1b[201~",
        Some("\x1b[?2004hcommand-fixture-ready\r\n"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "searches wrapped SSH history with native regex Find and resumes typing in both panes"]
async fn native_regex_find_in_mixed_panes_keeps_search_input_off_the_wire() {
    // Keep each boundary identifiable without requiring a giant scrollback.
    // All the old CaseOne searches leave the viewport beyond these matches.
    let mut history = String::new();
    for index in 1..=20_003 {
        if matches!(index, 1 | 10_000..=10_003 | 20_003) {
            history.push_str(&format!("\r\nQ{index}\r\n"));
        } else {
            history.push('Q');
            if index % 40 == 0 {
                history.push_str("\r\n");
            }
        }
    }
    let filler = "x".repeat(360);
    history.push_str(&format!(
        "CaseOne-start{filler}-End-17\r\nCaseOne-start{filler}-End-29\r\ncaseone-start{filler}-end-31\r\n"
    ));
    for row in 0..180 {
        history.push_str(&format!("scrollback filler {row}\r\n"));
    }
    history.push_str("find-fixture-ready\r\n");
    run_palette_fixture(
        "regex-find-ui.ps1",
        b"find-ssh-resumed\x1bOR",
        Some(&history),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens real Find from an accessible or keyboard selection in a mixed SSH and PowerShell window"]
async fn native_find_from_selected_text_uses_a_literal_and_keeps_input_on_the_original_pane() {
    let tail = "n".repeat(100);
    let needle = format!("Issue.[雪]+/{tail}/end!");
    let history = format!(
        "\x1b[H\x1b[2J\x1b[3JKEY[42]\r\n\x1b]133;C\x07previous token\r\npreviews token\r\n\x1b]133;D;1\x07hard-line-first\r\nhard-line-second\r\n\
        {needle}\r\n{needle}\r\nissue.[雪]+/{tail}/end!\r\nIssueX雪雪/{tail}/end!\r\nselect-find-ready\r\n"
    );
    run_palette_fixture(
        "find-selected-text-ui.ps1",
        b"selected-find-shell-ok",
        Some(&history),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "review selected SSH scrollback matches and return to Find without sending input"]
async fn native_find_review_keeps_matching_lines_private_until_approval() {
    let history = format!(
        "prior sample A\r\nprior sample B\r\nwarn first WARN\r\n{}warn second \x1b[8msecret\x1b[28m end\r\nprivate-neighbor\r\nfind-ready\r\n",
        "other private rows\r\n".repeat(80)
    );
    run_palette_fixture("find-analysis-ui.ps1", b"", Some(&history)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "finds offscreen text across SSH and PowerShell tabs and checks both viewports and local Find state"]
async fn native_find_in_all_panes_preserves_views_and_reveals_the_chosen_ssh_match() {
    let mut history = String::new();
    for row in 0..280 {
        let content = match row {
            12 => "ssh-first Fleet.Target north".into(),
            105 => "ssh-second FLEET.TARGET south".into(),
            198 => "ssh-prior-anchor".into(),
            _ => format!("SSH history row {row}"),
        };
        history.push_str(&content);
        history.push_str("\r\n");
    }
    history.push_str("ssh-window-search-ready\r\n");
    run_palette_fixture("find-all-panes-ui.ps1", b"global-ssh-ok", Some(&history)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares only filtered lines across SSH and PowerShell without clipboard writes"]
async fn native_find_compares_filtered_lines_across_ssh_and_powershell() {
    let history = format!(
        "result=ssh-before\x1b[8mhidden-field\x1b[28m\r\n{}result=ssh-end\r\nssh-ready\r\n",
        "outside-filter\r\n".repeat(75)
    );
    run_palette_fixture("find-compare-ui.ps1", b"", Some(&history)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares retained SSH pane text with a PowerShell pane without touching the clipboard"]
async fn native_compare_pane_text_captures_only_the_chosen_snapshots() {
    run_palette_fixture(
        "pane-text-comparison-ui.ps1",
        b"\x1b[2J\x1b[Hchanged-after-capture\x1b[2J\x1b[Hupdated-peer\x1b[2J\x1b[H",
        Some("build=ssh-before\r\n\x1b[8mhidden-field\x1b[28m\r\nend-of-ssh"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "selects SSH scrollback for local comparisons with keyboard and UI Automation"]
async fn native_compare_selected_pane_text_reads_retained_rows_and_keeps_keys_local() {
    let mut history = String::from("\x1b[2J\x1b[H\x1b[3Jfirst-retained\r\n");
    for row in 0..80 {
        history.push_str(&format!("retained row {row}\r\n"));
    }
    history
        .push_str("left-value\r\n\x1b[8mconcealed-field\x1b[28m\r\nright-value\r\nselected-ready");
    run_palette_fixture(
        "pane-selected-text-ui.ps1",
        b"comparison-done",
        Some(&history),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "saves a selection, frozen viewport and pinned reference without using the clipboard"]
async fn native_save_pane_text_freezes_the_chosen_text_before_opening_the_dialog() {
    let mut history = String::from("outside-viewport\r\n");
    for row in 0..48 {
        history.push_str(&format!("row {row}\r\n"));
    }
    history.push_str("choose-this-part\r\nleft\x1b[8msecret\x1b[28mright\r\nready-to-save");
    run_palette_fixture(
        "save-pane-text-ui.ps1",
        b"\x1b[2J\x1b[Hafter-opening",
        Some(&history),
    )
    .await;
}

async fn run_palette_fixture(script: &str, expected_input: &[u8], history: Option<&str>) {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    if script == "find-scrollbar-marks-ui.ps1" {
        // Toggling broadcast resizes the grid. Keep the OSC 133 prompt at the cursor.
        fs::write(remote.path().join("quiet-resize"), []).unwrap();
        // Append real output during each Find without injecting terminal input.
        for suffix in ["", "-start"] {
            let gate = remote.path().join(format!("hold-shell-output{suffix}"));
            fs::write(&gate, []).unwrap();
            fs::write(
                remote.path().join(format!("deferred-output{suffix}.vt")),
                format!("\r\nfind-append{suffix}-ready"),
            )
            .unwrap();
            fs::write(
                state.path().join(format!("find-gate{suffix}")),
                gate.to_str().unwrap(),
            )
            .unwrap();
        }
    }
    if matches!(
        script,
        "save-pane-text-ui.ps1" | "scrollback-bookmark-ui.ps1"
    ) {
        let gate = remote.path().join("hold-shell-output");
        fs::write(&gate, []).unwrap();
        fs::write(
            remote.path().join("deferred-output.vt"),
            b"\r\nafter-reader",
        )
        .unwrap();
        fs::write(state.path().join("reader-gate"), gate.to_str().unwrap()).unwrap();
    }
    if let Some(history) = history {
        fs::write(remote.path().join("copy-history.vt"), history).unwrap();
    }
    drive_mixed_gui(script, &ssh, state.path());
    assert_eq!(fs::read(trace).unwrap(), expected_input);
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares timestamped SSH output, follows up across groups and checks an exit-only change"]
async fn native_ssh_group_compares_timestamped_runs() {
    use in_band_resize::Wire;
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, hour) in [("East", 10), ("West", 11), ("North", 12)] {
        let (wire, mut received) = tokio::sync::mpsc::unbounded_channel();
        let (Source::Ssh(ssh), root, opens, server) =
            fixture_with_wire(false, 1, Arc::default(), Some(wire)).await
        else {
            unreachable!()
        };
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        let (sent, trace) = tokio::sync::mpsc::unbounded_channel();
        let responder = tokio::spawn(async move {
            let prompt = format!("\x1b]133;A\x07{name}$ \x1b]133;B\x07");
            let mut peer = None;
            while let Some(message) = received.recv().await {
                match message {
                    Wire::Shell(id, handle) => {
                        handle.data(id, prompt.clone().into_bytes()).await.unwrap();
                        peer = Some(handle);
                    }
                    Wire::Window(..) => {}
                    Wire::Input(id, bytes) => {
                        sent.send(bytes.clone()).unwrap();
                        let line = std::str::from_utf8(&bytes).unwrap().trim_end_matches('\r');
                        let minute = if line == "first" { 1 } else { 2 };
                        let code = if name == "West" && line == "second" {
                            17
                        } else {
                            0
                        };
                        let output = format!(
                            "{line}\r\n\x1b]133;C\x07[2026-11-01T{hour}:0{minute}:00Z] ready\r\n\x1b]133;D;{code}\x07{prompt}"
                        );
                        peer.as_ref()
                            .unwrap()
                            .data(id, output.into_bytes())
                            .await
                            .unwrap();
                    }
                }
            }
        });
        peers.push((root, opens, server, responder, trace));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-group-time-comparison-ui.ps1", state.path());
    for (_root, opens, server, responder, mut trace) in peers {
        let mut observed = Vec::new();
        while let Ok(bytes) = trace.try_recv() {
            observed.extend(bytes);
        }
        assert_eq!(observed, b"first\rsecond\r");
        assert_eq!(opens.load(Ordering::Relaxed), 1);
        responder.abort();
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives a native group across two SSH endpoints and a local PowerShell tab"]
async fn native_ssh_host_group_delivers_to_selected_fresh_prompts() {
    use termwiz::escape::osc::{FinalTermSemanticPrompt, OperatingSystemCommand};

    let state = tempfile::tempdir().unwrap();
    let mut runtimes = Vec::new();
    let mut profiles = serde_json::Map::new();
    for (name, use_633) in [("East", false), ("West", true)] {
        let (wire, mut received) = tokio::sync::mpsc::unbounded_channel();
        let (Source::Ssh(ssh), root, opens, server) = fixture_with_wire(
            false,
            if use_633 { 4 } else { 2 },
            Arc::default(),
            Some(wire),
        )
        .await
        else {
            unreachable!()
        };
        let trace = Arc::new(std::sync::Mutex::new(Vec::new()));
        let peer_trace = trace.clone();
        if use_633 {
            let gate = root.path().join("hold-shell-request");
            fs::write(&gate, b"").unwrap();
            fs::write(
                state.path().join("west-shell-gate-path"),
                gate.to_string_lossy().as_bytes(),
            )
            .unwrap();
        }
        let release_preview = state.path().join("release-west-preview");
        let release_paused = state.path().join("release-west-paused");
        let release_away = state.path().join("release-west-away");
        let release_slow = state.path().join("release-west-result");
        let release_recording = state.path().join("release-record-fast");
        let release_capped_recording = state.path().join("release-recording-at-cap");
        let responder = tokio::spawn(async move {
            use in_band_resize::Wire;
            let prompt = if use_633 {
                b"\x1b[?2004h\x1b]633;A\x07west$ \x1b]633;B\x07".as_slice()
            } else {
                b"\x1b]133;A\x07east$ \x1b]133;B\x07".as_slice()
            };
            let mut peer = None;
            let mut connections = 0;
            let mut waiting_interrupt = false;
            while let Some(message) = received.recv().await {
                match message {
                    Wire::Shell(id, handle) => {
                        connections += 1;
                        if connections == 1 || !use_633 || connections == 3 {
                            handle.data(id, prompt).await.unwrap();
                        }
                        peer = Some(handle);
                    }
                    Wire::Window(..) => {}
                    Wire::Input(id, bytes) => {
                        peer_trace.lock().unwrap().extend_from_slice(&bytes);
                        let handle = peer.as_ref().unwrap();
                        let response = match bytes.as_slice() {
                            b"part" => b"part".to_vec(),
                            b"\x04" => {
                                handle.exit_status_request(id, 23).await.unwrap();
                                handle.eof(id).await.unwrap();
                                handle.close(id).await.unwrap();
                                continue;
                            }
                            b"\x03" => {
                                assert!(
                                    waiting_interrupt,
                                    "Ctrl+C arrived outside an interrupt test command"
                                );
                                waiting_interrupt = false;
                                let finish = if use_633 {
                                    b"west interrupted\r\n\x1b]633;D;130\x07".as_slice()
                                } else {
                                    b"east interrupted\r\n\x1b]133;D;130\x07".as_slice()
                                };
                                [finish, prompt].concat()
                            }
                            b"alt" => b"\x1b[?1049h\x1b[Halternate-proof".to_vec(),
                            b"prompt" => [b"\x1b[?1049l\r\n".as_slice(), prompt].concat(),
                            b"drop" => {
                                handle
                                    .disconnect(
                                        russh::Disconnect::ByApplication,
                                        "test reconnect".into(),
                                        "en".into(),
                                    )
                                    .await
                                    .unwrap();
                                continue;
                            }
                            ordinary if ordinary.ends_with(b"\r") => {
                                let line = ordinary.strip_suffix(b"\r").unwrap();
                                let line = if use_633 {
                                    line.strip_prefix(b"\x1b[200~")
                                        .unwrap()
                                        .strip_suffix(b"\x1b[201~")
                                        .unwrap()
                                } else {
                                    line
                                };
                                let line = std::str::from_utf8(line).unwrap();
                                if matches!(line, "interrupt-pair" | "interrupt-both") {
                                    assert!(!waiting_interrupt);
                                    waiting_interrupt = true;
                                    let start = if use_633 {
                                        format!("\r\n\x1b]633;E;{line}\x07\x1b]633;C\x07")
                                    } else {
                                        format!("{line}\r\n\x1b]133;C\x07")
                                    };
                                    handle.data(id, start.into_bytes()).await.unwrap();
                                    continue;
                                }
                                if use_633 && line == "both" {
                                    handle
                                        .data(
                                            id,
                                            b"\r\n\x1b]633;E;both\x07\x1b]633;C\x07".as_slice(),
                                        )
                                        .await
                                        .unwrap();
                                    let finish = [
                                        b"west-accepted both\r\n\x1b]633;D;17\x07".as_slice(),
                                        prompt,
                                    ]
                                    .concat();
                                    let preview_gate = release_preview.clone();
                                    let paused_gate = release_paused.clone();
                                    let away_gate = release_away.clone();
                                    let gate = release_slow.clone();
                                    let handle = handle.clone();
                                    tokio::spawn(async move {
                                        for (gate, text) in [
                                            (preview_gate, b"west live first\r\n".as_slice()),
                                            (paused_gate, b"west while paused\r\n".as_slice()),
                                            (away_gate, b"west while away\r\n".as_slice()),
                                            (gate, finish.as_slice()),
                                        ] {
                                            while !gate.is_file() {
                                                tokio::time::sleep(Duration::from_millis(20)).await;
                                            }
                                            if handle.data(id, text.to_vec()).await.is_err() {
                                                break;
                                            }
                                        }
                                    });
                                    continue;
                                }
                                if use_633 && line == "record-fast" {
                                    let output = format!(
                                        "\r\n\x1b]633;E;record-fast\x07\x1b]633;C\x07{}\r\nwest record tail\x1b]633;D;17\x07\r\n",
                                        recording_burst("west")
                                    );
                                    let response = [output.as_bytes(), prompt].concat();
                                    let gate = release_recording.clone();
                                    let handle = handle.clone();
                                    tokio::spawn(async move {
                                        while !gate.is_file() {
                                            tokio::time::sleep(Duration::from_millis(20)).await;
                                        }
                                        let _ = handle.data(id, response).await;
                                    });
                                    continue;
                                }
                                if !use_633 && line == "record-at-limit" {
                                    handle
                                        .data(
                                            id,
                                            b"record-at-limit\r\n\x1b]133;C\x07capped recording first line\r\n"
                                                .as_slice(),
                                        )
                                        .await
                                        .unwrap();
                                    let padding = "x".repeat(768);
                                    for batch in 0..4 {
                                        let output = (batch * 16..(batch + 1) * 16)
                                            .map(|row| format!("capped row {row:02} {padding}\r\n"))
                                            .collect::<String>();
                                        handle.data(id, output.into_bytes()).await.unwrap();
                                    }
                                    handle
                                        .data(id, b"capped recording omitted tail\r\n".as_slice())
                                        .await
                                        .unwrap();
                                    let gate = release_capped_recording.clone();
                                    let handle = handle.clone();
                                    tokio::spawn(async move {
                                        while !gate.is_file() {
                                            tokio::time::sleep(Duration::from_millis(20)).await;
                                        }
                                        let response =
                                            [b"\x1b]133;D;7\x07".as_slice(), prompt].concat();
                                        let _ = handle.data(id, response).await;
                                    });
                                    continue;
                                }
                                let complete = if use_633 {
                                    let (output, code) = match line {
                                        "shared-status" => ("fleet-status-ok".to_owned(), 0),
                                        _ => (format!("west-accepted {line}"), 17),
                                    };
                                    format!(
                                        "\r\n\x1b]633;C\x07{output}\r\n\x1b]633;E;{line}\x07\x1b]633;D;{code}\x07"
                                    )
                                } else {
                                    let details = if line == "while-slow" {
                                        format!(
                                            "{}east-report-tail\r\n",
                                            "east-report-line\r\n".repeat(35)
                                        )
                                    } else {
                                        String::new()
                                    };
                                    let output = match line {
                                        "shared-status" => "fleet-status-ok".into(),
                                        "record-fast" => recording_burst("east"),
                                        _ => format!("east-accepted {line}"),
                                    };
                                    let start = if line.starts_with("check-expected ") {
                                        // Report the exact line independently of the terminal's visible echo.
                                        OperatingSystemCommand::FinalTermSemanticPrompt(
                                            FinalTermSemanticPrompt::MarkEndOfInputAndStartOfOutput {
                                                aid: None,
                                                command: Some(line.into()),
                                            },
                                        )
                                        .to_string()
                                    } else {
                                        "\x1b]133;C\x07".into()
                                    };
                                    format!(
                                        "{line}\r\n{start}{output}\r\n{details}\x1b]133;D;0\x07"
                                    )
                                };
                                [complete.as_bytes(), prompt].concat()
                            }
                            _ => continue,
                        };
                        handle.data(id, response).await.unwrap();
                    }
                }
            }
        });
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        runtimes.push((root, opens, server, responder, trace));
    }
    profiles.insert(
        "Local witness".into(),
        json!({
            "backend":"local", "executable":"powershell.exe", "args":["-NoProfile","-NoLogo"]
        }),
    );
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-ui.ps1", state.path());
    let expected: [&[u8]; 2] = [
        b"one\rboth\rwhile-slow\rwhile-edit\rwhile-alt\rwhile-reconnecting\rafter-reconnect\rinterrupt-pair\r\x03interrupt-both\r\x03\x04shared-status\rrecord-fast\rrecord-one\rcheck-expected invisible=\xe2\x80\x8b\xe2\x81\xa0 literal=\\u{200b}\rcheck-each-host\rcli-expect\rrecord-at-limit\r",
        b"\x1b[200~both\x1b[201~\rpartaltpromptdropprompt\x1b[200~after-reconnect\x1b[201~\r\x1b[200~interrupt-pair\x1b[201~\r\x03\x1b[200~interrupt-both\x1b[201~\r\x03\x1b[200~after-reconnect-review invisible=\xe2\x80\x8b\xe2\x81\xa0 literal=\\u{200b}\x1b[201~\r\x1b[200~show  fleet-health\x1b[201~\r\x1b[200~snapshot  status\x1b[201~\r\x04\x1b[200~snapshot  status\x1b[201~\r\x1b[200~shared-status\x1b[201~\r\x1b[200~record-fast\x1b[201~\raltprompt\x1b[200~check-each-host\x1b[201~\raltprompt\x1b[200~cli-only  west\x1b[201~\r\x1b[200~cli-expect\x1b[201~\r",
    ];
    for (index, (_, opens, server, responder, trace)) in runtimes.into_iter().enumerate() {
        assert_eq!(
            opens.load(Ordering::Relaxed),
            if index == 0 { 2 } else { 4 }
        );
        assert_eq!(
            *trace.lock().unwrap(),
            expected[index],
            "host index {index}"
        );
        responder.abort();
        server.abort();
    }
}

fn recording_burst(host: &str) -> String {
    (0..80)
        .map(|index| format!("{host} record row {index:02}"))
        .collect::<Vec<_>>()
        .join("\r\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "unlocks a native OpenSSH key and verifies scoped opt-in reconnect reuse"]
async fn native_encrypted_ssh_identity_can_retry_cancel_and_unlock() {
    use russh::keys::{Algorithm, PrivateKey, ssh_key::LineEnding};

    let (Source::Ssh(mut ssh), remote, opens, server) = fixture_connections(false, 6).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    fs::write(
        remote.path().join("authorized-key"),
        key.public_key().to_openssh().unwrap(),
    )
    .unwrap();
    fs::write(remote.path().join("disconnect-on-eot"), []).unwrap();
    let identity = state.path().join("fixture-key.ed25519");
    for (path, passphrase) in [
        (identity.clone(), "ui-fixture-passphrase"),
        (
            state.path().join("rotated-key.ed25519"),
            "ui-rotated-passphrase",
        ),
    ] {
        let encrypted = key.encrypt(&mut rand::rng(), passphrase).unwrap();
        fs::write(
            path,
            encrypted.to_openssh(LineEnding::LF).unwrap().as_bytes(),
        )
        .unwrap();
    }
    ssh.authentication = Authentication::identity(identity, None);
    ssh.player.reconnect = true;

    drive_mixed_gui("ssh-identity-passphrase-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 3);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews two real SSH prompts from a named native host group"]
async fn native_ssh_host_group_opens_filtered_authentication_prompts() {
    check_ssh_prompt_review("ssh-host-group-prompts-ui.ps1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "finds private SSH prompts behind PowerShell and opens only the selected dialog"]
async fn native_ssh_prompt_picker_tracks_background_logins_without_answering() {
    check_ssh_prompt_review("ssh-prompt-picker-ui.ps1").await;
}

async fn check_ssh_prompt_review(script: &str) {
    let state = tempfile::tempdir().unwrap();
    let (Source::Ssh(mut trust), _trust_root, trust_opens, trust_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    trust.host_key = None;
    trust.player.reconnect = false;
    trust.host_key_alias = Some(format!(
        "w11term-native-{}.invalid",
        state.path().file_name().unwrap().to_string_lossy()
    ));
    let (Source::Ssh(mut login), _login_root, login_opens, login_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    login.authentication = Authentication::Password;
    login.player.reconnect = false;
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": {"Trust host": trust, "Password host": login,
                "Local shell": {"backend":"local","executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}},
            "ssh_host_groups": {"Prompt review": ["Trust host", "Password host"]},
        }))
        .unwrap(),
    )
    .unwrap();

    drive_gui(script, state.path());
    assert_eq!(trust_opens.load(Ordering::Relaxed), 0);
    assert_eq!(login_opens.load(Ordering::Relaxed), 0);
    trust_server.abort();
    login_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "stops and closes selected SSH panes from the Windows roster"]
async fn native_ssh_host_group_stops_selected_pending_attempts() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, attempts, pending) in [
        ("Pending East", 3, true),
        ("Pending West", 1, true),
        ("Live shell", 1, false),
    ] {
        let accepted = Arc::new(AtomicUsize::new(0));
        let (Source::Ssh(mut ssh), root, opens, server) =
            fixture_counting_accepts(false, attempts + 1, accepted.clone()).await
        else {
            unreachable!()
        };
        if name == "Pending East" {
            ssh.authentication = Authentication::Password;
        } else if name == "Pending West" {
            ssh.host_key = None;
            ssh.host_key_alias = Some(format!(
                "w11term-stop-{}.invalid",
                state.path().file_name().unwrap().to_string_lossy()
            ));
        }
        ssh.player.reconnect = true;
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, attempts, pending, accepted, root, opens, server));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": {"Stop attempts": ["Pending East", "Pending West", "Live shell"]},
        }))
        .unwrap(),
    )
    .unwrap();

    drive_gui("ssh-host-group-stop-ui.ps1", state.path());
    for (name, attempts, pending, accepted, _root, opens, server) in peers {
        assert_eq!(accepted.load(Ordering::Relaxed), attempts, "{name}");
        assert_eq!(
            opens.load(Ordering::Relaxed),
            usize::from(!pending),
            "{name}"
        );
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews and disconnects selected SSH shells in a Windows roster"]
async fn native_ssh_host_group_disconnects_reviewed_shells_and_keeps_panes() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, launches) in [("Fleet East", 3), ("Fleet West", 2), ("Witness", 1)] {
        let (Source::Ssh(ssh), root, opens, server) = fixture_connections(false, launches).await
        else {
            unreachable!()
        };
        fs::write(root.path().join("exit-on-eot"), b"").unwrap();
        if name == "Fleet East" {
            let scrollback: String = (0..64)
                .map(|line| format!("east history {line:02}\r\n"))
                .collect();
            fs::write(root.path().join("copy-history.vt"), scrollback).unwrap();
        }
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, opens, launches, server));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": {"Disconnect review": ["Fleet East", "Fleet West", "Witness"]},
        }))
        .unwrap(),
    )
    .unwrap();

    drive_gui("ssh-host-group-disconnect-ui.ps1", state.path());
    for (name, _root, opens, launches, server) in peers {
        assert_eq!(opens.load(Ordering::Relaxed), launches, "{name}");
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks reviewed rank, shell syntax and prompt scope on the native SSH group tab"]
async fn native_ssh_host_group_exports_ranked_variables() {
    use in_band_resize::Wire;

    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    for name in ["Fleet East", "Fleet West", "Witness"] {
        let (wire, mut received) = tokio::sync::mpsc::unbounded_channel();
        let (Source::Ssh(ssh), root, opens, server) =
            fixture_with_wire(false, 1, Arc::default(), Some(wire)).await
        else {
            unreachable!()
        };
        let trace = Arc::new(std::sync::Mutex::new(Vec::new()));
        let inputs = trace.clone();
        let peer = tokio::spawn(async move {
            let prompt = b"\x1b]133;A\x07fleet$ \x1b]133;B\x07";
            let mut handle = None;
            while let Some(message) = received.recv().await {
                match message {
                    Wire::Shell(id, peer) => {
                        peer.data(id, prompt.as_slice()).await.unwrap();
                        handle = Some(peer);
                    }
                    Wire::Window(..) => {}
                    Wire::Input(id, bytes) => {
                        let response = match bytes.as_slice() {
                            b"alt" => b"\x1b[?1049h\x1b[Halternate-proof".to_vec(),
                            b"prompt" => [b"\x1b[?1049l\r\n".as_slice(), prompt].concat(),
                            line if line.ends_with(b"\r") => [
                                line.strip_suffix(b"\r").unwrap(),
                                b"\r\n\x1b]133;C\x07variables-set\r\n\x1b]133;D;0\x07",
                                prompt,
                            ]
                            .concat(),
                            _ => panic!("unexpected input on {name}: {bytes:?}"),
                        };
                        inputs.lock().unwrap().push(bytes);
                        handle.as_ref().unwrap().data(id, response).await.unwrap();
                    }
                }
            }
        });
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, opens, server, peer, trace));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-environment-ui.ps1", state.path());

    for (rank, (name, _root, opens, server, peer, trace)) in peers.into_iter().enumerate() {
        assert_eq!(opens.load(Ordering::Relaxed), 1);
        let mut expected = Vec::new();
        if rank == 1 {
            expected.extend([b"alt".to_vec(), b"prompt".to_vec()]);
        }
        if rank < 2 {
            expected.extend([
                format!(
                    "export POLYSH_NR_SHELLS=2 POLYSH_RANK={rank} POLYSH_NAME='127.0.0.1' POLYSH_DISPLAY_NAME='{name}'\r"
                ).into_bytes(),
                format!(
                    "set -gx POLYSH_NR_SHELLS 2 && set -gx POLYSH_RANK {rank} && set -gx POLYSH_NAME '127.0.0.1' && set -gx POLYSH_DISPLAY_NAME '{name}'\r"
                ).into_bytes(),
            ]);
        }
        assert_eq!(*trace.lock().unwrap(), expected, "{name}");
        peer.abort();
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives two simultaneous native SSH group tabs and their independent live rosters"]
async fn native_ssh_host_group_tabs_keep_live_scopes_independent() {
    use in_band_resize::Wire;

    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    for name in ["East", "West", "North"] {
        let (wire, mut received) = tokio::sync::mpsc::unbounded_channel();
        let (Source::Ssh(ssh), root, opens, server) =
            fixture_with_wire(false, 1, Arc::default(), Some(wire)).await
        else {
            unreachable!()
        };
        let input = Arc::new(std::sync::Mutex::new(Vec::new()));
        let trace = input.clone();
        let release = state.path().join("release-east");
        let release_shared = state.path().join("release-shared");
        let responder = tokio::spawn(async move {
            let prompt = b"\x1b]133;A\x07fixture$ \x1b]133;B\x07";
            let mut peer = None;
            while let Some(event) = received.recv().await {
                match event {
                    Wire::Shell(id, handle) => {
                        handle.data(id, prompt.as_slice()).await.unwrap();
                        peer = Some(handle);
                    }
                    Wire::Window(..) => {}
                    Wire::Input(id, bytes) => {
                        trace.lock().unwrap().extend_from_slice(&bytes);
                        let line = std::str::from_utf8(&bytes)
                            .unwrap()
                            .strip_suffix('\r')
                            .unwrap();
                        let handle = peer.as_ref().unwrap();
                        handle
                            .data(id, format!("{line}\r\n\x1b]133;C\x07").into_bytes())
                            .await
                            .unwrap();
                        let gate = match (name, line) {
                            ("East", _) => Some(&release),
                            ("West", "shared-probe") => Some(&release_shared),
                            _ => None,
                        };
                        if let Some(release) = gate {
                            while !release.is_file() {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                        }
                        let end = format!("{name} finished {line}\r\n\x1b]133;D;0\x07");
                        handle
                            .data(id, [end.as_bytes(), prompt.as_slice()].concat())
                            .await
                            .unwrap();
                    }
                }
            }
        });
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, opens, server, responder, input));
    }
    let mut lab = Vec::new();
    for index in 1..=28 {
        let name = format!("Lab {index:02}");
        let mut profile = profiles["East"].clone();
        profile["host"] = json!("catalog-only.test");
        profile["port"] = json!(2200 + index);
        profiles.insert(name.clone(), profile);
        lab.push(name);
    }
    lab.extend(["East", "North"].map(str::to_owned));
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": {
                "Fleet East": ["East"], "Fleet West": ["West"], "Fleet Mixed": ["East", "North"], "Fleet Lab": lab
            }
        }))
        .unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-tabs-ui.ps1", state.path());
    for (name, _root, opens, server, responder, input) in peers {
        assert_eq!(opens.load(Ordering::Relaxed), 1, "{name}");
        let expected = match name {
            "East" => b"east-probe\rreuse-probe\r".as_slice(),
            "West" => b"west-probe\rshared-probe\r".as_slice(),
            _ => b"".as_slice(),
        };
        assert_eq!(*input.lock().unwrap(), expected, "{name}");
        responder.abort();
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives the native SSH group against an appliance shell without OSC markers"]
async fn native_ssh_group_prompt_matches_fresh_appliance_output() {
    use in_band_resize::Wire;
    let state = tempfile::tempdir().unwrap();
    let (wire, mut received) = tokio::sync::mpsc::unbounded_channel();
    let (Source::Ssh(mut ssh), _root, opens, server) =
        fixture_with_wire(false, 3, Arc::default(), Some(wire)).await
    else {
        unreachable!()
    };
    ssh.group_prompt = Some("rack-[12]>>".to_owned().try_into().unwrap());
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":{"Appliance":ssh}})).unwrap(),
    )
    .unwrap();
    let (sent, mut trace) = tokio::sync::mpsc::unbounded_channel();
    let responder = tokio::spawn(async move {
        let mut peer = None;
        while let Some(message) = received.recv().await {
            match message {
                Wire::Shell(id, handle) => {
                    if peer.is_none() {
                        handle.data(id, b"rack-1>> ".as_slice()).await.unwrap();
                    }
                    peer = Some(handle);
                }
                Wire::Window(..) => {}
                Wire::Input(id, bytes) => {
                    sent.send(bytes.clone()).unwrap();
                    let handle = peer.as_ref().unwrap();
                    let response = match bytes.as_slice() {
                        b"show\r" => b"show\r\nappliance-output".as_slice(),
                        b"finish" => b"\r\nrack-2>> ".as_slice(),
                        b"redraw" => b"\r\nrack-1>> ".as_slice(),
                        b"drop" => {
                            handle
                                .disconnect(
                                    russh::Disconnect::ByApplication,
                                    "test reconnect".into(),
                                    "en".into(),
                                )
                                .await
                                .unwrap();
                            continue;
                        }
                        _ => panic!("unexpected appliance input: {bytes:?}"),
                    };
                    handle.data(id, response).await.unwrap();
                }
            }
        }
    });
    drive_gui("ssh-group-prompt-matcher-ui.ps1", state.path());
    let mut observed = Vec::new();
    while let Ok(bytes) = trace.try_recv() {
        observed.extend(bytes);
    }
    assert_eq!(
        observed,
        b"show\rfinishdropredrawfinishredrawdropfinishredrawredraw"
    );
    assert_eq!(opens.load(Ordering::Relaxed), 3);
    responder.abort();
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reopens persisted group profiles as selected SSH tabs and edits the group in WinUI"]
async fn native_saved_ssh_host_group_reopens_profiles_after_restart() {
    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    for name in ["East", "West"] {
        let (Source::Ssh(ssh), root, opens, server) = fixture_server(false).await else {
            unreachable!()
        };
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((root, opens, server));
    }
    for index in 1..=30 {
        let mut profile = profiles["East"].clone();
        profile["host"] = json!("catalog-only.test");
        profile["port"] = json!(2200 + index);
        profiles.insert(format!("Candidate {index:02}"), profile);
    }
    profiles.insert(
        "Local witness".into(),
        json!({"backend":"local", "executable":"powershell.exe", "args":["-NoProfile"]}),
    );
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":profiles, "other":17})).unwrap(),
    )
    .unwrap();
    drive_gui("saved-ssh-host-group-ui.ps1", state.path());
    for (_, opens, server) in peers {
        assert_eq!(opens.load(Ordering::Relaxed), 1);
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews one host's captured deployment findings without reopening SSH or sending a request"]
async fn native_ssh_group_reviews_captured_deployment_findings_in_analysis() {
    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    for name in ["West", "East"] {
        let (Source::Ssh(ssh), root, _, server) = fixture_server(false).await else {
            unreachable!()
        };
        let directory = root.path().join("deployment");
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("verify.txt"), name).unwrap();
        if name == "East" {
            for index in 0..66 {
                fs::write(directory.join(format!("extra-{index:02}.txt")), b"extra").unwrap();
            }
        }
        let trace = root.path().join("transfer-trace");
        fs::write(&trace, []).unwrap();
        fs::write(state.path().join(name), trace.to_str().unwrap()).unwrap();
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((root, server));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": { "Private fleet": ["West", "East"] }
        }))
        .unwrap(),
    )
    .unwrap();
    drive_gui("ssh-group-deployment-analysis-ui.ps1", state.path());
    for (_, server) in peers {
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens saved SSH groups in the background with the real CLI and WinUI"]
async fn native_cli_opens_saved_ssh_groups_without_switching_tabs() {
    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    for name in ["West", "East"] {
        let accepted = Arc::new(AtomicUsize::new(0));
        let (Source::Ssh(ssh), root, _, server) =
            fixture_counting_accepts(false, 3, accepted.clone()).await
        else {
            unreachable!()
        };
        let deployment = root.path().join("deployment");
        fs::create_dir(&deployment).unwrap();
        fs::write(
            deployment.join("verify.txt"),
            if name == "West" { b"old" } else { b"new" },
        )
        .unwrap();
        if name == "East" {
            for index in 0..66 {
                fs::write(deployment.join(format!("extra-{index:02}.txt")), b"extra").unwrap();
            }
        }
        fs::write(
            root.path().join("copy-history.vt"),
            b"\x1b]133;A\x07ready$ \x1b]133;B\x07",
        )
        .unwrap();
        let gate = root.path().join("hold-session-open");
        fs::write(&gate, b"").unwrap();
        fs::write(
            state.path().join(format!("{name}-gate")),
            gate.to_str().unwrap(),
        )
        .unwrap();
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((root, accepted, server));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": {
                "Fleet Ops": ["West", "East"],
                "Broken Ops": ["West", "not-in-catalog"],
            },
            "ssh_host_group_defaults": {
                "Fleet Ops": {"login_limit":"one", "require_all_ready":true},
            },
        }))
        .unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-cli-open-ui.ps1", state.path());
    for (_, accepted, server) in peers {
        assert_eq!(accepted.load(Ordering::Relaxed), 3);
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks failed services on selected visible SSH hosts and cancels a held refresh"]
async fn native_ssh_group_checks_failed_services() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, mode) in [
        ("Fleet West", "ok"),
        ("Fleet East", "reject"),
        ("Fleet South", "ok"),
        ("Witness", "reject"),
    ] {
        let (Source::Ssh(ssh), root, opens, server) = fixture_server(false).await else {
            unreachable!()
        };
        let unit = if name == "Fleet West" {
            capture_process_fixture(root.path());
            fs::write(root.path().join("service-details-mode"), "ok").unwrap();
            fs::write(
                root.path().join("service-details-output"),
                concat!(
                    "Id=worker@canonical.service\nNames=worker@canonical.service worker@demo.service\n",
                    "LoadState=loaded\nActiveState=failed\nSubState=failed\nResult=exit-code\n",
                ),
            )
            .unwrap();
            "worker@demo.service loaded failed failed Demo worker\n"
        } else {
            ""
        };
        fs::write(root.path().join("services-mode"), mode).unwrap();
        fs::write(
            root.path().join("failed-services-output"),
            format!("w11term-group-failed-services-v1\n{unit}end\n"),
        )
        .unwrap();
        for trace in [
            "services-trace",
            "session-channel-trace",
            "keyboard-input.bin",
        ] {
            fs::write(root.path().join(trace), []).unwrap();
        }
        fs::write(state.path().join(name), root.path().to_str().unwrap()).unwrap();
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, opens, server));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-group-failed-services-ui.ps1", state.path());

    for (name, root, opens, server) in peers {
        let trace = fs::read_to_string(root.path().join("services-trace")).unwrap();
        let reads: Vec<_> = trace
            .lines()
            .map(|line| line.split_once(' ').unwrap().0)
            .collect();
        let mut expected = vec!["failed-services"; if name == "Witness" { 0 } else { 4 }];
        if name == "Fleet West" {
            // The inspector may also start sampling Health in the background.
            expected.insert(1, "details");
        } else {
            assert_eq!(opens.load(Ordering::Relaxed), 1 + expected.len(), "{name}");
        }
        assert_eq!(reads, expected, "{name}");
        let input = fs::read(root.path().join("keyboard-input.bin")).unwrap();
        assert!(input.is_empty(), "unexpected shell input on {name}");
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks Docker on visible group hosts and inspects a restarting container by full ID"]
async fn native_ssh_group_checks_unhealthy_containers() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, mode) in [
        ("Fleet West", "ok"),
        ("Fleet East", "list-missing"),
        ("Fleet South", "list-empty"),
        ("Witness", "ok"),
    ] {
        let (Source::Ssh(ssh), root, opens, server) = fixture_server(false).await else {
            unreachable!()
        };
        // Only web needs attention. Its cleanly exited sibling shares the first 63 ID digits.
        let (id, _) = write_docker_inventory(root.path());
        if name == "Fleet West" {
            capture_process_fixture(root.path());
            fs::write(root.path().join("docker-inspect-mode"), "ok").unwrap();
            fs::write(
                root.path().join("docker-inspect"),
                json!({
                    "id": id, "name": "/web", "status": "restarting", "restarts": 7,
                    "mounts": [], "networks": [],
                })
                .to_string(),
            )
            .unwrap();
        }
        fs::write(root.path().join("docker-mode"), mode).unwrap();
        for trace in [
            "docker-trace",
            "session-channel-trace",
            "keyboard-input.bin",
        ] {
            fs::write(root.path().join(trace), []).unwrap();
        }
        fs::write(state.path().join(name), root.path().to_str().unwrap()).unwrap();
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, opens, server, id));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-group-containers-ui.ps1", state.path());

    for (name, root, opens, server, id) in peers {
        let trace = fs::read_to_string(root.path().join("docker-trace")).unwrap();
        let checks = if name == "Witness" { 0 } else { 3 };
        let lists = trace.matches("docker container ls ").count();
        assert_eq!(lists, checks, "{name}");
        if name == "Fleet West" {
            let inspect = trace.lines().nth(checks).unwrap();
            assert!(inspect.contains("docker container inspect --format "));
            assert!(inspect.ends_with(&format!(" -- {id}")));
        } else {
            assert_eq!(opens.load(Ordering::Relaxed), 1 + checks, "{name}");
        }
        let input = fs::read(root.path().join("keyboard-input.bin")).unwrap();
        assert!(input.is_empty(), "unexpected shell input on {name}");
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks the selected SSH roster over separate tool channels while a shell stays interactive"]
async fn native_ssh_group_health_reports_mixed_results_and_cancels_pending_reads() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, mode) in [
        ("Fleet West", "hold"),
        ("Fleet East", "reject"),
        ("Fleet South", "sample"),
        ("Witness", "reject"),
    ] {
        let accepted = Arc::new(AtomicUsize::new(0));
        let connections = if name == "Witness" { 1 } else { 2 };
        let (Source::Ssh(ssh), root, _, server) =
            fixture_counting_accepts(false, connections, accepted.clone()).await
        else {
            unreachable!()
        };
        fs::write(root.path().join("health-mode"), mode).unwrap();
        fs::write(root.path().join("health-trace"), b"").unwrap();
        fs::write(state.path().join(name), root.path().to_str().unwrap()).unwrap();
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, accepted, server));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-group-health-ui.ps1", state.path());

    for (name, root, accepted, server) in peers {
        let trace = fs::read_to_string(root.path().join("health-trace")).unwrap();
        let samples = trace
            .lines()
            .filter(|line| line.starts_with("probe "))
            .count();
        match name {
            "Fleet West" => assert_eq!(
                samples, 18,
                "sixteen sampling probes, one canceled GUI probe, and one timed-out CLI probe"
            ),
            "Fleet East" => assert!(
                (9..=10).contains(&samples),
                "the refused probes are reported per host"
            ),
            "Fleet South" => assert!(
                samples >= 19,
                "the sidebar and CLI collections sampled South"
            ),
            _ => assert_eq!(samples, 0, "a filtered host received a probe"),
        }
        assert_eq!(
            accepted.load(Ordering::Relaxed),
            if name == "Witness" { 1 } else { 2 },
            "the extra connection opens only for a setup host after the launch is approved"
        );
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a background rollout, checks its retained setup, and stops watching a changed roster"]
async fn native_control_opens_and_checks_retained_ssh_rollout_setup() {
    use w11term::ssh::health::group::{
        Reading,
        comparison::Limits,
        report::{Host, Report, Sort},
        rollout_setup::{self, NamedPolicy},
    };
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    let mut hosts = Vec::new();
    let now = chrono::Local::now().fixed_offset();
    let reading = Reading {
        cpu_percent: Some(10),
        memory_used: 1024,
        memory_total: 4096,
        root_space: None,
        root_inodes: None,
        uptime_seconds: 1,
        load_one_minute: 0.25,
        sampled_at: now,
    };
    for (pane, name) in [(1, "West"), (2, "East")] {
        let accepted = Arc::new(AtomicUsize::new(0));
        let connections = if name == "East" { 5 } else { 1 };
        let (Source::Ssh(ssh), root, _, server) =
            fixture_counting_accepts(false, connections, accepted.clone()).await
        else {
            unreachable!()
        };
        fs::write(root.path().join("health-mode"), b"sample").unwrap();
        if name == "East" {
            fs::write(
                state.path().join("East-gate"),
                root.path().join("hold-shell-request").to_str().unwrap(),
            )
            .unwrap();
        }
        let trace = root.path().join("health-trace");
        fs::write(&trace, b"").unwrap();
        fs::write(
            state.path().join(format!("{name}-trace")),
            trace.to_str().unwrap(),
        )
        .unwrap();
        fs::write(
            root.path().join("health-sample"),
            concat!(
                "w11term-health-v1\nuptime\t100.5\nload\t0.30\t0.30\t0.10\n",
                "cpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\nend\n"
            ),
        )
        .unwrap();
        let endpoint = w11term::diagnostic_text::ssh_endpoint(&ssh.user, &ssh.host, ssh.port);
        hosts.push(Host::new(pane, name, Some(name), &endpoint, Ok(&reading)));
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((root, accepted, server, connections));
    }
    profiles.insert("West backup".into(), profiles["West"].clone());
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({ "profiles": profiles })).unwrap(),
    )
    .unwrap();
    let report = Report::new("CLI rollout fixture", now, now, Sort::Roster, hosts);
    report
        .write(fs::File::create(state.path().join("rollout-baseline.json")).unwrap())
        .unwrap();
    let policy = NamedPolicy {
        name: "Fixture load policy".into(),
        limits: Limits {
            load_increase_thousandths: Some(125),
            ..Limits::default()
        },
    };
    rollout_setup::write(
        &report,
        policy,
        fs::File::create(state.path().join("staging rollout.json")).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-group-rollout-cli-open-ui.ps1", state.path());
    for ((root, accepted, server, connections), expected_probes) in peers.into_iter().zip([18, 34])
    {
        assert_eq!(accepted.load(Ordering::Relaxed), connections);
        assert_eq!(
            fs::read_to_string(root.path().join("health-trace"))
                .unwrap()
                .lines()
                .filter(|line| line.starts_with("probe "))
                .count(),
            expected_probes,
            "completed rounds read each included host twice. Canceling or timing out before a connection is ready sends no probes."
        );
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a saved group in a second native window and closes just its sessions"]
async fn native_saved_ssh_group_opens_in_an_independent_window() {
    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    for (name, count) in [("East", 3), ("West", 2)] {
        let (Source::Ssh(ssh), root, opens, server) = fixture_connections(false, count).await
        else {
            unreachable!()
        };
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((root, opens, server, count));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": {"Fleet":["West","East"]},
            "ssh_recipient_sets": {"Fleet":{"Canary":["East"]}},
            "ssh_host_group_defaults": {"Fleet":{"require_all_ready":true}}
        }))
        .unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-window-ui.ps1", state.path());
    for (_, opens, server, count) in peers {
        assert_eq!(opens.load(Ordering::Relaxed), count);
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reconnects reviewed failed SSH logins and rejects a stale report review"]
async fn native_ssh_group_notifies_when_watched_logins_settle() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut gates = serde_json::Map::new();
    let mut peers = Vec::new();
    for name in ["West", "East", "North"] {
        let connections = if name == "West" { 1 } else { 2 };
        let (Source::Ssh(ssh), root, opens, server) = fixture_connections(false, connections).await
        else {
            unreachable!()
        };
        let gate = root.path().join("hold-shell-request");
        fs::write(&gate, []).unwrap();
        if name != "West" {
            fs::write(root.path().join("reject-shell-request"), []).unwrap();
        }
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        gates.insert(name.into(), serde_json::to_value(gate).unwrap());
        peers.push((root, opens, server, connections));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": {"Notices":["West","East","North"]}
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("shell-gates.json"),
        serde_json::to_vec(&gates).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-login-notice-ui.ps1", state.path());
    for (_, opens, server, connections) in peers {
        assert_eq!(opens.load(Ordering::Relaxed), connections);
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "verifies manual and paced SSH rollouts, queue controls, canary approval, and notices"]
async fn native_ssh_group_bounds_parallel_commands() {
    use in_band_resize::Wire;

    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    let paced_arrivals = Arc::new(std::sync::Mutex::new(HashMap::new()));
    for name in ["West", "East", "North"] {
        let (wire, mut messages) = tokio::sync::mpsc::unbounded_channel();
        let (Source::Ssh(ssh), root, _, server) =
            fixture_with_wire(false, 1, Arc::default(), Some(wire)).await
        else {
            unreachable!()
        };
        let inputs = Arc::new(std::sync::Mutex::new(Vec::new()));
        let trace = inputs.clone();
        let fixtures = state.path().to_owned();
        let arrivals = paced_arrivals.clone();
        let responder = tokio::spawn(async move {
            let prompt = b"\x1b]133;A\x07fixture$ \x1b]133;B\x07";
            let mut peer = None;
            while let Some(wire) = messages.recv().await {
                match wire {
                    Wire::Shell(id, handle) => {
                        handle.data(id, prompt.as_slice()).await.unwrap();
                        peer = Some(handle);
                    }
                    Wire::Input(id, bytes) => {
                        trace.lock().unwrap().extend_from_slice(&bytes);
                        let input = std::str::from_utf8(&bytes).unwrap();
                        if input == "restore-prompt" {
                            peer.as_ref()
                                .unwrap()
                                .data(
                                    id,
                                    [format!("\r\n{name} restored prompt\r\n").as_bytes(), prompt]
                                        .concat(),
                                )
                                .await
                                .unwrap();
                            continue;
                        }
                        let Some(line) = input.strip_suffix('\r') else {
                            continue;
                        };
                        let paced = match line {
                            "pace" => Some("pace"),
                            "verify-pacing" => Some("verify-pacing"),
                            _ => None,
                        };
                        if let Some(command) = paced {
                            arrivals
                                .lock()
                                .unwrap()
                                .insert((command, name), std::time::Instant::now());
                        }
                        if name == "East" && line == "inspect" {
                            assert!(
                                fixtures.join("resume-inspect").is_file(),
                                "East received the command while paused"
                            );
                        }
                        if name == "West" && line.starts_with("canary-") {
                            assert_eq!(line, "canary-ok", "a failed canary reached another host");
                            assert!(
                                fixtures.join("approve-canary-ok").is_file(),
                                "West received the command without approval"
                            );
                        }
                        if name == "East" && line == "verify-override" {
                            assert!(
                                fixtures.join("approve-verify-override").is_file(),
                                "East received the override before West was approved"
                            );
                        }
                        if name == "East" && line == "verify-parallel" {
                            assert!(
                                fixtures.join("release-verify-parallel").is_file(),
                                "East received the command while the serial West slot was occupied"
                            );
                        }
                        let handle = peer.as_ref().unwrap();
                        handle
                            .data(
                                id,
                                format!("{line}\r\n\x1b]133;C\x07{name} started {line}\r\n")
                                    .into_bytes(),
                            )
                            .await
                            .unwrap();
                        if name == "West" && paced.is_none() {
                            let gate = fixtures.join(format!("release-{line}"));
                            while !gate.is_file() {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                            }
                        }
                        if name == "East" && matches!(line, "roll" | "canary-ok" | "canary-unknown")
                        {
                            let gate = fixtures.join(format!("release-east-{line}"));
                            while !gate.is_file() {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                            }
                        }
                        let status = match (name, line) {
                            (_, "halt-on-failure" | "canary-fails")
                            | ("West", "policy-stop" | "policy-continue" | "policy-canary") => {
                                ";17"
                            }
                            (_, "canary-unknown") => "",
                            _ => ";0",
                        };
                        let end = format!("{name} finished {line}\r\n\x1b]133;D{status}\x07");
                        handle
                            .data(id, [end.as_bytes(), prompt.as_slice()].concat())
                            .await
                            .unwrap();
                    }
                    Wire::Window(..) => {}
                }
            }
        });
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, server, responder, inputs));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": {"Fleet":["West","East","North"]}
        }))
        .unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-command-limit-ui.ps1", state.path());
    let arrivals = paced_arrivals.lock().unwrap();
    for (command, minimum_ms) in [("pace", 4_750), ("verify-pacing", 950)] {
        let east = arrivals[&(command, "East")];
        let west = arrivals[&(command, "West")];
        let elapsed = east.saturating_duration_since(west);
        // Allow for SSH packet delivery jitter. The queue interval has an exact unit test.
        assert!(
            elapsed >= Duration::from_millis(minimum_ms),
            "{command} reached East {elapsed:?} after West"
        );
    }
    drop(arrivals);
    for (name, _root, server, responder, inputs) in peers {
        let expected = match name {
            "West" => {
                b"roll\rkeep-first\rhalt-on-failure\rinspect\rcanary-ok\rxrestore-promptpace\rskip-middle\rdeadline\rverify-override\rverify-parallel\rverify-pacing\rverify-expiry\rpolicy-stop\rpolicy-continue\rpolicy-canary\r"
                    .as_slice()
            }
            "East" => {
                b"roll\rinspect\rcanary-ok\rcanary-fails\rcanary-unknown\rcanary-stale\rpace\rdeadline-approval\rverify-override\rverify-parallel\rverify-pacing\rpolicy-stop\rpolicy-continue\r"
            }
            _ => b"xrestore-promptskip-middle\r",
        };
        assert_eq!(inputs.lock().unwrap().as_slice(), expected, "{name}");
        responder.abort();
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "queues limited launches, bulk reconnects and imported SSH hosts"]
async fn native_reviewed_ssh_group_limits_parallel_logins() {
    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    for (name, needs_password, connections) in [
        ("Login East", true, 3),
        ("Login West", true, 3),
        ("Ready", false, 2),
        ("Imported East", true, 1),
        ("Imported West", true, 1),
    ] {
        let accepted = Arc::new(AtomicUsize::new(0));
        let (Source::Ssh(mut ssh), root, opens, server) =
            fixture_counting_accepts(false, connections, accepted.clone()).await
        else {
            unreachable!()
        };
        if needs_password {
            ssh.authentication = Authentication::Password;
        }
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((
            name,
            needs_password,
            connections,
            accepted,
            root,
            opens,
            server,
        ));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({
            "profiles": profiles,
            "ssh_host_groups": {"Limited":["Login East","Login West","Ready"]}
        }))
        .unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-launch-limit-ui.ps1", state.path());
    for (name, needs_password, connections, accepted, _, opens, server) in peers {
        assert_eq!(accepted.load(Ordering::Relaxed), connections, "{name}");
        assert_eq!(
            opens.load(Ordering::Relaxed),
            connections * usize::from(!needs_password),
            "{name}"
        );
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "previews an SSH range and opens only reviewed saved and one-time sessions through WinUI"]
async fn native_ssh_host_list_import_checks_profiles_and_opens_only_reviewed_hosts() {
    let state = tempfile::tempdir().unwrap();
    let (Source::Ssh(east), _east_root, east_opens, east_server) = fixture_server(false).await
    else {
        unreachable!()
    };
    let (Source::Ssh(west), _west_root, west_opens, west_server) = fixture_server(false).await
    else {
        unreachable!()
    };
    let (Source::Ssh(direct), _direct_root, direct_opens, direct_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    fs::write(state.path().join("one-time-port"), direct.port.to_string()).unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({ "profiles": {
            "East": east,
            "East alternative": east,
            "West": west,
        }}))
        .unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-list-import-ui.ps1", state.path());
    assert_eq!(east_opens.load(Ordering::Relaxed), 1);
    assert_eq!(west_opens.load(Ordering::Relaxed), 1);
    assert_eq!(direct_opens.load(Ordering::Relaxed), 1);
    for server in [east_server, west_server, direct_server] {
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives the native group file picker and verifies upload scope, collisions and stale connections"]
async fn native_ssh_host_group_uploads_to_reviewed_connections() {
    let state = tempfile::tempdir().unwrap();
    let mut peers = Vec::new();
    let mut profiles = serde_json::Map::new();
    for name in ["Fleet East", "Fleet West", "Fleet Stale", "Witness"] {
        let (Source::Ssh(ssh), directory, opens, server) =
            fixture_connections(false, if name == "Fleet Stale" { 2 } else { 1 }).await
        else {
            unreachable!()
        };
        fs::create_dir(directory.path().join("incoming")).unwrap();
        if name == "Fleet West" {
            fs::write(
                directory.path().join("incoming/report.bin"),
                b"keep this file",
            )
            .unwrap();
            fs::write(
                directory.path().join("incoming/fleet-source"),
                b"keep the batch collision",
            )
            .unwrap();
        }
        if name == "Fleet Stale" {
            fs::write(directory.path().join("exit-on-eot"), []).unwrap();
        }
        fs::write(directory.path().join("keyboard-input.bin"), []).unwrap();
        fs::write(directory.path().join("quiet-resize"), []).unwrap();
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, directory, opens, server));
    }
    let bytes: Vec<u8> = (0..97_000).map(|offset| (offset % 251) as u8).collect();
    let picker = state.path().join("picker");
    fs::create_dir(&picker).unwrap();
    fs::write(picker.join("fleet-source"), &bytes).unwrap();
    fs::write(picker.join("second-source"), b"next upload").unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-upload-ui.ps1", state.path());
    for (name, root, opens, server) in peers {
        // The only terminal input is the deliberate restart during review.
        let expected: &[u8] = if name == "Fleet Stale" { b"\x04" } else { b"" };
        assert_eq!(
            fs::read(root.path().join("keyboard-input.bin")).unwrap(),
            expected,
            "{name}"
        );
        let path = root.path().join("incoming/report.bin");
        match name {
            "Fleet East" => assert_eq!(fs::read(path).unwrap(), bytes),
            "Fleet West" => assert_eq!(fs::read(path).unwrap(), b"keep this file"),
            _ => assert!(
                !path.exists(),
                "{name} was outside the confirmed live scope"
            ),
        }
        let first = root.path().join("incoming/fleet-source");
        let second = root.path().join("incoming/second-source");
        match name {
            "Fleet East" => {
                assert_eq!(fs::read(first).unwrap(), bytes);
                assert_eq!(fs::read(second).unwrap(), b"next upload");
            }
            "Fleet West" => {
                assert_eq!(fs::read(first).unwrap(), b"keep the batch collision");
                assert_eq!(fs::read(second).unwrap(), b"next upload");
            }
            _ => assert!(
                !first.exists() && !second.exists(),
                "{name} received a batch file"
            ),
        }
        // One shell plus SFTP on the approved hosts, two shells on the
        // restarted host, and only a shell on the filtered-out witness.
        assert_eq!(
            opens.load(Ordering::Relaxed),
            if name == "Witness" { 1 } else { 2 },
            "{name}"
        );
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "streams SHA-256 from multiple native SSH panes without shell input"]
async fn native_ssh_host_group_compares_binary_versions() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for name in ["East", "West", "North", "Missing", "Oversized"] {
        let (Source::Ssh(ssh), root, _, server) = fixture_server(false).await else {
            unreachable!()
        };
        let file = root.path().join("build.bin");
        match name {
            "Missing" => {}
            "Oversized" => fs::File::create(&file)
                .unwrap()
                .set_len(64 * 1024 * 1024 + 1)
                .unwrap(),
            _ => {
                let mut payload = vec![0u8; 300_000];
                payload[299_999] = if name == "West" { 254 } else { 255 };
                fs::write(&file, payload).unwrap();
            }
        }
        for trace in ["keyboard-input.bin", "transfer-trace"] {
            fs::write(root.path().join(trace), []).unwrap();
        }
        fs::write(state.path().join(name), file.to_str().unwrap()).unwrap();
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, server));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-hash-ui.ps1", state.path());
    // The app has closed. Check the actual native export without a control pipe.
    let check = |extra: &[&str], code| {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(state.path())
            .env_remove("LOCALAPPDATA")
            .args(["check-ssh-group-files", "ssh-group-files.json"])
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(code), "{result:?}");
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    let recorded = check(&[], 2);
    assert_eq!(recorded["status"], "failed");
    assert_eq!(recorded["complete"], false);
    let east = fs::read_to_string(state.path().join("East")).unwrap();
    let pinned = check(&["--local-file", &east, "--require-path", "/build.bin"], 1);
    assert_eq!(pinned["status"], "inconclusive");
    assert_eq!(pinned["hosts"][0]["matches_expected"], true);
    let live = std::process::Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(state.path())
        .env_remove("LOCALAPPDATA")
        .args([
            "check-ssh-group-files",
            "live comparison.json",
            "--local-file",
            &east,
        ])
        .output()
        .unwrap();
    assert!(live.status.success(), "{live:?}");
    let verdict: serde_json::Value = serde_json::from_slice(&live.stdout).unwrap();
    assert_eq!(verdict["status"], "passed");
    assert_eq!(verdict["hosts"].as_array().unwrap().len(), 2);
    for (name, root, server) in peers {
        let trace = fs::read_to_string(root.path().join("transfer-trace")).unwrap();
        let reads = match name {
            "Missing" | "Oversized" => 0,
            "North" => 6,
            _ => 11,
        };
        assert_eq!(
            trace.matches("OPEN /build.bin").count(),
            reads,
            "{name}: {trace}"
        );
        assert_eq!(trace.matches("CLOSE").count(), reads, "{name}: {trace}");
        assert!(!trace.contains("WRITE"), "{name}: {trace}");
        assert!(
            fs::read(root.path().join("keyboard-input.bin"))
                .unwrap()
                .is_empty(),
            "{name}"
        );
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares snapshots across a filtered roster of native SSH panes"]
async fn native_ssh_host_group_compares_checked_text_snapshots() {
    let state = tempfile::tempdir().unwrap();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, text) in [
        ("Audit East", Some("mode=stable\n")),
        ("Audit West", Some("mode=debug\n")),
        ("Audit North", Some("mode=stable\n")),
        ("Audit Missing", None),
        ("Audit Stale", Some("mode=hidden\n")),
        ("Witness", Some("mode=hidden\n")),
    ] {
        let stale = name == "Audit Stale";
        let connections = if stale || name == "Audit North" { 2 } else { 1 };
        let (Source::Ssh(ssh), root, opens, server) = fixture_connections(false, connections).await
        else {
            unreachable!()
        };
        if let Some(text) = text {
            fs::write(root.path().join("server.conf"), text).unwrap();
        }
        fs::write(root.path().join("transfer-trace"), []).unwrap();
        if stale {
            fs::write(root.path().join("exit-on-eot"), []).unwrap();
        } else {
            fs::write(root.path().join("keyboard-input.bin"), []).unwrap();
        }
        fs::write(state.path().join(name), root.path().to_str().unwrap()).unwrap();
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, opens, server));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-compare-ui.ps1", state.path());
    for (name, root, opens, server) in peers {
        let trace = fs::read_to_string(root.path().join("transfer-trace")).unwrap();
        assert!(!trace.contains("WRITE"), "{name}: {trace}");
        if matches!(name, "Audit Stale" | "Witness") {
            assert!(trace.is_empty(), "{name}: {trace}");
            assert_eq!(
                opens.load(Ordering::Relaxed),
                if name == "Witness" { 1 } else { 2 }
            );
        } else {
            // Three text rounds, one hash check and three explicit pair reads.
            let reads = match name {
                "Audit Missing" => 2,
                "Audit East" => 6,
                "Audit West" => 7,
                "Audit North" => 5,
                _ => unreachable!(),
            };
            assert_eq!(
                trace.matches("OPEN /server.conf").count(),
                reads,
                "{name}: {trace}"
            );
        }
        if name != "Audit Stale" {
            assert!(
                fs::read(root.path().join("keyboard-input.bin"))
                    .unwrap()
                    .is_empty(),
                "{name}"
            );
        }
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives the native SSH group download review, generation checks and cancellation"]
async fn native_ssh_host_group_downloads_to_distinct_files() {
    let state = tempfile::tempdir().unwrap();
    let picker = state.path().join("picker/collected");
    fs::create_dir_all(&picker).unwrap();
    fs::write(picker.join("snapshot.bin"), b"existing").unwrap();
    let east: Vec<u8> = (0..84_000).map(|offset| (offset % 251) as u8).collect();
    let west: Vec<u8> = (0..42_000)
        .map(|offset| (250 - offset % 251) as u8)
        .collect();
    let mut profiles = serde_json::Map::new();
    let mut peers = Vec::new();
    for (name, bytes, channels) in [
        ("Fetch East", Some(east.as_slice()), 2),
        ("Fetch West", Some(west.as_slice()), 2),
        ("Fetch Missing", None, 2),
        ("Fetch Stale", Some(east.as_slice()), 2),
        ("Witness", Some(west.as_slice()), 1),
    ] {
        let (Source::Ssh(ssh), root, opens, server) =
            fixture_connections(false, if name == "Fetch Stale" { 2 } else { 1 }).await
        else {
            unreachable!()
        };
        let reports = root.path().join("reports");
        fs::create_dir(&reports).unwrap();
        if let Some(bytes) = bytes {
            fs::write(reports.join("snapshot.bin"), bytes).unwrap();
        }
        if name == "Fetch West" {
            let archive = root.path().join("archive");
            fs::create_dir(&archive).unwrap();
            fs::write(archive.join("snapshot.bin"), b"archived west").unwrap();
        }
        if name == "Fetch East" {
            fs::write(reports.join("cancel.bin"), &east).unwrap();
            fs::write(root.path().join("transfer-trace"), []).unwrap();
            fs::write(
                state.path().join("east-root"),
                root.path().to_str().unwrap(),
            )
            .unwrap();
        }
        if name == "Fetch Stale" {
            fs::write(root.path().join("exit-on-eot"), []).unwrap();
        }
        profiles.insert(name.into(), serde_json::to_value(ssh).unwrap());
        peers.push((name, root, opens, server, channels));
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": profiles})).unwrap(),
    )
    .unwrap();
    drive_gui("ssh-host-group-download-ui.ps1", state.path());

    let mut received = Vec::new();
    let mut directories = 0;
    for entry in fs::read_dir(&picker).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            directories += 1;
            assert!(
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("ssh-group-download-")
            );
            for file in fs::read_dir(entry.path()).unwrap() {
                let file = file.unwrap();
                assert!(
                    file.file_name()
                        .to_string_lossy()
                        .ends_with("-snapshot.bin")
                );
                received.push(fs::read(file.path()).unwrap());
            }
        }
    }
    received.sort_by_key(Vec::len);
    assert_eq!(
        received,
        [
            b"archived west".to_vec(),
            west.clone(),
            west,
            east.clone(),
            east
        ]
    );
    assert_eq!(directories, 3);
    assert_eq!(fs::read(picker.join("snapshot.bin")).unwrap(), b"existing");
    for (name, _root, opens, server, channels) in peers {
        assert_eq!(opens.load(Ordering::Relaxed), channels, "{name}");
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks actual tab and window titles while native Settings, SSH and PowerShell change the active title"]
async fn native_application_titles_follow_the_focused_shell_and_preserve_a_manual_name() {
    let input = concat!(
        "\x1b]2;background-build\x07",
        "\x1b[22;0t\x1b]2;editor: 雪.txt\x07",
        "\x1b[23;0t",
        "\x1b]2;unfocused-watch\x07",
        "\x1b]2;renamed-build\x07",
        "\x1b]2;\x07",
        "ssh-title-controls-ok"
    );
    run_palette_fixture(
        "application-tab-titles-ui.ps1",
        input.as_bytes(),
        Some("\x1b]2;ssh-seed\x07"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "renames a tab, window and separate SSH and PowerShell panes using assigned shortcuts"]
async fn native_rename_shortcuts_keep_the_original_mixed_shells() {
    run_palette_fixture("rename-shortcuts-ui.ps1", b"after-rename/", None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "names one of two identical SSH splits, navigates by name and reopens its workspace"]
async fn native_pane_names_identify_one_ssh_split_and_survive_workspace_restore() {
    let (Source::Ssh(ssh), remote, shells, server) = fixture_connections(false, 4).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::write(
        remote.path().join("copy-history.vt"),
        b"\x1b]2;shared-application\x07",
    )
    .unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();

    drive_mixed_gui("pane-display-name-ui.ps1", &ssh, state.path());

    assert_eq!(
        fs::read(trace).unwrap(),
        b"named-input/\x1b]2;changed-by-shell\x07rename-cancel-return/restored-input/"
    );
    assert_eq!(
        shells.load(Ordering::Relaxed),
        4,
        "original pair and restored pair only"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "verifies normal and raw clipboard paste decisions through WinUI and a reconnecting loopback peer"]
async fn native_clipboard_paste_confirms_original_bytes_for_the_original_pane() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), remote, channels, server) =
        fixture_counting_accepts(false, 3, accepted.clone()).await
    else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    fs::write(remote.path().join("disconnect-on-eot"), []).unwrap();
    fs::write(
        state.path().join("peer-trace-path.txt"),
        trace.to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("clipboard-paste-ui.ps1", &ssh, state.path());
    let wire = fs::read_to_string(trace).unwrap();
    assert!(wire.ends_with("ssh-still-live/"));
    assert!(wire.contains("\x1b[200~wrapped 雪\r\n\x1b[201~"));
    assert!(wire.contains("raw 雪\r\n\t \r\n"));
    assert!(!wire.contains("discard-"));
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        2,
        "original and reconnected SSH transports"
    );
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "one shell on each transport"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "records real SSH output and resizes, then compares timed replay pixels and frame timing"]
async fn native_timed_replay_preserves_ssh_frames_geometry_and_pixels() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let gate = remote.path().join("hold-shell-output");
    fs::write(&gate, []).unwrap();
    fs::write(
        remote.path().join("deferred-output.vt"),
        b"\x1b[?25l\x1b[2J\x1b[H\x1b]2;timed-first\x07FIRST-SSH-FRAME",
    )
    .unwrap();
    fs::write(state.path().join("output-gate"), gate.to_str().unwrap()).unwrap();
    drive_mixed_gui("timed-replay-ui.ps1", &ssh, state.path());
    let live = image::open(state.path().join("live.png"))
        .unwrap()
        .to_rgba8();
    let replay = image::open(state.path().join("replayed.png"))
        .unwrap()
        .to_rgba8();
    assert!(
        live.pixels().any(|p| p.0 == [255, 0, 0, 255]),
        "missing red Kitty image"
    );
    assert_eq!(live.dimensions(), replay.dimensions());
    assert!(
        live.as_raw() == replay.as_raw(),
        "timed replay changed rendered pixels"
    );
    assert_eq!(
        opens.load(Ordering::Relaxed),
        1,
        "replay opened an SSH channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "shows the approved dotfiles login result for the pane's current SSH connection"]
async fn native_command_reference_reports_the_current_dotfile_login_sync() {
    let (source, remote, _, server) = fixture_connections(false, 2).await;
    fs::write(remote.path().join("posix-rename-version"), "1").unwrap();
    fs::write(remote.path().join("disconnect-on-eot"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut ssh = super::dotfiles::connect_options(source, state.path());
    ssh.player.reconnect = true;
    let bundle = &ssh.dotfiles.as_ref().unwrap().bundle;
    fs::write(bundle, br#"{"version":1,"bash":"export EDITOR=vi"}"#).unwrap();

    drive_mixed_gui("ssh-dotfile-login-status-ui.ps1", &ssh, state.path());

    let selector = remote.path().join(".config/w11term/dotfiles/bash-current");
    let active = fs::read_to_string(selector).unwrap();
    let id = active.strip_suffix('\n').unwrap();
    assert_eq!(id.len(), 64);
    assert_eq!(
        fs::read_to_string(
            remote
                .path()
                .join(format!(".config/w11term/dotfiles/bash-{id}/prompt.sh"))
        )
        .unwrap(),
        "export EDITOR=vi\n"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews and applies shell dotfiles on a connected SSH pane"]
async fn native_command_reference_applies_reviewed_ssh_dotfiles() {
    let (source, remote, _, server) = fixture_server(false).await;
    let Source::Ssh(ssh) = source else {
        unreachable!();
    };
    fs::write(remote.path().join("posix-rename-version"), "1").unwrap();
    fs::write(
        remote.path().join(".bashrc"),
        "# keep my local shell settings\n",
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("dotfiles-remote-folder"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("ssh-dotfiles-review-ui.ps1", &ssh, state.path());

    let store = remote.path().join(".config/w11term/dotfiles");
    let active = fs::read_to_string(store.join("bash-current")).unwrap();
    let id = active.strip_suffix('\n').unwrap();
    assert_eq!(id.len(), 64);
    let version = store.join(format!("bash-{id}"));
    assert_eq!(
        fs::read_to_string(version.join("environment.sh")).unwrap(),
        "export EDITOR=vi\n"
    );
    assert_eq!(
        fs::read_to_string(version.join("prompt.sh")).unwrap(),
        "PS1='verified> '\n"
    );
    let shell = fs::read_to_string(remote.path().join(".bashrc")).unwrap();
    assert!(shell.starts_with("# keep my local shell settings\n"));
    assert!(shell.contains("bash-current"));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews an unsaved SSH tool bundle and a separate Fish PATH change on one login"]
async fn native_profile_reviews_ssh_tools_on_the_connected_account() {
    use super::utilities::{executable, tool_sha256};
    use w11term::sftp::UtilityArchitecture;

    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let root = remote.path();
    let fish = root.join("xdg settings/fish");
    fs::create_dir_all(&fish).unwrap();
    super::utilities::probe_response(root, "x86_64", "/", "/usr/bin");
    super::utilities::save_login_manifest(state.path(), 1);
    let original = fs::read(state.path().join("rg")).unwrap();
    // Put the incompatible build first so selection must follow the SSH probe.
    let arm = executable(UtilityArchitecture::Aarch64, None);
    fs::write(
        state.path().join("download.json"),
        serde_json::to_vec(&json!({
            "version": 1,
            "name": "download-test",
            "tools": [{"name": "rg", "builds": [
                {
                    "architecture": "aarch64", "sha256": tool_sha256(&arm),
                    "download": {"format": "raw", "url": "https://example.invalid/rg-arm64"}
                },
                {
                    "architecture": "x86_64", "sha256": tool_sha256(&original),
                    "download": {"format": "raw", "url": "https://example.invalid/rg-x86_64"}
                }
            ]}]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(root.join("posix-rename-version"), "1").unwrap();
    fs::write(root.join("keyboard-input.bin"), []).unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-tool-profile-review-ui.ps1", &ssh, state.path());

    assert_eq!(accepted.load(Ordering::Relaxed), 1, "unexpected SSH login");
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    let store = root.join(".local/share/w11term/tools/portable");
    let selector = fs::read_to_string(store.join("current")).unwrap();
    let version = selector.lines().nth(1).unwrap();
    let id = version.strip_prefix("versions/").unwrap();
    assert!(id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(fs::read(store.join(version).join("rg")).unwrap(), original);
    assert_eq!(
        fs::read_to_string(root.join(".local/bin/rg")).unwrap(),
        "fixture-tool-symlink\n/.local/share/w11term/tools/portable/current/rg\n"
    );
    let startup = fs::read_to_string(fish.join("config.fish")).unwrap();
    assert!(startup.contains("/.local/bin"));
    assert_eq!(startup.matches("builtin set -gx PATH").count(), 1);
    for file in [".bashrc", ".profile", ".zshrc", ".config/fish/config.fish"] {
        assert!(!root.join(file).exists(), "installation changed {file}");
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "reviews a pinned command on the active SSH pane and repairs its missing launcher"]
async fn native_command_reference_installs_a_selected_catalog_tool() {
    use w11term::sftp::{UtilityArchitecture, builtin_tool_bundle};

    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let pane = Session::start(Source::Ssh(ssh.clone()));
    tokio::time::timeout(Duration::from_secs(10), async {
        while pane.ssh_connection_generation().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let root = remote.path();
    let id = super::utilities::seed_catalog_tool_for_reference(&pane, state.path(), root).await;
    drop(pane);
    let startup = root.join(".bashrc");
    fs::write(&startup, "# keep the user's startup files\n").unwrap();
    let login = root.join(".profile");
    let bin = root.join(".local/bin");
    fs::remove_file(bin.join("rg")).unwrap();
    let conflict = bin.join("jq");
    fs::write(&conflict, "operator-owned command").unwrap();
    let mut catalog = builtin_tool_bundle("jq").unwrap();
    let pin = catalog
        .tools
        .remove(0)
        .builds
        .into_iter()
        .find(|build| build.architecture == UtilityArchitecture::X86_64)
        .unwrap()
        .sha256;
    fs::write(
        state.path().join("catalog-tool-fixture.json"),
        serde_json::to_vec(&json!({
            "conflict": conflict, "pin": pin, "startup": startup, "login": login,
            "probe": root.join("utility-probe-response"),
            "fishStartup": root.join(".config/fish/config.fish"),
            "fishCustomStartup": root.join("xdg settings/fish/config.fish"),
        }))
        .unwrap(),
    )
    .unwrap();

    let store = root.join(format!(".local/share/w11term/tools/{}", catalog.name));
    let original = fs::read(store.join("versions").join(&id).join("rg")).unwrap();
    drive_mixed_gui("install-command-tool-ui.ps1", &ssh, state.path());
    let profiles: Value =
        serde_json::from_slice(&fs::read(state.path().join("profiles.json")).unwrap()).unwrap();
    assert!(profiles["profiles"]["palette-ssh"]["tool_bundle"].is_null());
    let launcher = fs::read_to_string(bin.join("rg")).unwrap();
    assert!(launcher.ends_with("/linux-essentials/current/rg\n"));
    assert_eq!(
        fs::read_to_string(&startup).unwrap(),
        "# keep the user's startup files\n# added after setup\n"
    );
    assert_eq!(fs::read_to_string(&login).unwrap(), "");
    let selector = fs::read_to_string(store.join("current")).unwrap();
    let version = selector.lines().nth(1).unwrap();
    if std::env::var("W11TERM_TEST_LIVE_CATALOG_DOWNLOAD").as_deref() == Ok("1") {
        assert!(version.starts_with("./versions/"));
        let active = store.join(version);
        assert_eq!(fs::read(active.join("rg")).unwrap(), original);
        assert_eq!(
            super::utilities::tool_sha256(&fs::read(active.join("jq")).unwrap()),
            pin
        );
        assert!(
            fs::read_to_string(&conflict)
                .unwrap()
                .ends_with("/linux-essentials/current/jq\n")
        );
    } else {
        assert_eq!(version, format!("versions/{id}"));
        assert!(!conflict.exists());
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "looks up offline TLDR and installed SSH tool pages and inserts an edited example without submitting it"]
async fn native_command_reference_follows_powershell_and_ssh() {
    let transports = Arc::new(AtomicUsize::new(0));
    let (source, remote, _, server) = fixture_counting_accepts(false, 3, transports.clone()).await;
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("ssh-wire"), trace.to_str().unwrap()).unwrap();
    fs::write(remote.path().join("utility-shell-probe"), []).unwrap();
    let ssh = super::utilities::reference_tool_profile(source, state.path(), remote.path());
    drive_mixed_gui("command-reference-ui.ps1", &ssh, state.path());
    let snapshots = fs::read_dir(state.path().join("tool-bundle-snapshots"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let [snapshot] = snapshots.as_slice() else {
        panic!("expected one saved tool bundle");
    };
    let saved = w11term::sftp::UtilityBundle::load(&snapshot.path().join("bundle.json")).unwrap();
    let original = w11term::sftp::UtilityBundle::load(&state.path().join("fleet.json")).unwrap();
    assert_eq!(saved.name, original.name);
    assert_eq!(saved.bin_directory, original.bin_directory);
    assert_eq!(saved.tools.len(), original.tools.len());
    for tool in original.tools {
        let pin = &saved
            .tools
            .iter()
            .find(|saved| saved.name == tool.name)
            .unwrap()
            .builds[0];
        assert_eq!(pin.sha256, tool.builds[0].sha256);
        assert_eq!(
            fs::read(&pin.path).unwrap(),
            fs::read(&tool.builds[0].path).unwrap()
        );
    }
    let shell = fs::read_to_string(remote.path().join(".bashrc")).unwrap();
    assert!(shell.starts_with("# preserve my shell changes\n"));
    assert!(shell.ends_with("# trailing user settings\n"));
    assert!(shell.contains("export PATH"));
    assert!(!shell.contains("# edited managed block"));
    assert!(
        fs::read_to_string(remote.path().join(".local/bin/netwatch"))
            .unwrap()
            .ends_with("/portable/current/netwatch\n")
    );
    let store = remote.path().join(".local/share/w11term/tools/portable");
    let current = fs::read_to_string(store.join("current")).unwrap();
    let selected = store.join(current.lines().nth(1).unwrap());
    assert!(!selected.join("mdd").exists());
    assert_eq!(
        fs::read(selected.join("rg")).unwrap(),
        fs::read(state.path().join("rg")).unwrap()
    );
    assert!(remote.path().join(".local/bin/mdd").exists());
    assert_eq!(fs::read(trace).unwrap(), b"ip address");
    assert_eq!(
        transports.load(Ordering::Relaxed),
        3,
        "original shell and separate logins before and after removing a tool"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "inspects live SSH modes and geometry from the CLI while PowerShell keeps input focus"]
async fn native_inspect_reads_background_ssh_without_disturbing_powershell() {
    let (Source::Ssh(mut ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let wire = remote.path().join("keyboard-input.bin");
    let hold = remote.path().join("hold-shell-request");
    fs::write(&wire, []).unwrap();
    fs::write(&hold, []).unwrap();
    fs::write(remote.path().join("disconnect-on-eot"), []).unwrap();
    ssh.player.reconnect = false;
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("ssh-wire"), wire.to_str().unwrap()).unwrap();
    fs::write(
        state.path().join("hold-shell-request"),
        hold.to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("inspect-pane-ui.ps1", &ssh, state.path());
    assert_eq!(
        opens.load(Ordering::Relaxed),
        1,
        "inspect opened an SSH channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reports shared and independent SSH transports and updates inspector membership live"]
async fn native_inspector_tracks_other_panes_on_the_same_ssh_transport() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), _remote, channels, server) =
        fixture_counting_accepts(false, 9, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("ssh-transport-membership-ui.ps1", &ssh, state.path());
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        3,
        "one shared login and two independent logins"
    );
    assert_eq!(
        channels.load(Ordering::Relaxed),
        9,
        "one shell per pane or restart"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "finds a pane by its shell directory across SSH and PowerShell tabs"]
async fn native_folder_search_finds_only_the_reporting_pane() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    fs::create_dir(remote.path().join("split-inputs")).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("find-pane-folder-ui.ps1", &ssh, state.path());
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens directory-bound SSH shells on one login with a zoomed PowerShell neighbor"]
async fn native_control_ssh_shell_directories_require_the_same_login() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let inputs = remote.path().join("split-inputs");
    fs::create_dir(&inputs).unwrap();
    let trace = remote.path().join("workspace-exec.bin");
    fs::write(&trace, []).unwrap();
    fs::write(
        state.path().join("refuse"),
        remote.path().join("refuse-session-open").to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("ssh-channel-directory-cli.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1, "no fallback login");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        5,
        "source, three shells and refusal"
    );
    let expected: String = [
        "/srv/Pilot's $project #雪",
        "/srv/Pilot's Work",
        "/srv/Build's Folder;#",
    ]
    .into_iter()
    .map(|dir| {
        w11term::workspace::SshStartup::new(&ssh, dir.into(), String::new())
            .unwrap()
            .exec_request()
    })
    .collect();
    assert_eq!(fs::read_to_string(trace).unwrap(), expected);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens SSH tabs and splits through the CLI on a specific live login without stealing selection"]
async fn native_control_opens_ssh_shells_on_the_selected_login_in_background() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), _remote, channels, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("ssh-channel-cli.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1, "expected one login");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        4,
        "one shell per SSH pane"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "duplicates a named, zoomed SSH and PowerShell split and verifies two independent sets of sessions"]
async fn native_duplicate_tab_layout_starts_independent_ssh_and_powershell() {
    check_mixed_tab_layout(
        "duplicate-tab-layout-ui.ps1",
        b"source-before/duplicate-background/duplicate-focused/source-after/",
        2,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "duplicates a zoomed SSH and PowerShell tab only when both live folders are available"]
async fn native_duplicate_tab_layout_in_current_folders() {
    check_mixed_shell_folders(
        "duplicate-tab-folders-ui.ps1",
        b"source-before/copy-live/source-after/",
        &["/srv/Pilot's Work"],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reopens a closed SSH pane and a mixed tab in their last folders, retrying a missing local folder"]
async fn native_reopen_closed_tab_and_pane_in_last_folders() {
    check_mixed_shell_folders(
        "reopen-last-folders-ui.ps1",
        b"before-close/pane-restored/tab-restored/",
        &["/srv/Pilot's Work", "/srv/Pilot's 100%2F;#雪"],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews and saves a mixed workspace with frozen SSH and PowerShell folders before restoring it"]
async fn native_workspace_reviews_the_current_folders() {
    check_mixed_shell_folders(
        "workspace-current-folders-ui.ps1",
        b"before-review/after-save/restored/",
        &["/srv/Pilot's 100%2F;#雪"],
    )
    .await;
}

async fn check_mixed_shell_folders(script: &str, expected_input: &[u8], folders: &[&str]) {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let mut shell = json!({"executable":"powershell.exe","args":["-NoProfile","-NoLogo"],
        "powershell_integration":true,"cwd":state.path()});
    write_mixed_tab_layout(state.path(), shell.clone());
    shell["backend"] = json!("local");
    let profiles = state.path().join("profiles.json");
    let catalog = json!({"profiles":{"palette-ssh":ssh,"Palette PowerShell":shell}});
    fs::write(&profiles, serde_json::to_vec(&catalog).unwrap()).unwrap();

    // The split fixture translates report-current into an OSC 7 response.
    // All other shell input is recorded separately from SSH exec requests.
    fs::create_dir(remote.path().join("split-inputs")).unwrap();
    let input = remote.path().join("keyboard-input.bin");
    let exec = remote.path().join("workspace-exec.bin");
    fs::write(&input, []).unwrap();
    fs::write(&exec, []).unwrap();
    drive_gui(script, state.path());
    let logins = 1 + folders.len();
    assert_eq!(accepted.load(Ordering::Relaxed), logins, "SSH logins");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        logins,
        "SSH shell channels"
    );
    let expected: String = folders
        .iter()
        .map(|&folder| {
            w11term::workspace::SshStartup::new(&ssh, folder.into(), String::new())
                .unwrap()
                .exec_request()
        })
        .collect();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected);
    assert_eq!(fs::read(input).unwrap(), expected_input);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(profiles).unwrap()).unwrap(),
        catalog,
        "opening in reported folders changed a saved profile"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reopens a named, closed tab layout with new SSH and PowerShell sessions beside a live tab"]
async fn native_reopen_closed_tab_layout_restores_position_focus_and_input_lock() {
    check_mixed_tab_layout(
        "reopen-tab-layout-ui.ps1",
        b"source-before/reopened-after-unlock/",
        2,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "finds and reopens an older mixed split after closing several tabs"]
async fn native_recently_closed_tabs_reopens_the_selected_layout() {
    check_mixed_tab_layout(
        "recently-closed-tabs-ui.ps1",
        b"before-close/after-reopen/",
        2,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "restores a recently closed SSH and PowerShell layout in a separate native window"]
async fn native_recently_closed_tab_reopens_in_a_new_window() {
    check_mixed_tab_layout(
        "reopen-closed-tab-window-ui.ps1",
        b"original-window/history-window/",
        2,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "restores nested PowerShell panes beside a live SSH shell after closing the splits"]
async fn native_reopen_closed_pane_keeps_the_neighboring_ssh_session() {
    check_mixed_tab_layout(
        "reopen-pane-ui.ps1",
        b"before-local-close/after-local-reopen/after-control-close/",
        1,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "selects an older SSH pane while retaining a newer PowerShell split for undo"]
async fn native_find_closed_pane_reopens_the_selected_split() {
    check_mixed_tab_layout("find-closed-pane-ui.ps1", b"before-search/after-search/", 2).await;
}

async fn check_mixed_tab_layout(script: &str, expected_input: &[u8], ssh_logins: usize) {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    write_mixed_tab_layout(
        state.path(),
        json!({"executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}),
    );
    drive_mixed_gui(script, &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), ssh_logins, "SSH logins");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        ssh_logins,
        "SSH shell channels"
    );
    assert_eq!(
        fs::read(trace).unwrap(),
        expected_input,
        "SSH input seen by the loopback server"
    );
    server.abort();
}

fn write_mixed_tab_layout(state: &Path, shell: Value) {
    let data = state.join("data");
    fs::create_dir(&data).unwrap();
    let leaf = |slot, source: Value| json!({"type":"leaf","slot":slot,"source":source});
    let local = json!({"kind":"local","value":{"name":"Palette PowerShell","shell":shell}});
    let workspace = json!({"active_tab":0,"tabs":[{
        "title":"Operations", "focused":2, "layout":{
            "type":"split", "axis":"columns", "ratio":0.375,
            "first":leaf(1,json!({"kind":"saved_profile","value":"palette-ssh"})), "second":leaf(2,local)
        }
    }]});
    fs::write(
        data.join("workspaces.json"),
        serde_json::to_vec(&json!({"version":1,"workspaces":{"duplicate":workspace}})).unwrap(),
    )
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "applies saved divider geometry to SSH and PowerShell without launching saved sources"]
async fn native_apply_saved_pane_layout_keeps_running_shells() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("data");
    fs::create_dir(&data).unwrap();
    let input = remote.path().join("keyboard-input.bin");
    let exec = remote.path().join("workspace-exec.bin");
    fs::write(&input, []).unwrap();
    fs::write(&exec, []).unwrap();
    fs::write(remote.path().join("quiet-resize"), []).unwrap();

    // The saved slot IDs are deliberately out of order. Focus, names, fonts
    // and launches must all stay with the live panes when applying the split.
    let startup = w11term::workspace::SshStartup::new(&ssh, "/tmp".into(), "pwd".into()).unwrap();
    let workspace = |ratio| {
        json!({"active_tab":0, "tabs":[
            {"title":"Wrong size","focused":20,"layout":{"type":"leaf","slot":20,"source":{"kind":"demo"}}},
            {"title":"Cutover","focused":91,"layout":{
                "type":"split","axis":"rows","ratio":ratio,
                "first":{"type":"split","axis":"columns","ratio":0.375,
                    "first":{"type":"leaf","slot":91,"pane_name":"Saved name","font_size":24,
                        "source":{"kind":"startup","value":{
                            "connection":{"kind":"saved_profile","value":"palette-ssh"},"launch":startup}}},
                    "second":{"type":"leaf","slot":17,"source":{"kind":"saved_profile","value":"missing-profile"}}},
                "second":{"type":"leaf","slot":51,"source":{"kind":"demo"}}
            }}
        ]})
    };
    let path = data.join("workspaces.json");
    let saved = serde_json::to_vec(&json!({"version":1,"workspaces":{
        "Alternate":workspace(0.5),"Benchlight":workspace(0.625)
    }}))
    .unwrap();
    fs::write(&path, &saved).unwrap();
    drive_mixed_gui("apply-pane-layout-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(path).unwrap(), saved, "saved workspace changed");
    assert_eq!(fs::read(input).unwrap(), b"layout-live\r\nlayout-undone");
    assert!(fs::read(exec).unwrap().is_empty(), "saved SSH command ran");
    assert_eq!(accepted.load(Ordering::Relaxed), 1, "SSH logins");
    assert_eq!(channels.load(Ordering::Relaxed), 1, "SSH shell channels");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "balances, rearranges and restores live SSH and PowerShell panes and checks their grids"]
async fn native_balance_panes_equalizes_live_columns_without_restarting_either_shell() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("balance-panes-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read_to_string(trace).unwrap(),
        concat!(
            "balance-ssh-live\r\nui-grid\r\nui-rows\r\nui-columns",
            "\r\ncli-main-left\r\nundo-main-left\r\ncli-main-top\r\nundo-main-top",
            "\r\ncli-grid\r\ncli-rows\r\ncli-columns\r\ncli-balance",
            "\r\nundo-resize\r\nnew-grid\r\nredo-grid"
        )
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(
        channels.load(Ordering::Relaxed),
        1,
        "balancing opened a new SSH channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "rotates the nearest live SSH/PowerShell split and verifies the saved workspace geometry"]
async fn native_rotate_split_keeps_shells_and_persists_only_its_parent_axis() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("data");
    fs::create_dir(&data).unwrap();
    let input = remote.path().join("keyboard-input.bin");
    fs::write(&input, []).unwrap();
    let local = |slot, name| {
        json!({"type":"leaf","slot":slot,"source":{"kind":"local","value":{
            "name":name,"shell":{"executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}
        }}})
    };
    let workspace = json!({"active_tab":0,"tabs":[{"title":"Operations","focused":2,"layout":{
        "type":"split","axis":"columns","ratio":0.375,"first":local(1,"Outer PowerShell"),
        "second":{"type":"split","axis":"rows","ratio":0.3125,
          "first":{"type":"leaf","slot":2,"source":{"kind":"saved_profile","value":"palette-ssh"}},
          "second":local(3,"Inner PowerShell")}
    }}]});
    fs::write(
        data.join("workspaces.json"),
        serde_json::to_vec(&json!({"version":1,"workspaces":{"original":workspace}})).unwrap(),
    )
    .unwrap();
    drive_mixed_gui("rotate-split-ui.ps1", &ssh, state.path());
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        1,
        "rotation did not authenticate again"
    );
    assert_eq!(
        channels.load(Ordering::Relaxed),
        1,
        "one SSH shell throughout"
    );
    assert_eq!(fs::read(input).unwrap(), b"before/rotated/restored/");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "swaps live SSH and PowerShell neighbors in a nested native workspace and reopens the saved layout"]
async fn native_swap_neighbors_keeps_shells_and_persists_their_new_positions() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("data");
    fs::create_dir(&data).unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let shell = |slot, name| {
        json!({"type":"leaf","slot":slot,"source":{"kind":"local","value":{
            "name":name,"shell":{"executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}
        }}})
    };
    let workspace = json!({"active_tab":0,"tabs":[{
        "title":"Operations","focused":1,"layout":{
            "type":"split","axis":"columns","ratio":0.375,
            "first":{"type":"leaf","slot":1,"source":{"kind":"saved_profile","value":"palette-ssh"}},
            "second":{"type":"split","axis":"rows","ratio":0.3125,
                "first":shell(2,"Upper PowerShell"),"second":shell(3,"Lower PowerShell")}
        }
    }]});
    fs::write(
        data.join("workspaces.json"),
        serde_json::to_vec(&json!({"version":1,"workspaces":{"original":workspace}})).unwrap(),
    )
    .unwrap();
    drive_mixed_gui("swap-pane-ui.ps1", &ssh, state.path());
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        2,
        "one SSH login per launch"
    );
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "one shell per transport"
    );
    assert_eq!(fs::read(trace).unwrap(), b"before/right/up/reopened/");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives OSC progress across a real SSH split, a reconnect and a PowerShell tab"]
async fn native_terminal_progress_updates_background_tab_and_resets_on_reconnect() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_connections(false, 3).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    fs::write(remote.path().join("disconnect-on-eot"), []).unwrap();
    drive_mixed_gui("terminal-progress-ui.ps1", &ssh, state.path());
    let mut expected = Vec::new();
    for state in ["1;42", "4;68", "2", "0", "3", "0", "1;31"] {
        expected.extend_from_slice(format!("\x1b]9;4;{state}\x07").as_bytes());
    }
    expected.extend_from_slice(b"\x04\x1b]9;4;1;77\x07\x1b]9;4;0\x07");
    for report in [
        "7501;state=working:progress=24",
        "7501;state=blocked:kind=permission:msg=Q29udGludWU/",
        "7501;state=blocked:kind=permission",
        "7501;state=working:progress=24",
        "7501;state=done",
        "133;A",
        "9;4;1;99",
        "7501;state=clear",
    ] {
        expected.extend(format!("\x1b]{report}\x07").bytes());
    }
    expected.extend_from_slice(b"ssh-alive");
    assert_eq!(fs::read(trace).unwrap(), expected);
    assert_eq!(
        opens.load(Ordering::Relaxed),
        3,
        "two shells, one reconnect"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "exports SSH scrollback and a pane image with the native Save dialog beside PowerShell"]
async fn native_scrollback_export_saves_the_selected_pane_and_respects_cancel_and_replace() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let directory = state.path();
    let plain_header = "archived 雪 café 🚀";
    let mut expected = format!(
        "{plain_header}\r\n\r\nwrapped-start:{}:wrapped-end\r\n",
        "abcdef".repeat(85)
    );
    for row in 0..160 {
        expected.push_str(&format!("history row {row:03}\r\n"));
    }
    expected.push_str("snapshot-end\r\n");
    let formatted = expected.replacen(plain_header, &format!("\x1b[35m{plain_header}\x1b[0m"), 1);
    fs::write(
        directory.join("history.vt"),
        format!("\x1b[2J\x1b[3J\x1b[H{formatted}"),
    )
    .unwrap();
    let sentinel = b"original\x00\xffcontents";
    for filename in ["cancel.txt", "replace.txt"] {
        fs::write(directory.join(filename), sentinel).unwrap();
    }
    drive_mixed_gui("export-scrollback-ui.ps1", &ssh, directory);
    let saved = fs::read_to_string(directory.join("new.txt")).unwrap();
    assert_eq!(saved, expected, "exact UTF-8 transcript at invocation");
    assert_eq!(fs::read(directory.join("cancel.txt")).unwrap(), sentinel);
    let replaced = fs::read_to_string(directory.join("replace.txt")).unwrap();
    assert_eq!(replaced, format!("{expected}arrived-after-picker"));
    let before_picker = image::open(directory.join("reference.png"))
        .unwrap()
        .into_rgba8();
    let saved_image = image::open(directory.join("captured.png"))
        .unwrap()
        .into_rgba8();
    assert!(
        before_picker == saved_image,
        "the saved image must match the grid captured before the file picker opened"
    );
    assert_eq!(opens.load(Ordering::Relaxed), 1, "one live SSH shell");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "restarts exited SSH and PowerShell panes from the native menus without replacing their split"]
async fn native_restart_exited_panes_preserves_history_and_their_live_neighbor() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 3, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let auth = remote.path().join("authenticated-users");
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&auth, []).unwrap();
    fs::write(&trace, []).unwrap();
    fs::write(remote.path().join("exit-on-eot"), []).unwrap();
    fs::write(remote.path().join("sftp-proof.bin"), [0, 9, 255]).unwrap();
    let mut history = String::from("archived SSH 雪\r\n");
    for row in 0..120 {
        history.push_str(&format!("SSH output row {row}\r\n"));
    }
    history.push_str("before SSH exit\r\n");
    fs::write(state.path().join("ssh-history.vt"), &history).unwrap();
    drive_mixed_gui("restart-exited-pane-ui.ps1", &ssh, state.path());
    let mut expected_input = history.into_bytes();
    expected_input.extend_from_slice(b"\x04restarted-ssh-neighbor-alive");
    assert_eq!(fs::read(trace).unwrap(), expected_input);
    assert_eq!(
        fs::read_to_string(auth)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["test", "test"]
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 2, "two SSH transports");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        4,
        "one shell and one SFTP channel per login"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "restarts background SSH and local panes from native tab and sidebar menus"]
async fn native_background_restart_preserves_the_focused_shell_and_zoom() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 4).await else {
        unreachable!()
    };
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    fs::write(remote.path().join("exit-on-eot"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("background-restart-ui.ps1", &ssh, state.path());
    assert_eq!(channels.load(Ordering::Relaxed), 3);
    assert_eq!(fs::read(trace).unwrap(), b"history/\x04second/\x04third/");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requests a background retry, stops a pending split and restarts without taking focus"]
async fn native_background_ssh_retry_and_stop_are_scoped_to_the_clicked_pane() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), remote, channels, server) =
        fixture_counting_accepts(false, 6, accepted.clone()).await
    else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let state = tempfile::tempdir().unwrap();
    fs::write(remote.path().join("keep-first-connection"), []).unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("background-ssh-retry-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 5);
    assert_eq!(channels.load(Ordering::Relaxed), 5);
    assert_eq!(fs::read(trace).unwrap(), b"before-drop/after-restart/");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "disconnects a reviewed SSH shell in a mixed split and checks scoped CLI disconnects"]
async fn native_disconnect_ssh_shell_leaves_its_pane_and_powershell_neighbor() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), remote, channels, server) =
        fixture_counting_accepts(false, 5, accepted.clone()).await
    else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("disconnect-ssh-shell-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 4);
    assert_eq!(channels.load(Ordering::Relaxed), 4);
    assert_eq!(fs::read(trace).unwrap(), b"saved-history/after-cancel/");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reconnects only checked SSH panes across windows with a shared login queue"]
async fn native_checked_ssh_panes_share_a_login_limit_and_leave_other_shells_alone() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 12, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("ssh-picker-batch-ui.ps1", &ssh, state.path());
    // Six initial logins, followed by just the five selected shells.
    assert_eq!(accepted.load(Ordering::Relaxed), 11);
    assert_eq!(channels.load(Ordering::Relaxed), 11);
    assert!(fs::read(trace).unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "recovers a background SSH pane across windows from an open status search"]
async fn native_ssh_picker_recovers_the_exact_sibling_without_activating_it() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), remote, channels, server) =
        fixture_counting_accepts(false, 8, accepted.clone()).await
    else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let state = tempfile::tempdir().unwrap();
    fs::write(remote.path().join("keep-first-connection"), []).unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("ssh-picker-recovery-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 6);
    assert_eq!(channels.load(Ordering::Relaxed), 6);
    assert_eq!(fs::read(trace).unwrap(), b"picker-marker/");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "skips SSH reconnect waits from the native pane and CLI without replacing the pane"]
async fn native_retry_ssh_now_skips_the_current_wait_and_keeps_pane_history() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(mut ssh), remote, channels, server) =
        fixture_counting_accepts(false, 7, accepted.clone()).await
    else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    ssh.player.notify_on_disconnect = true;
    let state = tempfile::tempdir().unwrap();
    fs::write(remote.path().join("keep-first-connection"), []).unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("retry-ssh-now-ui.ps1", &ssh, state.path());
    let matched = image::open(state.path().join("matched.png"))
        .expect("wait-for-text should save a decodable terminal PNG");
    assert!(matched.width() > 0 && matched.height() > 0);
    assert_eq!(accepted.load(Ordering::Relaxed), 6);
    assert_eq!(channels.load(Ordering::Relaxed), 6);
    assert_eq!(
        fs::read(trace).unwrap(),
        b"before-retry/scoped-after-retry/"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "stops initial and retrying SSH attempts from pane actions and the CLI"]
async fn native_stop_ssh_attempt_preserves_the_pane_and_rejects_stale_tokens() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 5, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::write(remote.path().join("withhold-shell-reply"), []).unwrap();
    fs::write(remote.path().join("keep-first-connection"), []).unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("stop-ssh-attempt-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 5);
    assert_eq!(channels.load(Ordering::Relaxed), 5);
    assert_eq!(fs::read(trace).unwrap(), b"before-retry/");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens just the visible SFTP preview lines in the native diagnostic text editor"]
async fn native_sftp_reviews_only_visible_context_without_rereading_the_file() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let folder = remote.path().join("shell directory");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("private-log.txt");
    let text = "hidden-start\nfirst\nsecond\nwarning 雪\nthird\nfourth\nhidden-end";
    fs::write(&file, text).unwrap();
    fs::write(
        folder.join("second-reading.txt"),
        "before\nsecond sample\nafter\nend\nprivate",
    )
    .unwrap();
    let trace = remote.path().join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("sftp-analysis-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read_to_string(file).unwrap(), text);
    let transfers = fs::read_to_string(trace).unwrap();
    assert_eq!(
        transfers
            .matches("OPEN /shell directory/private-log.txt")
            .count(),
        1
    );
    assert_eq!(
        transfers
            .matches("OPEN /shell directory/second-reading.txt")
            .count(),
        1
    );
    assert!(!transfers.contains("WRITE"));
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "previews read-only remote text through the native drawer in a live SSH and PowerShell split"]
async fn native_sftp_text_preview_follows_selection_and_keeps_both_shells_live() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("shell directory");
    let child = parent.join("nested");
    fs::create_dir_all(&child).unwrap();
    let name = "build 雪.txt";
    let outer = "first 雪\r\n\tsecond café\r\n\r\nlast line";
    let inner = "different directory\r\ninner 雪";
    let startup = concat!(
        "\u{feff}export VISUAL=nano\r\n",
        "alias ll='ls -l' # 雪\r\n",
        "# >>> w11term dotfiles >>>\r\n",
        "source managed-dotfiles\r\n",
        "# <<< w11term dotfiles <<<\r\n",
        "export OMIT_ME=1\r\n",
    );
    let binary = b"private header\0raw body";
    fs::write(parent.join(name), outer.as_bytes()).unwrap();
    fs::write(parent.join(".bashrc"), startup.as_bytes()).unwrap();
    fs::write(child.join(name), inner.as_bytes()).unwrap();
    fs::write(child.join("binary.dat"), binary).unwrap();
    image::RgbaImage::from_pixel(64, 32, image::Rgba([35, 150, 190, 255]))
        .save_with_format(child.join("map 雪.PNG"), image::ImageFormat::Png)
        .unwrap();
    fs::write(child.join("broken.jpeg"), b"not an encoded image").unwrap();
    let trace = remote.path().join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let keys = remote.path().join("keyboard-input.bin");
    fs::write(&keys, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("preview-transfer-trace"),
        trace.to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("sftp-text-preview-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(parent.join(name)).unwrap(), outer.as_bytes());
    assert_eq!(
        fs::read(parent.join(".bashrc")).unwrap(),
        startup.as_bytes()
    );
    assert_eq!(fs::read(child.join(name)).unwrap(), inner.as_bytes());
    assert_eq!(fs::read(child.join("binary.dat")).unwrap(), binary);
    let transfers = fs::read_to_string(trace).unwrap();
    assert_eq!(
        transfers
            .matches("OPEN /shell directory/nested/map 雪.PNG")
            .count(),
        2
    );
    assert_eq!(
        transfers
            .matches("OPEN /shell directory/nested/broken.jpeg")
            .count(),
        1
    );
    assert!(!transfers.contains("WRITE"));
    assert_eq!(fs::read(keys).unwrap(), b"after-preview");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "one shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "pages, searches and compares captured binary SFTP files in WinUI"]
async fn native_sftp_byte_preview_pages_and_jumps() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("shell directory");
    fs::create_dir_all(&parent).unwrap();
    let mut bytes: Vec<_> = (0..=u8::MAX).cycle().take(512).collect();
    bytes.extend_from_slice(b"A~\xff");
    let binary = parent.join("sample.bin");
    fs::write(&binary, &bytes).unwrap();
    // F3 F4 F5 now appears only at 499. The second row there changes
    // one printable byte and loses the final FF.
    let mut changed = bytes[..514].to_vec();
    changed[..256].fill(0);
    changed[512] = b'B';
    fs::write(parent.join("changed.bin"), &changed).unwrap();
    fs::write(parent.join("empty.bin"), []).unwrap();
    let trace = remote.path().join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("sftp-byte-preview-ui.ps1", &ssh, state.path());
    let requests = fs::read_to_string(trace).unwrap();
    // Searching again after FE FF at 254 must start one byte later.
    for offset in [0, 256, 512, 509, 65, 255] {
        let read = format!("READ {offset}");
        assert!(requests.lines().any(|line| line == read), "{requests}");
    }
    // After capturing the reference, only opening and searching changed.bin
    // and opening empty.bin should touch SFTP. Comparisons use local pages.
    let opened: Vec<_> = requests
        .lines()
        .skip_while(|line| *line != "READ 499")
        .filter_map(|line| line.strip_prefix("OPEN "))
        .collect();
    assert_eq!(
        opened,
        [
            "/shell directory/changed.bin",
            "/shell directory/changed.bin",
            "/shell directory/empty.bin"
        ],
        "{requests}"
    );
    assert!(!requests.contains("WRITE"));
    assert_eq!(
        requests.matches("OPEN ").count(),
        requests.lines().filter(|line| *line == "CLOSE").count()
    );
    assert_eq!(fs::read(binary).unwrap(), bytes);
    assert_eq!(fs::read(parent.join("changed.bin")).unwrap(), changed);
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reads a large remote log tail and refreshes it after append and rotation in WinUI"]
async fn native_sftp_tail_opens_from_the_listing_and_search_and_picks_up_rotation() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let parent = root.join("shell directory");
    fs::create_dir_all(&parent).unwrap();
    let log = parent.join("server 雪.log");
    fs::write(
        &log,
        format!(
            "{}\n2026-01-01T00:05:00.125Z winter\r\n2026-07-01T00:05:00.125Z summer\ninitial line\n",
            "x".repeat(512 * 1024)
        ),
    )
    .unwrap();
    let trace = root.join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-tail-ui.ps1", &ssh, state.path());
    let requests = fs::read_to_string(trace).unwrap();
    assert_eq!(
        requests
            .matches("OPEN /shell directory/server 雪.log")
            .count(),
        4
    );
    assert_eq!(requests.lines().filter(|line| *line == "CLOSE").count(), 4);
    assert!(!requests.contains("WRITE"));
    assert_eq!(fs::read(&log).unwrap(), b"rotated log\n");
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "follows an SFTP log in WinUI and verifies native scrolling, pause, and rotation"]
async fn native_sftp_follow_tail_reveals_new_output_and_pauses_in_flight_reads() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let parent = root.join("shell directory");
    fs::create_dir_all(&parent).unwrap();
    let lines: String = (1..=80).map(|i| format!("seed-{i:03}\n")).collect();
    let log = parent.join("engine.log");
    fs::write(&log, format!("{}\n{lines}", "x".repeat(512 * 1024))).unwrap();
    fs::write(root.join("transfer-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-follow-tail-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(&log).unwrap(), b"rotated live\n");
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares a captured remote text preview with local files through WinUI"]
async fn native_sftp_compares_local_text_against_the_captured_remote_preview() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let folder = root.join("shell directory");
    fs::create_dir_all(&folder).unwrap();
    let remote_file = folder.join("config 雪.txt");
    let original = "\u{feff}header\r\nfrom server\r\nfooter\r\n";
    fs::write(&remote_file, original).unwrap();
    let trace = root.join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let local = state.path().join("local");
    fs::create_dir(&local).unwrap();
    fs::write(local.join("same.txt"), original).unwrap();
    let changed = "header\r\nfrom local\nfooter\r\n";
    fs::write(local.join("different [local].txt"), changed).unwrap();
    fs::write(local.join("binary.txt"), b"binary\0fixture").unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-compare-local-text-ui.ps1", &ssh, state.path());
    let requests = fs::read_to_string(trace).unwrap();
    assert_eq!(
        requests
            .matches("OPEN /shell directory/config 雪.txt")
            .count(),
        1
    );
    assert_eq!(requests.lines().filter(|line| *line == "CLOSE").count(), 1);
    assert!(!requests.contains("WRITE"));
    assert_eq!(
        fs::read(&remote_file).unwrap(),
        b"external change after preview"
    );
    assert_eq!(
        fs::read(local.join("same.txt")).unwrap(),
        original.as_bytes()
    );
    assert_eq!(
        fs::read(local.join("different [local].txt")).unwrap(),
        changed.as_bytes()
    );
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "pins a remote text snapshot and compares other remote files across listings and search"]
async fn native_sftp_compares_two_remote_text_files_across_folders_and_search() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let folder = root.join("shell directory");
    let archive = folder.join("archive");
    let live = folder.join("live");
    fs::create_dir_all(&archive).unwrap();
    fs::create_dir_all(&live).unwrap();
    let baseline = "header\r\npinned\r\nfooter\r\n";
    let changed = "header\r\nlive\nfooter\r\n";
    fs::write(archive.join("config.txt"), baseline).unwrap();
    fs::write(live.join("config.txt"), changed).unwrap();
    fs::write(live.join("matching.txt"), baseline).unwrap();
    let trace = root.join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-compare-reference-ui.ps1", &ssh, state.path());
    let requests = fs::read_to_string(trace).unwrap();
    let opened: Vec<_> = requests
        .lines()
        .filter(|line| line.starts_with("OPEN "))
        .collect();
    assert_eq!(
        opened,
        [
            "OPEN /shell directory/archive/config.txt",
            "OPEN /shell directory/live/config.txt",
            "OPEN /shell directory/live/config.txt",
            "OPEN /shell directory/live/config.txt",
            "OPEN /shell directory/live/config.txt",
            "OPEN /shell directory/live/matching.txt",
        ]
    );
    assert_eq!(
        requests.lines().filter(|line| *line == "CLOSE").count(),
        opened.len()
    );
    assert!(!requests.contains("WRITE"));
    assert_eq!(
        fs::read(archive.join("config.txt")).unwrap(),
        b"archive changed"
    );
    assert_eq!(
        fs::read(live.join("config.txt")).unwrap(),
        b"header\r\nreloaded\nfooter\r\n"
    );
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares captured files from two SSH destinations through the window reference"]
async fn native_sftp_window_reference_compares_two_ssh_panes() {
    let (Source::Ssh(before), before_root, before_channels, before_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    let (Source::Ssh(after), after_root, after_channels, after_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    let before_file = before_root
        .path()
        .join("shell directory")
        .join("config.txt");
    let after_file = after_root.path().join("shell directory").join("config.txt");
    let mut current = format!(
        "header\r\nlive on second host\n{}captured past the preview limit\n",
        "x".repeat(2300)
    );
    for i in 1..=520 {
        current.push_str(&format!("additional setting {i}\n"));
    }
    for (path, contents) in [
        (&before_file, "header\r\npinned on first host\r\n"),
        (&after_file, current.as_str()),
    ] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    fs::write(after_root.path().join("posix-rename-version"), "1").unwrap();
    let before_wire = before_root.path().join("transfer-trace");
    let after_wire = after_root.path().join("transfer-trace");
    let keyboard = after_root.path().join("keyboard-input.bin");
    fs::write(&keyboard, []).unwrap();
    fs::write(&before_wire, []).unwrap();
    fs::write(&after_wire, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&serde_json::json!({
            "profiles": {"reference-ssh": before, "comparison-ssh": after}
        }))
        .unwrap(),
    )
    .unwrap();
    for (name, path) in [
        ("before-file", &before_file),
        ("after-file", &after_file),
        ("before-wire", &before_wire),
        ("after-wire", &after_wire),
    ] {
        fs::write(state.path().join(name), path.to_str().unwrap()).unwrap();
    }
    drive_gui("sftp-window-reference-ui.ps1", state.path());
    assert!(
        fs::read(&keyboard).unwrap().is_empty(),
        "comparison input reached the remote shell"
    );
    assert_eq!(fs::read(after_file).unwrap(), current.as_bytes());
    // The save checks the target once for concurrent changes before staging any writes.
    for (path, reads, alternate_reads) in [(before_wire, 1, 0), (after_wire, 5, 3)] {
        let trace = fs::read_to_string(path).unwrap();
        assert_eq!(
            trace
                .matches("OPEN /shell directory/alternate config.txt")
                .count(),
            alternate_reads
        );
        assert_eq!(
            trace.matches("OPEN /shell directory/config.txt").count(),
            reads
        );
        assert!(!trace.contains("WRITE"));
    }
    assert_eq!(before_channels.load(Ordering::Relaxed), 2);
    assert_eq!(after_channels.load(Ordering::Relaxed), 2);
    before_server.abort();
    after_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "sets separate per-profile SFTP starting folders and verifies native pickers and Explorer shortcuts"]
async fn native_sftp_transfer_dialogs_start_in_the_saved_profile_folders() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let picker = state.path().join("picker");
    let preferred = picker.join("preferred downloads");
    let upload = picker.join("preferred uploads");
    fs::create_dir_all(picker.join("usual marker")).unwrap();
    fs::create_dir_all(preferred.join("preferred marker")).unwrap();
    fs::create_dir_all(upload.join("upload marker")).unwrap();
    let outbound = b"uploaded from the default Windows folder\x00\xfe";
    fs::write(upload.join("outbound.bin"), outbound).unwrap();
    let parent = remote.path().join("shell directory");
    fs::create_dir_all(parent.join("snapshot")).unwrap();
    let bytes = b"downloaded to the saved folder\x00\xff";
    fs::write(parent.join("payload.bin"), bytes).unwrap();

    drive_mixed_gui("sftp-default-download-folder-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(preferred.join("payload.bin")).unwrap(), bytes);
    assert!(!preferred.join("snapshot").exists());
    assert!(!picker.join("payload.bin").exists());
    assert_eq!(fs::read(parent.join("outbound.bin")).unwrap(), outbound);
    assert!(!parent.join("upload marker").exists());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "downloads and cancels remote directory trees through the Windows folder picker"]
async fn native_sftp_download_folder_preserves_tree_and_existing_destination() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let picker = state.path().join("picker");
    let received = picker.join("receive here");
    let conflict = picker.join("already exists");
    let batch_received = picker.join("batch received");
    let batch_conflict = picker.join("batch conflict");
    let batch_cancelled = picker.join("batch cancelled");
    let batch_background = picker.join("batch background");
    let batch_background_conflict = picker.join("batch background conflict");
    fs::create_dir_all(&received).unwrap();
    fs::create_dir_all(conflict.join("snapshot")).unwrap();
    fs::create_dir_all(&batch_received).unwrap();
    fs::create_dir_all(&batch_conflict).unwrap();
    fs::create_dir_all(&batch_cancelled).unwrap();
    fs::create_dir_all(&batch_background).unwrap();
    fs::create_dir_all(&batch_background_conflict).unwrap();
    fs::write(batch_background_conflict.join("verified.bin"), b"user data").unwrap();
    fs::write(batch_conflict.join("verified.bin"), b"user data").unwrap();
    fs::write(received.join("neighbor.bin"), b"untouched sibling").unwrap();
    fs::write(conflict.join("snapshot/.manifest"), b"local manifest").unwrap();

    let parent = remote.path().join("shell directory");
    let source = parent.join("snapshot");
    fs::create_dir_all(source.join("data 雪/empty")).unwrap();
    let data = [0, 255, 10, 13, 128, 42, 0];
    fs::write(source.join("data 雪/trace 例.bin"), data).unwrap();
    fs::write(source.join(".manifest"), b"remote manifest\n").unwrap();
    let verified = b"verify the downloaded bytes\x00\xff";
    fs::write(parent.join("verified.bin"), verified).unwrap();
    fs::write(parent.join("z-later.bin"), b"later item").unwrap();
    let verified_time = set_fixture_modified(&parent.join("verified.bin"), 1_000_000_010);
    let snapshot_file_time =
        set_fixture_modified(&source.join("data 雪/trace 例.bin"), 1_000_000_008);
    let snapshot_root_time = set_fixture_modified(&source, 1_000_000_004);
    {
        use sha2::{Digest, Sha256};
        fs::write(
            state.path().join("verified.sha256"),
            Sha256::digest(verified)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        )
        .unwrap();
    }
    let interrupted = parent.join("interrupted/nested");
    fs::create_dir_all(&interrupted).unwrap();
    fs::write(
        interrupted.join("payload.bin"),
        vec![42; 3 * w11term::sftp::CHUNK],
    )
    .unwrap();
    for marker in ["transfer-trace", "hold-transfer-read", "keyboard-input.bin"] {
        fs::write(remote.path().join(marker), []).unwrap();
    }
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();

    drive_mixed_gui("download-sftp-folder-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read(state.path().join("accepted.bin")).unwrap(),
        verified
    );
    assert_eq!(
        fs::metadata(state.path().join("accepted.bin"))
            .unwrap()
            .modified()
            .unwrap(),
        verified_time
    );
    assert!(!state.path().join("rejected.bin").exists());
    assert_eq!(
        fs::read(batch_received.join("verified.bin")).unwrap(),
        verified
    );
    for folder in [&batch_received, &batch_conflict] {
        assert_eq!(
            fs::read(folder.join("snapshot/data 雪/trace 例.bin")).unwrap(),
            data
        );
    }
    assert_eq!(
        fs::read(batch_conflict.join("verified.bin")).unwrap(),
        b"user data"
    );
    assert!(!batch_conflict.join("z-later.bin").exists());
    assert_eq!(fs::read_dir(batch_cancelled).unwrap().count(), 0);
    for folder in [&batch_background, &batch_background_conflict] {
        assert_eq!(
            fs::read(folder.join("interrupted/nested/payload.bin")).unwrap(),
            vec![42; 3 * w11term::sftp::CHUNK]
        );
    }
    assert_eq!(
        fs::read(batch_background.join("verified.bin")).unwrap(),
        verified
    );
    assert_eq!(
        fs::read(batch_background_conflict.join("verified.bin")).unwrap(),
        b"user data"
    );

    let downloaded = received.join("snapshot");
    assert_eq!(
        fs::metadata(&downloaded).unwrap().modified().unwrap(),
        snapshot_root_time
    );
    assert_eq!(
        fs::metadata(downloaded.join("data 雪/trace 例.bin"))
            .unwrap()
            .modified()
            .unwrap(),
        snapshot_file_time
    );
    assert_eq!(
        fs::metadata(batch_received.join("verified.bin"))
            .unwrap()
            .modified()
            .unwrap(),
        verified_time
    );
    assert_eq!(
        fs::read(downloaded.join(".manifest")).unwrap(),
        b"remote manifest\n"
    );
    assert_eq!(
        fs::read(downloaded.join("data 雪/trace 例.bin")).unwrap(),
        data
    );
    assert_eq!(
        fs::read_dir(downloaded.join("data 雪/empty"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(fs::read_dir(downloaded.join("data 雪")).unwrap().count(), 2);
    assert_eq!(fs::read_dir(&downloaded).unwrap().count(), 2);
    assert_eq!(
        fs::read(received.join("neighbor.bin")).unwrap(),
        b"untouched sibling"
    );
    assert_eq!(
        fs::read_dir(&received).unwrap().count(),
        2,
        "interrupted transfer left a tree or staging directory"
    );
    assert_eq!(
        fs::read(conflict.join("snapshot/.manifest")).unwrap(),
        b"local manifest"
    );
    assert_eq!(
        fs::read_dir(conflict.join("snapshot")).unwrap().count(),
        1,
        "existing directory was merged"
    );
    assert_eq!(fs::read_dir(&conflict).unwrap().count(), 1);
    assert_eq!(
        fs::read(remote.path().join("keyboard-input.bin")).unwrap(),
        b"folder-download-live"
    );
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "one SSH shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "monitors and cancels simultaneous SFTP transfers across two native SSH panes"]
async fn native_sftp_transfers_tab_routes_cancellation_and_drawer_focus() {
    let (Source::Ssh(alpha_ssh), alpha, alpha_channels, alpha_server) = fixture_server(false).await
    else {
        unreachable!()
    };
    let (Source::Ssh(mut beta_ssh), beta, beta_channels, beta_server) = fixture_server(false).await
    else {
        unreachable!()
    };
    beta_ssh.player.reconnect = false;
    fs::write(beta.path().join("disconnect-on-eot"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let picker = state.path().join("picker");
    let alpha_target = picker.join("alpha");
    let beta_target = picker.join("beta");
    fs::create_dir_all(&alpha_target).unwrap();
    fs::create_dir_all(&beta_target).unwrap();
    let alpha_source = alpha.path().join("shell directory");
    let beta_source = beta.path().join("shell directory/beta folder");
    fs::create_dir_all(&alpha_source).unwrap();
    fs::create_dir_all(&beta_source).unwrap();
    let size = w11term::sftp::CHUNK * 3 + 7;
    let bytes = vec![2; size];
    fs::write(alpha_source.join("bulk-alpha"), vec![1; size]).unwrap();
    fs::write(alpha_source.join("queued-alpha"), b"queued").unwrap();
    fs::write(beta_source.join("payload"), &bytes).unwrap();
    for (name, root) in [("alpha-root", alpha.path()), ("beta-root", beta.path())] {
        fs::write(state.path().join(name), root.to_str().unwrap()).unwrap();
        for marker in ["transfer-trace", "hold-transfer-read"] {
            fs::write(root.join(marker), []).unwrap();
        }
    }
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":{"first-ssh":alpha_ssh,"second-ssh":beta_ssh}}))
            .unwrap(),
    )
    .unwrap();
    drive_gui("sftp-transfers-tab-ui.ps1", state.path());
    assert_eq!(fs::read_dir(alpha_target).unwrap().count(), 0);
    assert_eq!(
        fs::read(beta_target.join("beta folder/payload")).unwrap(),
        bytes
    );
    let alpha_trace = fs::read_to_string(alpha.path().join("transfer-trace")).unwrap();
    assert!(alpha_trace.contains("OPEN /shell directory/bulk-alpha"));
    assert!(!alpha_trace.contains("OPEN /shell directory/queued-alpha"));
    assert_eq!(alpha_channels.load(Ordering::Relaxed), 2);
    assert_eq!(beta_channels.load(Ordering::Relaxed), 2);
    alpha_server.abort();
    beta_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "cancels real SFTP transfers in a native SSH and PowerShell split"]
async fn native_sftp_cancel_transfer_preserves_files_and_live_shells() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let picker = state.path().join("picker");
    let parent = remote.path().join("shell directory");
    fs::create_dir(&picker).unwrap();
    fs::create_dir(&parent).unwrap();
    let chunk = w11term::sftp::CHUNK;
    let bytes: Vec<u8> = (0..(4 * chunk + 7)).map(|i| (i % 251) as u8).collect();
    fs::write(picker.join("01-first-upload"), &bytes).unwrap();
    fs::write(picker.join("02-queued-upload"), b"must stay local").unwrap();
    fs::write(picker.join("atomic-note"), b"new atomic one").unwrap();
    fs::write(parent.join("atomic-note"), b"old atomic one").unwrap();
    fs::write(remote.path().join("posix-rename-version"), "1").unwrap();
    fs::write(picker.join("retained-download"), b"keep these bytes").unwrap();
    fs::write(parent.join("retained-download"), &bytes).unwrap();
    fs::write(parent.join("verified-download"), b"same SFTP channel").unwrap();
    for marker in [
        "transfer-trace",
        "keyboard-input.bin",
        "hold-transfer-read",
        "hold-transfer-write",
    ] {
        fs::write(remote.path().join(marker), []).unwrap();
    }
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("cancel-sftp-transfer-ui.ps1", &ssh, state.path());

    assert_eq!(
        fs::read(parent.join("01-first-upload")).unwrap(),
        &bytes[..2 * chunk]
    );
    assert!(!parent.join("02-queued-upload").exists());
    assert_eq!(
        fs::read(picker.join("retained-download")).unwrap(),
        b"keep these bytes"
    );
    assert_eq!(
        fs::read(picker.join("verified-download")).unwrap(),
        b"same SFTP channel"
    );
    assert_eq!(
        fs::read_dir(&picker).unwrap().count(),
        5,
        "partial download left a temporary file"
    );
    let trace = fs::read_to_string(remote.path().join("transfer-trace")).unwrap();
    assert_eq!(
        trace.lines().take(12).collect::<Vec<_>>(),
        [
            "OPEN /shell directory/01-first-upload",
            "WRITE 0",
            &format!("WRITE {chunk}"),
            "CLOSE",
            "OPEN /shell directory/retained-download",
            "READ 0",
            &format!("READ {chunk}"),
            "CLOSE",
            "OPEN /shell directory/verified-download",
            "READ 0",
            "READ 17",
            "CLOSE",
        ]
    );
    assert_eq!(
        fs::read(parent.join("atomic-note")).unwrap(),
        b"new atomic one"
    );
    let atomic_trace: Vec<_> = trace.lines().skip(12).collect();
    assert!(
        atomic_trace
            .first()
            .is_some_and(|line| line.starts_with("OPEN /shell directory/.w11term-upload-")),
        "{atomic_trace:?}"
    );
    assert!(
        atomic_trace
            .iter()
            .any(|line| line.starts_with("POSIX-RENAME ")
                && line.ends_with("/shell directory/atomic-note")),
        "{atomic_trace:?}"
    );
    assert_eq!(
        fs::read(remote.path().join("keyboard-input.bin")).unwrap(),
        b"while-upload/after-cancel"
    );
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "persists native SFTP bookmarks across launches and scopes them to the verified SSH profile"]
async fn native_sftp_bookmarks_reopen_on_the_active_channel_and_preserve_the_old_listing_on_error()
{
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let target = remote.path().join("Pilot's Work");
    fs::create_dir_all(target.join("deeper")).unwrap();
    fs::create_dir(remote.path().join("stable")).unwrap();
    fs::write(target.join("bookmark-witness.txt"), b"target").unwrap();
    fs::write(target.join("deeper/child-witness.txt"), b"child").unwrap();
    fs::write(
        remote.path().join("stable/stable-witness.txt"),
        b"existing listing",
    )
    .unwrap();
    for log in ["authenticated-users", "keyboard-input.bin", "listing-trace"] {
        fs::write(remote.path().join(log), []).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("sftp-directory-bookmarks-ui.ps1", &ssh, state.path());
    let catalog: Value =
        serde_json::from_slice(&fs::read(state.path().join("profiles.json")).unwrap()).unwrap();
    assert!(
        catalog["profiles"]["palette-ssh"]
            .get("sftp_bookmarks")
            .is_none()
    );
    let users = fs::read_to_string(remote.path().join("authenticated-users")).unwrap();
    assert_eq!(
        users.lines().collect::<Vec<_>>(),
        ["test", "other-account", "test"]
    );
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        3,
        "only explicitly opened SSH profiles logged in"
    );
    assert_eq!(
        channels.load(Ordering::Relaxed),
        6,
        "each original shell reused its one SFTP channel"
    );
    assert!(
        fs::read(remote.path().join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    let listings = fs::read_to_string(remote.path().join("listing-trace")).unwrap();
    let directories: Vec<_> = listings
        .lines()
        .filter_map(|line| line.strip_prefix("OPENDIR "))
        .collect();
    assert_eq!(
        directories,
        [
            "/",
            "/Pilot's Work",
            "/Pilot's Work/deeper",
            "/Pilot's Work",
            "/",
            "/Pilot's Work",
            "/",
            "/stable",
            "/Pilot's Work",
            "/Pilot's Work",
        ]
    );
    assert!(target.join("bookmark-witness.txt").is_file());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews, confirms and stops native SFTP deletes in the listing and search"]
async fn native_sftp_deletes_only_reviewed_marks_and_stops_on_failure_or_request() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let folder = root.join("shell directory");
    for directory in ["a-empty", "b-occupied", "nested"] {
        fs::create_dir_all(folder.join(directory)).unwrap();
    }
    for (name, bytes) in [
        ("b-occupied/keep.txt", "inhabitant"),
        ("c-queued.txt", "should survive failure"),
        ("search-batch.txt", "root copy"),
        ("nested/search-batch.txt", "should survive stop"),
    ] {
        fs::write(folder.join(name), bytes).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    fs::write(root.join("delete-trace.jsonl"), []).unwrap();

    drive_mixed_gui("sftp-delete-marked-ui.ps1", &ssh, state.path());
    assert!(!folder.join("a-empty").exists());
    assert!(!folder.join("search-batch.txt").exists());
    for (name, bytes) in [
        ("b-occupied/keep.txt", "inhabitant"),
        ("c-queued.txt", "should survive failure"),
        ("nested/search-batch.txt", "should survive stop"),
    ] {
        assert_eq!(fs::read(folder.join(name)).unwrap(), bytes.as_bytes());
    }
    assert_eq!(
        mutation_trace(root, "delete-trace.jsonl"),
        [
            ["RMDIR", "/shell directory/a-empty"],
            ["RMDIR", "/shell directory/b-occupied"],
            ["REMOVE", "/shell directory/search-batch.txt"],
        ]
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "previews, checks and stops marked renames in the native SFTP listing and search"]
async fn native_sftp_renames_marked_entries_with_preflight_and_stop() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let folder = root.join("shell directory");
    fs::create_dir_all(folder.join("nested")).unwrap();
    for (name, bytes) in [
        ("simple-old-a.txt", "first"),
        ("simple-old-b.txt", "second"),
        ("simple-new-b.txt", "occupied"),
        ("scan-old-01.txt", "root"),
        ("nested/scan-old-02.txt", "nested"),
    ] {
        fs::write(folder.join(name), bytes).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    fs::write(root.join("rename-trace.jsonl"), []).unwrap();
    drive_mixed_gui("sftp-rename-marked-ui.ps1", &ssh, state.path());
    for (name, bytes) in [
        ("simple-new-a.txt", "first"),
        ("simple-new-b.txt", "second"),
        ("scan-new-01.txt", "root"),
        ("nested/scan-old-02.txt", "nested"),
    ] {
        assert_eq!(fs::read(folder.join(name)).unwrap(), bytes.as_bytes());
    }
    assert_eq!(
        mutation_trace(root, "rename-trace.jsonl"),
        [
            [
                "/shell directory/simple-old-a.txt",
                "/shell directory/simple-new-a.txt"
            ],
            [
                "/shell directory/simple-old-b.txt",
                "/shell directory/simple-new-b.txt"
            ],
            [
                "/shell directory/scan-old-01.txt",
                "/shell directory/scan-new-01.txt"
            ],
        ],
    );
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "copies and duplicates regular files from the native listing and recursive search over one live SSH connection"]
async fn native_sftp_copy_from_listing_and_search_keeps_both_originals() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path().join("shell directory");
    fs::create_dir_all(root.join("archive")).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("copy-first.bin"), b"original\0file").unwrap();
    fs::write(root.join("sub/copy-nested.bin"), b"nested\0file").unwrap();
    fs::write(root.join("batch-01.bin"), b"first").unwrap();
    fs::write(root.join("batch-02.bin"), b"source").unwrap();
    fs::write(root.join("batch-03.bin"), b"last").unwrap();
    fs::write(root.join("archive/batch-02.bin"), b"existing").unwrap();
    fs::write(root.join("archive/scan-copy-01.bin"), b"search first").unwrap();
    fs::write(root.join("sub/scan-copy-02.bin"), b"search second").unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("sftp-copy-ui.ps1", &ssh, state.path());
    for (path, expected) in [
        ("copy-first.bin", b"original\0file".as_slice()),
        ("archive/copy-first.bin", b"original\0file".as_slice()),
        ("sub/copy-nested.bin", b"nested\0file".as_slice()),
        ("copy-nested.bin", b"nested\0file".as_slice()),
        ("batch-01.bin", b"first".as_slice()),
        ("batch-02.bin", b"source".as_slice()),
        ("batch-03.bin", b"last".as_slice()),
        ("archive/batch-01.bin", b"first".as_slice()),
        ("archive/batch-02.bin", b"existing".as_slice()),
        ("archive/scan-copy-01.bin", b"search first".as_slice()),
        ("sub/scan-copy-02.bin", b"search second".as_slice()),
        ("scan-copy-01.bin", b"search first".as_slice()),
        ("scan-copy-02.bin", b"search second".as_slice()),
        ("scan-copy-01 copy.bin", b"search first".as_slice()),
        (
            "sub/scan-copy-search duplicate.bin",
            b"search second".as_slice(),
        ),
    ] {
        assert_eq!(fs::read(root.join(path)).unwrap(), expected);
    }
    assert!(!root.join("archive/batch-03.bin").exists());
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "filters a paginated SFTP listing while checking shell input and directory reads"]
async fn native_sftp_filename_filter_searches_all_pages_without_remote_requests() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("shell directory");
    let child = parent.join("nested");
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join("nested-content.txt"), vec![b'f'; 70_000]).unwrap();
    let fillers = 38;
    for index in 0..fillers {
        fs::write(parent.join(format!("build-{index:02}.log")), []).unwrap();
    }
    set_fixture_modified(&parent.join("build-37.log"), 2_114_380_800);
    fs::write(parent.join("zz-[Ångström].txt"), []).unwrap();
    fs::write(parent.join("zz-Ångström.txt"), []).unwrap();
    let keyboard = remote.path().join("keyboard-input.bin");
    let wire = remote.path().join("listing-trace");
    fs::write(&keyboard, []).unwrap();
    fs::write(&wire, []).unwrap();
    fs::write(remote.path().join("delete-trace.jsonl"), []).unwrap();
    fs::write(remote.path().join("rename-trace.jsonl"), []).unwrap();

    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("filter-sftp-listing-ui.ps1", &ssh, state.path());

    let trace = fs::read_to_string(wire).unwrap();
    let mut listings: Vec<(&str, usize)> = vec![];
    for request in trace.lines() {
        if let Some(path) = request.strip_prefix("OPENDIR ") {
            listings.push((path, 0));
        } else {
            assert_eq!(request, "READDIR");
            listings.last_mut().expect("OPENDIR before READDIR").1 += 1;
        }
    }
    // Each listing returns one entry per READDIR plus EOF. Filtering reads no
    // directory pages. Each recursive search reads the root and child once.
    // Each download of a marked folder lists its subtree once. Selecting a
    // descendant as well does not start a separate operation for that entry.
    assert_eq!(
        listings,
        [
            ("/shell directory", fillers + 4),
            ("/shell directory", fillers + 5),
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 5),
            ("/shell directory", fillers + 5),
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 5), // Exclusion skips opening the nested directory.
            ("/shell directory", fillers + 5), // Search file contents from the same root.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 5), // File size alone can select files from subfolders.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 5), // A date can be the only search filter.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 5), // One scan for the paginated sort fixture.
            ("/shell directory/nested", 2),
            ("/shell directory/nested", 2), // Enter another folder before using the saved search.
            ("/shell directory", fillers + 5), // A saved search reruns from its original root.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 5),
            ("/shell directory/nested", 2),
            ("/shell directory/nested", 2),
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 6), // Progress includes the completed root.
            ("/shell directory/nested", 0),    // Refresh cancelled before reading the subfolder.
            ("/shell directory", fillers + 6), // The refresh sees a newly added file.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 6), // Rename refreshes the same search.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 5), // Delete refreshes after acknowledgement.
            ("/shell directory/nested", 2),
            ("/shell directory/nested", 1), // Cancelled during the first page.
            ("/shell directory/nested", 2),
            ("/shell directory/nested", 2), // Browse from the listed entry's containing folder.
            ("/shell directory", fillers + 5), // The picker visits the parent.
            ("/shell directory/nested", 1), // The listed file moved up one folder.
            ("/shell directory", fillers + 6), // Browse to the destination.
            ("/shell directory", fillers + 6), // Find the moved file at its new path.
            ("/shell directory/nested", 1),
            ("/shell directory/missing destination", 0), // The typed path is unavailable.
            ("/shell directory", fillers + 6), // Reopen the picker at the search hit's parent.
            ("/shell directory/nested", 1),    // The picker visits the child folder.
            ("/shell directory", fillers + 5), // Moving from search rescans the same root.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 5), // Find entries on both results pages before a batch move.
            ("/shell directory/nested", 2),
            ("/move archive", 2), // Inspect the destination containing a colliding file.
            ("/shell directory", fillers + 4), // One confirmed move before the collision.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 2), // The remaining two confirmed moves.
            ("/shell directory/nested", 2),
            ("/shell directory", fillers + 1), // Stop after the current move refreshes once.
            ("/shell directory/nested", 2),
            ("/move archive", 5), // Choose a destination from the regular listing.
            ("/shell directory", fillers), // Stopping preserves the remaining listing mark.
            ("/shell directory", fillers - 1), // Finish by moving the remaining mark.
        ]
    );
    assert_eq!(
        super::remove::trace(remote.path()),
        [["REMOVE", "/shell directory/nested-renamed.txt"]]
    );
    assert_eq!(
        mutation_trace(remote.path(), "rename-trace.jsonl"),
        [
            [
                "/shell directory/nested-added.txt",
                "/shell directory/nested-renamed.txt"
            ],
            [
                "/shell directory/nested/nested-content.txt",
                "/shell directory/nested-content.txt"
            ],
            [
                "/shell directory/nested-content.txt",
                "/shell directory/nested/nested-content.txt"
            ],
            [
                "/shell directory/build-00.log",
                "/move archive/build-00.log"
            ],
            [
                "/shell directory/build-36.log",
                "/move archive/build-36.log"
            ],
            [
                "/shell directory/build-37.log",
                "/move archive/build-37.log"
            ],
            [
                "/shell directory/build-01.log",
                "/move archive/build-01.log"
            ],
            [
                "/shell directory/build-03.log",
                "/move archive/build-03.log"
            ],
            [
                "/shell directory/build-34.log",
                "/move archive/build-34.log"
            ],
        ]
    );
    assert_eq!(
        fs::read(keyboard).unwrap(),
        b"after-filter-donefilter-ssh-ready"
    );
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "moves and pins a mixed SSH/PowerShell tab with keyboard shortcuts in a real window"]
async fn native_keyboard_tab_reorder_and_pin_preserve_focus_and_live_sessions() {
    run_palette_fixture(
        "keyboard-tab-reorder-ui.ps1",
        b"before;after-right;after-select;while-pinned;last-pane",
        None,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "exercises bulk tab closing with pinned SSH, native PowerShell and Settings"]
async fn native_bulk_close_tabs_keeps_the_pinned_ssh_and_selected_shell() {
    run_palette_fixture("bulk-close-tabs-ui.ps1", b"before/after/", None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "exercises OSC 52 preferences across visible and background native panes"]
async fn native_osc52_scope_admits_only_the_selected_foreground_pane() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("osc52-focus-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "revalidates a Quick Connect match and opens the saved profile over loopback SSH"]
async fn native_saved_profile_match_uses_the_verified_profile_and_keeps_the_draft() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), root, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let trace = root.path().join("workspace-exec.bin");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("saved-profile-match-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    assert!(
        fs::read(trace).unwrap().is_empty(),
        "a draft directory leaked into the saved profile"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "searches Quick Connect history alongside a live SSH session and an unfinished draft"]
async fn native_recent_ssh_addresses_review_without_reconnecting() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), _remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("recent-addresses-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens an SSH URI, saves it explicitly with its directory, and checks the launch CLI"]
async fn native_quick_connect_verifies_the_host_without_saving_a_profile() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("workspace-exec.bin");
    fs::write(&trace, []).unwrap();
    drive_mixed_gui("quick-connect-ui.ps1", &ssh, state.path());
    // The in-place authentication test makes a fourth SSH connection, with no shell.
    assert_eq!(accepted.load(Ordering::Relaxed), 4);
    assert_eq!(opens.load(Ordering::Relaxed), 3);
    let expected =
        w11term::workspace::SshStartup::new(&ssh, "/srv/Pilot's Work".into(), String::new())
            .unwrap()
            .exec_request();
    // The Quick Connect pane and the fresh saved profile must use the same
    // directory. The CLI launch still requests the default shell.
    assert_eq!(fs::read_to_string(trace).unwrap(), expected.repeat(2));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "connects using a reviewed OpenSSH alias and a real private key without saving a profile"]
async fn native_openssh_alias_connects_once_with_the_reviewed_identity() {
    use russh::keys::{Algorithm, PrivateKey, ssh_key::LineEnding};

    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let identity = state.path().join("one time identity");
    fs::write(
        &identity,
        key.to_openssh(LineEnding::LF).unwrap().as_bytes(),
    )
    .unwrap();
    fs::write(
        remote.path().join("authorized-key"),
        key.public_key().to_openssh().unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("host-key-fingerprint"),
        ssh.host_key.as_ref().unwrap(),
    )
    .unwrap();
    let key_path = identity.to_str().unwrap().replace('\\', "/");
    fs::write(
        state.path().join("config"),
        format!(
            r#"Host blocked-route
    ProxyCommand unused %h
Host blocked-trust
    StrictHostKeyChecking no
Host palette-ssh
    HostName {}
    Port {}
    User {}
    HostKeyAlias one-time-config.test
    IdentityFile "{key_path}"
"#,
            ssh.host, ssh.port, ssh.user,
        ),
    )
    .unwrap();

    drive_mixed_gui("openssh-connect-once-ui.ps1", &ssh, state.path());
    // Connect once and Test connection authenticate independently. Only the first opens a shell.
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    assert_eq!(opens.load(Ordering::Relaxed), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "saves an unsaved SSH pane as a reusable profile without replacing its connection"]
async fn native_saving_an_ssh_profile_keeps_the_original_live_pane() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), _remote, opens, server) =
        fixture_counting_accepts(false, 3, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("save-live-ssh-profile-ui.ps1", &ssh, state.path());
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "original and fresh profile"
    );
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        2,
        "one login per live pane"
    );
    server.abort();
}

#[test]
#[ignore = "reviews and applies a selected SSH profile bundle rollout in the Windows editor"]
fn native_dotfile_rollout_updates_reviewed_saved_profiles() {
    use w11term::sftp::{DotfileBundle, DotfileShell};

    let state = tempfile::tempdir().unwrap();
    let key = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let baseline = state.path().join("previous.json");
    fs::write(&baseline, br#"{"version":1,"bash":"PS1=before"}"#).unwrap();
    let pinned = DotfileBundle::load(&baseline)
        .unwrap()
        .content_version(DotfileShell::Bash)
        .unwrap();
    let profile = |host: &str, shell: &str, pin: Option<&str>| {
        json!({
            "host": host, "user": "operator", "auth": "agent", "host_key": key,
            "dotfiles": {
                "host": host, "user": "operator", "port": 22, "fingerprint": key, "home": "/home/operator",
                "shell": shell, "bundle": "previous.json", "bundle_sha256": pin,
            },
        })
    };
    fs::write(state.path().join("profiles.json"), json!({"profiles": {
        "East": profile("east.example.test", "bash", Some(&pinned)),
        "West": profile("west.example.test", "fish", None),
        "Other": profile("other.example.test", "bash", None),
        "Fixture local": {"backend": "local", "executable": "powershell.exe", "args": ["-NoProfile", "-NoLogo"]},
    }}).to_string()).unwrap();
    fs::write(
        state.path().join("revision.json"),
        br#"{"version":1,"bash":"PS1=reviewed","fish":"set -g fish_greeting reviewed"}"#,
    )
    .unwrap();
    drive_gui("dotfile-rollout-ui.ps1", state.path());
}

#[test]
#[ignore = "reuses pinned SSH bundles in a separate Windows profile without transferring approval"]
fn native_ssh_bundle_reuse_preserves_target_and_source_pins() {
    use super::utilities::{executable, tool_sha256};
    use w11term::sftp::{DotfileBundle, DotfileShell, UtilityArchitecture};

    let state = tempfile::tempdir().unwrap();
    let root = state.path();
    let prompt = root.join("prompt.json");
    fs::write(&prompt, br#"{"version":1,"bash":"PS1=original"}"#).unwrap();
    let prompt_pin = DotfileBundle::load(&prompt)
        .unwrap()
        .content_version(DotfileShell::Bash)
        .unwrap();
    let rg = executable(UtilityArchitecture::X86_64, None);
    let tools = json!({"version": 1, "name": "portable", "tools": [{
        "name": "rg", "builds": [{
            "architecture": "x86_64", "path": "rg", "sha256": tool_sha256(&rg),
        }],
    }]})
    .to_string();
    fs::write(root.join("rg"), rg).unwrap();
    fs::write(root.join("tools.json"), &tools).unwrap();

    let key = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let catalog = json!({"profiles": {
        "East": {
            "host": "east.example.test", "user": "operator", "auth": "agent", "host_key": key,
            "dotfiles": {
                "host": "east.example.test", "user": "operator", "port": 22,
                "fingerprint": key, "home": "/home/operator", "shell": "bash",
                "bundle": "prompt.json", "bundle_sha256": prompt_pin,
            },
            "tool_bundle": {
                "host": "east.example.test", "user": "operator", "port": 22,
                "fingerprint": key, "home": "/home/operator", "name": "portable",
                "bin_directory": ".local/bin", "add_to_path": {"shell": "fish"},
                "bundle": "tools.json", "manifest_sha256": tool_sha256(tools.as_bytes()),
            },
        },
        "West": {
            "host": "west.example.test", "user": "admin", "port": 2222, "auth": "agent",
            "host_key": format!("SHA256:{}A", "B".repeat(42)),
        },
    }});
    let path = root.join("profiles.json");
    fs::write(&path, catalog.to_string()).unwrap();
    drive_gui("ssh-bundle-reuse-ui.ps1", root);

    let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["profiles"]["East"], catalog["profiles"]["East"]);
    let west = &saved["profiles"]["West"];
    let target = &catalog["profiles"]["West"];
    assert_eq!(west["host_key"], target["host_key"]);
    for section in ["dotfiles", "tool_bundle"] {
        let approval = &west[section];
        assert_eq!(approval["fingerprint"], target["host_key"]);
        assert_eq!(approval["host"], target["host"]);
        assert_eq!(approval["user"], target["user"]);
        assert_eq!(approval["port"], target["port"]);
        assert_eq!(approval["home"], "/srv/west");
    }
    assert_eq!(west["dotfiles"]["shell"], "bash");
    assert!(west["tool_bundle"]["add_to_path"].is_null());
}

#[test]
#[ignore = "audits saved SSH tool approvals, prepares pinned downloads and opens an existing Windows profile draft"]
fn native_tool_profile_audit_filters_refreshes_and_preserves_a_draft() {
    let state = tempfile::tempdir().unwrap();
    let root = state.path();
    let key = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let manifest = |sha256: String| {
        json!({"version": 1, "name": "fleet", "tools": [{"name": "rg", "builds": [{
            "architecture": "x86_64", "path": "rg", "sha256": sha256,
        }, {
            "architecture": "x86_64", "sha256": sha256,
            "download": {"format": "raw", "url": "https://tools.example.test/rg"},
        }]}]})
        .to_string()
    };
    let executable = super::utilities::executable(w11term::sftp::UtilityArchitecture::X86_64, None);
    let previous = manifest(super::utilities::tool_sha256(&executable));
    let current = manifest("b".repeat(64));
    let previous_pin = super::utilities::tool_sha256(previous.as_bytes());
    let current_pin = super::utilities::tool_sha256(current.as_bytes());
    fs::write(root.join("previous-tools.json"), previous).unwrap();
    fs::write(root.join("west-tools.json"), &current).unwrap();
    fs::write(root.join("east-tools.json"), current).unwrap();
    fs::write(root.join("rg"), executable).unwrap();
    let profile = |host: &str, bundle: &str, pin: Option<&str>| {
        json!({
            "host": host, "user": "ops", "auth": "agent", "host_key": key,
            "tool_bundle": {
                "host": host, "user": "ops", "port": 22, "fingerprint": key, "home": "/home/ops",
                "name": "fleet", "bin_directory": ".local/bin", "bundle": bundle,
                "manifest_sha256": pin,
            },
        })
    };
    let mut north = profile("north.example.test", "east-tools.json", None);
    north["tool_bundle"]["add_to_path"] = json!({"shell": "fish", "fish_config_dir": "../fish"});
    fs::write(
        root.join("profiles.json"),
        json!({"profiles": {
            "East": profile("east.example.test", "east-tools.json", Some(&current_pin)),
            "West": profile("west.example.test", "west-tools.json", Some(&previous_pin)),
            "North": north,
            "Missing": profile("missing.example.test", "missing.json", None),
            "Fixture local": {"backend": "local", "executable": "powershell.exe"},
        }})
        .to_string(),
    )
    .unwrap();
    drive_gui("tool-profile-audit-ui.ps1", root);
}

#[test]
#[ignore = "verifies candidate builds and rolls out or restores tool manifests in Windows"]
fn native_tool_profile_rollout_preserves_the_open_profile_draft() {
    let state = tempfile::tempdir().unwrap();
    let root = state.path();
    let key = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let manifest =
        |commands: &[(&str, char)]| {
            let tools: Vec<_> = commands.iter().map(|(name, pin)| {
            json!({"name": name, "builds": [{
                "architecture": "x86_64", "path": name, "sha256": pin.to_string().repeat(64),
            }]})
        }).collect();
            json!({"version": 1, "name": "fleet", "tools": tools}).to_string()
        };
    let before = manifest(&[("rg", 'a'), ("ncdu", 'c')]);
    let cached_tool =
        super::utilities::executable(w11term::sftp::UtilityArchitecture::X86_64, None);
    let tool_pin = super::utilities::tool_sha256(&cached_tool);
    fs::write(root.join("candidate-executable"), cached_tool).unwrap();
    let mut next: serde_json::Value =
        serde_json::from_str(&manifest(&[("rg", 'b'), ("jq", 'd')])).unwrap();
    next["tools"][0]["builds"] = json!([
        {"architecture": "x86_64", "sha256": &tool_pin,
         "download": {"format": "raw", "url": "https://tools.example.test/rg"}},
        {"architecture": "aarch64", "path": "rg-arm64", "sha256": "e".repeat(64)},
    ]);
    next["tools"][1]["builds"][0]["sha256"] = json!(tool_pin);
    let next = next.to_string();
    let previous_pin = super::utilities::tool_sha256(before.as_bytes());
    let next_pin = super::utilities::tool_sha256(next.as_bytes());
    fs::write(root.join("previous.json"), before).unwrap();
    fs::write(root.join("Fleet revision.json"), next).unwrap();
    fs::write(root.join("candidate-pin"), next_pin).unwrap();
    let profile = |host: &str, pin: Option<&str>| {
        json!({
            "host": host, "user": "ops", "auth": "agent", "host_key": key,
            "tool_bundle": {
                "host": host, "user": "ops", "port": 22, "fingerprint": key, "home": "/home/ops",
                "name": "fleet", "bin_directory": ".local/bin", "bundle": "previous.json",
                "manifest_sha256": pin, "add_to_path": {"shell": "bash"},
            },
        })
    };
    let mut different = profile("different.example.test", None);
    different["tool_bundle"]["bin_directory"] = json!(".local/other");
    fs::write(
        root.join("profiles.json"),
        json!({"profiles": {
            "East": profile("east.example.test", Some(&previous_pin)),
            "West": profile("west.example.test", None),
            "Other": profile("other.example.test", Some(&previous_pin)),
            "Different": different,
        }})
        .to_string(),
    )
    .unwrap();
    drive_gui("tool-profile-rollout-ui.ps1", root);
}

#[test]
#[ignore = "selects SSH key, dotfiles and tool bundles through native dialogs and saves a profile"]
fn native_ssh_identity_picker_preserves_draft_and_saves_the_selected_path() {
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("profiles.json"),
        br#"{"profiles":{"fixture":{"host":"example.test","user":"test","auth":"identity","identity":"missing-key-folder/original-key"}}}"#,
    )
    .unwrap();
    for (name, architecture) in [
        ("operator-x64", w11term::sftp::UtilityArchitecture::X86_64),
        ("operator-arm", w11term::sftp::UtilityArchitecture::Aarch64),
    ] {
        fs::write(
            state.path().join(name),
            super::utilities::executable(architecture, None),
        )
        .unwrap();
    }
    let mut revision =
        super::utilities::executable(w11term::sftp::UtilityArchitecture::X86_64, None);
    revision[255] = 1;
    fs::write(state.path().join("operator-x64-next"), revision).unwrap();
    drive_gui("ssh-identity-picker-ui.ps1", state.path());
}

#[test]
#[ignore = "discovers test WSL registrations and opens them as native ConPTY panes"]
fn native_wsl_profiles_launch_from_the_menu_and_restore_a_workspace() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("wsl-profiles-ui.ps1", state.path());
}

#[test]
#[ignore = "inserts Explorer drop payloads into PowerShell and named WSL panes through ConPTY"]
fn native_shell_path_drops_target_the_right_pane_without_submitting() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("drop-shell-paths-ui.ps1", state.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "edits profile colors and live overrides through WinUI, including a saved workspace"]
async fn native_profile_tab_colors_follow_focused_panes_and_new_launches() {
    let (Source::Ssh(ssh), _remote, opens, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("profile-tab-colors-ui.ps1", &ssh, state.path());
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "toggles the previously focused live SSH or PowerShell pane across splits, tabs and Settings"]
async fn native_previous_pane_reuses_live_shells_across_tabs_and_skips_closed_panes() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let keyboard = remote.path().join("keyboard-input.bin");
    fs::write(&keyboard, []).unwrap();
    // Closing the split can deliver a late resize between the characters of
    // the final echo. Keep the SSH byte and shell identity assertions below.
    fs::write(remote.path().join("quiet-resize"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("focus-previous-pane-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(keyboard).unwrap(), b"ssh-split;ssh-restored");
    assert_eq!(channels.load(Ordering::Relaxed), 2, "two SSH shells");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps native drawer activation keys out of SSH and restores typing when the terminal canvas is clicked"]
async fn native_sftp_file_rows_own_keyboard_focus_until_the_canvas_is_clicked() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    fs::create_dir(remote.path().join("projects")).unwrap();
    fs::write(remote.path().join("note.txt"), []).unwrap();
    let keyboard = remote.path().join("keyboard-input.bin");
    fs::write(&keyboard, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("drawer-key-trace"),
        keyboard.to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("sftp-drawer-focus-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read(keyboard).unwrap(),
        b"canvas-typedsearch-canvas-typed"
    );
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "inserts a Files draft after Bash redraws the empty prompt on an SSH PTY resize"]
async fn native_sftp_draft_inserts_after_bash_prompt_redraw() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let folder = root.join("draft files");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("probe.txt"), []).unwrap();
    fs::write(
        root.join("copy-history.vt"),
        b"\x1b]7;file://127.0.0.1/draft%20files\x07\x1b]133;A\x07$ \x1b]133;B\x07",
    )
    .unwrap();
    fs::write(root.join("redraw-on-resize"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-draft-resize-ui.ps1", &ssh, state.path());

    assert_eq!(
        fs::read(root.join("keyboard-input.bin")).unwrap(),
        b"ls -ld -- '/draft files/probe.txt'"
    );
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "navigates literal remote paths and folder history through the native SFTP drawer"]
async fn native_go_to_folder_recovers_and_preserves_the_listing_on_error() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("Pilot's $Logs [2026]");
    let child = parent.join("year 1 雪");
    fs::create_dir(remote.path().join("shell directory")).unwrap();
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join("witness.txt"), b"still here").unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    let listings = remote.path().join("listing-trace");
    fs::write(&trace, []).unwrap();
    fs::write(&listings, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("sftp-go-to-folder-ui.ps1", &ssh, state.path());

    let wire = fs::read_to_string(listings).unwrap();
    let opened: Vec<_> = wire
        .lines()
        .filter_map(|line| line.strip_prefix("OPENDIR "))
        .collect();
    let parent = "/Pilot's $Logs [2026]";
    let child = "/Pilot's $Logs [2026]/year 1 雪";
    assert_eq!(
        opened,
        [
            "/shell directory",
            parent,
            child,
            "/Pilot's $Logs [2026]/year 1 雪/missing",
            parent,
            child,  // Forward while the destination is missing.
            child,  // Retry after the server restores it.
            child,  // Refresh after an independent change on the server.
            "/",    // One direct jump over the intermediate parent.
            parent, // Jump directly to the original filtered visit.
            "/",    // Jump forward past the child without dropping it.
            child,  // Back to the exact filtered listing.
            parent,
            "/",
            parent,
            "/",
            child,  // Reopen a previously visited folder from the replaced branch.
            parent, // Up selects the child.
            child,  // Back from the parent.
            "/",    // Back returns to the directory the picker opened from.
        ]
    );
    assert_eq!(fs::read(trace).unwrap(), b"after-navigation");
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares two remote folders using a captured inventory in the native SFTP drawer"]
async fn native_sftp_compares_two_folders_against_captured_metadata() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let root = remote.path();
    let archive = root.join("shell directory/archive");
    let live = root.join("shell directory/live");
    for folder in [&archive, &live] {
        fs::create_dir_all(folder.join("nested")).unwrap();
        directory_junction(folder, "link", "nested");
    }
    fs::write(archive.join("nested/data.txt"), b"old").unwrap();
    fs::write(live.join("nested/data.txt"), b"current!").unwrap();
    let mtime = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_100);
    for (folder, bytes) in [(&archive, b"old"), (&live, b"new")] {
        let path = folder.join("same-metadata.txt");
        fs::write(&path, bytes).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(mtime))
            .unwrap();
        for name in ["same-missing.txt", "same-other.txt"] {
            let path = folder.join(name);
            fs::write(&path, b"same").unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(mtime))
                .unwrap();
        }
    }
    fs::write(archive.join("removed.txt"), []).unwrap();
    fs::write(live.join("added.txt"), []).unwrap();
    for index in 0..240 {
        fs::write(live.join(format!("bulk-{index:03}.txt")), []).unwrap();
    }
    let trace = root.join("transfer-trace");
    let listing = root.join("listing-trace");
    fs::write(&trace, []).unwrap();
    fs::write(&listing, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-compare-folders-ui.ps1", &ssh, state.path());
    let packets = fs::read_to_string(trace).unwrap();
    assert_eq!(
        packets
            .lines()
            .filter(|line| line.starts_with("OPEN "))
            .collect::<Vec<_>>(),
        [
            "OPEN /shell directory/archive/same-metadata.txt",
            "OPEN /shell directory/live/same-metadata.txt",
            "OPEN /shell directory/archive/same-metadata.txt",
            "OPEN /shell directory/live/same-metadata.txt",
            "OPEN /shell directory/archive/same-metadata.txt",
            "OPEN /shell directory/live/same-metadata.txt",
            "OPEN /shell directory/archive/same-missing.txt",
            "OPEN /shell directory/archive/same-other.txt",
            "OPEN /shell directory/live/same-other.txt",
        ],
        "only explicit text comparison and SHA-256 verification read file data"
    );
    let scans = fs::read_to_string(listing).unwrap();
    assert!(
        !scans
            .lines()
            .any(|line| line.starts_with("OPENDIR ") && line.ends_with("/link")),
        "comparison traversed a symbolic link"
    );
    assert_eq!(
        scans
            .lines()
            .filter(|line| *line == "OPENDIR /shell directory/live/nested")
            .count(),
        4,
        "only the three scans and the successful reveal list the nested folder"
    );
    assert_eq!(opens.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares folders over two separately authenticated SSH panes"]
async fn native_sftp_window_folder_comparison_reads_each_original_connection() {
    let (Source::Ssh(before), before_root, before_channels, before_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    let (Source::Ssh(after), after_root, after_channels, after_server) =
        fixture_server(false).await
    else {
        unreachable!()
    };
    let nested = "nested/config/payload.bin";
    let payload = b"\x00\xffnested\r\n\x80";
    for (root, contents, unique) in [
        (before_root.path(), "old", "source-only.txt"),
        (
            after_root.path(),
            "current from second host",
            "current-only.txt",
        ),
    ] {
        let directory = root.join("shell directory");
        fs::create_dir_all(directory.join("nested/config")).unwrap();
        fs::write(directory.join(nested), payload).unwrap();
        fs::write(root.join("mkdir-trace"), []).unwrap();
        fs::write(directory.join("config.txt"), contents).unwrap();
        fs::write(directory.join(unique), []).unwrap();
        let stable = directory.join("stable.txt");
        fs::write(&stable, b"same").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(stable)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_409)),
            )
            .unwrap();
        fs::write(root.join("transfer-trace"), []).unwrap();
    }
    let binary: Vec<u8> = (0u8..=255).cycle().take(96 * 1024 + 23).collect();
    let source = before_root.path().join("shell directory/source-only.txt");
    fs::write(&source, &binary).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&serde_json::json!({
            "profiles": {"reference-ssh": before, "comparison-ssh": after},
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("source-file"),
        before_root
            .path()
            .join("shell directory/config.txt")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("current-folder"),
        after_root.path().join("shell directory").to_str().unwrap(),
    )
    .unwrap();
    drive_gui("sftp-window-folder-comparison-ui.ps1", state.path());
    let approved = after_root.path().join("approved-copy.bin");
    assert_eq!(fs::read(&source).unwrap(), binary);
    assert_eq!(fs::read(approved).unwrap(), binary);
    assert_eq!(
        fs::read(after_root.path().join("pinned-copy.bin")).unwrap(),
        binary
    );
    assert_eq!(
        fs::read(after_root.path().join("late-reply.bin")).unwrap(),
        binary
    );
    for root in [before_root.path(), after_root.path()] {
        assert_eq!(
            fs::read(root.join("shell directory").join(nested)).unwrap(),
            payload
        );
    }
    assert_eq!(
        fs::read(before_root.path().join("mkdir-trace")).unwrap(),
        b""
    );
    assert_eq!(
        fs::read_to_string(after_root.path().join("mkdir-trace"))
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["/shell directory/nested", "/shell directory/nested/config"]
    );
    for (root, channels, server) in [
        (before_root.path(), before_channels, before_server),
        (after_root.path(), after_channels, after_server),
    ] {
        let trace = fs::read_to_string(root.join("transfer-trace")).unwrap();
        let mut opened: Vec<_> = trace
            .lines()
            .filter(|line| line.starts_with("OPEN "))
            .collect();
        // Most recent first. A late collision reads the source but stages no file.
        for (path, destination) in [
            ("source-only.txt", Some("nested/")),
            ("source-only.txt", None),
            ("source-only.txt", Some("")),
            (nested, Some("nested/config/")),
            ("source-only.txt", Some("")),
        ] {
            if root == before_root.path() {
                assert_eq!(
                    opened.pop().unwrap(),
                    format!("OPEN /shell directory/{path}")
                );
            } else if let Some(folder) = destination {
                let prefix = format!("OPEN /shell directory/{folder}.w11term-copy-");
                let token = opened
                    .pop()
                    .unwrap()
                    .strip_prefix(prefix.as_str())
                    .and_then(|name| name.strip_suffix(".tmp"))
                    .unwrap();
                assert_eq!(token.len(), 32);
                assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
            }
        }
        assert_eq!(
            opened,
            [
                "OPEN /shell directory/config.txt",
                "OPEN /shell directory/config.txt",
                "OPEN /shell directory/config.txt",
                "OPEN /shell directory/stable.txt",
            ],
            "the GUI and CLI opened only the selected files on each SSH peer",
        );
        assert_eq!(channels.load(Ordering::Relaxed), 2);
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares a retained folder baseline after closing its original SSH pane"]
async fn native_sftp_saved_folder_baseline_checks_a_later_deployment() {
    let (Source::Ssh(before), before_root, _, before_server) = fixture_server(false).await else {
        unreachable!()
    };
    let (Source::Ssh(after), after_root, _, after_server) = fixture_server(false).await else {
        unreachable!()
    };
    for (root, changed) in [(before_root.path(), "old"), (after_root.path(), "new")] {
        let directory = root.join("shell directory");
        fs::create_dir_all(&directory).unwrap();
        fs::create_dir_all(directory.join("nested/kept/generated")).unwrap();
        fs::create_dir(directory.join("nested/outside")).unwrap();
        for (name, contents) in [
            ("config.txt", changed),
            ("keep.txt", "unchanged"),
            ("plain.txt", "metadata only"),
            ("nested/kept/sample.txt", "unchanged"),
        ] {
            let path = directory.join(name);
            fs::write(&path, contents).unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(
                    fs::FileTimes::new()
                        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_409)),
                )
                .unwrap();
        }
        fs::write(root.join("transfer-trace"), []).unwrap();
    }
    let reference = before_root.path().join("shell directory");
    fs::write(reference.join("removed.txt"), b"present in baseline").unwrap();
    fs::write(reference.join("type.txt"), b"was a file").unwrap();
    fs::create_dir(after_root.path().join("shell directory/type.txt")).unwrap();

    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&serde_json::json!({
            "profiles": {"baseline-ssh": before, "deployment-ssh": after},
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("deployed-config"),
        after_root
            .path()
            .join("shell directory/config.txt")
            .to_str()
            .unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("reference-config"),
        reference.join("config.txt").to_str().unwrap(),
    )
    .unwrap();
    let listing = after_root.path().join("listing-trace");
    fs::write(&listing, []).unwrap();
    fs::write(
        state.path().join("deployment-listing-trace"),
        listing.to_str().unwrap(),
    )
    .unwrap();
    drive_gui("sftp-folder-baseline-ui.ps1", state.path());
    for (root, expected) in [
        (
            before_root.path(),
            vec![
                "config.txt",
                "keep.txt",
                "removed.txt",
                "type.txt",
                "config.txt",
                "keep.txt",
                "removed.txt",
                "type.txt",
                "config.txt",
            ],
        ),
        (
            after_root.path(),
            vec![
                "config.txt",
                "config.txt",
                "keep.txt",
                "keep.txt",
                "keep.txt",
                "config.txt",
                "config.txt",
                "config.txt",
                "config.txt",
                "keep.txt",
            ],
        ),
    ] {
        let trace = fs::read_to_string(root.join("transfer-trace")).unwrap();
        assert_eq!(
            trace
                .lines()
                .filter_map(|line| line.strip_prefix("OPEN /shell directory/"))
                .collect::<Vec<_>>(),
            expected,
        );
    }
    before_server.abort();
    after_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares a Windows folder selected in the native picker with a live SFTP inventory"]
async fn native_sftp_compares_a_windows_folder_with_the_remote_listing() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let remote_folder = root.join("shell directory");
    fs::create_dir_all(remote_folder.join("nested")).unwrap();
    fs::write(remote_folder.join("nested/config.txt"), b"current!").unwrap();
    fs::write(remote_folder.join("case.txt"), []).unwrap();
    fs::write(remote_folder.join("remote-only.txt"), []).unwrap();
    directory_junction(&remote_folder, "jump", "nested");
    let trace = root.join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let listing = root.join("listing-trace");
    fs::write(&listing, []).unwrap();

    let state = tempfile::tempdir().unwrap();
    let picker = state.path().join("picker");
    let local = picker.join("Windows reference 雪");
    let outside = picker.join("outside");
    fs::create_dir_all(local.join("nested")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(local.join("nested/config.txt"), b"old").unwrap();
    fs::write(local.join("CASE.txt"), []).unwrap();
    fs::write(local.join("local-only.txt"), []).unwrap();
    fs::write(outside.join("outside-only.txt"), b"outside the selection").unwrap();
    directory_junction(&local, "jump", outside.to_str().unwrap());
    fs::write(
        state.path().join("canonical-picker-directory"),
        fs::canonicalize(&local).unwrap().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("sftp-compare-windows-folder-ui.ps1", &ssh, state.path());
    let reads = fs::read_to_string(trace).unwrap();
    assert_eq!(
        reads
            .lines()
            .filter(|line| line.starts_with("OPEN "))
            .collect::<Vec<_>>(),
        ["OPEN /shell directory/nested/config.txt"],
        "only the explicit text comparison opened remote files"
    );
    assert!(
        !fs::read_to_string(listing)
            .unwrap()
            .contains("OPENDIR /shell directory/jump"),
        "comparison traversed the remote link"
    );
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "the terminal and its existing SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "measures folder contents and retains a stopped scan in the native SFTP drawer"]
async fn native_sftp_folder_contents_reports_and_stops_a_recursive_scan() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let folder = root.join("shell directory");
    fs::create_dir_all(folder.join("sub")).unwrap();
    fs::write(folder.join("payload.bin"), vec![1; 4096]).unwrap();
    fs::write(folder.join("sub/extra.bin"), vec![2; 1024]).unwrap();
    directory_junction(&folder, "link-to-sub", "sub");
    let trace = root.join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let listing = root.join("listing-trace");
    fs::write(&listing, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-folder-contents-ui.ps1", &ssh, state.path());
    assert!(fs::read(trace).unwrap().is_empty());
    assert!(
        !fs::read_to_string(listing)
            .unwrap()
            .contains("OPENDIR /shell directory/link-to-sub")
    );
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "shows and refreshes remote filesystem capacity through the native SFTP drawer"]
async fn native_sftp_filesystem_space_refreshes_the_current_folder() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let folder = root.join("shell directory");
    fs::create_dir_all(folder.join("child")).unwrap();
    fs::write(folder.join("keep.txt"), b"original file").unwrap();
    fs::write(
        root.join("fixture-space.json"),
        crate::filesystem_space::fixture_stats(262144, 0).to_string(),
    )
    .unwrap();
    let trace = root.join("properties-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-filesystem-space-ui.ps1", &ssh, state.path());
    let requests = fs::read_to_string(trace).unwrap();
    assert_eq!(
        requests
            .lines()
            .filter(|line| line.starts_with("STATVFS "))
            .collect::<Vec<_>>(),
        [
            "STATVFS /shell directory",
            "STATVFS /shell directory",
            "STATVFS /shell directory/child",
            "STATVFS /shell directory/child",
        ]
    );
    assert_eq!(fs::read(folder.join("keep.txt")).unwrap(), b"original file");
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "selects visible SFTP entries and reaches drawer actions at the minimum native window size"]
async fn native_short_sftp_drawer_keeps_entries_and_actions_reachable() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    fs::create_dir(remote.path().join("projects")).unwrap();
    for i in 0..35 {
        fs::write(remote.path().join(format!("entry-{i:02}.txt")), []).unwrap();
    }
    let keyboard = remote.path().join("keyboard-input.bin");
    fs::write(&keyboard, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("short-sftp-drawer-ui.ps1", &ssh, state.path());
    assert!(fs::read(keyboard).unwrap().is_empty());
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "one shell and one SFTP subsystem"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "creates remote folders through the native SFTP drawer while a PowerShell pane is live"]
async fn native_new_folder_uses_the_selected_sftp_parent_and_preserves_existing_entries() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("shell directory").join("projects");
    let existing = parent.join("kept");
    fs::create_dir_all(&existing).unwrap();
    let directory_sentinel = b"keep\0the\x80child";
    fs::write(existing.join("sentinel.bin"), directory_sentinel).unwrap();
    let state = tempfile::tempdir().unwrap();
    let raced_file = [0, 255, 17, 13, 10, 128];
    fs::write(state.path().join("collision.bin"), raced_file).unwrap();
    let mkdir_trace = remote.path().join("mkdir-trace");
    fs::write(&mkdir_trace, []).unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();

    drive_mixed_gui("new-folder-ui.ps1", &ssh, state.path());

    let mut names: Vec<_> = fs::read_dir(&parent)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["Logs 雪 (1)", "kept", "raced.bin"]);
    assert!(parent.join("Logs 雪 (1)").is_dir());
    assert_eq!(
        fs::read(existing.join("sentinel.bin")).unwrap(),
        directory_sentinel
    );
    assert_eq!(fs::read(parent.join("raced.bin")).unwrap(), raced_file);
    assert_eq!(
        fs::read_to_string(mkdir_trace)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "/shell directory/projects/kept",
            "/shell directory/projects/raced.bin",
            "/shell directory/projects/Logs 雪 (1)",
        ],
        "cancel sends no MKDIR and each confirmed action uses the canonical parent"
    );
    assert_eq!(fs::read(trace).unwrap(), b"folder-ssh-resumed");
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one SSH shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "renames a file and a nonempty directory through a live mixed SSH/PowerShell drawer"]
async fn native_rename_uses_the_selected_sftp_entry_and_preserves_existing_destinations() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("shell directory");
    fs::create_dir_all(parent.join("original folder")).unwrap();
    let file = b"file\x00\x80\xff";
    let child = b"directory contents\x00\x95";
    let collision = b"created while the dialog was open\x00\xf0";
    fs::write(parent.join("before.bin"), file).unwrap();
    fs::write(parent.join("original folder/inside.bin"), child).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("collision.bin"), collision).unwrap();
    let wire = remote.path().join("rename-trace.jsonl");
    let keyboard = remote.path().join("keyboard-input.bin");
    fs::write(&wire, []).unwrap();
    fs::write(&keyboard, []).unwrap();

    drive_mixed_gui("rename-entry-ui.ps1", &ssh, state.path());

    assert!(!parent.join("before.bin").exists());
    assert!(!parent.join("original folder").exists());
    assert_eq!(fs::read(parent.join("Report 雪.bin")).unwrap(), file);
    assert_eq!(fs::read(parent.join("raced.bin")).unwrap(), collision);
    assert_eq!(
        fs::read(parent.join("build results/inside.bin")).unwrap(),
        child
    );
    let pairs: Vec<[String; 2]> = fs::read_to_string(wire)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        pairs,
        [
            [
                "/shell directory/before.bin",
                "/shell directory/Report 雪.bin"
            ],
            [
                "/shell directory/original folder",
                "/shell directory/build results"
            ],
        ]
    );
    assert_eq!(fs::read(keyboard).unwrap(), b"rename-ssh-ready");
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one SSH shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "deletes only explicitly confirmed SFTP entries through the native drawer and preserves link targets across reconnect"]
async fn native_delete_keeps_cancelled_entries_links_targets_and_nonempty_folders() {
    let (Source::Ssh(mut ssh), remote, _, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    ssh.player.reconnect = true;
    let root = remote.path();
    let parent = root.join("shell directory");
    fs::create_dir_all(parent.join("full")).unwrap();
    fs::create_dir(parent.join("empty")).unwrap();
    fs::create_dir(parent.join("missing-target")).unwrap();
    for (name, data) in [
        ("keep.txt", "cancelled"),
        ("purge.bin", "temporary"),
        ("race.txt", "changed before confirmation"),
        ("full/child", "untouched"),
    ] {
        fs::write(parent.join(name), data).unwrap();
    }
    directory_junction(&parent, "directory-link", "full");
    directory_junction(&parent, "dangling-link", "missing-target");
    fs::remove_dir(parent.join("missing-target")).unwrap();
    fs::write(root.join("keyboard-input.bin"), []).unwrap();
    fs::write(root.join("delete-trace.jsonl"), []).unwrap();
    fs::write(root.join("omit-listed-mode"), "purge.bin").unwrap();
    fs::write(root.join("disconnect-on-eot"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("delete-entry-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(parent.join("keep.txt")).unwrap(), b"cancelled");
    assert_eq!(fs::read(parent.join("full/child")).unwrap(), b"untouched");
    assert_eq!(
        fs::read(parent.join("original-race.txt")).unwrap(),
        b"changed before confirmation"
    );
    assert!(parent.join("race.txt").is_dir());
    for removed in ["purge.bin", "directory-link", "dangling-link", "empty"] {
        assert!(
            fs::symlink_metadata(parent.join(removed)).is_err(),
            "{removed}"
        );
    }
    assert_eq!(
        super::remove::trace(root),
        [
            ["RMDIR", "/shell directory/full"],
            ["REMOVE", "/shell directory/purge.bin"],
            ["REMOVE", "/shell directory/directory-link"],
            ["REMOVE", "/shell directory/dangling-link"],
            ["RMDIR", "/shell directory/empty"],
        ]
    );
    assert_eq!(
        fs::read(root.join("keyboard-input.bin")).unwrap(),
        b"\x04delete-ssh-ready"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "moves a live SSH pane into an existing Windows PowerShell tab through the native UI"]
async fn native_move_to_existing_tab_preserves_ssh_and_powershell() {
    // Allow a replacement transport so the test can detect one without hanging.
    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("data");
    fs::create_dir(&data).unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":{"move-ssh":ssh}})).unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("appearance.json"),
        br#"{"shortcuts":{"move_pane_to_existing_tab":"F7","copy_mode":"F8","focus_right":"F9"}}"#,
    )
    .unwrap();
    let leaf = |slot, source: Value| json!({"focused":slot,"layout":{"type":"leaf","slot":slot,"source":source}});
    let workspace = json!({"active_tab":0,"tabs":[
        leaf(1, json!({"kind":"saved_profile","value":"move-ssh"})),
        leaf(2, json!({"kind":"local","value":{"name":"Windows PowerShell",
            "shell":{"executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}}}))
    ]});
    fs::write(
        data.join("workspaces.json"),
        serde_json::to_vec(&json!({"version":1,"workspaces":{"move":workspace}})).unwrap(),
    )
    .unwrap();
    let mut history = String::from("\x1b[2J\x1b[3J\x1b[Hmove-retained-row\r\n");
    for row in 0..180 {
        history.push_str(&format!("scroll line {row}\r\n"));
    }
    history.push_str("move-live-screen\r\n");
    fs::write(remote.path().join("copy-history.vt"), history).unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-File"])
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/move-pane-ui.ps1"))
        .args([
            "-Gui",
            env!("CARGO_BIN_EXE_w11term"),
            "-Cli",
            env!("CARGO_BIN_EXE_w11term-cli"),
        ])
        .arg("-State")
        .arg(state.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        fs::read_to_string(state.path().join("gui.log")).unwrap_or_default()
    );
    assert_eq!(transports.load(Ordering::Relaxed), 1, "SSH TCP accepts");
    assert_eq!(channels.load(Ordering::Relaxed), 1, "SSH session opens");
    assert_eq!(fs::read(trace).unwrap(), b"typed-ssh/cli-ssh");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives keyboard copy mode against a loopback SSH peer"]
async fn native_keyboard_copy_reads_scrollback_and_keeps_mode_keys_off_the_wire() {
    let (Source::Ssh(profile), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let mut history = String::from(
        "\x1b[2J\x1b[3J\x1b[H\x1b[32mhistory-start\x1b[0m /srv/game/zone:pilot end\r\n",
    );
    history.push_str("01  731  running\r\n02  42   ready\r\n03  8    stopped\r\n");
    for row in 0..180 {
        if row == 1 {
            history.push_str("   first  and last   \r\n");
        } else if row == 2 {
            history.push_str("({x:[a,(b)]}) trailer \"/srv/my app\"\r\n");
        } else if row == 32 {
            history
                .push_str("$ \x1b]133;C\x07start of output\r\nend of output\x1b]133;D;0\x07$ \r\n");
        } else if matches!(row, 85 | 150) {
            history.push_str(&format!("\x1b]133;C\x07marker{row}\x1b]133;D;0\x07\r\n"));
        } else {
            history.push_str(&format!("fixture line {row}\r\n"));
        }
    }
    history.push_str("history-end\x1b[>3u");
    fs::write(remote.path().join("copy-history.vt"), history).unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":{"copy-fixture":profile}})).unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("appearance.json"),
        br#"{"shortcuts":{"copy_mode":"F8","compose_command":"F13"},"interaction":{"wordDelimiters":":","trimBlockSelection":false}}"#,
    )
    .unwrap();
    let result = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-File"])
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/keyboard-copy-ui.ps1"))
        .args([
            "-Gui",
            env!("CARGO_BIN_EXE_w11term"),
            "-Cli",
            env!("CARGO_BIN_EXE_w11term-cli"),
        ])
        .arg("-State")
        .arg(state.path())
        .arg("-Trace")
        .arg(&trace)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr),
        fs::read_to_string(state.path().join("gui.log")).unwrap_or_default()
    );
    assert_eq!(fs::read(trace).unwrap(), b"!");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "saves a startup command in the native workspace editor and reopens it over SSH"]
async fn native_workspace_startup_is_sent_only_by_the_reopened_pane() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 4, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("workspace-exec.bin");
    fs::write(&trace, []).unwrap();
    let inputs = remote.path().join("keyboard-input.bin");
    fs::write(&inputs, []).unwrap();
    fs::write(remote.path().join("quiet-resize"), []).unwrap();
    fs::write(
        remote.path().join("copy-history.vt"),
        concat!(
            "\x1b]7;file:///srv/history%20folder\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07tail -f build.log\r\n",
            "\x1b]133;C\x07build complete\r\n\x1b]133;D;0\x07",
            "\x1b]7;file:///srv/other\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07uptime\r\n",
            "\x1b]133;C\x07up 3 days\r\n\x1b]133;D;0\x07",
            "\x1b]7;file://127.0.0.1/srv/crew%27s%20project\x07workspace-folder-ready\r\n",
        ),
    )
    .unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":{"fixture":ssh}})).unwrap(),
    )
    .unwrap();
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-File"])
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/workspace-startup-ui.ps1"),
        )
        .args([
            "-Gui",
            env!("CARGO_BIN_EXE_w11term"),
            "-Cli",
            env!("CARGO_BIN_EXE_w11term-cli"),
        ])
        .arg("-State")
        .arg(state.path())
        .arg("-Trace")
        .arg(&trace)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        fs::read_to_string(state.path().join("gui.log")).unwrap_or_default()
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 4);
    assert_eq!(opens.load(Ordering::Relaxed), 4);
    assert!(
        fs::read(inputs).unwrap().is_empty(),
        "unexpected shell input"
    );
    // GUI and CLI restore the directory only. A fresh process runs the saved command.
    let exec = |command: &str| {
        w11term::workspace::SshStartup::new(&ssh, "/srv/crew's project".into(), command.into())
            .unwrap()
            .exec_request()
    };
    let expected = exec("") + &exec("") + &exec("tail -f build.log");
    assert_eq!(fs::read_to_string(trace).unwrap(), expected);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "edits keyboard settings and restarts a native SSH and Windows PowerShell workspace"]
async fn native_shortcut_rebind_releases_previous_key_and_persists_after_restart() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    fs::write(
        state.path().join("appearance.json"),
        br#"{"shortcuts":{"resize_right":"F9","resize_left":"F10"}}"#,
    )
    .unwrap();
    let data = state.path().join("data");
    fs::create_dir(&data).unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles":{"fixture-ssh":ssh}})).unwrap(),
    )
    .unwrap();
    let workspace = json!({"active_tab":0, "tabs":[{"focused":1, "layout":{
        "type":"split", "axis":"columns", "ratio":0.5,
        "first":{"type":"leaf","slot":1,"source":{"kind":"saved_profile","value":"fixture-ssh"}},
        "second":{"type":"leaf","slot":2,"source":{"kind":"local","value":{"name":"Windows PowerShell",
            "shell":{"executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}}}}
    }}]});
    fs::write(
        data.join("workspaces.json"),
        serde_json::to_vec(&json!({"version":1,"workspaces":{"shortcuts":workspace}})).unwrap(),
    )
    .unwrap();
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-File"])
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/shortcuts-ui.ps1"))
        .args([
            "-Gui",
            env!("CARGO_BIN_EXE_w11term"),
            "-Cli",
            env!("CARGO_BIN_EXE_w11term-cli"),
        ])
        .arg("-State")
        .arg(state.path())
        .arg("-Trace")
        .arg(&trace)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        fs::read_to_string(state.path().join("gui.log")).unwrap_or_default()
    );
    // F7 reached SSH on each launch. The reset also releases F6 and F8.
    // Resize and focus chords stayed local, and the text went to PowerShell.
    assert_eq!(
        fs::read(trace).unwrap(),
        b"\x1b[18~\x1b[18~\x1b[17~\x1b[19~"
    );
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drives the native pane picker with two SSH peers and Windows PowerShell"]
async fn native_pane_picker_routes_keys_across_tabs_and_restores_focus_on_escape() {
    let (source, _remote, opens, server) = fixture_connections(false, 2).await;
    let Source::Ssh(dev1) = source else {
        unreachable!()
    };
    let mut dev2 = dev1.clone();
    dev2.user = "navigator".into();
    let state = tempfile::tempdir().unwrap();
    // An unmodified key exercises the editable hints action on the fixture window.
    fs::write(
        state.path().join("appearance.json"),
        br#"{"shortcuts":{"keyboard_hints":"F8"}}"#,
    )
    .unwrap();
    let data = state.path().join("data");
    fs::create_dir(&data).unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": {"dev1": dev1, "dev2": dev2}})).unwrap(),
    )
    .unwrap();
    let leaf = |slot: u32, source: Value| json!({"type":"leaf", "slot":slot, "source":source});
    let ssh = |name| json!({"kind":"saved_profile", "value":name});
    let local = json!({"kind":"local","value":{"name":"Windows PowerShell",
        "shell":{"executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}}});
    let workspace = json!({"active_tab":0,"tabs":[
        {"focused":1,"layout":leaf(1, ssh("dev1"))},
        {"focused":3,"layout":{"type":"split","axis":"columns","ratio":0.5,
            "first":leaf(2, ssh("dev2")), "second":leaf(3, local)}}
    ]});
    fs::write(
        data.join("workspaces.json"),
        serde_json::to_vec(&json!({"version":1,"workspaces":{"picker":workspace}})).unwrap(),
    )
    .unwrap();
    let result = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-File"])
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pane-picker-ui.ps1"))
        .args([
            "-Gui",
            env!("CARGO_BIN_EXE_w11term"),
            "-Cli",
            env!("CARGO_BIN_EXE_w11term-cli"),
        ])
        .arg("-State")
        .arg(state.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr),
        fs::read_to_string(state.path().join("gui.log")).unwrap_or_default()
    );
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "switching panes reopened an SSH connection"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens new PTYs from an SFTP bookmark and a recursive search result through the native drawer"]
async fn native_sftp_opens_a_shell_in_the_bookmarked_directory_on_the_original_transport() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let target = remote.path().join("Pilot's Work");
    fs::create_dir_all(target.join("deeper")).unwrap();
    fs::write(target.join("bookmark-witness.txt"), []).unwrap();
    fs::write(target.join("deeper/child-witness.txt"), []).unwrap();
    let inputs = remote.path().join("split-inputs");
    fs::create_dir(&inputs).unwrap();
    for log in ["authenticated-users", "pty-trace", "workspace-exec.bin"] {
        fs::write(remote.path().join(log), []).unwrap();
    }
    fs::write(remote.path().join("hold-opendir"), "/Pilot's Work/deeper").unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("peer-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("sftp-shell-here-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 1, "SSH transports");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        4,
        "three PTYs and one SFTP subsystem"
    );
    let users = fs::read_to_string(remote.path().join("authenticated-users")).unwrap();
    assert_eq!(users.lines().collect::<Vec<_>>(), ["test"]);
    let exec = fs::read_to_string(remote.path().join("workspace-exec.bin")).unwrap();
    let expected: String = ["/Pilot's Work", "/Pilot's Work/deeper"]
        .into_iter()
        .map(|path| {
            w11term::workspace::SshStartup::new(&ssh, path.into(), String::new())
                .unwrap()
                .exec_request()
        })
        .collect();
    assert_eq!(exec, expected);
    let trace = fs::read_to_string(remote.path().join("pty-trace")).unwrap();
    let ptys: Vec<_> = trace.lines().collect();
    assert_eq!(ptys.len(), 3);
    assert_eq!(
        ptys.iter().collect::<std::collections::HashSet<_>>().len(),
        3
    );
    assert_eq!(fs::read_dir(&inputs).unwrap().count(), 3);
    assert_eq!(
        fs::read_to_string(inputs.join(ptys[0])).unwrap(),
        "parent-live"
    );
    assert_eq!(
        fs::read_to_string(inputs.join(ptys[1])).unwrap(),
        "child-live"
    );
    assert_eq!(
        fs::read_to_string(inputs.join(ptys[2])).unwrap(),
        "search-child-live"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "bookmarks and removes visited folders from search while leaving the SFTP drawer in place"]
async fn native_sftp_picker_bookmarks_update_the_saved_profile_and_open_drawer() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let target = remote.path().join("Pilot's Work");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("listing.txt"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("sftp-picker-bookmarks-ui.ps1", &ssh, state.path());
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "original shell and SFTP subsystem"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens bookmarked and visited SFTP folders on one SSH login without changing the listing"]
async fn native_sftp_picker_shells_preserve_the_drawer_and_recheck_bookmarks() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let target = remote.path().join("Pilot's Work");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("listing.txt"), []).unwrap();
    let exec = remote.path().join("workspace-exec.bin");
    fs::write(&exec, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("sftp-picker-shells-ui.ps1", &ssh, state.path());
    let expected = w11term::workspace::SshStartup::new(&ssh, "/Pilot's Work".into(), String::new())
        .unwrap()
        .exec_request();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected.repeat(3));
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert_eq!(
        channels.load(Ordering::Relaxed),
        5,
        "four shells and one SFTP subsystem"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a listed SFTP folder in a tab, both split directions and a Windows shortcut"]
async fn native_sftp_folder_shell_menu_reuses_the_live_login_until_shortcut_launch() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let target = remote.path().join("Pilot's Work");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("listing.txt"), []).unwrap();
    let exec = remote.path().join("workspace-exec.bin");
    fs::write(&exec, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("sftp-folder-shell-menu-ui.ps1", &ssh, state.path());
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        2,
        "the drawer login and the shortcut login"
    );
    assert_eq!(
        channels.load(Ordering::Relaxed),
        6,
        "five shells and one SFTP subsystem"
    );
    let expected = w11term::workspace::SshStartup::new(&ssh, "/Pilot's Work".into(), String::new())
        .unwrap()
        .exec_request();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected.repeat(4));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "launches PowerShell and SSH in a one-off folder while preserving the extra tab and saved profiles"]
async fn native_launch_directory_applies_only_to_the_first_shell() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let exec = remote.path().join("workspace-exec.bin");
    fs::write(&exec, []).unwrap();
    drive_mixed_gui("launch-directory-ui.ps1", &ssh, state.path());
    let expected: String = ["/srv/Team's Work;#", "/srv/Split's Folder;#"]
        .into_iter()
        .map(|path| {
            w11term::workspace::SshStartup::new(&ssh, path.into(), String::new())
                .unwrap()
                .exec_request()
        })
        .collect();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected);
    assert_eq!(opens.load(Ordering::Relaxed), 2);
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        2,
        "each profile opens a fresh SSH login"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens local PowerShell tabs and splits from real directory reports beside a live SSH shell"]
async fn native_powershell_directory_actions_inherit_cwd_and_preserve_the_mixed_window() {
    run_palette_fixture(
        "split-powershell-directory-ui.ps1",
        b"directory-split-ssh-live",
        None,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens tabs and splits from verified OSC 7 paths on real SSH channels"]
async fn native_ssh_directory_actions_open_on_the_original_transport() {
    for destination in ["focus-right", "right", "below", "tab"] {
        check_ssh_directory_action(destination, false).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a real SSH tab using paired iTerm2 host and literal directory reports"]
async fn native_iterm2_directory_opens_a_tab_on_the_original_transport() {
    check_ssh_directory_action("tab", true).await;
}

async fn check_ssh_directory_action(destination: &str, iterm2: bool) {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, opens, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("destination"), destination).unwrap();
    if iterm2 {
        fs::write(state.path().join("iterm2"), []).unwrap();
    }
    let inputs = remote.path().join("split-inputs");
    fs::create_dir(&inputs).unwrap();
    let exec = remote.path().join("workspace-exec.bin");
    fs::write(&exec, []).unwrap();
    drive_mixed_gui("split-ssh-directory-ui.ps1", &ssh, state.path());
    assert_eq!(
        accepted.load(Ordering::Relaxed),
        1,
        "must retain original SSH connection"
    );
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "exactly one new session channel"
    );
    let expected_dir = if iterm2 {
        "/srv/Pilot's 100%2F;#雪"
    } else {
        "/srv/Pilot's Work"
    };
    let expected = w11term::workspace::SshStartup::new(&ssh, expected_dir.into(), String::new())
        .unwrap()
        .exec_request();
    assert_eq!(fs::read_to_string(exec).unwrap(), expected);
    let mut streams: Vec<_> = fs::read_dir(inputs)
        .unwrap()
        .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
        .collect();
    streams.sort();
    assert_eq!(
        streams,
        [
            "child-live",
            if iterm2 {
                "report-currentnested-hostnested-dirother-loginlogin-hostliteral-dirparent-live"
            } else {
                "report-currentreport-foreignreport-current-againparent-live"
            }
        ]
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "protects hidden command and SFTP drafts in a split without sending them to the shell"]
async fn native_command_draft_survives_pane_tab_and_window_close_review() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let folder = remote.path().join("shell directory");
    fs::create_dir(&folder).unwrap();
    let keys = remote.path().join("keyboard-input.bin");
    fs::write(&keys, []).unwrap();
    fs::write(remote.path().join("quiet-resize"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("command-draft-close-ui.ps1", &ssh, state.path());
    assert!(fs::read(keys).unwrap().is_empty());
    assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "checks window close and draft search across pinned and background SSH tabs"]
async fn native_sftp_draft_survives_window_close_until_explicit_discard() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let folder = remote.path().join("shell directory");
    fs::create_dir(&folder).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("sftp-draft-close-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    assert_eq!(channels.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "creates and edits UTF-8 text from the SFTP drawer and preserves conflicting drafts"]
async fn native_sftp_editor_saves_explicitly_and_recovers_a_conflicting_draft() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let folder = remote.path().join("shell directory");
    fs::create_dir(&folder).unwrap();
    let source = folder.join("pilot 雪.ini");
    let original = "\u{feff}pilot=one\r\nspeed=slow\nlabel=雪";
    fs::write(&source, original.as_bytes()).unwrap();
    let generated = folder.join("generated");
    fs::create_dir(&generated).unwrap();
    fs::write(generated.join("pilot 雪.ini"), original.as_bytes()).unwrap();
    fs::write(remote.path().join("posix-rename-version"), "1").unwrap();
    let keys = remote.path().join("keyboard-input.bin");
    fs::write(&keys, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("fixture-folder"),
        folder.to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("sftp-edit-text-ui.ps1", &ssh, state.path());
    assert_eq!(
        fs::read(&source).unwrap(),
        "\u{feff}pilot=two\r\nspeed=next\nlabel=雪".as_bytes()
    );
    assert_eq!(
        fs::read(folder.join("draft 雪.ini")).unwrap(),
        "\u{feff}pilot=two\r\nspeed=peer\nlabel=remote".as_bytes()
    );
    assert_eq!(
        fs::read(generated.join("pilot 雪.ini")).unwrap(),
        "\u{feff}pilot=one\r\nspeed=fast\nlabel=雪".as_bytes()
    );
    assert_eq!(fs::read_dir(&generated).unwrap().count(), 1);
    assert_eq!(
        fs::read(folder.join("new 雪.txt")).unwrap(),
        "new=first\nlabel=雪".as_bytes()
    );
    assert!(fs::read(folder.join("empty.txt")).unwrap().is_empty());
    assert_eq!(
        fs::read_dir(&folder).unwrap().count(),
        5,
        "editor left staging files behind"
    );
    assert_eq!(fs::read(keys).unwrap(), b"after-editor");
    assert_eq!(
        channels.load(Ordering::Relaxed),
        2,
        "one SSH shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens an isolated native WinUI window"]
async fn native_ssh_split() {
    let (source, _root, opens, server) = fixture_server(false).await;
    let state = tempfile::tempdir().unwrap();
    run_gui(
        &source,
        state.path(),
        &[
            ("W11TERM_SPLIT_SMOKE", "1"),
            ("W11TERM_SSH_SPLIT_SMOKE", "1"),
        ],
        "Split pane smoke passed",
    )
    .await;
    assert_eq!(
        opens.load(Ordering::Relaxed),
        3,
        "three shells opened on the one accepted SSH transport"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens an isolated native WinUI window"]
async fn native_file_drawer() {
    let (source, remote, opens, server) = fixture_server(false).await;
    let shell_dir = remote.path().join("shell directory");
    fs::create_dir(&shell_dir).unwrap();
    fs::create_dir(shell_dir.join("src")).unwrap();
    fs::write(shell_dir.join("src/trace.rs"), b"hint target").unwrap();
    let state = tempfile::tempdir().unwrap();
    let bytes: Vec<_> = (0..(3 * w11term::sftp::CHUNK + 7))
        .map(|i| (i % 251) as u8)
        .collect();
    fs::write(state.path().join("upload.bin"), &bytes).unwrap();
    run_gui(
        &source,
        state.path(),
        &[("W11TERM_FILE_SMOKE", state.path().to_str().unwrap())],
        "File drawer smoke passed",
    )
    .await;
    assert_eq!(fs::read(shell_dir.join("upload.bin")).unwrap(), bytes);
    assert!(!remote.path().join("upload.bin").exists());
    assert_eq!(fs::read(state.path().join("download.bin")).unwrap(), bytes);
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one shell and one SFTP channel"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens an isolated mixed SSH and PowerShell window"]
async fn native_mixed_ssh_and_powershell() {
    let (source, _remote, opens, server) = fixture_connections(false, 2).await;
    let state = tempfile::tempdir().unwrap();
    run_gui(
        &source,
        state.path(),
        &[("W11TERM_LOCAL_SMOKE", state.path().to_str().unwrap())],
        "Mixed SSH and local shell smoke passed",
    )
    .await;
    assert_eq!(
        opens.load(Ordering::Relaxed),
        2,
        "one SSH shell before and one after restoring the workspace"
    );
    let baseline = image::open(state.path().join("direct.png"))
        .unwrap()
        .to_rgba8();
    let mixed = image::open(state.path().join("mixed.png"))
        .unwrap()
        .to_rgba8();
    let crop = |img: &image::RgbaImage| image::imageops::crop_imm(img, 0, 0, 130, 70).to_image();
    assert_eq!(crop(&baseline), crop(&mixed));
    assert!(
        crop(&baseline)
            .pixels()
            .any(|p| p[0] > 220 && p[1] < 45 && p[2] < 45),
        "expected the red kitty fixture"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews a selected SSH diagnostic and opens an edited line in the native SFTP viewer"]
async fn native_sftp_log_selection_reviews_the_path_and_line_before_reading() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let src = remote.path().join("shell directory/src");
    fs::create_dir_all(&src).unwrap();
    let contents = (1..=100)
        .map(|n| format!("source line {n}\n"))
        .collect::<String>();
    fs::write(src.join("trace.rs"), contents).unwrap();
    let listings = remote.path().join("listing-trace");
    let input = remote.path().join("keyboard-input.bin");
    fs::write(&listings, []).unwrap();
    fs::write(&input, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("log-fixture"),
        src.join("trace.rs").to_str().unwrap(),
    )
    .unwrap();
    drive_mixed_gui("sftp-log-selection-ui.ps1", &ssh, state.path());
    let wire = fs::read_to_string(listings).unwrap();
    let dirs: Vec<_> = wire
        .lines()
        .filter_map(|line| line.strip_prefix("OPENDIR "))
        .collect();
    assert_eq!(
        dirs, ["/shell directory/src"; 4],
        "the confirmed preview, log, listing-only reveal and pinned log should each open the folder"
    );
    assert!(
        fs::read(input).unwrap().is_empty(),
        "dialog input reached the remote shell"
    );
    assert_eq!(channels.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reopens a recent SFTP preview from this connection at the selected line"]
async fn native_sftp_recent_file_reads_current_bytes_at_the_last_selected_line() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let folder = remote.path().join("shell directory/src");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("test file.txt");
    fs::write(&file, "first\nsecond\nold third\n").unwrap();
    let trace = remote.path().join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-file"), file.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-recent-file-ui.ps1", &ssh, state.path());
    let wire = fs::read_to_string(trace).unwrap();
    assert_eq!(
        wire.matches("OPEN /shell directory/src/test file.txt")
            .count(),
        5
    );
    assert!(!wire.contains("WRITE"));
    assert_eq!(channels.load(Ordering::Relaxed), 4);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a remote file directly from a compiler diagnostic in WinUI"]
async fn native_sftp_file_hint_previews_the_reported_path() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("shell directory/src");
    fs::create_dir_all(&parent).unwrap();
    let path = parent.join("trace.rs");
    image::RgbaImage::from_pixel(80, 40, image::Rgba([45, 145, 210, 255]))
        .save_with_format(parent.join("chart.PNG"), image::ImageFormat::Png)
        .unwrap();
    fs::write(
        parent.join("task runner.py"),
        "# task\n\n# check\ncheck_status()\n",
    )
    .unwrap();
    let source = format!(
        "{}fn at_diagnostic() {{}}\nfn later() {{}}",
        "// before\n".repeat(10)
    );
    fs::write(&path, &source).unwrap();
    let trace = remote.path().join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = remote.path();
    fs::write(root.join("keyboard-input.bin"), []).unwrap();
    fs::write(root.join("quiet-resize"), []).unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-file-hint-ui.ps1", &ssh, state.path());
    let wire = fs::read_to_string(trace).unwrap();
    assert_eq!(
        wire.matches("OPEN /shell directory/src/task runner.py")
            .count(),
        1
    );
    assert_eq!(
        wire.matches("OPEN /shell directory/src/chart.PNG").count(),
        2
    );
    assert_eq!(
        wire.matches("OPEN /shell directory/src/trace.rs").count(),
        2
    );
    assert!(!wire.contains("WRITE"));
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "searches and follows a native SFTP log through append, truncation, and replacement in WinUI"]
async fn native_sftp_log_document_searches_and_follows() {
    use std::io::{BufWriter, Write};
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("shell directory");
    fs::create_dir_all(&parent).unwrap();
    let log = parent.join("server.log");
    let mut output = BufWriter::new(fs::File::create(&log).unwrap());
    writeln!(
        output,
        "2026-01-01T00:05:00.001020300Z ERROR [redacted] early marker"
    )
    .unwrap();
    for i in 2..9_999 {
        let clock = if i < 5_000 { "12:00:00" } else { "12:01:15" };
        writeln!(output, "2026-11-29T{clock}Z heartbeat number {i}").unwrap();
    }
    writeln!(
        output,
        "2026-07-01T00:05:00.001020300Z ERROR [redacted] late marker"
    )
    .unwrap();
    writeln!(output, "end-of-log").unwrap();
    drop(output);
    let trace = remote.path().join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("fixture-root"),
        remote.path().to_str().unwrap(),
    )
    .unwrap();
    let initial_size = fs::metadata(&log).unwrap().len();
    drive_mixed_gui("sftp-log-document-ui.ps1", &ssh, state.path());
    let requests = fs::read_to_string(trace).unwrap();
    assert_eq!(
        requests
            .lines()
            .filter(|line| *line == "READ 32768")
            .count(),
        1,
        "following an append should not download another copy of the old log"
    );
    let suffix = format!("READ {initial_size}");
    assert_eq!(
        requests.lines().filter(|line| *line == suffix).count(),
        1,
        "the write to the remote file should be picked up as one suffix read"
    );
    assert!(!requests.contains("WRITE"));
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "renders Markdown over the native SFTP preview and keeps the original source for editing"]
async fn native_sftp_markdown_preview_renders_and_preserves_source() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_server(false).await else {
        unreachable!()
    };
    let parent = remote.path().join("shell directory");
    fs::create_dir_all(&parent).unwrap();
    let source = concat!(
        "# Operations guide\n\n",
        "Check **the host** and [Project docs](https://example.com/guide).\n\n",
        "7. Verify the build\n8. Install the update\n\n",
        "| Host | Port |\n|---|---:|\n| edge | 2222 |\n\n",
        "```sh\n  cargo test\n```\n\n",
        "![tracker](https://example.invalid/pixel) [unsafe](<javascript:alert(1)>)\n\n",
        "<img src=\"https://example.invalid/raw\">\n\n",
    )
    .to_owned()
        + &"Further notes on release checks.\n\n".repeat(35)
        + "## Restart **service**\n\nReview health.\n";
    let path = parent.join("Deployment.MD");
    fs::write(&path, &source).unwrap();
    let trace = remote.path().join("transfer-trace");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("markdown-source"), source).unwrap();
    fs::write(state.path().join("markdown-path"), path.to_str().unwrap()).unwrap();
    drive_mixed_gui("sftp-markdown-preview-ui.ps1", &ssh, state.path());
    let wire = fs::read_to_string(trace).unwrap();
    assert_eq!(
        wire.matches("OPEN /shell directory/Deployment.MD").count(),
        1
    );
    assert_eq!(wire.lines().filter(|line| *line == "CLOSE").count(), 1);
    assert!(!wire.contains("WRITE"));
    assert_eq!(fs::read_to_string(path).unwrap(), "# Server file changed\n");
    assert_eq!(channels.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses the read-only SSH systemd service list and selected journal beside the shell"]
async fn native_ssh_systemd_services_read_the_selected_journal_without_a_pty() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 1, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    let units = root.join("etc/systemd/service units");
    fs::create_dir(root.join("work area")).unwrap();
    fs::write(
        root.join("work area/service note.txt"),
        "main process directory",
    )
    .unwrap();
    fs::create_dir_all(&units).unwrap();
    fs::write(
        units.join("worker's unit.service"),
        "[Unit]\nDescription=Exact inspected unit file\n[Service]\nExecStart=/bin/true\n",
    )
    .unwrap();
    fs::write(units.join("workers unit.service"), "unrelated service file").unwrap();
    let drop_ins = units.join("worker overrides.d");
    fs::create_dir(&drop_ins).unwrap();
    fs::write(
        drop_ins.join("10-default settings.conf"),
        "[Service]\nNice=5\n",
    )
    .unwrap();
    fs::write(
        drop_ins.join("90-operator's override.conf"),
        "[Service]\nNice=9\n# Exact selected drop-in\n",
    )
    .unwrap();
    let timer_units = root.join("etc/systemd/system");
    let timer_drop_ins = timer_units.join("cache-refresh.timer.d");
    fs::create_dir_all(&timer_drop_ins).unwrap();
    fs::write(
        timer_units.join("cache-refresh.timer"),
        "[Unit]\nDescription=Exact inspected timer file\n[Timer]\nOnBootSec=5min\n",
    )
    .unwrap();
    fs::write(
        timer_drop_ins.join("10 schedule.conf"),
        "[Timer]\nRandomizedDelaySec=3min\n",
    )
    .unwrap();
    fs::write(
        timer_drop_ins.join("90-operator's schedule.conf"),
        "[Timer]\nRandomizedDelaySec=7min\n# Exact selected timer drop-in\n",
    )
    .unwrap();
    fs::write(root.join("services-mode"), "hold").unwrap();
    fs::write(root.join("service-details-mode"), "ok").unwrap();
    fs::write(root.join("service-main-process-mode"), "changed").unwrap();
    fixture_process_handles(root);
    fs::write(
        root.join("service-details-output"),
        concat!(
            "Id=worker@canonical.service\nNames=worker@canonical.service worker@demo.service\n",
            "Description=Background worker\nLoadState=loaded\nActiveState=failed\nSubState=failed\n",
            "Result=exit-code\nMainPID=42\nInvocationID=0123456789abcdef0123456789abcdef\n",
            "ExecMainCode=1\nExecMainStatus=17\nNRestarts=3\n",
            "ExecMainStartTimestamp=Thu 2026-01-01 00:05:00 UTC\n",
            "ExecMainExitTimestamp=Wed 2026-07-01 00:05:00 UTC\n",
            "Type=notify\nRestart=on-failure\nUnitFileState=enabled\n",
            "FragmentPath=/etc/systemd/service units/worker's unit.service\n",
            "DropInPaths=\"/etc/systemd/service units/worker overrides.d/10-default settings.conf\" ",
            "\"/etc/systemd/service units/worker overrides.d/90-operator's override.conf\"\n",
            "ControlGroup=/system.slice/worker.service\n",
            "MemoryCurrent=33554432\nCPUUsageNSec=1250000000\nTasksCurrent=4\n",
        ),
    )
    .unwrap();
    fs::write(root.join("services-trace"), []).unwrap();
    fs::write(root.join("pty-trace"), []).unwrap();
    fs::write(root.join("live-log-trace"), []).unwrap();
    fs::write(root.join("systemd-timers-mode"), "ok").unwrap();
    fs::write(root.join("systemd-timer-details-mode"), "ok").unwrap();
    fs::write(root.join("timer-control-mode"), "hold").unwrap();
    fs::write(root.join("timer-control-trace"), []).unwrap();
    fs::write(root.join("timer-calendar-mode"), "ok").unwrap();
    fs::write(root.join("timer-calendar-trace"), []).unwrap();
    fs::write(
        root.join("systemd-timer-files-output"),
        concat!(
            "backup-inactive.timer disabled enabled\n",
            "cache-alias.timer alias -\n",
            "cache-refresh.timer enabled enabled\n",
            "maintenance.timer static -\n",
            "recovery@.timer disabled disabled\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join("systemd-inactive-timer-details-output"),
        concat!(
            "[]\n--w11term-timer-properties--\n",
            "Id=backup-inactive.timer\nDescription=Fixture inactive backup\n",
            "LoadState=loaded\nActiveState=inactive\nSubState=dead\nUnitFileState=disabled\n",
            "Triggers=backup-inactive.service\n",
            "TimersCalendar={ OnCalendar=Mon *-*-* 04:00:00 UTC ; next_elapse=n/a }\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join("systemd-timers-output"),
        json!([
            {"unit":"cache-refresh.timer","next":1782864300000000_u64,"last":1767225900000000_u64,"activates":"cache.service"},
            {"unit":"maintenance.timer","next":null,"last":0,"activates":["maintenance.target"]},
        ]).to_string(),
    )
    .unwrap();
    fs::write(
        root.join("systemd-timer-details-output"),
        format!(
            "{}\n--w11term-timer-properties--\n{}",
            json!([
                {"unit":"cache-refresh.timer","next":1782864300000000_u64,"last":1767225900000000_u64,"activates":["cache.service"]}
            ]),
            concat!(
                "Id=cache-refresh.timer\nDescription=Refresh cache from the timer\nLoadState=loaded\n",
                "ActiveState=active\nSubState=waiting\nResult=success\nUnitFileState=enabled\n",
                "TimersCalendar={ OnCalendar=Mon *-*-* 02:00:00 America/Los_Angeles ; next_elapse=n/a }\n",
                "TimersCalendar={ OnCalendar=Sat *-*-* 04:00:00 ; next_elapse=n/a }\n",
                "TimersMonotonic={ OnBootUSec=5min ; next_elapse=1h }\n",
                "AccuracyUSec=1min\nRandomizedDelayUSec=5min\nPersistent=yes\nWakeSystem=no\n",
                "OnClockChange=no\nOnTimezoneChange=yes\n",
                "FragmentPath=/etc/systemd/system/cache-refresh.timer\n",
                "DropInPaths='/etc/systemd/system/cache-refresh.timer.d/10 schedule.conf' ",
                "\"/etc/systemd/system/cache-refresh.timer.d/90-operator's schedule.conf\"\n",
            )
        ),
    )
    .unwrap();
    fs::write(
        root.join("timer-service-journal"),
        "timer service fixture\n",
    )
    .unwrap();
    let extra_targets = (0..21)
        .map(|index| format!("backend-{index:02}.target"))
        .collect::<Vec<_>>()
        .join(" ");
    fs::write(
        root.join("service-dependencies-output"),
        format!(
            "Id=worker@canonical.service\nLoadState=loaded\nRequires=cache.service\nAfter=network.target cache.service {extra_targets}\nWantedBy=worker.target\n"
        ),
    )
    .unwrap();
    fs::write(
        root.join("related-service-details-output"),
        "Id=cache.service\nLoadState=loaded\nActiveState=active\nDescription=Fixture cache service\n",
    )
    .unwrap();
    fs::write(
        root.join("invocation-journal-output"),
        "2026-11-29T04:14:12-0800 worker[42]: pinned invocation ready\n",
    )
    .unwrap();
    fs::write(
        root.join("service-runs-output"),
        format!(
            "records\n{}\n{}\n",
            json!({"__REALTIME_TIMESTAMP":"1782864300000000","_SYSTEMD_INVOCATION_ID":"0123456789abcdef0123456789abcdef"}),
            json!({"__REALTIME_TIMESTAMP":"1767225900000000","_SYSTEMD_INVOCATION_ID":OLDER_INVOCATION}),
        ),
    )
    .unwrap();
    fs::write(
        root.join("older-invocation-output"),
        "older service run fixture\n",
    )
    .unwrap();
    fs::write(
        root.join("live-log-invocation-output"),
        "pinned invocation follow\n",
    )
    .unwrap();
    fs::write(
        root.join("live-log-output"),
        "initial journal follow line\n",
    )
    .unwrap();
    let service_range = "--since=@1782864300 --until=@1782864599.999999 --unit='worker@demo.service' --priority=err";
    let timer_range = "--since=@1767225750 --until=@1767226049.999999 --unit='cache.service'";
    let timer_unit_range = "--since=@1782864300 --until=@1782864599.999999 --system --unit='cache-refresh.timer' --priority=warning";
    let invocation_range = format!(
        "--since=@1782864300 --until=@1782864599.999999{}",
        INVOCATION_JOURNAL_FILTER.replacen(" -- ", " --priority=warning -- ", 1),
    );
    fs::write(
        root.join("log-history-journal-windows"),
        format!("{service_range}\n{invocation_range}\n{timer_range}\n{timer_unit_range}"),
    )
    .unwrap();
    for (name, body) in [
        ("journal-warning-output", "worker: recent warning\n"),
        ("journal-error-output", "worker: recent error\n"),
        (
            "live-log-warning-output",
            "worker: initial warning on follow\n",
        ),
        ("live-log-error-output", "worker: initial error on follow\n"),
        (
            "invocation-journal-warning-output",
            "pinned invocation recent warning\n",
        ),
        (
            "invocation-journal-error-output",
            "pinned invocation error fixture\n",
        ),
        (
            "older-invocation-error-output",
            "older service run error fixture\n",
        ),
        (
            "live-log-invocation-warning-output",
            "pinned invocation warning follow\n",
        ),
        ("log-history-mode", "journal-windows"),
        ("log-history-trace", ""),
        ("log-history-journal-window-0", "worker: historical error\n"),
        (
            "log-history-journal-window-1",
            "pinned invocation historical warning\n",
        ),
        (
            "log-history-journal-window-2",
            "2026-01-01T00:05:04+0000 cache: around scheduled trigger\n",
        ),
        (
            "log-history-journal-window-3",
            "2026-07-01T00:05:02+0000 systemd[1]: Cache refresh timer historical warning\n",
        ),
    ] {
        fs::write(root.join(name), body).unwrap();
    }
    fs::write(
        root.join("services-output"),
        concat!(
            "w11term-systemd-services-v1\nloaded\n",
            "worker@demo.service loaded failed failed Worker demo instance\n",
            "sshd.service loaded active running Remote shell daemon\n",
            "installed\nworker@demo.service enabled enabled\nworker@.service disabled\n",
            "sshd.service enabled enabled\nunused.service static\nend\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join("journal-output"),
        format!(
            "2026-11-29T04:14:12-0800 worker[42]: Worker [ready] first\n{}\
             2026-11-29T04:14:12-0800 worker[42]: WORKER [READY] last\n\
             2026-11-29T04:14:12-0800 worker[42]: exact service marker\n",
            "2026-11-29T04:14:12-0800 worker[42]: periodic message\n".repeat(64)
        ),
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-systemd-services-ui.ps1", &ssh, state.path());
    let trace = fs::read_to_string(root.join("services-trace")).unwrap();
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    let shell = pty.lines().next().unwrap();
    assert!(
        trace
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(kind, _)| matches!(
                *kind,
                "services"
                    | "journal"
                    | "details"
                    | "main-process"
                    | "invocation-journal"
                    | "older-invocation"
                    | "dependencies"
                    | "related-details"
                    | "timers"
                    | "timer-details"
                    | "timer-journal"
            ))
            .all(|(_, channel)| channel != shell)
    );
    let timer_queries: Vec<_> = trace
        .lines()
        .filter_map(|line| line.strip_prefix("timer-unit-journal "))
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            command
        })
        .collect();
    let scopes: Vec<_> = trace
        .lines()
        .filter_map(|line| line.strip_prefix("timer-scope "))
        .map(|line| {
            let (channel, scope) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            scope
        })
        .collect();
    assert_eq!(scopes.first(), Some(&"installed"));
    assert_eq!(
        scopes.iter().filter(|scope| **scope == "installed").count(),
        8
    );
    assert_eq!(scopes.iter().filter(|scope| **scope == "loaded").count(), 4);
    assert_eq!(timer_queries.len(), 2);
    assert!(timer_queries[0].ends_with("--lines=200 --system --unit='cache-refresh.timer'"));
    assert!(
        timer_queries[1]
            .ends_with("--lines=200 --system --unit='cache-refresh.timer' --priority=warning")
    );
    assert!(
        trace
            .lines()
            .any(|line| line.ends_with("--lines=200 --unit='worker@demo.service'"))
    );
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.starts_with("journal "))
            .count(),
        6
    );
    for (level, expected) in [("warning", 2), ("err", 1)] {
        let suffix = format!("--lines=200 --unit='worker@demo.service' --priority={level}");
        assert_eq!(
            trace.lines().filter(|line| line.ends_with(&suffix)).count(),
            expected,
        );
    }
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.starts_with("details "))
            .count(),
        4
    );
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.starts_with("main-process "))
            .count(),
        3
    );
    assert_eq!(pty.lines().count(), 1);
    assert_handle_channels(root, shell, 1);
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.starts_with("invocation-journal "))
            .count(),
        4
    );
    assert_follow_channels(root, shell, 6);
    let live = fs::read_to_string(root.join("live-log-trace")).unwrap();
    for level in ["warning", "err"] {
        let suffix =
            format!("--lines=200 --follow --unit='worker@demo.service' --priority={level}");
        assert_eq!(
            live.lines().filter(|line| line.ends_with(&suffix)).count(),
            1
        );
    }
    let invocation_follow =
        INVOCATION_JOURNAL_FILTER.replacen(" -- ", " --priority=warning -- ", 1);
    assert_eq!(
        live.lines()
            .filter(|line| line.ends_with(&invocation_follow))
            .count(),
        1,
    );
    let history = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let history: Vec<_> = history.lines().collect();
    assert_eq!(history.len(), 5);
    for (line, range) in history.into_iter().zip([
        timer_unit_range,
        timer_range,
        timer_range,
        invocation_range.as_str(),
        service_range,
    ]) {
        let (channel, command) = line.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        assert!(command.ends_with(range), "{command}");
    }
    use w11term::ssh::health::{
        JournalSeverity,
        log_snapshot::{Header, Scope},
    };
    let mut reader = std::io::BufReader::new(
        fs::File::open(state.path().join("filtered timer journal.txt")).unwrap(),
    );
    let saved = Header::read(&mut reader).unwrap();
    assert_eq!(saved.source, "Systemd journal for cache-refresh.timer");
    assert_eq!(saved.severity, JournalSeverity::Warning);
    assert!(matches!(saved.scope, Scope::Range(_)));
    let mut reader = std::io::BufReader::new(
        fs::File::open(state.path().join("filtered service journal.txt")).unwrap(),
    );
    let saved = Header::read(&mut reader).unwrap();
    assert_eq!(saved.source, "Systemd journal for worker@demo.service");
    assert_eq!(saved.severity, JournalSeverity::Error);
    assert!(matches!(saved.scope, Scope::Range(_)));
    let mut reader = std::io::BufReader::new(
        fs::File::open(state.path().join("filtered invocation journal.txt")).unwrap(),
    );
    let saved = Header::read(&mut reader).unwrap();
    assert_eq!(
        saved.source,
        format!("Systemd journal for worker@canonical.service · Invocation {CURRENT_INVOCATION}"),
    );
    assert_eq!(saved.severity, JournalSeverity::Warning);
    assert!(matches!(saved.scope, Scope::Range(_)));
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.starts_with("older-invocation "))
            .count(),
        2
    );
    let runs: Vec<_> = trace
        .lines()
        .filter_map(|line| line.split_once(' ').map(|(kind, _)| kind))
        .filter(|kind| matches!(*kind, "invocation-journal" | "older-invocation"))
        .collect();
    assert!(runs.ends_with(&["invocation-journal", "older-invocation"]));
    let comparison = w11term::ssh::health::log_snapshot::comparison::Comparison::open_archive(
        state.path().join("service run comparison.w11log"),
        &w11term::sftp::TransferCancel::default(),
    )
    .unwrap();
    let [before, after] = comparison.captures.each_ref();
    assert_eq!(
        before.header.source,
        "Systemd journal for worker@canonical.service · Invocation 0123456789abcdef0123456789abcdef"
    );
    assert_eq!(
        after.header.source,
        format!("Systemd journal for worker@canonical.service · Invocation {OLDER_INVOCATION}")
    );
    assert_eq!([before.compared, after.compared], [1, 1]);
    assert_eq!(
        [before.header.severity, after.header.severity],
        [JournalSeverity::Error; 2],
    );
    for (kind, expected) in [
        ("dependencies ", 1),
        ("related-details ", 2),
        ("timers ", 12),
        ("timer-details ", 14),
        ("timer-journal ", 1),
    ] {
        assert_eq!(
            trace.lines().filter(|line| line.starts_with(kind)).count(),
            expected,
            "Unexpected number of {kind}queries",
        );
    }
    let mutations = fs::read_to_string(root.join("timer-control-trace")).unwrap();
    let verbs: Vec<_> = mutations
        .lines()
        .map(|line| {
            let (channel, verb) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            verb
        })
        .collect();
    assert_eq!(verbs, ["disable", "enable", "stop", "start", "restart"]);
    let calendar = fs::read_to_string(root.join("timer-calendar-trace")).unwrap();
    let rules: Vec<_> = calendar
        .lines()
        .map(|line| {
            let (channel, rule) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            rule
        })
        .collect();
    assert_eq!(
        rules,
        [
            "'Sat *-*-* 04:00:00'",
            "'Mon *-*-* 02:00:00 America/Los_Angeles'",
            "'Sat *-*-* 04:00:00'",
            "'Sat *-*-* 04:00:00'",
        ]
    );
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    server.abort();
}

fn fixture_process_handles(root: &Path) {
    fs::write(root.join("process-handles-mode"), "ok").unwrap();
    fs::write(root.join("process-handles-trace"), []).unwrap();
    fs::write(
        root.join("process-handles-output"),
        concat!(
            "w11term-health-process-handles-v5\x0090a364b8-a5d7-405f-8d04-920a94650d99\x004\x00complete\x0064\x00unlimited\x007\x00socket:[90]\x000:02:7:90",
            "\x003\x00/var/log/worker.log (deleted)\x0012:0100000:20:22\x005\x00pipe:[84]\x000:01:16:84",
            "\x008\x00socket:[91]\x000:02:7:91\x00end\x00complete\x00little\x0042",
            "\x00tcp|90|0100007F:1F90|010200C0:C001|01\x00end\x00complete\x00",
        ),
    )
    .unwrap();
}

fn assert_handle_channels(root: &Path, shell: &str, expected: usize) {
    let trace = fs::read_to_string(root.join("process-handles-trace")).unwrap();
    assert_eq!(trace.lines().count(), expected);
    assert!(trace.lines().all(|channel| channel != shell), "{trace}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens the system and kernel journals at actual SSH interruption times"]
async fn native_ssh_health_opens_journals_around_disconnect_and_recovery() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 3, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    let sample = "w11term-health-v1\nboot-id 9bad41f7-3825-4cc5-b7e9-28eba53a1615\nuptime 105\nload 0 0 0\ncpu cpu 100 0 0 800\nmemory MemTotal 8192\nmemory MemFree 4096\noom-kill 9\nend\n"
        .replace(' ', "\t");
    for (name, content) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("health-sample", sample.as_str()),
        ("health-process-sample", ""),
        ("log-history-mode", "journal-windows"),
        ("log-history-trace", ""),
        ("pty-trace", ""),
        ("keyboard-input.bin", ""),
    ] {
        fs::write(root.join(name), content).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-interruption-journal-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let shells = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shells.lines().count(), 2);
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let expected = fs::read_to_string(root.join("log-history-journal-windows")).unwrap();
    assert_eq!(trace.lines().count(), 2, "{trace}");
    for (line, query) in trace.lines().zip(expected.lines()) {
        let (channel, command) = line.split_once(' ').unwrap();
        assert_ne!(Some(channel), shells.lines().last());
        assert_eq!(
            command,
            format!(
                "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso {query}"
            )
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "tracks Linux OOM kills and opens the original boot and sample interval in the kernel journal"]
async fn native_ssh_health_oom_increase_opens_its_kernel_journal() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    for (name, content) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("health-process-sample", ""),
        ("log-history-mode", "oom-window"),
        ("log-history-trace", ""),
        ("oom-journal-boot", PREVIOUS_JOURNAL_BOOT),
        ("pty-trace", ""),
    ] {
        fs::write(root.join(name), content).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    let started = chrono::Utc::now().timestamp();
    drive_mixed_gui("ssh-health-oom-ui.ps1", &ssh, state.path());
    let finished = chrono::Utc::now().timestamp();
    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 1);
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let requests: Vec<_> = trace
        .lines()
        .map(|line| line.split_once(' ').unwrap())
        .collect();
    assert_eq!(requests.len(), 7, "{trace}");
    // Automatic capture, saved interval, comparison, and default CLI capture use the same window.
    assert_eq!(requests[1].1, requests[2].1);
    assert_eq!(requests[2].1, requests[3].1);
    assert_eq!(requests[3].1, requests[4].1);
    assert_ne!(requests[4].1, requests[5].1);
    for (channel, query) in requests {
        assert_ne!(channel, shell.trim());
        assert!(query.ends_with(&format!(
            " --system --boot={PREVIOUS_JOURNAL_BOOT} -- _TRANSPORT=kernel"
        )));
        let seconds = |flag: &str| -> i64 {
            query
                .split_whitespace()
                .find_map(|argument| argument.strip_prefix(flag))
                .unwrap()
                .split('.')
                .next()
                .unwrap()
                .parse()
                .unwrap()
        };
        let from = seconds("--since=@");
        let through = seconds("--until=@");
        assert!(
            started <= from && from <= through && through <= finished,
            "{query}"
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "waits on new SSH journal and Docker entries without moving PowerShell focus"]
async fn native_cli_waits_for_new_ssh_logs_and_cancels_each_tool_channel() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    for name in ["live-log-trace", "wait-for-log", "pty-trace"] {
        fs::write(root.join(name), []).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("wait-ssh-log-ui.ps1", &ssh, state.path());
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 1);
    assert_follow_channels(root, pty.trim(), 6);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "browses, filters, follows, and exports the system and kernel journals"]
async fn native_ssh_system_journal_reads_and_follows_without_the_service_list() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("system-journal-mode", "ok"),
        ("system-journal-trace", ""),
        (
            "system-journal-output",
            "2026-07-01T00:05:01+0000 kernel: recent system event\n2026-07-01T00:05:03+0000 sshd[22]: recent system login\n",
        ),
        (
            "system-journal-warning-output",
            "2026-07-01T00:05:01+0000 kernel: recent system warning\n",
        ),
        (
            "system-journal-error-output",
            "2026-07-01T00:05:03+0000 sshd[22]: recent system error\n",
        ),
        (
            "system-journal-previous-error-output",
            "2026-07-01T00:05:01+0000 kernel: recent previous boot error\n",
        ),
        ("kernel-journal-trace", ""),
        (
            "live-log-kernel-output",
            "2026-07-01T00:05:05+0000 kernel: initial kernel follow error\n",
        ),
        ("journal-boots-mode", "denied"),
        ("journal-boots-trace", ""),
        ("log-history-mode", "ok"),
        ("log-history-trace", ""),
        ("pty-trace", ""),
        ("services-mode", "hold"),
        ("services-trace", ""),
        (
            "services-output",
            "w11term-systemd-services-v1\nloaded\ninstalled\nend\n",
        ),
        ("live-log-trace", ""),
        (
            "live-log-warning-output",
            "2026-07-01T00:05:03+0000 sshd[22]: initial warning on follow\n",
        ),
        (
            "live-log-error-output",
            "2026-07-01T00:05:04+0000 kernel: initial error on follow\n",
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    fs::write(
        root.join("journal-boots-output"),
        format!(
            " -1 {PREVIOUS_JOURNAL_BOOT} Wed 2026-07-01 00:05:00 UTC—Wed 2026-07-01 00:10:00 UTC\n  0 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa Thu 2026-07-02 00:05:00 UTC Thu 2026-07-02 00:10:00 UTC\n"
        ),
    )
    .unwrap();
    fs::write(
        root.join("journal-boots-rotated"),
        format!(
            " -2 {PREVIOUS_JOURNAL_BOOT} Wed 2026-07-01 00:05:00 UTC Wed 2026-07-01 00:11:00 UTC\n -1 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa Thu 2026-07-02 00:05:00 UTC Thu 2026-07-02 00:10:00 UTC\n  0 bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb Fri 2026-07-03 00:05:00 UTC Fri 2026-07-03 00:10:00 UTC\n"
        ),
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-system-journal-ui.ps1", &ssh, state.path());

    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 1);
    let shell = pty.trim();
    let recent = fs::read_to_string(root.join("system-journal-trace")).unwrap();
    let recent_commands = [
        "--lines=200 --system".into(),
        "--lines=200 --system --priority=warning".into(),
        "--lines=200 --system --priority=warning".into(),
        "--lines=200 --system --priority=err".into(),
        format!("--lines=200 --system --priority=err --boot={PREVIOUS_JOURNAL_BOOT}"),
    ];
    assert_eq!(recent.lines().count(), recent_commands.len());
    let history = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let historical_commands = [
        format!(
            "--since=@1782864300 --until=@1782864599.999999 --system --priority=err --boot={PREVIOUS_JOURNAL_BOOT}"
        ),
        "--since=@1782864300 --until=@1782864599.999999 --system --priority=err".into(),
        "--since=@1782864300 --until=@1782864599.999999 --system".into(),
    ];
    assert_eq!(history.lines().count(), historical_commands.len());
    for (line, expected) in recent
        .lines()
        .zip(recent_commands)
        .chain(history.lines().zip(historical_commands))
    {
        let (channel, command) = line.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        assert_eq!(
            command,
            format!(
                "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso {expected}"
            )
        );
    }
    let services = fs::read_to_string(root.join("services-trace")).unwrap();
    assert_eq!(
        services
            .lines()
            .filter(|line| line.starts_with("services "))
            .count(),
        2
    );
    assert_follow_channels(root, shell, 3);
    let kernel = fs::read_to_string(root.join("kernel-journal-trace")).unwrap();
    let previous = format!("--lines=200 --system --priority=err --boot={PREVIOUS_JOURNAL_BOOT}");
    let range = format!(
        "--since=@1782864300 --until=@1782864599.999999 --system --priority=err --boot={PREVIOUS_JOURNAL_BOOT}"
    );
    let kernel_queries = [
        "--lines=200 --system",
        "--lines=200 --system --priority=err",
        &previous,
        &range,
        &range,
    ];
    assert_eq!(kernel.lines().count(), kernel_queries.len());
    for (line, query) in kernel.lines().zip(kernel_queries) {
        let (channel, actual) = line.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        assert_eq!(actual, query);
    }
    let boot_reads = fs::read_to_string(root.join("journal-boots-trace")).unwrap();
    assert_eq!(boot_reads.lines().count(), 4);
    for (line, expected) in boot_reads
        .lines()
        .zip(["denied", "ok", "rotated", "rotated"])
    {
        let (channel, mode) = line.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        assert_eq!(mode, expected);
    }
    server.abort();
}

fn write_docker_inventory(root: &Path) -> (String, String) {
    let selected = format!("{}1", "a".repeat(63));
    let sibling = format!("{}2", "a".repeat(63));
    fs::write(root.join("docker-id"), &selected).unwrap();
    let rows = [
        json!({"ID":sibling,"Names":"web-shadow","Image":"alpine:latest","State":"exited","Status":"Exited (0)","Ports":"","ComposeProject":"edge-prod","ComposeService":"worker"}),
        json!({"ID":selected,"Names":"web","Image":"nginx:latest","State":"restarting","Status":"Restarting (1)","Ports":"127.0.0.1:8080->80/tcp","ComposeProject":"edge-prod","ComposeService":"gateway"}),
        json!({"ID":"b".repeat(64),"Names":"staging-gateway","Image":"nginx:latest","State":"running","Status":"Up 4 minutes","Ports":"","ComposeProject":"edge-staging","ComposeService":"gateway"}),
        json!({"ID":"c".repeat(64),"Names":"plain","Image":"alpine:latest","State":"running","Status":"Up 2 minutes","Ports":""}),
        json!({"ID":"d".repeat(64),"Names":"staging-job","Image":"nginx:latest","State":"running","Status":"Up 1 minute","Ports":"","ComposeProject":"edge-staging","ComposeService":"gateway","ComposeOneOff":"True"}),
    ];
    let mut escaped_service_rows = rows.clone();
    let worker = escaped_service_rows
        .iter_mut()
        .find(|row| row["Names"] == "web-shadow")
        .unwrap();
    worker["ComposeService"] = "worker\u{202e}-fixture".into();
    fs::write(
        root.join("docker-list-escaped-service"),
        escaped_service_rows.map(|row| row.to_string()).join("\n"),
    )
    .unwrap();
    fs::write(
        root.join("docker-list"),
        rows.map(|row| row.to_string()).join("\n"),
    )
    .unwrap();
    (selected, sibling)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps an exact Docker inventory filter through Health, timed usage and CLI capture"]
async fn native_ssh_docker_inventory_filter_scopes_usage_and_recording() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let (selected, _) = write_docker_inventory(root);
    fs::write(root.join("docker-mode"), "ok").unwrap();
    fs::write(root.join("docker-trace"), []).unwrap();
    fs::write(root.join("docker-ranking-mode"), "ok").unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-docker-inventory-filter-ui.ps1", &ssh, state.path());

    // CLI snapshot, Health ranking and both five-second recording samples.
    // The sibling has the same 63-digit prefix. Verify every full ID on SSH.
    let trace = fs::read_to_string(root.join("docker-ranking-trace")).unwrap();
    let ids: Vec<_> = trace
        .lines()
        .map(|line| line.split_once(" ok ").unwrap().1)
        .collect();
    assert_eq!(ids, [selected.as_str(); 4], "{trace}");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "filters Docker containers and reads both log streams over a bounded sibling SSH channel"]
async fn native_ssh_docker_reads_the_selected_full_id_and_both_log_streams() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let (selected, sibling) = write_docker_inventory(root);
    fs::write(root.join("docker-mode"), "hold").unwrap();
    fs::write(root.join("docker-inspect-mode"), "ok").unwrap();
    fs::write(root.join("docker-compose-config-mode"), "hold").unwrap();
    fs::write(root.join("docker-compose-config-trace"), []).unwrap();
    fs::write(root.join("docker-compose-dependencies-mode"), "hold").unwrap();
    let dependency_rows = [
        json!({"id":selected, "name":"/web", "project":"edge-prod", "service":"gateway", "one_off":"False",
            "depends_on":"worker:service_healthy:true,cache:service_started:false",
            "state":"exited", "health":null, "exit_code":0}),
        json!({"id":sibling, "name":"/web-shadow", "project":"edge-prod", "service":"worker", "one_off":"False",
            "depends_on":"", "state":"exited", "health":"unhealthy", "exit_code":137}),
    ];
    fs::write(
        root.join("docker-compose-dependencies"),
        dependency_rows.map(|row| row.to_string()).join("\n"),
    )
    .unwrap();
    fs::write(
        root.join("docker-compose-config-ids"),
        format!("{selected}\n{sibling}\n"),
    )
    .unwrap();
    let site = root.join("srv").join("edge stack");
    fs::create_dir_all(&site).unwrap();
    fs::write(
        site.join("compose.yaml"),
        b"services:\n  web:\n    image: nginx:latest\n",
    )
    .unwrap();
    fs::write(
        site.join("override.yaml"),
        b"# exact compose override from SSH\nservices: {}\n",
    )
    .unwrap();
    let primary = json!({
        "id": selected, "name": "/web", "project": "edge-prod", "directory": "/srv/edge stack",
        "files": "/srv/edge stack/compose.yaml,/srv/edge stack/override.yaml",
    });
    let mut replica = primary.clone();
    replica["id"] = sibling.clone().into();
    replica["name"] = "/web-shadow".into();
    fs::write(
        root.join("docker-compose-config-hold"),
        format!("{replica}\n{primary}\n"),
    )
    .unwrap();
    replica["directory"] = "C:\\edge".into();
    replica["files"] = "https://example.test/override.yaml,-".into();
    fs::write(
        root.join("docker-compose-config-mixed"),
        format!("{primary}\n{replica}\n"),
    )
    .unwrap();
    replica["id"] = "c".repeat(64).into();
    fs::write(
        root.join("docker-compose-config-replaced"),
        format!("{primary}\n{replica}\n"),
    )
    .unwrap();
    fs::write(root.join("docker-health-mode"), "hold").unwrap();
    fs::write(root.join("docker-health-trace"), []).unwrap();
    fs::write(root.join("docker-events-mode"), "hold").unwrap();
    fs::write(root.join("docker-events-trace"), []).unwrap();
    fs::write(root.join("docker-activity-mode"), "hold").unwrap();
    fs::write(root.join("docker-activity-trace"), []).unwrap();
    fs::write(root.join("docker-activity-live-output"), []).unwrap();
    fs::write(root.join("docker-compose-activity-live-output"), []).unwrap();
    let compose_activity = [
        (
            "container",
            selected.as_str(),
            "web",
            "edge-prod",
            "gateway",
        ),
        (
            "container",
            sibling.as_str(),
            "web-shadow",
            "edge-prod",
            "worker",
        ),
        (
            "container",
            sibling.as_str(),
            "staging-worker",
            "edge-prod-staging",
            "worker",
        ),
        ("volume", "edge_data", "edge_data", "edge-prod", "worker"),
    ];
    fs::write(
        root.join("docker-compose-activity"),
        compose_activity
            .map(|(kind, id, name, project, service)| {
                json!({
                    "id": id, "name": name, "kind": kind, "action": "start", "time": 1782864300,
                    "time_nano": 0, "compose_project": project, "compose_service": service,
                })
                .to_string()
            })
            .join("\n"),
    )
    .unwrap();
    let image_id = format!("sha256:{}", "e".repeat(64));
    let mut activity = vec![json!({
        "id":"edge_data","kind":"volume","scope":"local","action":"mount",
        "time":1782864300,"time_nano":1782864300001020299i64,
    })];
    activity.extend((0..24).map(|index| {
        json!({
            "id":format!("backup-{index}"),"kind":"volume","scope":"local","action":"create",
            "time":1782864300,"time_nano":1782864300001020300i64 + index,
        })
    }));
    activity.extend([
        json!({"id":image_id,"name":"cataloged:v1","kind":"image","scope":"local","action":"tag",
            "time":1782864300,"time_nano":1782864300001020328i64}),
        json!({"id":sibling,"name":"web-shadow","kind":"container","scope":"local","action":"die",
            "time":1782864300,"time_nano":1782864300001020330i64,"exit_code":"137"}),
        json!({"id":"b".repeat(64),"name":"edge-front","kind":"network","scope":"swarm","action":"connect",
            "time":1782864300,"time_nano":1782864300001020331i64}),
    ]);
    fs::write(
        root.join("docker-activity"),
        activity
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    fs::write(root.join("docker-processes-mode"), "hold").unwrap();
    fs::write(root.join("docker-filesystem-mode"), "hold").unwrap();
    let mut archive = tar::Builder::new(Vec::new());
    let contents = b"w\0z\n";
    let mut member = tar::Header::new_gnu();
    member.set_size(contents.len() as u64);
    member.set_mode(0o644);
    archive
        .append_data(&mut member, "new file\nD forged", &contents[..])
        .unwrap();
    fs::write(
        root.join("docker-filesystem-copy.tar"),
        archive.into_inner().unwrap(),
    )
    .unwrap();
    fs::write(
        root.join("docker-filesystem-changes"),
        json!([
            {"Path": "/data/new file\nD forged", "Kind": 1},
            {"Path": "/tmp/other.txt", "Kind": 1},
            {"Path": "/data/settings.conf", "Kind": 0},
            {"Path": "/old/removed.cfg", "Kind": 2},
        ])
        .to_string(),
    )
    .unwrap();
    fs::write(root.join("docker-processes-trace"), []).unwrap();
    let network_id = "b".repeat(64);
    let unused_network_id = format!("{}c", "b".repeat(63));
    fs::write(root.join("docker-compose-resources-mode"), "hold").unwrap();
    let resource_rows = [
        json!({"id":selected,"project":"edge-prod","network_ids":[network_id],
            "volumes":[{"name":"edge_data","driver":"local"},{"name":"edge_data","driver":"local"}]}),
        json!({"id":sibling,"project":"edge-prod","network_ids":[network_id,""],
            "volumes":[{"name":"edge_data","driver":"local"},{"name":"backup-00","driver":"local"}]}),
    ];
    fs::write(
        root.join("docker-compose-resources"),
        resource_rows.map(|row| row.to_string()).join("\n"),
    )
    .unwrap();
    fs::write(root.join("docker-network-id"), &network_id).unwrap();
    fs::write(root.join("docker-network-unused-id"), &unused_network_id).unwrap();
    fs::write(root.join("docker-network-mode"), "hold").unwrap();
    fs::write(root.join("docker-network-trace"), []).unwrap();
    fs::write(root.join("docker-networks-mode"), "hold").unwrap();
    let networks = [
        json!({"id":network_id,"name":"bridge","driver":"bridge","scope":"local","compose_project":""}),
        json!({"id":unused_network_id,"name":"spare-net","driver":"bridge","scope":"local","compose_project":"edge-prod","compose_network":"internal-net"}),
        json!({"id":"abcdef0123456789swarm1234","name":"shared-net","driver":"overlay","scope":"swarm","compose_project":""}),
    ];
    fs::write(
        root.join("docker-networks-list"),
        networks.map(|row| row.to_string()).join("\n"),
    )
    .unwrap();
    fs::write(
        root.join("docker-network-unused"),
        json!({"id":unused_network_id,"name":"spare-net","driver":"bridge","scope":"local",
            "internal":true,"subnets":[],"endpoints":[]})
        .to_string(),
    )
    .unwrap();
    fs::write(root.join("docker-volume-mode"), "hold").unwrap();
    fs::write(root.join("docker-volume-trace"), []).unwrap();
    fs::write(root.join("docker-volumes-mode"), "hold").unwrap();
    let mut volumes = (0..22)
        .map(|index| {
            json!({
                "name":format!("backup-{index:02}"),"driver":"local","scope":"local",
                "compose_project":"","compose_volume":"",
            })
        })
        .collect::<Vec<_>>();
    volumes.extend([
        json!({"name":"edge_data","driver":"local","scope":"local",
            "compose_project":"edge-prod","compose_volume":"data"}),
        json!({"name":"nightly_store","driver":"fixture-nfs","scope":"global",
            "compose_project":"edge-prod","compose_volume":"snapshots"}),
    ]);
    fs::write(
        root.join("docker-volumes-list"),
        volumes
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    fs::write(root.join("docker-volume-disk-mode"), "hold").unwrap();
    fs::write(root.join("docker-volume-disk-trace"), []).unwrap();
    fs::write(root.join("docker-build-cache-disk-mode"), "empty").unwrap();
    fs::write(root.join("docker-build-cache-disk-trace"), []).unwrap();
    fs::write(
        root.join("docker-build-cache-disk-empty"),
        "w11term-docker-build-cache-disk-v1\n",
    )
    .unwrap();
    let cache_rows = [
        json!({"id":"idle-shared","kind":"source.local","size":"900MB","in_use":"false","shared":"true","uses":"5","last_used_at":"2026-07-01 00:06:00.001020300 +0530 IST"}),
        json!({"id":"active-big*","kind":"regular","size":"1.25GB","in_use":"true","shared":"false","uses":"2","last_used_at":""}),
        json!({"id":"unknown-size","kind":"exec.cachemount","size":"-1B","in_use":"false","shared":"false","uses":"0","last_used_at":""}),
    ].map(|row| row.to_string()).join("\n");
    fs::write(
        root.join("docker-build-cache-disk"),
        format!("w11term-docker-build-cache-disk-v1\n{cache_rows}\n"),
    )
    .unwrap();
    let volume_disk_rows = [
        json!({"name":"edge_data","driver":"local","size":"900MB","references":"2"}),
        json!({"name":"spare_data","driver":"local","size":"1.25GB","references":"0"}),
        json!({"name":"unknown_data","driver":"local","size":"N/A","references":"-1"}),
    ]
    .map(|row| row.to_string())
    .join("\n");
    fs::write(
        root.join("docker-volume-disk"),
        format!("w11term-docker-volume-disk-v1\n{volume_disk_rows}\n"),
    )
    .unwrap();
    fs::write(root.join("docker-disk-usage-mode"), "hold").unwrap();
    fs::write(root.join("docker-disk-usage-trace"), []).unwrap();
    fs::write(root.join("docker-container-disk-mode"), "hold").unwrap();
    fs::write(root.join("docker-container-disk-trace"), []).unwrap();
    let layer_rows = [
        json!({"id":selected,"name":"web","image":"nginx:latest","state":"restarting","status":"Restarting (1)","size":"900MB"}),
        json!({"id":sibling,"name":"web-shadow","image":"alpine:latest","state":"exited","status":"Exited (0)","size":"1.25GB"}),
        json!({"id":"c".repeat(64),"name":"plain","image":"alpine:latest","state":"running","status":"Up 2 minutes","size":"-1 B"}),
    ].map(|row| row.to_string()).join("\n");
    fs::write(
        root.join("docker-container-disk"),
        format!("w11term-docker-container-disk-v1\n{layer_rows}\n"),
    )
    .unwrap();
    fs::write(root.join("docker-disk-usage"), [
        json!({"Type":"Images","TotalCount":"12","Active":"3","Size":"9.1GB","Reclaimable":"6.2GB (68%)"}),
        json!({"Type":"Containers","TotalCount":"4","Active":"1","Size":"150MB","Reclaimable":"140MB (93%)"}),
        json!({"Type":"Local Volumes","TotalCount":"2","Active":"2","Size":"10GB","Reclaimable":"0B (0%)"}),
        json!({"Type":"Build Cache","TotalCount":"0","Active":"0","Size":"0B","Reclaimable":"0B"}),
    ].map(|row| row.to_string()).join("\n")).unwrap();
    let untagged_image_id = format!("sha256:{}", "f".repeat(64));
    let digest_only_image_id = format!("sha256:{}", "b".repeat(64));
    let registry_digest = format!("sha256:{}", "c".repeat(64));
    let derived_id = "d".repeat(64);
    fs::write(root.join("docker-image-id"), &image_id).unwrap();
    fs::write(root.join("docker-image-mode"), "hold").unwrap();
    fs::write(root.join("docker-image-trace"), []).unwrap();
    fs::write(root.join("docker-image-disk-mode"), "hold").unwrap();
    fs::write(root.join("docker-image-disk-trace"), []).unwrap();
    fs::write(root.join("docker-images-mode"), "hold").unwrap();
    let catalog = [
        json!({"id":image_id,"repository":"nginx","tag":"current","digest":"<none>"}),
        json!({"id":image_id,"repository":"registry.example:5000/web","tag":"stable","digest":registry_digest}),
        json!({"id":image_id,"repository":"registry.example:5000/web","tag":"stable","digest":registry_digest}),
        json!({"id":digest_only_image_id,"repository":"registry.example:5000/archived","tag":"<none>","digest":registry_digest}),
        json!({"id":untagged_image_id,"repository":"<none>","tag":"<none>","digest":"<none>"}),
    ];
    fs::write(
        root.join("docker-images-list"),
        catalog.map(|row| row.to_string()).join("\n"),
    )
    .unwrap();
    fs::write(root.join("docker-image-untagged-id"), &untagged_image_id).unwrap();
    fs::write(
        root.join("docker-image-untagged"),
        json!({"id":untagged_image_id,"tags":[],"digests":[],
            "os":"linux","architecture":"amd64","size":8192,"layers":[]})
        .to_string(),
    )
    .unwrap();
    let image_disk_rows = [
        json!({"id":image_id,"repository":"nginx","tag":"current","size":"12GB","shared":"11.1GB","unique":"900MB","containers":"2"}),
        json!({"id":format!("sha256:{}", "f".repeat(64)),"repository":"<none>","tag":"<none>","size":"1.25GB","shared":"0B","unique":"1.25GB","containers":"0"}),
    ].map(|row| row.to_string()).join("\n");
    fs::write(
        root.join("docker-image-disk"),
        format!("w11term-docker-image-disk-v1\n{image_disk_rows}\n"),
    )
    .unwrap();
    fs::write(
        root.join("docker-image"),
        json!({
            "id": image_id, "tags": ["nginx:current"], "digests": ["nginx@sha256:registry-digest"],
            "os": "linux", "architecture": "amd64", "size": 1048576,
            "created": "2026-01-01T00:05:00Z", "layers": ["sha256:fixture-layer"],
        })
        .to_string(),
    )
    .unwrap();
    fs::write(root.join("docker-image-candidates"), [
        json!({"ID": selected, "Names": "web", "Image": "nginx:latest", "State": "restarting", "Status": "Restarting (1)"}),
        json!({"ID": sibling, "Names": "web-shadow", "Image": "nginx:latest", "State": "exited", "Status": "Exited (0)"}),
        json!({"ID": derived_id, "Names": "descendant", "Image": "nginx:latest", "State": "created", "Status": "Created"}),
    ].map(|row| row.to_string()).join("\n")).unwrap();
    fs::write(
        root.join("docker-image-identities"),
        [
            json!({"id": selected, "image": image_id}),
            json!({"id": sibling, "image": image_id}),
            json!({"id": derived_id, "image": format!("sha256:{}", "f".repeat(64))}),
        ]
        .map(|row| row.to_string())
        .join("\n"),
    )
    .unwrap();
    fs::write(root.join("docker-volume"), json!({
        "name": "edge_data", "driver": "local", "scope": "local",
        "mountpoint": "/var/lib/docker/volumes/edge_data/_data", "created": "2026-01-01T00:05:00Z",
    }).to_string()).unwrap();
    fs::write(root.join("docker-volume-containers"), [
        json!({"ID": selected, "Names": "web", "Image": "nginx", "State": "restarting", "Status": "Restarting (1)", "ComposeProject": "edge-prod", "ComposeService": "gateway"}),
        json!({"ID": sibling, "Names": "web-shadow", "Image": "alpine", "State": "exited", "Status": "Exited (0)", "ComposeProject": "edge-prod", "ComposeService": "worker"}),
    ].map(|row| row.to_string()).join("\n")).unwrap();
    fs::write(root.join("docker-peer-id"), &sibling).unwrap();
    fs::write(root.join("docker-compose-logs-mode"), "hold").unwrap();
    fs::write(root.join("docker-compose-logs-trace"), []).unwrap();
    fs::write(root.join("docker-compose-follow-mode"), "ok").unwrap();
    fs::write(root.join("docker-compose-follow-output"), []).unwrap();
    fs::write(root.join("docker-peer-trace"), []).unwrap();
    fs::write(root.join("docker-peer-inspect"), json!({
        "id": sibling, "name": "/canonical-peer", "status": "running", "mounts": [], "networks": [],
    }).to_string()).unwrap();
    fs::write(
        root.join("docker-network"),
        json!({
            "id": network_id, "name": "bridge", "driver": "bridge", "scope": "local",
            "internal": true, "ipv4_enabled": true, "ipv6_enabled": true,
            "subnets": [
                {"subnet": "172.17.0.0/16", "gateway": "172.17.0.1"},
                {"subnet": "fd00::/64", "gateway": "fd00::1"},
            ],
            "endpoints": [
                {"id": selected, "name": "web", "ipv4": "172.17.0.2/16"},
                {"id": sibling, "name": "web-shadow", "ipv6": "fd00::3/64"},
                {"id": "lb-test", "name": "reported-load-balancer"},
            ],
        })
        .to_string(),
    )
    .unwrap();
    fs::write(root.join("docker-usage-mode"), "ok").unwrap();
    fs::write(root.join("health-trace"), []).unwrap();
    fs::write(
        root.join("docker-inspect"),
        json!({
            "id": selected, "name": "/web", "status": "restarting", "image": "nginx:latest",
            "image_id": image_id, "health": "unhealthy", "healthcheck_configured": true, "restarts": 3,
            "exit_code": 137, "oom_killed": true, "restart_policy": "on-failure",
            "created": "2026-01-01T00:05:00Z", "started": "2026-07-01T00:05:00Z",
            "finished": "0001-01-01T00:00:00Z",
            "memory": 268435456, "nanocpus": 1500000000, "logging_driver": "json-file",
            "network_mode": "bridge", "networks": [{"name": "bridge", "ipv4": "172.17.0.2", "network_id": network_id}],
            "ports": {"80/tcp": [{"HostIp": "::1", "HostPort": "8080"}], "443/tcp": null},
            "mounts": [
                {"kind": "bind", "source": "/srv/site files", "destination": "/usr/share/nginx/html", "read_write": false},
                {"kind": "volume", "name": "edge_data", "driver": "local", "source": "/var/lib/docker/volumes/edge_data/_data", "destination": "/srv/data", "read_write": true},
                {"kind": "volume", "name": "edge_data", "driver": "local", "source": "/var/lib/docker/volumes/edge_data/_data", "destination": "/srv/archive", "read_write": false},
            ]
        }).to_string(),
    )
    .unwrap();
    // Exercise the row limit while staying well below the preview's byte limit.
    let mut older_health_output = String::from("earlier probe passed\n");
    for row in 2..=130 {
        older_health_output.push_str(&format!("older probe row {row}\n"));
    }
    older_health_output.push_str("older probe tail beyond preview\n");
    let mut health = json!({
        "id": selected, "configured": true,
        "state": { "status": "unhealthy", "failing_streak": 3, "runs": [
            {"started": "2026-01-01T00:04:59.900Z", "finished": "2026-01-01T00:05:00Z",
             "exit_code": 0, "output": older_health_output},
            {"started": "2026-07-01T00:04:59.880Z", "finished": "2026-07-01T00:05:00Z",
             "exit_code": 1, "output": "Probe failed 雪\r\n  detail: escaped\u{1b} control\r\n"},
        ]},
    });
    fs::write(root.join("docker-health"), health.to_string()).unwrap();
    health["state"]["status"] = "healthy".into();
    health["state"]["failing_streak"] = 0.into();
    health["state"]["runs"].as_array_mut().unwrap().push(json!({
        "started": "2026-07-01T00:05:01.950Z", "finished": "2026-07-01T00:05:02Z",
        "exit_code": 0, "output": "latest probe recovered\n",
    }));
    fs::write(root.join("docker-health-newer"), health.to_string()).unwrap();
    let events = [
        json!({"id": selected, "kind": "container", "action": "start", "time_nano": 0,
               "time": 1767225900, "exit_code": "", "signal": ""}),
        json!({"id": selected, "kind": "container", "action": "oom", "time_nano": 1782864300001020300i64,
               "time": 1782864300, "exit_code": "", "signal": ""}),
        json!({"id": selected, "kind": "container", "action": "die", "time_nano": 1782864300001020301i64,
               "time": 1782864300, "exit_code": "137", "signal": ""}),
    ];
    fs::write(
        root.join("docker-events"),
        events.map(|event| event.to_string()).join("\n"),
    )
    .unwrap();
    let mut processes = format!(
        "w11term-docker-processes-v1 {selected} running\nPID PPID CPU RSS STATE COMMAND\n45 10 37.5 4096 Ss worker pool\n94 45 3.2 12288 Sl cache\n11 1 1.0 1024 S supervisor\n"
    );
    for pid in 1000..1020 {
        use std::fmt::Write as _;
        writeln!(processes, "{pid} 11 0.0 512 S idle-{pid}").unwrap();
    }
    fs::write(root.join("docker-processes"), processes).unwrap();
    fs::write(root.join("docker-trace"), []).unwrap();
    fs::write(root.join("pty-trace"), []).unwrap();
    fs::write(root.join("docker-shell-trace"), []).unwrap();
    fs::write(root.join("authenticated-users"), []).unwrap();
    fs::write(root.join("live-log-trace"), []).unwrap();
    fs::write(
        root.join("live-log-output"),
        "2026-07-01T00:06:00.000000010Z docker follow stdout\n",
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-docker-containers-ui.ps1", &ssh, state.path());
    let trace = fs::read_to_string(root.join("docker-trace")).unwrap();
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    let ptys: Vec<_> = pty.lines().collect();
    assert_eq!(ptys.len(), 2);
    let shell = ptys[0];
    assert_ne!(shell, ptys[1]);
    assert_eq!(
        fs::read_to_string(root.join("docker-shell-trace"))
            .unwrap()
            .trim(),
        format!("{} {selected}", ptys[1]),
    );
    assert_eq!(
        fs::read_to_string(root.join("authenticated-users"))
            .unwrap()
            .lines()
            .count(),
        1,
        "the container PTY uses the original SSH login"
    );
    let config_trace = fs::read_to_string(root.join("docker-compose-config-trace")).unwrap();
    let config_calls: Vec<_> = config_trace
        .lines()
        .map(|line| {
            let (channel, operation) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            operation
        })
        .collect();
    assert_eq!(
        config_calls,
        [
            "list hold",
            "inspect hold",
            "list mixed",
            "inspect mixed",
            "list replaced",
            "inspect replaced",
            "list replaced",
            "list replaced",
            "list replaced",
            "list replaced",
        ]
    );
    let dependency_trace = fs::read_to_string(root.join("live-log-trace")).unwrap();
    let dependency_calls: Vec<_> = dependency_trace
        .lines()
        .filter_map(|line| line.strip_prefix("compose-dependencies "))
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(dependency_calls, ["hold", "invalid"]);
    let disk_trace = fs::read_to_string(root.join("docker-disk-usage-trace")).unwrap();
    let disk_calls: Vec<_> = disk_trace
        .lines()
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(disk_calls, ["hold", "incomplete", "cancel", "ready"]);
    let image_disk_trace = fs::read_to_string(root.join("docker-image-disk-trace")).unwrap();
    let image_disk_calls: Vec<_> = image_disk_trace
        .lines()
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(image_disk_calls, ["hold", "invalid"]);
    let volume_disk_trace = fs::read_to_string(root.join("docker-volume-disk-trace")).unwrap();
    let volume_disk_calls: Vec<_> = volume_disk_trace
        .lines()
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(volume_disk_calls, ["hold", "invalid"]);
    let build_cache_trace = fs::read_to_string(root.join("docker-build-cache-disk-trace")).unwrap();
    let build_cache_calls: Vec<_> = build_cache_trace
        .lines()
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(build_cache_calls, ["empty", "hold", "invalid"]);
    let layer_trace = fs::read_to_string(root.join("docker-container-disk-trace")).unwrap();
    let layer_calls: Vec<_> = layer_trace
        .lines()
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(layer_calls, ["hold", "invalid"]);
    let health_trace = fs::read_to_string(root.join("docker-health-trace")).unwrap();
    assert_eq!(health_trace.lines().count(), 4);
    for entry in health_trace.lines() {
        let (channel, id) = entry.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        assert_eq!(id, selected);
    }
    let events_trace = fs::read_to_string(root.join("docker-events-trace")).unwrap();
    let queries: Vec<_> = events_trace
        .lines()
        .map(|line| {
            let (channel, query) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            query
        })
        .collect();
    assert_eq!(
        queries,
        ["1h", "15m", "15m", "24h"].map(|window| format!("{window} {selected}"))
    );
    let process_trace = fs::read_to_string(root.join("docker-processes-trace")).unwrap();
    assert_eq!(process_trace.lines().count(), 3);
    for entry in process_trace.lines() {
        let (channel, id) = entry.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        assert_eq!(id, selected);
    }
    let network_trace = fs::read_to_string(root.join("docker-network-trace")).unwrap();
    let expected_networks = [
        &network_id,
        &network_id,
        &network_id,
        &unused_network_id,
        &network_id,
        &network_id,
    ];
    assert_eq!(network_trace.lines().count(), expected_networks.len());
    for (entry, expected) in network_trace.lines().zip(expected_networks) {
        let (channel, id) = entry.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        assert_eq!(id, expected);
    }
    let live_trace = fs::read_to_string(root.join("live-log-trace")).unwrap();
    let network_queries: Vec<_> = live_trace
        .lines()
        .filter_map(|line| line.strip_prefix("networks-list "))
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(network_queries, ["compose", "hold", "invalid"]);
    let attachment_reads: Vec<_> = live_trace
        .lines()
        .filter_map(|line| line.strip_prefix("compose-resources "))
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(attachment_reads, ["hold", "invalid"]);
    let compose_trace = fs::read_to_string(root.join("docker-compose-logs-trace")).unwrap();
    let mut queries: Vec<_> = compose_trace
        .lines()
        .map(|line| {
            let (channel, query) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            query
        })
        .collect();
    queries.sort_unstable();
    let mut expected = [
        format!("{selected} recent"),
        format!("{selected} recent"),
        format!("{sibling} recent"),
        format!("{sibling} recent"),
        format!("{selected} ranged"),
        format!("{selected} ranged"),
        format!("{selected} ranged"),
        format!("{sibling} ranged"),
        format!("{sibling} ranged"),
        format!("{sibling} ranged"),
    ];
    expected.sort_unstable();
    assert_eq!(queries, expected);
    let live = fs::read_to_string(root.join("live-log-trace")).unwrap();
    let filesystem_calls: Vec<_> = live
        .lines()
        .filter_map(|line| line.strip_prefix("filesystem-changes "))
        .map(|line| {
            let (channel, rest) = line.split_once(' ').unwrap();
            let (mode, id) = rest.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            assert_eq!(id, selected);
            mode
        })
        .collect();
    assert_eq!(filesystem_calls, ["hold", "replaced", "empty"]);
    let copies: Vec<_> = live
        .lines()
        .filter_map(|line| line.strip_prefix("filesystem-copy "))
        .collect();
    assert_eq!(copies.len(), 1);
    let (channel, id) = copies[0].split_once(' ').unwrap();
    assert_ne!(channel, shell);
    assert_eq!(id, selected);
    let mut followed = Vec::new();
    for entry in live
        .lines()
        .filter_map(|line| line.strip_prefix("project-follow "))
    {
        let (channel, id) = entry.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        followed.push(id);
    }
    followed.sort_unstable();
    assert_eq!(
        followed,
        [
            selected.as_str(),
            selected.as_str(),
            sibling.as_str(),
            sibling.as_str()
        ]
    );
    let peer = fs::read_to_string(root.join("docker-peer-trace")).unwrap();
    assert_eq!(peer.lines().count(), 12);
    for line in peer.lines() {
        let (channel, command) = line.split_once(' ').unwrap();
        assert_ne!(channel, shell);
        assert!(command.ends_with(&format!(" -- {sibling}")));
    }
    let activity_trace = fs::read_to_string(root.join("docker-activity-trace")).unwrap();
    let activity_queries: Vec<_> = activity_trace
        .lines()
        .map(|line| {
            let (channel, query) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            query
        })
        .collect();
    assert_eq!(activity_queries, ["1h hold", "24h invalid", "24h empty"]);
    let live_activity_channels: Vec<_> = live
        .lines()
        .filter_map(|line| line.strip_prefix("activity-follow "))
        .map(|line| {
            let (channel, window) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            assert_eq!(window, "24h");
            assert!(live.lines().any(|line| line == format!("term {channel}")));
            assert!(live.lines().any(|line| line == format!("close {channel}")));
            channel
        })
        .collect();
    assert_eq!(live_activity_channels.len(), 2);
    let compose_activity_scopes: Vec<_> = live
        .lines()
        .filter_map(|line| line.strip_prefix("compose-activity "))
        .map(|line| {
            let (channel, scope) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            scope
        })
        .collect();
    assert_eq!(compose_activity_scopes, ["project", "worker"]);
    let compose_follow: Vec<_> = live
        .lines()
        .filter_map(|line| line.strip_prefix("compose-activity-follow "))
        .collect();
    let (channel, query) = compose_follow[0].split_once(' ').unwrap();
    assert_eq!(compose_follow.len(), 1);
    assert_eq!(query, "1h worker");
    assert_ne!(channel, shell);
    assert!(live.lines().any(|line| line == format!("term {channel}")));
    assert!(live.lines().any(|line| line == format!("close {channel}")));
    let volumes = fs::read_to_string(root.join("docker-volume-trace")).unwrap();
    let volume_calls: Vec<_> = volumes
        .lines()
        .map(|line| {
            let (channel, name) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            name
        })
        .collect();
    assert_eq!(
        volume_calls,
        [
            "edge_data",
            "edge_data",
            "edge_data",
            "edge_data",
            "spare_data",
            "edge_data",
            "edge_data",
            "nightly_store",
            "nightly_store",
            "edge_data"
        ]
    );
    let volume_catalog_calls: Vec<_> = live
        .lines()
        .filter_map(|line| line.strip_prefix("volumes-list "))
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(
        volume_catalog_calls,
        ["compose", "ok", "ok", "hold", "invalid"]
    );
    let image_trace = fs::read_to_string(root.join("docker-image-trace")).unwrap();
    let image_calls: Vec<_> = image_trace
        .lines()
        .map(|line| {
            let (channel, operation) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            operation
        })
        .collect();
    assert_eq!(
        image_calls,
        [
            format!("docker-image {image_id}"),
            format!("docker-image-candidates {image_id}"),
            format!("docker-image-identities {selected} {derived_id} {sibling}"),
            format!("docker-image {image_id}"),
            format!("docker-image {image_id}"),
            format!("docker-image-candidates {image_id}"),
            format!("docker-image-identities {selected} {derived_id} {sibling}"),
            format!("docker-image {image_id}"),
            format!("docker-image-candidates {image_id}"),
            format!("docker-image-identities {selected} {derived_id} {sibling}"),
            format!("docker-image-untagged {untagged_image_id}"),
            format!("docker-image {image_id}"),
            format!("docker-image-candidates {image_id}"),
            format!("docker-image-identities {selected} {derived_id} {sibling}"),
        ]
    );
    let image_catalog_calls: Vec<_> = live
        .lines()
        .filter_map(|line| line.strip_prefix("images-list "))
        .map(|line| {
            let (channel, mode) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            mode
        })
        .collect();
    assert_eq!(image_catalog_calls, ["hold", "invalid"]);
    assert!(
        trace
            .lines()
            .all(|line| line.split_once(' ').unwrap().0 != shell)
    );
    let logs = format!("--tail=200 -- {selected}");
    assert_eq!(
        trace.lines().filter(|line| line.ends_with(&logs)).count(),
        3
    );
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.contains("docker container inspect --format"))
            .count(),
        6
    );
    let ranking_trace = fs::read_to_string(root.join("docker-ranking-trace")).unwrap();
    let ranking_requests: Vec<_> = ranking_trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell);
            let (mode, ids) = command.split_once(' ').unwrap();
            (
                mode,
                ids.split_whitespace()
                    .collect::<std::collections::BTreeSet<_>>(),
            )
        })
        .collect();
    let project = std::collections::BTreeSet::from([selected.as_str(), sibling.as_str()]);
    let gateway = std::collections::BTreeSet::from([selected.as_str()]);
    assert_eq!(
        ranking_requests,
        [
            ("ok", project.clone()),
            ("replaced", project.clone()),
            ("unavailable", project.clone()),
            ("hold", project.clone()),
            ("live", project.clone()),
            ("export", project.clone()),
            ("hold", project.clone()),
            ("unavailable", gateway.clone()),
            ("hold", gateway.clone()),
            ("ok", gateway.clone()),
            ("live", gateway.clone()),
            ("unavailable", project.clone()),
            ("ok", project.clone()),
            ("live", project.clone()),
            ("ok", project.clone()),
            ("replaced", project.clone()),
            ("live", project),
            ("ok", gateway.clone()),
            ("ok", gateway),
        ]
    );
    assert!(!trace.contains(&sibling));
    assert!(
        trace
            .lines()
            .filter(|line| line.contains("docker container stats --no-stream "))
            .count()
            >= 3
    );
    assert_follow_channels(root, shell, 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "saves a frozen SSH log snapshot through the native dialog and preserves source details"]
async fn native_ssh_health_log_export_freezes_the_displayed_capture() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let id = "a".repeat(64);
    let container =
        json!({"ID":id,"Names":"web","Image":"nginx","State":"running","Status":"Up","Ports":""});
    fs::write(root.join("docker-id"), id).unwrap();
    fs::write(root.join("docker-list"), container.to_string()).unwrap();
    let mut live = String::from("2026-07-01T00:06:00.000000010Z frozen first line 雪\n");
    for line in 2..=68 {
        use std::fmt::Write as _;
        writeln!(&mut live, "retained event {line}").unwrap();
    }
    fs::write(root.join("live-log-output"), &live).unwrap();
    for (name, value) in [
        ("docker-mode", "ok"),
        ("docker-trace", ""),
        ("live-log-trace", ""),
        ("log-history-mode", "ok"),
        ("log-history-trace", ""),
        ("services-mode", "ok"),
        ("services-trace", ""),
        (
            "services-output",
            "w11term-systemd-services-v1\nloaded\nworker@demo.service loaded active running Demo worker\ninstalled\nworker@demo.service enabled enabled\nend\n",
        ),
        (
            "journal-output",
            "2026-11-28T18:20:00+0000 recent journal record\n",
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-log-export-ui.ps1", &ssh, state.path());
    let exported = fs::read_to_string(state.path().join("docker-snapshot.txt")).unwrap();
    assert_eq!(
        exported.split_once("\n\n").unwrap().1,
        format!("docker follow stderr\n{live}"),
    );
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    assert_eq!(trace.lines().count(), 1, "export reused the loaded range");
    server.abort();
}

#[test]
#[ignore = "uses keyboard shortcuts in a detached Health log on an isolated offline fixture"]
fn native_log_reader_shortcuts_work_without_a_terminal() {
    let state = tempfile::tempdir().unwrap();
    drive_gui("ssh-log-reader-shortcuts-ui.ps1", state.path());
}

#[test]
#[ignore = "opens an exported SSH log from the CLI, picker, and recent Diagnostics without a terminal"]
fn native_saved_ssh_log_snapshot_opens_and_searches_offline() {
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("saved-journal.txt");
    let mut file = std::io::BufWriter::new(fs::File::create(&path).unwrap());
    write!(
        file,
        "w11term SSH log snapshot\nSSH test@example:2222\nSystemd journal for worker.service\n\
         From 2026-01-01T00:05:00Z · Before 2026-01-01T00:10:00Z\nOriginal log timestamps\n\n\
         2026-01-01T00:05:00.123Z INFO first archived event\n"
    )
    .unwrap();
    for line in 2..=20_000 {
        writeln!(
            file,
            "{}",
            if line == 14_350 {
                "Startup diagnostic line marker."
            } else {
                "A captured journal entry which contributes to a snapshot over one MiB."
            }
        )
        .unwrap();
    }
    writeln!(file, "2026-01-01T00:09:59.123Z WARNING last archived event").unwrap();
    file.flush().unwrap();
    drop(file);
    assert!(fs::metadata(&path).unwrap().len() > 1024 * 1024);
    let mut retained = fs::File::create(state.path().join("retained-journal.txt")).unwrap();
    writeln!(
        retained,
        "w11term SSH log snapshot\nSSH test@example:2222\nSystem journal\nRetained live output\nOriginal log timestamps\n1000 earlier live lines dropped\n"
    )
    .unwrap();
    for line in 1001..=1060 {
        writeln!(retained, "retained record {line}").unwrap();
    }
    drop(retained);
    fs::write(
        state.path().join("timed-journal.txt"),
        concat!(
            "w11term SSH log snapshot\nSSH test@example:2222\nSystem journal\n",
            "Retained live output\nOriginal log timestamps\n2000 earlier live lines dropped\n\n",
            "2026-11-01T01:30:00-08:00 second occurrence\n",
            "context between timestamped entries\n",
            "[2026-11-01 01:30:00.250-0700] first occurrence\n",
            "2026-11-01T08:40:00Z later entry from the first hour\n",
            "2026-11-01T01:30:00.25-07:00 duplicate timestamp\n",
        ),
    )
    .unwrap();
    fs::write(
        state.path().join("invalid-log.txt"),
        b"w11term SSH log snapshot\n",
    )
    .unwrap();
    drive_gui("ssh-health-saved-log-ui.ps1", state.path());
}

#[test]
#[ignore = "compares and exports two saved SSH log snapshots in the native Diagnostics viewer"]
fn native_saved_ssh_logs_compare_offline() {
    let state = tempfile::tempdir().unwrap();
    let before = state.path().join("before-log.txt");
    let after = state.path().join("after-log.txt");
    fs::write(
        before,
        concat!(
            "w11term SSH log snapshot\nSSH before@example:22\nSystem journal\n",
            "Retained live output\nOriginal log timestamps\n2 earlier live lines dropped\n\n",
            "2026-07-01T00:05:00.123Z unchanged event\n",
            "2026-07-01T00:05:01.123Z missing response\n",
            "2026-07-01T00:05:02.123Z retry operation\n",
        ),
    )
    .unwrap();
    let mut file = std::io::BufWriter::new(fs::File::create(&after).unwrap());
    write!(
        file,
        "w11term SSH log snapshot\nSSH after@example:2222\nSystem journal\n\
         From 2026-11-01T00:05:00Z · Before 2026-11-01T09:30:00Z\nLog timestamps in Windows local time\n\n\
         2026-10-31T17:05:01-07:00 unchanged event\n\
         2026-11-01T01:20:00-07:00 retry operation\n\
         [2026-11-01 01:20:00-0800] retry operation\n"
    )
    .unwrap();
    for number in 0..24 {
        writeln!(file, "new message {number:02}").unwrap();
    }
    writeln!(file, "special final alert").unwrap();
    for _ in 0..6 {
        writeln!(file, "new message 23").unwrap();
    }
    file.flush().unwrap();
    drop(file);
    drive_gui("ssh-health-compare-logs-ui.ps1", state.path());
}

#[test]
#[ignore = "opens a saved log timeline and inspects a source line in native Diagnostics"]
fn native_saved_ssh_log_timeline_reopens_its_source_and_page() {
    use w11term::ssh::health::log_snapshot::Header;

    let state = tempfile::tempdir().unwrap();
    let mut journal = fs::File::create(state.path().join("journal.txt")).unwrap();
    writeln!(journal, "w11term SSH log snapshot\nSSH user@journal:22\nSystem journal\nRetained live output\nOriginal log timestamps\n40 earlier live lines dropped\n").unwrap();
    for second in 0..12 {
        writeln!(
            journal,
            "2026-11-01T10:30:{second:02}Z ERROR journal {second}"
        )
        .unwrap();
    }
    drop(journal);
    let mut sftp = fs::File::create(state.path().join("application.txt")).unwrap();
    Header::write_sftp_preamble(&mut sftp, "user@app:22", "/var/log/app.log").unwrap();
    writeln!(
        sftp,
        "untimestamped source context\n2026-11-01T10:30:12Z ERROR application failure {} timeline-tail-witness\nretry detail",
        "x".repeat(192)
    )
    .unwrap();
    drop(sftp);
    drive_gui("ssh-log-timeline-ui.ps1", state.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drags the tab list beside SSH and restores its width beside local PowerShell"]
async fn native_tab_sidebar_drag_keeps_focus_and_restores_the_width() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let trace = remote.path().join("keyboard-input.bin");
    fs::write(&trace, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("tab-sidebar-drag-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(trace).unwrap(), b"after-drag");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "drags the native SSH Health sidebar and restores its width after restart"]
async fn native_ssh_health_sidebar_width_persists_and_fits_the_window() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), _remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("ssh-health-sidebar-width-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "captures SSH logs through the control CLI and opens the same command window in History"]
async fn native_ssh_log_cli_captures_without_opening_the_sidebar() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let container_id = "a".repeat(64);
    fs::write(root.join("docker-id"), &container_id).unwrap();
    let container = json!({"ID":container_id,"Names":"web","Image":"nginx","State":"running","Status":"Up","Ports":""});
    fs::write(root.join("docker-list"), container.to_string()).unwrap();
    fs::write(
        root.join("copy-history.vt"),
        concat!(
            "\x1b]133;A\x07$ \x1b]133;B\x07earlier test\r\n\x1b]133;C\x07\x1b]133;D;0\x07\r\n",
            "\x1b]133;A\x07$ \x1b]133;B\x07fixture deploy\r\n\x1b]133;C\x07fixture-deploy-running\r\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join("deferred-output.vt"),
        b"\x1b]133;D;17\x07\r\nfixture-deploy-finished\r\n",
    )
    .unwrap();
    fs::write(root.join("hold-shell-output"), []).unwrap();
    let invocation_range = format!(
        "--since=@1793521800 --until=@1793525399.999999{}",
        INVOCATION_JOURNAL_FILTER
            .replace(CURRENT_INVOCATION, OLDER_INVOCATION)
            .replacen(
                " -- ",
                &format!(" --priority=warning --boot={PREVIOUS_JOURNAL_BOOT} -- "),
                1
            ),
    );
    fs::write(root.join("log-history-journal-windows"), &invocation_range).unwrap();
    fs::write(
        root.join("service-runs-output"),
        format!(
            "records\n{}\n{}\n{}\n",
            json!({"__REALTIME_TIMESTAMP":"1793525410123456","_SYSTEMD_INVOCATION_ID":CURRENT_INVOCATION}),
            json!({"__REALTIME_TIMESTAMP":"1793525400123456","_SYSTEMD_INVOCATION_ID":CURRENT_INVOCATION}),
            json!({"__REALTIME_TIMESTAMP":"1793521800123456","OBJECT_SYSTEMD_INVOCATION_ID":OLDER_INVOCATION}),
        ),
    )
    .unwrap();
    for (name, value) in [
        ("log-history-mode", "repeated-hour"),
        ("log-history-trace", ""),
        ("timer-capture-trace", ""),
        (
            "log-history-journal-window-0",
            "earlier invocation warning\n",
        ),
        (
            "invocation-journal-warning-output",
            "later invocation warning\n",
        ),
        (
            "older-invocation-warning-output",
            "earlier invocation warning\n",
        ),
        ("docker-mode", "ok"),
        ("docker-trace", ""),
        ("services-mode", "ok"),
        ("services-trace", ""),
        (
            "pinned-service-output",
            "2026-11-01T08:55:00+0000 recent boot-scoped service event\n",
        ),
        ("journal-services-trace", ""),
        (
            "journal-services-output",
            "{\"_SYSTEMD_UNIT\":\"worker@demo.service\"}\n",
        ),
        (
            "services-output",
            "w11term-systemd-services-v1\nloaded\nworker@next.service loaded active running Replacement worker\ninstalled\nworker@next.service enabled enabled\nend\n",
        ),
        ("pty-trace", ""),
        ("system-journal-mode", "ok"),
        ("system-journal-trace", ""),
        (
            "system-journal-warning-output",
            concat!(
                "2026-01-01T00:05:00+0000 winter warning\n",
                "2026-07-01T00:05:00+0000 summer warning\n",
                "2026-11-01T08:30:00+0000 first 01:30 Pacific\n",
                "2026-11-01T09:30:00+0000 second 01:30 Pacific\n",
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-log-capture-cli.ps1", &ssh, state.path());

    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 1);
    let invocations = fs::read_to_string(root.join("service-runs-trace")).unwrap();
    assert_eq!(invocations.lines().count(), 2);
    assert!(invocations.lines().all(|channel| channel != shell.trim()));
    let journal = fs::read_to_string(root.join("system-journal-trace")).unwrap();
    let ranges = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let scans = fs::read_to_string(root.join("journal-services-trace")).unwrap();
    assert_eq!(journal.lines().count(), 1);
    assert_eq!(ranges.lines().count(), 12);
    for event in [
        " --since=@1793521650 --until=@1793521949.999999 --unit='worker@demo.service'",
        " --since=@1793525397 --until=@1793525403.999999 --unit='worker@demo.service'",
    ] {
        assert_eq!(
            ranges.lines().filter(|line| line.ends_with(event)).count(),
            1
        );
    }
    assert_eq!(scans.lines().count(), 2);
    for line in journal.lines().chain(ranges.lines()).chain(scans.lines()) {
        let (channel, _) = line.split_once(' ').unwrap();
        assert_ne!(channel, shell.trim());
    }
    let recent = fs::read_to_string(root.join("services-trace")).unwrap();
    let mut lines = recent.lines();
    let channel = lines
        .find_map(|line| line.strip_prefix("pinned-service "))
        .unwrap();
    assert_ne!(channel, shell.trim());
    assert_eq!(
        lines.next().unwrap(),
        format!(
            "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso --lines=200 --unit='worker@demo.service' --boot={PREVIOUS_JOURNAL_BOOT}"
        )
    );
    assert!(ranges.lines().any(|line| line.ends_with(&format!(
        " --since=@1793521800 --until=@1793525399.999999 --unit='worker@demo.service' --priority=err --boot={PREVIOUS_JOURNAL_BOOT}"
    ))));
    assert_eq!(
        ranges
            .lines()
            .filter(|line| line.ends_with(&invocation_range))
            .count(),
        1
    );
    for (prefix, id, expected) in [
        ("invocation-journal ", CURRENT_INVOCATION, 3),
        ("older-invocation ", OLDER_INVOCATION, 1),
    ] {
        let filter = INVOCATION_JOURNAL_FILTER
            .replacen(" -- ", " --priority=warning -- ", 1)
            .replace(CURRENT_INVOCATION, id);
        let captures: Vec<_> = recent
            .lines()
            .zip(recent.lines().skip(1))
            .filter_map(|(line, command)| {
                line.strip_prefix(prefix).map(|channel| (channel, command))
            })
            .collect();
        assert_eq!(captures.len(), expected, "{prefix}");
        for (channel, command) in captures {
            assert_ne!(channel, shell.trim());
            assert!(command.ends_with(&filter), "{command}");
        }
    }
    let header = w11term::ssh::health::log_snapshot::Header::read(&mut std::io::BufReader::new(
        fs::File::open(state.path().join("journal snapshot.txt")).unwrap(),
    ))
    .unwrap();
    assert_eq!(
        header.severity,
        w11term::ssh::health::JournalSeverity::Warning
    );
    use w11term::ssh::health::JournalSeverity;
    use w11term::ssh::health::log_snapshot::Scope;
    for (name, unit, is_range, severity) in [
        (
            "pinned recent.txt",
            "worker@demo.service",
            false,
            JournalSeverity::All,
        ),
        (
            "pinned range.txt",
            "worker@demo.service",
            true,
            JournalSeverity::Error,
        ),
        (
            "recent timer journal.txt",
            "cache-refresh.timer",
            false,
            JournalSeverity::Warning,
        ),
        (
            "ranged timer journal.txt",
            "cache-refresh.timer",
            true,
            JournalSeverity::Error,
        ),
    ] {
        let header = w11term::ssh::health::log_snapshot::Header::read(
            &mut std::io::BufReader::new(fs::File::open(state.path().join(name)).unwrap()),
        )
        .unwrap();
        assert_eq!(header.source, format!("Systemd journal for {unit}"));
        assert_eq!(header.boot.unwrap().as_str(), PREVIOUS_JOURNAL_BOOT);
        assert_eq!(header.severity, severity);
        assert_eq!(matches!(header.scope, Scope::Range(_)), is_range);
    }
    let timers = fs::read_to_string(root.join("timer-capture-trace")).unwrap();
    let queries: Vec<_> = timers
        .lines()
        .map(|line| {
            let (channel, query) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            query
        })
        .collect();
    assert_eq!(
        queries,
        [
            format!(
                "--lines=200 --system --unit='cache-refresh.timer' --priority=warning --boot={PREVIOUS_JOURNAL_BOOT}"
            ),
            format!(
                "--since=@1793521800 --until=@1793525399.999999 --system --unit='cache-refresh.timer' --priority=err --boot={PREVIOUS_JOURNAL_BOOT}"
            ),
        ]
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares service journals from two authenticated SSH panes without taking focus"]
async fn native_ssh_log_cli_compares_service_runs_across_connections() {
    let (Source::Ssh(before), before_remote, _, before_server) = fixture_server(false).await else {
        unreachable!()
    };
    let (Source::Ssh(after), after_remote, _, after_server) = fixture_connections(false, 2).await
    else {
        unreachable!()
    };
    assert_ne!(before.port, after.port);
    let warning = INVOCATION_JOURNAL_FILTER.replacen(" -- ", " --priority=warning -- ", 1);
    let peer_unit = warning.replace("worker@canonical.service", "worker@peer.service");
    let before_window = format!("--since=@1793521800 --until=@1793521859.999999{warning}");
    let after_window = format!("--since=@1793525400 --until=@1793525459.999999{peer_unit}");
    let older_window = format!(
        "--since=@1793518200 --until=@1793518259.999999{}",
        warning.replace(CURRENT_INVOCATION, OLDER_INVOCATION)
    );
    for (root, message) in [
        (before_remote.path(), "baseline invocation warning\n"),
        (after_remote.path(), "peer invocation warning\n"),
    ] {
        fs::write(root.join("pty-trace"), "").unwrap();
        fs::write(root.join("services-trace"), "").unwrap();
        fs::write(root.join("invocation-journal-warning-output"), message).unwrap();
    }
    let record = |invocation, micros| json!({"__REALTIME_TIMESTAMP":micros,"_SYSTEMD_INVOCATION_ID":invocation});
    for (root, records) in [
        (
            before_remote.path(),
            [
                record(CURRENT_INVOCATION, "1793521810000000"),
                record(CURRENT_INVOCATION, "1793521800123456"),
                record(OLDER_INVOCATION, "1793518200123456"),
            ],
        ),
        (
            after_remote.path(),
            [
                record(OLDER_INVOCATION, "1793529000123456"),
                record(CURRENT_INVOCATION, "1793525412000000"),
                record(CURRENT_INVOCATION, "1793525400123456"),
            ],
        ),
    ] {
        let [one, two, three] = records;
        fs::write(
            root.join("service-runs-output"),
            format!("records\n{one}\n{two}\n{three}\n"),
        )
        .unwrap();
    }
    for (root, windows, message, lines, timing) in [
        (
            before_remote.path(),
            format!("{before_window}\n{older_window}"),
            "baseline window warning\n",
            205,
            "2026-11-01T08:30:01+0000 dependencies ready\n",
        ),
        (
            after_remote.path(),
            after_window.clone(),
            "peer window warning\n",
            206,
            "2026-11-01T09:30:07+0000 dependencies ready\n",
        ),
    ] {
        fs::write(root.join("log-history-mode"), "journal-windows").unwrap();
        fs::write(root.join("log-history-trace"), "").unwrap();
        fs::write(root.join("log-history-journal-windows"), windows).unwrap();
        fs::write(
            root.join("log-history-journal-window-0"),
            message.repeat(lines) + timing,
        )
        .unwrap();
    }
    fs::write(
        before_remote.path().join("log-history-journal-window-1"),
        "older invocation warning\n",
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": {
            "baseline-ssh": before,
            "peer-ssh": after,
            "Palette PowerShell": {
                "backend": "local",
                "executable": "powershell.exe",
                "args": ["-NoProfile", "-NoLogo"]
            }
        }}))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("peer-fixture-root"),
        after_remote.path().to_str().unwrap(),
    )
    .unwrap();
    drive_gui("ssh-log-compare-hosts-cli.ps1", state.path());

    let missing_window = format!("--since=@1793525460 --until=@1793525519.999999{peer_unit}");
    for (root, shells, listings, queries, windows) in [
        (
            before_remote.path(),
            1,
            3,
            &[&warning, &warning, &warning][..],
            &[
                &before_window,
                &before_window,
                &before_window,
                &older_window,
                &before_window,
                &before_window,
            ][..],
        ),
        (
            after_remote.path(),
            2,
            2,
            &[&warning, &peer_unit][..],
            &[&after_window, &after_window, &missing_window][..],
        ),
    ] {
        let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
        assert_eq!(shell.lines().count(), shells);
        let run_queries = fs::read_to_string(root.join("service-runs-trace")).unwrap();
        assert_eq!(run_queries.lines().count(), listings);
        assert!(
            run_queries
                .lines()
                .all(|channel| shell.lines().all(|shell_channel| channel != shell_channel))
        );
        let log = fs::read_to_string(root.join("services-trace")).unwrap();
        let mut trace = log.lines();
        for query in queries {
            let channel = trace
                .next()
                .and_then(|line| line.strip_prefix("invocation-journal "))
                .unwrap();
            assert!(shell.lines().all(|shell_channel| channel != shell_channel));
            assert!(trace.next().unwrap().ends_with(query.as_str()), "{log}");
        }
        assert!(trace.next().is_none(), "{log}");
        let log = fs::read_to_string(root.join("log-history-trace")).unwrap();
        assert_eq!(log.lines().count(), windows.len(), "{log}");
        for (line, window) in log.lines().zip(windows) {
            let (channel, command) = line.split_once(' ').unwrap();
            assert!(shell.lines().all(|shell_channel| channel != shell_channel));
            assert!(command.ends_with(window.as_str()), "{command}");
            assert!(!command.contains("--lines="), "{command}");
        }
    }
    before_server.abort();
    after_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "selects a peer service run in SSH Health and reloads it on the peer's replacement connection"]
async fn native_ssh_health_compares_service_runs_with_a_peer() {
    let (Source::Ssh(before), before_remote, _, before_server) = fixture_server(false).await else {
        unreachable!()
    };
    let (Source::Ssh(peer), peer_remote, _, peer_server) = fixture_connections(false, 2).await
    else {
        unreachable!()
    };
    let before_root = before_remote.path();
    let peer_root = peer_remote.path();
    fs::write(before_root.join("services-mode"), "ok").unwrap();
    fs::write(before_root.join("service-details-mode"), "ok").unwrap();
    fs::write(peer_root.join("services-mode"), "ok").unwrap();
    let peers = (0..21)
        .map(|index| format!("backend-{index:02}.service loaded active running Auxiliary backend"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(
        peer_root.join("services-output"),
        format!("w11term-systemd-services-v1\nloaded\n{peers}\nworker@peer.service loaded active running Deployment gateway\ninstalled\nworker@.service enabled enabled\nend\n"),
    )
    .unwrap();
    fs::write(
        before_root.join("services-output"),
        "w11term-systemd-services-v1\nloaded\nworker@demo.service loaded active running Background worker\ninstalled\nworker@demo.service enabled enabled\nend\n",
    )
    .unwrap();
    fs::write(
        before_root.join("service-details-output"),
        "Id=worker@canonical.service\nNames=worker@canonical.service worker@demo.service\nLoadState=loaded\nActiveState=active\nSubState=running\nInvocationID=0123456789abcdef0123456789abcdef\n",
    )
    .unwrap();
    let run = json!({"__REALTIME_TIMESTAMP":"1782864300012345","_SYSTEMD_INVOCATION_ID":CURRENT_INVOCATION});
    let later = json!({"__REALTIME_TIMESTAMP":"1782864450000000","_SYSTEMD_INVOCATION_ID":CURRENT_INVOCATION});
    let earlier = json!({"__REALTIME_TIMESTAMP":"1767225900000000","_SYSTEMD_INVOCATION_ID":OLDER_INVOCATION});
    let first_earlier = json!({"__REALTIME_TIMESTAMP":"1767225875123456","_SYSTEMD_INVOCATION_ID":OLDER_INVOCATION});
    fs::write(
        before_root.join("service-runs-output"),
        format!("records\n{later}\n{run}\n"),
    )
    .unwrap();
    fs::write(
        peer_root.join("service-runs-output"),
        format!("records\n{later}\n{run}\n{earlier}\n{first_earlier}\n"),
    )
    .unwrap();
    for root in [before_root, peer_root] {
        fs::write(root.join("pty-trace"), "").unwrap();
        fs::write(root.join("services-trace"), "").unwrap();
    }
    fs::write(
        before_root.join("invocation-journal-warning-output"),
        "baseline phase complete\n",
    )
    .unwrap();
    let filter = INVOCATION_JOURNAL_FILTER.replacen(" -- ", " --priority=warning -- ", 1);
    let peer_filter = filter
        .replace(CURRENT_INVOCATION, OLDER_INVOCATION)
        .replace("worker@canonical.service", "worker@peer.service");
    let before_range = format!("--since=@1793521800 --until=@1793521859.999999{filter}");
    let after_range = format!("--since=@1793525400 --until=@1793525459.999999{peer_filter}");
    let before_first = format!("--since=@1782864300 --until=@1782864359.999999{filter}");
    let after_first = format!("--since=@1767225875 --until=@1767225934.999999{peer_filter}");
    for (root, window, first) in [
        (
            before_root,
            (&before_range, "baseline window complete\n"),
            (
                &before_first,
                "baseline first minute complete\n2026-07-01T00:05:01+0000 dependencies ready\n",
            ),
        ),
        (
            peer_root,
            (&after_range, "peer window failed\n"),
            (
                &after_first,
                "peer first minute failed\n2026-01-01T00:04:42+0000 dependencies ready\n",
            ),
        ),
    ] {
        fs::write(root.join("log-history-mode"), "journal-windows").unwrap();
        fs::write(root.join("log-history-trace"), "").unwrap();
        fs::write(
            root.join("log-history-journal-windows"),
            format!("{}\n{}", window.0, first.0),
        )
        .unwrap();
        fs::write(root.join("log-history-journal-window-0"), window.1).unwrap();
        fs::write(root.join("log-history-journal-window-1"), first.1).unwrap();
    }

    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("profiles.json"),
        serde_json::to_vec(&json!({"profiles": {"baseline-ssh": before, "peer-ssh": peer}}))
            .unwrap(),
    )
    .unwrap();
    fs::write(
        state.path().join("peer-fixture-root"),
        peer_root.to_str().unwrap(),
    )
    .unwrap();
    drive_gui("ssh-service-run-peer-ui.ps1", state.path());

    for (root, inventories, reads, ranges, recent) in [
        (
            before_root,
            1,
            1,
            [&before_range, &before_first, &before_range].as_slice(),
            1,
        ),
        (peer_root, 3, 3, [&after_first, &after_range].as_slice(), 0),
    ] {
        let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
        let list = fs::read_to_string(root.join("service-runs-trace")).unwrap();
        assert_eq!(list.lines().count(), reads);
        assert!(
            list.lines()
                .all(|channel| !shell.lines().any(|pty| channel == pty))
        );
        let journal = fs::read_to_string(root.join("services-trace")).unwrap();
        let inventory_channels: Vec<_> = journal
            .lines()
            .filter_map(|line| line.strip_prefix("services "))
            .collect();
        assert_eq!(inventory_channels.len(), inventories, "{journal}");
        assert!(
            inventory_channels
                .iter()
                .all(|channel| !shell.lines().any(|pty| *channel == pty))
        );
        let captures: Vec<_> = journal
            .lines()
            .zip(journal.lines().skip(1))
            .filter_map(|(line, query)| {
                line.strip_prefix("invocation-journal ")
                    .map(|channel| (channel, query))
            })
            .collect();
        assert_eq!(captures.len(), recent, "{journal}");
        for (channel, query) in captures {
            assert!(!shell.lines().any(|pty| channel == pty));
            assert!(query.ends_with(&filter), "{query}");
        }
        let windows = fs::read_to_string(root.join("log-history-trace")).unwrap();
        assert_eq!(windows.lines().count(), ranges.len(), "{windows}");
        for (line, range) in windows.lines().zip(ranges) {
            let (channel, query) = line.split_once(' ').unwrap();
            assert!(!shell.lines().any(|pty| channel == pty));
            assert!(query.ends_with(range.as_str()), "{query}");
        }
    }
    before_server.abort();
    peer_server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reads manual and preset historical Docker and systemd log ranges in the Windows time zone"]
async fn native_ssh_log_history_uses_absolute_ranges_and_bounds_output() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    let selected = "a".repeat(64);
    let container = json!({"ID":selected,"Names":"web","Image":"nginx","State":"running","Status":"Up","Ports":""});
    fs::write(root.join("docker-id"), selected).unwrap();
    fs::write(root.join("docker-list"), container.to_string()).unwrap();
    for (name, value) in [
        ("log-history-mode", "large"),
        ("log-history-trace", ""),
        ("pty-trace", ""),
        ("services-mode", "ok"),
        ("services-trace", ""),
        (
            "services-output",
            "w11term-systemd-services-v1\nloaded\nworker@demo.service loaded active running Demo worker\ninstalled\nworker@demo.service enabled enabled\nend\n",
        ),
        (
            "journal-output",
            "2026-11-28T18:20:00+0000 recent journal record\n",
        ),
        ("docker-mode", "ok"),
        ("docker-trace", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-log-history-ui.ps1", &ssh, state.path());

    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 3);
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let commands: Vec<_> = trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            // All range reads are on the first login. The final independent
            // connection has its own channel numbering.
            assert!(!shell.lines().take(2).any(|pty| channel == pty));
            command
        })
        .collect();
    assert_eq!(commands.len(), 11);
    assert!(
        commands[6].ends_with(
            " --since=@1793525397 --until=@1793525403.999999 --unit='worker@demo.service'"
        )
    );
    assert!(
        commands[7].ends_with(
            " --since=@1793525390 --until=@1793525396.999999 --unit='worker@demo.service'"
        )
    );
    assert_eq!(
        commands[8], commands[6],
        "stepping forward restores the exact query"
    );
    assert!(commands[0].contains("docker container logs --timestamps --since="));
    assert_eq!(commands[1], commands[0]);
    assert!(commands[2].contains("journalctl --no-pager"));
    assert!(commands[3..9].iter().all(|command| {
        command.contains("journalctl --no-pager")
            && command.ends_with("--unit='worker@demo.service'")
    }));
    let system = commands[6].replace("--unit='worker@demo.service'", "--system");
    assert_eq!(commands[9], system);
    assert_eq!(commands[10], format!("{system} -- _TRANSPORT=kernel"));
    assert_eq!(
        commands[3], commands[4],
        "refresh keeps the preset's absolute bounds"
    );
    assert!(commands.iter().all(|command| !command.contains("--follow")));
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses a saved SSH Health interval to browse its Docker and journal logs on the matching pane"]
async fn native_ssh_health_interval_opens_logs_on_the_matching_pane() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let selected = "a".repeat(64);
    let boot = "9bad41f7-3825-4cc5-b7e9-28eba53a1615";
    let system_window = "--since=@1782864300 --until=@1782864599.999999 --system --boot=9bad41f738254cc5b7e928eba53a1615";
    let between = "--since=@1767226050 --until=@1767226060.999999 --system --boot=9bad41f738254cc5b7e928eba53a1615";
    let service_window = "--since=@1782864300 --until=@1782864599.999999 --unit='retired@west.service' --boot=9bad41f738254cc5b7e928eba53a1615";
    let discovery = concat!(
        "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --no-pager --quiet --reverse --output=json ",
        "--output-fields=_SYSTEMD_UNIT,UNIT,OBJECT_SYSTEMD_UNIT,COREDUMP_UNIT,_PID,_UID,MESSAGE_ID --lines=2049 ",
        "--since=@1782864300 --until=@1782864599.999999 --boot=9bad41f738254cc5b7e928eba53a1615"
    );
    let scan = concat!(
        "{\"_SYSTEMD_UNIT\":\"retired@west.service\"}\n",
        "{\"_PID\":\"1\",\"UNIT\":\"manager-only.service\"}\n"
    )
    .to_owned()
        + &"{}\n".repeat(2046)
        + "{\"_SYSTEMD_UNIT\":\"outside-limit.service\"}\n";
    fs::write(root.join("journal-services-command"), discovery).unwrap();
    fs::write(root.join("journal-services-output"), scan).unwrap();
    fs::write(root.join("journal-services-trace"), "").unwrap();
    fs::write(
        root.join("log-history-journal-windows"),
        [system_window, service_window, between].join("\n"),
    )
    .unwrap();
    fs::write(
        root.join("log-history-journal-window-2"),
        concat!(
            "2026-01-01T00:07:40+0000 range endpoint event\n",
            "undated continuation\n",
            "2026-01-01T00:07:30.600+0000 before the spike\n",
            "2026-01-01T00:07:30.900+0000 after the spike\n",
        ),
    )
    .unwrap();
    let container = json!({"ID":selected,"Names":"web","Image":"nginx","State":"running","Status":"Up","Ports":""});
    fs::write(root.join("docker-id"), &selected).unwrap();
    fs::write(root.join("docker-list"), container.to_string()).unwrap();
    for (name, value) in [
        ("system-journal-mode", "ok"),
        ("log-history-mode", "journal-windows"),
        ("log-history-trace", ""),
        ("pty-trace", ""),
        ("docker-mode", "ok"),
        ("docker-trace", ""),
        ("services-mode", "ok"),
        ("services-trace", ""),
        (
            "services-output",
            "w11term-systemd-services-v1\nloaded\nworker@demo.service loaded active running Demo worker\ninstalled\nworker@demo.service enabled enabled\nend\n",
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }

    let state = tempfile::tempdir().unwrap();
    let write_history = |name: &str, older: &str, latest: &str, port, boot| {
        let buckets: Vec<_> = (0..24)
            .map(|index| {
                let sample = match index {
                    21 => Some((older, 47)),
                    23 => Some((latest, 25)),
                    _ => None,
                };
                json!({
                    "seconds_before_latest_interval": (23 - index) * 5,
                    "last_sampled_at": sample.map(|(time, _)| time),
                    "peaks": sample.map(|(_, ram)| json!({
                        "cpu": {"total_percent": 50, "logical_cpus": []},
                        "memory": {"ram_used_percent": ram},
                        "pressure": {"window_seconds": 10},
                        "network": {"interfaces": []},
                        "block_io": {"devices": []}
                    }))
                })
            })
            .collect();
        let doc = json!({
            "kind": "w11term-ssh-health-history", "schema_version": 1,
            "endpoint": {"host": ssh.host, "user": ssh.user, "port": port},
            "boot_id": boot,
            "sampled_at": latest, "stale": false, "bucket_seconds": 5, "buckets": buckets,
        });
        fs::write(state.path().join(name), serde_json::to_vec(&doc).unwrap()).unwrap();
    };
    write_history(
        "winter.json",
        "2026-01-01T00:07:30.700Z",
        "2026-01-01T00:07:40.700Z",
        ssh.port,
        Some(boot),
    );
    write_history(
        "summer.json",
        "2026-07-01T00:07:20.400Z",
        "2026-07-01T00:07:30.400Z",
        ssh.port,
        Some(boot),
    );
    write_history(
        "legacy.json",
        "2026-07-01T00:07:20.400Z",
        "2026-07-01T00:07:30.400Z",
        ssh.port,
        None,
    );
    write_history(
        "other-port.json",
        "2026-01-01T00:07:30.700Z",
        "2026-01-01T00:07:40.700Z",
        ssh.port ^ 1,
        Some(boot),
    );
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-interval-logs-ui.ps1", &ssh, state.path());

    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 1);
    let scan_trace = fs::read_to_string(root.join("journal-services-trace")).unwrap();
    let scans: Vec<_> = scan_trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            command
        })
        .collect();
    assert_eq!(scans, [discovery, discovery]);
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let commands: Vec<_> = trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            command
        })
        .collect();
    let docker = format!(
        "LC_ALL=C docker container logs --timestamps --since=2026-01-01T00:05:00Z --until=2026-01-01T00:09:59.999999999Z -- {selected}"
    );
    let journal = "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --no-pager --quiet --output=short-iso";
    assert_eq!(
        commands,
        [
            docker,
            format!("{journal} {between}"),
            format!("{journal} {system_window}"),
            format!("{journal} {system_window}"),
            format!("{journal} {service_window}"),
            format!("{journal} --since=@1782864300 --until=@1782864599.999999 --system"),
        ]
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews Docker controls through the native SSH Health sidebar and checks exact targeting"]
async fn native_ssh_docker_controls_require_review_and_report_remote_outcomes() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let selected = format!("{}1", "a".repeat(63));
    let sibling = format!("{}2", "a".repeat(63));
    let shadow = json!({"ID":sibling,"Names":"web-shadow","Image":"alpine:latest","State":"running","Status":"Up initially","Ports":""});
    let main = json!({"ID":selected,"Names":"web","Image":"nginx:latest","State":"restarting","Status":"Restarting (1)","Ports":""});
    fs::write(root.join("docker-list"), format!("{shadow}\n{main}")).unwrap();
    fs::write(root.join("docker-id"), &selected).unwrap();
    for (name, value) in [
        ("docker-mode", "ok"),
        ("docker-trace", ""),
        ("pty-trace", ""),
        ("docker-control-mode", "hold"),
        ("docker-control-trace", ""),
        ("docker-inspect-mode", "ok"),
        ("docker-restart-mode", "stale"),
        ("docker-restart-trace", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    fs::write(
        root.join("docker-inspect"),
        json!({
            "id": selected, "name": "/web", "status": "exited", "image": "nginx:latest",
            "restart_policy": "no", "restart_max_retries": 0, "auto_remove": false,
            "mounts": [], "networks": [],
        })
        .to_string(),
    )
    .unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-docker-controls-ui.ps1", &ssh, state.path());

    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 1);
    let trace = fs::read_to_string(root.join("docker-control-trace")).unwrap();
    let actions: Vec<_> = trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            command
        })
        .collect();
    assert_eq!(
        actions,
        ["restart", "start", "stop"].map(|verb| format!("{verb} {selected}"))
    );
    let policy_trace = fs::read_to_string(root.join("docker-restart-trace")).unwrap();
    let policy_actions: Vec<_> = policy_trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            command
        })
        .collect();
    assert_eq!(
        policy_actions,
        ["no", "unless-stopped"].map(|previous| format!("{selected} {previous} 0 on-failure:3")),
    );
    let inventory = fs::read_to_string(root.join("docker-list")).unwrap();
    let first: serde_json::Value = serde_json::from_str(inventory.lines().next().unwrap()).unwrap();
    assert_eq!(first, shadow);
    server.abort();
}

fn assert_follow_channels(root: &Path, shell: &str, expected: usize) {
    let trace = fs::read_to_string(root.join("live-log-trace")).unwrap();
    let channels: Vec<_> = trace
        .lines()
        .filter_map(|line| line.strip_prefix("follow "))
        .filter_map(|line| line.split_once(' '))
        .map(|(channel, _)| channel)
        .collect();
    assert_eq!(channels.len(), expected);
    for channel in channels {
        assert_ne!(channel, shell);
        assert!(trace.lines().any(|line| line == format!("term {channel}")));
        assert!(trace.lines().any(|line| line == format!("close {channel}")));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews and executes fixed service actions through the native SSH Health sidebar"]
async fn native_ssh_systemd_controls_require_review_and_report_remote_outcomes() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("services-mode", "ok"),
        ("services-trace", ""),
        ("pty-trace", ""),
        ("service-control-mode", "hold"),
        ("service-control-trace", ""),
        ("service-enablement-mode", "retargeted"),
        ("service-enablement-trace", ""),
        ("service-details-mode", "ok"),
        (
            "service-details-output",
            concat!(
                "Id=worker@canonical.service\nNames=worker@canonical.service worker@demo.service\n",
                "Description=Demo worker\nLoadState=loaded\nActiveState=inactive\nSubState=dead\n",
                "UnitFileState=enabled\nFragmentPath=/etc/systemd/system/worker@.service\n",
            ),
        ),
        (
            "services-output",
            "w11term-systemd-services-v1\nloaded\nworker@demo.service loaded failed failed Demo worker\nsshd.service loaded active running SSH server\ninstalled\nworker@demo.service enabled enabled\nend\n",
        ),
        ("journal-output", "fixture service journal\n"),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-systemd-controls-ui.ps1", &ssh, state.path());

    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(shell.lines().count(), 1);
    let trace = fs::read_to_string(root.join("service-control-trace")).unwrap();
    let actions: Vec<_> = trace
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            command
        })
        .collect();
    assert_eq!(
        actions,
        ["restart", "start", "stop"].map(|verb| format!(
            "LC_ALL=C SYSTEMD_COLORS=0 systemctl --system --no-ask-password --no-pager {verb} -- 'worker@demo.service'"
        ))
    );
    let enablement = fs::read_to_string(root.join("service-enablement-trace")).unwrap();
    let reviewed: Vec<_> = enablement
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert_ne!(channel, shell.trim());
            command
        })
        .collect();
    assert_eq!(
        reviewed,
        [
            "'worker@demo.service' 'worker@canonical.service' '/etc/systemd/system/worker@.service' disable",
            "'worker@demo.service' 'worker@canonical.service' '/etc/systemd/system/worker@.service' disable",
            "'worker@canonical.service' 'worker@canonical.service' '/etc/systemd/system/worker@.service' enable",
        ],
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "exercises VS Code working-copy recovery and reviewed SSH upload in the native editor"]
async fn native_sftp_vscode_recovers_working_copy_and_uploads_only_the_reviewed_snapshot() {
    let (Source::Ssh(ssh), remote, channels, server) = fixture_connections(false, 3).await else {
        unreachable!()
    };
    fs::write(remote.path().join("posix-rename-version"), "1").unwrap();
    fs::write(remote.path().join("transfer-trace"), "").unwrap();
    fs::write(remote.path().join("listing-trace"), "").unwrap();
    let parent = remote.path().join("shell directory");
    fs::create_dir_all(&parent).unwrap();
    fs::write(parent.join("notes.txt"), "another saved file\n").unwrap();
    let remote_path = parent.join("deploy [雪].sh");
    let original = "\u{feff}#!/bin/sh\r\nold command\nlast\r\n";
    let current = "\u{feff}#!/bin/sh\r\nold command\nlatest remote ending\r\n";
    let refreshed = "\u{feff}#!/bin/sh\r\nold command\nnewer remote ending\r\n";
    let expected = "\u{feff}#!/bin/sh\r\nold command\nserver ending after deployment\r\n";
    fs::write(&remote_path, original).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(
        state.path().join("remote-file"),
        remote_path.to_str().unwrap(),
    )
    .unwrap();
    fs::write(state.path().join("original-copy"), original).unwrap();
    fs::write(state.path().join("current-copy"), current).unwrap();
    fs::write(state.path().join("refreshed-copy"), refreshed).unwrap();
    drive_mixed_gui("sftp-vscode-ui.ps1", &ssh, state.path());
    assert_eq!(fs::read(&remote_path).unwrap(), expected.as_bytes());
    let copy = fs::read_to_string(state.path().join("recovered-copy")).unwrap();
    assert_eq!(
        fs::read(copy).unwrap(),
        b"#!/bin/sh\nlater unscreened edit\nlast\n"
    );
    let other = fs::read_to_string(state.path().join("code-trace")).unwrap();
    let reviewed = b"\xef\xbb\xbf#!/bin/sh\r\ndifferent newer edit\nlast\r\n";
    assert_eq!(fs::read(other).unwrap(), reviewed);
    assert_eq!(
        fs::read(remote.path().join("recovery destination/restored [雪].sh")).unwrap(),
        reviewed
    );
    assert_eq!(channels.load(Ordering::Relaxed), 6);
    server.abort();
}
