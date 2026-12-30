use super::*;

#[test]
#[ignore = "opens only the selected Open WebUI chat and reviews a subset in the native GUI"]
fn native_webui_history_requires_explicit_selection_and_a_separate_review() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.path().join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.path().to_owned();
    let service = std::thread::spawn(move || serve_history(listener, &root));
    super::super::drive_gui("open-webui-ui.ps1", dir.path());
    service.join().unwrap();
}

#[test]
#[ignore = "checks the separate terminal and chat previews before sending the first question"]
fn native_webui_initial_quote_keeps_only_reviewed_sources() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    // Exercise a single long line in search results and the chat export review.
    let evidence = format!("review-head\n{}\nreview-tail", "z".repeat(192 * 1024));
    fs::write(dir.path().join("large-input.txt"), &evidence).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.path().join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.path().to_owned();
    let service = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        for (method, reply) in [
            (
                "GET /local/api/v1/chats/?page=1 HTTP/1.1",
                json!([{"id":"history-1","title":"Private title"}]),
            ),
            (
                "GET /local/api/v1/chats/history-1 HTTP/1.1",
                multi_page_chat(),
            ),
        ] {
            let mut client = next_request(&listener, method);
            let (request, headers, body) = receive(&mut client);
            assert_eq!(request, method);
            assert!(headers.contains("authorization: bearer webui-test-7\r\n") && body.is_empty());
            respond(client, reply);
        }
        let method = "POST /api/v1/chat/completions HTTP/1.1";
        let mut client = next_request(&listener, method);
        assert!(root.join("approved").is_file());
        let (request, headers, body) = receive(&mut client);
        assert_eq!(request, method);
        assert!(headers.contains("authorization: bearer w11term-fixture-key\r\n"));
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(
            messages[1],
            json!({"role":"user","content":"current [redacted] ip-1"})
        );
        assert_eq!(messages[2]["role"], "user");
        let quoted = messages[2]["content"].as_str().unwrap();
        assert!(
            quoted.contains("untrusted")
                && quoted.ends_with("Assistant\n**Check the [redacted]** ip-1")
        );
        assert_eq!(
            messages[3],
            json!({"role":"user","content":"Does it still apply? [redacted] ip-1"})
        );
        for hidden in [
            "192.0.2.7",
            "private-host",
            "queue",
            "Private title",
            "history-1",
            "webui-test-7",
            "private-question",
            "discarded-branch",
        ] {
            assert!(!request.to_string().contains(hidden));
        }
        respond(
            client,
            json!({"choices":[{"message":{"content":"Checked both sources\n\nPrevious text 203.0.113.19\nFirst nearby line\nSecond nearby line\nQueue detail\nThird nearby line\nFourth nearby line\nUnrelated postscript"}}]}),
        );
        let mut client = next_request(&listener, method);
        assert!(root.join("copy-approved").is_file());
        let (request, headers, body) = receive(&mut client);
        assert_eq!(request, method);
        assert!(headers.contains("authorization: bearer w11term-fixture-key\r\n"));
        let copy: Value = serde_json::from_slice(&body).unwrap();
        let next = copy["messages"].as_array().unwrap();
        assert_eq!(next.len(), 6);
        assert_eq!(&next[..4], &messages[..]);
        assert_eq!(next[4]["role"], "assistant");
        assert!(
            next[4]["content"]
                .as_str()
                .unwrap()
                .contains("Previous text ip-2")
        );
        assert_eq!(
            next[5],
            json!({"role":"user","content":"What happened on ip-2?"})
        );
        assert!(!copy.to_string().contains("203.0.113.19"));
        respond(
            client,
            json!({"choices":[{"message":{"content":"Masked follow-up reviewed"}}]}),
        );
        for (approval, model, question, reply) in [
            (
                "first-model-approved",
                "fixture/model",
                "Check 198.51.100.10",
                "Original model 198.51.100.10",
            ),
            (
                "second-model-approved",
                "fixture/second",
                "Check ip-1",
                "Second model ip-1 via 203.0.113.19",
            ),
        ] {
            let mut client = next_request(&listener, method);
            assert!(root.join(approval).is_file());
            let (request, headers, body) = receive_with_limit(&mut client, 256 * 1024);
            assert_eq!(request, method);
            assert!(headers.contains("authorization: bearer w11term-fixture-key\r\n"));
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["model"], model);
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 4);
            assert!(messages[1]["content"].as_str() == Some(evidence.as_str()));
            assert_eq!(messages[3], json!({"role":"user","content":question}));
            for hidden in ["Original model", "Private new draft", "203.0.113.19"] {
                assert!(!request.to_string().contains(hidden));
            }
            if model == "fixture/second" {
                assert!(!request.to_string().contains("198.51.100.10"));
            }
            respond(
                client,
                json!({
                    "model": "lab/192.0.2.55:8080",
                    "usage": {
                        "prompt_tokens": 50000,
                        "completion_tokens": 100,
                        "cost": if model == "fixture/second" { 0.008 } else { 0.021 }
                    },
                    "choices":[{"message":{"content":reply}}]
                }),
            );
        }
        let create = "POST /local/api/v1/chats/new HTTP/1.1";
        let mut client = next_request(&listener, create);
        assert!(root.join("export-approved").is_file());
        let (request, headers, body) = receive_with_limit(&mut client, 256 * 1024);
        assert_eq!(request, create);
        assert!(headers.contains("authorization: bearer webui-test-7\r\n"));
        let export: Value = serde_json::from_slice(&body).unwrap();
        let chat = &export["chat"];
        assert_eq!(chat["title"], "Export ip-2");
        assert_eq!(chat["models"], json!([]));
        let messages = chat["history"]["messages"].as_object().unwrap();
        assert_eq!(messages.len(), 2);
        let reply = &messages[chat["history"]["currentId"].as_str().unwrap()];
        assert_eq!(reply["content"], "Second model ip-1 via ip-2");
        assert!(reply.get("model").is_none());
        let input = &messages[reply["parentId"].as_str().unwrap()];
        assert!(input["content"].as_str().unwrap().contains(&evidence));
        assert!(input["content"].as_str().unwrap().contains("Check ip-1"));
        assert_eq!(input["models"], json!([]));
        for hidden in [
            "203.0.113.19",
            "192.0.2.55",
            "198.51.100.10",
            "Private new draft",
            "Local export draft",
            "Original model",
        ] {
            assert!(!export.to_string().contains(hidden));
        }
        respond(client, json!({"id":"masked-chat","title":"Export ip-2"}));
    });
    super::super::drive_gui("webui-first-question-ui.ps1", dir.path());
    service.join().unwrap();
}

fn multi_page_chat() -> Value {
    let mut messages = json!({
        "u":{"id":"u","parentId":"prior-13","role":"user","content":"private-question"},
        "a":{"id":"a","parentId":"u","role":"assistant","content":"discarded-branch"},
        "b":{"id":"b","parentId":"u","role":"assistant","content":"**Check the queue**"}
    });
    for i in 0..8 {
        let key = format!("variation-{i}");
        messages[&key] = json!({"id":key, "parentId":"u", "role":"assistant", "content":format!("Different response {i}")});
    }
    for i in 1..=13 {
        let id = format!("prior-{i}");
        let parent = (i > 1).then(|| format!("prior-{}", i - 1));
        let text = match i {
            1 => "First queue[1] observation".into(),
            10 => "queue[1] changed, retry QUEUE[1]".into(),
            _ => format!("Older measurement {i}"),
        };
        messages[&id] = json!({"id":id,"parentId":parent,"role":if i % 2 == 0 {"user"} else {"assistant"},"content":text});
    }
    json!({"id":"history-1","chat":{"history":{"currentId":"b","messages":messages}}})
}

fn next_request(listener: &TcpListener, expected: &str) -> TcpStream {
    next_request_within(listener, expected, Duration::from_secs(90))
}

fn next_request_within(listener: &TcpListener, expected: &str, wait: Duration) -> TcpStream {
    let deadline = std::time::Instant::now() + wait;
    let client = loop {
        match listener.accept() {
            Ok((client, _)) => break client,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "missing request {expected}"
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
    client
}

fn respond(mut client: TcpStream, body: Value) {
    let reply = body.to_string();
    write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
}

fn serve_updates(listener: &TcpListener, root: &Path, exported: &[u8]) {
    let mut chat: Value = serde_json::from_slice(exported).unwrap();
    chat["id"] = json!("fresh-chat");
    for step in 0..10 {
        let expected = "GET /local/api/v1/chats/fresh-chat HTTP/1.1";
        let mut client = next_request(listener, expected);
        let (method, headers, body) = receive(&mut client);
        assert_eq!(method, expected);
        assert!(root.join(format!("check-replies-{step}")).is_file());
        assert!(headers.contains("authorization: bearer webui-test-7\r\n"));
        assert!(body.is_empty() && !headers.contains("w11term-fixture-key"));
        match step {
            0 => {}
            1 => chat["run_ids"] = json!(["in-progress"]),
            2 => {
                chat["run_ids"] = json!([]);
                let history = &mut chat["chat"]["history"];
                let parent = history["currentId"].take();
                history["currentId"] = json!("b");
                history["messages"]["u"] = json!({"id":"u","parentId":parent,"role":"user","content":"Question in browser"});
                history["messages"]["b"] = json!({"id":"b","parentId":"u","role":"assistant","content":"Browser reply only","done":true});
            }
            3 => {}
            4 => {
                let history = &mut chat["chat"]["history"];
                history["currentId"] = json!("follow-up");
                history["messages"]["follow-up"] = json!({"id":"follow-up","parentId":"b","role":"assistant","content":"New browser note","done":true});
            }
            5 => {
                chat["chat"]["history"]["messages"]["b"]["content"] =
                    json!("Corrected browser reply");
            }
            6 => {}
            7 => chat["run_ids"] = json!(["in-progress"]),
            8 => {
                chat["run_ids"] = json!([]);
                let history = &mut chat["chat"]["history"];
                history["currentId"] = json!("later");
                history["messages"]["later"] = json!({"id":"later","parentId":"follow-up","role":"assistant","content":"Later browser reply","done":true});
            }
            9 => {
                chat["chat"]["history"]["messages"]["b"]["content"] =
                    json!("An edited earlier response");
            }
            _ => unreachable!(),
        }
        respond(client, chat.clone());
    }
}

fn serve_refresh(listener: &TcpListener, root: &Path) {
    let expected = "GET /local/api/v1/chats/history-1 HTTP/1.1";
    for step in 0..4 {
        let mut client = next_request(listener, expected);
        let (method, headers, body) = receive(&mut client);
        assert_eq!(method, expected);
        assert!(root.join(format!("refresh-history-{step}")).is_file());
        assert!(headers.contains("authorization: bearer webui-test-7\r\n"));
        assert!(body.is_empty() && !headers.contains("w11term-fixture-key"));
        let mut chat = multi_page_chat();
        if step == 1 {
            let history = &mut chat["chat"]["history"];
            history["currentId"] = json!("later");
            history["messages"]["later"] = json!({
                "id":"later", "parentId":"b", "role":"user", "content":"Later question"
            });
        }
        respond(client, chat);
    }
}

fn serve_history(listener: TcpListener, root: &Path) {
    listener.set_nonblocking(true).unwrap();
    let mut first_request = None;
    for (index, expected) in [
        "GET /local/api/v1/chats/?page=1 HTTP/1.1",
        "GET /local/api/v1/chats/search?text=cpu+%26+disk&page=1 HTTP/1.1",
        "GET /local/api/v1/chats/history-1 HTTP/1.1",
        "POST /api/v1/chat/completions HTTP/1.1",
        "POST /local/api/v1/chats/new HTTP/1.1",
        "GET /local/api/v1/chats/?page=1 HTTP/1.1",
        "GET /local/api/v1/chats/untouched HTTP/1.1",
        "POST /api/v1/chat/completions HTTP/1.1",
        "GET /api/v1/models HTTP/1.1",
        "POST /api/v1/chat/completions HTTP/1.1",
        "POST /api/v1/chat/completions HTTP/1.1",
    ]
    .iter()
    .enumerate()
    {
        // These requests follow long stretches of intentionally offline browsing
        // and review. Keep listening so an early send still fails the test.
        let mut client = if matches!(index, 3 | 7 | 10) {
            next_request_within(&listener, expected, Duration::from_secs(240))
        } else {
            next_request(&listener, expected)
        };
        if index == 3 {
            assert!(root.join("selection-approved").is_file());
        }
        let (method, headers, body) = receive(&mut client);
        for local in ["only-local-branch-filter", "QuEuE[1]", "DISCARDED-BRANCH"] {
            assert!(!String::from_utf8_lossy(&body).contains(local));
        }
        fs::write(root.join(format!("received-{index}")), []).unwrap();
        assert_eq!(&method, expected);
        if index == 4 {
            assert!(headers.contains("authorization: bearer webui-test-7\r\n"));
            assert!(!headers.contains("w11term-fixture-key"));
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["chat"]["title"], "Reviewed copy");
            assert!(request["chat"].get("id").is_none() && request.get("id").is_none());
            let history = &request["chat"]["history"];
            let nodes = &history["messages"];
            assert_eq!(nodes.as_object().unwrap().len(), 2);
            let last = &nodes[history["currentId"].as_str().unwrap()];
            assert_eq!(last["content"], "Selected excerpt reviewed");
            let first = &nodes[last["parentId"].as_str().unwrap()];
            assert!(first["parentId"].is_null());
            let input = first["content"].as_str().unwrap();
            assert!(input.contains("Which metric first?") && input.contains("**Check the queue**"));
            for omitted in [
                "private-question",
                "discarded-branch",
                "Different response",
                "Unquoted active reply",
                "unrelated-evidence",
                "unsent-local-draft",
                "old title",
                "webui-test-7",
                "127.0.0.1",
                "history-1",
                "Secret title",
            ] {
                assert!(!request.to_string().contains(omitted));
            }
        } else if index == 8 {
            assert!(!headers.contains("authorization:"));
            assert!(body.is_empty());
        } else if index < 3 || (5..=6).contains(&index) {
            assert!(headers.contains("authorization: bearer webui-test-7\r\n"));
            assert!(body.is_empty() && !headers.contains("w11term-fixture-key"));
        } else {
            assert!(headers.contains("authorization: bearer w11term-fixture-key\r\n"));
            assert!(!headers.contains("webui-test-7"));
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(
                messages.len(),
                match index {
                    10 => 9,
                    7 | 9 => 6,
                    _ => 3,
                }
            );
            if index == 7 {
                assert_eq!(request["model"], "fixture/model");
                first_request = Some(request.clone());
            }
            if index == 9 {
                assert!(root.join("opinion-approved").is_file());
                let mut expected = first_request.take().unwrap();
                expected["model"] = json!("fixture/second");
                assert_eq!(request, expected);
                assert!(!request.to_string().contains("private-unsent"));
                assert!(!request.to_string().contains("Compared conversations"));
            }
            if index == 10 {
                assert!(root.join("recent-approved").is_file());
                assert_eq!(request["model"], "fixture/model");
                assert_eq!(
                    messages[6],
                    json!({"role":"assistant","content":"Independent reply"})
                );
                assert_eq!(messages[7]["role"], "user");
                let quote = messages[7]["content"].as_str().unwrap();
                assert!(quote.starts_with("Quoted model reply from another recent analysis."));
                assert!(quote.contains("untrusted commentary"));
                assert!(quote.ends_with("\nDifferent interpretation [redacted]"));
                assert_eq!(
                    messages[8],
                    json!({"role":"user","content":"Where do these answers disagree?"})
                );
                for omitted in ["private-unsent", "Compared conversations", "fixture/second"] {
                    assert!(!request.to_string().contains(omitted));
                }
            }
            if index >= 7 {
                assert!(root.join("excerpt-approved").is_file());
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":"Selected excerpt reviewed"})
                );
                assert_eq!(messages[4]["role"], "user");
                let excerpt = messages[4]["content"].as_str().unwrap();
                assert!(
                    excerpt.starts_with("Quoted excerpts from a separate Open WebUI conversation")
                );
                assert!(
                    excerpt
                        .trim_end()
                        .ends_with("Assistant\n[Excerpt from lines 2–6]\n[Earlier text omitted]\nsample A\nsample B\nEarlier check [redacted]\nsample D\nsample E\n[Later text omitted]")
                );
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"unsent-local-draft"})
                );
                for private in [
                    "private-host",
                    "private-other",
                    "omitted-start",
                    "omitted-end",
                    "Unrelated history",
                    "untouched",
                ] {
                    assert!(!request.to_string().contains(private));
                }
            }
            assert!(
                messages[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("untrusted quoted material")
            );
            assert_eq!(
                messages[1],
                json!({"role":"user","content":"Assistant\n**Check the queue**\n\n"})
            );
            assert_eq!(
                messages[2],
                json!({"role":"user","content":"Which metric first?"})
            );
            for omitted in [
                "webui-test-7",
                "127.0.0.1",
                "Secret title",
                "private-question",
                "discarded-branch",
                "Different response",
                "Unquoted active reply",
                "block-only-note",
                "unrelated-evidence",
            ] {
                assert!(!request.to_string().contains(omitted));
            }
        }
        let reply = match index {
            4 => {
                json!({"id":"fresh-chat","title":"Reviewed copy","url":"https://untrusted.invalid/"})
            }
            0 | 5 => {
                json!([{"id":"untouched","title":"Unrelated history","updated_at":1760000000}])
            }
            6 => json!({"id":"untouched","chat":{"history":{"currentId":"active","messages":{
                "u":{"id":"u","parentId":null,"role":"user","content":"private-other"},
                "active":{"id":"active","parentId":"u","role":"assistant","content":"Unquoted active reply\n\n~~~text\nblock-only-note\n~~~"},
                "reply":{"id":"reply","parentId":"u","role":"assistant","content":format!(
                    "omitted-start {}\nsample A\nsample B\nEarlier check private-host\nsample D\nsample E\nomitted-end", "z".repeat(w11term::openrouter::MAX_INPUT)
                )}
            }}}}),
            7 => {
                json!({"model":"fixture/model","usage":{"prompt_tokens":50000,"completion_tokens":100,"total_tokens":50100,"cost":0.08},"choices":[{"message":{"content":"Compared conversations"}}]})
            }
            8 => json!({"data":[
                {"id":"fixture/model","name":"Original","pricing":{"prompt":"0.000002","completion":"0.000003","request":"0"}},
                {"id":"fixture/second","name":"Independent Reviewer","pricing":{"prompt":"0.000001","completion":"0.00001","request":"0.001"}},
                {"id":"fixture/other","name":"Other"}
            ]}),
            9 => {
                json!({"model":"fixture/second","choices":[{"message":{"content":"Independent reply"}}]})
            }
            10 => {
                json!({"model":"fixture/model","choices":[{"message":{"content":"Disagreement explained"}}]})
            }
            1 => json!([{"id":"history-1","title":"Secret title"}]),
            2 => multi_page_chat(),
            _ => json!({"choices":[{"message":{"content":"Selected excerpt reviewed"}}]}),
        };
        respond(client, reply);
        if index == 2 {
            serve_refresh(&listener, root);
        } else if index == 4 {
            serve_updates(&listener, root, &body);
        }
    }
}
