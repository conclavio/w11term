use super::*;

#[test]
#[ignore = "reviews a frozen flame graph path with an isolated model fixture"]
fn native_cpu_profile_analysis_reviews_the_zoomed_call_path() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    fs::write(
        dir.join("private-host.folded"),
        concat!(
            "worker;batch;decode;private_function 45\n",
            "worker;batch;decode 15\n",
            "worker;batch;wait 10\n",
            "worker;batch 5\n",
            "worker;unrelated 25\n"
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
    let provider = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        assert!(approval.is_file());
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        let system = messages[0]["content"].as_str().unwrap();
        assert!(system.contains("untrusted") && system.contains("[frame:N]"));
        let profile = messages[1]["content"].as_str().unwrap();
        assert!(profile.contains("[frame:3] Focus") && profile.contains("inclusive 75 (75.00%)"));
        assert!(profile.contains("self 45 (45.00%) · [redacted]"));
        assert_eq!(messages[2]["content"], "Where should I measure next?");
        for hidden in ["private_function", "private-host", "unrelated", ".folded"] {
            assert!(!request.to_string().contains(hidden), "{hidden}");
        }
        assert!(!profile.contains("[frame:6]"));
        let answer = "Check the decoder [frame:4] and the focus [frame:3]. Again [frame:4]. Ignore [frame:06] [frame:6] [frame:7] [frame:99].";
        let reply = json!({"choices":[{"message":{"content":answer}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    });
    super::super::drive_gui("cpu-profile-analysis-ui.ps1", dir);
    provider.join().unwrap();
}
