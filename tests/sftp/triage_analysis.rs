use super::*;

fn sample_report() -> Value {
    let ids = [
        "uptime", "dmesg", "vmstat", "mpstat", "pidstat", "iostat", "free", "sar-dev", "sar-tcp",
        "top",
    ];
    let probes: Vec<_> = ids
        .iter()
        .map(|id| {
            json!({
                "id": id, "command": id, "sampling": "fixture"
            })
        })
        .collect();
    let samples: Vec<_> = ids
        .iter()
        .map(|id| {
            let (out, err) = match *id {
                "uptime" => ("sample ready", ""),
                "vmstat" => ("first row\nprivate-row\nthird row", "missing counter"),
                _ => ("unrelated data", ""),
            };
            json!({
                "id": id, "status": "ok", "exit_status": 0,
                "stdout": {"text": out, "at_byte_limit": false},
                "stderr": {"text": err, "at_byte_limit": false}
            })
        })
        .collect();
    json!({
        "version": 1,
        "target": { "connection_generation": 1, "host": "private-host", "user": "private-user", "port": 22,
            "host_key_fingerprint": "SHA256:fixture", "deadline_seconds": 60, "max_bytes_per_stream": 16384, "probes": probes },
        "collection": {"started_unix_ms":1,"finished_unix_ms":2,"supervisor_status":0,"samples":samples}
    })
}

#[test]
#[ignore = "inspects paired Linux performance evidence with a loopback provider"]
fn native_triage_comparison_links_require_the_reviewed_pair_and_order() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    for (filename, reading) in [("before.json", "36 20.0"), ("after.json", "88 105.0")] {
        let mut report = sample_report();
        report["collection"]["samples"][4]["stdout"]["text"] = json!(format!(
            "08:59:58 UID PID %CPU Command\n08:59:59 0 77 160.0 root worker\n08:59:59 1000 32 40.0 render worker\n09:00:01 1000 {reading} render worker\n09:00:02 0 77 150.0 root worker\n"
        ));
        fs::write(dir.join(filename), serde_json::to_vec(&report).unwrap()).unwrap();
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.to_path_buf();
    let server = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        assert!(root.join("approved").is_file());
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        let turns = request["messages"].as_array().unwrap();
        let text = turns[1]["content"].as_str().unwrap();
        assert!(turns[0]["content"].as_str().unwrap().contains("[triage:N]"));
        assert!(
            text.contains("[triage:1] pidstat · render worker") && text.contains("+65.0 pp"),
            "{text}"
        );
        for hidden in [
            "root worker",
            "private-",
            "unrelated data",
            "SHA256:fixture",
            ".json",
        ] {
            assert!(!text.contains(hidden), "{hidden}");
        }
        assert!(text.contains("Before · Process observed in 2 of 3 reported intervals"));
        assert!(text.contains("[triage:3] pidstat interval 2 · Before 20.0% (stdout line 4) · After 105.0% (stdout line 4)"));
        assert!(
            text.contains("interval 3 · Before Process not observed · After Process not observed")
        );
        let reply = "See [triage:1] [triage:3] [triage:01] [triage:1] [triage:999]";
        let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    super::super::drive_gui("triage-changes-ui.ps1", dir);
    server.join().unwrap();
}

#[test]
#[ignore = "reviews and attaches selected triage evidence with a local provider"]
fn native_triage_sample_follows_the_reviewed_report() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let report = sample_report();
    fs::write(
        dir.join("sample.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approvals = dir.to_owned();
    let server = std::thread::spawn(move || {
        let answers = [
            "Check the counters",
            "## Selected sample received\n\n[vmstat:stdout:2] [vmstat:stderr:1] [uptime:stdout:1] [vmstat:stdout:2] [vmstat:stderr:3] [top:stdout:1]",
        ];
        for (index, answer) in answers.iter().enumerate() {
            let (mut client, _) = listener.accept().unwrap();
            assert!(
                approvals.join(format!("approved-{index}")).is_file(),
                "Sent before review"
            );
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3 + index * 3);
            assert!(
                messages[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("[sample:stdout:line]")
            );
            let evidence = messages[1]["content"].as_str().unwrap();
            assert!(
                evidence.contains("uptime stdout excerpt") && evidence.contains("1: sample ready")
            );
            assert!(!evidence.contains("first row"));
            assert_eq!(
                messages[2],
                json!({"role":"user","content":"What else should I check?"})
            );
            for hidden in ["private-", "unrelated data", "SHA256:fixture"] {
                assert!(!request["messages"].to_string().contains(hidden));
            }
            if index == 1 {
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":answers[0]})
                );
                let extra = messages[4]["content"].as_str().unwrap();
                assert!(extra.contains("same Linux performance report"));
                assert!(
                    extra.contains(
                        "vmstat stdout excerpt\n1: first row\n2: [redacted]\n3: third row"
                    )
                );
                assert!(extra.contains("vmstat stderr excerpt\n1: missing counter"));
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"What changed?"})
                );
            }
            let reply = json!({"model":"fixture/model","choices":[{"message":{"content":answer}}]})
                .to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        }
    });
    super::super::drive_gui("triage-analysis-ui.ps1", dir);
    server.join().unwrap();
}
