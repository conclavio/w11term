use super::*;

#[test]
#[ignore = "attaches a second SSH log change from the same native comparison"]
fn native_log_change_analysis_uses_the_reviewed_order_and_only_committed_messages() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let header = "w11term SSH log snapshot\nSSH user@private-host:22\nSystemd journal for private-unit.service\nRecent entries\nOriginal log timestamps\n\n";
    for (file, rows) in [
        (
            "before",
            "first private-A\nfirst private-A\nsecond private-B\n",
        ),
        (
            "after",
            "first private-A\nsecond private-B\nsecond private-B\n",
        ),
    ] {
        fs::write(dir.join(format!("{file}.txt")), format!("{header}{rows}")).unwrap();
    }

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.to_path_buf();
    let server = std::thread::spawn(move || {
        let mut previous = Vec::new();
        for (approval, reply) in [
            ("approved", "Check the other message [before:2]"),
            (
                "approved-follow-up",
                "Compare [before:3] [after:2] [after:3] [before:2]",
            ),
        ] {
            let (mut client, _) = listener.accept().unwrap();
            assert!(root.join(approval).is_file());
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let turns = request["messages"].as_array().unwrap();
            assert!(!request["messages"].to_string().contains("private-"));
            if previous.is_empty() {
                let text = turns[1]["content"].as_str().unwrap();
                assert!(text.contains("first [redacted]") && !text.contains("second"));
                previous = turns.clone();
            } else {
                assert_eq!(turns[..previous.len()], previous);
                let extra = turns[turns.len() - 2]["content"].as_str().unwrap();
                assert!(
                    extra.contains("second [redacted]") && !extra.contains("first [redacted]"),
                    "{extra}"
                );
                assert!(extra.contains("Before 1 · After 2 · First lines Before 3, After 2"));
                assert!(
                    extra.contains("[before:3]")
                        && extra.contains("[after:3]")
                        && !extra.contains("[after:2]")
                );
                assert_eq!(
                    turns.last().unwrap()["content"],
                    "How did the frequency change?"
                );
            }
            let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    super::super::drive_gui("log-change-analysis-ui.ps1", dir);
    server.join().unwrap();
}

#[test]
#[ignore = "checks reviewed citations against a filtered offline timeline"]
fn native_timeline_citations_reveal_only_approved_events() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let header = "w11term SSH log snapshot\nSSH user@private-host:22\nSystem journal\nRecent entries\nOriginal log timestamps\n\n";
    let mut first = header.to_owned();
    let mut second = header.to_owned();
    for i in 0..13 {
        let text = match i {
            1 => "private-value",
            11 => "before-delay",
            12 => "outside-page",
            _ => "sample",
        };
        let file = if i % 2 == 0 { &mut first } else { &mut second };
        // Put the largest gap across the GUI's page and file boundaries.
        let stamp = if i == 11 {
            "10.500".to_owned()
        } else {
            format!("{i:02}")
        };
        file.push_str(&format!("2026-11-01T10:30:{stamp}Z signal {text}\n"));
    }
    fs::write(dir.join("private-first.txt"), first).unwrap();
    fs::write(dir.join("private-second.txt"), second).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.to_owned();
    let server = std::thread::spawn(move || {
        for (i, reply) in [
            "Check [event:1], [event:2], [event:2], [event:13] and [event:99].",
            "Compare [event:2] and [event:13].",
            "Pair only [event:2] [event:13] [event:12].",
        ]
        .into_iter()
        .enumerate()
        {
            let (mut client, _) = listener.accept().unwrap();
            let approval = ["approved", "approved-follow-up", "approved-pair"][i];
            assert!(root.join(approval).is_file());
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert!(!request.to_string().contains("private-"));
            let turns = request["messages"].as_array().unwrap();
            assert!(turns[0]["content"].as_str().unwrap().contains("clock skew"));
            let text = turns[1]["content"].as_str().unwrap();
            assert!(text.contains("[event:2]") && text.contains("[redacted]"));
            assert!(!text.contains("outside-page") && !text.contains("[event:1]"));
            if i == 2 {
                assert!(text.contains("[event:13] Source 1") && text.contains("-11000 ms"));
                assert!(text.contains("later-reviewed") && !text.contains("[event:12]"));
                assert_eq!(text.lines().filter(|s| s.starts_with("[event:")).count(), 2);
                assert!(!request.to_string().contains("keep this draft"));
                assert!(!request.to_string().contains("before-delay"));
            } else {
                assert!(!text.contains("[event:13]"));
            }
            if i == 1 {
                let extra = turns[turns.len() - 2]["content"].as_str().unwrap();
                assert!(extra.contains("[event:13] Source 1") && extra.contains("+12000 ms"));
                assert!(extra.contains("reviewed-only") && !extra.contains("[event:2]"));
                assert!(!request.to_string().contains("outside-page"));
                assert_eq!(turns.last().unwrap()["content"], "keep this draft");
            }
            let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    super::super::drive_gui("log-timeline-analysis-ui.ps1", dir);
    server.join().unwrap();
}
