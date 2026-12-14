use super::*;

#[test]
#[ignore = "reviews selected paired watch readings using an offline local provider"]
fn native_watch_readings_stay_bound_to_the_reviewed_hosts_and_alignment() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    write_watch_review_archive(&dir.join("private rollout comparison.json"));
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.to_path_buf();
    let server = std::thread::spawn(move || {
        let mut previous = Vec::new();
        for (i, reply) in [
            "Open [host:1]",
            "First point [watch-point:1]",
            "Compare [watch-point:2] and [watch-point:1] [watch-point:2] [watch-point:3]",
        ]
        .iter()
        .enumerate()
        {
            let (mut client, _) = listener.accept().unwrap();
            assert!(root.join(format!("approved-{i}")).is_file());
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let turns = request["messages"].as_array().unwrap();
            assert_eq!(turns[..previous.len()], previous);
            let sent = request["messages"].to_string();
            for omitted in [
                "private-",
                "Private",
                "2026-07-10",
                "8.500",
                "ops@",
                "2201",
                "2202",
                "cobalt",
                "bronze",
                "amber",
            ] {
                assert!(!sent.contains(omitted), "{omitted}");
            }
            assert!(turns[1]["content"].as_str().unwrap().contains("[redacted]"));
            let evidence = turns[turns.len() - 2]["content"].as_str().unwrap();
            if i == 1 {
                assert!(
                    evidence.contains("[watch-point:1] Watch host 1 · 1 min load · Round 2"),
                    "{evidence}"
                );
                assert!(
                    evidence.contains("Before round 2 · +0.000")
                        && evidence.contains("After · [withheld after edits]")
                );
                assert_eq!(turns.last().unwrap()["content"], "Is this run comparable?");
            }
            if i == 2 {
                assert!(
                    evidence.contains("[watch-point:2] Watch host 2 · 1 min load · Elapsed +5 s"),
                    "{evidence}"
                );
                assert!(
                    evidence.contains("Before · No round at this position")
                        && evidence.contains("After round 2 · +0.125")
                );
            }
            assert!(request.get("tools").is_none());
            previous = turns.clone();
            let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    super::super::drive_gui("watch-analysis-ui.ps1", dir);
    server.join().unwrap();
}
