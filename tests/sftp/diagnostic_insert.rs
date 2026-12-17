use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "inserts diagnostic install lines only on fresh prompts of the checked SSH shell"]
async fn native_diagnostic_install_lines_require_fresh_ssh_prompts() {
    let (Source::Ssh(ssh), remote, opens, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    let wire = root.join("keyboard-input.bin");
    fs::write(&wire, []).unwrap();
    // Resizing for the diagnostics drawer must not print extra text at the prompt.
    fs::write(root.join("quiet-resize"), []).unwrap();
    fs::write(root.join("missing-diagnostic-tool"), "strace mpstat sar").unwrap();
    let perf = r#"apt-get install linux-tools-common "linux-tools-$(uname -r)""#;
    let encoded = percent_encoding::utf8_percent_encode(perf, percent_encoding::NON_ALPHANUMERIC);
    // Only the explicit Enter sent by the test starts the perf command. Hold
    // completion until its running state is visible, then report a newer run
    // with the exact same input and a different outcome in the same packet.
    fs::write(
        root.join("reviewed-command-result.vt"),
        format!("\r\n\x1b]133;C;cmdline_url={encoded}\x07"),
    )
    .unwrap();
    let completion = format!(
        "fixture-install-failed\r\n\x1b]133;D;100\x07\
         \x1b]133;A\x07retry$ \x1b]133;B\x07{perf}\r\n\
         \x1b]133;C;cmdline_url={encoded}\x07fixture-install-success\r\n\
         \x1b]133;D;0\x07\x1b]133;A\x07done$ \x1b]133;B\x07"
    );
    for (suffix, bytes) in [
        ("", "\x1b[?2004h\x1b]133;A\x07tools$ \x1b]133;B\x07"),
        (
            "-start",
            concat!(
                " --simulate\r\n\x1b]133;C;cmdline_url=",
                "apt-get%20install%20strace%20sysstat%20--simulate\x07",
                "edited result\r\n\x1b]133;D;0\x07\x1b[?2004l\x1b]133;A\x07cpu$ \x1b]133;B\x07"
            ),
        ),
        ("-finish", completion.as_str()),
    ] {
        fs::write(root.join(format!("hold-shell-output{suffix}")), []).unwrap();
        fs::write(root.join(format!("deferred-output{suffix}.vt")), bytes).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-diagnostic-insert-ui.ps1", &ssh, state.path());

    assert_eq!(
        fs::read(wire).unwrap(),
        format!("\x1b[200~apt-get install strace sysstat\x1b[201~{perf}\r").as_bytes()
    );
    // Only the interactive shell, diagnostic tool check and CPU review.
    assert_eq!(opens.load(Ordering::Relaxed), 3);
    assert!(!root.join("profile-captured").exists());
    server.abort();
}
