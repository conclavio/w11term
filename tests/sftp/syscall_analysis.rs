use super::*;

#[test]
#[ignore = "links a reviewed syscall change to its original evidence pair on Windows"]
fn native_syscall_analysis_links_only_reviewed_pairs_in_the_original_comparison() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    for (file, pid, fd, extra) in [("working", 21, 4, true), ("failing", 77, 8, false)] {
        let mut body = format!(
            "{pid} 1700000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n\
             {pid} 1700000000.001000 openat(AT_FDCWD, \"/tmp/other\", O_RDONLY) = {}\n\
             {pid} 1700000000.002000 openat(AT_FDCWD, \"/tmp/chart\", O_RDONLY) = {fd}\n\
             {pid} 1700000000.003000 read({fd}</tmp/chart>, \"private-payload\", 15) = 15\n",
            if extra {
                "3"
            } else {
                "-1 ENOENT (No such file or directory)"
            }
        );
        if extra {
            body.push_str("21 1700000000.004000 read(4</tmp/chart>, \"private-extra\", 13) = 13\n");
        }
        fs::write(dir.join(format!("{file}.strace")), body).unwrap();
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approval = dir.join("approved");
    let follow_up = dir.join("approved-follow-up");
    let server = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        assert!(approval.is_file());
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("[change:N:M]")
        );
        let text = messages[1]["content"].as_str().unwrap();
        assert!(text.contains("[change:2:1] Changed count · read"));
        assert!(text.contains("Source 1 line 4"));
        assert!(
            text.contains("Resource R1 · Executable E1 · Working process W1 · Failing process F1"),
            "{text}"
        );
        for hidden in [
            "/tmp/",
            "/bin/",
            "PID 21",
            "PID 77",
            "chart",
            "private-payload",
            "private-extra",
            "other",
            "working.strace",
            "failing.strace",
            "[change:1]",
        ] {
            assert!(!text.contains(hidden), "{text}");
        }
        let reply=json!({"choices":[{"message":{"content":"Look at R1 and R2. See [change:2:1] [change:2:1] [change:2:2] [change:1] [change:2] [change:02:1]"}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        drop(client);
        let (mut client, _) = listener.accept().unwrap();
        assert!(
            follow_up.is_file(),
            "Follow-up reached the provider before approval"
        );
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (_, _, body) = receive(&mut client);
        let next: Value = serde_json::from_slice(&body).unwrap();
        let turns = next["messages"].as_array().unwrap();
        assert_eq!(&turns[..messages.len()], messages);
        let extra = turns[turns.len() - 2]["content"].as_str().unwrap();
        assert!(extra.contains("same working and failing") && extra.contains("[change:1:1]"));
        assert!(
            extra.contains("openat")
                && extra.contains("ENOENT")
                && extra.contains("Source 1 line 2")
        );
        assert!(
            extra.contains("Resource R2 · Executable E1 · Working process W1 · Failing process F1"),
            "{extra}"
        );
        for secret in [
            "/tmp/",
            "/bin/diag",
            "private-",
            "PID 21",
            "PID 77",
            "[change:2:1]",
        ] {
            assert!(!extra.contains(secret), "{extra}");
        }
        assert_eq!(
            turns.last().unwrap()["content"],
            "Does this failure explain the missing read?"
        );
        let reply=json!({"choices":[{"message":{"content":"Check the failure [change:1:1] and the read [change:2:1]"}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    });
    super::super::drive_gui("syscall-analysis-ui.ps1", dir);
    server.join().unwrap();
}

#[test]
#[ignore = "navigates a reviewed timing citation after the syscall order changes"]
fn native_timing_citations_select_only_reviewed_syscalls() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    fs::write(
        dir.join("timing.strace"),
        concat!(
            "501 1740000000.000000 poll([], 0, 3) = 0 <0.003000>\n",
            "501 1740000000.003000 poll([], 0, 3) = 0 <0.003000>\n",
            "501 1740000000.006000 read(3</tmp/private-file>, \"private-buffer\", 14) = 14 <0.005000>\n",
            "502 1740000000.011000 write(1, \"x\", 1) = 1 <0.020000>\n",
        ),
    )
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approval = dir.join("approved");
    let follow_up = dir.join("approved-follow-up");
    let server = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        assert!(
            approval.is_file(),
            "request reached fixture before approval"
        );
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("[syscall:N]")
        );
        let text = messages[1]["content"].as_str().unwrap();
        assert!(text.starts_with("Linux syscall timing summary"));
        assert!(text.contains("One process · Total recorded time · Page 1 of 1"));
        assert!(text.contains("[syscall:2] read · 1 calls · 1 timed"));
        assert!(text.contains("p95 5.000 ms"));
        let assert_private = |excerpt: &str| {
            for hidden in [
                "[syscall:1]",
                "poll",
                "write(",
                "read(",
                "PID 501",
                "PID 502",
                "1740000000",
                "timing.strace",
                "/tmp/",
                "private-",
            ] {
                assert!(!excerpt.contains(hidden), "{excerpt}");
            }
        };
        assert_private(text);
        assert!(!text.contains("write"), "{text}");
        let reply = json!({"choices":[{"message":{"content":
            "See [syscall:2] and [syscall:2]. Other claims [syscall:1] [syscall:99] [syscall:02]."
        }}]})
        .to_string();
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
        drop(client);

        let (mut client, _) = listener.accept().unwrap();
        assert!(follow_up.is_file(), "slow calls sent before approval");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let next: Value = serde_json::from_slice(&body).unwrap();
        let turns = next["messages"].as_array().unwrap();
        assert_eq!(&turns[..messages.len()], messages);
        let sample = turns[turns.len() - 2]["content"].as_str().unwrap();
        for expected in [
            "[syscall:2] read",
            "p95",
            "selected",
            "6000",
            "Reviewed sample",
        ] {
            assert!(sample.contains(expected), "{sample}");
        }
        assert_private(sample);
        assert_eq!(
            turns.last().unwrap()["content"],
            "What does the slow read tell us?"
        );
        let reply = json!({"choices":[{"message":{"content":
            "Slow read reviewed\n\n[syscall:2] [syscall:1]"
        }}]})
        .to_string();
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
    });
    super::super::drive_gui("timing-citations-ui.ps1", dir);
    server.join().unwrap();
}
