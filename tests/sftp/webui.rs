use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens only the selected Open WebUI chat and reviews a subset in the native GUI"]
async fn native_webui_history_requires_explicit_selection_and_a_separate_review() {
    let (Source::Ssh(ssh), _remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.path().join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.path().to_owned();
    let service = std::thread::spawn(move || serve_history(listener, &root));
    drive_mixed_gui("open-webui-ui.ps1", &ssh, dir.path());
    service.join().unwrap();
    server.abort();
}

fn serve_history(listener: TcpListener, root: &Path) {
    listener.set_nonblocking(true).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(90);
    for (index, expected) in [
        "GET /local/api/v1/chats/?page=1 HTTP/1.1",
        "GET /local/api/v1/chats/search?text=cpu+%26+disk&page=1 HTTP/1.1",
        "GET /local/api/v1/chats/history-1 HTTP/1.1",
        "POST /api/v1/chat/completions HTTP/1.1",
        "POST /local/api/v1/chats/new HTTP/1.1",
    ]
    .iter()
    .enumerate()
    {
        let mut client = loop {
            match listener.accept() {
                Ok((client, _)) => break client,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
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
        } else if index < 3 {
            assert!(headers.contains("authorization: bearer webui-test-7\r\n"));
            assert!(body.is_empty() && !headers.contains("w11term-fixture-key"));
        } else {
            assert!(headers.contains("authorization: bearer w11term-fixture-key\r\n"));
            assert!(!headers.contains("webui-test-7"));
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3);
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
                "unrelated-evidence",
            ] {
                assert!(!request.to_string().contains(omitted));
            }
        }
        let reply = match index {
            4 => json!({"id":"fresh-chat","title":"Reviewed copy"}),
            0 => json!([{"id":"untouched","title":"Unrelated history","updated_at":1760000000}]),
            1 => json!([{"id":"history-1","title":"Secret title"}]),
            2 => json!({"id":"history-1","chat":{"history":{"currentId":"b","messages":{
                "u":{"id":"u","parentId":null,"role":"user","content":"private-question"},
                "a":{"id":"a","parentId":"u","role":"assistant","content":"discarded-branch"},
                "b":{"id":"b","parentId":"u","role":"assistant","content":"**Check the queue**"}
            }}}}),
            _ => json!({"choices":[{"message":{"content":"Selected excerpt reviewed"}}]}),
        }
        .to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
    }
}
