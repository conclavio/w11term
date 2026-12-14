use super::*;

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
            "Second entry received\n\n[log:1015] [log:1045] [log:1030] [log:1045] [log:9999]",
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
            assert!(text.contains("1014: record 1014\n1015: [redacted] 1015\n1016: record 1016"));
            for hidden in [
                "private-",
                "example:2222",
                "record 1011",
                "record 1019",
                "record 1048",
            ] {
                assert!(!request["messages"].to_string().contains(hidden));
            }
            assert_eq!(
                messages[2],
                json!({"role":"user","content":"What happened here?"})
            );
            assert!(!text.contains("record 1044"));
            if index == 1 {
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":"Log review received"})
                );
                let extra = messages[4]["content"].as_str().unwrap();
                assert!(extra.contains("same log capture"));
                assert!(extra.contains("Selected log line 1044"));
                assert!(extra.contains("1044: record 1044\n1045: record 1045"));
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"Are these related?"})
                );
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
    let (Source::Ssh(ssh), remote, _, server) = super::super::fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    for (name, value) in [
        ("system-journal-mode", "ok"),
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
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    let state = tempfile::tempdir().unwrap();
    drive_mixed_gui("live-log-analysis-ui.ps1", &ssh, state.path());
    let pty = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(pty.lines().count(), 1);
    let journal = fs::read_to_string(root.join("system-journal-trace")).unwrap();
    assert_eq!(journal.lines().count(), 1, "{journal}");
    super::super::assert_follow_channels(root, pty.trim(), 0);
    server.abort();
}
