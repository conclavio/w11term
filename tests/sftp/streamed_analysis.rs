use super::*;

#[test]
#[ignore = "drives the native analysis preview against a gated local streaming endpoint"]
fn native_stream_preview_is_ephemeral_until_the_reply_finishes() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let path = dir.to_owned();
    let server = std::thread::spawn(move || {
        for (gate, preview) in [("cancelled", "Discard this"), ("received", "## New answer")] {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, headers, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            assert!(headers.contains("text/event-stream"));
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["stream"], true);
            assert_eq!(request["messages"].as_array().unwrap().len(), 2);
            assert!(!request.to_string().contains("Discard this"));
            let first =
                json!({"choices":[{"delta":{"content":preview,"reasoning":"private thoughts"}}]});
            write!(client, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: OPENROUTER PROCESSING\n\ndata: {first}\n\n").unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(25);
            while !path.join(gate).is_file() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "UI never saw the stream"
                );
                std::thread::sleep(Duration::from_millis(30));
            }
            let last = json!({"choices":[{"delta":{"content":"\n\nComplete text"},"finish_reason":"stop"}]});
            let usage = json!({"choices":[{"delta":{"content":""},"finish_reason":"stop"}],"usage":{"total_tokens":78}});
            let delivered = write!(client, "data: {last}\n\ndata: {usage}\n\ndata: [DONE]\n\n");
            if gate == "received" {
                delivered.unwrap();
            }
        }
    });
    super::super::drive_gui("streamed-analysis-ui.ps1", dir);
    server.join().unwrap();
}
