use super::*;

#[test]
#[ignore = "follows a CPU symbol into a reviewed caller path in the native comparison"]
fn native_cpu_change_analysis_preserves_prior_edits_across_rankings() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    fs::write(
        dir.join("before.folded"),
        "app;parse;lookup 30\napp;render;lookup 10\napp;idle;unrelated 60\n",
    )
    .unwrap();
    fs::write(
        dir.join("after.folded"),
        "app;parse;lookup 20\napp;render;lookup 30\napp;new;lookup 10\napp;idle;unrelated 40\n",
    )
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.to_path_buf();
    let server = std::thread::spawn(move || {
        let mut previous = Vec::new();
        for (approval, reply) in [
            ("approved", "See [symbol:1] [cpu-extra:1]"),
            (
                "approved-follow-up",
                "Compare [symbol:1] [cpu-extra:1] [cpu-extra:1] [cpu-extra:2] [caller:1]",
            ),
        ] {
            let (mut client, _) = listener.accept().unwrap();
            assert!(root.join(approval).is_file());
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let turns = request["messages"].as_array().unwrap();
            for hidden in ["lookup", "render", "parse", "unrelated", ".folded"] {
                assert!(
                    !request["messages"].to_string().contains(hidden),
                    "{hidden}"
                );
            }
            if previous.is_empty() {
                let text = turns[1]["content"].as_str().unwrap();
                assert!(text.contains("[redacted]") && text.contains("[symbol:1]"));
                previous = turns.clone();
            } else {
                assert_eq!(turns[..previous.len()], previous);
                let extra = turns[turns.len() - 2]["content"].as_str().unwrap();
                assert!(
                    extra.contains("Single caller path") && extra.contains("[cpu-extra:1]"),
                    "{extra}"
                );
                assert!(extra.contains(
                    "Inclusive · Before 10 samples (10.00%) · After 30 samples (30.00%)"
                ));
                assert!(extra.contains("[name withheld after earlier edits]"));
                assert_eq!(
                    turns.last().unwrap()["content"],
                    "Does this caller account for the change?"
                );
            }
            let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    super::super::drive_gui("cpu-change-analysis-ui.ps1", dir);
    server.join().unwrap();
}
