use serde_json::{Value, json};
#[path = "support/triage_pair.rs"]
mod triage_pair;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const PROBES: [&str; 10] = [
    "uptime", "dmesg", "vmstat", "mpstat", "pidstat", "iostat", "free", "sar-dev", "sar-tcp", "top",
];

fn fixture(after: bool) -> Value {
    let probes: Vec<_> = PROBES
        .iter()
        .map(|id| json!({ "id": id, "command": id, "sampling": "Same sample setup" }))
        .collect();
    let mut samples: Vec<_> = PROBES
        .iter()
        .map(|id| {
            json!({
                "id": id, "status": "ok", "exit_status": 0,
                "started_unix_ms": 100, "finished_unix_ms": 200,
                "stdout": { "text": "", "at_byte_limit": false },
                "stderr": { "text": "", "at_byte_limit": false },
            })
        })
        .collect();
    if after {
        samples[1]["stdout"]["text"] = json!("System booted");
    } else {
        samples[1]["status"] = json!("permission-denied");
        samples[1]["exit_status"] = json!(1);
        samples[1]["stderr"]["text"] = json!("Operation not permitted");
    }
    let cpu = if after { "70 14 14" } else { "40 12 46" };
    samples[2]["stdout"]["text"] = json!(format!(
        "r b si so us sy id wa st\n99 1 42 42 95 4 1 0 0\n3 0 0 8 {cpu} 1 1\n"
    ));
    let utilization = if after { 75 } else { 20 };
    let latency = if after { "9.99" } else { "9.84" };
    samples[5]["stdout"]["text"] = json!(format!(
        "Device r/s await %util\nsda 3 {latency} {utilization}\n"
    ));
    let available = if after { 986 } else { 1200 };
    samples[6]["stdout"]["text"] = json!(format!(
        "total used free shared buff/cache available\nMem: 2048 650 320 0 120  {available}\n"
    ));
    let retransmits = if after { "0.30" } else { "0.10" };
    samples[8]["stdout"]["text"] = json!(format!(
        "11:11:12 atmptf/s estres/s retrans/s isegerr/s orsts/s\n11:11:13 0 0 {retransmits} 0 0\n"
    ));
    json!({
        "version": 1,
        "target": {
            "connection_generation": 1, "host": "lab.example", "user": "operator", "port": 22,
            "host_key_fingerprint": "SHA256:fixture-key", "deadline_seconds": 60,
            "max_bytes_per_stream": 16384, "probes": probes,
        },
        "collection": { "started_unix_ms": 100, "finished_unix_ms": 200, "supervisor_status": 0, "samples": samples },
        "findings": [{ "label": "Stale saved finding", "value": "This is regenerated from the samples" }],
    })
}

fn compare(directory: &Path, options: &[&str]) -> Output {
    triage_cli(directory, "compare-linux-triage", options)
}

fn triage_cli(directory: &Path, verb: &str, options: &[&str]) -> Output {
    cli(directory)
        .args([verb, "before report.json", "after report.json"])
        .args(options)
        .output()
        .unwrap()
}

fn cli(directory: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_w11term-cli"));
    command.current_dir(directory).env_remove("LOCALAPPDATA");
    command
}

#[test]
fn offline_search_pages_matching_lines_across_samples_and_streams() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut report = fixture(false);
    let samples = &mut report["collection"]["samples"];
    let mut output = String::from("unrelated private text\n");
    for index in 1..=52 {
        output.push_str(&format!("row {index} [WARN] [warn]\r\n"));
    }
    samples[0]["stdout"]["text"] = json!(output);
    samples[1]["stderr"]["text"] = json!("private line\n[Warn] denied");
    samples[1]["stderr"]["at_byte_limit"] = json!(true);
    samples[9]["stdout"]["text"] = json!("\n\n[warn] \u{1b}[31mfinal");
    fs::write(
        path.join("my report.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
    let search = |query: &str, options: &[&str]| -> Value {
        let output = cli(path)
            .args(["search-linux-triage", "my report.json", "--query", query])
            .args(options)
            .output()
            .unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let first = search("[warn]", &[]);
    assert_eq!(first["total"], 54);
    assert_eq!(first["offset"], 0);
    assert_eq!(first["limit"], 50);
    assert_eq!(first["rows"].as_array().unwrap().len(), 50);
    assert_eq!(first["rows"][49]["line"], 51);
    let page = search("[warn]", &["--limit", "2", "--offset", "51"]);
    assert_eq!(
        page,
        json!({
            "version": 1, "total": 54, "offset": 51, "limit": 2,
            "rows": [
                {"id": "uptime", "stream": "stdout", "line": 53,
                 "excerpt": "row 52 [WARN] [warn]", "at_byte_limit": false},
                {"id": "dmesg", "stream": "stderr", "line": 2,
                 "excerpt": "[Warn] denied", "at_byte_limit": true},
            ]
        })
    );
    let tail = search("[warn]", &["--offset", "53"]);
    let row = &tail["rows"][0];
    assert_eq!(row["id"], "top");
    assert_eq!(row["line"], 3);
    let excerpt = row["excerpt"].as_str().unwrap();
    assert!(excerpt.contains("final") && !excerpt.contains('\u{1b}'));
    let beyond = search(
        "[warn]",
        &["--offset", &usize::MAX.to_string(), "--limit", "500"],
    );
    assert_eq!(beyond["total"], 54);
    assert_eq!(beyond["rows"], json!([]));
    for needle in [
        "lab.example",
        "fixture-key",
        "Stale saved finding",
        "Same sample setup",
    ] {
        let empty = search(needle, &[]);
        assert_eq!(empty["rows"], json!([]));
        assert_eq!(empty["total"], 0);
        assert!(!empty.to_string().contains(needle));
    }
}

#[test]
fn offline_search_scopes_the_count_and_page_before_returning_literal_flags() {
    let dir = tempfile::tempdir().unwrap();
    let mut report = fixture(false);
    let samples = report["collection"]["samples"].as_array_mut().unwrap();
    for sample in samples {
        sample["stdout"]["text"] = json!("unrelated --config=/local");
        sample["stderr"]["text"] = json!("--config=first\n--CONFIG=second");
    }
    fs::write(
        dir.path().join("report"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
    let run = |options: &[&str]| {
        let output = cli(dir.path())
            .args(["search-linux-triage", "report", "--query=--config="])
            .args(options)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    assert_eq!(run(&[])["total"], 30);
    assert_eq!(run(&["--stream", "stdout"])["total"], 10);
    assert_eq!(run(&["--check", "pidstat"])["total"], 3);
    let page = run(&[
        "--check", "pidstat", "--stream", "stderr", "--offset", "1", "--limit", "1",
    ]);
    assert_eq!(page["total"], 2);
    assert_eq!(
        page["rows"],
        json!([{"id":"pidstat","stream":"stderr","line":2,"excerpt":"--CONFIG=second","at_byte_limit":false}])
    );
}

#[test]
fn offline_search_has_help_and_returns_json_errors_for_bad_options_or_reports() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("report"),
        serde_json::to_vec(&fixture(false)).unwrap(),
    )
    .unwrap();
    fs::write(path.join("broken"), b"{}").unwrap();
    let run = |args: &[&str]| {
        cli(path)
            .arg("search-linux-triage")
            .args(args)
            .output()
            .unwrap()
    };
    let help = run(&["--help"]);
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("REPORT --query TEXT")
    );
    let long = "x".repeat(257);
    for args in [
        &["--query", "needle"][..],
        &["report"],
        &["report", "--query"],
        &["report", "--query", ""],
        &["report", "--query", &long],
        &["report", "--query", "a\nb"],
        &["report", "--query", "x", "--query", "y"],
        &["report", "--query=", "--stream", "stdout"],
        &["report", "--query", "x", "--query=--config"],
        &["report", "--query=--config", "--query", "x"],
        &["report", "--query", "x", "--stream", "both"],
        &["report", "--query", "x", "--check", "missing"],
        &[
            "report", "--query", "x", "--stream", "stderr", "--stream", "stdout",
        ],
        &[
            "report", "--query", "x", "--check", "pidstat", "--check", "top",
        ],
        &["report", "--query", "x", "--limit", "0"],
        &["report", "--query", "x", "--limit", "501"],
        &["report", "--query", "x", "--offset", "-1"],
        &["report", "--query", "x", "--offset", "1", "--offset", "2"],
        &["report", "--query", "x", "--pid", "1"],
        &["missing", "--query", "x"],
        &["broken", "--query", "x"],
    ] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(1), "{args:?} {output:?}");
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["ok"], false);
        assert!(!error["error"].as_str().unwrap().is_empty());
    }
}

fn save_budget_settings(directory: &Path, options: &[&str]) -> Output {
    cli(directory)
        .arg("save-linux-triage-budget-settings")
        .args(options)
        .output()
        .unwrap()
}

const BATCH_BEFORE: &str = "batch before/summary.json";
const BATCH_AFTER: &str = "batch after/summary.json";

fn compare_batches(directory: &Path, options: &[&str]) -> Output {
    batch_cli(directory, "compare-linux-triage-batches", options)
}

fn check_batches(directory: &Path, options: &[&str]) -> Output {
    batch_cli(directory, "check-linux-triage-batches", options)
}

fn batch_cli(directory: &Path, verb: &str, options: &[&str]) -> Output {
    cli(directory)
        .args([verb, BATCH_BEFORE, BATCH_AFTER])
        .args(options)
        .output()
        .unwrap()
}

fn write_batch_summary(directory: &Path, summary: &str, outcome: &str, targets: Value) {
    let path = directory.join(summary);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        path,
        serde_json::to_vec(&json!({
            "kind": "w11term-linux-triage-batch", "schema_version": 1,
            "outcome": outcome, "targets": targets,
        }))
        .unwrap(),
    )
    .unwrap();
}

fn write_batch_fixtures(directory: &Path) {
    for (summary, targets) in [
        (
            BATCH_BEFORE,
            json!([
                {"endpoint":"operator@lab.example:22", "pane":11, "connection_generation":21,
                 "status":"collected", "report":"host-01.json"},
                {"endpoint":"operator@old.example:2222", "pane":12, "connection_generation":22,
                 "status":"failed", "error":"The old endpoint refused collection"},
                {"endpoint":"operator@rotate.example:2200", "pane":13, "connection_generation":23,
                 "status":"collected", "report":"host-03.json"},
            ]),
        ),
        (
            BATCH_AFTER,
            json!([
                {"endpoint":"operator@ROTATE.example:2200", "pane":31, "connection_generation":41,
                 "status":"collected", "report":"host-01.json"},
                {"endpoint":"operator@new.example:2223", "pane":32, "connection_generation":42,
                 "status":"failed", "error":"The new endpoint did not respond"},
                {"endpoint":"operator@LAB.EXAMPLE:22", "pane":33, "connection_generation":43,
                 "status":"collected", "report":"host-03.json"},
            ]),
        ),
    ] {
        write_batch_summary(directory, summary, "partial", targets);
    }
}

fn summarize_batch(directory: &Path, options: &[&str]) -> Output {
    cli(directory)
        .args(["summarize-linux-triage-batch", BATCH_BEFORE])
        .args(options)
        .output()
        .unwrap()
}

#[test]
fn single_batch_summary_preserves_host_slots_and_only_exports_typed_readings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_batch_fixtures(path);
    let mut report = fixture(false);
    report["target"]["connection_generation"] = json!(21);
    let bytes = serde_json::to_vec(&report).unwrap();
    fs::write(path.join("batch before/host-01.json"), &bytes).unwrap();

    let output = summarize_batch(path, &[]);
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let text = std::str::from_utf8(&output.stdout).unwrap();
    let summary: Value = serde_json::from_str(text).unwrap();
    assert_eq!(summary["kind"], "w11term-linux-triage-host-metrics");
    assert_eq!(summary["schema_version"], 1);
    let hosts = summary["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 3);
    for (index, status) in ["collected", "failed", "unavailable"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(hosts[index]["host"], index + 1);
        assert_eq!(hosts[index]["status"], status);
    }
    assert_eq!(hosts[0]["checks_complete"], 9);
    assert_eq!(hosts[0]["checks_total"], 10);
    let readings = &hosts[0]["readings"];
    assert_eq!(
        readings["cpu_busy"],
        json!({
            "amount":52.0, "unit":"percent", "partial":false, "check":"vmstat", "line":3,
        })
    );
    assert_eq!(readings["system_io_wait"]["amount"], 1.0);
    assert_eq!(readings["available_memory"]["amount"], 1200.0);
    assert_eq!(readings["available_memory"]["unit"], "mebibytes");
    assert_eq!(readings["io_latency"]["unit"], "milliseconds");
    assert_eq!(readings["tcp_retransmits"]["unit"], "events_per_second");
    for host in &hosts[1..] {
        assert_eq!(host["checks_complete"], Value::Null);
        assert_eq!(host["checks_total"], Value::Null);
        let missing = host["readings"].as_object().unwrap();
        assert_eq!(missing.len(), 6);
        assert!(missing.values().all(Value::is_null));
    }
    assert_eq!(readings["io_latency"]["amount"], 9.84);
    assert_eq!(readings["tcp_retransmits"]["amount"], 0.1);
    assert_eq!(readings.get("interface_traffic"), Some(&Value::Null));

    // A valid report belonging to the wrong host must stay unavailable.
    fs::write(path.join("batch before/host-03.json"), bytes).unwrap();
    let markdown = summarize_batch(path, &["--format", "markdown"]);
    assert!(markdown.status.success(), "{markdown:?}");
    let table = std::str::from_utf8(&markdown.stdout).unwrap();
    assert!(table.contains("| Metric | Host 1 | Host 2 | Host 3 |"));
    assert!(table.contains(
        "| Coverage | 9 of 10 checks complete | Collection failed | Report unavailable |"
    ));
    assert!(table.contains("| Peak average I/O latency | 9.84 ms | — | — |"));
    for excluded in [
        "operator",
        ".example",
        "fixture-key",
        "sda",
        "The old endpoint",
        "Operation not permitted",
        "Stale saved finding",
        "3 0 0 8 40 12",
    ] {
        assert!(!table.contains(excluded), "{excluded}");
        assert!(!text.contains(excluded), "{excluded}");
    }

    let saved = summarize_batch(path, &["--format", "markdown", "--output-file", "hosts.md"]);
    assert!(saved.status.success(), "{saved:?}");
    let receipt: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(receipt["result"]["path"], json!(path.join("hosts.md")));
    let collision = summarize_batch(path, &["--output-file", "hosts.md"]);
    assert_eq!(collision.status.code(), Some(1), "{collision:?}");
    assert_eq!(fs::read(path.join("hosts.md")).unwrap(), markdown.stdout);
}

#[test]
fn single_batch_summary_distinguishes_a_partial_zero_from_no_reading() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_batch_fixtures(path);
    let mut report = fixture(false);
    report["target"]["connection_generation"] = json!(21);
    let vmstat = &mut report["collection"]["samples"][2];
    vmstat["stdout"]["text"] =
        json!("r b si so us sy id wa st\n1 0 0 0 2 1 97 0 0\n1 0 0 0 0 0 100 0 0\n");
    vmstat["stdout"]["at_byte_limit"] = json!(true);
    vmstat["status"] = json!("output-limit");
    fs::write(
        path.join("batch before/host-01.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();

    let output = summarize_batch(path, &[]);
    assert!(output.status.success(), "{output:?}");
    let data: Value = serde_json::from_slice(&output.stdout).unwrap();
    let reading = &data["hosts"][0]["readings"]["cpu_busy"];
    assert_eq!(reading["amount"], 0.0);
    assert_eq!(reading["partial"], true);
    assert!(data["hosts"][1]["readings"]["cpu_busy"].is_null());
    let output = summarize_batch(path, &["--format", "markdown"]);
    assert!(output.status.success(), "{output:?}");
    let table = std::str::from_utf8(&output.stdout).unwrap();
    assert!(table.lines().any(|row| row.starts_with("| Peak CPU busy |") && row.contains(" · Partial | — | — |")), "{table}");
}

#[test]
fn single_batch_summary_handles_failed_collections_and_rejects_invalid_formats() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_batch_summary(
        path,
        BATCH_BEFORE,
        "failed",
        json!([
            {"endpoint":"operator@lab.example:22", "pane":11, "connection_generation":21,
             "status":"failed", "error":"private failure"},
            {"endpoint":"operator@old.example:2222", "pane":12, "connection_generation":22,
             "status":"failed", "error":"another private failure"},
        ]),
    );
    let output = summarize_batch(path, &["--format", "json"]);
    assert!(output.status.success(), "{output:?}");
    let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["hosts"].as_array().unwrap().len(), 2);
    assert_eq!(summary["hosts"][0]["status"], "failed");
    assert_eq!(summary["hosts"][1]["status"], "failed");
    let markdown = summarize_batch(path, &["--format", "markdown"]);
    assert!(markdown.status.success(), "{markdown:?}");
    let table = std::str::from_utf8(&markdown.stdout).unwrap();
    assert!(table.contains("| Coverage | Collection failed | Collection failed |"));
    assert!(!table.contains("private failure"));
    assert!(!summary.to_string().contains("private failure"));

    for flags in [
        &["--format", "csv"][..],
        &["--format", "json", "--format", "markdown"],
        &["--output-file", "a", "--output-file", "b"],
        &["--output-file", "--format", "json"],
        &["--format"],
        &["--query", "ignored"],
    ] {
        let invalid = summarize_batch(path, flags);
        assert_eq!(invalid.status.code(), Some(1), "{invalid:?}");
        assert!(invalid.stdout.is_empty());
        let error: Value = serde_json::from_slice(&invalid.stderr).unwrap();
        assert_eq!(error["ok"], false);
    }
    fs::write(path.join(BATCH_BEFORE), b"{}").unwrap();
    let broken = summarize_batch(path, &["--output-file", "result.json"]);
    assert_eq!(broken.status.code(), Some(1));
    assert!(!path.join("result.json").exists());
}

#[test]
fn triage_batch_budgets_prioritize_breaches_and_save_inconclusive_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_batch_fixtures(path);
    for (summary, pane, generation, host) in [
        (BATCH_BEFORE, 14, 24, "missing.example"),
        (BATCH_AFTER, 34, 44, "MISSING.example"),
    ] {
        let file = path.join(summary);
        let mut summary: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        summary["targets"].as_array_mut().unwrap().push(json!({
            "endpoint": format!("operator@{host}:2224"), "pane": pane, "connection_generation": generation,
            "status": "collected", "report": "host-04.json",
        }));
        fs::write(file, serde_json::to_vec(&summary).unwrap()).unwrap();
    }
    for (file, generation, host, port, after, key) in [
        (
            "batch before/host-01.json",
            21,
            "lab.example",
            22,
            false,
            "fixture-key",
        ),
        (
            "batch after/host-03.json",
            43,
            "LAB.EXAMPLE",
            22,
            true,
            "fixture-key",
        ),
        (
            "batch before/host-03.json",
            23,
            "rotate.example",
            2200,
            false,
            "original-key",
        ),
        (
            "batch after/host-01.json",
            41,
            "ROTATE.example",
            2200,
            true,
            "replacement-key",
        ),
        (
            "batch before/host-04.json",
            24,
            "missing.example",
            2224,
            false,
            "fixture-key",
        ),
    ] {
        let mut report = fixture(after);
        report["target"]["connection_generation"] = json!(generation);
        report["target"]["host"] = json!(host);
        report["target"]["port"] = json!(port);
        report["target"]["host_key_fingerprint"] = json!(format!("SHA256:{key}"));
        fs::write(path.join(file), serde_json::to_vec(&report).unwrap()).unwrap();
    }

    for (maximum, expected_exit, outcome, passed, exceeded, saved_name) in [
        ("31.99", 2, "exceeded", 0, 1, "breach.json"),
        ("32.00", 1, "inconclusive", 1, 0, "inconclusive.json"),
    ] {
        let budget = ["--max-cpu-busy-increase-pp", maximum];
        let output = check_batches(path, &budget);
        assert_eq!(output.status.code(), Some(expected_exit), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["kind"], "w11term-linux-triage-batch-check");
        assert_eq!(report["schema_version"], 1);
        assert_eq!(report["before"]["outcome"], "partial");
        assert_eq!(report["after"]["outcome"], "partial");
        assert_eq!(report["outcome"], outcome);
        assert_eq!(
            report["counts"],
            json!({"passed":passed,"exceeded":exceeded,"inconclusive":4})
        );
        let rows = report["rows"].as_array().unwrap();
        let endpoints: Vec<_> = rows
            .iter()
            .map(|row| row["endpoint"].as_str().unwrap())
            .collect();
        assert_eq!(
            endpoints,
            [
                "operator@lab.example:22",
                "operator@old.example:2222",
                "operator@rotate.example:2200",
                "operator@missing.example:2224",
                "operator@new.example:2223",
            ]
        );
        assert_eq!(
            rows[0]["before"],
            json!({"status":"collected","pane":11,"connection_generation":21,"report":"host-01.json"})
        );
        assert_eq!(
            rows[0]["after"],
            json!({"status":"collected","pane":33,"connection_generation":43,"report":"host-03.json"})
        );
        let direct = cli(path)
            .args([
                "check-linux-triage",
                "batch before/host-01.json",
                "batch after/host-03.json",
            ])
            .args(budget)
            .output()
            .unwrap();
        assert_eq!(
            direct.status.code(),
            Some(if exceeded == 1 { 2 } else { 0 }),
            "{direct:?}"
        );
        let single: Value = serde_json::from_slice(&direct.stdout).unwrap();
        assert_eq!(rows[0]["check"], single);
        assert_eq!(rows[0]["outcome"], single["outcome"]);
        assert_eq!(rows[0]["check"]["limits"][0]["observed"], 32.0);
        assert!(rows[0].get("issues").is_none());

        for row in &rows[1..] {
            assert_eq!(row["outcome"], "inconclusive");
            assert!(row.get("check").is_none(), "{row}");
        }
        assert_eq!(
            rows[1]["issues"],
            json!([
                {"code":"collection_failed", "side":"before", "reason":"The old endpoint refused collection"},
                {"code":"absent", "side":"after"},
            ])
        );
        for (row, reason) in [
            (&rows[2], "different SSH endpoints or host keys"),
            (&rows[3], "Opening the After Linux triage report"),
        ] {
            let issues = row["issues"].as_array().unwrap();
            assert_eq!(issues.len(), 1);
            assert_eq!(issues[0]["code"], "report_pair_unavailable");
            assert!(issues[0].get("side").is_none());
            assert!(
                issues[0]["reason"].as_str().unwrap().contains(reason),
                "{row}"
            );
        }
        assert_eq!(
            rows[4]["issues"],
            json!([
                {"code":"absent", "side":"before"},
                {"code":"collection_failed", "side":"after", "reason":"The new endpoint did not respond"},
            ])
        );

        let save = [&budget[..], &["--output-file", saved_name]].concat();
        let saved = check_batches(path, &save);
        assert_eq!(saved.status.code(), Some(expected_exit), "{saved:?}");
        assert!(saved.stderr.is_empty(), "{saved:?}");
        let receipt: Value = serde_json::from_slice(&saved.stdout).unwrap();
        assert_eq!(receipt["ok"], true);
        assert_eq!(receipt["result"]["path"], json!(path.join(saved_name)));
        let original = fs::read(path.join(saved_name)).unwrap();
        assert_eq!(original, output.stdout);
        let collision = check_batches(path, &save);
        assert_eq!(collision.status.code(), Some(1), "{collision:?}");
        let collision: Value = serde_json::from_slice(&collision.stderr).unwrap();
        assert_eq!(collision["ok"], false);
        assert_eq!(fs::read(path.join(saved_name)).unwrap(), original);
    }
}

#[test]
fn triage_batch_budgets_pass_with_verified_pairs_and_replay_saved_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (summary, hosts) in [
        (
            BATCH_BEFORE,
            [
                ("lab.example", 11, 21, false),
                ("quiet.example", 12, 22, false),
            ],
        ),
        (
            BATCH_AFTER,
            [
                ("QUIET.EXAMPLE", 32, 42, false),
                ("LAB.EXAMPLE", 33, 43, true),
            ],
        ),
    ] {
        let folder = path.join(summary).parent().unwrap().to_path_buf();
        fs::create_dir(&folder).unwrap();
        let mut targets = Vec::new();
        for (index, (host, pane, generation, after)) in hosts.into_iter().enumerate() {
            let name = format!("host-{:02}.json", index + 1);
            let mut report = fixture(after);
            report["target"]["host"] = json!(host);
            report["target"]["connection_generation"] = json!(generation);
            fs::write(folder.join(&name), serde_json::to_vec(&report).unwrap()).unwrap();
            targets.push(json!({
                "endpoint":format!("operator@{host}:22"), "pane":pane, "connection_generation":generation,
                "status":"collected", "report":name,
            }));
        }
        write_batch_summary(path, summary, "complete", json!(targets));
    }
    let budget = ["--max-cpu-busy-increase-pp", "32.00"];
    let inline = check_batches(path, &budget);
    assert_eq!(inline.status.code(), Some(0), "{inline:?}");
    let report: Value = serde_json::from_slice(&inline.stdout).unwrap();
    assert_eq!(report["outcome"], "passed");
    assert_eq!(
        report["counts"],
        json!({"passed":2,"exceeded":0,"inconclusive":0})
    );
    for (row, (endpoint, amount)) in report["rows"].as_array().unwrap().iter().zip([
        ("operator@lab.example:22", 32.0),
        ("operator@quiet.example:22", 0.0),
    ]) {
        assert_eq!(row["endpoint"], endpoint);
        assert_eq!(row["outcome"], "passed");
        assert_eq!(row["check"]["limits"][0]["observed"], amount);
    }
    let settings = save_budget_settings(path, &budget);
    assert!(settings.status.success(), "{settings:?}");
    fs::write(path.join("budget settings.json"), &settings.stdout).unwrap();
    let replay = check_batches(path, &["--settings-file", "budget settings.json"]);
    assert_eq!(replay.status.code(), Some(0), "{replay:?}");
    assert_eq!(replay.stdout, inline.stdout);
}

#[test]
fn triage_batch_budgets_reject_invalid_or_ambiguous_input_without_publishing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_batch_fixtures(path);
    let before = path.join(BATCH_BEFORE);
    let original: Value = serde_json::from_slice(&fs::read(&before).unwrap()).unwrap();
    let mut invalid_version = original.clone();
    invalid_version["schema_version"] = json!(99);
    let mut duplicate = original;
    duplicate["targets"][1]["endpoint"] = json!("operator@LAB.EXAMPLE:22");
    for (summary, reason) in [
        (invalid_version, "Unsupported Linux triage batch format"),
        (
            duplicate,
            "Before Linux triage batch repeats an SSH endpoint",
        ),
    ] {
        fs::write(&before, serde_json::to_vec(&summary).unwrap()).unwrap();
        let rejected = check_batches(
            path,
            &[
                "--max-cpu-busy-increase-pp",
                "32",
                "--output-file",
                "rejected budget.json",
            ],
        );
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert!(rejected.stdout.is_empty(), "{rejected:?}");
        let reply: Value = serde_json::from_slice(&rejected.stderr).unwrap();
        assert_eq!(reply["ok"], false);
        assert!(reply["error"].as_str().unwrap().contains(reason), "{reply}");
        assert!(!path.join("rejected budget.json").exists());
    }
}

#[test]
fn triage_batch_matrix_is_ordered_and_does_not_require_report_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_batch_fixtures(path);

    let output = compare_batches(path, &[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({
            "kind": "w11term-linux-triage-batch-comparison", "schema_version": 1,
            "before": {"path": path.join("batch before").join("summary.json"), "outcome": "partial"},
            "after": {"path": path.join("batch after").join("summary.json"), "outcome": "partial"},
            "rows": [
                {"endpoint":"operator@lab.example:22", "has_report_pair":true,
                 "before":{"status":"collected", "pane":11, "connection_generation":21, "report":"host-01.json"},
                 "after":{"status":"collected", "pane":33, "connection_generation":43, "report":"host-03.json"}},
                {"endpoint":"operator@old.example:2222", "has_report_pair":false,
                 "before":{"status":"failed", "pane":12, "connection_generation":22, "error":"The old endpoint refused collection"},
                 "after":{"status":"absent"}},
                {"endpoint":"operator@rotate.example:2200", "has_report_pair":true,
                 "before":{"status":"collected", "pane":13, "connection_generation":23, "report":"host-03.json"},
                 "after":{"status":"collected", "pane":31, "connection_generation":41, "report":"host-01.json"}},
                {"endpoint":"operator@new.example:2223", "has_report_pair":false,
                 "before":{"status":"absent"},
                 "after":{"status":"failed", "pane":32, "connection_generation":42, "error":"The new endpoint did not respond"}},
            ],
        })
    );
    let text = compare_batches(path, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.starts_with("Linux triage batch comparison"), "{text}");
    assert!(
        text.contains("The old endpoint refused collection"),
        "{text}"
    );
    assert!(text.contains("The new endpoint did not respond"), "{text}");
    let mut previous = 0;
    for endpoint in [
        "operator@lab.example:22",
        "operator@old.example:2222",
        "operator@rotate.example:2200",
        "operator@new.example:2223",
    ] {
        let position = text.find(endpoint).unwrap();
        assert!(position > previous, "{text}");
        previous = position;
    }

    let destination = path.join("matrix.json");
    let saved = compare_batches(path, &["--output-file", "matrix.json"]);
    assert!(saved.status.success(), "{saved:?}");
    let receipt: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    assert_eq!(receipt["result"]["path"], json!(destination));
    assert_eq!(fs::read(destination).unwrap(), output.stdout);

    for summary in [BATCH_BEFORE, BATCH_AFTER] {
        let file = path.join(summary);
        let mut summary: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        summary["outcome"] = json!("failed");
        for target in summary["targets"].as_array_mut().unwrap() {
            target.as_object_mut().unwrap().remove("report");
            target["status"] = json!("failed");
            target["error"] = json!("Every collection failed in this batch");
        }
        fs::write(file, serde_json::to_vec(&summary).unwrap()).unwrap();
    }
    let failed = compare_batches(path, &[]);
    assert!(failed.status.success(), "{failed:?}");
    let failed: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(failed["before"]["outcome"], "failed");
    assert_eq!(failed["after"]["outcome"], "failed");
    assert_eq!(failed["rows"].as_array().unwrap().len(), 4);
    assert!(
        failed["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["has_report_pair"].as_bool() == Some(false))
    );
}

#[test]
fn triage_batch_selected_report_pair_exports_and_reopens_without_its_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_batch_fixtures(path);
    let files = ["batch before/host-01.json", "batch after/host-03.json"];
    for (index, (file, generation)) in files.into_iter().zip([21, 43]).enumerate() {
        let mut report = fixture(index == 1);
        report["target"]["connection_generation"] = json!(generation);
        if index == 1 {
            report["target"]["host"] = json!("LAB.EXAMPLE");
        }
        fs::write(path.join(file), serde_json::to_vec(&report).unwrap()).unwrap();
    }
    let view = ["--scope", "disks", "--query", "busy", "--changes-only"];
    let selected = [&["--endpoint", "operator@lAb.Example:22"][..], &view].concat();
    let direct = |options: &[&str]| {
        cli(path)
            .arg("compare-linux-triage")
            .args(files)
            .args(view)
            .args(options)
            .output()
            .unwrap()
    };
    let structured = compare_batches(path, &selected);
    let direct_json = direct(&[]);
    assert!(structured.status.success(), "{structured:?}");
    assert!(direct_json.status.success(), "{direct_json:?}");
    assert_eq!(structured.stdout, direct_json.stdout);
    let report: Value = serde_json::from_slice(&structured.stdout).unwrap();
    assert_eq!(report["same_endpoint"], true);
    assert_eq!(report["before"]["file_name"], "host-01.json");
    assert_eq!(report["after"]["file_name"], "host-03.json");
    assert_eq!(report["changes"].as_array().unwrap().len(), 1);
    assert_eq!(report["changes"][0]["title"], "sda · Peak device busy time");
    assert_eq!(report["changes"][0]["delta"]["amount"], 55.0);

    let columns = compare_batches(path, &[selected.as_slice(), &["--columns"]].concat());
    assert!(columns.status.success(), "{columns:?}");
    let fields: Value = serde_json::from_slice(&columns.stdout).unwrap();
    assert_eq!(fields["probe_id"], "iostat");
    assert_eq!(fields["fields"][3]["delta"], "+55 pp");
    assert_eq!(columns.stdout, direct(&["--columns"]).stdout);

    let text_options = ["--format", "text"];
    let text = compare_batches(path, &[selected.as_slice(), &text_options].concat());
    let direct_text = direct(&text_options);
    assert!(text.status.success(), "{text:?}");
    assert!(direct_text.status.success(), "{direct_text:?}");
    assert_eq!(text.stdout, direct_text.stdout);

    let saved_name = "selected report pair.w11triage";
    let settings = save_budget_settings(path, &["--max-cpu-busy-increase-pp", "31.99"]);
    assert!(settings.status.success(), "{settings:?}");
    fs::write(path.join("limits.json"), settings.stdout).unwrap();
    let export = [
        selected.as_slice(),
        &["--settings-file", "limits.json"],
        &["--format", "bundle", "--output-file", saved_name],
    ]
    .concat();
    let saved = compare_batches(path, &export);
    assert!(saved.status.success(), "{saved:?}");
    let bytes = fs::read(path.join(saved_name)).unwrap();
    let collision = compare_batches(path, &export);
    assert_eq!(collision.status.code(), Some(1), "{collision:?}");
    assert_eq!(fs::read(path.join(saved_name)).unwrap(), bytes);
    for folder in ["batch before", "batch after"] {
        fs::rename(path.join(folder), path.join(format!("moved {folder}"))).unwrap();
    }
    fs::remove_file(path.join("limits.json")).unwrap();
    let verdict = cli(path)
        .args(["check-linux-triage", saved_name])
        .output()
        .unwrap();
    assert_eq!(verdict.status.code(), Some(2), "{verdict:?}");
    let reopened = cli(path)
        .args(["compare-linux-triage", saved_name])
        .output()
        .unwrap();
    assert!(reopened.status.success(), "{reopened:?}");
    assert_eq!(reopened.stdout, structured.stdout);
    let reopened = cli(path)
        .args(["compare-linux-triage", saved_name, "--columns"])
        .output()
        .unwrap();
    assert!(reopened.status.success(), "{reopened:?}");
    assert_eq!(reopened.stdout, columns.stdout);
}

#[test]
fn triage_batch_selected_pair_rejects_missing_unpaired_and_rotated_reports() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    write_batch_fixtures(path);
    for (index, (file, generation, host, fingerprint)) in [
        (
            "batch before/host-03.json",
            23,
            "rotate.example",
            "SHA256:before-key",
        ),
        (
            "batch after/host-01.json",
            41,
            "ROTATE.example",
            "SHA256:after-key",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut report = fixture(index == 1);
        report["target"]["connection_generation"] = json!(generation);
        report["target"]["host"] = json!(host);
        report["target"]["port"] = json!(2200);
        report["target"]["host_key_fingerprint"] = json!(fingerprint);
        fs::write(path.join(file), serde_json::to_vec(&report).unwrap()).unwrap();
    }
    for (options, reason) in [
        (
            &[
                "--endpoint",
                "operator@lab.example:22",
                "--format",
                "bundle",
            ][..],
            "Opening the Before Linux triage report",
        ),
        (
            &[
                "--endpoint",
                "operator@old.example:2222",
                "--format",
                "bundle",
            ],
            "absent from the After batch",
        ),
        (
            &[
                "--endpoint",
                "operator@rotate.example:2200",
                "--format",
                "bundle",
            ],
            "different SSH endpoints or host keys",
        ),
        (
            &["--format", "bundle"],
            "--format bundle requires --endpoint",
        ),
        (
            &["--scope", "summary"],
            "Scope and filtering require --endpoint",
        ),
        (&["--columns"], "--columns requires --endpoint"),
    ] {
        let output = compare_batches(
            path,
            &[options, &["--output-file", "unpublished.w11triage"]].concat(),
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(reply["ok"], false);
        assert!(reply["error"].as_str().unwrap().contains(reason), "{reply}");
        assert!(!path.join("unpublished.w11triage").exists());
    }
}

#[test]
fn comparison_bundle_reopens_without_sources_and_keeps_the_saved_scope() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (name, after) in [("before report.json", false), ("after report.json", true)] {
        fs::write(
            path.join(name),
            serde_json::to_vec(&fixture(after)).unwrap(),
        )
        .unwrap();
    }
    let view_options = ["--scope", "disks", "--changes-only", "--query", "busy"];
    let view = compare(path, &view_options);
    assert!(view.status.success(), "{view:?}");
    let displayed: Value = serde_json::from_slice(&view.stdout).unwrap();
    assert_eq!(displayed["changes"].as_array().unwrap().len(), 1);
    assert_eq!(
        displayed["changes"][0]["title"],
        "sda · Peak device busy time"
    );
    let baseline_check = triage_cli(
        path,
        "check-linux-triage",
        &["--max-cpu-busy-increase-pp", "10"],
    );
    assert_eq!(baseline_check.status.code(), Some(2), "{baseline_check:?}");

    let name = "saved comparison.w11triage";
    let saved = compare(
        path,
        &[
            view_options.as_slice(),
            &["--format", "bundle", "--output-file", name],
        ]
        .concat(),
    );
    assert!(saved.status.success(), "{saved:?}");
    for original in ["before report.json", "after report.json"] {
        fs::remove_file(path.join(original)).unwrap();
    }
    let reopened = cli(path)
        .args(["compare-linux-triage", name])
        .output()
        .unwrap();
    assert!(reopened.status.success(), "{reopened:?}");
    assert_eq!(reopened.stdout, view.stdout);
    let overridden = cli(path)
        .args([
            "compare-linux-triage",
            name,
            "--scope",
            "summary",
            "--all-rows",
            "--query",
            "",
        ])
        .output()
        .unwrap();
    assert!(overridden.status.success(), "{overridden:?}");
    let overridden: Value = serde_json::from_slice(&overridden.stdout).unwrap();
    assert!(overridden.get("filter").is_none());
    assert_eq!(overridden["changes"][0]["title"], "dmesg check status");
    let checked = cli(path)
        .args([
            "check-linux-triage",
            name,
            "--max-cpu-busy-increase-pp",
            "10",
        ])
        .output()
        .unwrap();
    assert_eq!(checked.status.code(), baseline_check.status.code());
    assert_eq!(checked.stdout, baseline_check.stdout);

    let mut contents: Value = serde_json::from_slice(&fs::read(path.join(name)).unwrap()).unwrap();
    contents["sources"][1]["report"]["collection"]["samples"][2]["id"] = json!("wrong sample");
    fs::write(
        path.join("invalid.w11triage"),
        serde_json::to_vec(&contents).unwrap(),
    )
    .unwrap();
    let rejected = cli(path)
        .args(["compare-linux-triage", "invalid.w11triage"])
        .output()
        .unwrap();
    assert!(!rejected.status.success(), "{rejected:?}");
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("Validating the After triage report")
    );
}

#[test]
fn triage_bundle_rechecks_embedded_limits_and_only_reexports_them_on_request() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    reports(path, fixture(true));
    let flags = [
        "--max-cpu-busy-increase-pp",
        "31.99",
        "--max-io-latency-increase-ms",
        "sda=0.15",
    ];
    let expected = checked(path, &flags, 2);
    let settings = save_budget_settings(path, &flags);
    assert!(settings.status.success(), "{settings:?}");
    let policy = "private settings.json";
    fs::write(path.join(policy), &settings.stdout).unwrap();
    let name = "pair.w11triage";
    let saved = compare(
        path,
        &[
            "--format",
            "bundle",
            "--settings-file",
            policy,
            "--scope",
            "disks",
            "--query",
            "busy",
            "--output-file",
            name,
        ],
    );
    assert!(saved.status.success(), "{saved:?}");
    let bytes = fs::read(path.join(name)).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(policy));
    let mut contents: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(contents["version"], 1);
    assert_eq!(
        contents["budget_settings"],
        serde_json::from_slice::<Value>(&settings.stdout).unwrap()
    );
    assert!(contents.get("verdict").is_none());
    let override_flags = ["--max-cpu-busy-increase-pp", "32"];
    let passing = checked(path, &override_flags, 0);
    for input in [policy, "before report.json", "after report.json"] {
        fs::remove_file(path.join(input)).unwrap();
    }
    let check = |args: &[&str], exit: i32| {
        let output = cli(path)
            .args(["check-linux-triage", name])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    assert_eq!(check(&[], 2), expected);
    assert_eq!(check(&override_flags, 0), passing);
    let replacement = save_budget_settings(path, &override_flags);
    assert!(replacement.status.success(), "{replacement:?}");
    fs::write(path.join(policy), replacement.stdout).unwrap();
    assert_eq!(check(&["--settings-file", policy], 0), passing);
    assert_eq!(check(&[], 2), expected);

    let export = |options: &[&str]| {
        let output = cli(path)
            .args(["compare-linux-triage", name, "--format", "bundle"])
            .args(options)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let plain = export(&[]);
    assert!(plain.get("budget_settings").is_none());
    assert_eq!(plain["filter"], contents["filter"]);
    assert_eq!(
        export(&["--settings-file", policy])["budget_settings"]["options"]["limits"],
        json!([{"metric": "cpu_busy", "maximum": "32.00"}])
    );

    // Check the actual reports again, even when the bundle carries a verdict-like field.
    contents["verdict"] = json!("passed");
    contents["sources"][1]["report"]["target"]["host_key_fingerprint"] = json!("SHA256:rotated");
    fs::write(path.join(name), contents.to_string()).unwrap();
    assert_eq!(check(&[], 1)["limits"][0]["reason"], "different_endpoint");
}

#[test]
fn triage_bundle_validates_embedded_settings_even_when_replaced_or_omitted_from_export() {
    use w11term::triage_comparison::Comparison;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    reports(path, fixture(true));
    let plain = compare(path, &["--format", "bundle"]);
    assert!(plain.status.success(), "{plain:?}");
    let mut contents: Value = serde_json::from_slice(&plain.stdout).unwrap();
    assert!(contents.get("budget_settings").is_none());
    let name = "untrusted.w11triage";
    let file = path.join(name);
    fs::write(&file, plain.stdout).unwrap();
    let (model, filter, limits) = Comparison::load_bundle_with_budgets(&file).unwrap();
    assert!(limits.is_none());
    let mut output = Vec::new();
    assert!(
        model
            .write_bundle_with_budgets(&filter, None, Some(&[]), &mut output)
            .is_err()
    );
    assert!(output.is_empty());
    let missing = cli(path)
        .args(["check-linux-triage", name])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(missing.stdout.is_empty());

    let limit = json!({"metric":"cpu_busy", "maximum":"32.00"});
    for settings in [
        Value::Null,
        json!({"schema_version":2,"options":{"limits":[limit]}}),
        json!({"schema_version":1,"options":{"limits":[]}}),
        json!({"schema_version":1,"options":{"limits":[limit,limit]}}),
        json!({"schema_version":1,"options":{"limits":[{"metric":"cpu_busy","maximum":"32.001"}]}}),
        json!({"schema_version":1,"options":{"limits":[limit]},"path":"policy.json"}),
    ] {
        contents["budget_settings"] = settings;
        fs::write(&file, contents.to_string()).unwrap();
        assert!(Comparison::load_bundle(&file).is_err());
    }
    contents["budget_settings"] = json!({"schema_version":1,"options":{"limits":[limit]}});
    let valid = contents.to_string();
    assert!(valid.contains("\"schema_version\":1"));
    let duplicate = valid.replace(
        "\"schema_version\":1",
        "\"schema_version\":2,\"schema_version\":1",
    );
    fs::write(&file, duplicate).unwrap();
    assert!(Comparison::load_bundle(&file).is_err());
    let padded = valid.replace(
        "\"schema_version\":1",
        &format!("\"schema_version\":{}1", " ".repeat(16 * 1024)),
    );
    fs::write(&file, padded).unwrap();
    let error = Comparison::load_bundle(&file).err().unwrap();
    assert!(format!("{error:#}").contains("exceed 16 KiB"), "{error:#}");
    let rejected = cli(path)
        .args([
            "check-linux-triage",
            name,
            "--max-cpu-busy-increase-pp",
            "32",
            "--output-file",
            "verdict.json",
        ])
        .output()
        .unwrap();
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    assert!(rejected.stdout.is_empty());
    assert!(!path.join("verdict.json").exists());

    fs::write(path.join("bad.json"), b"null").unwrap();
    fs::write(
        path.join("policy.json"),
        contents["budget_settings"].to_string(),
    )
    .unwrap();
    for args in [
        &["--settings-file", "policy.json"][..],
        &["--format", "bundle", "--settings-file", "bad.json"],
        &[
            "--format",
            "bundle",
            "--settings-file",
            "policy.json",
            "--settings-file",
            "policy.json",
        ],
    ] {
        let rejected = compare(
            path,
            &[args, &["--output-file", "invalid.w11triage"]].concat(),
        );
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert!(rejected.stdout.is_empty());
        assert!(!path.join("invalid.w11triage").exists());
    }
}

#[test]
fn saved_triage_budget_settings_apply_the_exact_same_limits_as_flags() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let flags = [
        "--max-tcp-retransmits-increase-per-second",
        "0.20",
        "--max-available-memory-drop-mib",
        "214",
        "--max-io-latency-increase-ms",
        "0.15",
        "--max-cpu-busy-increase-pp",
        "31.99",
        "--max-device-busy-increase-pp",
        "55",
        "--max-device-busy-increase-pp",
        "sda=55",
        "--max-io-latency-increase-ms",
        "sda=0.15",
    ];
    let printed = save_budget_settings(path, &flags);
    assert!(printed.status.success(), "{printed:?}");
    let settings: Value = serde_json::from_slice(&printed.stdout).unwrap();
    assert_eq!(
        settings,
        json!({
            "schema_version": 1,
            "options": { "limits": [
                {"metric": "tcp_retransmits", "maximum": "0.20"},
                {"metric": "available_memory", "maximum": "214.00"},
                {"metric": "io_latency", "maximum": "0.15"},
                {"metric": "cpu_busy", "maximum": "31.99"},
                {"metric": "device_busy", "maximum": "55.00"},
                {"metric": "device_busy", "device": "sda", "maximum": "55.00"},
                {"metric": "io_latency", "device": "sda", "maximum": "0.15"}
            ]}
        })
    );

    let saved_name = "reviewed budgets.json";
    let save = [flags.as_slice(), &["--output-file", saved_name]].concat();
    let result = save_budget_settings(path, &save);
    assert!(result.status.success(), "{result:?}");
    let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(Path::new(receipt["result"]["path"].as_str().unwrap()).ends_with(saved_name));
    let saved_path = path.join(saved_name);
    assert_eq!(fs::read(&saved_path).unwrap(), printed.stdout);
    assert!(!save_budget_settings(path, &save).status.success());

    let mut changed = fixture(false);
    changed["target"]["probes"][2]["sampling"] = json!("Different CPU interval");
    let replay = ["--settings-file", saved_name];
    for (current, exit) in [(fixture(false), 0), (fixture(true), 2), (changed, 1)] {
        reports(path, current);
        let inline = triage_cli(path, "check-linux-triage", &flags);
        let from_file = triage_cli(path, "check-linux-triage", &replay);
        assert_eq!(inline.status.code(), Some(exit), "{inline:?}");
        assert_eq!(from_file.status.code(), Some(exit), "{from_file:?}");
        assert_eq!(from_file.stdout, inline.stdout);
    }
    let collision = triage_cli(
        path,
        "check-linux-triage",
        &[replay.as_slice(), &["--output-file", saved_name]].concat(),
    );
    assert_eq!(collision.status.code(), Some(1), "{collision:?}");
    assert_eq!(fs::read(saved_path).unwrap(), printed.stdout);
}

#[test]
fn triage_budget_settings_reject_invalid_files_and_ambiguous_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let file = "policy.json";
    let settings_path = path.join(file);
    let replay = [
        "--settings-file",
        file,
        "--output-file",
        "should-not-exist.json",
    ];
    let reject = |args: &[&str], message| {
        let output = triage_cli(path, "check-linux-triage", args);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
        assert!(!path.join("should-not-exist.json").exists());
    };
    reject(
        &[replay.as_slice(), &["--max-cpu-busy-increase-pp", "1"]].concat(),
        "in place of",
    );
    reject(
        &[replay.as_slice(), &["--settings-file", "other.json"]].concat(),
        "only once",
    );
    for (version, limits, message) in [
        (
            2,
            json!([]),
            "Unsupported Linux triage budget settings version",
        ),
        (1, json!([]), "at least one"),
        (
            1,
            json!([{"metric": "cpu_busy","maximum": "100.01"}]),
            "from 0 to 100",
        ),
        (
            1,
            json!([{"metric": "io_latency","maximum": "0.001"}]),
            "up to two decimal places",
        ),
        (
            1,
            json!([{"metric": "cpu_busy","maximum": 10}]),
            "settings JSON",
        ),
        (
            1,
            json!([{"metric": "cpu_busy","maximum": "10", "override": true}]),
            "settings JSON",
        ),
        (
            1,
            json!([{"metric": "typo","maximum": "10"}]),
            "settings JSON",
        ),
        (
            1,
            json!([{"metric": "runnable_tasks","maximum": "10"}]),
            "Unsupported Linux triage budget metric",
        ),
        (
            1,
            json!([
                {"metric": "cpu_busy","maximum": "10"},
                {"metric": "cpu_busy","maximum": "20"}
            ]),
            "only once",
        ),
    ] {
        let contents = json!({"schema_version": version, "options": {"limits": limits}});
        fs::write(&settings_path, contents.to_string()).unwrap();
        reject(&replay, message);
    }
    fs::write(&settings_path, vec![b' '; 16 * 1024 + 1]).unwrap();
    reject(&replay, "exceed 16 KiB");

    let bad_save = save_budget_settings(
        path,
        &[
            "--settings-file",
            file,
            "--output-file",
            "should-not-exist.json",
        ],
    );
    assert_eq!(bad_save.status.code(), Some(1), "{bad_save:?}");
    assert!(!path.join("should-not-exist.json").exists());
}

fn checked(directory: &Path, options: &[&str], exit: i32) -> Value {
    let output = triage_cli(directory, "check-linux-triage", options);
    assert_eq!(output.status.code(), Some(exit), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn named_disk_budgets_keep_their_peaks_when_the_busiest_disk_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][5]["stdout"]["text"] = json!(concat!(
        "Device r/s r_await w_await %util\n",
        "sda 3 9.84 2.50 20\n",
        "sdb 2 1.00 0.50 19\n",
    ));
    let mut after = fixture(true);
    after["collection"]["samples"][5]["stdout"]["text"] = json!(concat!(
        "Device r/s r_await w_await %util\n",
        "sda 3 8.90 9.40 22\n",
        "sdb 2 11.99 9.00 90\n",
        "sda1 9 20.00 13.00 99\n",
        "\nDevice: r/s r_await w_await %util\n",
        "sda 2 9.00 10.00 26\n",
    ));
    reports(path, after);
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let report = checked(
        path,
        &[
            "--max-device-busy-increase-pp",
            "100",
            "--max-device-busy-increase-pp",
            "sda=6",
            "--max-device-busy-increase-pp",
            "sdb=70",
            "--max-io-latency-increase-ms",
            "sda=0.16",
        ],
        2,
    );
    let limits = report["limits"].as_array().unwrap();
    assert!(limits[0].get("device").is_none());
    assert_eq!(limits[0]["reason"], "different_subject");
    assert_eq!(limits[0]["after"]["subject"], "sda1");
    assert_eq!(limits[1]["device"], "sda");
    assert_eq!(limits[1]["observed"], 6.0);
    assert_eq!(limits[1]["outcome"], "passed");
    assert_eq!(limits[1]["after"]["stdout_line"], 7);
    assert_eq!(limits[1]["after"]["text"], "sda 2 9.00 10.00 26");
    assert_eq!(limits[2]["device"], "sdb");
    assert_eq!(limits[2]["observed"], 71.0);
    assert_eq!(limits[2]["outcome"], "exceeded");
    assert_eq!(limits[3]["observed"], 0.16);
    assert_eq!(limits[3]["outcome"], "passed");
}

#[test]
fn disk_rate_budgets_keep_independent_peaks_and_round_trip_with_queue_depth() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][5]["stdout"]["text"] = json!(concat!(
        "Device rkB/s wkB/s r/s w/s avgqu-sz\nsda 900 1 10 2 0.50\n",
        "Device rkB/s wkB/s r/s w/s avgqu-sz\nsda 500 500 4 9 0.40\n",
    ));
    let mut after = fixture(true);
    after["collection"]["samples"][5]["stdout"]["text"] = json!(concat!(
        "Device r/s w/s rMB/s wMB/s aqu-sz\n",
        "sda 12.25 1 0.25 0.75 0.75\n",
        "sdb 50 20 1 2 3\n",
        "Device wkB/s rkB/s w/s r/s aqu-sz\n",
        "sda 0 950 9.75 6 0.25\n",
    ));
    reports(path, after);
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let throughput = "--max-disk-throughput-increase-kib-per-second";
    let iops = "--max-disk-iops-increase";
    let flags = [
        "--max-disk-read-increase-kib-per-second",
        "sda=50",
        "--max-disk-write-increase-kib-per-second",
        "sda=268",
        throughput,
        "sda=24",
        "--max-disk-read-iops-increase",
        "sda=2.25",
        "--max-disk-write-iops-increase",
        "sda=0.75",
        iops,
        "sda=2.75",
        "--max-disk-queue-increase",
        "sda=0.25",
    ];
    let passed = checked(path, &flags, 0);
    let rows = passed["limits"].as_array().unwrap();
    assert_eq!(rows.len(), 7);
    for (row, amount) in rows.iter().zip([50., 268., 24., 2.25, 0.75, 2.75, 0.25]) {
        assert_eq!(row["observed"], amount);
        assert_eq!(row["device"], "sda");
        assert_eq!(row["outcome"], "passed");
    }
    assert_eq!(rows[2]["unit"], "kibibytes_per_second");
    assert_eq!(rows[2]["after"]["stdout_line"], 2);
    assert_eq!(rows[5]["unit"], "operations_per_second");
    assert_eq!(rows[5]["after"]["stdout_line"], 5);
    let saved = save_budget_settings(path, &flags);
    assert!(saved.status.success(), "{saved:?}");
    fs::write(path.join("disks.json"), saved.stdout).unwrap();
    assert_eq!(checked(path, &["--settings-file", "disks.json"], 0), passed);
    let checks = checked(
        path,
        &[
            throughput,
            "23",
            throughput,
            "sda=23.99",
            iops,
            "sda=2.74",
            iops,
            "sdb=1",
        ],
        2,
    );
    assert_eq!(checks["limits"][0]["reason"], "different_subject");
    assert_eq!(checks["limits"][1]["outcome"], "exceeded");
    assert_eq!(checks["limits"][2]["outcome"], "exceeded");
    assert_eq!(checks["limits"][3]["reason"], "device_not_observed");
}

#[test]
fn disk_rate_budgets_require_both_directions_and_complete_reports() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let flags = [
        "--max-disk-iops-increase",
        "0",
        "--max-disk-throughput-increase-kib-per-second",
        "sda=0",
    ];
    let mut before = fixture(false);
    before["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device rkB/s wkB/s r/s w/s\nsda 0 0 0 0\n");
    for (text, limited, reason) in [
        (
            "Device r/s rkB/s\nsda 1 2\n",
            false,
            "measurement_unavailable",
        ),
        (
            "Device rkB/s wkB/s r/s w/s\nsda 1 2 3 4\n",
            true,
            "incomplete_probe",
        ),
    ] {
        let mut after = fixture(true);
        after["collection"]["samples"][5]["stdout"] = json!({"text":text,"at_byte_limit":limited});
        reports(path, after);
        fs::write(path.join("before report.json"), before.to_string()).unwrap();
        let report = checked(path, &flags, 1);
        for row in report["limits"].as_array().unwrap() {
            assert_eq!(row["reason"], reason);
            assert_eq!(row["before"]["value"], 0.);
            assert!(row["observed"].is_null());
        }
    }
}

#[test]
fn named_disk_budgets_distinguish_missing_devices_and_unavailable_measurements() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let flags = ["--max-io-latency-increase-ms", "sda=0"];
    for (data, truncated, reason) in [
        (
            "Device r/s await %util\nsda1 3 9.99 75\n",
            false,
            "device_not_observed",
        ),
        (
            "Device r/s %util\nsda 3 75\n",
            false,
            "measurement_unavailable",
        ),
        (
            "Device r/s await %util\nsda 3 9.99 75\n",
            true,
            "incomplete_probe",
        ),
    ] {
        let mut after = fixture(true);
        after["collection"]["samples"][5]["stdout"] =
            json!({"text": data, "at_byte_limit": truncated});
        reports(path, after);
        let report = checked(path, &flags, 1);
        let limit = &report["limits"][0];
        assert_eq!(limit["device"], "sda");
        assert_eq!(limit["before"]["value"], 9.84);
        assert_eq!(limit["reason"], reason);
        assert!(limit["observed"].is_null());
    }
}

#[test]
fn interface_budgets_use_independent_peaks_and_replay_saved_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][7]["stdout"]["text"] = json!(concat!(
        "08:00:00 IFACE rxkB/s txkB/s\n",
        "08:00:01 eth0 100.03 1.00\n",
        "08:00:01 eth0.20 30.00 20.00\n",
        "08:00:02 eth0 8.00 90.25\n",
        "Average: eth0 990.00 0.00\n",
    ));
    let mut after = fixture(false);
    after["collection"]["samples"][7]["stdout"]["text"] = json!(concat!(
        "09:00:00 IFACE rxkB/s txkB/s\n",
        "09:00:01 eth0 110.04 2.00\n",
        "09:00:01 eth0.20 29.00 20.00\n",
        "09:00:02 eth0 9.00 95.30\n",
        "Average: eth0 999.00 999.00\n",
    ));
    reports(path, after);
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let receive = "--max-interface-receive-increase-kib-per-second";
    let transmit = "--max-interface-transmit-increase-kib-per-second";
    let traffic = "--max-interface-traffic-increase-kib-per-second";
    let flags = [
        receive,
        "eth0=10.01",
        transmit,
        "eth0=5.05",
        traffic,
        "eth0=11.01",
        traffic,
        "eth0.20=0",
    ];
    let passed = checked(path, &flags, 0);
    let rows = passed["limits"].as_array().unwrap();
    assert_eq!(rows[0]["observed"], 10.01);
    assert_eq!(rows[1]["observed"], 5.05);
    assert_eq!(rows[1]["after"]["stdout_line"], 4);
    let total = &rows[2];
    assert_eq!(total["metric"], "interface_traffic");
    assert_eq!(total["interface"], "eth0");
    assert_eq!(total["probe"], "sar-dev");
    assert_eq!(total["unit"], "kibibytes_per_second");
    assert_eq!(total["before"]["value"], 101.03);
    assert_eq!(total["after"]["value"], 112.04);
    assert_eq!(total["after"]["text"], "09:00:01 eth0 110.04 2.00");
    assert_eq!(total["observed"], 11.01);
    assert_eq!(rows[3]["interface"], "eth0.20");
    assert_eq!(rows[3]["delta"], -1.0);
    assert_eq!(rows[3]["observed"], 0.0);

    let saved = save_budget_settings(path, &flags);
    assert!(saved.status.success(), "{saved:?}");
    let settings: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(
        settings["options"]["limits"][2],
        json!({"metric":"interface_traffic","interface":"eth0","maximum":"11.01"})
    );
    fs::write(path.join("network settings.json"), saved.stdout).unwrap();
    assert_eq!(
        checked(path, &["--settings-file", "network settings.json"], 0),
        passed
    );

    let failed = checked(path, &[traffic, "eth0=11.00", traffic, "lo=0"], 2);
    assert_eq!(failed["limits"][0]["outcome"], "exceeded");
    assert_eq!(failed["limits"][1]["reason"], "interface_not_observed");
}

#[test]
fn interface_budgets_explain_unavailable_coverage_and_validate_targets() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let flag = "--max-interface-traffic-increase-kib-per-second";
    for (options, message) in [
        (&[flag, "10"][..], "requires INTERFACE=N"),
        (&[flag, "eth 0=10"][..], "Use a sar interface name"),
        (
            &[flag, "eth0=10", flag, "eth0=20"][..],
            "only once for the same target",
        ),
    ] {
        let output = save_budget_settings(path, options);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
    }
    let file = "invalid interfaces.json";
    for (limit, message) in [
        (
            json!({"metric":"interface_traffic", "maximum":"0"}),
            "requires a network interface name",
        ),
        (
            json!({"metric":"device_busy", "interface":"eth0", "maximum":"0"}),
            "Only interface limits",
        ),
    ] {
        fs::write(
            path.join(file),
            json!({"schema_version":1, "options":{"limits":[limit]}}).to_string(),
        )
        .unwrap();
        let output = triage_cli(path, "check-linux-triage", &["--settings-file", file]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
    }

    let mut before = fixture(false);
    before["collection"]["samples"][7]["stdout"]["text"] =
        json!("08:00:00 IFACE rxkB/s txkB/s\n08:00:01 eth0 10.0 5.0\n");
    for (data, truncated, reason) in [
        (
            "09:00:00 IFACE rxkB/s txkB/s\n09:00:01 eth0.20 10 6\n",
            false,
            "interface_not_observed",
        ),
        (
            "09:00:00 IFACE rxkB/s\n09:00:01 eth0 40\n",
            false,
            "measurement_unavailable",
        ),
        (
            "09:00:00 IFACE rxkB/s txkB/s\n09:00:01 eth0 40 60\n",
            true,
            "incomplete_probe",
        ),
    ] {
        let mut after = fixture(false);
        after["collection"]["samples"][7]["stdout"] =
            json!({"text": data, "at_byte_limit": truncated});
        reports(path, after);
        fs::write(path.join("before report.json"), before.to_string()).unwrap();
        let report = checked(path, &[flag, "eth0=0"], 1);
        let limit = &report["limits"][0];
        assert_eq!(limit["before"]["value"], 15.0);
        assert_eq!(limit["reason"], reason);
        assert!(limit["observed"].is_null());
    }
}

#[test]
fn process_cpu_budgets_match_the_exact_command_and_uid_across_pid_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][4]["stdout"]["text"] = json!(concat!(
        "08:00:00 UID PID %CPU Command\n",
        "08:00:01 1000 42 99.99 render:worker=video job\n",
        "08:00:01 1000 43 80.00 render:worker=video job\n",
        "08:00:01 0 44 400.00 render:worker=video job\n",
        "Average: 1000 42 900.00 render:worker=video job\n",
    ));
    let mut after = fixture(false);
    after["collection"]["samples"][4]["stdout"]["text"] = json!(concat!(
        "09:00:00 UID PID %CPU Command\n",
        "09:00:01 1000 77 225.01 render:worker=video job\n",
        "09:00:01 1000 42 600.00 render:worker=video job 2\n",
        "09:00:01 0 88 399.50 render:worker=video job\n",
    ));
    reports(path, after);
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let flag = "--max-process-cpu-increase-pp";
    let options = [
        flag,
        "01000:render:worker=video job=125.02",
        flag,
        "0:render:worker=video job=0",
    ];
    let pass = checked(path, &options, 0);
    let row = &pass["limits"][0];
    let target = json!({"uid":1000,"command":"render:worker=video job"});
    assert_eq!(row["process"], target);
    assert_eq!(row["metric"], "process_cpu");
    assert_eq!(row["probe"], "pidstat");
    assert_eq!(row["unit"], "percentage_points");
    assert_eq!(row["before"]["value"], 99.99);
    assert_eq!(row["before"]["pid"], 42);
    assert_eq!(row["after"]["pid"], 77);
    assert_eq!(
        row["after"]["text"],
        "09:00:01 1000 77 225.01 render:worker=video job"
    );
    assert_eq!(row["observed"], 125.02);
    assert_eq!(pass["limits"][1]["delta"], -0.50);
    assert_eq!(pass["limits"][1]["observed"], 0.0);

    let saved = save_budget_settings(path, &options);
    assert!(saved.status.success(), "{saved:?}");
    let settings: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(
        settings["options"]["limits"][0],
        json!({"metric":"process_cpu","process":target,"maximum":"125.02"})
    );
    fs::write(path.join("process budgets.json"), saved.stdout).unwrap();
    assert_eq!(
        checked(path, &["--settings-file", "process budgets.json"], 0),
        pass
    );
    let failed = checked(path, &[flag, "1000:render:worker=video job=125.01"], 2);
    assert_eq!(failed["limits"][0]["outcome"], "exceeded");
}

#[test]
fn process_cpu_budgets_explain_incomplete_coverage_and_reject_invalid_selectors() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let flag = "--max-process-cpu-increase-pp";
    for (options, message) in [
        (&[flag, "1000=1"][..], "requires UID:COMMAND=N"),
        (&[flag, "4294967296:worker=1"][..], "requires UID:COMMAND=N"),
        (&[flag, "1000: =1"][..], "nonempty pidstat command"),
        (
            &[flag, "01000:worker=1", flag, "1000:worker=2"][..],
            "only once for the same target",
        ),
    ] {
        let output = save_budget_settings(path, options);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
    }
    let file = "bad process settings.json";
    for (limit, message) in [
        (
            json!({"metric":"process_cpu","maximum":"0"}),
            "requires a process UID and command",
        ),
        (
            json!({"metric":"cpu_busy","process":{"uid":1000,"command":"worker"},"maximum":"0"}),
            "Only process CPU limits",
        ),
    ] {
        fs::write(
            path.join(file),
            json!({"schema_version":1,"options":{"limits":[limit]}}).to_string(),
        )
        .unwrap();
        let output = triage_cli(path, "check-linux-triage", &["--settings-file", file]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
    }

    let mut before = fixture(false);
    before["collection"]["samples"][4]["stdout"]["text"] =
        json!("08:00:00 UID PID %CPU Command\n08:00:01 1000 42 20 worker\n");
    for (owner, command, truncated, reason) in [
        (0, "worker", false, "process_not_observed"),
        (1000, "Worker", false, "process_not_observed"),
        (1000, "worker", true, "incomplete_probe"),
    ] {
        let mut after = fixture(false);
        after["collection"]["samples"][4]["stdout"] = json!({
            "text": format!("09:00:00 UID PID %CPU Command\n09:00:01 {owner} 77 40 {command}\n"),
            "at_byte_limit": truncated,
        });
        reports(path, after);
        fs::write(path.join("before report.json"), before.to_string()).unwrap();
        let report = checked(path, &[flag, "1000:worker=0"], 1);
        let limit = &report["limits"][0];
        assert_eq!(limit["before"]["pid"], 42);
        assert_eq!(limit["reason"], reason);
        assert!(limit["observed"].is_null());
    }
}

#[test]
fn logical_cpu_budgets_enforce_exact_limits_and_replay_saved_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][3]["stdout"]["text"] = json!(concat!(
        "08:00:00 CPU %idle %iowait %steal\n",
        "08:00:01 002 54.92 3.00 2.00\n",
        "08:00:01 0 20.00 0.00 0.00\n",
        "08:00:01 10 5.00 0.00 0.00\n",
        "08:00:02 2 80.00 13.12 3.00\n",
    ));
    let mut after = fixture(false);
    after["collection"]["samples"][3]["stdout"]["text"] = json!(concat!(
        "09:00:00 CPU %idle %iowait %steal\n",
        "09:00:01 2 20.91 4.00 5.00\n",
        "09:00:01 0 40.00 0.00 0.00\n",
        "09:00:01 10 0.00 0.00 0.00\n",
        "09:00:02 2 79.00 13.13 7.00\n",
    ));
    reports(path, after);
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let flags = [
        "--max-cpu-busy-increase-pp",
        "0",
        "--max-logical-cpu-busy-increase-pp",
        "02=30.01",
        "--max-logical-cpu-busy-increase-pp",
        "0=0",
        "--max-logical-cpu-io-wait-increase-pp",
        "2=0.01",
        "--max-logical-cpu-steal-increase-pp",
        "2=4",
    ];
    let passed = checked(path, &flags, 0);
    let checks = passed["limits"].as_array().unwrap();
    assert_eq!(checks[0]["probe"], "vmstat");
    assert_eq!(checks[0]["delta"], 0.0);
    assert!(checks[0].get("cpu").is_none());
    assert_eq!(checks[1]["metric"], "logical_cpu_busy");
    assert_eq!(checks[1]["cpu"], 2);
    assert_eq!(checks[1]["probe"], "mpstat");
    assert_eq!(checks[1]["unit"], "percentage_points");
    assert_eq!(checks[1]["maximum"], 30.01);
    assert_eq!(checks[1]["observed"], 30.01);
    assert_eq!(checks[1]["before"]["value"], 40.08);
    assert_eq!(checks[1]["before"]["text"], "08:00:01 002 54.92 3.00 2.00");
    assert_eq!(checks[1]["after"]["value"], 70.09);
    assert_eq!(checks[2]["cpu"], 0);
    assert_eq!(checks[2]["delta"], -20.0);
    assert_eq!(checks[2]["observed"], 0.0);
    assert_eq!(checks[3]["observed"], 0.01);
    assert_eq!(checks[3]["after"]["stdout_line"], 5);
    assert_eq!(checks[4]["observed"], 4.0);
    assert_eq!(checks[4]["after"]["stdout_line"], 5);

    let saved = save_budget_settings(path, &flags);
    assert!(saved.status.success(), "{saved:?}");
    let settings: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(
        settings["options"]["limits"][1],
        json!({"metric":"logical_cpu_busy","cpu":2,"maximum":"30.01"})
    );
    fs::write(path.join("cpu settings.json"), saved.stdout).unwrap();
    let replayed = checked(path, &["--settings-file", "cpu settings.json"], 0);
    assert_eq!(replayed, passed);

    let failed = checked(
        path,
        &[
            "--max-logical-cpu-busy-increase-pp",
            "2=30.00",
            "--max-logical-cpu-steal-increase-pp",
            "99=0",
        ],
        2,
    );
    assert_eq!(failed["outcome"], "exceeded");
    assert_eq!(failed["limits"][0]["outcome"], "exceeded");
    assert_eq!(failed["limits"][1]["reason"], "cpu_not_observed");
}

#[test]
fn logical_cpu_budgets_explain_missing_measurements_and_incomplete_probes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][3]["stdout"]["text"] =
        json!("08:00:00 CPU %idle %iowait %steal\n08:00:01 2 55 3 2\n");
    let flags = ["--max-logical-cpu-busy-increase-pp", "2=0"];
    for (data, truncated, reason) in [
        (
            "09:00:00 CPU %idle %iowait %steal\n09:00:01 20 25 0 0\n",
            false,
            "cpu_not_observed",
        ),
        (
            "09:00:00 CPU %idle %iowait\n09:00:01 2 50 1\n",
            false,
            "measurement_unavailable",
        ),
        (
            "09:00:00 CPU %idle %iowait %steal\n09:00:01 2 25 0 0\n",
            true,
            "incomplete_probe",
        ),
    ] {
        let mut after = fixture(false);
        after["collection"]["samples"][3]["stdout"] =
            json!({"text": data, "at_byte_limit": truncated});
        reports(path, after);
        fs::write(path.join("before report.json"), before.to_string()).unwrap();
        let report = checked(path, &flags, 1);
        let limit = &report["limits"][0];
        assert_eq!(limit["cpu"], 2);
        assert_eq!(limit["before"]["value"], 40.0);
        assert_eq!(limit["reason"], reason);
        assert!(limit["delta"].is_null());
    }
}

#[test]
fn logical_cpu_budget_targets_are_validated_in_flags_and_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let flag = "--max-logical-cpu-busy-increase-pp";
    for (options, message) in [
        (&[flag, "1"][..], "requires CPU=N"),
        (&[flag, "-1=0"][..], "requires CPU=N"),
        (&[flag, "4294967296=0"][..], "requires CPU=N"),
        (&[flag, "2=100.01"][..], "from 0 to 100"),
        (
            &[flag, "2=1", flag, "02=2"][..],
            "only once for the same target",
        ),
    ] {
        for output in [
            triage_cli(path, "check-linux-triage", options),
            save_budget_settings(path, options),
        ] {
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
            assert!(
                reply["error"].as_str().unwrap().contains(message),
                "{reply}"
            );
        }
    }
    let file = "invalid cpu settings.json";
    for (limit, message) in [
        (
            json!({"metric":"logical_cpu_busy", "maximum":"0"}),
            "requires a logical CPU number",
        ),
        (
            json!({"metric":"device_busy", "cpu":2, "maximum":"0"}),
            "Only logical CPU limits support a CPU number",
        ),
    ] {
        fs::write(
            path.join(file),
            json!({"schema_version":1, "options":{"limits":[limit]}}).to_string(),
        )
        .unwrap();
        let output = triage_cli(path, "check-linux-triage", &["--settings-file", file]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
    }
}

#[test]
fn rejects_invalid_disk_budget_targets_and_bounds_the_saved_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (options, message) in [
        (
            &["--max-cpu-busy-increase-pp", "sda=1"][..],
            "support a device",
        ),
        (
            &["--max-device-busy-increase-pp", "=1"][..],
            "iostat device name",
        ),
        (
            &["--max-io-latency-increase-ms", "bad name=1"][..],
            "iostat device name",
        ),
        (
            &[
                "--max-io-latency-increase-ms",
                "sda=1",
                "--max-io-latency-increase-ms",
                "sda=2",
            ][..],
            "only once for the same target",
        ),
    ] {
        let output = triage_cli(path, "check-linux-triage", options);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
        let saved = save_budget_settings(path, options);
        assert_eq!(saved.status.code(), Some(1), "{saved:?}");
        let reply: Value = serde_json::from_slice(&saved.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
    }
    let settings_path = path.join("bad budget.json");
    fs::write(
        &settings_path,
        json!({
            "schema_version": 1,
            "options": {"limits": [{"metric":"cpu_busy", "device":"sda", "maximum":"1.00"}]},
        })
        .to_string(),
    )
    .unwrap();
    let output = triage_cli(
        path,
        "check-linux-triage",
        &["--settings-file", "bad budget.json"],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert!(
        reply["error"]
            .as_str()
            .unwrap()
            .contains("support a device"),
        "{reply}"
    );

    let targets: Vec<_> = (0..200).map(|index| format!("disk{index}=1")).collect();
    let mut options = vec!["--output-file", "too large.json"];
    options.extend(
        targets
            .iter()
            .flat_map(|target| ["--max-device-busy-increase-pp", target.as_str()]),
    );
    let oversized = save_budget_settings(path, &options);
    assert_eq!(oversized.status.code(), Some(1), "{oversized:?}");
    let reply: Value = serde_json::from_slice(&oversized.stderr).unwrap();
    assert!(
        reply["error"].as_str().unwrap().contains("exceed 16 KiB"),
        "{reply}"
    );
    assert!(!path.join("too large.json").exists());
}

#[test]
fn checks_numeric_triage_limits_and_writes_a_failed_report_without_replacing_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    reports(path, fixture(true));
    let report = checked(
        path,
        &[
            "--max-cpu-busy-increase-pp",
            "32",
            "--max-available-memory-drop-mib",
            "214",
            "--max-device-busy-increase-pp",
            "55",
            "--max-io-latency-increase-ms",
            "0.15",
            "--max-tcp-retransmits-increase-per-second",
            "0.20",
        ],
        0,
    );
    assert_eq!(report["kind"], "w11term-linux-triage-check");
    assert_eq!(report["outcome"], "passed");
    assert_eq!(report["same_endpoint"], true);
    assert_eq!(report["before"], "before report.json");
    let limits = report["limits"].as_array().unwrap();
    for (limit, expected) in limits.iter().zip([32.0, 214.0, 55.0, 0.15, 0.20]) {
        assert_eq!(limit["observed"], expected, "{limit}");
        assert_eq!(limit["outcome"], "passed");
    }
    assert_eq!(limits[0]["before"]["value"], 52.0);
    assert_eq!(limits[0]["after"]["stdout_line"], 3);
    assert_eq!(limits[0]["after"]["text"], "3 0 0 8 70 14 14 1 1");
    assert_eq!(limits[1]["direction"], "drop");
    assert_eq!(limits[1]["delta"], -214.0);
    assert_eq!(limits[2]["after"]["subject"], "sda");
    assert_eq!(limits[3]["unit"], "milliseconds");
    assert_eq!(limits[4]["unit"], "events_per_second");

    let save = [
        "--max-device-busy-increase-pp",
        "54.99",
        "--output-file",
        "check.json",
    ];
    assert_eq!(checked(path, &save, 2)["ok"], true);
    let bytes = fs::read(path.join("check.json")).unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["outcome"], "exceeded");
    assert_eq!(saved["limits"][0]["observed"], 55.0);
    let collision = triage_cli(path, "check-linux-triage", &save);
    assert_eq!(collision.status.code(), Some(1), "{collision:?}");
    assert_eq!(fs::read(path.join("check.json")).unwrap(), bytes);
}

#[test]
fn sar_retrseg_compares_against_saved_retrans_and_checks_the_budget() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut after = fixture(true);
    after["collection"]["samples"][8]["stdout"]["text"] = json!(concat!(
        "22:31:46 active/s passive/s iseg/s oseg/s\n",
        "22:31:47 0.00 0.00 150.00 200.00\n",
        "22:31:46 atmptf/s estres/s retrseg/s isegerr/s orsts/s\n",
        "22:31:47 0.00 0.00 0.30 0.50 0.00\n",
    ));
    reports(path, after);
    let output = compare(path, &["--query", "sar-tcp", "--changes-only"]);
    assert!(output.status.success(), "{output:?}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["changes"].as_array().unwrap().len(), 2);
    let retransmits = change(&result, "Peak TCP retransmits");
    assert_eq!(retransmits["before"]["value"], "0.10/s");
    assert_eq!(retransmits["after"]["value"], "0.30/s");
    assert_eq!(retransmits["after"]["evidence"]["stdout_line"], 4);
    assert_eq!(
        change(&result, "Peak TCP input errors")["after"]["value"],
        "0.50/s"
    );
    let budget = checked(
        path,
        &["--max-tcp-retransmits-increase-per-second", "0.19"],
        2,
    );
    let limit = &budget["limits"][0];
    assert_eq!(limit["outcome"], "exceeded");
    assert_eq!(limit["observed"], 0.2);
    assert_eq!(limit["after"]["stdout_line"], 4);
    assert_eq!(limit["after"]["text"], "22:31:47 0.00 0.00 0.30 0.50 0.00");
}

#[test]
fn uptime_comparison_and_saved_limits_keep_each_load_window_separate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut before = fixture(false);
    let mut after = fixture(true);
    before["collection"]["samples"][0]["stdout"]["text"] =
        json!("\n 12:34:56 up 8 days, 1 user, load average: 1.25, 1.50, 3.25\n");
    after["collection"]["samples"][0]["stdout"]["text"] =
        json!("12:36:00 up 8 days, 2 users, load average: 2.00, 1.50, 3.00\n");
    reports(path, after.clone());
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let output = compare(path, &["--query", "uptime load"]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["changes"].as_array().unwrap().len(), 2);
    let short = change(&report, "Load average (1 min)");
    assert_eq!(short["before"]["evidence"]["stdout_line"], 2);
    assert_eq!(short["after"]["evidence"]["stdout_line"], 1);
    assert_eq!(
        short["delta"],
        json!({"amount":0.75, "unit":"load_average"})
    );
    assert!(short["before"].get("intervals").is_none());
    assert_eq!(
        change(&report, "Load average (15 min)")["delta"]["amount"],
        -0.25
    );
    let output = compare(path, &["--scope", "overview", "--query", "uptime load"]);
    let overview: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(change(&overview, "Load average (5 min)")["changed"], false);

    let flags = [
        "--max-load-1m-increase",
        "0.74",
        "--max-load-5m-increase",
        "0",
        "--max-load-15m-increase",
        "0",
    ];
    let budget = checked(path, &flags, 2);
    for (i, metric, observed) in [
        (0, "load_1m", 0.75),
        (1, "load_5m", 0.0),
        (2, "load_15m", 0.0),
    ] {
        let limit = &budget["limits"][i];
        assert_eq!(limit["metric"], metric);
        assert_eq!(limit["observed"], observed);
        assert_eq!(limit["unit"], "load_average");
        assert_eq!(limit["before"]["stdout_line"], 2);
    }
    let save = [flags.as_slice(), &["--output-file", "load.json"]].concat();
    let result = save_budget_settings(path, &save);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(checked(path, &["--settings-file", "load.json"], 2), budget);
    checked(path, &["--max-load-1m-increase", "0.75"], 0);

    after["collection"]["samples"][0]["stdout"]["text"] =
        json!("12:36:00 up 1 min, load average: 1.00, 2.00");
    fs::write(path.join("after report.json"), after.to_string()).unwrap();
    let missing = checked(path, &["--max-load-5m-increase", "1"], 1);
    assert_eq!(missing["limits"][0]["reason"], "measurement_unavailable");
}

#[test]
fn triage_limits_show_unchanged_values_and_qualify_each_probe_independently() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut after = fixture(false);
    reports(path, after.clone());
    let unchanged = checked(path, &["--max-cpu-busy-increase-pp", "0"], 0);
    assert_eq!(unchanged["limits"][0]["before"]["value"], 52.0);
    assert_eq!(unchanged["limits"][0]["observed"], 0.0);

    after["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device r/s await %util\nsda 3 9.84 20.01\n");
    reports(path, after);
    let below_display_precision = checked(path, &["--max-device-busy-increase-pp", "0"], 2);
    assert_eq!(below_display_precision["limits"][0]["observed"], 0.01);
    let comparison: Value = serde_json::from_slice(&compare(path, &[]).stdout).unwrap();
    assert!(comparison["changes"].as_array().unwrap().is_empty());

    after = fixture(true);
    after["target"]["probes"][2]["sampling"] = json!("Different sample interval");
    after["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device r/s await %util\nsdb 3 9.99 75\n");
    after["collection"]["samples"][6]["stdout"]["text"] = json!("Missing available column");
    reports(path, after);
    let flags = [
        "--max-cpu-busy-increase-pp",
        "0",
        "--max-device-busy-increase-pp",
        "0",
        "--max-available-memory-drop-mib",
        "0",
    ];
    let report = checked(path, &flags, 1);
    for (limit, reason) in report["limits"].as_array().unwrap().iter().zip([
        "changed_recipe",
        "different_subject",
        "measurement_unavailable",
    ]) {
        assert_eq!(limit["reason"], reason);
        assert_eq!(limit["outcome"], "inconclusive");
        assert!(limit["observed"].is_null());
    }
    assert_eq!(report["limits"][1]["after"]["subject"], "sdb");
    let exceeded = checked(
        path,
        &[
            flags.as_slice(),
            &["--max-tcp-retransmits-increase-per-second", "0.19"],
        ]
        .concat(),
        2,
    );
    assert_eq!(exceeded["outcome"], "exceeded");
    assert_eq!(exceeded["limits"][3]["observed"], 0.2);
}

#[test]
fn triage_limits_require_the_same_endpoint_and_complete_selected_capture() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (section, key, value, reason) in [
        (
            "target",
            "host_key_fingerprint",
            json!("SHA256:other-fixture"),
            "different_endpoint",
        ),
        (
            "collection",
            "supervisor_status",
            json!(124),
            "incomplete_collection",
        ),
        (
            "collection",
            "stopped_by_user",
            json!(true),
            "incomplete_collection",
        ),
    ] {
        let mut after = fixture(true);
        after[section][key] = value;
        reports(path, after);
        let report = checked(path, &["--max-cpu-busy-increase-pp", "0"], 1);
        assert_eq!(report["limits"][0]["reason"], reason);
        assert!(report["limits"][0]["delta"].is_null());
    }
    for (key, value) in [
        (
            "stdout",
            json!({"text": "r b us sy id\n0 0 1 0 99\n1 0 70 14 16\n", "at_byte_limit": true}),
        ),
        ("exit_status", json!(1)),
    ] {
        let mut after = fixture(true);
        after["collection"]["samples"][2][key] = value;
        reports(path, after);
        let report = checked(path, &["--max-cpu-busy-increase-pp", "0"], 1);
        assert_eq!(report["limits"][0]["reason"], "incomplete_probe");
        assert_eq!(report["limits"][0]["after"]["value"], 84.0);
    }
}

#[test]
fn triage_checks_reject_invalid_limits_before_opening_inputs() {
    let directory = tempfile::tempdir().unwrap();
    for (options, message) in [
        (&[][..], "at least one"),
        (
            &["--max-cpu-busy-increase-pp", "100.01"][..],
            "from 0 to 100",
        ),
        (
            &["--max-tcp-retransmits-increase-per-second", "NaN"][..],
            "nonnegative decimal",
        ),
        (
            &["--max-io-latency-increase-ms", "1.005"][..],
            "up to two decimal places",
        ),
        (
            &["--max-available-memory-drop-mib", "-1"][..],
            "nonnegative decimal",
        ),
        (
            &[
                "--max-cpu-busy-increase-pp",
                "0",
                "--max-cpu-busy-increase-pp",
                "1",
            ][..],
            "only once",
        ),
    ] {
        let output = triage_cli(directory.path(), "check-linux-triage", options);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply}"
        );
    }
}

fn reports(path: &Path, after: Value) {
    fs::write(path.join("before report.json"), fixture(false).to_string()).unwrap();
    fs::write(path.join("after report.json"), after.to_string()).unwrap();
}

fn column_reports(after: Value) -> w11term::triage_comparison::Comparison {
    use std::sync::Arc;
    use w11term::{ssh::TriageReport, triage_comparison::Comparison};
    let dir = tempfile::tempdir().unwrap();
    reports(dir.path(), after);
    let sources = ["before report.json", "after report.json"]
        .map(|name| Arc::new(TriageReport::load(&dir.path().join(name)).unwrap()));
    Comparison::new(sources, [None, None])
}

fn column_index(model: &w11term::triage_comparison::Comparison, name: &str) -> usize {
    model
        .changes()
        .iter()
        .position(|change| model.title(change) == name)
        .unwrap()
}

#[test]
fn one_report_uses_the_pinned_reading_even_when_it_is_later() {
    use w11term::triage_comparison::ColumnComparison;
    let mut after = fixture(true);
    after["collection"]["samples"][2]["stdout"]["text"] =
        json!("r b us sy id\n4 0 70 0 30\n1 0 12 0 88\n1 0 75 5 20\n");
    after["collection"]["samples"][4]["stdout"]["text"] = json!(
        "09:00:00 UID PID %CPU Command\n09:00:01 1000 52 6 agent\n09:00:02 1000 79 18 agent\n"
    );
    let model = column_reports(after.clone());
    let report = &model.reports()[1];
    let pair = ColumnComparison::within_report(report, 2, [(2, 4), (1, 3)]).unwrap();
    assert_eq!(
        pair.caption(),
        "vmstat · Pinned interval 2 (line 4) · Current interval 1 (line 3)"
    );
    let text = pair.copy_text().unwrap();
    assert!(text.contains("| Field | Pinned | Current | Change | Meaning |"));
    assert!(text.contains("| us | 75 | 12 | -63 pp |"));
    assert!(!text.contains("Before") && !text.contains("09:00:01"));
    assert!(ColumnComparison::within_report(report, 2, [(1, 3), (1, 3)]).is_none());
    assert!(ColumnComparison::within_report(report, 2, [(0, 2), (1, 3)]).is_none());
    let processes = ColumnComparison::within_report(report, 4, [(1, 2), (2, 3)]).unwrap();
    assert_eq!(processes.issue, Some("Different resources"));
    assert!(processes.fields.iter().all(|f| f.delta.is_none()));
    assert!(processes.into_measurements().is_none());
    after["collection"]["samples"][2]["stdout"]["at_byte_limit"] = json!(true);
    after["collection"]["samples"][2]["status"] = json!("output-limit");
    let model = column_reports(after);
    let incomplete =
        ColumnComparison::within_report(&model.reports()[1], 2, [(1, 3), (2, 4)]).unwrap();
    assert_eq!(incomplete.issue, Some("Incomplete probe"));
    assert!(incomplete.fields.iter().all(|f| f.delta.is_none()));
    assert!(incomplete.into_measurements().is_none());
}

#[test]
fn offline_columns_follow_the_visible_pair_without_the_rest_of_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut after = fixture(true);
    after["collection"]["samples"][2]["stdout"]["text"] = json!(concat!(
        "r b sy id us wa st gu\n99 0 0 10 90 0 0 0\n",
        "1 0 3 90 7 0 0 0\n2 0 12 10 78 0 0 0\n"
    ));
    reports(path, after);
    let options = ["--columns", "--query", "vmstat busy"];
    let read = |args: &[&str]| -> Value {
        let out = compare(path, &[options.as_slice(), args].concat());
        assert!(out.status.success(), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        for excluded in [
            "99 0 0 10",
            "lab.example",
            "fixture-key",
            "report.json",
            "dmesg",
            "changed_checks",
        ] {
            assert!(!text.contains(excluded), "{text}");
        }
        serde_json::from_str(&text).unwrap()
    };
    let peak = read(&[]);
    assert_eq!(peak["before_line"], 3);
    assert_eq!(peak["after_line"], 4);
    assert!(peak["interval"].is_null());
    assert_eq!(peak["fields"][4]["name"], "us");
    assert_eq!(peak["fields"][4]["before"], "40");
    assert_eq!(peak["fields"][4]["after"], "78");
    assert_eq!(peak["fields"][4]["delta"], "+38 pp");
    assert!(peak["fields"][4]["meaning"].is_string());
    assert!(peak["fields"][2]["after"].is_null());
    assert!(peak["fields"][9]["before"].is_null());

    let first = read(&["--interval", "1"]);
    assert_eq!(first["interval"], 1);
    assert_eq!(first["after_line"], 3);
    assert_eq!(first["fields"][4]["delta"], "-33 pp");
    let gap = read(&["--interval", "2"]);
    assert_eq!(gap["issue"], "No paired reading");
    assert!(gap["before_line"].is_null());
    assert!(
        gap["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|field| field["before"].is_null() && field["delta"].is_null())
    );

    let list = compare(path, &["--query", "vmstat"]);
    let list: Value = serde_json::from_slice(&list.stdout).unwrap();
    let rows = list["changes"].as_array().unwrap();
    assert!(rows.len() > 1);
    let row = rows
        .iter()
        .position(|r| r["title"] == "Peak CPU busy")
        .unwrap()
        + 1;
    let args = [
        "--columns",
        "--query",
        "vmstat",
        "--row",
        &row.to_string(),
        "--format",
        "text",
        "--output-file",
        "fields.txt",
    ];
    let written = compare(path, &args);
    assert!(written.status.success(), "{written:?}");
    let target = path.join("fields.txt");
    let text = fs::read_to_string(&target).unwrap();
    assert!(text.contains("| Field | Before | After | Change | Meaning |"));
    assert!(text.contains("| us | 40 | 78 | +38 pp |"));
    assert!(!text.contains("lab.example"));
    assert!(!compare(path, &args).status.success());
    assert_eq!(fs::read_to_string(target).unwrap(), text);
}

#[test]
fn offline_columns_require_an_unambiguous_reading_before_creating_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    reports(path, fixture(true));
    for (args, expected) in [
        (&["--columns"][..], "rows matched"),
        (&["--columns", "--query", "absent-fixture"], "No matching"),
        (
            &["--columns", "--query", "dmesg check status"],
            "no column comparison",
        ),
        (
            &["--columns", "--query", "vmstat busy", "--interval", "2"],
            "interval is unavailable",
        ),
        (&["--columns", "--row", "999"], "outside"),
        (&["--columns", "--interval", "0"], "positive integer"),
        (&["--columns", "--row", "-1"], "positive integer"),
        (&["--columns", "--row", "1", "--row", "2"], "only once"),
        (&["--columns", "--columns"], "only once"),
        (&["--columns", "--format", "bundle"], "JSON or text"),
        (&["--interval", "1"], "require --columns"),
        (&["--row", "1"], "require --columns"),
    ] {
        let out = compare(
            path,
            &[args, &["--output-file", "unpublished.json"]].concat(),
        );
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        assert!(out.stdout.is_empty());
        let error: Value = serde_json::from_slice(&out.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(expected),
            "{args:?} {error}"
        );
        assert!(!path.join("unpublished.json").exists());
    }
}

#[test]
fn columns_align_by_name_with_gaps_and_follow_the_selected_interval() {
    let mut after = fixture(true);
    after["collection"]["samples"][2]["stdout"]["text"] = json!(concat!(
        "r b sy id us wa st gu\n99 0 0 10 90 0 0 0\n",
        "1 0 3 90 7 0 0 0\n2 0 12 10 78 0 0 0\n"
    ));
    let model = column_reports(after);
    let cpu = "Peak CPU busy";
    let index = column_index(&model, cpu);
    let peak = model.compare_columns(index, None).unwrap();
    assert_eq!(peak.issue, None);
    assert_eq!(peak.lines, [Some(3), Some(4)]);
    assert_eq!(
        peak.fields.iter().map(|f| f.name).collect::<Vec<_>>(),
        ["r", "b", "si", "so", "us", "sy", "id", "wa", "st", "gu"]
    );
    assert_eq!(peak.fields[2].values, [Some("0"), None]);
    assert!(peak.fields[2].delta.is_none());
    assert_eq!(peak.fields[4].delta.as_deref(), Some("+38 pp"));
    assert_eq!(peak.fields[9].values, [None, Some("0")]);
    let measurements = peak.into_measurements().unwrap();
    assert_eq!(
        measurements
            .fields
            .iter()
            .map(|f| f.name)
            .collect::<Vec<_>>(),
        ["r", "b", "us", "sy", "id", "wa", "st"]
    );
    let first = model.compare_columns(index, Some(1)).unwrap();
    assert_eq!(first.interval, Some(1));
    assert_eq!(first.lines, [Some(3), Some(3)]);
    assert_eq!(first.fields[4].delta.as_deref(), Some("-33 pp"));
    let second = model.compare_columns(index, Some(2)).unwrap();
    assert_eq!(second.issue, Some("No paired reading"));
    assert!(!second.has_measurements());
    assert_eq!(second.lines, [None, Some(4)]);
    assert!(
        second
            .fields
            .iter()
            .all(|f| f.values[0].is_none() && f.delta.is_none())
    );
    assert_eq!(
        model.compare_columns(index, Some(3)).unwrap().interval,
        None
    );
    let swapped = model.swapped();
    let reversed = swapped
        .compare_columns(column_index(&swapped, cpu), None)
        .unwrap();
    assert_eq!(
        reversed
            .fields
            .iter()
            .find(|f| f.name == "us")
            .unwrap()
            .delta
            .as_deref(),
        Some("-38 pp")
    );
    assert!(!model.has_columns(usize::MAX));
}

#[test]
fn columns_preserve_sources_but_withhold_incompatible_changes() {
    let disk = "Peak device busy time";
    let mut after = fixture(true);
    after["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device: %util await wMB/s\nsda 75 9.99 7\n");
    let model = column_reports(after.clone());
    let table = model
        .compare_columns(column_index(&model, disk), None)
        .unwrap();
    assert_eq!(table.issue, None);
    assert_eq!(table.fields[0].values, [Some("sda"); 2]);
    assert_eq!(table.fields[1].values, [Some("3"), None]);
    assert_eq!(table.fields[2].delta.as_deref(), Some("+0.15"));
    assert_eq!(table.fields[3].delta.as_deref(), Some("+55 pp"));
    let review = table.into_measurements().unwrap().copy_text().unwrap();
    assert!(review.contains("| await | 9.84 | 9.99 | +0.15 |"));
    for excluded in ["sda", "Device", "r/s", "wMB/s"] {
        assert!(!review.contains(excluded));
    }
    let check = |after, issue| {
        let model = column_reports(after);
        let index = column_index(&model, disk);
        for interval in [None, Some(1)] {
            let table = model.compare_columns(index, interval).unwrap();
            assert_eq!(table.issue, Some(issue));
            assert!(table.fields.iter().all(|f| f.delta.is_none()));
            assert!(!table.has_measurements());
            assert!(table.into_measurements().is_none());
        }
    };
    after["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device r/s await %util r/s\nsda 3 9.99 75 2\n");
    check(after.clone(), "Duplicate column headings");
    after["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device r/s await %util\nsdb 3 9.99 75\n");
    check(after, "Different resources");
    let mut after = fixture(true);
    after["collection"]["samples"][5]["stdout"]["at_byte_limit"] = json!(true);
    after["collection"]["samples"][5]["status"] = json!("output-limit");
    check(after.clone(), "Incomplete probe");
    after["target"]["probes"][5]["sampling"] = json!("Different intervals");
    check(after.clone(), "Different sampling settings");
    after["target"]["host_key_fingerprint"] = json!("SHA256:other-fixture-key");
    check(after, "Different SSH targets");
}

#[test]
fn bundle_tracks_the_selected_resource_across_reordering_and_cli_filters() {
    use std::sync::Arc;
    use w11term::{
        ssh::TriageReport,
        triage_comparison::{BundlePosition, Comparison, Filter, Scope},
    };

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    reports(path, fixture(true));
    let sources = ["before report.json", "after report.json"]
        .map(|name| Arc::new(TriageReport::load(&path.join(name)).unwrap()));
    let model = Comparison::new(sources, [None, None]).with_scope(Scope::Disks);
    let filter = Filter::default();
    let index = model
        .changes()
        .iter()
        .position(|c| model.title(c) == "sda · Peak device busy time")
        .unwrap();
    let mut bytes = Vec::new();
    let position = BundlePosition {
        index,
        expanded: true,
        interval: Some(1),
    };
    model
        .write_bundle_at(&filter, Some(position), &mut bytes)
        .unwrap();
    let mut data: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["version"], 1);
    assert!(data["selection"].get("index").is_none());
    let name = "saved.w11triage";
    let file = path.join(name);
    let reload = |data: &Value| {
        fs::write(&file, data.to_string()).unwrap();
        Comparison::load_bundle(&file).unwrap().0
    };
    assert_eq!(reload(&data).bundle_position(), Some(position));
    data["sources"][1]["report"]["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device r/s await %util\nloop0 4 1.25 80\nsda 3 9.99 75\n");
    let reopened = reload(&data);
    let moved = reopened.bundle_position().unwrap();
    assert_ne!(moved.index, position.index);
    assert_eq!(
        reopened.title(&reopened.changes()[moved.index]),
        "sda · Peak device busy time"
    );
    assert_eq!(moved.interval, Some(1));

    for (output, options, preserve) in [
        ("copied.w11triage", &[][..], true),
        ("hidden.w11triage", &["--query", "loop0"][..], false),
        ("other.w11triage", &["--scope", "summary"][..], false),
    ] {
        let result = cli(path)
            .args([
                "compare-linux-triage",
                name,
                "--format",
                "bundle",
                "--output-file",
                output,
            ])
            .args(options)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let copy = Comparison::load_bundle(&path.join(output)).unwrap().0;
        assert_eq!(copy.bundle_position(), preserve.then_some(moved));
    }
    for n in [0, 999_999] {
        data["selection"]["interval"] = json!(n);
        assert_eq!(
            reload(&data).bundle_position(),
            Some(BundlePosition {
                interval: None,
                ..moved
            })
        );
    }
    // Another view keeps the row if it is listed there under the same identity.
    let current = reload(&data);
    assert_eq!(
        current.with_scope(Scope::Disks).bundle_position(),
        current.bundle_position()
    );
    assert_eq!(current.with_scope(Scope::Summary).bundle_position(), None);
    for (field, value) in [
        ("/selection", json!("unknown")),
        ("/selection/interval", json!(-1)),
        ("/selection/row/metric", json!("future")),
        ("/selection/row/kind", json!("future")),
    ] {
        let mut data = data.clone();
        *data.pointer_mut(field).unwrap() = value;
        assert_eq!(reload(&data).bundle_position(), None, "{field}");
    }
    let mut newer = data.clone();
    newer["version"] = json!(1000);
    newer["scope"] = json!("future");
    fs::write(&file, newer.to_string()).unwrap();
    let error = Comparison::load_bundle(&file).err().unwrap();
    assert_eq!(
        error.to_string(),
        "Unsupported Linux triage comparison bundle"
    );
    data["selection"]["row"]["name"] = json!("missing");
    assert_eq!(reload(&data).bundle_position(), None);
    data.as_object_mut().unwrap().remove("selection");
    assert_eq!(reload(&data).bundle_position(), None);
}

#[test]
fn bundle_reopens_a_gap_and_remembers_a_collapsed_chart() {
    use std::sync::Arc;
    use w11term::{
        ssh::TriageReport,
        triage_comparison::{BundlePosition, Comparison, Filter, Scope},
    };

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut after = fixture(true);
    after["collection"]["samples"][2]["stdout"]["text"] =
        json!("r b us sy id\n0 0 0 0 100\n1 0 10 20 70\n2 0 40 50 10\n");
    reports(path, after);
    let sources = ["before report.json", "after report.json"]
        .map(|name| Arc::new(TriageReport::load(&path.join(name)).unwrap()));
    let model = Comparison::new(sources, [None, None]);
    let index = model
        .changes()
        .iter()
        .position(|c| model.title(c) == "Peak CPU busy")
        .unwrap();
    let file = path.join("gap.w11triage");
    for expanded in [true, false] {
        let position = BundlePosition {
            index,
            expanded,
            interval: Some(2),
        };
        model
            .write_bundle_at(
                &Filter::default(),
                Some(position),
                fs::File::create(&file).unwrap(),
            )
            .unwrap();
        let (loaded, _) = Comparison::load_bundle(&file).unwrap();
        assert_eq!(loaded.bundle_position(), Some(position));
        // Changing the view on export must not lose the selected finding.
        let all = loaded.with_scope(Scope::Overview);
        let kept = all.bundle_position().unwrap();
        assert_eq!(all.title(&all.changes()[kept.index]), "Peak CPU busy");
        assert_eq!((kept.expanded, kept.interval), (expanded, Some(2)));
        assert_eq!(
            loaded
                .interval_pair(&loaded.changes()[index])
                .unwrap()
                .change_label(2),
            "Interval 2 · No paired reading"
        );
    }
}

#[test]
fn selected_intervals_compare_matching_readings_only() {
    use std::sync::Arc;
    use w11term::{ssh::TriageReport, triage_comparison::Comparison};

    let dir = tempfile::tempdir().unwrap();
    let label = |after: Value, title: &str, n: usize| {
        reports(dir.path(), after);
        let sources = ["before report.json", "after report.json"]
            .map(|name| Arc::new(TriageReport::load(&dir.path().join(name)).unwrap()));
        let model = Comparison::new(sources, [None, None]);
        let change = model
            .changes()
            .iter()
            .find(|c| model.title(c) == title)
            .unwrap();
        model.interval_pair(change).unwrap().change_label(n)
    };
    let cpu = "Peak CPU busy";
    let mut after = fixture(true);
    after["collection"]["samples"][2]["stdout"]["text"] = json!(concat!(
        "r b si so us sy id wa st\n0 0 0 0 1 0 99 0 0\n",
        "1 0 0 0 0 0 100 0 0\n1 0 0 0 80 10 10 0 0\n"
    ));
    assert_eq!(
        label(after.clone(), cpu, 1),
        "Interval 1 · 52.0% → 0.0% · -52.0 pp"
    );
    assert_eq!(
        label(after.clone(), cpu, 2),
        "Interval 2 · No paired reading"
    );
    after["collection"]["samples"][2]["stdout"]["at_byte_limit"] = json!(true);
    after["collection"]["samples"][2]["status"] = json!("output-limit");
    assert_eq!(label(after, cpu, 1), "Interval 1 · Incomplete probe");

    let mut after = fixture(true);
    after["target"]["probes"][2]["sampling"] = json!("Different intervals");
    assert_eq!(
        label(after.clone(), cpu, 1),
        "Interval 1 · Different sampling settings"
    );
    after["target"]["host_key_fingerprint"] = json!("SHA256:other-fixture-key");
    assert_eq!(label(after, cpu, 1), "Interval 1 · Different SSH targets");

    let mut after = fixture(true);
    let disk = "Peak device busy time";
    assert_eq!(
        label(after.clone(), disk, 1),
        "Interval 1 · 20.0% → 75.0% · +55.0 pp"
    );
    after["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device r/s await %util\nsdb 3 9.99 75\n");
    assert_eq!(
        label(after.clone(), disk, 1),
        "Interval 1 · Different resources"
    );
    // With -z, an idle report has headers and no devices to compare.
    after["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device r/s await %util\nDevice r/s await %util\n");
    assert_eq!(label(after, disk, 1), "Interval 1 · No paired reading");
}

#[test]
fn an_idle_pidstat_interval_does_not_shift_later_pairs() {
    use std::sync::Arc;
    use w11term::{
        ssh::TriageReport,
        triage_comparison::{Comparison, Scope},
    };

    let dir = tempfile::tempdir().unwrap();
    let head = "UID PID %CPU Command";
    let block = |second: &str| {
        json!(format!(
            "00:00:00 {head}\n00:00:01 0 1 5.0 a\n\n00:00:01 {head}\n{second}\n00:00:02 {head}\n00:00:03 0 1 90.0 a\n"
        ))
    };
    let load = |name: &str, second: &str| {
        let mut report = fixture(true);
        report["collection"]["samples"][4]["stdout"]["text"] = block(second);
        let path = dir.path().join(name);
        fs::write(&path, report.to_string()).unwrap();
        Arc::new(TriageReport::load(&path).unwrap())
    };
    let sources = [
        load("idle.json", ""),
        load("busy.json", "00:00:02 0 1 10.0 a\n"),
    ];
    let model = Comparison::new(sources, [None, None]).with_scope(Scope::Processes);
    let pair = model.interval_pair(&model.changes()[0]).unwrap();
    assert_eq!(pair.change_label(2), "Interval 2 · No paired reading");
    assert_eq!(
        pair.change_label(3),
        "Interval 3 · 90.0% → 90.0% · Unchanged"
    );
    assert!(pair.sides.iter().all(|side| side.reported() == 3));
}

#[test]
fn a_filter_is_bounded_and_ignores_repeated_words() {
    use std::sync::Arc;
    use w11term::{
        ssh::TriageReport,
        triage_comparison::{Comparison, Filter},
    };

    let dir = tempfile::tempdir().unwrap();
    reports(dir.path(), fixture(true));
    let sources = ["before report.json", "after report.json"]
        .map(|name| Arc::new(TriageReport::load(&dir.path().join(name)).unwrap()));
    let model = Comparison::new(sources, [None, None]);
    let filter = |query: String| Filter {
        query,
        changes_only: false,
    };
    let once = model.matching_rows(&filter("cpu busy".into()));
    assert!(!once.is_empty());
    assert_eq!(
        model.matching_rows(&filter("busy CPU cpu busy ".into())),
        once
    );

    let limit = w11term::search::MAX_QUERY_BYTES;
    let mut bytes = Vec::new();
    model
        .write_bundle(&filter("a".repeat(limit)), &mut bytes)
        .unwrap();
    let long = "a".repeat(limit + 1);
    let error = model
        .write_bundle(&filter(long.clone()), &mut Vec::new())
        .unwrap_err();
    assert!(error.to_string().contains("exceeds 4096 UTF-8 bytes"));
    let mut data: Value = serde_json::from_slice(&bytes).unwrap();
    let file = dir.path().join("long.w11triage");
    fs::write(&file, data.to_string()).unwrap();
    assert_eq!(Comparison::load_bundle(&file).unwrap().1.query.len(), limit);
    // Earlier builds accepted longer filters. Their reports must still open.
    data["filter"]["query"] = json!(long);
    data["filter"]["changes_only"] = json!(true);
    fs::write(&file, data.to_string()).unwrap();
    let (_, filter) = Comparison::load_bundle(&file).unwrap();
    assert_eq!((filter.query.as_str(), filter.changes_only), ("", true));
}

fn change<'a>(report: &'a Value, title: &str) -> &'a Value {
    report["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["title"] == title)
        .unwrap_or_else(|| panic!("Missing {title}: {report}"))
}

#[test]
fn vmstat_blocked_tasks_wait_and_steal_have_separate_sources_and_units() {
    let dir = tempfile::tempdir().unwrap();
    let mut after = fixture(true);
    after["collection"]["samples"][2]["stdout"]["text"] = json!(concat!(
        "r b si so us sy id wa st\n",
        "1 99 0 0 0 0 0 50 50\n",
        "2 5 0 0 40 12 39 8 1\n",
        "1 0 0 0 40 12 41 2 5\n",
    ));
    reports(dir.path(), after);
    let output = compare(dir.path(), &["--query", "vmstat"]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    for (title, delta, delta_unit, unit, mean, line) in [
        ("Peak blocked tasks", 5.0, "tasks", "tasks", 2.5, 3usize),
        (
            "Peak system I/O wait",
            7.0,
            "percentage_points",
            "%",
            5.0,
            3,
        ),
        (
            "Peak system steal time",
            4.0,
            "percentage_points",
            "%",
            3.0,
            4,
        ),
    ] {
        let row = change(&report, title);
        assert_eq!(row["delta"], json!({"amount":delta,"unit":delta_unit}));
        let series = &row["after"]["intervals"];
        assert_eq!(series["unit"], unit);
        assert_eq!(series["mean"], mean);
        assert_eq!(series["reported"], 2);
        assert_eq!(row["after"]["evidence"]["stdout_line"], line);
        assert_eq!(series["observations"][line - 3]["peak"], true);
    }
}

#[test]
fn vmstat_task_changes_keep_counts_whole_and_means_fractional() {
    use std::sync::Arc;
    use w11term::{ssh::TriageReport, triage_comparison::Comparison};

    let dir = tempfile::tempdir().unwrap();
    let mut after = fixture(true);
    after["collection"]["samples"][2]["stdout"]["text"] = json!(concat!(
        "r b us sy id\n0 0 0 0 100\n",
        "2 1 40 12 48\n1 0 30 15 55\n",
    ));
    reports(dir.path(), after);
    let sources = ["before report.json", "after report.json"]
        .map(|name| Arc::new(TriageReport::load(&dir.path().join(name)).unwrap()));
    let model = Comparison::new(sources, [None, None]);
    let cases = [
        (
            "Peak runnable tasks",
            "3 tasks → 2 tasks · -1 task",
            "Mean 1.5 tasks",
        ),
        (
            "Peak blocked tasks",
            "0 tasks → 1 task · +1 task",
            "Mean 0.5 tasks",
        ),
    ];
    for (title, expected, mean) in cases {
        let row = model
            .changes()
            .iter()
            .find(|c| model.title(c) == title)
            .unwrap();
        let pair = model.interval_pair(row).unwrap();
        assert_eq!(pair.change_label(1), format!("Interval 1 · {expected}"));
        assert!(pair.sides[1].coverage_label("After").ends_with(mean));
        assert!(expected.ends_with(&row.delta.unwrap().to_string()));
    }
    let output = compare(dir.path(), &["--query", "vmstat"]);
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        change(&report, "Peak runnable tasks")["delta"],
        json!({"amount": -1.0, "unit": "tasks"})
    );
    assert_eq!(
        change(&report, "Peak blocked tasks")["delta"],
        json!({"amount": 1.0, "unit": "tasks"})
    );
}

#[test]
fn vmstat_intervals_keep_gaps_skip_boot_and_link_each_peak_to_its_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut after = fixture(true);
    let sample = &mut after["collection"]["samples"][2];
    sample["status"] = json!("output-limit");
    sample["stdout"]["at_byte_limit"] = json!(true);
    sample["stdout"]["text"] = json!(concat!(
        "r b si so us sy id wa st\n",
        "99 0 42 42 95 4 1 0 ?\n", // damaged since-boot row
        "2 0 0 4 40 10 50 0 0\n",
        "3 0 1 ? 70 10 20 0 0\n", // unreadable second interval
        "procs -----memory---- --swap-- -----cpu-----\n",
        "r b so si sy us id wa st\n",
        "4 0 2 5 10 60 30 0 0\n",
        "1 0 3 0 20 50 30 0 0\n", // tied peak, summary selects last
        "8 0 8 8 10 88 2 0 0",    // incomplete line at cap
    ));
    reports(path, after);
    let output = compare(path, &["--scope", "overview"]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let cpu = change(&report, "Peak CPU busy");
    assert_eq!(cpu["before"]["intervals"]["mean"], 52.0);
    assert_eq!(cpu["before"]["intervals"]["complete"], true);
    assert!(cpu["delta"].is_null());
    let series = &cpu["after"]["intervals"];
    assert_eq!(series["unit"], "%");
    assert_eq!(series["reported"], 4);
    assert_eq!(series["complete"], false);
    assert!((series["mean"].as_f64().unwrap() - 190.0 / 3.0).abs() < 1e-6);
    let rows = series["observations"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["interval"], 1);
    assert_eq!(rows[0]["value"], 50.0);
    assert_eq!(rows[1]["interval"], 3);
    assert_eq!(rows[1]["stdout_line"], 7);
    assert_eq!(rows[1]["peak"], false);
    assert_eq!(rows[2]["interval"], 4);
    assert_eq!(rows[2]["peak"], true);
    assert_eq!(
        rows[2]["stdout_line"],
        cpu["after"]["evidence"]["stdout_line"]
    );
    assert_eq!(rows[2]["text"], cpu["after"]["evidence"]["text"]);
    for (name, unit, value) in [
        ("Peak runnable tasks", "tasks", 4.0),
        ("Peak swap in", "KiB/s", 5.0),
        ("Peak swap out", "KiB/s", 2.0),
    ] {
        let intervals = &change(&report, name)["after"]["intervals"];
        assert_eq!(intervals["unit"], unit);
        assert_eq!(intervals["observations"][1]["value"], value);
    }
    assert!(
        change(&report, "Available memory")["before"]
            .get("intervals")
            .is_none()
    );
    let output = compare(path, &["--query", "vmstat busy", "--format", "text"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("After · 3 of 4 intervals · Mean 63.3% · Incomplete probe"));
    assert!(text.contains("Interval 4 · 70.0% · Peak · vmstat output line 8"));
    assert!(!text.contains("Interval 2 ·"));
}

#[test]
fn one_sided_vmstat_does_not_treat_missing_data_as_zero() {
    let dir = tempfile::tempdir().unwrap();
    let mut after = fixture(true);
    let sample = &mut after["collection"]["samples"][2];
    sample["status"] = json!("timed-out");
    sample["exit_status"] = Value::Null;
    reports(dir.path(), after);
    let output = compare(dir.path(), &["--query", "vmstat busy"]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let cpu = change(&report, "Peak CPU busy");
    let series = &cpu["after"]["intervals"];
    assert_eq!(series["reported"], 0);
    assert_eq!(series["complete"], false);
    assert_eq!(series["observations"], json!([]));
    assert!(series["mean"].is_null());
    assert!(cpu["delta"].is_null());
}

#[test]
fn paired_readings_keep_the_matched_lines_on_each_side_of_the_report() {
    let dir = tempfile::tempdir().unwrap();
    for (name, busy) in [("before", 40), ("after", 90)] {
        let mut report = fixture(false);
        triage_pair::kernel_readings(&mut report, busy);
        fs::write(
            dir.path().join(format!("{name} report.json")),
            report.to_string(),
        )
        .unwrap();
    }
    let output = compare(dir.path(), &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let cpu = change(&report, "/proc/stat fallback");
    let disk = change(&report, "/proc/diskstats fallback");
    for (side, ticks, sectors) in [("before", 100, 40), ("after", 150, 90)] {
        assert!(cpu[side]["evidence"].is_null());
        let rows = cpu[side]["evidence_pairs"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["first"]["stdout_line"], 1);
        assert_eq!(rows[0]["second"]["stdout_line"], 4);
        assert_eq!(rows[1]["first"]["stdout_line"], 2);
        assert_eq!(rows[1]["second"]["stdout_line"], 5);
        assert!(
            rows[1]["second"]["text"]
                .as_str()
                .unwrap()
                .starts_with(&format!("cpu0 {ticks} "))
        );
        assert_eq!(
            disk[side]["evidence_pairs"],
            json!([{
                "first": {"stdout_line":1, "text":"8 0 sda 1 0 2 0 1 0 2 0 0 0 0"},
                "second": {"stdout_line":4, "text":format!("8 0 sda 2 0 {sectors} 0 1 0 2 0 0 0 0")},
            }])
        );
    }
    let text = compare(dir.path(), &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    for label in [
        "mpstat stdout lines 1 and 4",
        "mpstat stdout lines 2 and 5",
        "iostat stdout lines 1 and 4",
    ] {
        assert_eq!(text.matches(label).count(), 2, "{text}");
    }
}

#[test]
fn compares_saved_reports_and_keeps_evidence_with_numeric_deltas() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    reports(path, fixture(true));
    let output = compare(path, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["same_endpoint"], true);
    assert_eq!(report["before"]["file_name"], "before report.json");
    assert_eq!(report["before"]["complete_checks"], 9);
    assert_eq!(report["after"]["complete_checks"], 10);
    let cpu = change(&report, "Peak CPU busy");
    assert!(cpu["before"].get("evidence_pairs").is_none());
    assert_eq!(cpu["before"]["value"], "52% user + system");
    assert_eq!(
        cpu["after"]["evidence"],
        json!({ "stdout_line": 3, "text": "3 0 0 8 70 14 14 1 1" })
    );
    assert_eq!(
        cpu["delta"],
        json!({ "amount": 32.0, "unit": "percentage_points" })
    );
    assert_eq!(
        change(&report, "Peak device busy time")["delta"]["amount"],
        55.0
    );
    assert_eq!(change(&report, "dmesg check status")["kind"], "check");
    let checks = report["changed_checks"].as_array().unwrap();
    let dmesg = checks.iter().find(|check| check["id"] == "dmesg").unwrap();
    assert_eq!(dmesg["before"]["status"], "permission-denied");
    assert_eq!(dmesg["before"]["stderr"]["text"], "Operation not permitted");
    assert_eq!(dmesg["after"]["status"], "ok");
    let rendered = report.to_string();
    assert!(!rendered.contains("SHA256:fixture-key") && !rendered.contains("Stale saved finding"));

    let output = compare(path, &["--format", "text"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Delta · +32.0 pp"));
    assert!(text.contains("1 | Operation not permitted"));
}

#[test]
fn swapping_preserves_identity_of_paired_and_one_sided_observations() {
    use std::sync::Arc;
    use w11term::{ssh::TriageReport, triage_comparison::Comparison};

    let directory = tempfile::tempdir().unwrap();
    let mut after = fixture(true);
    after["collection"]["samples"][5]["stdout"]["text"] = json!("");
    reports(directory.path(), after);
    let paths = ["before report.json", "after report.json"].map(|name| directory.path().join(name));
    let sources = paths
        .each_ref()
        .map(|path| Arc::new(TriageReport::load(path).unwrap()));
    let before = Comparison::new(sources, paths.map(Some));
    let swapped = before.swapped();
    assert_eq!(swapped.source_name(0), "after report.json");
    assert_eq!(swapped.source_name(1), "before report.json");

    for title in ["Peak CPU busy", "Peak device busy time"] {
        let change = before
            .changes()
            .iter()
            .find(|change| before.title(change) == title)
            .unwrap();
        let opposite = swapped
            .changes()
            .iter()
            .find(|other| other.matches_swapped(change))
            .unwrap();
        assert_eq!(swapped.title(opposite), title);
        assert_eq!(swapped.value(opposite, 0), before.value(change, 1));
        assert_eq!(swapped.value(opposite, 1), before.value(change, 0));
        assert_eq!(
            swapped.observation_line(opposite, 1),
            before.observation_line(change, 0)
        );
    }
}

#[test]
fn interval_charts_follow_the_peak_resource_and_keep_gaps_in_each_series() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut before = fixture(false);
    before["collection"]["samples"][3]["stdout"]["text"] = json!(concat!(
        "11:59:58 PM CPU %idle %iowait %steal\n",
        "11:59:59 PM all 0 0 0\n",
        "11:59:59 PM 002 20 4 1\n",
        "11:59:59 PM 3 45 0 0\n",
        "12:00:00 AM all 0 0 0\n",
        "12:00:00 AM 3 40 0 0\n",
        "12:00:00 AM CPU %steal %iowait %idle\n",
        "12:00:01 AM 2 5 10 60\n",
        "12:00:01 AM 2 0 0 90\n",
        "Average: 002 0 0 0\n",
    ));
    let mut after = fixture(true);
    let samples = &mut after["collection"]["samples"];
    samples[3]["stdout"]["text"] = json!(concat!(
        "08:00:00 CPU %idle %iowait %steal\n",
        "08:00:01 3 5 3 2\n",
        "08:00:01 2 50 0 0\n",
        "08:00:02 2 25 0 0\n",
        "08:00:03 all 0 0 0\n",
    ));
    samples[5]["stdout"]["text"] = json!(concat!(
        "Device r/s await aqu-sz %util\n",
        "sda 3 9.00 0.25 19\n",
        "Device r/s await aqu-sz %util\n\n",
        "Device: r/s await avgqu-sz %util\n",
        "sdb 1 11.00 0.50 80\n",
        "sda 1 2.00 0.05 0\n",
    ));
    samples[7]["stdout"]["text"] = json!(concat!(
        "08:00:00 IFACE rxkB/s txkB/s\n",
        "08:00:01 eth0 12 8\n",
        "08:00:02 lo 0 0\n",
        "08:00:03 eth0 1 9\n",
        "Average: eth0 50 50\n",
    ));
    samples[8]["stdout"]["text"] = json!(concat!(
        "08:00:00 active/s passive/s\n08:00:01 99 88\n",
        "08:00:00 retrseg/s isegerr/s\n08:00:01 0.25 0\n",
        "08:00:01 active/s passive/s\n08:00:02 100 100\n",
        "08:00:01 isegerr/s retrans/s\n08:00:02 1 0.75\n",
        "Average: 99 99\n",
    ));
    reports(path, after);
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let read = |scope| -> Value {
        let result = compare(path, &["--scope", scope]);
        assert!(result.status.success(), "{result:?}");
        serde_json::from_slice(&result.stdout).unwrap()
    };
    let summary = read("overview");
    let peak = change(&summary, "Peak busy time");
    assert!(peak["delta"].is_null());
    let first = &peak["before"]["intervals"];
    assert_eq!(first["subject"], "2");
    assert_eq!(first["reported"], 3);
    assert_eq!(first["mean"], 50.0);
    assert_eq!(first["observations"].as_array().unwrap().len(), 2);
    assert_eq!(first["observations"][0]["stdout_line"], 3);
    assert_eq!(first["observations"][1]["interval"], 3);
    assert_eq!(first["observations"][1]["value"], 25.0);
    let second = &peak["after"]["intervals"];
    assert_eq!(second["subject"], "3");
    assert_eq!(second["reported"], 3);
    assert_eq!(second["mean"], 90.0);
    let cpus = read("cpus");
    let cpu = change(&cpus, "CPU 2 · Peak busy time");
    assert_eq!(&cpu["before"]["intervals"], first);
    assert_eq!(cpu["after"]["intervals"]["subject"], "2");
    assert_eq!(cpu["after"]["intervals"]["mean"], 62.5);
    let disks = read("disks");
    let disk = &change(&disks, "sda · Peak device busy time")["after"]["intervals"];
    assert_eq!(disk["reported"], 3);
    assert_eq!(disk["mean"], 9.5);
    assert_eq!(disk["observations"][1]["interval"], 3);
    assert_eq!(disk["observations"][1]["value"], 0.0);
    let interfaces = read("interfaces");
    let net = &change(&interfaces, "eth0 · Peak interface traffic")["after"]["intervals"];
    assert_eq!(net["mean"], 15.0);
    assert_eq!(net["observations"][1]["interval"], 3);
    let tcp = &change(&summary, "Peak TCP retransmits")["after"]["intervals"];
    assert_eq!(tcp["unit"], "/s");
    assert_eq!(tcp["reported"], 2);
    assert_eq!(tcp["mean"], 0.5);
    assert_eq!(tcp["observations"][1]["stdout_line"], 8);
}

#[test]
fn disk_comparison_reports_paired_peaks_unchanged_rows_and_one_sided_devices() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][5]["stdout"]["text"] = json!(concat!(
        "Device r/s await aqu-sz %util\n",
        "sda 3 9.84 0.50 20\n",
        "sdb 3 1.00 0.00 18\n",
    ));
    let mut after = fixture(true);
    after["collection"]["samples"][5]["stdout"]["text"] = json!(concat!(
        "Device r/s await aqu-sz %util\n",
        "nvme0n1 9 19.00 2.10 99\n",
        "sda 3 9.99 0.50 26\n",
        "Device: r/s await aqu-sz %util\n",
        "sda 3 8.00 0.40 25\n",
    ));
    reports(path, after.clone());
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let summary = &compare(path, &[]);
    assert!(summary.status.success(), "{summary:?}");
    let summary: Value = serde_json::from_slice(&summary.stdout).unwrap();
    assert!(summary.get("scope").is_none());
    assert!(change(&summary, "Peak device busy time")["delta"].is_null());

    let output = compare(path, &["--scope", "disks"]);
    assert!(output.status.success(), "{output:?}");
    let disks: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(disks["scope"], "disks");
    assert_eq!(disks["changes"].as_array().unwrap().len(), 12);
    let reads = change(&disks, "sda · Peak read IOPS");
    assert_eq!(reads["before"]["value"], "3.00 IOPS");
    assert_eq!(reads["after"]["value"], "3.00 IOPS");
    assert!(reads["delta"].is_null());
    assert_eq!(disks["changed_checks"].as_array().unwrap().len(), 1);
    assert_eq!(disks["changed_checks"][0]["id"], "iostat");

    let busy = change(&disks, "sda · Peak device busy time");
    assert_eq!(
        busy["disk"],
        json!({"device": "sda", "metric": "device_busy", "comparable": true})
    );
    assert_eq!(busy["delta"]["amount"], 6.0);
    assert_eq!(busy["before"]["evidence"]["stdout_line"], 2);
    assert_eq!(
        busy["after"]["evidence"],
        json!({"stdout_line": 3, "text": "sda 3 9.99 0.50 26"})
    );
    let same_queue = change(&disks, "sda · Peak average disk queue");
    assert_eq!(same_queue["disk"]["comparable"], true);
    assert!(same_queue["delta"].is_null());
    let missing_after = change(&disks, "sdb · Peak device busy time");
    assert_eq!(missing_after["disk"]["comparable"], false);
    assert!(missing_after["after"]["value"].is_null());
    assert!(missing_after["delta"].is_null());
    let missing_before = change(&disks, "nvme0n1 · Peak device busy time");
    assert!(missing_before["before"]["evidence"].is_null());
    assert_eq!(missing_before["after"]["evidence"]["stdout_line"], 2);

    let text = compare(path, &["--scope", "disks", "--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("Disk measurements · 12"));
    assert!(text.contains("After · 26.0% · iostat stdout line 3"));
    assert!(text.contains("Delta · +6.0 pp"));

    for mismatch in ["endpoint", "recipe", "truncated"] {
        let mut after = after.clone();
        match mismatch {
            "endpoint" => after["target"]["host_key_fingerprint"] = json!("SHA256:other"),
            "recipe" => after["target"]["probes"][5]["sampling"] = json!("Different recipe"),
            _ => after["collection"]["samples"][5]["stdout"]["at_byte_limit"] = json!(true),
        }
        fs::write(path.join("after report.json"), after.to_string()).unwrap();
        let output = compare(path, &["--scope", "disks"]);
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        let busy = change(&report, "sda · Peak device busy time");
        assert_eq!(busy["disk"]["comparable"], false);
        assert!(busy["delta"].is_null());
        assert_eq!(busy["after"]["value"], "26.0%");
    }
}

#[test]
fn disk_iops_keeps_interval_gaps_and_distinguishes_operation_and_byte_rates() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device w/s r/s rkB/s wkB/s\nsda 1 1 300 300\n");
    let mut after = fixture(true);
    after["collection"]["samples"][5]["stdout"]["text"] = json!(concat!(
        "Device r/s w/s rkB/s wkB/s\nsda 0 0 0 0\n",
        "Device r/s w/s rkB/s wkB/s\n\n",
        "Device r/s w/s rkB/s wkB/s\nsda 7.25 1.25 128 16\n",
        "Device r/s\nsda 12\n",
    ));
    reports(path, after);
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let output = compare(path, &["--scope", "disks"]);
    assert!(output.status.success(), "{output:?}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    let total = change(&result, "sda · Peak disk IOPS");
    assert_eq!(total["disk"]["metric"], "disk_iops");
    assert_eq!(
        total["delta"],
        json!({"amount":6.5,"unit":"operations_per_second"})
    );
    assert_eq!(total["after"]["evidence"]["stdout_line"], 6);
    let series = &total["after"]["intervals"];
    assert_eq!(series["unit"], "IOPS");
    assert_eq!(series["reported"], 4);
    assert_eq!(series["mean"], 4.25);
    assert_eq!(series["observations"][1]["interval"], 3);
    assert_eq!(
        change(&result, "sda · Peak read IOPS")["after"]["value"],
        "12.00 IOPS"
    );
    assert_eq!(
        change(&result, "sda · Peak disk throughput")["delta"]["amount"],
        -456.
    );
}

#[test]
fn disk_throughput_compares_normalized_peaks_with_their_original_rows() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][5]["stdout"]["text"] = json!(concat!(
        "Device rkB/s wkB/s\nsda 900 1\n",
        "Device wkB/s rkB/s\nsda 600 400\nsdb 0 0\n",
    ));
    let mut after = fixture(true);
    after["collection"]["samples"][5]["stdout"]["text"] =
        json!("Device wMB/s rMB/s\nsda 0.75 0.25\n");
    reports(path, after.clone());
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let disks = || {
        let output = compare(path, &["--scope", "disks"]);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let result = disks();
    let row = change(&result, "sda · Peak disk throughput");
    assert_eq!(row["disk"]["metric"], "disk_throughput");
    assert_eq!(row["before"]["value"], "1000.00 KiB/s");
    assert_eq!(row["before"]["evidence"]["stdout_line"], 4);
    assert_eq!(row["after"]["value"], "1024.00 KiB/s");
    assert_eq!(row["delta"]["amount"], 24.);
    assert_eq!(row["delta"]["unit"], "kibibytes_per_second");
    let gap = change(&result, "sdb · Peak disk throughput");
    assert_eq!(gap["before"]["value"], "0.00 KiB/s");
    assert!(gap["delta"].is_null());
    assert_eq!(gap["disk"]["comparable"], false);
    after["target"]["host_key_fingerprint"] = json!("SHA256:other");
    fs::write(path.join("after report.json"), after.to_string()).unwrap();
    let result = disks();
    assert!(change(&result, "sda · Peak disk throughput")["delta"].is_null());
}

#[test]
fn interface_comparison_pairs_interval_peaks_without_combining_separate_times() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][7]["stdout"]["text"] = json!(concat!(
        "11:11:12 AM IFACE rxkB/s txkB/s %ifutil\n",
        "11:11:13 AM eth0 100.00 1.00 1\n",
        "11:11:14 AM eth0 5.00 90.00 1\n",
        "11:11:14 AM br0 7.00 2.00 1\n",
        "11:11:14 AM lo 0.50 0.50 0\n",
        "Average: eth0 999.00 999.00 99\n",
    ));
    let mut after = fixture(true);
    after["collection"]["samples"][7]["stdout"]["text"] = json!(concat!(
        "21:11:12 IFACE rxkB/s txkB/s %ifutil\n",
        "21:11:13 eth0 110.00 2.00 1\n",
        "21:11:14 eth0 7.00 95.00 1\n",
        "21:11:14 br1 10.00 1.00 1\n",
        "21:11:14 lo 0.50 0.50 0\n",
        "Average: eth0 1000.00 1000.00 99\n",
    ));
    for (report, start) in [
        (&mut before, "2026-01-02T11:11:12Z"),
        (&mut after, "2026-07-02T21:11:12Z"),
    ] {
        let start = chrono::DateTime::parse_from_rfc3339(start)
            .unwrap()
            .timestamp_millis();
        let collection = &mut report["collection"];
        collection["started_unix_ms"] = json!(start);
        collection["finished_unix_ms"] = json!(start + 5000);
        collection["samples"][7]["started_unix_ms"] = json!(start);
        collection["samples"][7]["finished_unix_ms"] = json!(start + 5000);
    }
    reports(path, after.clone());
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let output = compare(path, &["--scope", "interfaces"]);
    assert!(output.status.success(), "{output:?}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["scope"], "interfaces");
    assert_eq!(result["changes"].as_array().unwrap().len(), 12);
    assert_eq!(result["changed_checks"].as_array().unwrap().len(), 1);
    assert_eq!(result["changed_checks"][0]["id"], "sar-dev");
    let rx = change(&result, "eth0 · Peak receive rate");
    let tx = change(&result, "eth0 · Peak transmit rate");
    let total = change(&result, "eth0 · Peak interface traffic");
    assert_eq!(
        rx["interface"],
        json!({"name": "eth0", "metric": "interface_receive", "comparable": true})
    );
    assert_eq!(rx["delta"]["amount"], 10.0);
    assert_eq!(tx["delta"]["amount"], 5.0);
    assert_eq!(
        tx["after"]["evidence"],
        json!({"stdout_line": 3, "text": "21:11:14 eth0 7.00 95.00 1"})
    );
    assert_eq!(total["before"]["value"], "101.00 KiB/s");
    assert_eq!(total["after"]["value"], "112.00 KiB/s");
    assert_eq!(total["delta"]["amount"], 11.0);
    assert_eq!(total["after"]["evidence"]["stdout_line"], 2);
    assert!(total.get("disk").is_none());
    let unchanged = change(&result, "lo · Peak interface traffic");
    assert_eq!(unchanged["interface"]["comparable"], true);
    assert!(unchanged["delta"].is_null());
    let removed = change(&result, "br0 · Peak receive rate");
    assert_eq!(removed["interface"]["comparable"], false);
    assert!(removed["after"]["evidence"].is_null());
    let added = change(&result, "br1 · Peak transmit rate");
    assert!(added["before"]["value"].is_null());

    let output = compare(path, &["--scope", "interfaces", "--format", "text"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Interface measurements · 12"));
    let time = chrono::DateTime::parse_from_rfc3339("2026-07-02T21:11:14Z")
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S %:z");
    assert!(text.contains(&format!(
        "After · 95.00 KiB/s · sar-dev stdout line 3 · {time}"
    )));
    assert!(text.contains("3 | 21:11:14 eth0 7.00 95.00 1"));
    assert!(text.contains("Delta · +5.00 KiB/s"));

    after["collection"]["samples"][7]["stdout"]["at_byte_limit"] = json!(true);
    fs::write(path.join("after report.json"), after.to_string()).unwrap();
    let output = compare(path, &["--scope", "interfaces"]);
    assert!(output.status.success(), "{output:?}");
    let partial: Value = serde_json::from_slice(&output.stdout).unwrap();
    let tx = change(&partial, "eth0 · Peak transmit rate");
    assert_eq!(tx["interface"]["comparable"], false);
    assert!(tx["delta"].is_null());
    assert_eq!(tx["after"]["evidence"]["stdout_line"], 3);
}

#[test]
fn logical_cpu_comparison_pairs_independent_peaks_and_keeps_incomparable_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][3]["stdout"]["text"] = json!(concat!(
        "11:11:12 AM CPU %usr %nice %sys %iowait %irq %soft %steal %guest %gnice %idle\n",
        "11:11:13 AM all 80 0 20 0 0 0 0 0 0 0\n",
        "11:11:13 AM 10 30 0 10 4 0 0 1 0 0 55\n",
        "11:11:13 AM 2 20 0 20 3 0 0 2 0 0 55\n",
        "11:11:14 AM 2 10 0 10 12 0 0 6 0 0 62\n",
        "11:11:14 AM 3 0 0 0 0.01 0 0 0 0 0 100\n",
        "Average: 2 80 0 20 0 0 0 0 0 0 0\n",
    ));
    let mut after = fixture(true);
    after["collection"]["samples"][3]["stdout"]["text"] = json!(concat!(
        "21:11:12 CPU %idle %iowait %steal\n",
        "21:11:13 2 21 4 5\n",
        "21:11:13 10 55 4 1\n",
        "21:11:14 2 65 12 8\n",
        "21:11:14 4 100 0.03 0\n",
        "21:11:15 CPU %idle %iowait\n",
        "21:11:15 5 97 3\n",
    ));
    reports(path, after.clone());
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let options = ["--scope", "cpus"];
    let read = || {
        let output = compare(path, &options);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let report = read();
    assert_eq!(report["scope"], "cpus");
    assert_eq!(report["changed_checks"][0]["id"], "mpstat");
    let cpu_ids: Vec<_> = report["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["cpu"]["id"].as_u64().unwrap())
        .collect();
    assert_eq!(cpu_ids, [2, 2, 2, 3, 3, 3, 4, 4, 5, 10, 10, 10]);
    let busy = change(&report, "CPU 2 · Peak busy time");
    assert_eq!(
        busy["cpu"],
        json!({"id":2,"metric":"logical_cpu_busy","comparable":true})
    );
    assert_eq!(
        busy["delta"],
        json!({"amount":30.0,"unit":"percentage_points"})
    );
    assert_eq!(busy["before"]["value"], "40.0%");
    assert_eq!(busy["after"]["value"], "70.0%");
    assert_eq!(
        busy["before"]["evidence"],
        json!({"stdout_line":4,"text":"11:11:13 AM 2 20 0 20 3 0 0 2 0 0 55"})
    );
    assert_eq!(busy["after"]["evidence"]["stdout_line"], 2);
    let wait = change(&report, "CPU 2 · Peak I/O wait");
    assert_eq!(wait["cpu"]["metric"], "logical_cpu_io_wait");
    assert_eq!(wait["before"]["evidence"]["stdout_line"], 5);
    assert_eq!(wait["after"]["evidence"]["stdout_line"], 4);
    assert_eq!(wait["cpu"]["comparable"], true);
    assert!(wait["delta"].is_null());
    let steal = change(&report, "CPU 2 · Peak steal time");
    assert_eq!(steal["delta"]["amount"], 2.0);
    let offline = change(&report, "CPU 3 · Peak busy time");
    assert_eq!(offline["before"]["value"], "0.0%");
    assert_eq!(offline["cpu"]["comparable"], false);
    assert!(offline["after"]["value"].is_null());

    let output = compare(path, &["--scope", "cpus", "--format", "text"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Logical CPU measurements · 12"));
    assert!(text.contains("Delta · +30.0 pp"));
    assert!(text.contains("After · 70.0% · mpstat stdout line 2"));

    let mut truncated = after.clone();
    truncated["collection"]["samples"][3]["stdout"]["at_byte_limit"] = json!(true);
    let mut other_host = after.clone();
    other_host["target"]["host_key_fingerprint"] = json!("SHA256:different-fixture-key");
    after["target"]["probes"][3]["sampling"] = json!("Different interval");
    for incomplete in [truncated, other_host, after] {
        fs::write(path.join("after report.json"), incomplete.to_string()).unwrap();
        let report = read();
        let busy = change(&report, "CPU 2 · Peak busy time");
        assert_eq!(busy["cpu"]["comparable"], false);
        assert_eq!(busy["after"]["value"], "70.0%");
        assert!(busy["delta"].is_null());
    }
}

#[test]
fn process_export_keeps_source_lines_for_many_interleaved_groups() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut after = fixture(false);
    let mut stdout = String::from("17:00:00 UID PID %CPU Command\r\n\r\n");
    for pid in 1..=200 {
        stdout.push_str(&format!("17:00:01 99 {pid} 0 worker-{pid}\n"));
    }
    for pid in 1..=200 {
        stdout.push_str(&format!("\r\n 17:00:02 99 {pid} {pid} worker-{pid}\t"));
    }
    assert!(stdout.len() < 16 * 1024);
    after["collection"]["samples"][4]["stdout"]["text"] = json!(stdout);
    reports(path, after);
    let output = compare(path, &["--scope", "processes"]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let changes = report["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 200);
    // Descending peak CPU means each group looks up earlier lines than the last.
    for (change, pid) in changes.iter().zip((1..=200).rev()) {
        let side = &change["after"];
        let observations = side["intervals"]["observations"].as_array().unwrap();
        assert_eq!(observations.len(), 2);
        assert_eq!(observations[0]["stdout_line"], pid + 2);
        assert_eq!(
            observations[0]["text"],
            format!("17:00:01 99 {pid} 0 worker-{pid}")
        );
        assert_eq!(observations[1]["stdout_line"], pid + 203);
        assert_eq!(
            observations[1]["text"],
            format!("17:00:02 99 {pid} {pid} worker-{pid}")
        );
        assert_eq!(side["evidence"]["text"], observations[1]["text"]);
        assert_eq!(side["evidence"]["stdout_line"], pid + 203);
    }
}

#[test]
fn process_comparison_pairs_command_and_owner_with_each_peaks_pid() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut before = fixture(false);
    before["collection"]["samples"][4]["stdout"]["text"] = json!(concat!(
        "Linux (8 CPU)\n",
        "11:59:58 PM UID PID %usr %system %CPU CPU Command\n",
        "11:59:59 PM 1000 42 90.00 30.50 120.50 2 worker alpha\n",
        "11:59:59 PM 1000 43 90.00 0.00 90.00 3 worker alpha\n",
        "11:59:59 PM 0 44 20.00 0.00 20.00 3 worker alpha\n",
        "12:00:00 AM 1000 45 75.00 0.00 75.00 3 worker  alpha\n",
        "12:00:00 AM 1000 46 0.00 0.00 0.00 3 sleeper\n",
        "12:00:01 AM 1000 49 100.00 0.00 100.00 3 worker alpha\n",
        "Average: 1000 42 500.00 0.00 500.00 - worker alpha\n",
    ));
    let mut after = fixture(false);
    after["collection"]["samples"][4]["stdout"]["text"] = json!(concat!(
        "17:00:00 UID PID %CPU CPU Command\n",
        "17:00:01 1000 77 160.50 2 worker alpha\n",
        "17:00:01 0 78 20.00 3 worker alpha\n",
        "17:00:02 1000 42 10.00 3 different command\n",
        "17:00:02 1000 100 12.00 1 sleeper\n",
        "17:00:02 1000 0 999.00 2 invalid pid\n",
    ));
    reports(path, after.clone());
    fs::write(path.join("before report.json"), before.to_string()).unwrap();
    let read = || {
        let output = compare(path, &["--scope", "processes"]);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let report = read();
    assert_eq!(report["scope"], "processes");
    assert!(report.get("filter").is_none());
    assert_eq!(report["changed_checks"][0]["id"], "pidstat");
    let rows = report["changes"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(
        rows[0]["title"],
        "worker alpha · UID 1000 · Peak process CPU"
    );
    assert_eq!(
        rows[0]["process"],
        json!({"command":"worker alpha","uid":1000,"comparable":true})
    );
    assert_eq!(
        rows[0]["delta"],
        json!({"amount":40.0,"unit":"percentage_points"})
    );
    assert_eq!(rows[0]["before"]["pid"], 42);
    assert_eq!(rows[0]["after"]["pid"], 77);
    assert_eq!(rows[0]["before"]["evidence"]["stdout_line"], 3);
    let intervals = &rows[0]["before"]["intervals"];
    assert_eq!(intervals["reported"], 3);
    assert_eq!(intervals["complete"], true);
    let observed = intervals["observations"].as_array().unwrap();
    assert_eq!(observed.len(), 2);
    assert_eq!(observed[0]["interval"], 1);
    assert_eq!(observed[0]["recorded_clock"], "23:59:59");
    assert_eq!(observed[0]["pid"], 42);
    assert_eq!(observed[0]["cpu_percent"], 120.5);
    assert_eq!(observed[1]["interval"], 3);
    assert_eq!(observed[1]["recorded_clock"], "00:00:01");
    assert_eq!(observed[1]["pid"], 49);
    assert_eq!(observed[1]["stdout_line"], 8);
    assert_eq!(
        rows[0]["after"]["evidence"]["text"],
        "17:00:01 1000 77 160.50 2 worker alpha"
    );
    let one_sided = change(&report, "worker  alpha · UID 1000 · Peak process CPU");
    assert_eq!(one_sided["before"]["pid"], 45);
    assert_eq!(one_sided["process"]["comparable"], false);
    assert!(one_sided["after"]["value"].is_null());
    assert_eq!(one_sided["after"]["intervals"]["reported"], 2);
    assert_eq!(one_sided["after"]["intervals"]["observations"], json!([]));
    assert_eq!(
        change(&report, "worker alpha · UID 0 · Peak process CPU")["before"]["pid"],
        44
    );
    assert_eq!(
        change(&report, "sleeper · UID 1000 · Peak process CPU")["delta"]["amount"],
        12.0
    );
    assert!(change(&report, "different command · UID 1000 · Peak process CPU")["delta"].is_null());

    let output = compare(path, &["--scope", "processes", "--format", "text"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Process CPU measurements · 5"));
    assert!(text.contains("After · 160.5% · PID 77 · pidstat stdout line 2"));
    assert!(text.contains("Before · Process observed in 2 of 3 reported intervals"));
    assert!(text.contains("Interval 3 · 00:00:01 · 100.0% · PID 49 · pidstat output line 8"));

    let query = " WORKER pid 77 ";
    let output = compare(
        path,
        &["--scope", "processes", "--changes-only", "--query", query],
    );
    assert!(output.status.success(), "{output:?}");
    let filtered: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        filtered["filter"],
        json!({"query": query, "changes_only": true})
    );
    assert_eq!(filtered["changes"], json!([rows[0]]));
    assert_eq!(filtered["changed_checks"], report["changed_checks"]);

    let output = compare(path, &["--scope", "processes", "--changes-only"]);
    assert!(output.status.success(), "{output:?}");
    let changed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(changed["changes"].as_array().unwrap().len(), 4);
    assert!(
        changed["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["process"]["uid"] == 1000)
    );
    assert!(
        changed["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["title"] == "different command · UID 1000 · Peak process CPU")
    );

    let options = [
        "--scope",
        "processes",
        "--changes-only",
        "--query",
        "pid 78",
    ];
    let no_match = compare(path, &options);
    assert!(no_match.status.success(), "{no_match:?}");
    let no_match: Value = serde_json::from_slice(&no_match.stdout).unwrap();
    assert_eq!(no_match["changes"], json!([]));
    assert_eq!(no_match["changed_checks"], json!([]));
    let text = compare(path, &[options.as_slice(), &["--format", "text"]].concat());
    assert!(text.status.success(), "{text:?}");
    assert!(
        String::from_utf8(text.stdout)
            .unwrap()
            .contains("No matching triage comparisons.")
    );

    let mut incomplete = after.clone();
    incomplete["collection"]["samples"][4]["stdout"]["at_byte_limit"] = json!(true);
    incomplete["collection"]["samples"][4]["stdout"]["text"] = json!(format!(
        "{}17:00:03 1000 77 990.00 2 worker al",
        after["collection"]["samples"][4]["stdout"]["text"]
            .as_str()
            .unwrap()
    ));
    let mut stderr_limit = incomplete.clone();
    stderr_limit["collection"]["samples"][4]["status"] = json!("output-limit");
    stderr_limit["collection"]["samples"][4]["stdout"]["at_byte_limit"] = json!(false);
    stderr_limit["collection"]["samples"][4]["stderr"]["at_byte_limit"] = json!(true);
    after["target"]["probes"][4]["sampling"] = json!("Different sampling");
    for (index, report) in [incomplete, stderr_limit, after].into_iter().enumerate() {
        fs::write(path.join("after report.json"), report.to_string()).unwrap();
        let result = read();
        let row = change(&result, "worker alpha · UID 1000 · Peak process CPU");
        assert_eq!(result["changes"].as_array().unwrap().len(), 5);
        assert_eq!(row["process"]["comparable"], false);
        assert_eq!(row["after"]["pid"], 77);
        assert_eq!(row["after"]["intervals"]["complete"], index == 2);
        assert_eq!(row["after"]["intervals"]["reported"], 2);
        assert!(row["delta"].is_null());
    }
}

#[test]
fn triage_query_matches_summary_probe_and_status_and_limits_exported_checks() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    reports(path, fixture(true));
    let output = compare(path, &["--query", "DENIED dmesg", "--changes-only"]);
    assert!(output.status.success(), "{output:?}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    let titles: Vec<_> = result["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["dmesg check status", "dmesg coverage"]);
    assert_eq!(result["changed_checks"].as_array().unwrap().len(), 1);
    assert_eq!(result["changed_checks"][0]["id"], "dmesg");
}

#[test]
fn overview_includes_steady_findings_with_both_source_lines_and_restores_the_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    // Same total CPU, different user/system mix and line number.
    let mut after = fixture(false);
    after["collection"]["samples"][2]["stdout"]["text"] =
        json!("r b si so us sy id wa st\n99 1 42 42 95 4 1 0 0\n\n3 0 0 8 12 40 46 1 1\n");
    reports(path, after);
    let query = ["--scope", "overview", "--query", "vmstat cpu busy"];
    let output = compare(path, &query);
    assert!(output.status.success(), "{output:?}");
    let overview: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(overview["scope"], "overview");
    assert_eq!(overview["changes"].as_array().unwrap().len(), 1);
    let cpu = change(&overview, "Peak CPU busy");
    assert_eq!(cpu["before"]["value"], "52% user + system");
    assert_eq!(cpu["after"]["value"], cpu["before"]["value"]);
    assert_eq!(cpu["before"]["evidence"]["stdout_line"], 3);
    assert_eq!(cpu["after"]["evidence"]["stdout_line"], 4);
    assert_ne!(
        cpu["before"]["evidence"]["text"],
        cpu["after"]["evidence"]["text"]
    );
    assert!(cpu["delta"].is_null());
    assert_eq!(overview["changed_checks"].as_array().unwrap().len(), 1);
    for args in [&[][..], &["--scope", "overview", "--changes-only"]] {
        let output = compare(path, args);
        assert!(output.status.success(), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["changes"], json!([]));
    }
    let name = "steady.w11triage";
    let saved = compare(
        path,
        &[
            query.as_slice(),
            &["--format", "bundle", "--output-file", name],
        ]
        .concat(),
    );
    assert!(saved.status.success(), "{saved:?}");
    let restored = cli(path)
        .args(["compare-linux-triage", name])
        .output()
        .unwrap();
    assert!(restored.status.success(), "{restored:?}");
    assert_eq!(restored.stdout, output.stdout);
}

#[test]
fn overview_keeps_the_summary_prefix_including_recipe_and_one_sided_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut after = fixture(true);
    after["target"]["probes"][1]["sampling"] = json!("Changed interval");
    after["collection"]["samples"][5]["stdout"]["text"] = json!("");
    reports(path, after);
    let read = |args: &[&str]| -> Value {
        let output = compare(path, args);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let summary = read(&[]);
    let overview = read(&["--scope", "overview"]);
    let only_changes = read(&["--scope", "overview", "--changes-only"]);
    assert_eq!(only_changes["changed_checks"], summary["changed_checks"]);
    let changes = summary["changes"].as_array().unwrap();
    let rows = overview["changes"].as_array().unwrap();
    assert_eq!(
        &rows[..changes.len()],
        only_changes["changes"].as_array().unwrap()
    );
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["changed"], i < changes.len());
        if let Some(original) = changes.get(i) {
            let mut row = row.clone();
            row.as_object_mut().unwrap().remove("changed");
            assert_eq!(&row, original);
        }
    }
    assert_eq!(
        rows.iter().filter(|row| row["kind"] == "check").count(),
        PROBES.len()
    );
    assert_eq!(
        overview["changed_checks"].as_array().unwrap().len(),
        PROBES.len()
    );
    assert_eq!(change(&overview, "uptime check status")["kind"], "check");
    assert_eq!(
        change(&only_changes, "dmesg check or sampling changed")["kind"],
        "check"
    );
    assert!(change(&only_changes, "Peak device busy time")["after"]["value"].is_null());
    let text = compare(
        path,
        &[
            "--scope", "overview", "--query", "runnable", "--format", "text",
        ],
    );
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("Triage checks and findings · 1"));
    assert!(text.contains("Peak runnable tasks"));
    assert!(!text.contains("Operation not permitted"));
}

#[test]
fn withholds_incomparable_deltas_and_never_replaces_a_report() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut after = fixture(true);
    after["target"]["host_key_fingerprint"] = json!("SHA256:other-fixture-key");
    after["target"]["probes"][2]["sampling"] = json!("Changed intervals");
    reports(path, after);
    let destination = path.join("comparison.json");
    let save = ["--output-file", "comparison.json"];
    let output = compare(path, &save);
    assert!(output.status.success(), "{output:?}");
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    let original = fs::read(&destination).unwrap();
    let report: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(report["same_endpoint"], false);
    assert!(change(&report, "Peak CPU busy")["delta"].is_null());
    assert!(change(&report, "Peak device busy time")["delta"].is_null());
    assert_eq!(
        change(&report, "vmstat check or sampling changed")["kind"],
        "check"
    );
    let collision = compare(path, &save);
    assert!(!collision.status.success());
    assert_eq!(fs::read(&destination).unwrap(), original);

    fs::write(path.join("after report.json"), b"{}").unwrap();
    let invalid = compare(path, &["--output-file", "invalid.json"]);
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
    let error: Value = serde_json::from_slice(&invalid.stderr).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("Reading the after triage report")
    );
    assert!(!path.join("invalid.json").exists());
}
