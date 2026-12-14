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
