use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "track a running command in an analysis follow-up over loopback SSH and HTTP"]
async fn native_tracked_follow_up_attaches_only_the_running_capture() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let root = remote.path();
    fs::write(
        root.join("copy-history.vt"),
        concat!(
            "\x1b]133;C;cmdline_url=baseline\x07baseline detail\x1b]133;D;0\x07\r\n",
            "\x1b]133;C;cmdline_url=retry%20--private-argument\x07tracked start\r\n",
        ),
    )
    .unwrap();
    fs::write(root.join("quiet-resize"), []).unwrap();
    fs::write(root.join("hold-shell-output"), []).unwrap();
    // One batch makes the tracked command immediately cease to be the latest.
    fs::write(
        root.join("deferred-output.vt"),
        concat!(
            "tracked end \x1b[8mhidden-secret\x1b[28m\x1b]133;D;17\x07\r\n",
            "\x1b]133;C;cmdline_url=later\x07newer success\x1b]133;D;0\x07\r\n",
        ),
    )
    .unwrap();
    let input = root.join("keyboard-input.bin");
    fs::write(&input, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("peer"), root.to_str().unwrap()).unwrap();
    fs::write(
        dir.join("profiles.json"),
        json!({"profiles":{"palette-ssh":ssh}}).to_string(),
    )
    .unwrap();
    drive_approved_reviews(
        dir,
        "track-command-analysis-ui.ps1",
        ["Baseline received", "Tracked result received"],
        |index, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), if index == 0 { 3 } else { 6 });
            let baseline = messages[1]["content"].as_str().unwrap();
            assert!(baseline.contains("baseline detail"));
            let body = request.to_string();
            for hidden in ["private-argument", "hidden-secret", "newer success"] {
                assert!(!body.contains(hidden), "{hidden}");
            }
            if index == 0 {
                assert!(!body.contains("tracked start"));
            } else {
                assert_eq!(messages[3]["content"], "Baseline received");
                let attached = messages[4]["content"].as_str().unwrap();
                assert!(attached.contains("tracked start") && attached.contains("tracked end"));
                assert!(attached.contains("exit 17") && !attached.contains("baseline detail"));
                assert_eq!(messages[5]["content"], "Why did the retry fail?");
            }
        },
    );
    assert!(fs::read(input).unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "attach filtered scrollback to an existing conversation and inspect both loopback requests"]
async fn native_scrollback_matches_revoke_previous_review_and_keep_the_question() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let root = remote.path();
    fs::write(
        root.join("copy-history.vt"),
        concat!(
            "start sample\r\n",
            "WARN first WARN\r\n",
            "not-for-the-model\r\n",
            "warn second \x1b[8msecret\x1b[28m end\r\n",
            "private-note\r\nfind-ready\r\n",
        ),
    )
    .unwrap();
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
        "find-follow-up-ui.ps1",
        [
            "First line reviewed",
            "More lines reviewed",
            "Nearby lines reviewed",
        ],
        |index, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3 + 3 * index);
            assert_eq!(messages[1]["content"], "start sample");
            assert_eq!(messages[2]["content"], "What happened?");
            for hidden in [
                "not-for-the-model",
                "secret",
                "private-note",
                "find-ready",
                "second",
            ] {
                assert!(
                    !messages[1..].iter().any(|m| m.to_string().contains(hidden)),
                    "{hidden}"
                );
            }
            if index == 0 {
                assert!(!request.to_string().contains("WARN"));
            } else {
                assert_eq!(messages[3]["content"], "First line reviewed");
                let extra = messages[4]["content"].as_str().unwrap();
                assert!(
                    extra.contains("Only matching lines")
                        && extra.ends_with("WARN first WARN\nwarn [redacted]")
                );
                assert_eq!(messages[5]["content"], "What changed?");
            }
            if index == 2 {
                assert_eq!(messages[6]["content"], "More lines reviewed");
                let extra = messages[7]["content"].as_str().unwrap();
                assert!(
                    extra.contains("two lines before and after")
                        && extra.contains("omitted output")
                );
                assert!(!extra.contains("Only matching lines"));
                assert!(extra.ends_with("start sample\nWARN [edited]"));
                assert_eq!(messages[8]["content"], "What changed?");
            }
        },
    );
    assert!(fs::read(input).unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "resizes both sides of an OSC 133 comparison before reviewing only the redacted changes"]
async fn native_command_comparison_rebuilds_only_untouched_changes() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let root = remote.path();
    let mut history = String::new();
    for (command, metric, code) in [("baseline", "before", 0), ("retry", "after", 17)] {
        history.push_str(&format!(
            "\x1b]133;C;cmdline_url={command}%20--private\x072026-12-14T00:02:{code:02}Z shared data\r\n"
        ));
        for row in 1..=100 {
            history.push_str(&format!("{metric}-{row} {}\r\n", "z".repeat(82)));
        }
        history.push_str(&format!("{metric}-end\x1b]133;D;{code}\x07\r\n"));
    }
    history.push_str("comparison-ready\r\n");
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
    let directory = dir.to_path_buf();
    drive_approved_reviews(
        dir,
        "command-comparison-budget-ui.ps1",
        ["Final comparison [reference:102] [selected:102] [selected:1]"],
        move |_, request| {
            let messages = request["messages"].as_array().unwrap();
            let text = messages[1]["content"].as_str().unwrap();
            assert!(text.len() > 16 * 1024);
            let changes = reviewed_command_changes(&directory, text);
            assert!(changes.starts_with("Leading timestamps ignored for comparison."));
            assert!(text.contains("Reference line 102 · before-end"));
            assert!(text.contains("Selected line 102 · [redacted]"));
            assert_eq!(messages[2]["content"], "What changed?");
            for hidden in [
                "--private",
                "palette-ssh",
                "shared data",
                "after-end",
                "comparison-ready",
                "changes omitted",
            ] {
                assert!(!request.to_string().contains(hidden), "{hidden}");
            }
        },
    );
    assert!(fs::read(input).unwrap().is_empty());
    server.abort();
}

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
            let payload = request.to_string();
            for (index, secret) in [
                "private-",
                "hidden-secret",
                "newest success",
                "ssh-live-tail",
                "viewport edit",
                "latest edit",
            ]
            .into_iter()
            .enumerate()
            {
                assert!(
                    !payload.contains(secret),
                    "Request failed privacy check {index}"
                );
            }
        },
    );
    assert!(fs::read(input).unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "resizes a command preview while a newer command finishes on the same SSH pane"]
async fn native_command_budget_stays_on_the_reviewed_capture() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let root = remote.path();
    let mut history = String::from(concat!(
        "\x1b[H\x1b[2J\x1b[3J",
        "\x1b]133;C;cmdline_url=first-check%20--private-argument\x07",
        "capture-start\r\n",
    ));
    // The middle sample falls in the gap at 16 KiB. Both ends remain visible.
    for n in 1..=360 {
        history.push_str(&format!(
            "interval={n:03} cpu=2.00% memory=6528MiB io_wait=0.01%\r\n"
        ));
    }
    history.push_str("capture-end private-row\x1b]133;D;23\x07\r\nfirst-ready\r\n");
    fs::write(root.join("copy-history.vt"), history).unwrap();
    fs::write(root.join("quiet-resize"), []).unwrap();
    fs::write(root.join("hold-shell-output"), []).unwrap();
    fs::write(
        root.join("deferred-output.vt"),
        "\x1b]133;C;cmdline_url=next-check\x07newer success\x1b]133;D;0\x07\r\nlater-ready\r\n",
    )
    .unwrap();
    let input = root.join("keyboard-input.bin");
    fs::write(&input, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("peer"), root.to_str().unwrap()).unwrap();
    fs::write(
        dir.join("profiles.json"),
        json!({"profiles":{"palette-ssh":ssh}}).to_string(),
    )
    .unwrap();
    drive_approved_reviews(
        dir,
        "command-analysis-budget-ui.ps1",
        ["Reviewed original capture"],
        |_, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3);
            let evidence = messages[1]["content"].as_str().unwrap();
            assert!(evidence.contains("exit 23"));
            assert!(evidence.contains("1: capture-start"));
            assert!(evidence.contains("181: interval=180"));
            assert!(evidence.contains("362: capture-end [redacted]"));
            assert_eq!(messages[2]["content"], "Which interval failed?");
            for hidden in [
                "private-",
                "first-check",
                "next-check",
                "newer success",
                "first-ready",
                "later-ready",
                "output omitted",
            ] {
                assert!(!request.to_string().contains(hidden), "{hidden}");
            }
        },
    );
    assert!(fs::read(input).unwrap().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "collects two completed shell commands for one reviewed question over loopback SSH"]
async fn native_collect_shell_history_for_a_first_question() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let root = remote.path();
    fs::write(
        root.join("copy-history.vt"),
        concat!(
            "\x1b[H\x1b[2J\x1b[3J\x1b]7;file:///srv/private-folder\x07",
            "\x1b]133;C;cmdline_url=check-before%20--private-alpha\x07",
            "baseline reading 412\x1b]133;D;7\x07\r\n",
            "\x1b]133;C;cmdline_url=check-after%20--private-beta\x07",
            "retry reading 208\x1b]133;D;0\x07\r\n",
            "shell-history-ready\r\n",
        ),
    )
    .unwrap();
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
        "collect-shell-history-ui.ps1",
        ["Readings compared"],
        |_, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 4);
            assert_eq!(messages[1]["content"], "Reviewed pane excerpt");
            assert_eq!(messages[2]["role"], "user");
            let evidence = messages[2]["content"].as_str().unwrap();
            assert!(evidence.contains("interactive shell history"));
            let (before, after) = evidence
                .split_once("baseline reading [masked] checked")
                .unwrap();
            assert!(before.contains("exit 7"));
            assert!(after.contains("exit 0") && after.contains("retry reading 208"));
            assert_eq!(messages[3]["content"], "What changed on retry?");
            let payload = request.to_string();
            for omitted in [
                "check-before",
                "check-after",
                "Confidential preflight sample",
                "private-",
                "reading 412",
                "shell-history-ready",
            ] {
                assert!(!payload.contains(omitted), "{omitted}");
            }
        },
    );
    assert!(fs::read(input).unwrap().is_empty());
    server.abort();
}
