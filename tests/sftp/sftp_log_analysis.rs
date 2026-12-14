use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews, cites and follows up on an SFTP log after the remote file is replaced"]
async fn native_sftp_log_analysis_uses_one_capture() {
    let (Source::Ssh(ssh), remote, _, ssh_server) = super::super::fixture_server(false).await
    else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    let folder = remote.path().join("shell directory");
    fs::create_dir_all(&folder).unwrap();
    let mut log = String::new();
    for n in 1..=120 {
        if n == 11 {
            log.push_str(&"x".repeat(3500));
            log.push_str("late failure\n");
        } else {
            log.push_str(&format!("original record {n}\n"));
        }
    }
    fs::write(folder.join("private-source.log"), log).unwrap();
    fs::write(remote.path().join("transfer-trace"), []).unwrap();
    fs::write(dir.join("fixture-root"), remote.path().to_str().unwrap()).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approvals = dir.to_owned();
    let model = std::thread::spawn(move || {
        for (index, answer) in ["Look at [log:10].", "See [log:93] and [log:11]."]
            .into_iter()
            .enumerate()
        {
            let (mut client, _) = listener.accept().unwrap();
            assert!(approvals.join(format!("approved-{index}")).is_file());
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            for private in [
                "private-source",
                "shell directory",
                "127.0.0.1",
                "rotated",
                "original record 15",
            ] {
                assert!(!request["messages"].to_string().contains(private));
            }
            let excerpt = messages[1]["content"].as_str().unwrap();
            assert!(excerpt.contains("SFTP log snapshot\nSelected log line 11"));
            assert!(excerpt.contains("10: original record 10\n11: …"));
            assert!(excerpt.contains("late failure\n12: original record 12"));
            assert!(!excerpt.contains("original record 93"));
            if index == 1 {
                let attachment = messages[messages.len() - 2]["content"].as_str().unwrap();
                assert!(attachment.contains("same log capture"));
                assert!(attachment.contains("93: original record 93"));
                assert_eq!(messages.last().unwrap()["content"], "What about this line?");
            }
            let reply = json!({"model":"fixture/model","choices":[{"message":{"content":answer}}]})
                .to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
        }
    });
    drive_mixed_gui("sftp-log-analysis-ui.ps1", &ssh, dir);
    model.join().unwrap();
    ssh_server.abort();
}
