use super::*;

#[test]
#[ignore = "compares two edited local text files and saves only reviewed differences without sending"]
fn native_diagnostic_text_compares_edited_files() {
    run_output_ui("diagnostic-text-ui.ps1", |listener, root| {
        fs::write(root.join("compare"), []).unwrap();
        listener.set_nonblocking(true).unwrap();
        listener
    });
}

#[test]
#[ignore = "opens local UTF-8 diagnostics, stages selected lines and checks that nothing is sent"]
fn native_diagnostic_text_only_stages_reviewed_evidence() {
    run_output_ui("diagnostic-text-ui.ps1", |listener, _| {
        listener.set_nonblocking(true).unwrap();
        listener
    });
}

#[test]
#[ignore = "imports a selected Open Terminal command's output into a native analysis draft"]
fn native_open_terminal_output_imports_only_edited_evidence_without_sending() {
    run_output_ui("open-terminal-output-ui.ps1", serve);
}

#[test]
#[ignore = "compares any two of three edited Open Terminal results without rereading or sending them"]
fn native_open_terminal_compares_only_kept_text_before_staging() {
    run_output_ui("open-terminal-compare-ui.ps1", |listener, root| {
        serve_kept_outputs(listener, root, true)
    });
}

#[test]
#[ignore = "stages a checked Open Terminal result without the other edited copy"]
fn native_open_terminal_stages_only_checked_outputs() {
    run_output_ui("open-terminal-compare-ui.ps1", |listener, root| {
        fs::write(root.join("stage-selection"), []).unwrap();
        serve_kept_outputs(listener, root, false)
    });
}

fn serve_kept_outputs(listener: TcpListener, root: &Path, compare: bool) -> TcpListener {
    let first = json!({"id":"a","command":"private-first","status":"completed","exit_code":0});
    let second = json!({"id":"b","command":"private-second","status":"completed","exit_code":0});
    let third = json!({"id":"c","command":"private-third","status":"completed","exit_code":0});
    let output = |mut row: Value| {
        row["output"] = json!([{"type":"stdout","data":"private-original"}]);
        row["next_offset"] = json!(1);
        row["truncated"] = json!(false);
        row
    };
    let mut requests = vec![
        ("list", "/lab/execute", json!([first, second, third])),
        (
            "first",
            "/lab/execute/a/status?wait=0&tail=100",
            output(first),
        ),
        (
            "second",
            "/lab/execute/b/status?wait=0&tail=100",
            output(second),
        ),
    ];
    if compare {
        requests.push((
            "third",
            "/lab/execute/c/status?wait=0&tail=100",
            output(third),
        ));
    }
    serve_requests(listener, root, requests)
}

#[test]
#[ignore = "finds edited Open Terminal lines and stages just the preview without a model request"]
fn native_open_terminal_find_stages_only_matching_edited_lines() {
    run_output_ui("open-terminal-find-ui.ps1", |listener, root| {
        let command = json!({
            "id":"process-1", "command":"private-command", "status":"completed",
            "exit_code":0, "log_path":"/private/log-file"
        });
        let mut result = command.clone();
        // Neither end of a 16 KiB excerpt can contain the two edited lines.
        let text = format!(
            "{}Fault private-original\nfirst context\ndivider\nsecond context\nrecovery unknown\n{}",
            "unrelated startup counters\n".repeat(640),
            "unrelated cleanup counters\n".repeat(640)
        );
        result["output"] = json!([{"type":"stdout","data":text}]);
        result["next_offset"] = json!(1);
        result["truncated"] = json!(false);
        let second = json!({
            "id":"process-2","command":"approved check","status":"completed","exit_code":0
        });
        let mut next = second.clone();
        next["next_offset"] = json!(1);
        next["truncated"] = json!(false);
        next["output"] = json!([{"type":"stdout","data":"second private-original"}]);
        let second_path = "/lab/execute/process-2/status?wait=0&tail=100";
        serve_requests(
            listener,
            root,
            [
                ("list", "/lab/execute", json!([command, second])),
                (
                    "read",
                    "/lab/execute/process-1/status?wait=0&tail=100",
                    result,
                ),
                ("reorder", "/lab/execute", json!([second, command])),
                ("second", second_path, next.clone()),
                ("reread", second_path, next),
            ],
        )
    });
}

fn run_output_ui(script: &str, serve: fn(TcpListener, &Path) -> TcpListener) {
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
    super::super::drive_gui(script, dir.path());
    // OpenRouter also points at this fixture. Even a late submission or
    // another status poll would leave a connection queued after GUI exit.
    let listener = service.join().unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

fn serve(listener: TcpListener, root: &Path) -> TcpListener {
    let command = json!({
        "id":"process-1", "command":"private-command", "status":"completed",
        "exit_code":0, "log_path":"/private/log-file"
    });
    // The desired run is on the third page. Each search term rules out
    // other rows that would match on command, status or exit alone.
    let mut commands: Vec<_> = (1..=27)
        .map(|n| {
            json!({
                "id":format!("fixture-{n}"), "command":format!("fixture-check-{n}"),
                "status":"completed", "exit_code":0
            })
        })
        .collect();
    let live = json!({
        "id":"live", "command":"private-command-live", "status":"running", "exit_code":null
    });
    commands.extend([
        live.clone(),
        json!({"id":"old", "command":"private-command-old", "status":"completed", "exit_code":7}),
        command.clone(),
    ]);
    let live_output = |text: &str| {
        let mut result = live.clone();
        result["output"] = json!([{"type":"stdout","data":text}]);
        result["next_offset"] = json!(1);
        result["truncated"] = json!(false);
        result
    };
    let mut finished = live_output("live final");
    finished["status"] = json!("failed");
    finished["exit_code"] = json!(1);
    let output = |prefix: &str| {
        let mut result = command.clone();
        result["output"] = json!([
            {"type":"stdout","data":prefix},
            {"type":"stderr","data":"sample"}
        ]);
        result["next_offset"] = json!(2);
        result["truncated"] = json!(false);
        result
    };
    // Return identical chunks on both reads. Only the user-selected input
    // limit changes before retry, then refresh changes just the exit status.
    let large = format!("{}\n", "x".repeat(127)).repeat(2400);
    let original = output(&format!("large-result-start\n{large}original "));
    let mut running = original.clone();
    running["status"] = json!("running");
    running["exit_code"] = json!(null);
    // The last refresh spans both sides of the 16 KiB analysis limit.
    // Keep distinct markers at either end to catch prefix/tail confusion.
    let readings: String = (1..=400)
        .map(|n| format!("interval={n:03} cpu=2.00% memory=6528MiB io_wait=0.01%\n"))
        .collect();
    let latest = output(&format!("full-only-prefix\n{readings}latest "));
    let live_status = "/lab/execute/live/status?wait=0&tail=100";
    let status = "/lab/execute/process-1/status?wait=0&tail=100";
    serve_requests(
        listener,
        root,
        [
            ("list", "/lab/execute", json!(commands)),
            ("read-live", live_status, live_output("live initial")),
            ("follow", live_status, live_output("live intermediate")),
            ("follow", live_status, finished),
            ("read", status, running.clone()),
            ("retry-read", status, running),
            ("refresh-same", status, original),
            ("refresh-keep", status, output("changed ")),
            ("refresh-replace", status, latest),
        ],
    )
}

fn serve_requests(
    listener: TcpListener,
    root: &Path,
    requests: impl IntoIterator<Item = (&'static str, &'static str, Value)>,
) -> TcpListener {
    listener.set_nonblocking(true).unwrap();
    for (action, path, reply) in requests {
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let mut client = loop {
            match listener.accept() {
                Ok((client, _)) => break client,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(std::time::Instant::now() < deadline, "missing {action}");
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => panic!("{e}"),
            }
        };
        assert!(root.join(action).is_file(), "unexpected {action} request");
        client.set_nonblocking(false).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, headers, body) = receive(&mut client);
        assert_eq!(method, format!("GET {path} HTTP/1.1"));
        assert!(body.is_empty());
        assert!(headers.contains("authorization: bearer terminal-only-key\r\n"));
        assert!(headers.contains("x-session-id: session-123\r\n"));
        assert!(!headers.contains("router-only-key") && !headers.contains("w11term-fixture-key"));
        if action == "follow" && reply["status"] == "failed" {
            // A slow UIA client must still be able to inspect the running preview.
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while !root.join("follow-observed").is_file() {
                assert!(std::time::Instant::now() < until, "missing running preview");
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        let reply = reply.to_string();
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
    }
    listener
}
