use std::{sync::Arc, time::Duration};
use w11term::{
    control::{Pane, Registry, Request},
    options::Source,
    session::{Command, Session},
};

// The named control pipe is shared by the tests in this process.
static CONTROL_PIPE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test(start_paused = true)]
async fn timed_out_running_output_wait_closes_its_reader_and_prunes_the_worker() {
    let registry = Registry::default();
    let (input, mut worker) = tokio::sync::mpsc::unbounded_channel();
    registry.replace([Pane {
        id: 3,
        tab_id: 1,
        tab_title: None,
        pane_name: None,
        label: "background".into(),
        active: false,
        visible: false,
        read_only: true,
        capture: None,
        input,
    }]);
    let wait = registry.execute(
        Request::WaitRunningOutput {
            pane: 3,
            start_token: 25.try_into().unwrap(),
            pattern: "ready [ok]".into(),
            regex: false,
            match_case: false,
            timeout_seconds: 1,
        },
        Arc::new(|_, _, _| anyhow::bail!("unexpected screen capture")),
    );
    let verify = async {
        let Some(Command::WaitRunningOutput {
            start_token,
            pattern,
            reply,
        }) = worker.recv().await
        else {
            panic!("expected a running output wait");
        };
        assert_eq!(start_token, 25);
        assert!(pattern.is_match("READY [ok]"));
        assert!(!pattern.is_match("ready o"));
        assert!(!reply.is_closed());
        assert!(matches!(
            worker.recv().await,
            Some(Command::PruneCommandWaits)
        ));
        assert!(reply.is_closed());
    };
    let (result, ()) = tokio::join!(wait, verify);
    assert!(result.unwrap_err().to_string().contains("timed out"));
}

#[tokio::test(start_paused = true)]
async fn scrollback_search_reports_every_window_and_distinguishes_an_unavailable_pane() {
    let registry = Registry::window(10, None);
    let second_window = registry.register_window(20, None).unwrap();
    let (stalled, mut pending) = tokio::sync::mpsc::unbounded_channel();
    let (ready, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let (closed, receiver) = tokio::sync::mpsc::unbounded_channel();
    drop(receiver);
    let pane = |id, input| Pane {
        id,
        tab_id: id + 100,
        tab_title: None,
        pane_name: None,
        label: format!("pane {id}"),
        active: false,
        visible: false,
        read_only: true,
        capture: None,
        input,
    };
    // Occupy every scan slot. Their timeouts must leave room for the
    // healthy pane in the second window before the overall deadline.
    registry.replace([
        pane(1, stalled.clone()),
        pane(2, stalled.clone()),
        pane(3, stalled.clone()),
        pane(4, stalled),
        pane(7, closed),
    ]);
    second_window.replace([pane(5, ready)]);
    let worker = tokio::spawn(async move {
        let Some(Command::SearchPreview { query, reply }) = requests.recv().await else {
            panic!("expected a read-only search")
        };
        assert_eq!(query.text(), "missing");
        reply.send(Default::default()).unwrap();
    });
    let capture: w11term::control::CapturePng =
        Arc::new(|_, _, _| anyhow::bail!("unexpected capture"));
    let request = |pane, all_panes| Request::FindText {
        pattern: "missing".into(),
        pane,
        all_panes,
        newest_first: false,
        context: None,
        occurrence: None,
        offset: None,
        limit: None,
        regex: false,
        match_case: false,
        whole_word: false,
    };
    let result = registry
        .execute(request(None, true), capture.clone())
        .await
        .unwrap();
    worker.await.unwrap();
    let rows = result["panes"].as_array().unwrap();
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0]["pane"], 1);
    assert_eq!(rows[0]["window_id"], 10);
    assert!(rows[0]["error"].as_str().unwrap().contains("timed out"));
    assert!(rows[0].get("count").is_none());
    let Some(Command::SearchPreview { reply, .. }) = pending.recv().await else {
        panic!("missing stalled request")
    };
    assert!(reply.is_closed(), "timed out scan must see cancellation");
    assert_eq!(
        rows[4],
        serde_json::json!({"pane":5,"tab_id":105,"window_id":20,"count":0,"truncated":false,"first":null})
    );
    assert_eq!(rows[5]["pane"], 7);
    assert!(rows[5]["error"].as_str().unwrap().contains("closed"));
    for (filter, all, expected) in [
        (Some(7), false, "closed"),
        (Some(99), false, "unknown pane"),
        (None, false, "select"),
        (Some(4), true, "select"),
    ] {
        let error = registry
            .execute(request(filter, all), capture.clone())
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scrollback_regex_is_case_configurable_and_reports_incomplete_results() {
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("regex.vt");
    std::fs::write(
        &path,
        format!(
            "{}\r\nApp-78\r\napp-79\r\nuser=\x1b[8msecret\x1b[28m done\r\nsearch-ready",
            "z".repeat(66_000)
        ),
    )
    .unwrap();
    let session = Session::start(Source::Replay(path));
    let registry = Registry::default();
    registry.replace([Pane {
        id: 1,
        tab_id: 10,
        tab_title: None,
        pane_name: None,
        label: "replay".into(),
        active: false,
        visible: false,
        read_only: true,
        capture: None,
        input: session.input.clone(),
    }]);
    let capture: w11term::control::CapturePng = Arc::new(|_, _, _| anyhow::bail!("unused"));
    registry
        .execute(
            Request::WaitForText {
                pane: 1,
                pattern: "search-ready".into(),
                regex: false,
                connection_generation: None,
                after_frame: None,
                screenshot_path: None,
                timeout_seconds: 5,
            },
            capture.clone(),
        )
        .await
        .unwrap();
    let find = |pattern: &str, regex, match_case, whole_word| {
        registry.execute(
            Request::FindText {
                pane: Some(1),
                all_panes: false,
                newest_first: false,
                context: None,
                pattern: pattern.into(),
                occurrence: None,
                offset: None,
                limit: None,
                regex,
                match_case,
                whole_word,
            },
            capture.clone(),
        )
    };
    let insensitive = find(r"App-\d+", true, false, false).await.unwrap();
    assert_eq!(insensitive["panes"][0]["count"], 2);
    assert_eq!(insensitive["panes"][0]["incomplete"], true);
    assert!(insensitive["panes"][0].get("occurrence").is_none());
    assert!(insensitive["panes"][0].get("matches").is_none());
    assert!(insensitive["panes"][0].get("next_offset").is_none());
    assert!(insensitive["panes"][0].get("context").is_none());
    let page = |offset, limit, newest_first| {
        registry.execute(
            Request::FindText {
                pane: Some(1),
                all_panes: false,
                newest_first,
                context: Some(1),
                pattern: r"App-\d+".into(),
                occurrence: None,
                offset: Some(offset),
                limit: Some(limit),
                regex: true,
                match_case: false,
                whole_word: true,
            },
            capture.clone(),
        )
    };
    let first = page(0, 1, false).await.unwrap();
    let row = &first["panes"][0];
    assert_eq!(row["count"], 2);
    assert_eq!(row["incomplete"], true);
    assert_eq!(row["matches"][0]["match"], "App-78");
    assert_eq!(row["next_offset"], 1);
    let last = page(1, 64, false).await.unwrap();
    let row = &last["panes"][0];
    assert_eq!(row["first"], insensitive["panes"][0]["first"]);
    assert_eq!(row["matches"].as_array().unwrap().len(), 1);
    assert_eq!(row["matches"][0]["number"], 2);
    assert_eq!(row["matches"][0]["match"], "app-79");
    assert!(row.get("next_offset").unwrap().is_null());
    let past = page(2, 2, false).await.unwrap();
    assert_eq!(past["panes"][0]["matches"], serde_json::json!([]));
    assert_eq!(past["panes"][0]["context"], serde_json::json!([]));
    assert!(past["panes"][0]["next_offset"].is_null());
    assert!(page(0, 65, false).await.is_err());
    assert!(page(usize::MAX, 1, false).await.is_err());
    let newest = page(0, 1, true).await.unwrap();
    let row = &newest["panes"][0];
    assert_eq!(row["newest_first"], true);
    assert_eq!(row["incomplete"], true);
    assert_eq!(row["first"]["excerpt"], "app-79");
    assert_eq!(row["context"][0]["text"], "App-78");
    assert_eq!(row["context"][1]["text"], "app-79");
    assert_eq!(row["context"][1]["occurrences"], serde_json::json!([1]));
    assert_eq!(row["context"][2]["text"], "user=       done");
    assert_eq!(row["matches"][0]["match"], "app-79");
    assert_eq!(row["next_offset"], 1);
    let older = page(1, 1, true).await.unwrap();
    assert_eq!(older["panes"][0]["matches"][0]["match"], "App-78");
    assert_eq!(older["panes"][0]["matches"][0]["number"], 2);
    assert!(older["panes"][0]["next_offset"].is_null());
    for (number, expected) in [
        (1, Some("App-78")),
        (2, Some("app-79")),
        (3, None),
        (0, None),
        (10_001, None),
    ] {
        let result = registry
            .execute(
                Request::FindText {
                    pane: Some(1),
                    all_panes: false,
                    newest_first: false,
                    context: Some(0),
                    pattern: r"App-\d+".into(),
                    occurrence: Some(number),
                    offset: None,
                    limit: None,
                    regex: true,
                    match_case: false,
                    whole_word: true,
                },
                capture.clone(),
            )
            .await;
        if number == 0 || number > 10_000 {
            assert!(result.unwrap_err().to_string().contains("occurrence"));
            continue;
        }
        let result = result.unwrap();
        let row = &result["panes"][0];
        assert_eq!(row["first"], insensitive["panes"][0]["first"]);
        assert_eq!(row["count"], 2);
        assert_eq!(row["incomplete"], true);
        if let Some(text) = expected {
            assert_eq!(row["occurrence"]["number"], number);
            assert_eq!(row["occurrence"]["match"], text);
            assert_eq!(row["occurrence"]["excerpt"], text);
            assert_eq!(row["occurrence"]["column"], 0);
        } else {
            assert!(row.get("occurrence").unwrap().is_null());
        }
    }
    for (pattern, regex) in [("App-7", false), (r"App-\d", true)] {
        let substring = find(pattern, regex, false, false).await.unwrap();
        assert_eq!(substring["panes"][0]["count"], 2);
        let words = find(pattern, regex, false, true).await.unwrap();
        assert_eq!(words["panes"][0]["count"], 0);
    }
    for regex in [false, true] {
        let hidden = find("secret", regex, false, false).await.unwrap();
        assert_eq!(hidden["panes"][0]["count"], 0);
    }
    let masked = find("user=.*done", true, false, false).await.unwrap();
    assert_eq!(masked["panes"][0]["first"]["excerpt"], "user=       done");
    let exact = find("APP-78", false, false, true).await.unwrap();
    assert_eq!(exact["panes"][0]["count"], 1);
    let sensitive = find(r"App-\d+", true, true, false).await.unwrap();
    assert_eq!(sensitive["panes"][0]["count"], 1);
    assert_eq!(sensitive["panes"][0]["first"]["excerpt"], "App-78");
    let literal = find("APP-78", false, true, false).await.unwrap();
    assert_eq!(literal["panes"][0]["count"], 0);
    assert!(literal["panes"][0].get("incomplete").is_none());
    let invalid = find("[", true, false, false).await.unwrap_err();
    assert!(invalid.to_string().contains("invalid regular expression"));
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wait_is_event_driven_matches_live_screen_during_scrollback_and_times_out() {
    let session = Session::start(Source::Demo);
    let registry = Registry::default();
    registry.replace([Pane {
        id: 1,
        tab_id: 10,
        tab_title: None,
        pane_name: None,
        label: "lab".into(),
        active: false,
        visible: false,
        read_only: false,
        capture: None,
        input: session.input.clone(),
    }]);
    let capture: w11term::control::CapturePng = Arc::new(|_, _, _| anyhow::bail!("unused"));
    let wait = |pattern: &str, regex| {
        registry.execute(
            Request::WaitForText {
                pane: 1,
                pattern: pattern.into(),
                regex,
                connection_generation: None,
                after_frame: None,
                screenshot_path: None,
                timeout_seconds: 1,
            },
            capture.clone(),
        )
    };
    session.input.send(Command::Text("ready".into())).unwrap();
    wait("ready", false).await.unwrap();
    let generation = session.frames.load().generation;
    assert!(
        wait("no such text", false)
            .await
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    assert!(
        session.frames.load().generation <= generation + 2,
        "wait-for-text caused polling captures"
    );
    session
        .input
        .send(Command::Text(
            (0..40).map(|n| format!("line{n}\r")).collect(),
        ))
        .unwrap();
    session.input.send(Command::Scroll(1000)).unwrap();
    session.input.send(Command::Text("fps=144".into())).unwrap();
    session.input.send(Command::Scroll(1000)).unwrap();
    let result = wait(r"fps=\d+", true).await.unwrap();
    assert!(result["text"].as_str().unwrap().contains("fps=144"));
    assert!(
        wait("[", true)
            .await
            .unwrap_err()
            .to_string()
            .contains("invalid regular expression")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn saturated_long_polls_preserve_other_commands_and_release_abandoned_waits() {
    let _control_pipe = CONTROL_PIPE.lock().await;
    let _ = env_logger::try_init();
    let session = Session::start(Source::Demo);
    let registry = Registry::default();
    registry.replace([Pane {
        id: 1,
        tab_id: 10,
        tab_title: None,
        pane_name: None,
        label: "lab".into(),
        active: false,
        visible: false,
        read_only: false,
        capture: None,
        input: session.input.clone(),
    }]);
    let (output_lookups, mut pending_output) = tokio::sync::mpsc::unbounded_channel();
    registry.set_ui(move |request| {
        let w11term::control::UiRequest::ReadSshGroupOutput { reply, .. } = request else {
            panic!("expected an SSH group transcript lookup");
        };
        output_lookups.send(reply).unwrap();
    });
    let discovery = tempfile::tempdir().unwrap();
    let _server = w11term::control::Server::start_in_directory(
        registry,
        |_, _, _| anyhow::bail!("unused"),
        discovery.path().into(),
    )
    .unwrap();
    let pid = Some(std::process::id());
    let (replies, mut results) = tokio::sync::mpsc::unbounded_channel();
    let wait = |pattern: &str| Request::WaitForText {
        pane: 1,
        pattern: pattern.into(),
        regex: false,
        connection_generation: None,
        after_frame: None,
        screenshot_path: None,
        timeout_seconds: 60,
    };
    let mut clients: Vec<_> = (0..17)
        .map(|index| {
            let replies = replies.clone();
            let request = wait("capacity-marker");
            tokio::spawn(async move {
                let result = w11term::control::call(pid, &request).await.unwrap();
                replies.send((index, result)).unwrap();
            })
        })
        .collect();
    let (busy_client, busy) = tokio::time::timeout(Duration::from_secs(3), results.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(!busy.ok && busy.error.unwrap().starts_with("busy:"));
    assert!(
        w11term::control::call(pid, &Request::List)
            .await
            .unwrap()
            .ok
    );
    assert!(
        w11term::control::call(pid, &Request::GetText { pane: 1 })
            .await
            .unwrap()
            .ok
    );
    use base64::Engine;
    let input_reply = w11term::control::call(
        pid,
        &Request::SendText {
            pane: 1,
            data_base64: base64::engine::general_purpose::STANDARD.encode(b"capacity-marker"),
            no_paste: true,
            connection_generation: None,
        },
    )
    .await
    .unwrap();
    assert!(!input_reply.ok && !input_reply.error.unwrap().starts_with("busy:")); // Demo has no SSH channel.
    let abandoned = (busy_client + 1) % clients.len();
    clients[abandoned].abort();
    assert!((&mut clients[abandoned]).await.unwrap_err().is_cancelled());
    session
        .input
        .send(Command::Text("replacement-marker/".into()))
        .unwrap();
    let replacement = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let reply = w11term::control::call(pid, &wait("replacement-marker"))
                .await
                .unwrap();
            if !reply
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("busy:"))
            {
                break reply;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the disconnected client's wait slot should be available again");
    assert!(replacement.ok, "{:?}", replacement.error);

    session
        .input
        .send(Command::Text("capacity-marker".into()))
        .unwrap();
    for _ in 0..15 {
        let (client, result) = tokio::time::timeout(Duration::from_secs(3), results.recv())
            .await
            .unwrap()
            .unwrap();
        assert_ne!(client, abandoned);
        assert!(result.ok, "{:?}", result.error);
    }

    let start_follower = || {
        tokio::spawn(async move {
            let request = Request::FollowSshGroupOutput {
                window_id: 1,
                tab_id: 10,
                run_id: 1,
                pane: None,
                after_line: None,
                timeout_seconds: 60,
            };
            w11term::control::follow(pid, &request, |reply| {
                assert_eq!(reply.result.as_ref().unwrap()["kind"], "settled");
                Ok(())
            })
            .await
        })
    };
    let follower = start_follower();
    let mut lookup = tokio::time::timeout(Duration::from_secs(3), pending_output.recv())
        .await
        .unwrap()
        .unwrap();
    follower.abort();
    assert!(follower.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(3), lookup.closed())
        .await
        .expect("disconnect should cancel the follower before the GUI replies");

    let follower = start_follower();
    let lookup = tokio::time::timeout(Duration::from_secs(3), pending_output.recv())
        .await
        .unwrap()
        .unwrap();
    lookup
        .send(Ok(w11term::control::SshGroupOutput {
            output: w11term::events::GroupTranscriptOutput {
                history: Default::default(),
                evicted_through: 0,
                latest_line: 0,
                settled: true,
                incoming: None,
            },
            hosts: Default::default(),
            retained: None,
        }))
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(3), follower)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sftp_folder_waits_preserve_list_and_cancel_abandoned_worker_jobs() {
    use std::fs::File;
    use w11term::{
        control::{SftpFolderReference, SftpFolderSelection, call},
        sftp::{
            FolderInventory, FolderOrigin, Operation,
            folder_check::{Criteria, write_policy},
            write_folder_reference,
        },
        ssh::{VerifiedSshAuthentication, VerifiedSshPeer, VerifiedSshRoute},
    };

    let _control_pipe = CONTROL_PIPE.lock().await;
    let timeout = Duration::from_secs(5);
    let session = Session::start(Source::Demo);
    let (reply, modes) = tokio::sync::oneshot::channel();
    session.input.send(Command::ReadModes(reply)).unwrap();
    let mut inspection = tokio::time::timeout(timeout, modes).await.unwrap().unwrap();
    inspection.connection_generation = 7;
    inspection.ssh = Some(Arc::new(VerifiedSshRoute {
        destination: VerifiedSshPeer {
            host: "folder.example".into(),
            user: "fixture".into(),
            port: 22,
            key_fingerprint: "fixture".into(),
            authentication: VerifiedSshAuthentication::None,
            host_key_alias: None,
            initial_algorithms: None,
        },
        jump_hosts: Vec::new(),
    }));
    let (input, mut worker) = tokio::sync::mpsc::unbounded_channel();
    let (captures, mut pending) = tokio::sync::mpsc::unbounded_channel();
    let demo = session.input.clone();
    tokio::spawn(async move {
        while let Some(command) = worker.recv().await {
            match command {
                Command::ReadModes(reply) => {
                    let _ = reply.send(inspection.clone());
                }
                Command::Sftp(job) => {
                    assert!(captures.send(job).is_ok());
                }
                other => demo.send(other).unwrap(),
            }
        }
    });
    let registry = Registry::default();
    registry.replace([Pane {
        id: 1,
        tab_id: 10,
        tab_title: None,
        pane_name: None,
        label: "SSH fixture".into(),
        active: true,
        visible: true,
        read_only: false,
        capture: None,
        input,
    }]);
    let state = tempfile::tempdir().unwrap();
    let _server = w11term::control::Server::start_in_directory(
        registry,
        |_, _, _| anyhow::bail!("unused"),
        state.path().join("discovery"),
    )
    .unwrap();
    let reference_file = state.path().join("baseline.w11folder");
    let policy_file = state.path().join("policy.json");
    write_folder_reference(
        File::create(&reference_file).unwrap(),
        &FolderInventory {
            root: "/baseline".into(),
            origin: FolderOrigin::Remote,
            entries: Default::default(),
            saved_source: None,
            sha256: Default::default(),
            inventory_scope: None,
        },
        Some("fixture@folder.example:22".into()),
    )
    .unwrap();
    write_policy(
        Criteria::default(),
        &mut File::create(&policy_file).unwrap(),
    )
    .unwrap();

    let select = |path: &str| SftpFolderSelection {
        pane: 1.try_into().unwrap(),
        path: path.into(),
        connection_generation: Some(7.try_into().unwrap()),
    };
    let compare = |reference, output_file| Request::CompareSftpFolders {
        reference,
        current: select("/deployment"),
        sha256_paths: Vec::new(),
        timeout_seconds: 60,
        output_file,
    };
    let pid = Some(std::process::id());
    let mut clients = tokio::task::JoinSet::new();
    let mut start = |request| {
        clients.spawn(async move { call(pid, &request).await });
    };
    // Eight outstanding requests would consume every ordinary command slot.
    for index in 0..4 {
        start(compare(
            SftpFolderReference::Live(select("/baseline")),
            state.path().join(format!("live-{index}.json")),
        ));
        start(Request::SaveSftpFolderReference {
            source: select("/baseline"),
            sha256_paths: Vec::new(),
            timeout_seconds: 60,
            output_file: state.path().join(format!("saved-{index}.w11folder")),
        });
    }
    let mut jobs = Vec::new();
    tokio::time::timeout(timeout, async {
        // Each live comparison queues two captures.
        for _ in 0..12 {
            jobs.push(pending.recv().await.expect("expected a folder capture"));
        }
    })
    .await
    .expect("folder requests should reach the SFTP worker");
    let listed = tokio::time::timeout(timeout, call(pid, &Request::List))
        .await
        .expect("list should finish while folder captures wait")
        .unwrap();
    assert!(
        listed.ok,
        "list failed during folder captures: {:?}",
        listed.error
    );
    let listing = listed.result.unwrap();
    let pane = &listing["sessions"][0];
    assert_eq!(pane["id"], 1);
    assert_ne!(pane["status"], "unavailable");

    start(compare(
        SftpFolderReference::Saved {
            file: reference_file.clone(),
        },
        state.path().join("comparison.json"),
    ));
    start(Request::CheckSftpDeployment {
        reference_file,
        policy_file,
        current: select("/deployment"),
        timeout_seconds: 60,
        report_file: None,
    });
    tokio::time::timeout(timeout, async {
        for _ in 0..2 {
            jobs.push(pending.recv().await.expect("expected a baseline capture"));
        }
    })
    .await
    .expect("saved comparison and deployment check should reach the SFTP worker");
    for job in &jobs {
        assert!(matches!(
            job.operation,
            Operation::CaptureFolderComparisonSide { .. }
        ));
        assert_eq!(job.expected_generation, Some(7));
        assert!(!job.reply.is_closed());
        assert!(!job.cancel.as_ref().unwrap().is_cancelled());
    }

    clients.abort_all();
    while let Some(client) = clients.join_next().await {
        assert!(client.unwrap_err().is_cancelled());
    }
    tokio::time::timeout(timeout, async {
        for job in &mut jobs {
            job.reply.closed().await;
            // The reply and the cancellation guard can be dropped separately.
            while !job.cancel.as_ref().unwrap().is_cancelled() {
                tokio::task::yield_now().await;
            }
        }
    })
    .await
    .expect("disconnect should cancel every pending folder job before the worker replies");
}

#[tokio::test(start_paused = true)]
async fn pending_text_and_event_waits_fail_when_the_pane_closes() {
    use std::{future::poll_fn, task::Poll};

    let session = Session::start(Source::Demo);
    let registry = Registry::default();
    let (input, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    registry.replace([Pane {
        id: 1,
        tab_id: 10,
        tab_title: None,
        pane_name: None,
        label: "closing pane".into(),
        active: false,
        visible: false,
        read_only: false,
        capture: None,
        input,
    }]);
    let capture: w11term::control::CapturePng = Arc::new(|_, _, _| anyhow::bail!("unused"));
    let mut waits = [
        Request::WaitForText {
            pane: 1,
            pattern: "absent-sentinel".into(),
            regex: false,
            connection_generation: None,
            after_frame: None,
            screenshot_path: None,
            timeout_seconds: 60,
        },
        Request::Events {
            pane: 1,
            since: 0,
            kind: Some("absent-kind".into()),
            timeout_seconds: 60,
        },
    ]
    .map(|request| Box::pin(registry.execute(request, capture.clone())));

    for wait in &mut waits {
        assert!(poll_fn(|cx| Poll::Ready(wait.as_mut().poll(cx).is_pending())).await);
    }
    let Some(Command::Frames(frame_reply)) = receiver.recv().await else {
        panic!("expected a frame-store lookup");
    };
    frame_reply.send(session.frames.clone()).ok().unwrap();
    let Some(Command::Events(event_reply)) = receiver.recv().await else {
        panic!("expected an event journal lookup");
    };
    event_reply
        .send(w11term::events::Events::default())
        .ok()
        .unwrap();
    for wait in &mut waits {
        assert!(poll_fn(|cx| Poll::Ready(wait.as_mut().poll(cx).is_pending())).await);
    }
    drop(receiver);
    for wait in waits {
        assert!(
            wait.await
                .unwrap_err()
                .to_string()
                .contains("pane is closed")
        );
    }
}

#[tokio::test]
async fn list_keeps_closed_sessions_with_an_explicit_error() {
    let (input, receiver) = tokio::sync::mpsc::unbounded_channel();
    drop(receiver);
    let registry = Registry::default();
    registry.replace([Pane {
        id: 17,
        tab_id: 3,
        tab_title: None,
        pane_name: Some("Deploy".into()),
        label: "failed".into(),
        active: false,
        visible: true,
        read_only: false,
        capture: None,
        input,
    }]);
    let result = registry
        .execute(Request::List, Arc::new(|_, _, _| anyhow::bail!("unused")))
        .await
        .unwrap();
    assert_eq!(result["sessions"][0]["id"], 17);
    assert_eq!(result["sessions"][0]["tab_id"], 3);
    assert_eq!(result["sessions"][0]["pane_name"], "Deploy");
    assert_eq!(result["sessions"][0]["label"], "failed");
    assert!(result["sessions"][0].get("tab_title").is_none());
    assert_eq!(result["sessions"][0]["active"], false);
    assert_eq!(result["sessions"][0]["visible"], true);
    assert_eq!(result["sessions"][0]["status"], "unavailable");
    assert!(
        result["sessions"][0]["error"]
            .as_str()
            .unwrap()
            .contains("closed")
    );
}
