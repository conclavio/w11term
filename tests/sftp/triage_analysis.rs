use super::*;
#[path = "../support/triage_pair.rs"]
mod triage_pair;

#[test]
#[ignore = "checks saved budgets against the complete pair behind a filtered triage bundle"]
fn native_triage_checks_comparison_budgets() {
    let state = tempfile::tempdir().unwrap();
    write_budget_pair(state.path());
    super::super::drive_gui("triage-budget-ui.ps1", state.path());
}

#[test]
#[ignore = "reviews all six loaded limits and follows only budget citations with matching evidence"]
fn native_triage_reviews_loaded_budget_verdicts() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    write_budget_pair(dir);
    let approved = dir.join("approved-0");
    check_column_reviews(
        dir,
        "triage-budget-analysis-ui.ps1",
        ["Disk [triage:1]. Missing [triage:5]. CPU [triage:6]."],
        move |_, evidence, question| {
            assert_eq!(question, "Which limits need attention?");
            let preview = fs::read_to_string(&approved).unwrap();
            assert_eq!(evidence.trim_end(), preview.trim_end());
            let text = evidence.to_ascii_lowercase();
            assert!(text.starts_with("linux performance budget verdict · exceeded"));
            let rows: Vec<_> = text
                .lines()
                .filter(|line| line.starts_with("[triage:"))
                .collect();
            assert_eq!(rows.len(), 6);
            for (index, (metric, outcome)) in [
                ("peak disk throughput increase", "exceeded"),
                ("peak disk throughput increase", "passed"),
                ("peak disk throughput increase", "inconclusive"),
                ("peak disk write rate increase", "passed"),
                ("peak disk iops increase", "inconclusive"),
                ("peak cpu busy increase", "passed"),
            ]
            .into_iter()
            .enumerate()
            {
                let row = rows[index];
                assert!(row.starts_with(&format!("[triage:{}] ", index + 1)));
                assert!(row.contains(metric) && row.contains(outcome), "{row}");
            }
            assert!(rows[0].contains("iostat · disk 1"));
            assert!(rows[0].contains("before 14.00 kib/s · after 18.00 kib/s"));
            assert!(rows[0].contains("observed 4.00 kib/s · limit 1.00 kib/s"));
            assert!(rows[1].contains("observed 1.00 kib/s · limit 1.00 kib/s"));
            assert!(rows[3].contains("iostat · disk 1"));
            assert!(rows[4].contains("before unavailable · after unavailable"));
            assert!(rows[5].contains("vmstat") && rows[5].contains("observed 12.00 pp"));
            for hidden in [
                "sda",
                "sdb",
                "sdc",
                "1 0 20 4 76",
                "missing counter",
                "device rkb/s",
                ".json",
                ".w11triage",
            ] {
                assert!(!text.contains(hidden), "unexpected {hidden} in verdict");
            }
        },
    );
}

fn write_budget_pair(dir: &std::path::Path) {
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    // The throughput peak moves to a different interval. The second disk hits
    // its inclusive limit and the third disappears.
    for (name, cpu, disks) in [
        (
            "before",
            "1 0 10 2 88",
            "Device rkB/s wkB/s\nsda 12 0\nsdb 2 3\nsdc 0 1\nDevice rkB/s wkB/s\nsda 10 4\n",
        ),
        (
            "after",
            "1 0 20 4 76",
            "Device rkB/s wkB/s\nsdb 2 4\nsda 16 2\nDevice rkB/s wkB/s\nsda 1 16\n",
        ),
    ] {
        let mut report = sample_report();
        let samples = &mut report["collection"]["samples"];
        samples[2]["stdout"]["text"] = json!(format!("r b us sy id\n0 0 0 0 100\n{cpu}\n"));
        samples[5]["stdout"]["text"] = json!(disks);
        fs::write(dir.join(format!("{name}.json")), report.to_string()).unwrap();
    }
}

#[test]
#[ignore = "compares kernel reading pairs and previews just their matched rows"]
fn native_triage_kernel_comparison_preserves_readings_on_swap() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    for (name, busy) in [("before", 40), ("after", 90)] {
        let mut report = sample_report();
        triage_pair::kernel_readings(&mut report, busy);
        fs::write(dir.join(format!("{name}.json")), report.to_string()).unwrap();
    }
    super::super::drive_gui("triage-counter-comparison-ui.ps1", dir);
}

#[test]
#[ignore = "navigates long system and process comparisons without building a control per sample"]
fn native_triage_navigates_long_interval_comparisons() {
    use std::fmt::Write as _;
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    for (name, count) in [("before", 297), ("after", 300)] {
        let mut report = sample_report();
        let mut vmstat = String::from("r b us sy id\n0 0 0 0 100\n");
        let mut pidstat = String::from("00:00:00 UID PID %CPU Command\n");
        for n in 1..=count {
            let busy = match (name, n) {
                (_, 299) => 90, // Unpaired spike.
                ("before", 260) => 50,
                ("after", 261) => 40,
                // The highest bar in this group is equal on both sides.
                (_, 262) => 75,
                _ => 10,
            };
            writeln!(vmstat, "1 0 {busy} 0 {}", 100 - busy).unwrap();
            writeln!(
                pidstat,
                "00:{:02}:{:02} 1000 42 {busy}.0 render worker",
                n / 60,
                n % 60
            )
            .unwrap();
        }
        report["collection"]["samples"][2]["stdout"]["text"] = json!(vmstat);
        report["collection"]["samples"][4]["stdout"]["text"] = json!(pidstat);
        report["collection"]["samples"][5]["stdout"]["text"] =
            json!("Device %util\nsda 0\nsdb 75\n\nDevice %util\nsdb 60\n\nDevice %util\nsda 80\n");
        fs::write(dir.join(format!("{name}.json")), report.to_string()).unwrap();
    }
    super::super::drive_gui("triage-long-intervals-ui.ps1", dir);
}

#[test]
#[ignore = "navigates ranked CPU, disk and interface readings in a saved triage report"]
fn native_triage_inspects_each_recorded_resource() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let mut report = resource_report();
    report["collection"]["finished_unix_ms"] = json!(4000);
    let samples = &mut report["collection"]["samples"];
    for index in [3usize, 4] {
        samples[index]["started_unix_ms"] = json!(1);
        samples[index]["finished_unix_ms"] = json!(3500);
    }
    // Keep the disk's idle third interval absent, and change units mid-report.
    samples[5]["stdout"]["text"] = json!(concat!(
        "Device %util rkB/s wkB/s r/s w/s\nsda 0 0 0 0 0\nsdb 75 800 2 100 2\n\n",
        "Device %util wMB/s rMB/s w/s r/s\nsdb 60 0.75 0.25 12 8\n\n",
        "Device %util rkB/s wkB/s r/s w/s\nsda 80 4 2 1 2\n",
    ));
    // The process sampler's first active interval is mpstat's second.
    // PID 56 is below the overall top five, and its own peak is later.
    samples[4]["stdout"]["text"] = json!(concat!(
        "12:00:01 AM UID PID %CPU Command\n",
        "12:00:02 AM 1000 56 25 sync worker\n",
        "12:00:02 AM 1000 20 95 compile\n",
        "12:00:03 AM 1000 56 50 sync worker\n",
        "12:00:03 AM 1000 21 120 late\n",
        "12:00:03 AM 1000 22 130 late\n",
        "12:00:03 AM 1000 23 140 late\n",
        "12:00:03 AM 1000 24 150 late\n",
    ));
    fs::write(dir.join("sample.json"), report.to_string()).unwrap();
    super::super::drive_gui("triage-resource-peaks-ui.ps1", dir);
}

fn resource_report() -> Value {
    use std::fmt::Write as _;
    let mut report = sample_report();
    let mut cpu = String::from("00:00:00 CPU %idle %iowait %steal\n");
    for interval in 1..=2 {
        for n in 0..12 {
            // CPU 11 is last by current value but has the largest drop.
            let idle = match (interval, n) {
                (1, _) => n,
                (_, 11) => 100,
                _ => 80,
            };
            writeln!(cpu, "00:00:0{interval} {n} {idle} 0 0").unwrap();
        }
    }
    let samples = &mut report["collection"]["samples"];
    samples[3]["stdout"]["text"] = json!(cpu);
    samples[5]["stdout"]["text"] =
        json!("Device %util\nsda 0\nsdb 75\n\nDevice %util\nsdb 60\n\nDevice %util\nsda 80\n");
    samples[7]["stdout"]["text"] = json!(
        "00:00:00 IFACE rxkB/s txkB/s\n00:00:01 eth0 30 0\n00:00:01 tap0 1 38\n00:00:01 eth1 0 0\n"
    );
    report
}

#[test]
#[ignore = "reviews filtered resource peaks and attaches a pinned resource ranking"]
fn native_triage_reviews_filtered_resource_rankings() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    fs::write(dir.join("sample.json"), resource_report().to_string()).unwrap();
    check_column_reviews(
        dir,
        "triage-ranking-analysis-ui.ps1",
        [
            "Peak [mpstat:stdout:12]. Excluded [mpstat:stdout:4].",
            "Drop [mpstat:stdout:25] since [mpstat:stdout:13]. Excluded [mpstat:stdout:16].",
            "Device [iostat:stdout:2]. Unobserved [iostat:stdout:9].",
        ],
        |index, evidence, question| {
            let lines: Vec<usize> = evidence
                .lines()
                .filter_map(|row| row.split_once(": ")?.0.parse().ok())
                .collect();
            if index == 2 {
                assert_eq!(question, "What about disk activity?");
                assert!(evidence.contains("iostat stdout excerpt"));
                assert!(evidence.contains("| sda | — | 0.0% | — | — | 2 |"));
                assert!(!evidence.contains("mpstat"));
                assert_eq!(lines, [6, 3, 2]);
                return;
            }
            assert!(evidence.contains("mpstat stdout excerpt"));
            assert!(!evidence.contains("iostat"));
            assert!(!evidence.contains("eth0"));
            if index == 0 {
                assert_eq!(question, "Compare these peaks.");
                assert_eq!(lines, [11, 12, 13]);
                assert!(evidence.contains("3 of 12 resources"));
                assert!(evidence.contains("| 10 | 90.0% | 1 | 2 of 2 | 12 |"));
                assert!(!evidence.contains("100.0%"));
                assert!(!evidence.contains("9-11"));
            } else {
                assert_eq!(question, "Which core went idle?");
                assert_eq!(lines, [13, 25, 2, 14]);
                assert!(evidence.contains("Pinned interval 1 · Current interval 2"));
                assert!(evidence.contains("| 11 | 89.0% | 0.0% | -89.0 pp | 13 | 25 |"));
                assert!(evidence.contains("| 0 | 100.0% | 20.0% | -80.0 pp | 2 | 14 |"));
                assert!(!evidence.contains("90.0%"));
            }
        },
    );
}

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
        let busy = if filename == "before.json" { 19 } else { 85 };
        let appeared = if filename == "before.json" {
            ""
        } else {
            "09:00:02 0 101 9.0 newcomer\n"
        };
        let tail = if filename == "before.json" {
            ""
        } else {
            "private-volume 2 0\n"
        };
        report["collection"]["samples"][5]["stdout"]["text"] = json!(format!(
            "Device r/s %util\nprivate-volume 2 {busy}\nDevice r/s %util\n{tail}"
        ));
        let mut processes = format!(
            "08:59:58 UID PID %CPU Command\n08:59:59 0 77 160.0 root worker\n08:59:59 1000 32 40.0 render worker\n09:00:01 1000 {reading} render worker\n09:00:02 0 77 150.0 root worker\n{appeared}"
        );
        // Peak CPU puts these groups between root and render, making the
        // cited process the first item on page two. Reuse the last interval.
        for pid in 1000..1049 {
            processes.push_str(&format!("09:00:02 1000 {pid} 110.0 helper-{pid}\n"));
        }
        assert!(processes.len() <= 16 * 1024);
        report["collection"]["samples"][4]["stdout"]["text"] = json!(processes);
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
        let mut previous = Vec::new();
        for approval in ["approved", "approved-change", "approved-interval"] {
            let (mut client, _) = listener.accept().unwrap();
            assert!(root.join(approval).is_file());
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
                "helper-",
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
                text.contains(
                    "interval 3 · Before Process not observed · After Process not observed"
                )
            );
            let reply = if previous.is_empty() {
                previous = turns.clone();
                "See [triage:1] [triage:3] [triage:01] [triage:1] [triage:999]"
            } else if approval == "approved-change" {
                assert_eq!(turns[..previous.len()], previous);
                assert!(!request["messages"].to_string().contains("private-volume"));
                let extra = turns[turns.len() - 2]["content"].as_str().unwrap();
                assert!(
                    extra.contains("[triage-extra:1] iostat · Peak device busy time")
                        && extra.contains("Before 19.0%")
                        && extra.contains("After 85.0%")
                        && extra.contains("+66.0 pp"),
                    "{extra}"
                );
                assert!(!extra.contains("worker") && !extra.contains("PID"));
                assert_eq!(turns.last().unwrap()["content"], "Was this sustained?");
                previous = turns.clone();
                "Check both [triage:3] and [triage-extra:1] [triage-extra:1] [triage-extra:2]"
            } else {
                assert_eq!(turns[..previous.len()], previous);
                assert!(!request["messages"].to_string().contains("private-volume"));
                let extra = turns[turns.len() - 2]["content"].as_str().unwrap();
                assert!(extra.contains("[triage-extra:2] iostat interval 2 · Device busy time · Before No valid reading · After 0.0% (stdout line 4)"), "{extra}");
                assert!(!extra.contains("interval 1") && !extra.contains("Mean"));
                assert_eq!(
                    turns.last().unwrap()["content"],
                    "What happened in the second interval?"
                );
                "Return to [triage-extra:2] and [triage:3]"
            };
            let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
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
    let mut report = sample_report();
    for sample in report["collection"]["samples"].as_array_mut().unwrap() {
        if sample["stdout"]["text"] == "unrelated data" {
            sample["stdout"]["text"] = json!("");
        }
    }
    report["collection"]["samples"][5]["stdout"]["text"] = json!("Device r/s %util\nsda 21 85.0\n");
    // Each check fits the 16 KiB stream cap. Together they exceed the
    // smallest analysis budget while fitting the fixture's 32 KiB POST cap.
    let mut cores = String::from(
        "09:00:00 CPU %usr %nice %sys %iowait %irq %soft %steal %guest %gnice %idle\n",
    );
    let mut workers = String::from("09:00:00 UID PID %usr %system %guest %wait %CPU CPU Command\n");
    for cpu in 0..160 {
        let (user, idle) = if cpu == 142 { (98, 0) } else { (1, 97) };
        cores.push_str(&format!(
            "09:00:01 {cpu} {user}.00 0.00 2.00 0.00 0.00 0.00 0.00 0.00 0.00 {idle}.00\n"
        ));
        let busy = if cpu == 142 { 98 } else { 0 };
        workers.push_str(&format!(
            "09:00:01 1000 {} {busy}.00 0.00 0.00 0.00 {busy}.00 {cpu} worker-{cpu}\n",
            4000 + cpu
        ));
    }
    report["collection"]["samples"][3]["stdout"]["text"] = json!(cores);
    report["collection"]["samples"][4]["stdout"]["text"] = json!(workers);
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
            assert!(
                evidence
                    .contains("vmstat stdout excerpt\n1: first row\n2: [redacted]\n3: third row")
            );
            assert!(evidence.contains("vmstat stderr excerpt\n1: missing counter"));
            assert!(evidence.contains("152: 09:00:01 150 1.00 0.00 2.00"));
            assert!(evidence.contains("mpstat line 144: Peak busy time · 100.0% on CPU 142"));
            assert!(evidence.contains("161: 09:00:01 1000 4159"));
            assert!(!evidence.contains("[Some rows omitted]"));
            assert!(
                evidence.contains("iostat stdout excerpt\n1: Device r/s %util\n2: sda 21 85.0")
            );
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
        listener
    });
    super::super::drive_gui("triage-analysis-ui.ps1", dir);
    let listener = server.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
#[ignore = "reviews only the inspected triage rows against a loopback provider"]
fn native_triage_visible_lines_start_a_scoped_analysis() {
    review_triage_excerpt(ExcerptMode::Visible);
}

#[test]
#[ignore = "starts an analysis with only the selected triage search excerpt"]
fn native_triage_search_match_starts_a_scoped_analysis() {
    review_triage_excerpt(ExcerptMode::Single);
}

#[test]
#[ignore = "reviews only pinned excerpts from different triage checks and verifies citations"]
fn native_triage_search_pins_start_a_scoped_analysis() {
    review_triage_excerpt(ExcerptMode::Pinned);
}

#[derive(Clone, Copy, PartialEq)]
enum ExcerptMode {
    Visible,
    Single,
    Pinned,
}

fn review_triage_excerpt(mode: ExcerptMode) {
    let single = mode == ExcerptMode::Single;
    let pinned = mode == ExcerptMode::Pinned;
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let mut report = sample_report();
    if single {
        fs::write(dir.join("single-match"), []).unwrap();
    }
    if pinned {
        fs::write(dir.join("pinned-matches"), []).unwrap();
    }
    report["collection"]["samples"][2]["stdout"]["text"] =
        json!("private-before\nqueue 2\nqueue 3\nqueue peak\nqueue 5\nqueue 6\nprivate-after");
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
    let approval = dir.join("approved");
    let server = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        assert!(approval.is_file(), "Sent before review");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[2]["content"], "Did the queue recover?");
        let evidence = messages[1]["content"].as_str().unwrap();
        assert!(evidence.contains("vmstat stdout excerpt\n"));
        let rows: Vec<_> = evidence
            .lines()
            .filter(|row| {
                row.split_once(": ")
                    .is_some_and(|(n, _)| n.parse::<usize>().is_ok())
            })
            .collect();
        if single || pinned {
            if pinned {
                assert_eq!(
                    rows,
                    ["4: queue peak", "1: missing counter", "1: sample ready"]
                );
                assert!(evidence.contains("Pinned search excerpts"));
                assert!(evidence.contains("vmstat stderr excerpt\n1: missing counter"));
                assert!(evidence.contains("uptime stdout excerpt\n1: sample ready"));
            } else {
                assert_eq!(rows, ["4: queue peak"]);
                assert!(evidence.contains("Single matching line"));
            }
            for omitted in ["queue 2", "queue 3", "queue 5", "queue 6"] {
                assert!(!request.to_string().contains(omitted));
            }
        } else {
            assert_eq!(
                rows,
                [
                    "2: queue 2",
                    "3: queue 3",
                    "4: queue peak",
                    "5: queue 5",
                    "6: queue 6"
                ]
            );
        }
        let payload = request.to_string();
        if !pinned {
            assert!(!payload.contains("missing counter") && !payload.contains("sample ready"));
        }
        for hidden in [
            "QUEUE PEAK",
            "private-",
            "SHA256:fixture",
            "sample.json",
            "SAMPLE READY",
            "no such line",
            "unrelated data",
        ] {
            assert!(!payload.contains(hidden), "Unexpected evidence: {hidden}");
        }
        let first = if single || pinned { 4 } else { 2 };
        let answer = format!(
            "Compare [vmstat:stdout:{first}], [vmstat:stdout:7], [vmstat:stderr:1] and [uptime:stdout:1]."
        );
        let reply = json!({"choices":[{"message":{"content":answer}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        listener
    });
    super::super::drive_gui("triage-lines-analysis-ui.ps1", dir);
    let listener = server.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
#[ignore = "reviews two pinned readings and attaches another pair through a loopback provider"]
fn native_triage_reviews_only_pinned_measurements() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let mut report = sample_report();
    report["collection"]["samples"][2]["stdout"]["text"] =
        json!("r b us sy id\n0 0 0 0 100\n1 0 10 0 90\n2 0 80 0 20\n");
    report["collection"]["samples"][4]["stdout"]["text"] = json!(concat!(
        "00:00:00 UID PID %CPU Command\n",
        "00:00:01 7721 58327 15.0 private-worker\n",
        "00:00:02 7721 58327 29.0 private-worker\n",
        "00:00:03 7721 58327 35.0 private-worker\n",
        "00:00:04 7721 58327 95.0 private-worker\n",
    ));
    fs::write(dir.join("sample.json"), report.to_string()).unwrap();
    check_column_reviews(
        dir,
        "triage-pinned-analysis-ui.ps1",
        [
            "See [pidstat:stdout:5] vs [pidstat:stdout:2]. Omitted [pidstat:stdout:3].",
            "Second pair [pidstat:stdout:4]. Omitted [pidstat:stdout:3].",
            "The last check showed lower user CPU.",
        ],
        |index, evidence, question| {
            let rows: Vec<_> = evidence
                .lines()
                .filter_map(|s| s.split_once(": ")?.0.parse::<usize>().ok())
                .collect();
            if index == 2 {
                assert_eq!(rows, [4, 3]);
                assert!(evidence.contains("vmstat stdout excerpt"));
                assert!(evidence.contains("| us | 80 | 10 | -70 pp |"));
                assert!(!evidence.contains("pidstat"));
                assert_eq!(question, "And the CPU intervals?");
                return;
            }
            assert!(evidence.contains("pidstat stdout excerpt"));
            assert!(evidence.contains("Current minus Pinned"));
            assert!(evidence.contains("| Field | Pinned | Current | Change | Meaning |"));
            if index == 0 {
                assert_eq!(rows, [5, 2]);
                assert!(evidence.contains("| %CPU | 95.0 | 15.0 | -80 pp | Process CPU (%) |"));
                assert!(!evidence.contains("35.0"));
                assert_eq!(question, "Was the first interval quieter?");
            } else {
                assert_eq!(rows, [5, 4]);
                assert!(evidence.contains("| %CPU | 95.0 | 35.0 | -60 pp | Process CPU (%) |"));
                assert!(!evidence.contains("15.0"));
                assert_eq!(question, "Compare with the third reading.");
            }
        },
    );
}

#[test]
#[ignore = "reviews one paired interval and attaches just the summary columns"]
fn native_triage_reviews_only_compared_columns() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    for (file, pid, cpu) in [
        ("before.json", 58327, ["77.0", "15.0", "29.0"]),
        ("after.json", 58328, ["29.0", "25.0", "95.0"]),
    ] {
        let mut report = sample_report();
        let mut text = String::from("00:00:00 UID PID %CPU Command\n");
        for (i, value) in cpu.into_iter().enumerate() {
            text.push_str(&format!(
                "00:00:0{} 7721 {pid} {value} private-worker\n",
                i + 1
            ));
        }
        report["collection"]["samples"][4]["stdout"]["text"] = json!(text);
        fs::write(dir.join(file), report.to_string()).unwrap();
    }
    check_column_reviews(
        dir,
        "triage-column-analysis-ui.ps1",
        [
            "See [triage:1]. Omitted [triage:2].",
            "Compare [triage-extra:1] with [triage:1].",
        ],
        |index, evidence, question| {
            assert!(evidence.contains("After minus Before"));
            assert!(evidence.contains("| Field | Before | After | Change | Meaning |"));
            if index == 0 {
                assert!(
                    evidence
                        .contains("[triage:1] Interval 2 · pidstat · Before line 3 · After line 3")
                );
                assert!(evidence.contains("| %CPU | 15.0 | 25.0 | +10 pp | Process CPU (%) |"));
                assert!(!evidence.contains("77.0") && !evidence.contains("95.0"));
                assert_eq!(question, "Did CPU rise in this interval?");
            } else {
                assert!(evidence.contains(
                    "[triage-extra:1] Summary rows · pidstat · Before line 2 · After line 4"
                ));
                assert!(evidence.contains("| %CPU | 77.0 | 95.0 | +18 pp | Process CPU (%) |"));
                assert!(!evidence.contains("15.0") && !evidence.contains("25.0"));
                assert_eq!(question, "How did the peaks compare?");
            }
        },
    );
}

fn check_column_reviews<const N: usize>(
    dir: &std::path::Path,
    script: &str,
    answers: [&'static str; N],
    check: impl Fn(usize, &str, &Value) + Send + 'static,
) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approvals = dir.to_owned();
    let server = std::thread::spawn(move || {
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
            let evidence = messages[1 + index * 3]["content"].as_str().unwrap();
            check(index, evidence, &messages[2 + index * 3]["content"]);
            for hidden in [
                "private-",
                "SHA256:fixture",
                "7721",
                "58327",
                "58328",
                "29.0",
                "00:00:",
                "unrelated data",
                "sample ready",
            ] {
                assert!(
                    !request["messages"].to_string().contains(hidden),
                    "unexpected {hidden}"
                );
            }
            let reply = json!({"model":"fixture/model","choices":[{"message":{"content":answer}}]})
                .to_string();
            write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        }
        listener
    });
    super::super::drive_gui(script, dir);
    let listener = server.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
