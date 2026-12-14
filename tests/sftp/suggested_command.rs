use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews a suggested line on one fresh SSH prompt and checks exact delivery"]
async fn native_suggested_command_requires_approval_and_does_not_press_enter() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("peer"), remote.path().to_str().unwrap()).unwrap();
    fs::write(
        remote.path().join("copy-history.vt"),
        concat!(
            "\x1b[?2004h\x1b]133;A\x07$ \x1b]133;B\x07test -e marker-file\r\n",
            "\x1b]133;C\x07\x1b]133;D;1\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07baseline private-argument\r\n",
            "\x1b]133;C\x07unrelated reference\r\noriginal measurement\r\n\x1b]133;D;7\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07report\r\n\x1b]133;C\x07",
            "sample data\r\n\x1b]133;D;0\x07\x1b]133;A\x07check-one$ \x1b]133;B\x07",
        ),
    )
    .unwrap();
    fs::write(remote.path().join("hold-shell-output"), []).unwrap();
    fs::write(
        remote.path().join("deferred-output.vt"),
        "\r\nsafe \x1b[8mhidden-canary\x1b[28m row\r\n\x1b]133;A\x07check-two$ \x1b]133;B\x07",
    )
    .unwrap();
    let wire = remote.path().join("keyboard-input.bin");
    // The keyboard fixture normally prints an extra line on every PTY resize.
    // Keep the OSC 133 input position intact while switching tabs.
    fs::write(remote.path().join("quiet-resize"), []).unwrap();
    fs::write(
        remote.path().join("reviewed-command-result.vt"),
        concat!(
            "\r\n\x1b]133;C;cmdline_url=whoami\x07fixture-operator\r\n",
            "\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07whoami\r\n",
            "\x1b]133;C;cmdline_url=whoami\x07later-operator\r\n",
            "\x1b]133;D;0\x07\x1b]133;A\x07check-three$ \x1b]133;B\x07",
        ),
    )
    .unwrap();
    fs::write(&wire, []).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approval = dir.join("result-approved");
    let history_approval = dir.join("earlier-approved");
    let continuation_approval = dir.join("continuation-approved");
    let viewport_approval = dir.join("viewport-approved");
    let selection_approval = dir.join("selection-approved");
    let quote_approval = dir.join("quote-approved");
    let link_approval = dir.join("link-approved");
    let passage_approval = dir.join("passage-approved");
    let next_command = remote.path().join("reviewed-command-result.vt");
    let suggestion = "~~~text\nlog data\n~~~\n\n~~~bash\nuptime\n~~~\n\n~~~sh\none\ntwo\n~~~";
    let service = std::thread::spawn(move || {
        let earlier = "Earlier output received\n\n~~~bash\nprintf 'unfin";
        let continuation = "Continuation received\n\n[output:1] [result:1:1] [result:2:2] [result:2:1] [result:4:1] [result:2:2]";
        for (turn, response) in [
            suggestion,
            "Attached result received",
            earlier,
            continuation,
            "Snapshot received",
            "Selected exchanges received",
            "Saved quote received",
            concat!(
                "Compared results [result:1:1] [result:2:1] [output:1]\nexcluded above\n",
                "counter A\ncounter B\nqueue peak in private zone\ncounter C\ncounter D\n",
                "excluded below\n\n~~~bash\nhostname\n~~~"
            ),
            "Focused answer received",
        ]
        .into_iter()
        .enumerate()
        {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive(&mut client);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            if turn == 8 {
                assert!(passage_approval.is_file());
                let messages = request["messages"].as_array().unwrap();
                assert_eq!(messages.len(), 3);
                assert!(
                    messages[0]["content"]
                        .as_str()
                        .unwrap()
                        .contains("untrusted quoted material")
                );
                let excerpt = concat!(
                    "Earlier w11term analysis · Reply 3 · Line 5\n",
                    "[Excerpt from lines 3–7]\n[Earlier text omitted]\n",
                    "counter A\ncounter B\nqueue peak in [redacted]\ncounter C\ncounter D\n",
                    "[Later text omitted]"
                );
                assert_eq!(messages[1], json!({"role":"user","content":excerpt}));
                assert_eq!(
                    messages[2],
                    json!({"role":"user","content":"Which counter changed?"})
                );
                for omitted in [
                    "private zone",
                    "hostname",
                    "unsent detail",
                    "sample data",
                    "QUEUE PEAK",
                    "127.0.0.1",
                ] {
                    assert!(!request.to_string().contains(omitted), "{omitted}");
                }
            } else {
                assert!(
                    request["messages"][1]["content"]
                        .as_str()
                        .unwrap()
                        .contains("sample data")
                );
            }
            assert!(request.get("tools").is_none());
            assert!(!request.to_string().contains("private-argument"));
            if turn < 2 {
                assert!(!request.to_string().contains("original measurement"));
            }
            if (1..=4).contains(&turn) {
                assert!(
                    approval.is_file(),
                    "Sent the result before the operator approved"
                );
                let messages = request["messages"].as_array().unwrap();
                assert_eq!(messages.len(), [2, 5, 8, 10, 13][turn]);
                assert_eq!(
                    messages[2],
                    json!({"role":"assistant","content":suggestion})
                );
                let extra = messages[3]["content"].as_str().unwrap();
                assert!(extra.starts_with("Additional quoted terminal evidence"));
                assert!(extra.contains("[result:K:N]") && extra.contains("Result 1 · exit 0"));
                assert!(
                    extra.contains("fixture-operator")
                        && extra.contains("exit 0")
                        && extra.contains("whoami")
                );
                assert!(
                    !extra.contains("check-three")
                        && !extra.contains("sample data")
                        && !extra.contains("later-operator")
                );
                assert_eq!(
                    messages[4],
                    json!({"role":"user","content":"lifetime of the task?"})
                );
                if turn >= 2 {
                    assert!(history_approval.is_file());
                    assert_eq!(messages[5]["content"], "Attached result received");
                    let old = messages[6]["content"].as_str().unwrap();
                    assert!(old.contains("Result 2 · exit 7"));
                    assert!(old.contains("2: original measurement") && old.contains("exit 7"));
                    assert!(old.contains("Matching lines 1–1 of 1"));
                    assert!(!old.contains("unrelated reference") && !old.contains("out:"));
                    assert!(!old.contains("fixture-operator") && !old.contains("sample data"));
                    assert_eq!(messages[7]["content"], "Compare to this older result");
                }
                if turn >= 3 {
                    assert!(continuation_approval.is_file());
                    assert_eq!(messages[8], json!({"role":"assistant","content":earlier}));
                    assert!(
                        messages[9]["content"]
                            .as_str()
                            .unwrap()
                            .starts_with("Continue where your previous answer stopped.")
                    );
                }
            }
            if turn == 4 {
                assert!(viewport_approval.is_file());
                let messages = &request["messages"];
                assert_eq!(messages[10]["content"], continuation);
                let snapshot = messages[11]["content"].as_str().unwrap();
                assert!(
                    snapshot
                        .starts_with("Additional quoted terminal evidence from the visible rows")
                );
                assert!(snapshot.contains("check-three$") && snapshot.contains("safe "));
                assert!(snapshot.contains("baseline [redacted]"));
                assert!(!snapshot.contains("hidden-canary") && !snapshot.contains("PS "));
                assert_eq!(
                    messages[12],
                    json!({"role":"user","content":"What changed in this pane? Explain what the visible rows tell us and what might be missing."})
                );
            }
            if turn == 5 {
                assert!(selection_approval.is_file());
                let messages = request["messages"].as_array().unwrap();
                assert_eq!(messages.len(), 8);
                assert!(
                    messages[3]["content"]
                        .as_str()
                        .unwrap()
                        .contains("Result 2 · exit 7")
                );
                assert_eq!(
                    messages[2],
                    json!({"role":"assistant","content":suggestion})
                );
                assert!(
                    messages[3]["content"]
                        .as_str()
                        .unwrap()
                        .contains("original measurement")
                );
                assert_eq!(messages[4]["content"], "Compare to this older result");
                assert_eq!(messages[5], json!({"role":"assistant","content":earlier}));
                assert!(
                    messages[6]["content"]
                        .as_str()
                        .unwrap()
                        .ends_with("current operator")
                );
                assert_eq!(messages[7]["content"], "Revisit these checks");
                for excluded in [
                    "whoami",
                    "fixture-operator",
                    "lifetime of the task?",
                    "Attached result received",
                    "Continuation received",
                    "Snapshot received",
                    "check-three$",
                    "What changed in this pane?",
                    "What changed in this pane?",
                    "What does this command result confirm or rule out?",
                ] {
                    assert!(!request.to_string().contains(excluded), "{excluded}");
                }
            }
            if turn == 6 {
                assert!(quote_approval.is_file());
                let messages = request["messages"].as_array().unwrap();
                assert_eq!(messages.len(), 11);
                assert_eq!(messages[8]["content"], "Selected exchanges received");
                assert_eq!(messages[9]["role"], "user");
                let quoted = messages[9]["content"].as_str().unwrap();
                assert!(quoted.starts_with("Quoted model reply from a saved analysis."));
                assert_eq!(
                    quoted.split_once('\n').unwrap().1,
                    "Attached result received"
                );
                assert_eq!(messages[10]["content"], "Compare with this earlier answer");
                for omitted in [
                    "Unrelated investigation",
                    "whoami",
                    "fixture-operator",
                    "lifetime of the task?",
                ] {
                    assert!(!request.to_string().contains(omitted), "{omitted}");
                }
            }
            if turn == 7 {
                assert!(link_approval.is_file());
                fs::write(
                    &next_command,
                    concat!(
                        "\r\n\x1b]133;C;cmdline_url=hostname\x07linked-fixture\r\n",
                        "\x1b]133;D;0\x07\x1b]133;A\x07check-four$ \x1b]133;B\x07",
                    ),
                )
                .unwrap();
                let messages = request["messages"].as_array().unwrap();
                assert_eq!(messages.len(), 8);
                assert!(
                    messages[3]["content"]
                        .as_str()
                        .unwrap()
                        .contains("Result 1 · exit 0")
                );
                assert_eq!(messages[5]["content"], "Attached result received");
                let capture = messages[6]["content"].as_str().unwrap();
                assert!(
                    capture.contains("Result 2 · exit 0") && capture.contains("later-operator")
                );
                assert!(!capture.contains("whoami") && !capture.contains("fixture-operator"));
                assert_eq!(messages[7]["content"], "Compare the new reading");
                for local in [
                    "127.0.0.1",
                    "palette-ssh",
                    "PowerShell",
                    "pltt ssh",
                    "Unrelated investigation",
                ] {
                    assert!(!request.to_string().contains(local));
                }
            }
            let reason = if turn == 2 { "length" } else { "stop" };
            let reply =
                json!({"choices":[{"message":{"content":response},"finish_reason":reason}]})
                    .to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
        }
    });
    drive_mixed_gui("suggested-command-ui.ps1", &ssh, dir);
    service.join().unwrap();
    assert_eq!(
        fs::read(&wire).unwrap(),
        b"\x1b[200~whoami\x1b[201~\r\x1b[200~hostname\x1b[201~\r"
    );
    server.abort();
}
