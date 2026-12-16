use super::*;
use crate::{TRIAGE_RESPONSE, fixture_counting_accepts};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "runs reviewed scratchpad commands from live SSH triage and shares both outputs"]
async fn native_triage_scratchpad_runs_reviewed_commands_and_shares_both_results() {
    let transports = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, channels, server) =
        fixture_counting_accepts(false, 2, transports.clone()).await
    else {
        unreachable!()
    };
    let peer = remote.path();
    fs::write(peer.join("triage-response"), TRIAGE_RESPONSE).unwrap();
    fs::write(peer.join("keyboard-input.bin"), []).unwrap();
    fs::write(peer.join("scratchpad-exec"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = state.path().to_owned();
    fs::write(root.join("peer"), peer.to_str().unwrap()).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        root.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let provider = std::thread::spawn(move || serve(listener, &root));
    drive_mixed_gui("scratchpad-analysis-ui.ps1", &ssh, state.path());
    let listener = provider.join().unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(transports.load(Ordering::Relaxed), 1);
    // Interactive shell, triage, one stopped, two completed, one partially kept
    // and one explicitly approved repeat. Cancelling a repeat opens no channel.
    assert_eq!(channels.load(Ordering::Relaxed), 7);
    assert_eq!(
        fs::read(peer.join("scratchpad-exec")).unwrap(),
        b"vmstat 1 5\nuptime -p\ndf -h\nmpstat 1 5\ndf -h\n"
    );
    assert!(
        fs::read(peer.join("keyboard-input.bin"))
            .unwrap()
            .is_empty()
    );
    server.abort();
}

fn serve(listener: TcpListener, root: &Path) -> TcpListener {
    const SUGGESTIONS: &str = concat!(
        "~~~bash\nuptime\n~~~\n\n",
        "~~~bash\ndf -h\n~~~\n\n",
        "~~~text\nnot a command\n~~~"
    );
    // Keep the scratchpad well below the suggestions on a desktop display.
    let suggestions = SUGGESTIONS.to_owned()
        + &"\n\nCompare these readings with the baseline from the same host.".repeat(60);
    listener.set_nonblocking(true).unwrap();
    for (index, answer) in [suggestions.as_str(), "Combined results reviewed"]
        .iter()
        .enumerate()
    {
        let deadline = std::time::Instant::now() + Duration::from_secs(180);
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
        assert!(headers.contains("authorization: bearer w11term-fixture-key\r\n"));
        let payload = String::from_utf8_lossy(&body);
        for omitted in [
            "vmstat-private",
            "warning-private",
            "mpstat-private",
            "partial-private",
            "late-private",
        ] {
            assert!(
                !payload.contains(omitted),
                "unexpected {omitted} in POST {index}"
            );
        }
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3 + 3 * index);
        assert!(
            messages[1]["content"]
                .as_str()
                .unwrap()
                .contains("vmstat stdout excerpt")
        );
        assert_eq!(
            messages[2],
            json!({"role":"user","content":"What should I check?"})
        );
        if index == 1 {
            assert_eq!(
                messages[3],
                json!({"role":"assistant","content":suggestions})
            );
            assert_eq!(messages[4]["role"], "user");
            let evidence = messages[4]["content"].as_str().unwrap();
            for expected in [
                "uptime -p",
                "uptime-result",
                "df -h",
                "disk-result",
                "disk-warning",
                "exit 7",
            ] {
                assert!(evidence.contains(expected), "missing {expected}");
            }
            assert!(!evidence.contains("not a command"));
            // The original triage report references both sampling tools. Only the
            // completed commands should be present in the new attachment.
            assert!(!evidence.contains("vmstat 1 5"));
            assert!(!evidence.contains("mpstat 1 5"));
            assert!(!evidence.contains("Partial output"));
            assert_eq!(
                messages[5],
                json!({"role":"user","content":"What do both results mean?"})
            );
        }
        let reply = json!({"model":"fixture/model","choices":[{"message":{"content":answer},"finish_reason":"stop"}]})
            .to_string();
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
    }
    listener
}
