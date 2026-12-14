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
        let (mut client, _) = listener.accept().unwrap();
        assert!(approvals.join("approved").is_file(), "Sent before review");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert!(
            messages[0]["content"]
                .as_str()
                .unwrap()
                .contains("untrusted quoted evidence")
        );
        let text = messages[1]["content"].as_str().unwrap();
        assert!(text.contains("Saved SSH Health log\nSelected log line 1015"));
        assert!(text.contains("1014: record 1014\n1015: [redacted] 1015\n1016: record 1016"));
        for hidden in [
            "private-",
            "example:2222",
            "record 1011",
            "record 1019",
            "record 1044",
        ] {
            assert!(!request["messages"].to_string().contains(hidden));
        }
        assert_eq!(
            messages[2],
            json!({"role":"user","content":"What happened here?"})
        );
        let reply = json!({"model":"fixture/model","choices":[{"message":{"content":"Log review received"}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    });
    super::super::drive_gui("log-analysis-ui.ps1", dir);
    server.join().unwrap();
}
