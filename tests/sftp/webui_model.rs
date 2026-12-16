use super::*;

#[test]
#[ignore = "talks directly to an explicitly selected Open WebUI model in the native GUI"]
fn native_webui_models_use_only_the_selected_connection_and_reviewed_messages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    fs::write(root.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        root.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let service = std::thread::spawn(move || serve(listener, &root));
    super::super::drive_gui("open-webui-model-ui.ps1", dir.path());
    service.join().unwrap();
}

fn serve(listener: TcpListener, root: &Path) {
    listener.set_nonblocking(true).unwrap();
    for step in 0_usize..=5 {
        // Bound inactivity between approvals. This includes several full
        // WinUI form changes and should not charge later steps for startup.
        let deadline = std::time::Instant::now() + Duration::from_secs(90);
        let index = step.saturating_sub(1);
        let mut client = loop {
            match listener.accept() {
                Ok((client, _)) => break client,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if index == 4 && root.join("done").is_file() {
                        return;
                    }
                    assert!(
                        std::time::Instant::now() < deadline,
                        "missing request {index}"
                    );
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => panic!("{e}"),
            }
        };
        client.set_nonblocking(false).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, headers, body) = receive(&mut client);
        if step == 0 {
            assert!(root.join("catalog-approved").is_file());
            assert_eq!(method, "GET /lab/api/models HTTP/1.1");
            assert!(headers.contains("authorization: bearer model-only-key\r\n"));
            assert!(body.is_empty());
            let reply = json!({"data":[
                {"id":"local:latest","name":"Lab Assistant"},
                {"id":"reviewer","name":"Local Reviewer"},
                {"id":"simple"},
                {"id":"secret","info":{"meta":{"hidden":true}}}
            ]})
            .to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
            continue;
        }
        assert!(
            index < 4 && root.join(format!("approved-{index}")).is_file(),
            "unexpected request {index}"
        );
        assert_eq!(method, "POST /lab/api/chat/completions HTTP/1.1");
        assert!(headers.contains("authorization: bearer model-only-key\r\n"));
        assert!(!headers.contains("w11term-fixture-key"));
        let request: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(request.as_object().unwrap().len(), 4);
        assert_eq!(
            request["model"],
            if index == 2 {
                "reviewer"
            } else {
                "local:latest"
            }
        );
        assert_eq!(request["stream"], true);
        assert_eq!(request["max_tokens"], 4096);
        let rows = request["messages"].as_array().unwrap();
        assert_eq!(rows.len(), [2, 4, 4, 6][index]);
        assert_eq!(rows[0]["role"], "system");
        assert_eq!(rows[1], json!({"role":"user","content":"Show disk usage"}));
        if index > 0 {
            assert_eq!(
                rows[2],
                json!({"role":"assistant","content":"Disk summary"})
            );
            assert_eq!(rows[3], json!({"role":"user","content":"Which mount?"}));
        }
        if index == 3 {
            assert_eq!(rows[4]["content"], "Review from another model");
            assert_eq!(rows[5]["content"], "One more question");
        }
        for omitted in [
            "unused/router",
            "model-only-key",
            "127.0.0.1",
            "private draft",
            "unselected",
            "private-source",
        ] {
            assert!(!request.to_string().contains(omitted), "{omitted}");
        }
        if index == 3 {
            write!(client,"HTTP/1.1 307 Temporary Redirect\r\nLocation: /redirected\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            continue;
        }
        let (kind, reply) = if index == 0 {
            ("text/event-stream",concat!(
                "data: {\"sources\":[\"private-source\"]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"Disk summary\"},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n"
            ).to_string())
        } else {
            let text = if index == 1 {
                "Original answer"
            } else {
                "Review from another model"
            };
            let mut answer =
                json!({"choices":[{"message":{"content":text},"finish_reason":"stop"}]});
            if index == 1 {
                // The first reply had no usage. This one omits total_tokens
                // and supplies a cost that is not an OpenRouter charge.
                answer["usage"] = json!({
                    "prompt_tokens": 12,
                    "prompt_tokens_details": {"cached_tokens": 3},
                    "completion_tokens": 5,
                    "cost": 0.42
                });
            }
            ("application/json", answer.to_string())
        };
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
    }
}
