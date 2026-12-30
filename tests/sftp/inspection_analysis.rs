use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "compares two service readings over SSH with an explicitly approved loopback follow-up"]
async fn native_service_snapshot_follow_up_rechecks_the_inspected_unit() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let root = remote.path();
    super::super::prepare_shared_service_fixture(root, "NRestarts=1\nStatusText=secret-marker\n");
    fs::write(root.join("keyboard-input.bin"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("fixture-root"), root.to_str().unwrap()).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let gate = dir.to_owned();
    let service = std::thread::spawn(move || {
        let mut previous = Vec::new();
        let date = regex::Regex::new(r"\d{4}-\d{2}-\d{2}").unwrap();
        for (index, reply) in [
            "Initial service received",
            "Service comparison received",
            "Inspection pair received",
            "Updated pair received",
            "Check [log:1:1]. Ignore [log:1:2] and [log:2:1].",
        ]
        .iter()
        .enumerate()
        {
            let (mut client, _) = listener.accept().unwrap();
            assert!(
                gate.join(format!("approved-{index}")).is_file(),
                "Unapproved snapshot"
            );
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let messages = request["messages"].as_array().unwrap();
            for private in [
                "secret-marker",
                "worker@",
                "palette-ssh",
                "MemoryCurrent=",
                "MainPID=",
            ] {
                assert!(
                    !request.to_string().contains(private),
                    "Unexpected {private}"
                );
            }
            if index == 0 {
                assert_eq!(messages.len(), 3);
                assert!(
                    messages[0]["content"]
                        .as_str()
                        .unwrap()
                        .contains("systemd service snapshot")
                );
                assert!(
                    messages[1]["content"]
                        .as_str()
                        .unwrap()
                        .contains("NRestarts=1")
                );
                assert_eq!(messages[2]["content"], "Is this service healthy?");
                previous.clone_from(messages);
            } else if index == 1 {
                assert_eq!(messages.len(), 6);
                assert_eq!(&messages[..3], &previous);
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":"Initial service received"})
                );
                let attachment = messages[4]["content"].as_str().unwrap();
                assert!(attachment.contains("same inspected service or container"));
                assert!(attachment.contains("NRestarts=4"));
                assert!(attachment.contains("ActiveState=failed"));
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"What changed in this reading?"})
                );
            } else if index == 2 {
                assert_eq!(messages.len(), 3);
                let prompt = messages[0]["content"].as_str().unwrap();
                assert!(prompt.contains("Before and After") && prompt.contains("systemd service"));
                assert_eq!(
                    messages[1]["content"],
                    "Before NRestarts=2 After NRestarts=4"
                );
                assert_eq!(messages[2]["content"], "Compare these restarts.");
                previous.clone_from(messages);
            } else if index == 3 {
                assert_eq!(messages.len(), 6);
                assert_eq!(&messages[..3], &previous);
                assert_eq!(messages[3]["content"], "Inspection pair received");
                let attachment = messages[4]["content"].as_str().unwrap();
                assert!(attachment.contains("Additional pair of inspections"));
                assert!(attachment.contains("Before NRestarts=4 After NRestarts=5"));
                assert_eq!(messages[5]["content"], "Has the restart count settled?");
                previous.clone_from(messages);
            } else {
                assert_eq!(messages.len(), 9);
                assert_eq!(&messages[..6], &previous);
                assert_eq!(messages[6]["content"], "Updated pair received");
                let attachment = messages[7]["content"].as_str().unwrap();
                assert!(attachment.contains("Health log 1 · Systemd unit journal"));
                assert!(attachment.contains("Before and After Windows receipt times"));
                assert!(attachment.contains("1: [Before ") && attachment.contains(", After "));
                assert!(attachment.contains("[redacted]: inspection interval entry"));
                assert!(!attachment.contains("worker"));
                assert!(!date.is_match(attachment));
                assert!(attachment.contains("[log:K:N]"));
                assert!(!attachment.contains("latest entry"));
                assert_eq!(
                    messages[8]["content"],
                    "Could this log explain the restart?"
                );
            }
            assert!(request.get("tools").is_none());
            let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
            write!(client, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    drive_mixed_gui("ssh-health-snapshot-follow-up-ui.ps1", &ssh, dir);
    service.join().unwrap();
    assert!(
        fs::read(root.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    let trace = fs::read_to_string(root.join("services-trace")).unwrap();
    assert_eq!(
        trace
            .lines()
            .filter(|line| line.starts_with("details "))
            .count(),
        6,
        "{trace}"
    );
    server.abort();
}
