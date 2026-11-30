use serde_json::{Value, json};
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
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .args([verb, "before report.json", "after report.json"])
        .args(options)
        .output()
        .unwrap()
}

fn checked(directory: &Path, options: &[&str], exit: i32) -> Value {
    let output = triage_cli(directory, "check-linux-triage", options);
    assert_eq!(output.status.code(), Some(exit), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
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

fn change<'a>(report: &'a Value, title: &str) -> &'a Value {
    report["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["title"] == title)
        .unwrap_or_else(|| panic!("Missing {title}: {report}"))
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
