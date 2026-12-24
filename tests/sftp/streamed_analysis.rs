use super::*;

#[test]
#[ignore = "accounts for a completed empty stream without adding a fake answer to the retry"]
fn native_limited_answer_keeps_the_draft_and_records_usage_once() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.to_owned();
    let server = std::thread::spawn(move || {
        let mut expected_retry = None;
        let partial = "Retry answered\n\n~~~bash\nprintf 'unfin";
        for index in 0..4 {
            let deadline = std::time::Instant::now() + Duration::from_secs(120);
            let mut client = loop {
                match listener.accept() {
                    Ok((client, _)) => break client,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(std::time::Instant::now() < deadline, "missing POST {index}");
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            assert!(root.join(format!("approved-{index}")).is_file());
            client.set_nonblocking(false).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, headers, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            assert!(headers.contains("text/event-stream"));
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["stream"], true);
            assert!(request.get("max_completion_tokens").is_none());
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), if index == 3 { 5 } else { 3 });
            assert_eq!(messages[1]["content"], "load average 2.0");
            assert_eq!(messages[2]["content"], "What should I check?");
            let (answer, usage) = if index == 3 {
                assert_eq!(request["max_tokens"], 8192);
                assert_eq!(messages[3]["role"], "assistant");
                assert_eq!(messages[3]["content"], partial);
                assert!(
                    messages[4]["content"]
                        .as_str()
                        .unwrap()
                        .starts_with("Continue where")
                );
                (
                    json!({"model":"fixture/continued","choices":[{"delta":{"content":"Finished the check"},"finish_reason":"stop"}]}),
                    json!({"prompt_tokens":100,"completion_tokens":6,"total_tokens":106,"cost":0.001}),
                )
            } else if let Some(expected) = &expected_retry {
                assert_eq!(&request, expected);
                if index == 1 {
                    (
                        json!({"choices":[{"delta":{"content":" ","reasoning":"hidden thoughts"},"finish_reason":"stop"}]}),
                        json!({"prompt_tokens":100,"completion_tokens":2,"total_tokens":102,"cost":0.0005}),
                    )
                } else {
                    (
                        json!({"model":"fixture/limited","choices":[{"delta":{"content":partial},"finish_reason":"length"}]}),
                        json!({"prompt_tokens":100,"completion_tokens":4,"completion_tokens_details":{"reasoning_tokens":2},"total_tokens":104,"cost":0.002}),
                    )
                }
            } else {
                assert_eq!(request["max_tokens"], 4096);
                // Only the explicitly reviewed limit may change. The billed
                // empty answer must not insert another conversation message.
                let mut retry = request;
                retry["max_tokens"] = 8192.into();
                expected_retry = Some(retry);
                // The provider's zero total contradicts both counts. The CLI
                // must report all 4,196 tokens and the original charge once.
                (
                    json!({"choices":[{"delta":{"content":"","reasoning":"private reasoning"},"finish_reason":"length"}]}),
                    json!({"prompt_tokens":100,"completion_tokens":4096,"completion_tokens_details":{"reasoning_tokens":4096},"total_tokens":0,"cost":0.012345}),
                )
            };
            // Two cumulative usage frames still represent one completed request.
            let final_usage = json!({"choices":[],"usage":usage});
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {answer}\n\ndata: {final_usage}\n\ndata: {final_usage}\n\ndata: [DONE]\n\n"
            ).unwrap();
        }
        listener
    });
    super::super::drive_gui("limited-analysis-ui.ps1", dir);
    assert_eq!(
        server.join().unwrap().accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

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
        // Keep the reply taller than the search viewport after Markdown
        // collapses soft line breaks. The first and last hits must scroll.
        let long = format!(
            "## New answer\n\n{}\n## Next steps",
            "An early observation.\n\n".repeat(60)
        );
        let wait_for = |stage: &str| {
            // The two background gates include opening Find tab before the next delta.
            let seconds = if matches!(stage, "background" | "interrupted") {
                50
            } else {
                25
            };
            let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
            while !path.join(stage).is_file() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "UI never reached stream stage {stage}"
                );
                std::thread::sleep(Duration::from_millis(30));
            }
        };
        for (gate, preview) in [
            ("cancelled", "Discard this"),
            ("kept", "## Early result\n\nFirst sample"),
            ("interrupted", "Local fragment"),
            ("received", long.as_str()),
        ] {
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
            assert!(!request.to_string().contains("Early result"));
            assert!(!request.to_string().contains("Local fragment"));
            assert!(!request.to_string().contains("Last partial line"));
            let mut first =
                json!({"choices":[{"delta":{"content":preview,"reasoning":"private thoughts"}}]});
            if gate == "cancelled" {
                first["usage"] = json!({"total_tokens":43,"cost":1.25});
            }
            write!(client, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: OPENROUTER PROCESSING\n\ndata: {first}\n\n").unwrap();

            if gate == "cancelled" {
                for (stage, delta) in [
                    (
                        "short-visible",
                        format!(
                            "\n{}\n{}Long reply marker",
                            "x".repeat(400),
                            "a short line\n".repeat(85)
                        ),
                    ),
                    ("advance", "\nFirst update while reading".to_owned()),
                    (
                        "reading",
                        format!("\n{}Buffered marker", "another line\n".repeat(22)),
                    ),
                ] {
                    wait_for(stage);
                    let next = json!({"choices":[{"delta":{"content":delta}}]});
                    write!(client, "data: {next}\n\n").unwrap();
                }
            }
            if gate == "kept" {
                wait_for("paused-for-stop");
                let tail = json!({"choices":[{"delta":{"content":"\n\n**Buffered result**\n\n```bash\nvmstat 1"}}]});
                write!(client, "data: {tail}\n\n").unwrap();
            }
            wait_for(gate);
            if gate == "interrupted" {
                let tail = json!({"choices":[{"delta":{"content":"\n\n## Memory checks\n\n**Last partial line**\n\n```bash\nvmstat 1"}}]});
                // Close immediately without [DONE], racing the preview timer.
                write!(client, "data: {tail}\n\n").unwrap();
                continue;
            }
            let last = json!({"choices":[{"delta":{"content":"\n\nComplete text"},"finish_reason":"stop"}]});
            // Repeated cumulative usage frames still belong to a single reply.
            let usage = json!({"choices":[{"delta":{"content":""},"finish_reason":"stop"}],"usage":{"prompt_tokens":60,"completion_tokens":18,"total_tokens":78,"cost":0.012345}});
            let delivered = write!(
                client,
                "data: {last}\n\ndata: {usage}\n\ndata: {usage}\n\ndata: [DONE]\n\n"
            );
            if gate == "received" {
                delivered.unwrap();
            }
        }
        for index in 2..=14 {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (_, _, body) = receive(&mut client);
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages[1]["content"], "show the uptime");
            if index == 2 {
                wait_for("background");
            }
            if index == 14 {
                assert!(path.join("latest-approved").is_file());
                assert_eq!(messages.len(), 27);
                assert_eq!(messages[2]["content"], "check 2");
                assert_eq!(messages[25]["content"], "answer 13");
                assert_eq!(messages[26]["content"], "next check");
                assert!(!request.to_string().contains("Complete text"));
            } else {
                assert_eq!(messages.len(), 2 * index);
                assert_eq!(messages[2]["content"], format!("{long}\n\nComplete text"));
                assert_eq!(
                    messages.last().unwrap()["content"],
                    format!("check {index}")
                );
            }
            let mut reply = json!({"choices":[{"message":{"content":format!("answer {index}")},"finish_reason":"stop"}]});
            if index == 2 {
                reply["usage"] =
                    json!({"prompt_tokens":20,"completion_tokens":2,"total_tokens":22,"cost":0.01});
            } else if index == 3 {
                reply["usage"] = json!({"total_tokens":30,"cost":0});
            }
            let reply = reply.to_string();
            write!(client, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        }
    });
    super::super::drive_gui("streamed-analysis-ui.ps1", dir);
    server.join().unwrap();
}
