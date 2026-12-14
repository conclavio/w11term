use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "returns from a matching SSH journal to an existing interval conversation"]
async fn native_health_history_journal_analysis_round_trip() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 2).await else {
        unreachable!()
    };
    let root = remote.path();
    let scope = "--since=@1767225900 --until=@1767226199.999999 --system --boot=9bad41f738254cc5b7e928eba53a1615";
    for (name, content) in [
        ("log-history-mode", "journal-windows"),
        ("system-journal-mode", "ok"),
        ("log-history-journal-windows", scope),
        (
            "log-history-journal-window-0",
            "2026-01-01T00:07:30.050Z first event\nprivate-marker nearby event\nworker stalled\n2026-01-01T00:07:31.650Z worker recovered\n",
        ),
        ("log-history-trace", ""),
        ("pty-trace", ""),
    ] {
        fs::write(root.join(name), content).unwrap();
    }

    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    let timestamp = "2026-01-01T00:07:30.400Z";
    let buckets: Vec<_> = (0..24)
        .map(|i| {
            json!({
                "seconds_before_latest_interval": (23 - i) * 5,
                "last_sampled_at": (i == 23).then_some(timestamp),
                "peaks": (i == 23).then(|| json!({
                    "cpu": {"total_percent": 84, "logical_cpus": []},
                    "memory": {"ram_used_percent": 25},
                    "pressure": {"window_seconds": 10},
                    "network": {"interfaces": []},
                    "block_io": {"devices": []}
                }))
            })
        })
        .collect();
    let history = json!({
        "kind": "w11term-ssh-health-history", "schema_version": 1,
        "endpoint": {"host": ssh.host, "user": ssh.user, "port": ssh.port},
        "boot_id": "9bad41f7-3825-4cc5-b7e9-28eba53a1615",
        "sampled_at": timestamp, "stale": false, "bucket_seconds": 5, "buckets": buckets,
    });
    fs::write(
        dir.join("history.json"),
        serde_json::to_vec(&history).unwrap(),
    )
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approvals = dir.to_owned();
    let service = std::thread::spawn(move || {
        for (turn, (file, answer)) in [
            ("approved", "Check the journal for [interval:0]"),
            (
                "approved-log",
                "Compare [log:1:4] with [interval:0]. Again [log:1:4]. Ignore [log:1:1] [log:2:3] [log:3].",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let (mut client, _) = listener.accept().unwrap();
            assert!(approvals.join(file).is_file());
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3 + 3 * turn);
            let evidence = messages[1]["content"].as_str().unwrap();
            assert!(evidence.contains("Total CPU · 84%") && evidence.contains("[interval:0]"));
            assert!(!evidence.contains("worker stalled"));
            assert!(!request["messages"].to_string().contains("private-marker"));
            if turn == 1 {
                let log = messages[4]["content"].as_str().unwrap();
                assert!(log.contains("[log:K:N]"));
                assert!(
                    log.contains("Health log 1 · System journal")
                        && log.contains("3: worker stalled"),
                    "{log}"
                );
                assert!(log.contains("2: [redacted] nearby event"));
                assert!(log.contains("last observation in Latest interval [interval:0]"));
                assert!(log.contains("4: [+1.25s] worker recovered"));
                assert!(!log.contains("2026-01-01") && !log.contains("2025-12-31"));
                assert!(!log.contains("first event") && !log.contains("127.0.0.1"));
                assert_eq!(messages[5]["content"], "What caused this spike?");
            }
            let reply = json!({"choices":[{"message":{"content":answer}}]}).to_string();
            write!(client, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        }
    });
    drive_mixed_gui("health-interval-log-analysis-ui.ps1", &ssh, dir);
    service.join().unwrap();
    let shell = fs::read_to_string(root.join("pty-trace")).unwrap();
    let trace = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let commands: Vec<_> = trace.lines().collect();
    assert_eq!(shell.lines().count(), 2);
    assert_eq!(commands.len(), 4);
    for row in commands {
        let (channel, command) = row.split_once(' ').unwrap();
        assert!(!shell.lines().any(|pty| pty == channel));
        assert!(command.ends_with(scope));
    }
    server.abort();
}
