use super::*;

#[test]
#[ignore = "attaches a detached log entry to a reviewed conversation with a loopback provider"]
fn native_detached_log_entry_follow_up() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    let second = format!("completed {} retained tail", "x".repeat(2500));
    fs::write(
        dir.join("private-reader.txt"),
        format!(
            "w11term SSH log snapshot\nSSH private-user@example:2222\nSystem journal\n\
             Retained live output\nOriginal log timestamps\n1000 earlier live lines dropped\n\n\
             private-neighbor before\nstarted private-id\n{second}\nprivate-neighbor after\n"
        ),
    )
    .unwrap();
    drive_approved_reviews(
        dir,
        "detached-log-follow-up-ui.ps1",
        [
            "First entry received",
            "Follow-up received\n\n[log:1003] [log:1002] [log:1004] [log:1003] [log:9999]",
        ],
        move |index, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), if index == 0 { 3 } else { 6 });
            let first = messages[1]["content"].as_str().unwrap();
            assert!(first.contains("Detached log snapshot\nSelected log line 1002"));
            assert!(first.ends_with("Page excerpt, line 1002.\n\n1002: started [redacted]"));
            assert_eq!(messages[2]["content"], "What started?");
            let wire = request.to_string();
            for hidden in ["private-", "example:2222", "System journal"] {
                assert!(!wire.contains(hidden));
            }
            if index == 0 {
                assert!(!first.contains("retained tail"));
            } else {
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":"First entry received"})
                );
                let follow_up = messages[4]["content"].as_str().unwrap();
                assert!(follow_up.contains("same log capture"));
                assert!(follow_up.contains("Detached log snapshot\nSelected log line 1003"));
                assert!(
                    follow_up.ends_with(&format!("Page excerpt, line 1003.\n\n1003: {second}"))
                );
                assert!(!follow_up.contains("1002:"));
                assert_eq!(messages[5]["content"], "Did it finish?");
            }
        },
    );
}

#[test]
#[ignore = "reviews a saved SSH Health log entry against a loopback provider"]
fn native_health_log_analysis() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let mut log = String::from(
        "w11term SSH log snapshot\nSSH private-user@example:2222\nSystem journal\nRetained live output\nOriginal log timestamps\n1000 earlier live lines dropped\n\n",
    );
    for n in 1001..=1060 {
        let row = if n == 1015 { "private-event" } else { "record" };
        log.push_str(&format!("{row} {n}\n"));
    }
    fs::write(dir.join("private-log.txt"), log).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approvals = dir.to_owned();
    let server = std::thread::spawn(move || {
        for (index, answer) in [
            "Log review received",
            "Second entry received\n\n[log:1015] [log:1045] [log:1030] [log:1045] [log:9999] [log:1016] [log:1046]",
            "Adjacent event received",
        ]
        .into_iter()
        .enumerate()
        {
            let (mut client, _) = listener.accept().unwrap();
            assert!(
                approvals.join(format!("approved-{index}")).is_file(),
                "Sent before review"
            );
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3 + 3 * index);
            assert!(
                messages[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("untrusted quoted evidence")
            );
            let text = messages[1]["content"].as_str().unwrap();
            assert!(messages[0]["content"].as_str().unwrap().contains("[log:N]"));
            assert!(text.contains("Saved SSH Health log\nSelected log line 1015"));
            assert!(text.contains("Page excerpt, line 1015."));
            assert!(text.contains("1015: [redacted] 1015"));
            assert!(!text.contains("record "));
            for hidden in [
                "private-",
                "example:2222",
                "record 1011",
                "record 1019",
                "record 1042",
                "record 1046",
                "record 1048",
            ] {
                assert!(!request["messages"].to_string().contains(hidden));
            }
            assert_eq!(
                messages[2],
                json!({"role":"user","content":"What happened here?"})
            );
            assert!(!text.contains("record 1044"));
            if index >= 1 {
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":"Log review received"})
                );
                let extra = messages[4]["content"].as_str().unwrap();
                assert!(extra.contains("same log capture"));
                assert!(extra.contains("Selected log line 1044"));
                assert!(extra.contains("Page excerpt, lines 1043–1045."));
                assert!(extra.contains("1043: record 1043\n1044: record 1044\n1045: record 1045"));
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"Are these related?"})
                );
            }
            if index == 2 {
                let extra = messages[7]["content"].as_str().unwrap();
                assert!(extra.contains("marked [withheld here]"));
                assert!(extra.contains("1015: [withheld here]\n1016: record 1016\n1017: record 1017"));
                assert_eq!(messages[8]["content"], "What happened next?");
            }
            let reply = json!({"model":"fixture/model","choices":[{"message":{"content":answer}}]})
                .to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        }
    });
    super::super::drive_gui("log-analysis-ui.ps1", dir);
    server.join().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps the live SSH journal available for local navigation during review"]
async fn native_health_log_analysis_keeps_the_journal() {
    review_live_journal(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews a live SSH journal with a separate edited Health reading before the first send"]
async fn native_health_log_analysis_collects_health_before_first_send() {
    review_live_journal(true).await;
}

async fn review_live_journal(collect_health: bool) {
    let (Source::Ssh(ssh), remote, _, server) = super::super::fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("system-journal-mode", "ok"),
        ("health-trace", ""),
        ("health-mode", "sample"),
        (
            "health-sample",
            concat!(
                "w11term-health-v1\nboot-id\t0b95c6a7-b869-42c8-9a3c-061d23ac6001\n",
                "uptime\t100.5\nload\t7.25\t2.50\t0.75\n",
                "cpu\tcpu\t100\t0\t0\t400\ncpu\tcpu0\t100\t0\t0\t400\n",
                "memory\tMemTotal\t8192\nmemory\tMemFree\t2048\nmemory\tMemAvailable\t4096\n",
                "mount\t17\t/private-path\text4\t8:1\nend\n"
            ),
        ),
        ("system-journal-trace", ""),
        (
            "system-journal-output",
            "first event\nsecond event\nthird event\n",
        ),
        ("services-mode", "ok"),
        (
            "services-output",
            "w11term-systemd-services-v1\nloaded\ninstalled\nend\n",
        ),
        ("services-trace", ""),
        ("pty-trace", ""),
        ("live-log-trace", ""),
        ("keyboard-input.bin", ""),
        ("quiet-resize", ""),
        (
            "copy-history.vt",
            "\x1b[?2004h\x1b]133;A\x07journal$ \x1b]133;B\x07",
        ),
        (
            "reviewed-command-result.vt",
            concat!(
                "\r\n\x1b]133;C;cmdline_url=uptime\x07fixture uptime report\r\n",
                "\x1b]133;D;0\x07\x1b]133;A\x07after-review$ \x1b]133;B\x07"
            ),
        ),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("peer"), root.to_str().unwrap()).unwrap();
    if collect_health {
        fs::write(state.path().join("collect-health"), "").unwrap();
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        state.path().join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approvals = state.path().to_owned();
    let model = std::thread::spawn(move || {
        let first = if collect_health {
            "Health received"
        } else {
            "~~~bash\nuptime\n~~~"
        };
        for (index, answer) in [first, "Follow-up received"].into_iter().enumerate() {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            assert!(approvals.join(format!("approved-{index}")).is_file());
            let (_, _, body) = receive(&mut client);
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            let text = messages[1]["content"].as_str().unwrap();
            assert!(text.contains("System journal\nSelected log line 2"));
            assert!(!text.contains("127.0.0.1") && !text.contains("journal$"));
            if collect_health {
                assert_eq!(messages[2]["role"], "user");
                let health = messages[2]["content"].as_str().unwrap();
                assert!(health.contains("untrusted") && health.contains("SSH Health snapshot"));
                assert!(health.contains("[masked load]") && health.contains("RAM available"));
                assert!(!health.contains("7.25") && !health.contains("/private-path"));
                assert_eq!(messages[3]["content"], "Is pressure related to this entry?");
                if index == 1 {
                    assert_eq!(messages[4]["content"], first);
                    assert_eq!(messages[5]["content"], "Does that explain it?");
                }
                assert_eq!(messages.len(), 4 + index * 2);
            } else if index == 1 {
                let extra = messages[3]["content"].as_str().unwrap();
                assert!(extra.starts_with("Additional quoted terminal evidence"));
                assert!(extra.contains("fixture uptime report") && extra.contains("exit 0"));
                assert!(!extra.contains("after-review$"));
                assert_eq!(messages[4]["content"], "Does that explain it?");
            }
            let reply = json!({"model":"fixture/model","choices":[{"message":{"content":answer}}]})
                .to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
        }
    });
    drive_mixed_gui("live-log-analysis-ui.ps1", &ssh, state.path());
    model.join().unwrap();
    let input = fs::read(root.join("keyboard-input.bin")).unwrap();
    if collect_health {
        assert!(input.is_empty());
    } else {
        assert_eq!(input, b"\x1b[200~uptime\x1b[201~\r");
    }
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 1);
    let journal = fs::read_to_string(root.join("system-journal-trace")).unwrap();
    assert_eq!(journal.lines().count(), 1, "{journal}");
    super::super::assert_follow_channels(root, pty.trim(), 0);
    server.abort();
}
