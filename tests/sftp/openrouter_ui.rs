use super::{Source, drive_mixed_gui, fixture_connections};
#[path = "command_in_view_analysis.rs"]
mod command_in_view_analysis;
#[path = "cpu_analysis.rs"]
mod cpu_analysis;
#[path = "cpu_change_analysis.rs"]
mod cpu_change_analysis;
#[path = "inspection_analysis.rs"]
mod inspection_analysis;
#[path = "interval_analysis.rs"]
mod interval_analysis;
#[path = "interval_log_analysis.rs"]
mod interval_log_analysis;
#[path = "large_question_analysis.rs"]
mod large_question_analysis;
#[path = "log_analysis.rs"]
mod log_analysis;
#[path = "log_change_analysis.rs"]
mod log_change_analysis;
#[path = "open_terminal_output.rs"]
mod open_terminal_output;
#[path = "openai_model.rs"]
mod openai_model;
#[path = "openai_startup.rs"]
mod openai_startup;
#[path = "process_memory_analysis.rs"]
mod process_memory_analysis;
#[path = "scratchpad_analysis.rs"]
mod scratchpad_analysis;
#[path = "sftp_log_analysis.rs"]
mod sftp_log_analysis;
#[path = "streamed_analysis.rs"]
mod streamed_analysis;
#[path = "suggested_command.rs"]
mod suggested_command;
#[path = "syscall_analysis.rs"]
mod syscall_analysis;
#[path = "triage_analysis.rs"]
mod triage_analysis;
#[path = "watch_analysis.rs"]
mod watch_analysis;
#[path = "webui.rs"]
mod webui;
#[path = "webui_model.rs"]
mod webui_model;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    time::Duration,
};

#[test]
#[ignore = "reconciles changes in reply count and cost per reply with the offline usage CLI"]
fn native_usage_comparison_explains_opposing_cost_changes() {
    use w11term::openrouter::{
        Usage,
        ledger::{self, Provider},
    };
    let state = tempfile::tempdir().unwrap();
    let data = state.path().join("data");
    fs::create_dir(&data).unwrap();
    let today = chrono::Local::now().date_naive();
    for (days, provider, cost, input, output) in [
        (10, Provider::OpenRouter, 400_000_000, 100, 20),
        (10, Provider::OpenAI, 100_000_000, 20, 10),
        (10, Provider::OpenAI, 100_000_000, 60, 20),
        (2, Provider::OpenRouter, 500_000_000, 110, 30),
        (2, Provider::OpenRouter, 0, 50, 10),
        (2, Provider::OpenAI, 250_000_000, 70, 30),
    ] {
        ledger::record_fixture_day(
            &data,
            today - chrono::Days::new(days),
            provider,
            Some(&Usage {
                provider: Some(provider),
                prompt_tokens: Some(input),
                completion_tokens: Some(output),
                cost_usd_nanos: Some(cost),
                ..Default::default()
            }),
        )
        .unwrap();
    }
    ledger::record_fixture_day(&data, today, Provider::WebUI, None).unwrap();
    fs::write(state.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    super::drive_gui("analysis-spend-comparison-ui.ps1", state.path());
}

#[test]
#[ignore = "filters device usage and daily comparisons without narrowing the monthly reminder"]
fn native_usage_filter_isolates_provider_trends_and_keeps_the_global_budget() {
    use w11term::openrouter::{
        Usage,
        ledger::{self, Provider, budget::Setting},
    };

    // Scope the storage override to a child since other tests run in parallel.
    const CHILD: &str = "W11TERM_PROVIDER_USAGE_FIXTURE";
    if let Some(state) = std::env::var_os(CHILD) {
        let data = Path::new(&state).join("data");
        assert_eq!(w11term::keys::data_dir().unwrap(), data);
        fs::create_dir(&data).unwrap();
        for (provider, input, output, cost) in [
            (Provider::OpenRouter, 160, 40, 500_000_000),
            (Provider::OpenRouter, 8, 2, 0),
            (Provider::OpenAI, 70, 30, 250_000_000),
        ] {
            let usage = Usage {
                provider: Some(provider),
                prompt_tokens: Some(input),
                completion_tokens: Some(output),
                cost_usd_nanos: Some(cost),
                ..Default::default()
            };
            ledger::record(provider, Some(&usage)).unwrap();
        }
        ledger::record(Provider::WebUI, None).unwrap();
        Setting::default()
            .save(Some("1.00".parse().unwrap()))
            .unwrap();
        return;
    }
    let state = tempfile::tempdir().unwrap();
    let fixture = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "native_gui::openrouter_ui::native_usage_filter_isolates_provider_trends_and_keeps_the_global_budget",
        ])
        .env(CHILD, state.path())
        .env("W11TERM_DATA_DIR", state.path().join("data"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&fixture.stdout);
    assert!(
        fixture.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    fs::write(state.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    super::drive_gui("analysis-provider-usage-ui.ps1", state.path());
}

#[test]
#[ignore = "pins, edits and removes a local question across a native GUI restart"]
fn native_pinned_questions_survive_restart_without_a_transcript() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    super::drive_gui("pinned-questions-ui.ps1", dir.path());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews drafts and a scrolled SSH pane against a local provider in the native UI"]
async fn native_openrouter_requires_an_explicit_review_and_never_submits_the_reply() {
    let (Source::Ssh(ssh), remote, _, ssh_server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let mut history = String::from(concat!(
        "\x1b]7;file:///private-location\x07",
        "\x1b]133;A\x07$ \x1b]133;B\x07private baseline\r\n\x1b]133;C\x07",
        "probe ready\r\nshared context\r\n\x1b]133;D;0\x07",
        "\x1b]133;A\x07$ \x1b]133;B\x07private retry\r\n\x1b]133;C\x07",
        "probe failed \x1b[8msecret42\x1b[28mend\r\nshared context\r\n\x1b]133;D;17\x07",
        "ssh-offscreen-archive\r\n"
    ));
    for i in 0..180 {
        if i == 90 {
            history.push_str("ssh-visible-issue redact-this-fixture\r\n");
            history.push_str("safe-a\x1b[8msecret42\x1b[28msafe-b\r\n");
            history.push_str("192.0.2.10:443 [2001:db8::1]:22 192.0.2.10\r\n");
        } else {
            history.push_str(&format!("ssh-output-{i:03}\r\n"));
        }
    }
    history.push_str("ssh-live-tail\r\n");
    fs::write(remote.path().join("copy-history.vt"), history).unwrap();
    let wire = remote.path().join("keyboard-input.bin");
    fs::write(&wire, []).unwrap();
    let state = tempfile::tempdir().unwrap();
    write_packet_capture(&state.path().join("private before.pcap"), &[10, 11, 12]);
    write_packet_capture(&state.path().join("private after.pcap"), &[900, 902]);
    write_watch_review_archive(&state.path().join("private rollout comparison.json"));
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    fs::write(state.path().join("openrouter-port"), port.to_string()).unwrap();
    let directory = state.path().to_owned();
    let provider = std::thread::spawn(move || serve(listener, &directory));
    drive_mixed_gui("openrouter-ui.ps1", &ssh, state.path());
    provider.join().unwrap();
    assert!(fs::read(wire).unwrap().is_empty());
    ssh_server.abort();
}

pub(super) fn write_watch_review_archive(path: &Path) {
    use chrono::DateTime;
    use std::sync::Arc;
    use w11term::ssh::health::{
        group::{
            Reading,
            comparison::{Comparison as RoundComparison, Limits},
            report::{Host, Report, Sort},
            watch::{
                Schedule,
                evidence::{Plan, Status, WatchDocument, comparison::Comparison},
            },
        },
        saved::Outcome,
    };

    let time =
        |second| DateTime::parse_from_rfc3339(&format!("2026-07-10T12:00:{second:02}Z")).unwrap();
    let report = |second, breach| {
        let at = time(second);
        let hosts = [
            ("Private amber", "ops@private-amber:2201"),
            ("Private bronze", "ops@private-bronze:2202"),
            ("Private cobalt", "ops@private-cobalt:2203"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (name, endpoint))| {
            let load_one_minute = match (breach, index) {
                (true, 0) => 9.0,
                (true, 1) => 0.625,
                _ => 0.5,
            };
            let reading = Reading {
                cpu_percent: Some(10),
                memory_used: 1024,
                memory_total: 4096,
                root_space: None,
                root_inodes: None,
                uptime_seconds: 1,
                load_one_minute,
                sampled_at: at,
            };
            let result = if breach && index == 2 {
                Err("Private watch probe error")
            } else {
                Ok(&reading)
            };
            Host::new(index as u64 + 1, name, None, endpoint, result)
        })
        .collect();
        Report::new("Private rollout cohort", at, at, Sort::Roster, hosts)
    };
    let baseline = report(0, false);
    let past = RoundComparison::new(&baseline, &report(10, false)).unwrap();
    let later = RoundComparison::new(&baseline, &report(30, false)).unwrap();
    let breach = RoundComparison::new(&baseline, &report(35, true)).unwrap();
    let watch = |label: &str, completed, rounds: &[(&RoundComparison, Outcome)]| {
        Arc::new(
            WatchDocument::capture(
                label.into(),
                Plan {
                    group: "Private rollout cohort",
                    policy: "Private policy",
                    baseline: &baseline,
                    limits: Limits {
                        load_increase_thousandths: Some(500),
                        ..Limits::default()
                    },
                    schedule: Schedule::new(2, 5).unwrap(),
                    timeout_seconds: 8,
                    captured_at: time(completed),
                },
                Status::Finished,
                None,
                rounds,
            )
            .unwrap(),
        )
    };
    Comparison::from_documents([
        watch(
            "private before watch.json",
            20,
            &[(&past, Outcome::Passed); 2],
        ),
        watch(
            "private after watch.json",
            40,
            &[(&later, Outcome::Passed), (&breach, Outcome::Exceeded)],
        ),
    ])
    .unwrap()
    .write_archive(fs::File::create(path).unwrap())
    .unwrap();
}

fn write_packet_capture(path: &Path, timestamps: &[u32]) {
    let payload = b"private fixture packet payload";
    let mut frame = vec![
        0x45,
        0,
        0,
        (28 + payload.len()) as u8,
        0,
        0,
        0,
        0,
        64,
        17,
        0,
        0,
        192,
        0,
        2,
        41,
        198,
        51,
        100,
        72,
        0xc0,
        0,
        0x10,
        0xe1,
        0,
        (8 + payload.len()) as u8,
        0,
        0,
    ];
    frame.extend(payload);
    let mut capture = vec![
        0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 0, 0, 0, 101, 0, 0, 0,
    ];
    let length = frame.len() as u32;
    for &timestamp in timestamps {
        for field in [timestamp, 0, length, length] {
            capture.extend(field.to_le_bytes());
        }
        capture.extend(&frame);
    }
    fs::write(path, capture).unwrap();
}

fn drive_approved_reviews<const N: usize>(
    dir: &Path,
    script: &str,
    replies: [&'static str; N],
    check: impl Fn(usize, &Value) + Send + 'static,
) {
    drive_approved_reviews_with_limit(dir, script, replies, 32 * 1024, check)
}

fn drive_approved_reviews_with_limit<const N: usize>(
    dir: &Path,
    script: &str,
    replies: [&'static str; N],
    max_bytes: usize,
    check: impl Fn(usize, &Value) + Send + 'static,
) {
    with_approved_reviews(dir, replies, max_bytes, check, || {
        super::drive_gui(script, dir)
    });
}

pub(super) fn with_approved_reviews<const N: usize>(
    dir: &Path,
    replies: [&'static str; N],
    max_bytes: usize,
    check: impl Fn(usize, &Value) + Send + 'static,
    drive: impl FnOnce(),
) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let root = dir.to_path_buf();
    let server = std::thread::spawn(move || {
        let mut previous = Vec::new();
        for (i, reply) in replies.iter().enumerate() {
            let (mut client, _) = listener.accept().unwrap();
            assert!(root.join(format!("approved-{i}")).is_file());
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (method, _, body) = receive_with_limit(&mut client, max_bytes);
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            let request: Value = serde_json::from_slice(&body).unwrap();
            let turns = request["messages"].as_array().unwrap();
            assert_eq!(turns[..previous.len()], previous);
            check(i, &request);
            assert!(request.get("tools").is_none());
            previous = turns.clone();
            let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    drive();
    server.join().unwrap();
}

#[test]
#[ignore = "previews one edited private manual example without granting access to a shell"]
fn native_manual_example_analysis_sends_only_the_approved_edit() {
    let state = tempfile::tempdir().unwrap();
    let profiles = json!({"profiles":{"Palette PowerShell":{
        "backend":"local", "executable":"powershell.exe",
        "args":["-NoProfile","-NoLogo"], "powershell_integration":true
    }}});
    fs::write(state.path().join("profiles.json"), profiles.to_string()).unwrap();
    drive_approved_reviews(
        state.path(),
        "manual-analysis-ui.ps1",
        [
            "Manual explanation received",
            "Comparison received\n\n```bash\nwhoami\n```",
        ],
        |index, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), if index == 0 { 3 } else { 6 });
            if index == 1 {
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":"Manual explanation received"})
                );
                assert_eq!(messages[4]["role"], "user");
                let quoted = messages[4]["content"].as_str().unwrap();
                assert!(quoted.starts_with("Quoted example from an offline command manual."));
                assert!(quoted.ends_with("Windows manual example\nGet-Process -Id $PID"));
                assert_eq!(
                    messages[5],
                    json!({"role":"user","content":"What changes with this variant?"})
                );
            }
            let system = messages[0]["content"].as_str().unwrap();
            assert!(system.contains("unexecuted command") && !system.contains("fenced bash"));
            assert_eq!(
                messages[1],
                json!({"role":"user","content":"Windows manual example\nGet-Process -Name [redacted]"})
            );
            assert_eq!(
                messages[2],
                json!({"role":"user","content":"How is the name matched?"})
            );
            for hidden in [
                "local-only",
                "private-page",
                "secret-name",
                "neighbor-example",
            ] {
                assert!(!request.to_string().contains(hidden));
            }
        },
    );
}

#[test]
#[ignore = "clicks and drags on synchronized packet comparison charts in a native window"]
fn native_packet_chart_gestures_update_both_elapsed_selectors() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    write_packet_capture(&dir.join("before.pcap"), &[10, 11, 12]);
    write_packet_capture(&dir.join("after.pcap"), &[900, 901]);
    super::drive_gui("packet-chart-ui.ps1", dir);
}

#[test]
#[ignore = "checks selected elapsed intervals against a loopback analysis provider"]
fn native_packet_ranges_keep_coverage_and_follow_the_reviewed_selection() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    write_packet_capture(&dir.join("private before.pcap"), &[10, 10, 11, 12]);
    write_packet_capture(&dir.join("private after.pcap"), &[900, 901]);
    drive_approved_reviews(
        dir,
        "packet-analysis-ui.ps1",
        [
            "See [packet-bin:1]",
            "Compare [packet-range:1-32] [packet-bin:1] [packet-range:1-99]",
            "See [packet-range:1-32] [packet-range:1-2]",
        ],
        |i, request| {
            let turns = request["messages"].as_array().unwrap();
            let sent = request["messages"].to_string();
            for excluded in [
                "private before",
                "private after",
                "192.0.2.41",
                "198.51.100.72",
                "49152",
                "4321",
                "private fixture packet payload",
            ] {
                assert!(!sent.contains(excluded), "{excluded}");
            }
            let evidence = turns[turns.len() - 2]["content"].as_str().unwrap();
            if i == 1 {
                assert!(
                    evidence.contains("[packet-range:1-32] +0.000 to +1.048576 s"),
                    "{evidence}"
                );
                assert!(
                    evidence.contains("Before 3 packets, 174 captured bytes, 32/32 bins covered")
                );
                assert!(
                    evidence.contains("After 2 packets, 116 captured bytes, 31/32 bins covered")
                );
                assert_eq!(
                    turns.last().unwrap()["content"],
                    "How much of this interval is comparable?"
                );
            } else if i == 2 {
                assert!(
                    evidence.contains("[packet-range:1-2]") && evidence.contains("[redacted]"),
                    "{evidence}"
                );
            }
        },
    );
}

#[test]
#[ignore = "reviews an aggregate interval from one saved recording with a loopback provider"]
fn native_packet_interval_review_stays_bound_to_one_recording() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    for name in ["private single.pcap", "replacement.pcap"] {
        write_packet_capture(&dir.join(name), &[10, 10, 11, 12]);
    }
    drive_approved_reviews(
        dir,
        "packet-interval-analysis-ui.ps1",
        [
            "See [packet-range:1-32] [packet-range:1-33]",
            "Compare [packet-range:1-32] to [packet-range:1-2]",
        ],
        |i, request| {
            let turns = request["messages"].as_array().unwrap();
            let sent = request["messages"].to_string();
            for excluded in [
                "private single",
                "replacement.pcap",
                "192.0.2.41",
                "198.51.100.72",
                "49152",
                "4321",
                "private fixture packet payload",
                "1970-",
                "232 captured bytes",
            ] {
                assert!(!sent.contains(excluded), "{excluded}");
            }
            assert!(
                turns[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("single saved packet capture")
            );
            let evidence = turns[turns.len() - 2]["content"].as_str().unwrap();
            let (tag, totals, coverage) = if i == 0 {
                (
                    "[packet-range:1-32] +0.000 to +1.048576 s",
                    "3 packets · 174 captured bytes",
                    "2 of 32",
                )
            } else {
                (
                    "[packet-range:1-2] +0.000 to +0.065536 s",
                    "2 packets · 116 captured bytes",
                    "1 of 2",
                )
            };
            for expected in [tag, totals, coverage, "0.032768 s per bin"] {
                assert!(
                    evidence.contains(expected),
                    "Missing {expected} in {evidence}"
                );
            }
        },
    );
}

fn reviewed_command_changes<'a>(directory: &Path, text: &'a str) -> &'a str {
    let timing = fs::read_to_string(directory.join("approved-command-timing")).unwrap();
    assert!(timing.starts_with("Elapsed · ") && timing.contains(" → "));
    assert!(!timing.contains("unavailable"));
    let header =
        format!("Command output comparison\nReference · exit 0\nSelected · exit 17\n{timing}\n");
    let changes = text
        .strip_prefix(&header)
        .expect("reviewed comparison header");
    assert!(!changes.lines().any(|line| line.starts_with("Elapsed · ")));
    changes
}

fn serve(listener: TcpListener, directory: &Path) {
    listener.set_nonblocking(true).unwrap();
    let answer = "## Result\n\n**Exit status**\n\n| PID | RSS |\n|---|---|\n| 22 | 3 MiB |\n\n~~~text\nprobe failed\n~~~\n\n~~~bash\nfirst\n  second\n~~~";
    for index in 0..18 {
        // Each gap includes a different sequence of native UI edits and
        // explicit approvals. Keep an idle deadline per expected request
        // so time spent on earlier reviews cannot expire later ones.
        let deadline = std::time::Instant::now() + Duration::from_secs(180);
        let mut client = loop {
            match listener.accept() {
                Ok((client, _)) => break client,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "missing request {index}"
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("{error}"),
            }
        };
        // Winsock can inherit the listener's nonblocking mode on accept.
        client.set_nonblocking(false).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, headers, body) = receive(&mut client);
        fs::write(directory.join(format!("openrouter-request-{index}")), &body).unwrap();
        if index == 0 {
            assert_eq!(method, "GET /api/v1/models HTTP/1.1");
            assert!(!headers.contains("authorization:"));
            assert!(body.is_empty());
        } else {
            assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
            assert!(headers.contains("authorization: bearer w11term-fixture-key\r\n"));
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["model"], "fixture/model");
            assert_eq!(
                request["provider"],
                json!({"data_collection": "deny", "zdr": true})
            );
            assert_eq!(request["messages"][1]["role"], "user");
            let text = request["messages"][1]["content"].as_str().unwrap();
            if index == 4 {
                assert!(
                    !request.to_string().contains("palette-ssh"),
                    "Profile label leaked into the request"
                );
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("Visible terminal snapshot"));
                assert!(prompt.contains("ip-1") && prompt.contains("[redacted]"));
                assert_eq!(request["messages"].as_array().unwrap().len(), 3);
                assert_eq!(
                    request["messages"][2]["content"],
                    "Which endpoint is repeated?"
                );
                assert!(!request.to_string().contains("local-only alternate edit"));
                let expected = fs::read_to_string(directory.join("approved-viewport")).unwrap();
                assert_eq!(text, expected);
                assert!(text.contains("ssh-visible-issue [redacted]"));
                assert!(text.contains("ip-1:443 [ip-2]:22 ip-1"));
                for excluded in [
                    "192.0.2.10",
                    "2001:db8::1",
                    "redact-this-fixture",
                    "secret42",
                    "ssh-offscreen-archive",
                    "ssh-live-tail",
                    "neighbor-private-42",
                ] {
                    assert!(!text.contains(excluded));
                }
                assert!(
                    request["messages"][0]["content"]
                        .as_str()
                        .unwrap()
                        .contains("quoted terminal evidence")
                );
            } else if index == 5 {
                let expected = fs::read_to_string(directory.join("approved-syscall")).unwrap();
                assert_eq!(text, expected);
                assert!(text.contains("Resource [resource hidden]"));
                assert!(!text.contains("/tmp/review-data"));
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("quoted diagnostic evidence"));
                assert!(prompt.contains("run side, source number, and line number"));
            } else if index == 6 {
                let expected = fs::read_to_string(directory.join("approved-cpu")).unwrap();
                assert_eq!(text, expected);
                assert!(text.contains("scan → [redacted leaf]"));
                assert!(!text.contains("scan → hot"));
                assert!(text.contains("Sampling settings differ · frequency"));
                assert!(text.contains("Requested 2 s at 71 Hz"));
                assert!(text.contains("Requested 2 s at 79 Hz"));
                assert!(text.contains("3 unresolved frames"));
                for hidden in [
                    "private-host",
                    "private-user",
                    "private-program",
                    "private-key",
                    "456789",
                    "987654",
                    ".folded",
                ] {
                    assert!(!text.contains(hidden), "{text}");
                }
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("quoted diagnostic evidence"));
                assert!(prompt.contains("percentage-point deltas"));
                assert!(prompt.contains("latency or absolute CPU time"));
                assert!(prompt.contains("[stack:N]") && prompt.contains("[symbol:N]"));
                assert!(text.contains("[stack:2]") && !text.contains("[stack:4]"));
            } else if index == 7 {
                let expected = fs::read_to_string(directory.join("approved-cpu-callers")).unwrap();
                assert_eq!(text, expected);
                assert!(text.contains("CPU caller-path comparison"));
                assert!(text.contains("No capture reports available."));
                assert!(text.contains("app → [redacted caller] → lookup"));
                assert!(!text.contains("app → parse → lookup"));
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("quoted diagnostic evidence"));
                assert!(prompt.contains("overlapping inclusive counts"));
                assert!(prompt.contains("[caller:N]") && text.contains("[caller:1]"));
            } else if index == 8 {
                let expected = fs::read_to_string(directory.join("approved-packets")).unwrap();
                assert_eq!(text, expected);
                assert!(text.contains("Scope · Whole captures"));
                assert!(text.contains("Selected UDP pair · Endpoint A port [redacted]"));
                assert!(text.contains("Before · A to B 3 packets"));
                assert!(text.contains("[packet-bin:31] +0.98304 to +1.015808 s"));
                assert!(text.contains("largest packet drop"));
                assert!(text.contains("After · A to B 2 packets"));
                for excluded in [
                    "192.0.2.41",
                    "198.51.100.72",
                    "49152",
                    "private before.pcap",
                    "private after.pcap",
                    "private fixture packet payload",
                ] {
                    assert!(!text.contains(excluded), "{excluded}");
                }
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("quoted diagnostic evidence"));
                assert!(prompt.contains("unequal durations, truncation, and incomplete coverage"));
                assert!(prompt.contains("[packet-bin:N]"));
            } else if index == 9 {
                let expected =
                    fs::read_to_string(directory.join("approved-log-comparison")).unwrap();
                assert_eq!(text, expected);
                assert!(text.contains("review-zeta [redacted]"));
                assert!(text.contains("Before 2 · After 1 · First lines Before 3, After 2"));
                for excluded in [
                    "redact-log-secret",
                    "private before journal.txt",
                    "private after journal.txt",
                    "private-host",
                    "private-user",
                    "private-service.service",
                    "private-unmatched-message",
                    "private-unapplied-query",
                ] {
                    assert!(!text.contains(excluded), "{excluded}");
                }
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("quoted diagnostic evidence"));
                assert!(prompt.contains("[before:N]") && prompt.contains("[after:N]"));
                assert!(text.contains("[before:3] [after:2]") && !text.contains("[after:1]"));
                assert!(text.contains("Last occurrence selected"));
                assert!(text.contains("Last lines Before 4, After 2 · [before:4]"));
                assert_eq!(text.matches("[after:2]").count(), 1);
                assert!(request.get("tools").is_none());
            } else if index == 10 {
                let expected =
                    fs::read_to_string(directory.join("approved-watch-comparison")).unwrap();
                assert_eq!(text, expected);
                assert!(text.contains("1 of 3 hosts shown · 1 included"));
                assert!(text.contains("All shown hosts · 1 · Regressed 1"));
                assert!(
                    text.contains(
                        "Host filter · Regressed · No text filter · Sorted by SSH address"
                    )
                );
                assert!(!text.contains("Shown hosts without individual detail"));
                assert!(text.contains(
                    "Regression gate · Regressed · Verified pairs 2 · Regressions 1 · Unresolved 1"
                ));
                assert!(text.contains("Shown host 1 · Regressed · Before Passed · After Exceeded"));
                assert!(text.contains("After peak · 1 min load [reviewed delta] · round 2"));
                assert!(!text.contains("8.500"));
                assert!(!text.to_ascii_lowercase().contains("private"));
                assert!(!text.contains("2026-07-10"));
                assert!(!text.contains("0.125"));
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("quoted diagnostic evidence"));
                assert!(prompt.contains("shown host number, watch side, and round"));
                assert!(prompt.contains("[host:N:after:R]"));
                assert_eq!(text.matches("[host:1:after:2]").count(), 1);
                assert!(text.contains("[host:1:before:1]") && text.contains("[host:1]"));
                assert!(request.get("tools").is_none());
            } else if index == 11 {
                assert_eq!(
                    text,
                    "Completed command · exit 17\nCaptured output\n1: probe failed         end\n2: [redacted]\n"
                );
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("completed shell command"));
                assert!(prompt.contains("[output:N]"));
                assert!(!request.to_string().contains("shared context"));
                assert!(prompt.contains("quoted terminal evidence"));
            } else if index == 12 {
                assert_eq!(
                    reviewed_command_changes(directory, text),
                    "Reference line 1 · probe ready\nSelected line 1 · probe failed         end\n"
                );
                let payload = request.to_string();
                for hidden in [
                    "private baseline",
                    "private retry",
                    "private-location",
                    "secret42",
                    "shared context",
                    "palette-ssh",
                    "ssh-offscreen-archive",
                ] {
                    assert!(!payload.contains(hidden), "{hidden}");
                }
                let prompt = request["messages"][0]["content"].as_str().unwrap();
                assert!(prompt.contains("quoted terminal evidence"));
                assert!(prompt.contains("original line number"));
                assert!(prompt.contains("[reference:N]") && prompt.contains("[selected:N]"));
            } else if index >= 13 {
                assert!(text.contains("private retry") && text.contains("exit 17"));
                assert!(!text.contains("secret42") && !text.contains("probe ready"));
                let messages = request["messages"].as_array().unwrap();
                assert_eq!(
                    messages[2],
                    json!({"role":"user","content":"Why did this retry fail?"})
                );
                if index == 17 {
                    assert_eq!(messages.len(), 5);
                    assert_eq!(messages[3], json!({"role":"assistant","content":answer}));
                    assert_eq!(
                        messages[4],
                        json!({"role":"user","content":"Investigate another cause"})
                    );
                    for omitted in [
                        "Which checks are read-only?",
                        "follow-up answered",
                        "attachment reviewed",
                        "saved results summarized",
                        "Additional quoted terminal evidence",
                    ] {
                        assert!(!request.to_string().contains(omitted));
                    }
                } else if index >= 14 {
                    assert_eq!(
                        messages.len(),
                        match index {
                            16 => 10,
                            15 => 8,
                            _ => 5,
                        }
                    );
                    if index == 16 {
                        assert_eq!(
                            messages[8],
                            json!({"role":"assistant","content":"attachment reviewed"})
                        );
                        assert_eq!(
                            messages[9],
                            json!({"role":"user","content":"Summarize the saved results"})
                        );
                        assert!(!request.to_string().contains("unsent-sentinel"));
                        assert!(!request.to_string().contains("Retry investigation"));
                    }
                    if index >= 15 {
                        assert_eq!(
                            messages[5],
                            json!({"role":"assistant","content":"follow-up answered"})
                        );
                        let extra = messages[6]["content"].as_str().unwrap();
                        assert!(extra.starts_with("Additional quoted terminal evidence"));
                        assert!(extra.contains("exit 17") && extra.contains("[redacted]"));
                        assert!(
                            !extra.contains("shared context") && !extra.contains("private retry")
                        );
                        assert!(text.contains("shared context"));
                        assert_eq!(messages[7]["content"], "What does the attached check show?");
                    }
                    assert_eq!(messages[3], json!({"role":"assistant","content":answer}));
                    assert_eq!(
                        messages[4],
                        json!({"role":"user","content":"Which checks are read-only?"})
                    );
                } else {
                    assert_eq!(messages.len(), 3);
                }
            } else {
                assert_eq!(
                    text,
                    [
                        "approved edit\nwith a second line",
                        "try provider rejection",
                        "cancel after receipt"
                    ][index - 1]
                );
            }
            assert!(request.get("tools").is_none());
        }
        if index == 3 {
            let cancel = directory.join("openrouter-cancel-seen");
            while !cancel.is_file() {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let (status, reply) = match index {
            0 => (
                "200 OK",
                json!({"data": [
                    {"id": "alpha/other", "name": "Other"},
                    {"id": "fixture/model", "name": "Nightly Build"},
                    {"id": "fixture/small", "name": "Nightly Build"}
                ]}),
            ),
            1 => {
                let marker = directory.join("executed-provider-reply");
                let command = format!("Set-Content -LiteralPath '{}' -Value ran", marker.display());
                (
                    "200 OK",
                    json!({"model": "fixture/model", "choices": [{"message": {"content": command}}],
                    "usage": {"prompt_tokens": 17, "completion_tokens": 7, "total_tokens": 24}}),
                )
            }
            2 => (
                "404 Not Found",
                json!({"error": {"message": "private provider diagnostics"}}),
            ),
            3 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "late fixture reply"}}]}),
            ),
            4 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "explained the reviewed viewport"}}]}),
            ),
            5 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "reviewed the syscall evidence"}}]}),
            ),
            6 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "Review [stack:1] [stack:2] [stack:2] [stack:3] [stack:4] [symbol:1] [stack:01]"}}]}),
            ),
            7 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "Review [caller:1] [caller:1] [stack:2] [symbol:1] [caller:4]"}}]}),
            ),
            8 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "Review [packet-bin:31] [packet-bin:31] [packet-bin:999] [packet-bin:1]"}}]}),
            ),
            9 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "reviewed the SSH log comparison [before:3] [after:2] [before:4] [before:3] [after:1] [before:2] [before:03]"}}]}),
            ),
            10 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "reviewed the SSH rollout comparison\n\n[host:1] [host:1:before:1] [host:1:after:2] [host:2] [host:01] [host:1] [host:1:after:4]"}}]}),
            ),
            11 => (
                "200 OK",
                json!({"choices": [{"message": {"content": "reviewed the completed command\n\n[output:2] [output:3] [output:1] [output:2]"}}]}),
            ),
            13 => (
                "200 OK",
                json!({"choices":[{"message":{"content":answer}}]}),
            ),
            17 => (
                "200 OK",
                json!({"choices":[{"message":{"content":"alternative reviewed"}}]}),
            ),
            16 => (
                "200 OK",
                json!({"choices":[{"message":{"content":"saved results summarized"}}]}),
            ),
            15 => (
                "200 OK",
                json!({"choices":[{"message":{"content":"attachment reviewed"}}]}),
            ),
            14 => (
                "200 OK",
                json!({"choices":[{"message":{"content":"follow-up answered"}}]}),
            ),
            _ => (
                "200 OK",
                json!({"choices": [{"message": {"content": "reviewed both command results\n\n[reference:1] [selected:1] [reference:2] [selected:1] [output:1]"}}]}),
            ),
        };
        let body = serde_json::to_string(&reply).unwrap();
        let response = write!(
            client,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        if index == 3 {
            fs::write(directory.join("openrouter-late-sent"), []).unwrap();
        } else {
            response.unwrap();
        }
    }
}

pub(super) fn peak_process_reply(state: &Path) -> std::thread::JoinHandle<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        state.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approval = state.join("approved");
    std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        assert!(approval.is_file(), "Unapproved process review");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        let prompt = request["messages"][0]["content"].as_str().unwrap();
        assert!(prompt.contains("[process:P1]"));
        let evidence = request["messages"][1]["content"].as_str().unwrap();
        assert!(evidence.contains("P1 · Before 160.0% · After 10.0%"));
        assert!(evidence.contains("P1 · Before 3.0 MiB · After 2.0 MiB"));
        for secret in [
            "starter",
            "private-peak",
            "after-load",
            "PID 42",
            "palette-ssh",
        ] {
            assert!(!request.to_string().contains(secret));
        }
        let reply=json!({"choices":[{"message":{"content":"Review [process:P1] [process:P1] [process:P01] [process:P2]"}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    })
}

fn receive(client: &mut TcpStream) -> (String, String, Vec<u8>) {
    receive_with_limit(client, 32 * 1024)
}

fn receive_with_limit(client: &mut TcpStream, max_bytes: usize) -> (String, String, Vec<u8>) {
    let mut request = BufReader::new(client);
    let mut method = String::new();
    request.read_line(&mut method).unwrap();
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        assert!(request.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        headers.push_str(&line.to_ascii_lowercase());
        assert!(headers.len() <= 8192);
    }
    let len = headers
        .lines()
        .find_map(|header| header.strip_prefix("content-length: "))
        .map_or(0, |len| len.parse().unwrap());
    assert!(len <= max_bytes);
    let mut body = vec![0; len];
    request.read_exact(&mut body).unwrap();
    (method.trim_end().into(), headers, body)
}
