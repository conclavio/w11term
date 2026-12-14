use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "isolates the viewport, older command and latest output using a loopback SSH pane and model"]
async fn native_scrollback_command_analysis_uses_only_the_chosen_capture() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let root = remote.path();
    let mut history = String::from(concat!(
        "\x1b[H\x1b[2J\x1b[3J",
        "private-outside-command\r\n",
        "\x1b]133;C;cmdline_url=build%20--private-argument\x07",
        "older failure \x1b[8mhidden-secret\x1b[28m end\r\n",
    ));
    for i in 0..70 {
        history.push_str(&format!("log row {i}\r\n"));
    }
    history.push_str(concat!(
        "older offscreen detail\x1b]133;D;23\x07\r\n",
        "\x1b]133;C;cmdline_url=retry%20--private-argument\x07",
        "retry detail \x1b[8mhidden-secret\x1b[28m end\r\n",
    ));
    for i in 0..70 {
        history.push_str(&format!("retry row {i}\r\n"));
    }
    history.push_str(concat!(
        "retry end\x1b]133;D;7\x07\r\n",
        "\x1b]133;C;cmdline_url=test%20--last\x07",
        "newest success\x1b]133;D;0\x07\r\n",
        "ssh-live-tail\r\n",
    ));
    fs::write(root.join("copy-history.vt"), history).unwrap();
    let input = root.join("keyboard-input.bin");
    fs::write(&input, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(
        dir.join("profiles.json"),
        json!({"profiles":{"palette-ssh":ssh}}).to_string(),
    )
    .unwrap();
    drive_approved_reviews(
        dir,
        "command-in-view-analysis-ui.ps1",
        ["Earlier command received", "Retry received"],
        |index, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), if index == 0 { 3 } else { 6 });
            if index == 0 {
                assert!(!request.to_string().contains("retry detail"));
            } else {
                assert_eq!(messages[3]["content"], "Earlier command received");
                let attached = messages[4]["content"].as_str().unwrap();
                assert!(attached.contains("retry detail") && attached.contains("retry end"));
                assert!(attached.contains("exit 7"));
                assert!(!attached.contains("older failure"));
                assert_eq!(messages[5]["content"], "What happened on the retry?");
            }
            let evidence = messages[1]["content"].as_str().unwrap();
            assert!(evidence.contains("exit 23") && evidence.contains("older offscreen detail"));
            assert!(evidence.contains("earlier [edited]"));
            assert_eq!(messages[2]["content"], "Which step failed?");
            for secret in [
                "private-",
                "hidden-secret",
                "newest success",
                "ssh-live-tail",
                "viewport edit",
                "latest edit",
            ] {
                assert!(!request.to_string().contains(secret), "{secret}");
            }
        },
    );
    assert!(fs::read(input).unwrap().is_empty());
    server.abort();
}
