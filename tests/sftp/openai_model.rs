use super::*;

#[test]
#[ignore = "switches between OpenRouter and a loopback OpenAI API in the native GUI"]
fn native_openai_model_requires_its_own_credential_and_review() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    fs::write(root.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        root.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let service = std::thread::spawn(move || serve_once(listener, &root));
    super::super::drive_gui("openai-model-ui.ps1", dir.path());
    // Both providers point at this listener. Count pending connections after
    // the GUI exits, including any fallback after forgetting the direct key.
    let listener = service.join().unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

fn serve_once(listener: TcpListener, root: &Path) -> TcpListener {
    listener.set_nonblocking(true).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(90);
    let mut client = loop {
        match listener.accept() {
            Ok((client, _)) => break client,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "missing direct request"
                );
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => panic!("{e}"),
        }
    };
    assert!(root.join("approved").is_file(), "contact before review");
    client.set_nonblocking(false).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let (method, headers, body) = receive(&mut client);
    assert_eq!(method, "POST /v1/chat/completions HTTP/1.1");
    assert!(headers.contains("authorization: bearer direct-only-key\r\n"));
    assert!(!headers.contains("router-only-key") && !headers.contains("w11term-fixture-key"));
    let request: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(request["model"], "local-reviewer");
    assert_eq!(request["stream"], true);
    assert_eq!(request["max_completion_tokens"], 4096);
    assert_eq!(request["store"], false);
    assert!(request.get("provider").is_none() && request.get("max_tokens").is_none());
    let messages = request["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(
        messages[1],
        json!({"role":"user","content":"Show disk usage"})
    );
    for private in ["fixture/router", "direct-only-key", "router-only-key"] {
        assert!(!request.to_string().contains(private));
    }
    let reply = json!({"choices":[{"message":{"content":"Direct answer"},"finish_reason":"stop"}]})
        .to_string();
    write!(
        client,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    )
    .unwrap();
    listener
}
