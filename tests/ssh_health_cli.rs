use chrono::{DateTime, Local};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use w11term::ssh::health::{
    group::{
        comparison::{Comparison as GroupComparison, Limits as GroupLimits},
        report::Report as GroupReport,
        watch::{Schedule, evidence},
    },
    saved::{
        Document, Outcome,
        docker_usage::{Budget, Recording, RecordingComparisonOptions, Sort as DockerSort},
    },
};

const SAVE_ROLLOUT_SETUP: &str = "save-ssh-group-health-rollout-setup";
const INSPECT_ROLLOUT_SETUP: &str = "inspect-ssh-group-health-rollout-setup";

fn run(directory: &Path, verb: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .arg(verb)
        .args(args)
        .output()
        .unwrap()
}

fn compare(directory: &Path, args: &[&str]) -> Output {
    run(directory, "compare-ssh-health", args)
}

fn docker_snapshot(host: &str, name: &str, memory: u64) -> Value {
    let usage = |memory_used_bytes| {
        json!({
            "cpu_basis_points": 5000, "memory_used_bytes": memory_used_bytes,
            "memory_limit_basis_points": null, "memory_display": "",
            "network_display": "", "block_io_display": "", "tasks": null
        })
    };
    json!({
        "kind": "w11term-docker-usage", "schema_version": 1,
        "endpoint": {"user": "ops", "host": host, "port": 2222},
        "sampled_at": "2026-11-01T10:22:33+02:00", "stale": false,
        "scope": {"compose_project": "dev", "compose_service": null, "filter": ""},
        "sort": "cpu", "reported_containers": 2,
        "containers": [
            {"id": "a".repeat(64), "name": name, "usage": usage(memory)},
            {"id": "b".repeat(64), "name": "stable", "usage": usage(4096)}
        ]
    })
}

#[test]
fn docker_recording_review_keeps_gaps_and_counts_replacements_separately() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("incident.json");
    let before = docker_snapshot("dev.example", "worker", 1024);
    let mut after = docker_snapshot("dev.example", "worker", 2048);
    after["containers"][0]["id"] = json!("c".repeat(64));
    let mut recording = json!({
        "kind": "w11term-docker-usage-recording", "schema_version": 1,
        "endpoint": before["endpoint"], "scope": before["scope"], "sort": "cpu",
        "started_at": before["sampled_at"], "duration_seconds": 10, "interval_seconds": 5,
        "samples": [
            {"offset_seconds": 0, "status": "captured", "sampled_at": before["sampled_at"], "containers": before["containers"]},
            {"offset_seconds": 5, "status": "gap", "reason": "missed-interval"},
            {"offset_seconds": 10, "status": "captured", "sampled_at": "2026-11-01T10:22:43+02:00", "containers": after["containers"]}
        ]
    });
    fs::write(&path, recording.to_string()).unwrap();
    let output = run(
        dir.path(),
        "summarize-docker-usage-recording",
        &["incident.json"],
    );
    assert!(output.status.success(), "{output:?}");
    let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["scheduled_samples"], 3);
    assert_eq!(summary["captured_samples"], 2);
    assert_eq!(
        summary["gaps"],
        json!([{"offset_seconds": 5, "reason": "missed-interval"}])
    );
    assert_eq!(summary["containers"][0]["id"], json!("a".repeat(64)));
    assert_eq!(summary["containers"][0]["present_samples"], 1);
    assert_eq!(summary["containers"][1]["present_samples"], 2);
    assert_eq!(summary["containers"][2]["id"], json!("c".repeat(64)));
    assert_eq!(
        summary["containers"][2]["metrics"][1]["peak"],
        json!({"offset_seconds": 10, "value": 2048})
    );

    let captured = run(
        dir.path(),
        "extract-docker-usage-sample",
        &["incident.json", "--at-seconds", "10"],
    );
    assert!(captured.status.success(), "{captured:?}");
    let extracted: Value = serde_json::from_slice(&captured.stdout).unwrap();
    assert_eq!(extracted["kind"], "w11term-docker-usage");
    assert_eq!(extracted["containers"], after["containers"]);
    assert_eq!(extracted["endpoint"], before["endpoint"]);
    for offset in ["5", "6"] {
        let absent = run(
            dir.path(),
            "extract-docker-usage-sample",
            &[
                "incident.json",
                "--at-seconds",
                offset,
                "--output-file",
                "missing.json",
            ],
        );
        assert_eq!(absent.status.code(), Some(1), "{absent:?}");
        assert!(!dir.path().join("missing.json").exists());
    }
    recording["samples"][2]["offset_seconds"] = json!(5);
    fs::write(&path, recording.to_string()).unwrap();
    let malformed = run(
        dir.path(),
        "summarize-docker-usage-recording",
        &["incident.json"],
    );
    assert_eq!(malformed.status.code(), Some(1), "{malformed:?}");
    assert!(String::from_utf8_lossy(&malformed.stderr).contains("sample offset"));
}

const CHECK_DOCKER_RECORDING: &str = "check-docker-usage-recording";

fn docker_recording_with_middle_peak() -> Value {
    let first = docker_snapshot("dev.example", "worker before", 2048);
    let mut middle = docker_snapshot("dev.example", "worker live", 5120);
    middle["containers"][0]["usage"]["cpu_basis_points"] = json!(17525);
    middle["containers"][0]["usage"]["memory_limit_basis_points"] = json!(3234);
    let mut last = docker_snapshot("dev.example", "worker live", 3072);
    last["containers"][0]["id"] = json!("c".repeat(64));
    json!({
        "kind": "w11term-docker-usage-recording", "schema_version": 1,
        "endpoint": first["endpoint"], "scope": first["scope"], "sort": "cpu",
        "started_at": first["sampled_at"], "duration_seconds": 10, "interval_seconds": 5,
        "samples": [
            {"offset_seconds": 0, "status": "captured", "sampled_at": first["sampled_at"], "containers": first["containers"]},
            {"offset_seconds": 5, "status": "captured", "sampled_at": "2026-11-01T10:22:39+02:00", "containers": middle["containers"]},
            {"offset_seconds": 10, "status": "captured", "sampled_at": "2026-11-01T10:22:43+02:00", "containers": last["containers"]}
        ]
    })
}

#[test]
fn docker_recording_budgets_pin_exact_interior_peaks_and_save_breaches() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut recording = docker_recording_with_middle_peak();
    recording["samples"][0]["containers"][0]["usage"]["memory_limit_basis_points"] = json!(2000);
    fs::write(dir.join("incident.json"), recording.to_string()).unwrap();

    let mut args = [
        "incident.json",
        "--filter",
        "BEFORE live AAAAA",
        "--max-cpu-percent",
        "175.25",
        "--max-memory-bytes",
        "5120",
        "--max-memory-limit-percent",
        "32.34",
    ];
    let output = run(dir, CHECK_DOCKER_RECORDING, &args);
    assert!(output.status.success(), "{output:?}");
    let passed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(passed["kind"], "w11term-docker-usage-recording-check");
    assert_eq!(passed["schema_version"], 1);
    assert_eq!(passed["recording"], "incident.json");
    assert_eq!(passed["endpoint"], recording["endpoint"]);
    assert_eq!(passed["scope"], recording["scope"]);
    assert_eq!(passed["outcome"], "passed");
    assert_eq!(passed["selected_containers"], 1);
    for (index, (unit, maximum)) in [
        ("hundredths-of-a-percent", 17525),
        ("bytes", 5120),
        ("hundredths-of-a-percent", 3234),
    ]
    .into_iter()
    .enumerate()
    {
        let check = &passed["checks"][index];
        let result = &check["containers"][0];
        assert_eq!(check["maximum"], maximum);
        assert_eq!(check["outcome"], "passed");
        assert_eq!(check["unit"], unit);
        assert_eq!(result["id"], "a".repeat(64));
        assert_eq!(result["name"], "worker live");
        assert_eq!(result["present_samples"], 2);
        assert_eq!(result["measured_samples"], 2);
        assert_eq!(
            result["peak"],
            json!({"value": maximum, "offset_seconds": 5, "sampled_at": "2026-11-01T10:22:39+02:00"})
        );
    }

    args[4] = "175.24";
    let mut args = args.to_vec();
    args.extend(["--output-file", "verdict.json"]);
    let output = run(dir, CHECK_DOCKER_RECORDING, &args);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    let verdict = fs::read(dir.join("verdict.json")).unwrap();
    let report: Value = serde_json::from_slice(&verdict).unwrap();
    assert_eq!(report["outcome"], "exceeded");
    assert_eq!(report["checks"][0]["maximum"], 17524);
    assert_eq!(report["checks"][0]["containers"][0]["outcome"], "exceeded");
    assert_eq!(report["checks"][1]["outcome"], "passed");
    assert_eq!(
        run(dir, CHECK_DOCKER_RECORDING, &args).status.code(),
        Some(1)
    );
    assert_eq!(fs::read(dir.join("verdict.json")).unwrap(), verdict);
}

#[test]
fn docker_recording_budgets_distinguish_gaps_and_missing_readings_from_absence() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let path = dir.join("incident.json");
    let mut partial = docker_recording_with_middle_peak();
    partial["samples"][1]["containers"][1]["usage"]["cpu_basis_points"] = Value::Null;
    let check = |maximum, filter| {
        let output = run(
            dir,
            CHECK_DOCKER_RECORDING,
            &[
                "incident.json",
                "--max-cpu-percent",
                maximum,
                "--max-memory-bytes",
                "9000",
                "--filter",
                filter,
            ],
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.code(), report)
    };

    fs::write(&path, partial.to_string()).unwrap();
    let (code, report) = check("175.25", "");
    assert_eq!(code, Some(1));
    assert_eq!(report["outcome"], "inconclusive");
    assert_eq!(report["selected_containers"], 3);
    assert_eq!(report["checks"][0]["outcome"], "inconclusive");
    assert_eq!(report["checks"][1]["outcome"], "passed");
    let rows = report["checks"][0]["containers"].as_array().unwrap();
    let stable = rows.iter().find(|row| row["id"] == "b".repeat(64)).unwrap();
    let replacement = rows.iter().find(|row| row["id"] == "c".repeat(64)).unwrap();
    assert_eq!(stable["present_samples"], 3);
    assert_eq!(stable["measured_samples"], 2);
    assert_eq!(stable["outcome"], "inconclusive");
    assert_eq!(replacement["present_samples"], 1);
    assert_eq!(replacement["measured_samples"], 1);
    assert_eq!(replacement["outcome"], "passed");
    let (code, empty) = check("175.25", "no-matching-container");
    assert_eq!(code, Some(1));
    assert_eq!(empty["selected_containers"], 0);
    assert_eq!(empty["checks"][1]["outcome"], "inconclusive");

    partial["samples"][2] =
        json!({"offset_seconds": 10, "status": "gap", "reason": "capture-failed"});
    fs::write(&path, partial.to_string()).unwrap();
    let (code, gap) = check("175.25", "worker");
    assert_eq!(code, Some(1));
    assert_eq!(gap["scheduled_samples"], 3);
    assert_eq!(gap["captured_samples"], 2);
    assert_eq!(
        gap["gaps"],
        json!([{"offset_seconds": 10, "reason": "capture-failed"}])
    );
    assert_eq!(gap["checks"][0]["containers"][0]["measured_samples"], 2);
    assert_eq!(gap["checks"][0]["containers"][0]["outcome"], "inconclusive");
    let (code, breach) = check("175.24", "worker");
    assert_eq!(code, Some(2));
    assert_eq!(breach["outcome"], "exceeded");
    assert_eq!(
        breach["checks"][0]["containers"][0]["peak"]["offset_seconds"],
        5
    );
    assert_eq!(breach["checks"][1]["outcome"], "inconclusive");
}

#[test]
fn docker_recording_budgets_reject_bad_options_before_creating_a_file() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    fs::write(
        dir.join("incident.json"),
        docker_recording_with_middle_peak().to_string(),
    )
    .unwrap();
    let help = run(dir, CHECK_DOCKER_RECORDING, &["--help"]);
    assert!(help.status.success(), "{help:?}");
    assert!(String::from_utf8_lossy(&help.stdout).contains("--max-cpu-percent"));
    for invalid in [
        vec![],
        vec!["--max-cpu-increase-pp", "1"],
        vec!["--max-cpu-percent", "175.255"],
        vec!["--max-memory-bytes", "18446744073709551616"],
        vec!["--max-memory-limit-percent", "-1"],
        vec!["--max-cpu-percent", "1", "--max-cpu-percent", "2"],
    ] {
        let mut args = vec!["incident.json", "--output-file", "invalid.json"];
        args.extend(invalid);
        let output = run(dir, CHECK_DOCKER_RECORDING, &args);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(!dir.join("invalid.json").exists());
    }
}

const COMPARE_DOCKER_RECORDINGS: &str = "compare-docker-usage-recordings";
const CHECK_DOCKER_RECORDINGS: &str = "check-docker-usage-recordings";

#[test]
fn docker_recording_regression_check_uses_inclusive_limits_and_archive_selection() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut before = docker_recording_with_middle_peak();
    before["samples"][0]["containers"][0]["name"] = json!("gateway");
    before["samples"][1]["containers"][0]["name"] = json!("gateway");
    before["samples"][0]["containers"][0]["usage"]["memory_limit_basis_points"] = json!(2000);
    let mut after = before.clone();
    for slot in [0, 1] {
        after["samples"][slot]["containers"][0]["id"] = json!("d".repeat(64));
    }
    after["samples"][1]["containers"][0]["usage"]["cpu_basis_points"] = json!(20025);
    after["samples"][1]["containers"][0]["usage"]["memory_used_bytes"] = json!(7000);
    after["samples"][1]["containers"][0]["usage"]["memory_limit_basis_points"] = json!(3334);
    fs::create_dir(dir.join("originals")).unwrap();
    fs::write(dir.join("originals/before.json"), before.to_string()).unwrap();
    fs::write(dir.join("originals/after.json"), after.to_string()).unwrap();

    let pair = [
        "originals/before.json",
        "originals/after.json",
        "--filter",
        "gateway",
        "--match-replacements-by-name",
    ];
    let mut budgets = [
        "--max-cpu-increase-pp",
        "25.00",
        "--max-memory-increase-bytes",
        "1880",
        "--max-memory-limit-increase-pp",
        "1",
    ];
    let direct = run(
        dir,
        CHECK_DOCKER_RECORDINGS,
        &[pair.as_slice(), &budgets].concat(),
    );
    assert!(direct.status.success(), "{direct:?}");
    let report: Value = serde_json::from_slice(&direct.stdout).unwrap();
    assert_eq!(
        report["kind"],
        "w11term-docker-usage-recording-regression-check"
    );
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["outcome"], "passed");
    assert_eq!(report["comparison"]["counts"]["matched_by_name"], 1);
    assert_eq!(
        report["checks"][0]["containers"][0]["before_id"],
        "a".repeat(64)
    );
    assert_eq!(
        report["checks"][0]["containers"][0]["after_id"],
        "d".repeat(64)
    );
    for (index, expected) in [2500, 1880, 100].into_iter().enumerate() {
        assert_eq!(report["checks"][index]["maximum"], expected);
        assert_eq!(
            report["checks"][index]["containers"][0]["observed_increase"],
            expected
        );
        assert_eq!(report["checks"][index]["outcome"], "passed");
    }
    let saved = run(
        dir,
        COMPARE_DOCKER_RECORDINGS,
        &[
            pair.as_slice(),
            &["--archive", "--output-file", "portable.json"],
        ]
        .concat(),
    );
    assert!(saved.status.success(), "{saved:?}");
    fs::rename(dir.join("originals"), dir.join("moved")).unwrap();
    let reopened = run(
        dir,
        CHECK_DOCKER_RECORDINGS,
        &[&["portable.json"], budgets.as_slice()].concat(),
    );
    assert!(reopened.status.success(), "{reopened:?}");
    assert_eq!(reopened.stdout, direct.stdout);

    let strict = run(
        dir,
        CHECK_DOCKER_RECORDINGS,
        &[&["portable.json", "--match-by-id"], budgets.as_slice()].concat(),
    );
    assert_eq!(strict.status.code(), Some(1));
    let strict: Value = serde_json::from_slice(&strict.stdout).unwrap();
    assert_eq!(
        strict["checks"][0]["containers"][0]["reason"],
        "unpaired-container"
    );
    assert_eq!(
        strict["checks"][0]["containers"][1]["reason"],
        "unpaired-container"
    );

    budgets[1] = "24.99";
    let breach = run(
        dir,
        CHECK_DOCKER_RECORDINGS,
        &[
            &["portable.json", "--output-file", "verdict.json"],
            budgets.as_slice(),
        ]
        .concat(),
    );
    assert_eq!(breach.status.code(), Some(2), "{breach:?}");
    let verdict: Value =
        serde_json::from_slice(&fs::read(dir.join("verdict.json")).unwrap()).unwrap();
    assert_eq!(verdict["outcome"], "exceeded");
    assert_eq!(verdict["checks"][0]["containers"][0]["outcome"], "exceeded");
    assert_eq!(verdict["checks"][1]["outcome"], "passed");
}

#[test]
fn docker_recording_regression_check_distinguishes_baseline_and_candidate_gaps() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = docker_recording_with_middle_peak();
    let mut after = before.clone();
    after["samples"][1]["containers"][0]["usage"]["cpu_basis_points"] = json!(20025);
    let gap = json!({"offset_seconds": 10, "status": "gap", "reason": "capture-failed"});
    let check = |before: &Value, after: &Value, limit| {
        fs::write(dir.join("before.json"), before.to_string()).unwrap();
        fs::write(dir.join("after.json"), after.to_string()).unwrap();
        let output = run(
            dir,
            CHECK_DOCKER_RECORDINGS,
            &[
                "before.json",
                "after.json",
                "--filter",
                "aaaaa",
                "--max-cpu-increase-pp",
                limit,
            ],
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.code(), report)
    };

    let mut partial_after = after.clone();
    partial_after["samples"][2] = gap.clone();
    let (code, exceeded) = check(&before, &partial_after, "24.99");
    assert_eq!(code, Some(2));
    assert_eq!(
        exceeded["checks"][0]["containers"][0]["observed_increase"],
        2500
    );
    assert_eq!(
        exceeded["comparison"]["containers"][0]["metrics"][0]["comparable"],
        false
    );
    let (code, inconclusive) = check(&before, &partial_after, "25");
    assert_eq!(code, Some(1));
    assert_eq!(
        inconclusive["checks"][0]["containers"][0]["reason"],
        "incomplete-after"
    );

    let mut partial_before = before.clone();
    partial_before["samples"][2] = gap;
    let (code, inconclusive) = check(&partial_before, &after, "24.99");
    assert_eq!(code, Some(1));
    assert_eq!(
        inconclusive["checks"][0]["containers"][0]["reason"],
        "incomplete-before"
    );
    assert_eq!(
        inconclusive["checks"][0]["containers"][0]["observed_increase"],
        2500
    );

    let mut missing_before = before.clone();
    missing_before["samples"][0]["containers"][0]["usage"]["cpu_basis_points"] = Value::Null;
    let (code, inconclusive) = check(&missing_before, &after, "24.99");
    assert_eq!(code, Some(1));
    assert_eq!(
        inconclusive["checks"][0]["containers"][0]["reason"],
        "incomplete-before"
    );

    let mut missing_after = after.clone();
    missing_after["samples"][0]["containers"][0]["usage"]["cpu_basis_points"] = Value::Null;
    let (code, exceeded) = check(&before, &missing_after, "24.99");
    assert_eq!(code, Some(2));
    assert_eq!(
        exceeded["checks"][0]["containers"][0]["outcome"],
        "exceeded"
    );
    missing_after["samples"][1]["containers"][0]["usage"]["cpu_basis_points"] = Value::Null;
    let (code, unavailable) = check(&before, &missing_after, "24.99");
    assert_eq!(code, Some(1));
    assert_eq!(
        unavailable["checks"][0]["containers"][0]["reason"],
        "missing-peak"
    );
}

#[test]
fn docker_recording_regression_check_does_not_pass_or_fail_incompatible_captures() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = docker_recording_with_middle_peak();
    let mut after = before.clone();
    after["samples"][1]["containers"][0]["usage"]["cpu_basis_points"] = json!(20025);
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    let check = |after: &Value, query| {
        fs::write(dir.join("after.json"), after.to_string()).unwrap();
        let output = run(
            dir,
            CHECK_DOCKER_RECORDINGS,
            &[
                "before.json",
                "after.json",
                "--filter",
                query,
                "--max-cpu-increase-pp",
                "0",
            ],
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["outcome"], "inconclusive");
        report
    };

    let empty = check(&after, "does-not-exist");
    assert_eq!(empty["checks"][0]["containers"], json!([]));
    after["scope"]["filter"] = json!("worker");
    let scope = check(&after, "aaaaa");
    assert_eq!(
        scope["checks"][0]["containers"][0]["reason"],
        "different-capture-scopes"
    );
    assert_eq!(
        scope["checks"][0]["containers"][0]["observed_increase"],
        2500
    );
    after["scope"] = before["scope"].clone();
    after["duration_seconds"] = json!(5);
    after["samples"].as_array_mut().unwrap().truncate(2);
    let schedule = check(&after, "aaaaa");
    assert_eq!(
        schedule["checks"][0]["containers"][0]["reason"],
        "different-sampling-schedules"
    );
}

#[test]
fn docker_recording_archive_restores_the_comparison_after_the_originals_move() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut before = docker_recording_with_middle_peak();
    before["samples"][0]["containers"][0]["name"] = json!("gateway");
    before["samples"][1]["containers"][0]["name"] = json!("gateway");
    let mut after = before.clone();
    for index in 0..2 {
        after["samples"][index]["containers"][0]["id"] = json!("d".repeat(64));
    }
    after["samples"][1]["containers"][0]["usage"]["memory_used_bytes"] = json!(7000);
    fs::create_dir(dir.join("originals")).unwrap();
    fs::write(dir.join("originals/before.json"), before.to_string()).unwrap();
    fs::write(dir.join("originals/after.json"), after.to_string()).unwrap();
    let pair = [
        "originals/before.json",
        "originals/after.json",
        "--sort",
        "memory",
        "--filter",
        "gateway",
        "--match-replacements-by-name",
    ];
    let direct = run(dir, COMPARE_DOCKER_RECORDINGS, &pair);
    assert!(direct.status.success(), "{direct:?}");
    let args = [
        pair.as_slice(),
        &["--archive", "--output-file", "portable.json"],
    ]
    .concat();
    let saved = run(dir, COMPARE_DOCKER_RECORDINGS, &args);
    assert!(saved.status.success(), "{saved:?}");
    let archive_path = dir.join("portable.json");
    let archive: Value = serde_json::from_slice(&fs::read(&archive_path).unwrap()).unwrap();
    assert_eq!(
        archive["kind"],
        "w11term-docker-usage-recording-comparison-archive"
    );
    assert_eq!(archive["before"]["name"], "before.json");
    assert_eq!(archive["after"]["name"], "after.json");
    assert_eq!(archive["before"]["report"], before);
    assert_eq!(archive["after"]["report"], after);
    assert_eq!(
        w11term::ssh::health::saved::artifact_kind(&archive_path),
        Some(w11term::diagnostic_history::Kind::DockerUsageRecordingArchive)
    );
    fs::rename(dir.join("originals"), dir.join("moved")).unwrap();
    let reopened = run(dir, COMPARE_DOCKER_RECORDINGS, &["portable.json"]);
    assert!(reopened.status.success(), "{reopened:?}");
    assert_eq!(reopened.stdout, direct.stdout);

    let overrides = run(
        dir,
        COMPARE_DOCKER_RECORDINGS,
        &[
            "portable.json",
            "--sort",
            "cpu",
            "--filter",
            "",
            "--match-by-id",
        ],
    );
    assert!(overrides.status.success(), "{overrides:?}");
    let report: Value = serde_json::from_slice(&overrides.stdout).unwrap();
    assert_eq!(report["sort"], "cpu");
    assert_eq!(report["filter"], "");
    assert_eq!(report["match_replacements_by_name"], false);
    assert_eq!(report["counts"]["matched_by_name"], 0);
    assert_eq!(report["counts"]["before_only"], 1);
    assert_eq!(report["counts"]["after_only"], 1);
}

#[test]
fn extracts_full_docker_recordings_from_checked_and_legacy_archives() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let originals = dir.join("originals");
    fs::create_dir(&originals).unwrap();
    let before = docker_recording_with_middle_peak();
    let mut after = before.clone();
    after["sort"] = json!("memory_used");
    after["started_at"] = json!("2026-12-03T07:00:00.987-08:00");
    after["samples"][0]["sampled_at"] = after["started_at"].clone();
    after["samples"][0]["containers"][0]["id"] = json!("d".repeat(64));
    after["samples"][0]["containers"][1]["usage"]["cpu_basis_points"] = json!(9001);
    after["samples"][1] = json!({
        "offset_seconds": 5, "status": "gap", "reason": "capture-failed"
    });
    after["samples"][2]["sampled_at"] = json!("2026-12-03T07:00:14.654321-08:00");
    after["samples"][2]["containers"][0]["id"] = json!("e".repeat(64));
    after["samples"][2]["containers"][0]["name"] = json!("worker candidate");
    let [before_path, after_path] = ["before.json", "after.json"].map(|name| originals.join(name));
    fs::write(&before_path, before.to_string()).unwrap();
    fs::write(&after_path, after.to_string()).unwrap();
    let before_recording = Recording::open(&before_path).unwrap();
    let after_recording = Recording::open(&after_path).unwrap();
    let view = || RecordingComparisonOptions {
        filter: "stable",
        sort: DockerSort::Cpu,
        match_replacements_by_name: true,
    };
    let paths = [before_path.as_path(), after_path.as_path()];
    let checked = before_recording
        .checked_comparison_archive(
            &after_recording,
            paths,
            view(),
            &[Budget {
                metric: DockerSort::Cpu,
                maximum: 4000,
            }],
        )
        .unwrap();
    assert_eq!(checked.gate().unwrap().outcome, Outcome::Exceeded);
    let checked_path = dir.join("checked.json");
    checked
        .write(fs::File::create(&checked_path).unwrap())
        .unwrap();
    let legacy_path = dir.join("legacy.json");
    before_recording
        .write_comparison_archive(
            &after_recording,
            paths,
            view(),
            fs::File::create(&legacy_path).unwrap(),
        )
        .unwrap();
    let checked_bytes = fs::read(&checked_path).unwrap();
    let legacy_bytes = fs::read(&legacy_path).unwrap();
    fs::rename(originals, dir.join("moved")).unwrap();
    assert!(!before_path.exists() && !after_path.exists());

    let extract = |args: &[&str]| run(dir, "extract-docker-usage-recording", args);
    let output = extract(&["checked.json", "--side", "before"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        before
    );

    let output = extract(&[
        "checked.json",
        "--side",
        "after",
        "--output-file",
        "restored.json",
    ]);
    assert!(output.status.success(), "{output:?}");
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    let receipt_path = Path::new(receipt["result"]["path"].as_str().unwrap());
    assert!(receipt_path.is_absolute());
    assert!(receipt_path.ends_with("restored.json"));
    let restored_path = dir.join("restored.json");
    let restored = fs::read(&restored_path).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&restored).unwrap(), after);

    let output = extract(&["legacy.json", "--side", "after"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        after
    );

    for destination in ["restored.json", "checked.json"] {
        let output = extract(&[
            "checked.json",
            "--side",
            "before",
            "--output-file",
            destination,
        ]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
    }
    assert_eq!(fs::read(restored_path).unwrap(), restored);

    let mut tampered: Value = serde_json::from_slice(&checked_bytes).unwrap();
    tampered["gate"]["outcome"] = json!("passed");
    fs::write(dir.join("tampered.json"), tampered.to_string()).unwrap();
    let output = extract(&[
        "tampered.json",
        "--side",
        "after",
        "--output-file",
        "rejected.json",
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Stored Docker gate outcome"),
        "{output:?}"
    );
    assert!(!dir.join("rejected.json").exists());

    for invalid in [&[][..], &["--side", "middle"][..]] {
        let args = [&["checked.json", "--output-file", "invalid.json"], invalid].concat();
        let output = extract(&args);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(!dir.join("invalid.json").exists());
    }
    assert_eq!(fs::read(checked_path).unwrap(), checked_bytes);
    assert_eq!(fs::read(legacy_path).unwrap(), legacy_bytes);
}

#[test]
fn docker_recording_archive_rejects_bad_embedded_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let recording = docker_recording_with_middle_peak();
    let intact = json!({
        "kind": "w11term-docker-usage-recording-comparison-archive", "schema_version": 1,
        "view": {"query": "", "sort": "cpu", "match_replacements_by_name": false},
        "before": {"name": "before.json", "report": recording},
        "after": {"name": "after.json", "report": recording},
    });
    let mut bad_source = intact.clone();
    bad_source["before"]["name"] = json!("../before.json");
    let mut bad_schedule = intact.clone();
    bad_schedule["after"]["report"]["samples"][1]["offset_seconds"] = json!(0);
    let mut bad_host = intact.clone();
    bad_host["after"]["report"]["endpoint"]["host"] = json!("different.example");
    let mut bad_version = intact;
    bad_version["schema_version"] = json!(2);
    for (bad, expected) in [
        (bad_source, "Invalid source name"),
        (bad_schedule, "Invalid Docker usage recording sample offset"),
        (bad_host, "same SSH endpoint"),
        (
            bad_version,
            "Unsupported Docker recording comparison archive version",
        ),
    ] {
        fs::write(dir.join("bad.json"), bad.to_string()).unwrap();
        let output = run(
            dir,
            COMPARE_DOCKER_RECORDINGS,
            &["bad.json", "--output-file", "result.json"],
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{output:?}"
        );
        assert!(!dir.join("result.json").exists());
    }
}

#[test]
fn docker_recording_comparison_ranks_peaks_across_both_recordings() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = docker_recording_with_middle_peak();
    let mut after = before.clone();
    for slot in [0, 1] {
        after["samples"][slot]["containers"][0]["name"] = json!("worker promoted");
    }
    after["samples"][1]["containers"][0]["usage"]["cpu_basis_points"] = json!(20025);
    after["samples"][1]["containers"][0]["usage"]["memory_used_bytes"] = json!(7000);
    after["samples"][2]["containers"][1]["usage"]["memory_used_bytes"] = json!(8192);
    after["samples"][2]["containers"][0]["id"] = json!("d".repeat(64));
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();

    let output = run(
        dir,
        COMPARE_DOCKER_RECORDINGS,
        &["before.json", "after.json", "--sort", "memory"],
    );
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["kind"], "w11term-docker-usage-recording-comparison");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["endpoint"], before["endpoint"]);
    assert_eq!(report["before"]["recording"], "before.json");
    assert_eq!(report["after"]["recording"], "after.json");
    assert_eq!(report["scope_matches"], true);
    assert_eq!(report["schedule_matches"], true);
    assert_eq!(
        report["counts"],
        json!({"matched_by_id": 2, "matched_by_name": 0, "before_only": 1, "after_only": 1})
    );
    assert_eq!(report["containers"][0]["after"]["id"], "b".repeat(64));
    let changed = &report["containers"][1];
    assert_eq!(changed["matched_by"], "id");
    assert_eq!(changed["before"]["name"], "worker live");
    assert_eq!(changed["after"]["name"], "worker promoted");
    assert_eq!(changed["metrics"][0]["before"]["measured_samples"], 2);
    assert_eq!(
        changed["metrics"][0]["after"]["peak"],
        json!({"value": 20025, "offset_seconds": 5, "sampled_at": "2026-11-01T10:22:39+02:00"})
    );
    assert_eq!(
        changed["metrics"][0]["observed_change"],
        json!({"direction": "increase", "magnitude": 2500})
    );
    assert_eq!(changed["metrics"][0]["comparable"], true);
    assert_eq!(
        changed["metrics"][2]["observed_change"],
        json!({"direction": "unchanged", "magnitude": 0})
    );
    assert_eq!(changed["metrics"][2]["comparable"], false);
    assert_eq!(
        report["containers"][2]["metrics"][0]["observed_change"],
        Value::Null
    );
    assert_eq!(
        report["containers"][3]["metrics"][0]["observed_change"],
        Value::Null
    );

    let args = [
        "before.json",
        "after.json",
        "--filter",
        "BEFORE PROmoted aaaaa",
        "--output-file",
        "comparison.json",
    ];
    let export = run(dir, COMPARE_DOCKER_RECORDINGS, &args);
    assert!(export.status.success(), "{export:?}");
    let receipt: Value = serde_json::from_slice(&export.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    let bytes = fs::read(dir.join("comparison.json")).unwrap();
    let filtered: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(filtered["containers"], json!([changed]));
    assert_eq!(
        run(dir, COMPARE_DOCKER_RECORDINGS, &args).status.code(),
        Some(1)
    );
    assert_eq!(fs::read(dir.join("comparison.json")).unwrap(), bytes);
}

#[test]
fn docker_recording_comparison_pairs_only_unambiguous_named_replacements() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut before = docker_recording_with_middle_peak();
    before["samples"][0]["containers"][0]["name"] = json!("api");
    before["samples"][1]["containers"][0]["name"] = json!("api temporary");
    let restored = before["samples"][0]["containers"][0].clone();
    before["samples"][2]["containers"]
        .as_array_mut()
        .unwrap()
        .push(restored);
    before["samples"][0]["containers"][1]["name"] = json!("cache");
    before["samples"][2]["containers"][0]["name"] = json!("cache");
    let mut after = before.clone();
    for slot in [0, 1] {
        after["samples"][slot]["containers"][0]["id"] = json!("d".repeat(64));
    }
    after["samples"][2]["containers"][2]["id"] = json!("d".repeat(64));
    after["samples"][0]["containers"][1]["name"] = json!("stable");
    after["samples"][2]["containers"][0]["id"] = json!("e".repeat(64));
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();

    let output = run(
        dir,
        COMPARE_DOCKER_RECORDINGS,
        &["before.json", "after.json", "--match-replacements-by-name"],
    );
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["match_replacements_by_name"], true);
    assert_eq!(
        report["counts"],
        json!({"matched_by_id": 1, "matched_by_name": 1, "before_only": 1, "after_only": 1})
    );
    let rows = report["containers"].as_array().unwrap();
    let replacement = rows.iter().find(|row| row["matched_by"] == "name").unwrap();
    assert_eq!(replacement["before"]["id"], "a".repeat(64));
    assert_eq!(replacement["after"]["id"], "d".repeat(64));
    assert_eq!(replacement["metrics"][0]["comparable"], true);
    let old_cache = rows
        .iter()
        .find(|row| row["before"]["id"] == "c".repeat(64))
        .unwrap();
    let new_cache = rows
        .iter()
        .find(|row| row["after"]["id"] == "e".repeat(64))
        .unwrap();
    assert_eq!(old_cache["matched_by"], "before-only");
    assert_eq!(new_cache["matched_by"], "after-only");
    assert_eq!(old_cache["metrics"][1]["observed_change"], Value::Null);
}

#[test]
fn docker_recording_comparison_keeps_observed_changes_when_evidence_is_partial() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut before = docker_recording_with_middle_peak();
    before["samples"][1]["containers"][0]["usage"]["memory_used_bytes"] = json!(u64::MAX);
    let mut after = before.clone();
    after["scope"]["filter"] = json!("worker");
    after["duration_seconds"] = json!(5);
    after["samples"].as_array_mut().unwrap().truncate(2);
    after["samples"][0]["containers"][0]["usage"]["memory_used_bytes"] = json!(0);
    after["samples"][1] = json!({"offset_seconds": 5, "status": "gap", "reason": "capture-failed"});
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();

    let output = run(
        dir,
        COMPARE_DOCKER_RECORDINGS,
        &["before.json", "after.json", "--filter", "aaaaa"],
    );
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["scope_matches"], false);
    assert_eq!(report["schedule_matches"], false);
    assert_eq!(report["after"]["captured_samples"], 1);
    assert_eq!(report["after"]["scheduled_samples"], 2);
    assert_eq!(
        report["after"]["gaps"],
        json!([{"offset_seconds": 5, "reason": "capture-failed"}])
    );
    assert_eq!(
        report["containers"][0]["metrics"][1]["observed_change"],
        json!({"direction": "decrease", "magnitude": u64::MAX})
    );
    assert_eq!(report["containers"][0]["metrics"][1]["comparable"], false);

    after["endpoint"]["host"] = json!("other.example");
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let mismatch = run(
        dir,
        COMPARE_DOCKER_RECORDINGS,
        &[
            "before.json",
            "after.json",
            "--output-file",
            "mismatch.json",
        ],
    );
    assert_eq!(mismatch.status.code(), Some(1), "{mismatch:?}");
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("same SSH endpoint"));
    assert!(!dir.join("mismatch.json").exists());
}

#[test]
fn docker_usage_check_applies_inclusive_limits_and_saves_an_exact_verdict() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut before = docker_snapshot("dev.example", "worker old", 2048);
    let mut after = docker_snapshot("dev.example", "worker new", 4096);
    before["containers"][0]["usage"]["memory_limit_basis_points"] = json!(2000);
    after["containers"][0]["usage"]["memory_limit_basis_points"] = json!(3234);
    after["containers"][0]["usage"]["cpu_basis_points"] = json!(17525);
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();

    let mut args = [
        "before.json",
        "after.json",
        "--filter",
        "OLD aaaaa",
        "--max-cpu-increase-pp",
        "125.25",
        "--max-memory-increase-bytes",
        "2048",
        "--max-memory-limit-increase-pp",
        "12.34",
    ];
    let result = run(dir, "check-docker-usage", &args);
    assert!(result.status.success(), "{result:?}");
    let passed: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(passed["kind"], "w11term-docker-usage-check");
    assert_eq!(passed["outcome"], "passed");
    assert_eq!(passed["selected_containers"], 1);
    assert_eq!(passed["checks"][0]["largest_increase"]["increase"], 12525);
    assert_eq!(passed["checks"][1]["largest_increase"]["increase"], 2048);
    assert_eq!(passed["checks"][2]["largest_increase"]["increase"], 1234);

    args[5] = "125.24";
    let mut args = args.to_vec();
    args.extend(["--output-file", "docker-verdict.json"]);
    let result = run(dir, "check-docker-usage", &args);
    assert_eq!(result.status.code(), Some(2), "{result:?}");
    let report: Value =
        serde_json::from_slice(&fs::read(dir.join("docker-verdict.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "exceeded");
    assert_eq!(report["checks"][0]["maximum"], 12524);
    assert_eq!(
        report["checks"][0]["over_limit_container_ids"],
        json!(["a".repeat(64)])
    );
    assert_eq!(report["checks"][1]["outcome"], "passed");
    assert_eq!(report["checks"][0]["largest_increase"]["before"], 5000);
    assert_eq!(report["checks"][0]["largest_increase"]["after"], 17525);
}

#[test]
fn docker_usage_check_reports_incomplete_coverage_and_uncomparable_captures() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = docker_snapshot("dev.example", "worker", 2048);
    let mut after = docker_snapshot("dev.example", "worker", 4096);
    after["containers"][1]["id"] = json!("c".repeat(64));
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let run_check = |limit| {
        let output = run(
            dir,
            "check-docker-usage",
            &[
                "before.json",
                "after.json",
                "--max-memory-increase-bytes",
                limit,
            ],
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.code(), report)
    };

    let (code, incomplete) = run_check("2048");
    assert_eq!(code, Some(1));
    assert_eq!(incomplete["outcome"], "inconclusive");
    assert_eq!(incomplete["selected_containers"], 3);
    assert_eq!(incomplete["checks"][0]["measured_containers"], 1);
    assert_eq!(
        incomplete["checks"][0]["missing_container_ids"],
        json!(["b".repeat(64), "c".repeat(64)])
    );
    assert_eq!(run_check("2047").0, Some(2));

    after["scope"]["compose_project"] = json!("another-project");
    after["stale"] = json!(true);
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let (code, mismatched) = run_check("0");
    assert_eq!(code, Some(1));
    assert_eq!(
        mismatched["reasons"],
        json!(["stale-snapshot", "different-capture-scopes"])
    );
    assert_eq!(mismatched["checks"][0]["outcome"], "inconclusive");

    for flags in [
        &[][..],
        &["--max-cpu-increase-pp", "1.001"][..],
        &["--max-cpu-increase-pp", "184467440737095516.16"][..],
        &["--max-cpu-increase-pp", "1", "--max-cpu-increase-pp", "1"][..],
    ] {
        let mut args = vec!["before.json", "after.json"];
        args.extend_from_slice(flags);
        let result = run(dir, "check-docker-usage", &args);
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(result.stdout.is_empty());
        assert!(!result.stderr.is_empty());
    }
}

#[test]
fn archived_docker_usage_check_inherits_the_filter_and_checks_unchanged_rows() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    for (path, memory) in [("before.json", 1024), ("after.json", 2048)] {
        fs::write(
            dir.join(path),
            docker_snapshot("dev.example", "worker", memory).to_string(),
        )
        .unwrap();
    }
    let saved = run(
        dir,
        "compare-docker-usage",
        &[
            "before.json",
            "after.json",
            "--archive",
            "--changes-only",
            "--filter",
            "stable",
            "--output-file",
            "portable.json",
        ],
    );
    assert!(saved.status.success(), "{saved:?}");
    for path in ["before.json", "after.json"] {
        fs::rename(dir.join(path), dir.join(format!("{path}.moved"))).unwrap();
    }
    let passed = run(
        dir,
        "check-docker-usage",
        &["portable.json", "--max-memory-increase-bytes", "0"],
    );
    assert!(passed.status.success(), "{passed:?}");
    let report: Value = serde_json::from_slice(&passed.stdout).unwrap();
    assert_eq!(report["filter"], "stable");
    assert_eq!(
        report["checks"][0]["largest_increase"]["container_id"],
        json!("b".repeat(64))
    );
    assert_eq!(report["checks"][0]["largest_increase"]["increase"], 0);

    let missing = run(
        dir,
        "check-docker-usage",
        &["portable.json", "--max-memory-limit-increase-pp", "0"],
    );
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    let report: Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(report["checks"][0]["largest_increase"], Value::Null);

    let expanded = run(
        dir,
        "check-docker-usage",
        &[
            "portable.json",
            "--max-memory-increase-bytes",
            "0",
            "--filter",
            "",
        ],
    );
    assert_eq!(expanded.status.code(), Some(2), "{expanded:?}");
    let empty = run(
        dir,
        "check-docker-usage",
        &[
            "portable.json",
            "--max-memory-increase-bytes",
            "0",
            "--filter",
            "unknown",
        ],
    );
    assert_eq!(empty.status.code(), Some(1), "{empty:?}");
    let report: Value = serde_json::from_slice(&empty.stdout).unwrap();
    assert_eq!(report["reasons"], json!(["no-selected-containers"]));
}

#[test]
fn docker_comparison_writes_the_same_selection_to_stdout_and_to_a_new_file() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    fs::write(
        dir.join("before.json"),
        docker_snapshot("dev.example", "worker old", 2048).to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("after.json"),
        docker_snapshot("dev.example", "worker new", 1024).to_string(),
    )
    .unwrap();
    let args = [
        "before.json",
        "after.json",
        "--sort",
        "memory",
        "--filter",
        "OLD aaaaa",
        "--changes-only",
    ];
    let report = run(dir, "compare-docker-usage", &args);
    assert!(report.status.success(), "{report:?}");
    let markdown = std::str::from_utf8(&report.stdout).unwrap();
    for text in [
        "ops@dev.example:2222",
        "Largest memory change",
        "OLD aaaaa",
        "1 of 2 · Changes only",
        "worker old → worker new",
        "| Memory used | 2048 B | 1024 B | −1024 B |",
        "| Memory limit usage | Unavailable | Unavailable | Unavailable |",
    ] {
        assert!(markdown.contains(text), "{text}\n{markdown}");
    }
    assert!(!markdown.contains("stable"));
    let mut save_args = args.to_vec();
    save_args.extend(["--output-file", "report.md"]);
    let saved = run(dir, "compare-docker-usage", &save_args);
    assert!(saved.status.success(), "{saved:?}");
    let receipt: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(
        Path::new(receipt["result"]["path"].as_str().unwrap()),
        dir.join("report.md")
    );
    let repeated = run(dir, "compare-docker-usage", &save_args);
    assert_eq!(repeated.status.code(), Some(1), "{repeated:?}");
    assert_eq!(fs::read(dir.join("report.md")).unwrap(), report.stdout);
}

#[test]
fn docker_comparison_rejects_mismatched_endpoints_before_creating_a_report() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    for (file, host) in [
        ("before.json", "one.example"),
        ("after.json", "two.example"),
    ] {
        fs::write(
            dir.join(file),
            docker_snapshot(host, "worker", 2048).to_string(),
        )
        .unwrap();
    }
    let result = run(
        dir,
        "compare-docker-usage",
        &["before.json", "after.json", "--output-file", "report.md"],
    );
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("must have the same SSH endpoint"));
    assert!(!dir.join("report.md").exists());
}

#[test]
fn docker_comparison_archive_restores_the_saved_view_after_the_source_files_move() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    fs::write(
        dir.join("before.json"),
        docker_snapshot("dev.example", "worker old", 2048).to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("after.json"),
        docker_snapshot("dev.example", "worker new", 1024).to_string(),
    )
    .unwrap();
    let selection = [
        "before.json",
        "after.json",
        "--sort",
        "memory",
        "--filter",
        "OLD aaaaa",
        "--changes-only",
    ];
    let original = run(dir, "compare-docker-usage", &selection);
    assert!(original.status.success(), "{original:?}");
    let mut save = selection.to_vec();
    save.extend(["--archive", "--output-file", "portable.json"]);
    let saved = run(dir, "compare-docker-usage", &save);
    assert!(saved.status.success(), "{saved:?}");

    for filename in ["before.json", "after.json"] {
        fs::rename(dir.join(filename), dir.join(format!("{filename}.moved"))).unwrap();
    }
    let archived = run(dir, "compare-docker-usage", &["portable.json"]);
    assert!(archived.status.success(), "{archived:?}");
    assert_eq!(archived.stdout, original.stdout);
    let all = run(
        dir,
        "compare-docker-usage",
        &[
            "portable.json",
            "--filter",
            "",
            "--all",
            "--sort",
            "memory-limit",
        ],
    );
    assert!(all.status.success(), "{all:?}");
    let markdown = std::str::from_utf8(&all.stdout).unwrap();
    assert!(markdown.contains("Largest memory limit change"));
    assert!(markdown.contains("2 of 2 · All containers"));
    assert!(markdown.contains("stable"));

    let repacked = run(
        dir,
        "compare-docker-usage",
        &["portable.json", "--archive", "--output-file", "copy.json"],
    );
    assert!(repacked.status.success(), "{repacked:?}");
    assert_eq!(
        fs::read(dir.join("copy.json")).unwrap(),
        fs::read(dir.join("portable.json")).unwrap()
    );
}

fn group_report(hosts: &[Value]) -> Value {
    json!({
        "kind": "w11term-ssh-group-health",
        "schema_version": 1,
        "group": "Cluster <ops>",
        "started_at": "2026-11-01T01:00:10.000-08:00",
        "completed_at": "2026-11-01T01:00:12.000-08:00",
        "sort": "roster",
        "hosts": hosts,
    })
}

fn group_host(endpoint: &str, name: &str, used_bytes: u64, load: f64) -> Value {
    json!({
        "pane_id": 7,
        "name": name,
        "profile": null,
        "endpoint": endpoint,
        "status": "sampled",
        "reading": {
            "sampled_at": "2026-11-01T01:00:11.000-08:00",
            "cpu_percent": 20,
            "memory_used_bytes": used_bytes,
            "memory_total_bytes": 8192,
            "load_one_minute": load,
        },
        "error": null,
    })
}

fn gate_host(endpoint: &str, cpu: Option<u8>, used_mib: u64, load: f64) -> Value {
    let mut host = group_host(endpoint, endpoint, used_mib * 1024 * 1024, load);
    host["reading"]["cpu_percent"] = json!(cpu);
    host["reading"]["memory_total_bytes"] = json!(16 * 1024 * 1024);
    host
}

fn check_group(directory: &Path, flags: &[&str]) -> Output {
    let mut args = vec!["before.json", "after.json"];
    args.extend_from_slice(flags);
    run(directory, "check-ssh-group-health", &args)
}

#[test]
fn saved_rollout_setup_uses_exact_limits_and_requires_the_same_report_scope() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = group_report(&[gate_host("ops@WEB.example:22", Some(20), 3, 0.1)]);
    let current_host = gate_host("ops@web.example:22", Some(20), 3, 0.25);
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(
        dir.join("after.json"),
        group_report(std::slice::from_ref(&current_host)).to_string(),
    )
    .unwrap();
    let saved = run(
        dir,
        SAVE_ROLLOUT_SETUP,
        &[
            "--baseline",
            "before.json",
            "--max-load-increase",
            "0.100",
            "--output-file",
            "setup.json",
        ],
    );
    assert!(saved.status.success(), "{saved:?}");
    let result = run(
        dir,
        "check-ssh-group-health",
        &["--setup", "setup.json", "after.json"],
    );
    assert_eq!(result.status.code(), Some(2), "{result:?}");
    let verdict: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(verdict["outcome"], "exceeded");
    assert_eq!(verdict["limits"]["load_increase_thousandths"], 100);
    let old = check_group(dir, &["--max-load-increase", "0.100"]);
    assert_eq!(result.stdout, old.stdout);

    for (args, message) in [
        (
            &["--setup", "before.json", "after.json"][..],
            "requires a saved rollout setup",
        ),
        (
            &["before.json", "after.json", "--setup", "setup.json"][..],
            "cannot be combined with a separate baseline",
        ),
        (
            &[
                "--setup",
                "setup.json",
                "after.json",
                "--max-load-increase",
                "5",
            ][..],
            "cannot be combined with --policy or inline Health limits",
        ),
    ] {
        let rejected = run(dir, "check-ssh-group-health", args);
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert!(rejected.stdout.is_empty(), "{rejected:?}");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains(message),
            "{rejected:?}"
        );
    }

    fs::write(
        dir.join("more.json"),
        group_report(&[
            current_host,
            gate_host("ops@other.example:22", Some(20), 3, 0.25),
        ])
        .to_string(),
    )
    .unwrap();
    let mismatch = run(
        dir,
        "check-ssh-group-health",
        &["more.json", "--setup", "setup.json"],
    );
    assert_eq!(mismatch.status.code(), Some(1), "{mismatch:?}");
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("must have the same SSH addresses"));
}

#[test]
fn cli_saves_and_inspects_portable_setups_with_validated_scope_and_exact_limits() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut unread = gate_host("ops@east.example:22", None, 0, 0.0);
    unread["status"] = json!("error");
    unread["reading"] = Value::Null;
    unread["error"] = json!("Connection unavailable");
    let west = "ops@west.example:22";
    let baseline = group_report(&[gate_host(west, Some(20), 3, 0.15), unread.clone()]);
    fs::write(
        dir.join("before.json"),
        serde_json::to_vec_pretty(&baseline).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.join("after.json"),
        group_report(&[gate_host(west, Some(20), 3, 0.7), unread]).to_string(),
    )
    .unwrap();
    let limits = json!({
        "cpu_increase_hundredths_pp": 250,
        "memory_used_increase_bytes": u64::MAX,
        "load_increase_thousandths": 125,
    });
    let policy = json!({
        "kind": "w11term-ssh-group-health-policy",
        "schema_version": 1,
        "limits": limits,
    });
    fs::write(dir.join("policy input.json"), policy.to_string()).unwrap();
    let args = [
        "--baseline",
        "before.json",
        "--policy",
        "policy input.json",
        "--output-file",
        "saved setup.json",
    ];
    let save = run(dir, SAVE_ROLLOUT_SETUP, &args);
    assert!(save.status.success(), "{save:?}");
    let reply: Value = serde_json::from_slice(&save.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    assert!(Path::new(reply["result"]["path"].as_str().unwrap()).ends_with("saved setup.json"));
    let setup_file = dir.join("saved setup.json");
    use w11term::diagnostic_history::Kind;
    assert_eq!(
        w11term::ssh::health::saved::artifact_kind(&setup_file),
        Some(Kind::GroupHealthRolloutSetup)
    );
    assert!(!Kind::GroupHealthRolloutSetup.supports_comparison());
    let original = fs::read(&setup_file).unwrap();
    let overwrite = run(dir, SAVE_ROLLOUT_SETUP, &args);
    assert_eq!(overwrite.status.code(), Some(1), "{overwrite:?}");
    assert_eq!(fs::read(&setup_file).unwrap(), original);
    fs::rename(dir.join("before.json"), dir.join("moved-report.json")).unwrap();
    fs::rename(dir.join("policy input.json"), dir.join("moved-policy.json")).unwrap();

    let inspect = run(dir, INSPECT_ROLLOUT_SETUP, &["saved setup.json"]);
    assert!(inspect.status.success(), "{inspect:?}");
    let reply: Value = serde_json::from_slice(&inspect.stdout).unwrap();
    let summary = &reply["result"];
    assert_eq!(summary["baseline"]["group"], baseline["group"]);
    assert_eq!(
        summary["baseline"]["completed_at"],
        baseline["completed_at"]
    );
    assert_eq!(summary["policy"]["name"], "policy input.json");
    assert_eq!(summary["policy"]["limits"], limits);
    assert_eq!(summary["sampled_hosts"], 1);
    assert_eq!(summary["hosts"][0]["endpoint"], west);
    assert_eq!(summary["hosts"][1]["sampled"], false);
    assert_eq!(summary["roster_sha256"].as_str().unwrap().len(), 64);
    let check = run(
        dir,
        "check-ssh-group-health",
        &["--setup", "saved setup.json", "after.json"],
    );
    assert_eq!(check.status.code(), Some(2), "{check:?}");
    let verdict: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(summary["baseline_sha256"], verdict["baseline_sha256"]);

    let mut bad: Value = serde_json::from_slice(&original).unwrap();
    bad["baseline"]["hosts"][1]["endpoint"] = json!("ops@WEST.example:22");
    fs::write(dir.join("duplicate.json"), bad.to_string()).unwrap();
    let rejected = run(dir, INSPECT_ROLLOUT_SETUP, &["duplicate.json"]);
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("same SSH address more than once"));
    fs::write(
        dir.join("duplicate-report.json"),
        bad["baseline"].to_string(),
    )
    .unwrap();
    let rejected = run(
        dir,
        SAVE_ROLLOUT_SETUP,
        &[
            "--baseline",
            "duplicate-report.json",
            "--max-load-increase",
            "0.125",
            "--output-file",
            "rejected.json",
        ],
    );
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    assert!(!dir.join("rejected.json").exists());
}

#[test]
fn saved_group_health_checks_compare_endpoint_outcomes_and_provenance() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let host = |name: &str, cpu| gate_host(&format!("ops@{name}.example:22"), Some(cpu), 3, 0.2);
    let baseline = group_report(&[
        host("regression", 20),
        host("recovery", 20),
        host("missing", 20),
        host("available", 20),
        host("stable", 20),
    ]);
    let before = group_report(&[
        host("REGRESSION", 25),
        host("recovery", 40),
        host("missing", 25),
        host("stable", 20),
        host("departed", 25),
    ]);
    let after = group_report(&[
        host("regression", 45),
        host("recovery", 25),
        host("available", 40),
        host("arrived", 25),
        host("stable", 25),
    ]);
    for (path, report) in [
        ("baseline.json", &baseline),
        ("first.json", &before),
        ("second.json", &after),
    ] {
        fs::write(dir.join(path), report.to_string()).unwrap();
    }
    fs::write(
        dir.join("baseline-pretty.json"),
        serde_json::to_string_pretty(&baseline).unwrap(),
    )
    .unwrap();
    let make_check = |baseline: &str, current: &str, limit: &str, output_file: &str| {
        let output = run(
            dir,
            "check-ssh-group-health",
            &[
                baseline,
                current,
                "--max-cpu-increase-pp",
                limit,
                "--output-file",
                output_file,
            ],
        );
        assert!(matches!(output.status.code(), Some(0..=2)), "{output:?}");
        serde_json::from_slice::<Value>(&fs::read(dir.join(output_file)).unwrap()).unwrap()
    };
    let first = make_check("baseline.json", "first.json", "10", "first-check.json");
    let second = make_check(
        "baseline-pretty.json",
        "second.json",
        "10",
        "second-check.json",
    );
    assert_eq!(first["baseline_sha256"], second["baseline_sha256"]);
    assert_eq!(first["baseline_sha256"].as_str().unwrap().len(), 64);

    let compare = |after: &str, flags: &[&str]| {
        let mut args = vec!["first-check.json", after];
        args.extend_from_slice(flags);
        let output = run(dir, "compare-ssh-group-health-checks", &args);
        assert!(output.status.success(), "{output:?}");
        output.stdout
    };
    let result: Value = serde_json::from_slice(&compare("second-check.json", &[])).unwrap();
    assert_eq!(result["baseline_match"], "matching_digest");
    assert_eq!(result["limits_match"], true);
    let class = |name: &str| {
        result["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["endpoint"] == format!("ops@{name}.example:22"))
            .unwrap()["change"]
            .as_str()
            .unwrap()
    };
    for (host, status) in [
        ("regression", "regressed"),
        ("recovery", "recovered"),
        ("missing", "became_inconclusive"),
        ("available", "now_conclusive"),
        ("arrived", "added"),
        ("departed", "removed"),
        ("stable", "unchanged"),
    ] {
        assert_eq!(class(host), status);
    }
    let changes: Value =
        serde_json::from_slice(&compare("second-check.json", &["--changes-only"])).unwrap();
    assert_eq!(changes["hosts"].as_array().unwrap().len(), 6);
    let markdown = compare(
        "second-check.json",
        &["--changes-only", "--format", "markdown"],
    );
    let markdown = String::from_utf8(markdown).unwrap();
    assert!(markdown.contains("Regressed · Before Passed · After Exceeded"));
    assert!(!markdown.contains("ops@stable.example"));

    let mut legacy = second.clone();
    legacy.as_object_mut().unwrap().remove("baseline_sha256");
    fs::write(dir.join("legacy.json"), legacy.to_string()).unwrap();
    let legacy: Value = serde_json::from_slice(&compare("legacy.json", &[])).unwrap();
    assert_eq!(legacy["baseline_match"], "matching_metadata");
    assert_eq!(legacy["hosts"][0]["change"], "regressed");

    let mut replacement = baseline;
    replacement["hosts"][0]["reading"]["cpu_percent"] = json!(29);
    fs::write(dir.join("changed-baseline.json"), replacement.to_string()).unwrap();
    make_check(
        "changed-baseline.json",
        "second.json",
        "10",
        "changed-baseline-check.json",
    );
    make_check(
        "baseline.json",
        "second.json",
        "20",
        "changed-limits-check.json",
    );
    for (file, baseline_match, limits_match) in [
        ("changed-baseline-check.json", "different", true),
        ("changed-limits-check.json", "matching_digest", false),
    ] {
        let changed: Value = serde_json::from_slice(&compare(file, &[])).unwrap();
        assert_eq!(changed["baseline_match"], baseline_match);
        assert_eq!(changed["limits_match"], limits_match);
        assert_eq!(changed["hosts"][0]["change"], "incomparable");
        assert!(
            changed["hosts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["change"] == "added")
        );
    }
}

#[test]
fn saved_group_health_policy_reuses_the_inline_limits_without_overwriting() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let flags = [
        "--max-cpu-increase-pp",
        "8.50",
        "--max-ram-increase-mib",
        "2",
        "--max-load-increase",
        "0.125",
    ];
    let mut save_args = flags.to_vec();
    save_args.extend(["--output-file", "policy.json"]);
    let saved = run(dir, "save-ssh-group-health-policy", &save_args);
    assert!(saved.status.success(), "{saved:?}");
    let policy_path = dir.join("policy.json");
    let original = fs::read(&policy_path).unwrap();
    let limits = json!({
        "cpu_increase_hundredths_pp": 850,
        "memory_used_increase_bytes": 2 * 1024 * 1024,
        "load_increase_thousandths": 125,
    });
    assert_eq!(
        serde_json::from_slice::<Value>(&original).unwrap(),
        json!({
            "kind": "w11term-ssh-group-health-policy",
            "schema_version": 1,
            "limits": limits,
        })
    );
    let duplicate = run(dir, "save-ssh-group-health-policy", &save_args);
    assert_eq!(duplicate.status.code(), Some(1), "{duplicate:?}");
    assert_eq!(fs::read(&policy_path).unwrap(), original);

    let before = group_report(&[gate_host("ops@web:22", Some(20), 3, 0.1)]);
    let after = group_report(&[gate_host("ops@web:22", Some(29), 5, 0.2)]);
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let inline = check_group(dir, &flags);
    let from_policy = check_group(dir, &["--policy", "policy.json"]);
    assert_eq!(inline.status.code(), Some(2), "{inline:?}");
    assert_eq!(from_policy.status.code(), Some(2), "{from_policy:?}");
    let report = serde_json::from_slice::<Value>(&from_policy.stdout).unwrap();
    assert_eq!(
        report,
        serde_json::from_slice::<Value>(&inline.stdout).unwrap()
    );
    assert_eq!(report["limits"], limits);
}

#[test]
fn group_health_checks_reject_ambiguous_and_invalid_policies_before_reading_reports() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    for flags in [
        ["--policy", "policy.json", "--max-cpu-increase-pp", "10"],
        ["--max-cpu-increase-pp", "10", "--policy", "policy.json"],
    ] {
        let rejected = check_group(dir, &flags);
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("cannot be combined"));
    }
    let rejected = check_group(dir, &["--policy", "policy.json", "--policy", "policy.json"]);
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("specify --policy only once"));

    for (version, limits, diagnostic) in [
        (
            2,
            json!({ "load_increase_thousandths": 100 }),
            "Expected a version 1",
        ),
        (1, json!({}), "at least one"),
        (
            1,
            json!({ "cpu_increase_hundredths_pp": 10_001 }),
            "0 to 100",
        ),
    ] {
        let policy = json!({
            "kind": "w11term-ssh-group-health-policy",
            "schema_version": version,
            "limits": limits,
        });
        fs::write(dir.join("policy.json"), policy.to_string()).unwrap();
        let rejected = check_group(dir, &["--policy", "policy.json"]);
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains(diagnostic),
            "{rejected:?}"
        );
    }
    let live = run(
        dir,
        "check-live-ssh-group-health",
        &[
            "--pid",
            "4294967295",
            "--window",
            "1",
            "--tab",
            "7",
            "--baseline",
            "missing.json",
            "--policy",
            "policy.json",
        ],
    );
    assert_eq!(live.status.code(), Some(1), "{live:?}");
    assert!(String::from_utf8_lossy(&live.stderr).contains("Loading the SSH group Health policy"));
}

#[test]
fn live_group_health_preflights_baseline_and_destination_before_a_control_request() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let args = [
        "--pid",
        "4294967295",
        "--window",
        "1",
        "--tab",
        "7",
        "--baseline",
        "baseline.json",
        "--max-load-increase",
        "0.100",
    ];
    let missing = run(dir, "check-live-ssh-group-health", &args);
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(
        String::from_utf8_lossy(&missing.stderr)
            .contains("Loading the baseline group Health report")
    );
    let baseline = group_report(&[gate_host("ops@web:22", Some(20), 3, 0.1)]).to_string();
    fs::write(dir.join("baseline.json"), &baseline).unwrap();
    let mut overwrite = args.to_vec();
    overwrite.extend(["--output-file", "baseline.json"]);
    let rejected = run(dir, "check-live-ssh-group-health", &overwrite);
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("destination already exists"));
    assert_eq!(
        fs::read_to_string(dir.join("baseline.json")).unwrap(),
        baseline
    );
}

#[test]
fn group_health_watch_rejects_bad_bounds_and_existing_report_directories() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let baseline = group_report(&[gate_host("ops@web:22", Some(20), 3, 0.1)]);
    fs::write(dir.join("baseline.json"), baseline.to_string()).unwrap();
    fs::create_dir(dir.join("reports")).unwrap();
    fs::write(dir.join("reports/sample-01.json"), "keep this report").unwrap();
    let base = [
        "--pid",
        "4294967295",
        "--window",
        "1",
        "--tab",
        "7",
        "--baseline",
        "baseline.json",
        "--max-load-increase",
        "0.100",
    ];
    for (flags, message) in [
        (&[][..], "--samples is required"),
        (&["--samples", "1"][..], "Sample count must be from 2 to 60"),
        (
            &["--samples", "61"][..],
            "Sample count must be from 2 to 60",
        ),
        (
            &["--samples", "2", "--interval", "0"][..],
            "Interval must be from 1 to 60",
        ),
        (
            &["--samples", "2", "--output-directory", "reports"][..],
            "report directory already exists",
        ),
    ] {
        let args = [base.as_slice(), flags].concat();
        let rejected = run(dir, "watch-live-ssh-group-health", &args);
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert!(rejected.stdout.is_empty(), "{rejected:?}");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains(message),
            "{rejected:?}"
        );
    }
    assert_eq!(
        fs::read_to_string(dir.join("reports/sample-01.json")).unwrap(),
        "keep this report"
    );
}

#[test]
fn group_health_watch_reserves_its_evidence_path_before_collecting() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let baseline = group_report(&[gate_host("ops@web:22", Some(20), 3, 0.1)]);
    fs::write(dir.join("baseline.json"), baseline.to_string()).unwrap();
    fs::write(dir.join("existing.json"), "keep this archive").unwrap();
    let base = [
        "--pid",
        "4294967295",
        "--window",
        "1",
        "--tab",
        "7",
        "--baseline",
        "baseline.json",
        "--max-load-increase",
        "0.100",
        "--samples",
        "2",
    ];
    for (flags, message) in [
        (
            &["--evidence-file", "existing.json"][..],
            "evidence destination already exists",
        ),
        (
            &["--comparison-file", "comparison.json"][..],
            "--comparison-file requires --repeat-watch",
        ),
        (
            &["--repeat-policy", "policy.json"][..],
            "--repeat-policy requires --repeat-watch",
        ),
        (&["--side", "before"][..], "--side requires --repeat-watch"),
        (
            &[
                "--output-directory",
                "report dir",
                "--evidence-file",
                "report dir/SAMPLE-01.JSON",
            ][..],
            "collide with a per-round report",
        ),
    ] {
        let args = [base.as_slice(), flags].concat();
        let output = run(dir, "watch-live-ssh-group-health", &args);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{output:?}"
        );
    }
    assert!(!dir.join("report dir").exists());
    assert_eq!(
        fs::read_to_string(dir.join("existing.json")).unwrap(),
        "keep this archive"
    );
}

#[test]
fn cli_summarizes_watch_evidence_and_extracts_exact_round_numbers() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let host = |endpoint: &str, used: u64| {
        let mut host = group_host(endpoint, endpoint, used, 0.2);
        host["reading"]["memory_total_bytes"] = json!(u64::MAX);
        host
    };
    let before = GroupReport::from_document(group_report(&[
        host("ops@rise:22", 0),
        host("ops@fall:22", u64::MAX),
    ]))
    .unwrap();
    let after = GroupReport::from_document(group_report(&[
        host("ops@rise:22", u64::MAX),
        host("ops@fall:22", 0),
    ]))
    .unwrap();
    let passing = GroupComparison::new(&before, &before).unwrap();
    let exceeding = GroupComparison::new(&before, &after).unwrap();
    let file = fs::File::create(dir.join("watch evidence.json")).unwrap();
    evidence::write(
        evidence::Plan {
            group: "Fleet",
            policy: "Local policy",
            baseline: &before,
            limits: GroupLimits {
                memory_used_increase_bytes: Some(1),
                ..GroupLimits::default()
            },
            schedule: Schedule::new(4, 5).unwrap(),
            timeout_seconds: 30,
            captured_at: Local::now().fixed_offset(),
        },
        evidence::Status::Finished,
        None,
        &[(&passing, Outcome::Passed), (&exceeding, Outcome::Exceeded)],
        file,
    )
    .unwrap();

    let summary = run(
        dir,
        "summarize-ssh-group-health-watch",
        &["watch evidence.json"],
    );
    assert!(summary.status.success(), "{summary:?}");
    let summary: Value = serde_json::from_slice(&summary.stdout).unwrap();
    let result = &summary["result"];
    assert_eq!(result["baseline_embedded"], true);
    assert_eq!(result["watch"]["policy"], "Local policy");
    assert_eq!(result["watch"]["status"], "finished");
    assert_eq!(result["watch"]["outcome"], "exceeded");
    assert_eq!(result["watch"]["samples_requested"], 4);
    assert_eq!(result["samples_completed"], 2);
    assert_eq!(result["rounds"][0]["passed_hosts"], 2);
    assert_eq!(result["rounds"][1]["exceeded_hosts"], 1);
    assert_eq!(
        result["rounds"][1]["completed_at"],
        "2026-11-01T01:00:12.000-08:00"
    );
    let host_history = |host: &str| {
        run(
            dir,
            "ssh-group-health-watch-host-history",
            &["watch evidence.json", "--host", host],
        )
    };
    let history = host_history("ops@FALL:22");
    assert!(history.status.success(), "{history:?}");
    assert!(String::from_utf8_lossy(&history.stdout).contains("-18446744073709551615"));
    let history: Value = serde_json::from_slice(&history.stdout).unwrap();
    assert_eq!(history["endpoint"], "ops@fall:22");
    assert_eq!(history["policy"], "Local policy");
    assert_eq!(history["samples_requested"], 4);
    assert_eq!(history["samples_completed"], 2);
    assert_eq!(history["rounds"][0]["host"]["memory_used_delta_bytes"], 0);
    assert_eq!(history["rounds"][1]["host"]["outcome"], "passed");
    let compared = run(
        dir,
        "compare-ssh-group-health-watches",
        &[
            "watch evidence.json",
            "watch evidence.json",
            "--host",
            "ops@FALL:22",
        ],
    );
    assert!(compared.status.success(), "{compared:?}");
    assert_eq!(
        String::from_utf8_lossy(&compared.stdout)
            .matches("\"memory_used_delta_bytes\":-18446744073709551615")
            .count(),
        2
    );

    let extract = |flags: &[&str]| {
        let mut args = vec!["watch evidence.json"];
        args.extend_from_slice(flags);
        run(dir, "extract-ssh-group-health-watch-round", &args)
    };
    let stdout = extract(&["--round", "2"]);
    assert!(stdout.status.success(), "{stdout:?}");
    assert!(String::from_utf8_lossy(&stdout.stdout).contains("-18446744073709551615"));
    let saved = extract(&["--output-file", "round.json", "--round", "2"]);
    assert!(saved.status.success(), "{saved:?}");
    assert_eq!(fs::read(dir.join("round.json")).unwrap(), stdout.stdout);
    let duplicate = extract(&["--round", "1", "--output-file", "round.json"]);
    assert_eq!(duplicate.status.code(), Some(1), "{duplicate:?}");
    assert_eq!(fs::read(dir.join("round.json")).unwrap(), stdout.stdout);
    let missing = extract(&["--round", "3", "--output-file", "absent.json"]);
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(String::from_utf8_lossy(&missing.stderr).contains("has 2 completed rounds"));
    assert!(!dir.join("absent.json").exists());

    let archived = fs::read_to_string(dir.join("watch evidence.json")).unwrap();
    let changed = archived.replacen(
        "\"memory_used_increase_bytes\": 1",
        "\"memory_used_increase_bytes\": 2",
        1,
    );
    fs::write(dir.join("watch evidence.json"), changed).unwrap();
    let invalid = extract(&["--round", "1", "--output-file", "invalid.json"]);
    assert_eq!(invalid.status.code(), Some(1), "{invalid:?}");
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("different baseline evidence or limits")
    );
    assert!(!dir.join("invalid.json").exists());
}

#[test]
fn watch_host_history_keeps_absent_rounds_and_reads_an_archive_side() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let present = gate_host("ops@web:22", Some(20), 1, 0.2);
    let extra = gate_host("ops@[::1]:2200", None, 2, 0.4);
    let baseline =
        GroupReport::from_document(group_report(std::slice::from_ref(&present))).unwrap();
    let polled = GroupReport::from_document(group_report(&[present, extra])).unwrap();
    let discovered = GroupComparison::new(&baseline, &polled).unwrap();
    let steady = GroupComparison::new(&baseline, &baseline).unwrap();
    let limits = GroupLimits {
        load_increase_thousandths: Some(100),
        ..GroupLimits::default()
    };
    let rounds = [
        (&discovered, Outcome::Inconclusive),
        (&steady, Outcome::Passed),
    ];
    let write_watch = |file, rounds: &[(&GroupComparison, Outcome)]| {
        evidence::write(
            evidence::Plan {
                group: "Fleet",
                policy: "Local policy",
                baseline: &baseline,
                limits,
                schedule: Schedule::new(2, 5).unwrap(),
                timeout_seconds: 30,
                captured_at: Local::now().fixed_offset(),
            },
            evidence::Status::Finished,
            None,
            rounds,
            fs::File::create(dir.join(file)).unwrap(),
        )
        .unwrap();
    };
    write_watch("before.json", &[(&steady, Outcome::Passed); 2]);
    write_watch("watch.json", &rounds);
    let packaged = run(
        dir,
        "compare-ssh-group-health-watches",
        &[
            "before.json",
            "watch.json",
            "--format",
            "archive",
            "--output-file",
            "comparison.json",
        ],
    );
    assert!(packaged.status.success(), "{packaged:?}");
    fs::remove_file(dir.join("before.json")).unwrap();
    fs::remove_file(dir.join("watch.json")).unwrap();
    let history = run(
        dir,
        "ssh-group-health-watch-host-history",
        &[
            "comparison.json",
            "--side",
            "after",
            "--host",
            "ops@[0:0:0:0:0:0:0:1]:2200",
            "--output-file",
            "history.json",
        ],
    );
    assert!(history.status.success(), "{history:?}");
    let value: Value =
        serde_json::from_slice(&fs::read(dir.join("history.json")).unwrap()).unwrap();
    assert_eq!(value["endpoint"], "ops@[::1]:2200");
    assert_eq!(value["rounds"][0]["host"]["status"], "only_in_current");
    assert_eq!(value["rounds"][0]["host"]["outcome"], "inconclusive");
    assert_eq!(value["rounds"][1]["round"], 2);
    assert_eq!(value["rounds"][1]["host"], Value::Null);
    let paired = run(
        dir,
        "compare-ssh-group-health-watches",
        &["comparison.json", "--host", "ops@[0:0:0:0:0:0:0:1]:2200"],
    );
    assert!(paired.status.success(), "{paired:?}");
    let paired: Value = serde_json::from_slice(&paired.stdout).unwrap();
    assert_eq!(paired["endpoint"], "ops@[::1]:2200");
    assert_eq!(paired["before"]["rounds"][0]["host"], Value::Null);
    assert_eq!(paired["before"]["rounds"][1]["host"], Value::Null);
    assert_eq!(paired["after"]["rounds"], value["rounds"]);

    let unknown = run(
        dir,
        "ssh-group-health-watch-host-history",
        &[
            "comparison.json",
            "--side",
            "before",
            "--host",
            "ops@[::1]:22",
        ],
    );
    assert_eq!(unknown.status.code(), Some(1), "{unknown:?}");
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("No recorded rounds contain"));
}

#[test]
fn extracts_portable_setup_from_an_embedded_or_verified_legacy_watch_baseline() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let baseline = GroupReport::from_document(group_report(&[group_host(
        "ops@east:22",
        "East",
        1234,
        0.17000000000000004,
    )]))
    .unwrap();
    let policy = GroupLimits {
        load_increase_thousandths: Some(125),
        ..GroupLimits::default()
    };
    let mut archive = Vec::new();
    evidence::write(
        evidence::Plan {
            group: "Fleet",
            policy: "Night rollout",
            baseline: &baseline,
            limits: policy,
            schedule: Schedule::new(2, 5).unwrap(),
            timeout_seconds: 30,
            captured_at: Local::now().fixed_offset(),
        },
        evidence::Status::Canceled,
        None,
        &[],
        &mut archive,
    )
    .unwrap();
    fs::write(dir.join("watch.json"), &archive).unwrap();
    let verb = "extract-ssh-group-health-watch-setup";
    let extracted = run(dir, verb, &["watch.json", "--output-file", "restored.json"]);
    assert!(extracted.status.success(), "{extracted:?}");
    let setup = fs::read(dir.join("restored.json")).unwrap();
    let setup_doc: Value = serde_json::from_slice(&setup).unwrap();
    assert_eq!(setup_doc["kind"], "w11term-ssh-group-health-rollout-setup");
    assert_eq!(
        setup_doc["baseline"],
        serde_json::to_value(&baseline).unwrap()
    );
    assert_eq!(setup_doc["policy"]["name"], "Night rollout");
    assert_eq!(
        setup_doc["policy"]["limits"],
        serde_json::to_value(policy).unwrap()
    );
    assert!(
        run(
            dir,
            "inspect-ssh-group-health-rollout-setup",
            &["restored.json"]
        )
        .status
        .success()
    );
    assert_eq!(
        run(dir, verb, &["watch.json", "--output-file", "restored.json"])
            .status
            .code(),
        Some(1)
    );
    assert_eq!(fs::read(dir.join("restored.json")).unwrap(), setup);

    let mut legacy: Value = serde_json::from_slice(&archive).unwrap();
    legacy["schema_version"] = json!(1);
    legacy.as_object_mut().unwrap().remove("baseline_report");
    fs::write(
        dir.join("legacy.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    let summary = run(dir, "summarize-ssh-group-health-watch", &["legacy.json"]);
    let result: Value = serde_json::from_slice(&summary.stdout).unwrap();
    assert_eq!(result["result"]["baseline_embedded"], false);
    let missing = run(dir, verb, &["legacy.json"]);
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(String::from_utf8_lossy(&missing.stderr).contains("original report with --baseline"));

    let mut altered = serde_json::to_value(&baseline).unwrap();
    altered["hosts"][0]["reading"]["memory_used_bytes"] = json!(1235);
    fs::write(
        dir.join("wrong.json"),
        serde_json::to_vec(&altered).unwrap(),
    )
    .unwrap();
    let wrong = run(dir, verb, &["legacy.json", "--baseline", "wrong.json"]);
    assert_eq!(wrong.status.code(), Some(1), "{wrong:?}");
    assert!(
        String::from_utf8_lossy(&wrong.stderr)
            .contains("does not match the watch baseline SHA-256")
    );
    baseline
        .write(fs::File::create(dir.join("original.json")).unwrap())
        .unwrap();
    let recovered = run(dir, verb, &["legacy.json", "--baseline", "original.json"]);
    assert!(recovered.status.success(), "{recovered:?}");
    assert_eq!(recovered.stdout, setup);

    let repeat = |flags: &[&str]| {
        let mut args = vec!["--window", "1", "--tab", "2", "--repeat-watch"];
        args.extend_from_slice(flags);
        run(dir, "watch-live-ssh-group-health", &args)
    };
    let foreign_file = repeat(&["legacy.json", "--baseline", "wrong.json"]);
    assert_eq!(foreign_file.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&foreign_file.stderr)
            .contains("does not match the watch baseline SHA-256")
    );
    let legacy_missing = repeat(&["legacy.json"]);
    assert_eq!(legacy_missing.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&legacy_missing.stderr).contains("original report with --baseline")
    );
    let missing_policy = repeat(&["watch.json", "--repeat-policy", "missing-policy.json"]);
    assert_eq!(missing_policy.status.code(), Some(1), "{missing_policy:?}");
    assert!(missing_policy.stdout.is_empty(), "{missing_policy:?}");
    assert!(
        String::from_utf8_lossy(&missing_policy.stderr)
            .contains("Loading the revised Health watch policy")
    );

    for flags in [
        &["--samples", "3"][..],
        &["--interval", "2"][..],
        &["--timeout", "1"][..],
        &["--setup", "restored.json"][..],
        &["--retained-setup"][..],
        &["--max-load-increase", "2.0"][..],
    ] {
        let mut args = vec!["watch.json"];
        args.extend_from_slice(flags);
        let conflict = repeat(&args);
        assert_eq!(conflict.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&conflict.stderr)
                .contains("--repeat-watch uses the archived policy and schedule")
        );
    }

    for args in [
        &["watch.json", "--evidence-file", "watch.json"][..],
        &[
            "legacy.json",
            "--baseline",
            "original.json",
            "--evidence-file",
            "watch.json",
        ][..],
    ] {
        let collision = repeat(args);
        assert_eq!(collision.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&collision.stderr)
                .contains("watch evidence destination already exists"),
            "{collision:?}"
        );
    }
    for (args, message) in [
        (
            &["--comparison-file", "watch.json"][..],
            "watch comparison destination already exists",
        ),
        (
            &["--comparison-file", "missing/comparison.json"][..],
            "Choose an existing directory for the Health watch comparison",
        ),
        (
            &[
                "--output-directory",
                "reports",
                "--comparison-file",
                "REPORTS/SAmple-02.json",
            ][..],
            "collide with a per-round report",
        ),
        (
            &[
                "--output-directory",
                "reports",
                "--comparison-file",
                "REPORTS",
            ][..],
            "replace the per-round report directory",
        ),
        (
            &[
                "--output-directory",
                "reports",
                "--evidence-file",
                "reports/repeat.json",
                "--comparison-file",
                "REPORTS/REPEAT.json",
            ][..],
            "evidence and comparison need separate destinations",
        ),
    ] {
        let flags = [&["watch.json"][..], args].concat();
        let collision = repeat(&flags);
        assert_eq!(collision.status.code(), Some(1), "{collision:?}");
        assert!(collision.stdout.is_empty(), "{collision:?}");
        assert!(
            String::from_utf8_lossy(&collision.stderr).contains(message),
            "{collision:?}"
        );
    }
    assert!(!dir.join("reports").exists());
    assert_eq!(fs::read(dir.join("watch.json")).unwrap(), archive);
}

#[test]
fn compares_watch_breaches_and_counts_unobserved_rounds_separately() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let baseline = GroupReport::from_document(group_report(&[
        gate_host("ops@EDGE:22", Some(20), 3, 0.2),
        gate_host("ops@stable:22", Some(20), 3, 0.2),
    ]))
    .unwrap();
    let sample = |cpu, include_additional| {
        let mut hosts = vec![
            gate_host("ops@edge:22", Some(cpu), 3, 0.2),
            gate_host("ops@stable:22", Some(20), 3, 0.2),
        ];
        if include_additional {
            let mut other = gate_host("other@edge:22", Some(20), 3, 0.2);
            other["name"] = json!("Extra worker");
            hosts.push(other);
        }
        GroupReport::from_document(group_report(&hosts)).unwrap()
    };
    let passing = GroupComparison::new(&baseline, &sample(20, false)).unwrap();
    let inconclusive = GroupComparison::new(&baseline, &sample(20, true)).unwrap();
    let breach = GroupComparison::new(&baseline, &sample(23, false)).unwrap();
    let limits = GroupLimits {
        cpu_increase_hundredths_pp: Some(100),
        ..GroupLimits::default()
    };
    let write = |path, baseline, limits, status, rounds: &[(&GroupComparison, Outcome)]| {
        evidence::write(
            evidence::Plan {
                group: "Fleet <ops>",
                policy: "Local policy",
                baseline,
                limits,
                schedule: Schedule::new(4, 5).unwrap(),
                timeout_seconds: 30,
                captured_at: Local::now().fixed_offset(),
            },
            status,
            None,
            rounds,
            fs::File::create(dir.join(path)).unwrap(),
        )
        .unwrap();
    };
    write(
        "before.json",
        &baseline,
        limits,
        evidence::Status::Canceled,
        &[
            (&passing, Outcome::Passed),
            (&inconclusive, Outcome::Inconclusive),
        ],
    );
    write(
        "after.json",
        &baseline,
        limits,
        evidence::Status::Finished,
        &[(&passing, Outcome::Passed), (&breach, Outcome::Exceeded)],
    );
    let compare = |other, flags: &[&str]| {
        let mut args = vec!["before.json", other];
        args.extend_from_slice(flags);
        run(dir, "compare-ssh-group-health-watches", &args)
    };
    let json = |other| {
        let output = compare(other, &[]);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let result = json("after.json");
    assert_eq!(result["kind"], "w11term-ssh-group-health-watch-comparison");
    assert!(result.get("host_selection").is_none());
    assert_eq!(result["baseline_match"], true);
    assert_eq!(result["limits_match"], true);
    assert_eq!(result["before"]["watch"]["status"], "canceled");
    assert_eq!(result["before"]["samples_completed"], 2);
    assert_eq!(result["after"]["watch"]["outcome"], "exceeded");
    let hosts = result["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 3);
    let find = |endpoint: &str| {
        hosts
            .iter()
            .find(|host| {
                host["endpoint"]
                    .as_str()
                    .unwrap()
                    .eq_ignore_ascii_case(endpoint)
            })
            .unwrap()
    };
    let edge = find("ops@edge:22");
    assert_eq!(edge["before"]["passed"], 2);
    assert_eq!(edge["before"]["first_breach"], Value::Null);
    let first = &edge["after"]["first_breach"];
    assert_eq!(first["round"], 2);
    assert_eq!(first["completed_at"], "2026-11-01T01:00:12.000-08:00");
    assert_eq!(
        first["checks"]["cpu_increase_percentage_points"],
        json!({"maximum": 1.0, "observed": 3.0, "outcome": "exceeded"})
    );
    let additional = find("other@edge:22");
    assert_eq!(additional["before"]["inconclusive"], 1);
    assert_eq!(additional["before"]["absent"], 1);
    assert_eq!(additional["after"]["absent"], 2);
    assert_eq!(additional["after"]["inconclusive"], 0);
    assert_eq!(
        additional["after"]["peaks"]["cpu_increase_percentage_points"],
        json!({"measured_rounds": 0, "peak": null})
    );

    let filtered = compare(
        "after.json",
        &[
            "--host-query",
            " EXTRA :22 ",
            "--host-evidence",
            "after-gap",
        ],
    );
    assert!(filtered.status.success(), "{filtered:?}");
    let filtered: Value = serde_json::from_slice(&filtered.stdout).unwrap();
    assert_eq!(filtered["hosts"], json!([additional]));
    assert_eq!(filtered["repeat_gate"], result["repeat_gate"]);
    assert_eq!(
        filtered["host_selection"],
        json!({
            "query": "EXTRA :22",
            "evidence": "after-gap",
            "sort": "ssh-address",
            "shown_hosts": 1,
            "total_hosts": 3,
            "before_source": "before.json",
            "after_source": "after.json",
            "repeat_gate_scope": "full_comparison",
            "regression_gate_scope": "full_comparison"
        })
    );

    let ordered = [additional, edge, find("ops@stable:22")];
    for sort in ["host-name", "after-gaps"] {
        let sorted = compare("after.json", &["--sort", sort]);
        assert!(sorted.status.success(), "{sorted:?}");
        let sorted: Value = serde_json::from_slice(&sorted.stdout).unwrap();
        assert_eq!(sorted["hosts"], json!(ordered), "{sort}");
        assert_eq!(sorted["host_selection"]["sort"], sort);
        assert_eq!(sorted["repeat_gate"], result["repeat_gate"]);
    }

    let empty = compare("after.json", &["--host-query", "nonexistent host"]);
    assert!(empty.status.success(), "{empty:?}");
    let empty: Value = serde_json::from_slice(&empty.stdout).unwrap();
    assert_eq!(empty["hosts"], json!([]));
    assert_eq!(empty["host_selection"]["total_hosts"], 3);

    for (flags, message) in [
        (
            &[
                "--host-evidence",
                "no-breach",
                "--format",
                "archive",
                "--output-file",
                "filtered.json",
            ][..],
            "--host-query, --host-evidence, and --sort require comparison JSON or Markdown",
        ),
        (
            &["--host-query", "edge", "--host", "ops@edge:22"][..],
            "--host-query, --host-evidence, and --sort require comparison JSON or Markdown",
        ),
        (
            &["--host-evidence", "passed"][..],
            "Unknown host evidence filter 'passed'",
        ),
        (
            &["--sort", "unavailable"][..],
            "Unknown watch host sort 'unavailable'",
        ),
        (
            &[
                "--sort",
                "after-gaps",
                "--format",
                "archive",
                "--output-file",
                "filtered.json",
            ][..],
            "--host-query, --host-evidence, and --sort require comparison JSON or Markdown",
        ),
        (
            &["--host-query", "edge", "--host-query", "stable"][..],
            "specify --host-query only once",
        ),
    ] {
        let failure = compare("after.json", flags);
        assert_eq!(failure.status.code(), Some(1), "{failure:?}");
        assert!(failure.stdout.is_empty(), "{failure:?}");
        assert!(
            String::from_utf8_lossy(&failure.stderr).contains(message),
            "{failure:?}"
        );
    }
    assert!(!dir.join("filtered.json").exists());

    let changed_baseline = sample(19, false);
    write(
        "different-baseline.json",
        &changed_baseline,
        limits,
        evidence::Status::Canceled,
        &[],
    );
    let other = json("different-baseline.json");
    assert_eq!(other["baseline_match"], false);
    assert_eq!(other["limits_match"], true);
    assert_eq!(other["after"]["samples_completed"], 0);
    write(
        "different-limits.json",
        &baseline,
        GroupLimits {
            cpu_increase_hundredths_pp: Some(200),
            ..limits
        },
        evidence::Status::Canceled,
        &[],
    );
    let other = json("different-limits.json");
    assert_eq!(other["baseline_match"], true);
    assert_eq!(other["limits_match"], false);

    let output = compare(
        "after.json",
        &["--format", "markdown", "--output-file", "compare.md"],
    );
    assert!(output.status.success(), "{output:?}");
    let markdown = fs::read_to_string(dir.join("compare.md")).unwrap();
    assert!(markdown.contains("First breach in round 2"));
    assert!(
        markdown.lines().any(|line| {
            line.starts_with("- ` Before · Fleet <ops> · ") && line.ends_with(" `")
        })
    );
    let output = compare("after.json", &["--output-file", "compare.md"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        fs::read_to_string(dir.join("compare.md")).unwrap(),
        markdown
    );

    let report =
        evidence::comparison::Comparison::open(&dir.join("before.json"), &dir.join("after.json"))
            .unwrap();
    let shown = [2, 0];
    let mut shortlist = Vec::new();
    report
        .write_shown_hosts_markdown(
            &mut shortlist,
            evidence::comparison::HostSelection {
                indices: &shown,
                query: "fleet\n## extra",
                evidence: evidence::comparison::HostEvidenceFilter::AfterGap,
                sort: evidence::comparison::HostSort::SshAddress,
            },
        )
        .unwrap();
    let shortlist = String::from_utf8(shortlist).unwrap();
    let headings: Vec<_> = shortlist
        .lines()
        .filter(|line| line.starts_with("## "))
        .collect();
    let expected = shown.map(|index| {
        let title = report.hosts()[index].title();
        format!("## {}", w11term::diagnostic_text::markdown_literal(&title))
    });
    assert_eq!(headings, expected);
    assert!(shortlist.contains("Shown hosts · 2 of 3"));
    assert!(shortlist.contains(r"Host search · fleet\n## extra"));
    assert!(shortlist.contains("Host evidence · Gaps in After"));
    assert!(shortlist.contains("Repeat gate scope · Full comparison"));

    let mut empty = Vec::new();
    report
        .write_shown_hosts_markdown(
            &mut empty,
            evidence::comparison::HostSelection {
                indices: &[],
                query: " ",
                evidence: evidence::comparison::HostEvidenceFilter::NoBreach,
                sort: evidence::comparison::HostSort::SshAddress,
            },
        )
        .unwrap();
    let empty = String::from_utf8(empty).unwrap();
    assert!(empty.contains("Shown hosts · 0 of 3"));
    assert!(empty.contains("No hosts match the selected filters."));

    let invalid = fs::read_to_string(dir.join("after.json"))
        .unwrap()
        .replace("\"baseline_sha256\": \"", "\"baseline_sha256\": \"1");
    fs::write(dir.join("invalid.json"), invalid).unwrap();
    let output = compare("invalid.json", &["--output-file", "invalid-export.json"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("Loading the After Health watch"));
    assert!(!dir.join("invalid-export.json").exists());
}

#[test]
fn compares_watches_under_shared_limits_without_replacing_the_recorded_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let snapshot = |time, cpu, load| {
        let mut value = group_report(&[gate_host("ops@east:22", Some(cpu), 3, load)]);
        value["started_at"] = json!(time);
        value["completed_at"] = json!(time);
        GroupReport::from_document(value).unwrap()
    };
    let baseline = snapshot("2026-11-01T07:58:00Z", 20, 0.20);
    let sample =
        |time, cpu, load| GroupComparison::new(&baseline, &snapshot(time, cpu, load)).unwrap();
    let before = sample("2026-11-01T08:00:00Z", 20, 0.24);
    let after = sample("2026-11-01T08:10:00Z", 26, 0.27);
    let memory = GroupLimits {
        memory_used_increase_bytes: Some(0),
        ..GroupLimits::default()
    };
    let cpu = GroupLimits {
        cpu_increase_hundredths_pp: Some(100),
        ..GroupLimits::default()
    };
    let write = |file, limits, status, rounds: &[(&GroupComparison, Outcome)]| {
        evidence::write(
            evidence::Plan {
                group: "Fleet",
                policy: "Recorded",
                baseline: &baseline,
                limits,
                schedule: Schedule::new(2, 5).unwrap(),
                timeout_seconds: 8,
                captured_at: Local::now().fixed_offset(),
            },
            status,
            None,
            rounds,
            fs::File::create(dir.join(file)).unwrap(),
        )
        .unwrap();
    };
    write(
        "before.json",
        memory,
        evidence::Status::Canceled,
        &[(&before, Outcome::Passed)],
    );
    write(
        "after.json",
        GroupLimits {
            memory_used_increase_bytes: Some(1),
            ..memory
        },
        evidence::Status::Finished,
        &[(&after, Outcome::Passed); 2],
    );
    write(
        "early.json",
        cpu,
        evidence::Status::Finished,
        &[(&after, Outcome::Exceeded)],
    );
    write(
        "canceled.json",
        memory,
        evidence::Status::Canceled,
        &[(&after, Outcome::Passed)],
    );
    GroupLimits {
        load_increase_thousandths: Some(80),
        ..GroupLimits::default()
    }
    .write_policy(fs::File::create(dir.join("shared.json")).unwrap())
    .unwrap();
    let compare = |args: &[&str]| run(dir, "compare-ssh-group-health-watches", args);
    let review = |args: &[&str], code| {
        let output = compare(args);
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };

    let recorded = review(
        &["before.json", "after.json", "--require-passing-repeat"],
        1,
    );
    assert!(recorded.get("shared_policy").is_none());
    assert_eq!(recorded["repeat_gate"]["issues"], json!(["limits_changed"]));
    let shared = review(
        &[
            "before.json",
            "after.json",
            "--policy",
            "shared.json",
            "--require-passing-repeat",
        ],
        0,
    );
    assert_eq!(shared["shared_policy"]["name"], "shared.json");
    assert_eq!(shared["limits_match"], false);
    assert_eq!(shared["before"]["watch"]["status"], "canceled");
    assert_eq!(
        shared["before"]["policy_recheck"]["reason"],
        "missing_rounds"
    );
    assert_eq!(
        shared["after"]["watch"]["limits"]["memory_used_increase_bytes"],
        1
    );
    assert_eq!(shared["after"]["policy_recheck"]["outcome"], "passed");
    assert_eq!(shared["repeat_gate"]["outcome"], "passed");
    assert_eq!(
        shared["hosts"][0]["after"]["peaks"]["load_one_minute_increase"]["peak"]["value"],
        0.07
    );
    let wrong_order = review(
        &[
            "canceled.json",
            "after.json",
            "--policy",
            "shared.json",
            "--require-passing-repeat",
        ],
        1,
    );
    assert_eq!(wrong_order["after"]["policy_recheck"]["outcome"], "passed");
    assert_eq!(
        wrong_order["repeat_gate"]["issues"],
        json!(["after_not_later"])
    );

    let incomplete = review(
        &[
            "before.json",
            "early.json",
            "--policy",
            "shared.json",
            "--require-passing-repeat",
        ],
        1,
    );
    assert_eq!(incomplete["after"]["watch"]["outcome"], "exceeded");
    assert_eq!(
        incomplete["after"]["policy_recheck"]["reason"],
        "missing_rounds"
    );
    assert_eq!(
        incomplete["repeat_gate"]["issues"],
        json!(["after_incomplete"])
    );
    let breach = review(
        &[
            "before.json",
            "canceled.json",
            "--max-load-increase",
            "0.050",
            "--require-passing-repeat",
        ],
        2,
    );
    assert_eq!(breach["after"]["watch"]["status"], "canceled");
    assert_eq!(breach["after"]["policy_recheck"]["first_breach_round"], 1);
    assert_eq!(breach["repeat_gate"]["outcome"], "exceeded");
    assert_eq!(
        breach["hosts"][0]["after"]["first_breach"]["checks"]["load_one_minute_increase"]["observed"],
        0.07
    );

    let bad = compare(&[
        "before.json",
        "after.json",
        "--policy",
        "shared.json",
        "--max-load-increase",
        "0.050",
    ]);
    assert_eq!(bad.status.code(), Some(1), "{bad:?}");
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--policy cannot be combined"));
    let archive = compare(&[
        "before.json",
        "after.json",
        "--policy",
        "shared.json",
        "--require-passing-repeat",
        "--format",
        "archive",
        "--output-file",
        "pair.json",
    ]);
    assert!(archive.status.success(), "{archive:?}");
    let source: Value = serde_json::from_slice(&fs::read(dir.join("after.json")).unwrap()).unwrap();
    let saved_bytes = fs::read(dir.join("pair.json")).unwrap();
    let saved: Value = serde_json::from_slice(&saved_bytes).unwrap();
    assert_eq!(saved["schema_version"], 2);
    assert_eq!(saved["shared_policy"], shared["shared_policy"]);
    assert_eq!(saved["after"], source);
    fs::remove_file(dir.join("before.json")).unwrap();
    fs::remove_file(dir.join("after.json")).unwrap();
    let host_args = ["pair.json", "--host", "ops@EAST:22"];
    let host_history = review(&host_args, 0);
    assert_eq!(host_history["shared_policy"], shared["shared_policy"]);
    assert_eq!(host_history["baseline_match"], true);
    assert_eq!(
        host_history["before"]["rounds"].as_array().unwrap().len(),
        1
    );
    assert_eq!(host_history["after"]["rounds"].as_array().unwrap().len(), 2);
    assert_eq!(
        host_history["after"]["rounds"][0]["host"]["outcome"],
        "passed"
    );
    assert_eq!(
        host_history["after"]["rounds"][0]["completed_at"],
        source["rounds"][0]["current"]["completed_at"]
    );
    let overridden = review(
        &[host_args.as_slice(), &["--max-load-increase", "0.050"]].concat(),
        0,
    );
    let measured = &overridden["after"]["rounds"][0];
    assert_eq!(measured["recorded_outcome"], "passed");
    assert_eq!(measured["host"]["outcome"], "exceeded");
    assert_eq!(
        measured["host"]["checks"]["load_one_minute_increase"]["maximum"],
        0.05
    );
    let original = review(
        &[host_args.as_slice(), &["--recorded-policies"]].concat(),
        0,
    );
    assert!(original.get("shared_policy").is_none());
    assert_eq!(
        original["before"]["policy"]["limits"]["memory_used_increase_bytes"],
        0
    );
    assert_eq!(
        original["after"]["policy"]["limits"]["memory_used_increase_bytes"],
        1
    );
    assert!(
        original["after"]["rounds"][0]
            .get("recorded_outcome")
            .is_none()
    );
    let gate = compare(&[host_args.as_slice(), &["--require-passing-repeat"]].concat());
    assert_eq!(gate.status.code(), Some(1), "{gate:?}");
    assert!(String::from_utf8_lossy(&gate.stderr).contains("--host requires JSON output"));
    assert_eq!(
        review(&["pair.json", "--require-passing-repeat"], 0),
        shared
    );
    assert_eq!(
        review(
            &[
                "pair.json",
                "--recorded-policies",
                "--require-passing-repeat"
            ],
            1,
        ),
        recorded
    );
    let markdown = compare(&["pair.json", "--format", "markdown"]);
    assert!(markdown.status.success(), "{markdown:?}");
    let markdown = String::from_utf8(markdown.stdout).unwrap();
    assert!(markdown.contains("Shared policy · shared.json"));
    assert!(markdown.contains("After rechecked · Passed"));

    for (options, file, version, code) in [
        (&["--recorded-policies"][..], "recorded.json", 1, 1),
        (&["--max-load-increase", "0.050"][..], "revised.json", 2, 2),
    ] {
        let mut args = vec!["pair.json"];
        args.extend_from_slice(options);
        let mut override_args = args.clone();
        override_args.push("--require-passing-repeat");
        let expected = review(&override_args, code);
        args.extend(["--format", "archive", "--output-file", file]);
        let output = compare(&args);
        assert!(output.status.success(), "{output:?}");
        let copy: Value = serde_json::from_slice(&fs::read(dir.join(file)).unwrap()).unwrap();
        assert_eq!(copy["schema_version"], version);
        assert_eq!(copy.get("shared_policy"), expected.get("shared_policy"));
        assert_eq!(copy["before"], saved["before"]);
        assert_eq!(copy["after"], saved["after"]);
        assert_eq!(review(&[file, "--require-passing-repeat"], code), expected);
    }
    assert_eq!(fs::read(dir.join("pair.json")).unwrap(), saved_bytes);

    let conflict = compare(&[
        "pair.json",
        "--recorded-policies",
        "--policy",
        "shared.json",
    ]);
    assert_eq!(conflict.status.code(), Some(1), "{conflict:?}");
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("--recorded-policies cannot"));

    let mut bad_archive = saved.clone();
    bad_archive["shared_policy"]["limits"] = json!({});
    fs::write(
        dir.join("invalid.json"),
        serde_json::to_vec(&bad_archive).unwrap(),
    )
    .unwrap();
    let invalid = compare(&["invalid.json", "--policy", "shared.json"]);
    assert_eq!(invalid.status.code(), Some(1), "{invalid:?}");
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("Invalid shared policy"));

    let mut damaged = saved;
    damaged["before"]["watch"]["status"] = json!("unknown");
    fs::write(
        dir.join("damaged.json"),
        serde_json::to_vec(&damaged).unwrap(),
    )
    .unwrap();
    for (flags, message) in [
        (&["pair.json"][..], "choose --side before or after"),
        (
            &["pair.json", "--use-shared-policy"][..],
            "--use-shared-policy requires --repeat-watch FILE --side",
        ),
        (
            &["pair.json", "--side", "latest"][..],
            "--side requires before or after",
        ),
        (
            &[
                "pair.json",
                "--side",
                "after",
                "--use-shared-policy",
                "--repeat-policy",
                "shared.json",
            ][..],
            "--use-shared-policy cannot be combined with --repeat-policy",
        ),
        (
            &["recorded.json", "--side", "after", "--use-shared-policy"][..],
            "has no saved shared policy",
        ),
        (
            &["damaged.json", "--side", "after"][..],
            "Loading the Before Health watch",
        ),
        (
            &["invalid.json", "--side", "after"][..],
            "Invalid shared policy",
        ),
    ] {
        let mut args = vec![
            "--pid",
            "4294967295",
            "--window",
            "1",
            "--tab",
            "2",
            "--repeat-watch",
        ];
        args.extend_from_slice(flags);
        args.extend(["--comparison-file", "unused.json"]);
        let output = run(dir, "watch-live-ssh-group-health", &args);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{output:?}"
        );
        assert!(!dir.join("unused.json").exists());
    }
}

#[test]
fn checks_saved_watch_measurements_against_a_new_policy() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let snapshot = |cpu, load| {
        GroupReport::from_document(group_report(&[gate_host("ops@east:22", cpu, 3, load)])).unwrap()
    };
    let baseline = snapshot(Some(20), 0.2);
    let sample = |cpu, load| GroupComparison::new(&baseline, &snapshot(cpu, load)).unwrap();
    let first = sample(Some(20), 0.2);
    let second = sample(Some(27), 0.4);
    let last = sample(Some(22), 0.2);
    let no_cpu = sample(None, 0.2);
    let recorded = GroupLimits {
        memory_used_increase_bytes: Some(0),
        ..GroupLimits::default()
    };
    let strict = GroupLimits {
        cpu_increase_hundredths_pp: Some(200),
        ..GroupLimits::default()
    };
    let write = |name, limits, rounds: &[(&GroupComparison, Outcome)]| {
        evidence::write(
            evidence::Plan {
                group: "Fleet",
                policy: "Rollout policy",
                baseline: &baseline,
                limits,
                schedule: Schedule::new(3, 5).unwrap(),
                timeout_seconds: 8,
                captured_at: Local::now().fixed_offset(),
            },
            evidence::Status::Finished,
            None,
            rounds,
            fs::File::create(dir.join(name)).unwrap(),
        )
        .unwrap();
    };
    write(
        "watch.json",
        recorded,
        &[
            (&first, Outcome::Passed),
            (&second, Outcome::Passed),
            (&last, Outcome::Passed),
        ],
    );
    write(
        "missing.json",
        recorded,
        &[
            (&first, Outcome::Passed),
            (&no_cpu, Outcome::Passed),
            (&last, Outcome::Passed),
        ],
    );
    write("early.json", strict, &[(&second, Outcome::Exceeded)]);
    GroupLimits {
        cpu_increase_hundredths_pp: Some(1000),
        ..GroupLimits::default()
    }
    .write_policy(fs::File::create(dir.join("looser.json")).unwrap())
    .unwrap();

    let check = |args: &[&str]| run(dir, "check-ssh-group-health-watch", args);
    let review = |args: &[&str], code| {
        let output = check(args);
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let original = fs::read(dir.join("watch.json")).unwrap();
    let same = review(&["watch.json"], 0);
    assert_eq!(same["reason"], "all_samples_passed");
    assert_eq!(same["policy"]["name"], "Rollout policy");
    assert_eq!(
        same["policy"]["limits"],
        json!({"memory_used_increase_bytes": 0})
    );

    let limits = [
        "--max-cpu-increase-pp",
        "2.00",
        "--max-load-increase",
        "0.100",
    ];
    let args = [&["watch.json"][..], &limits].concat();
    let changed = review(&args, 2);
    assert_eq!(
        changed["kind"],
        "w11term-ssh-group-health-watch-policy-check"
    );
    assert_eq!(changed["watch"]["outcome"], "passed");
    assert_eq!(changed["outcome"], "exceeded");
    assert_eq!(changed["reason"], "limit_exceeded");
    assert_eq!(changed["first_breach_round"], 2);
    assert_eq!(changed["samples_completed"], 3);
    let host = &changed["rounds"][1]["report"]["hosts"][0]["checks"];
    assert_eq!(host["cpu_increase_percentage_points"]["observed"], 7.0);
    assert_eq!(host["load_one_minute_increase"]["observed"], 0.2);
    assert_eq!(changed["rounds"][2]["report"]["outcome"], "passed");
    assert_eq!(fs::read(dir.join("watch.json")).unwrap(), original);

    let missing = review(&["missing.json", "--max-cpu-increase-pp", "2"], 1);
    assert_eq!(missing["reason"], "inconclusive_readings");
    assert_eq!(missing["rounds"][1]["report"]["outcome"], "inconclusive");

    let looser = review(&["early.json", "--policy", "looser.json"], 1);
    assert_eq!(looser["watch"]["outcome"], "exceeded");
    assert_eq!(looser["policy"]["name"], "looser.json");
    assert_eq!(looser["rounds"][0]["report"]["outcome"], "passed");
    assert_eq!(looser["reason"], "missing_rounds");
    assert!(looser.get("first_breach_round").is_none());

    let bundle = run(
        dir,
        "compare-ssh-group-health-watches",
        &[
            "watch.json",
            "early.json",
            "--format",
            "archive",
            "--output-file",
            "pair.json",
        ],
    );
    assert!(bundle.status.success(), "{bundle:?}");
    fs::remove_file(dir.join("watch.json")).unwrap();
    fs::remove_file(dir.join("early.json")).unwrap();
    let after = review(
        &["pair.json", "--side", "after", "--policy", "looser.json"],
        1,
    );
    assert_eq!(after, looser);
    let args = [
        &[
            "pair.json",
            "--side",
            "before",
            "--output-file",
            "review.json",
        ][..],
        &limits,
    ]
    .concat();
    let output = check(&args);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let review_path = dir.join("review.json");
    let saved = fs::read_to_string(&review_path).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&saved).unwrap(), changed);
    let rejected = check(&args);
    assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
    assert_eq!(fs::read_to_string(&review_path).unwrap(), saved);
}

#[test]
fn watch_repeat_gate_requires_a_later_complete_watch_with_the_same_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let report = |time, hosts: &[Value]| {
        let mut value = group_report(hosts);
        value["started_at"] = json!(time);
        value["completed_at"] = json!(time);
        GroupReport::from_document(value).unwrap()
    };
    let west = gate_host("ops@west:22", Some(20), 3, 0.2);
    let east = gate_host("ops@east:22", Some(20), 3, 0.2);
    let hosts = [west.clone(), east];
    let baseline = report("2026-11-01T07:58:00Z", &hosts);
    let older = report("2026-11-01T01:00:00-07:00", &hosts);
    let later = report("2026-11-01T01:00:00-08:00", &hosts);
    let only_west = report("2026-11-01T01:00:00-08:00", std::slice::from_ref(&west));
    let mut breached_hosts = hosts.clone();
    breached_hosts[0]["reading"]["cpu_percent"] = json!(25);
    let breached = report("2026-11-01T01:00:00-08:00", &breached_hosts);
    let changed_baseline = report("2026-11-01T07:57:00Z", &hosts);
    let compare = |current| GroupComparison::new(&baseline, current).unwrap();
    let older = compare(&older);
    let later = compare(&later);
    let only_west = compare(&only_west);
    let breached = compare(&breached);
    let limits = GroupLimits {
        cpu_increase_hundredths_pp: Some(100),
        ..GroupLimits::default()
    };
    let plan = || evidence::Plan {
        group: "Fleet",
        policy: "CPU",
        baseline: &baseline,
        limits,
        schedule: Schedule::new(2, 5).unwrap(),
        timeout_seconds: 8,
        captured_at: DateTime::parse_from_rfc3339("2026-11-01T09:00:01Z").unwrap(),
    };
    let before_plan = || evidence::Plan {
        captured_at: DateTime::parse_from_rfc3339("2026-11-01T08:00:01Z").unwrap(),
        ..plan()
    };
    let write = |path, plan, status, rounds: &[(&GroupComparison, Outcome)]| {
        evidence::write(
            plan,
            status,
            (status == evidence::Status::Failed).then_some("Connection was closed"),
            rounds,
            fs::File::create(dir.join(path)).unwrap(),
        )
        .unwrap();
    };
    let passed = [(&later, Outcome::Passed); 2];
    write(
        "before.json",
        before_plan(),
        evidence::Status::Canceled,
        &[(&older, Outcome::Passed)],
    );
    write(
        "complete-before.json",
        before_plan(),
        evidence::Status::Finished,
        &[(&older, Outcome::Passed); 2],
    );
    write("after.json", plan(), evidence::Status::Finished, &passed);
    write(
        "breach.json",
        plan(),
        evidence::Status::Finished,
        &[(&breached, Outcome::Exceeded)],
    );
    write(
        "breach-other-limits.json",
        evidence::Plan {
            limits: GroupLimits {
                cpu_increase_hundredths_pp: Some(200),
                ..limits
            },
            ..plan()
        },
        evidence::Status::Finished,
        &[(&breached, Outcome::Exceeded)],
    );
    write(
        "breach-other-interval.json",
        evidence::Plan {
            schedule: Schedule::new(2, 6).unwrap(),
            ..plan()
        },
        evidence::Status::Finished,
        &[(&breached, Outcome::Exceeded)],
    );
    write(
        "same-time.json",
        plan(),
        evidence::Status::Finished,
        &[(&older, Outcome::Passed); 2],
    );
    write(
        "canceled.json",
        plan(),
        evidence::Status::Canceled,
        &passed[..1],
    );
    write("failed.json", plan(), evidence::Status::Failed, &[]);
    write(
        "other-roster.json",
        plan(),
        evidence::Status::Finished,
        &[(&only_west, Outcome::Inconclusive); 2],
    );
    write(
        "mixed-roster.json",
        plan(),
        evidence::Status::Finished,
        &[passed[0], (&only_west, Outcome::Inconclusive)],
    );
    write(
        "different-plan.json",
        evidence::Plan {
            baseline: &changed_baseline,
            limits: GroupLimits {
                cpu_increase_hundredths_pp: Some(200),
                ..limits
            },
            schedule: Schedule::new(3, 10).unwrap(),
            timeout_seconds: 9,
            ..plan()
        },
        evidence::Status::Canceled,
        &[],
    );
    write(
        "legacy-empty.json",
        before_plan(),
        evidence::Status::Canceled,
        &[],
    );
    let mut legacy: Value =
        serde_json::from_slice(&fs::read(dir.join("legacy-empty.json")).unwrap()).unwrap();
    legacy["schema_version"] = json!(1);
    legacy.as_object_mut().unwrap().remove("baseline_report");
    fs::write(dir.join("legacy-empty.json"), legacy.to_string()).unwrap();

    let gate = |args: &[&str]| run(dir, "compare-ssh-group-health-watches", args);
    for (before, after, code, outcome, issues) in [
        ("before.json", "after.json", 0, "passed", json!([])),
        ("legacy-empty.json", "after.json", 0, "passed", json!([])),
        ("before.json", "breach.json", 2, "exceeded", json!([])),
        (
            "before.json",
            "same-time.json",
            1,
            "inconclusive",
            json!(["after_not_later"]),
        ),
        (
            "before.json",
            "canceled.json",
            1,
            "inconclusive",
            json!(["after_incomplete"]),
        ),
        (
            "before.json",
            "failed.json",
            1,
            "inconclusive",
            json!(["after_incomplete"]),
        ),
        (
            "before.json",
            "other-roster.json",
            1,
            "inconclusive",
            json!(["roster_changed", "after_inconclusive"]),
        ),
        (
            "before.json",
            "mixed-roster.json",
            1,
            "inconclusive",
            json!(["after_roster_unverified", "after_inconclusive"]),
        ),
        (
            "mixed-roster.json",
            "after.json",
            1,
            "inconclusive",
            json!(["before_roster_unverified", "after_not_later"]),
        ),
        (
            "before.json",
            "different-plan.json",
            1,
            "inconclusive",
            json!([
                "baseline_changed",
                "limits_changed",
                "schedule_changed",
                "round_timeout_changed",
                "after_incomplete"
            ]),
        ),
    ] {
        let output = gate(&[before, after, "--require-passing-repeat"]);
        assert_eq!(
            output.status.code(),
            Some(code),
            "{before}, {after}: {output:?}"
        );
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            value["repeat_gate"],
            json!({"outcome": outcome, "issues": issues}),
            "{before}, {after}"
        );
    }

    let ordinary = gate(&["before.json", "breach.json"]);
    assert!(ordinary.status.success(), "{ordinary:?}");
    let comparison = |args: &[&str]| {
        let output = gate(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    for (filter, before_outcome, after_outcome, extra) in [
        ("regressed", "passed", "exceeded", &[][..]),
        ("recovered", "exceeded", "passed", &["--swap"][..]),
    ] {
        let result = comparison(
            &[
                &[
                    "complete-before.json",
                    "breach.json",
                    "--host-evidence",
                    filter,
                ][..],
                extra,
            ]
            .concat(),
        );
        assert_eq!(result["host_selection"]["evidence"], filter);
        let hosts = result["hosts"].as_array().unwrap();
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0]["endpoint"], "ops@west:22");
        assert_eq!(hosts[0]["change"], filter);
        assert_eq!(hosts[0]["before_outcome"], before_outcome);
        assert_eq!(hosts[0]["after_outcome"], after_outcome);
    }
    for (before, after, filter, other_change) in [
        ("before.json", "breach.json", "regressed", "now_conclusive"),
        (
            "breach.json",
            "canceled.json",
            "recovered",
            "became_inconclusive",
        ),
        (
            "complete-before.json",
            "breach-other-interval.json",
            "regressed",
            "incomparable",
        ),
        (
            "complete-before.json",
            "breach-other-limits.json",
            "regressed",
            "incomparable",
        ),
    ] {
        let result = comparison(&[before, after, "--host-evidence", filter]);
        assert_eq!(result["host_selection"]["shown_hosts"], 0);
        let result = comparison(&[before, after]);
        assert_eq!(result["hosts"][1]["endpoint"], "ops@west:22");
        assert_eq!(result["hosts"][1]["change"], other_change);
    }
    let shared = comparison(&[
        "complete-before.json",
        "breach-other-limits.json",
        "--host-evidence",
        "regressed",
        "--max-cpu-increase-pp",
        "1",
    ]);
    assert_eq!(shared["hosts"][0]["change"], "regressed");
    assert_eq!(shared["host_selection"]["shown_hosts"], 1);
    let ranked = gate(&[
        "before.json",
        "breach.json",
        "--sort",
        "after-breaches",
        "--require-passing-repeat",
    ]);
    assert_eq!(ranked.status.code(), Some(2), "{ranked:?}");
    let ranked: Value = serde_json::from_slice(&ranked.stdout).unwrap();
    assert_eq!(ranked["hosts"][0]["endpoint"], "ops@west:22");
    assert_eq!(ranked["hosts"][1]["endpoint"], "ops@east:22");
    assert_eq!(ranked["host_selection"]["sort"], "after-breaches");
    let swapped_ranked = gate(&[
        "before.json",
        "breach.json",
        "--swap",
        "--sort",
        "after-breaches",
    ]);
    assert!(swapped_ranked.status.success(), "{swapped_ranked:?}");
    let swapped_ranked: Value = serde_json::from_slice(&swapped_ranked.stdout).unwrap();
    assert_eq!(swapped_ranked["hosts"][0]["endpoint"], "ops@east:22");
    assert_eq!(swapped_ranked["hosts"][1]["endpoint"], "ops@west:22");
    let reversed_gate = gate(&[
        "before.json",
        "after.json",
        "--swap",
        "--require-passing-repeat",
    ]);
    assert_eq!(reversed_gate.status.code(), Some(1), "{reversed_gate:?}");
    let reversed_gate: Value = serde_json::from_slice(&reversed_gate.stdout).unwrap();
    assert_eq!(reversed_gate["repeat_gate"]["outcome"], "inconclusive");
    assert!(
        reversed_gate["repeat_gate"]["issues"]
            .as_array()
            .unwrap()
            .contains(&json!("after_not_later"))
    );
    let archive = gate(&[
        "before.json",
        "breach.json",
        "--format",
        "archive",
        "--output-file",
        "pair.json",
        "--require-passing-repeat",
    ]);
    assert_eq!(archive.status.code(), Some(2), "{archive:?}");
    fs::remove_file(dir.join("before.json")).unwrap();
    fs::remove_file(dir.join("breach.json")).unwrap();
    let portable = gate(&[
        "pair.json",
        "--require-passing-repeat",
        "--host-evidence",
        "no-breach",
        "--host-query",
        "OPS@east",
        "--format",
        "markdown",
    ]);
    assert_eq!(portable.status.code(), Some(2), "{portable:?}");
    let markdown = String::from_utf8(portable.stdout).unwrap();
    assert!(markdown.contains("Repeat gate · Exceeded"));
    assert!(markdown.contains("Repeat gate scope · Full comparison"));
    assert!(markdown.contains("Shown hosts · 1 of 2"));
    assert!(markdown.contains("Before source · before.json"));
    assert_eq!(
        markdown
            .lines()
            .filter(|line| line.starts_with("## "))
            .count(),
        1
    );
    assert!(markdown.contains("## ` ops@east:22 · ops@east:22 `"));
}

#[test]
fn watch_regression_gate_uses_the_full_verified_roster_and_fails_closed() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let report = |second: u8, hosts: &[Value]| {
        let mut value = group_report(hosts);
        let time = format!("2026-11-01T09:00:{second:02}Z");
        value["started_at"] = json!(time);
        value["completed_at"] = json!(time);
        GroupReport::from_document(value).unwrap()
    };
    let same = [
        gate_host("ops@east:22", Some(20), 3, 0.2),
        gate_host("ops@west:22", Some(20), 3, 0.2),
    ];
    let mut changed = same.clone();
    changed[1]["reading"]["cpu_percent"] = json!(25);
    let baseline = report(0, &same);
    let older_ok = report(10, &same);
    let older_breach = report(15, &changed);
    let older_partial = report(15, &same[1..]);
    let later_ok = report(30, &same);
    let later_breach = report(35, &changed);
    let later_partial = report(35, &same[1..]);
    let check = |current| GroupComparison::new(&baseline, current).unwrap();
    let older_ok = check(&older_ok);
    let older_breach = check(&older_breach);
    let older_partial = check(&older_partial);
    let later_ok = check(&later_ok);
    let later_breach = check(&later_breach);
    let later_partial = check(&later_partial);
    let limits = GroupLimits {
        cpu_increase_hundredths_pp: Some(100),
        ..GroupLimits::default()
    };
    let write = |path, status, rounds: &[(&GroupComparison, Outcome)]| {
        evidence::write(
            evidence::Plan {
                group: "Fleet",
                policy: "CPU",
                baseline: &baseline,
                limits,
                schedule: Schedule::new(2, 5).unwrap(),
                timeout_seconds: 8,
                captured_at: DateTime::parse_from_rfc3339("2026-11-01T09:00:40Z").unwrap(),
            },
            status,
            None,
            rounds,
            fs::File::create(dir.join(path)).unwrap(),
        )
        .unwrap();
    };
    let finished = evidence::Status::Finished;
    write(
        "before-pass.json",
        finished,
        &[(&older_ok, Outcome::Passed); 2],
    );
    write(
        "before-breach.json",
        finished,
        &[
            (&older_ok, Outcome::Passed),
            (&older_breach, Outcome::Exceeded),
        ],
    );
    write(
        "after-pass.json",
        finished,
        &[(&later_ok, Outcome::Passed); 2],
    );
    write(
        "after-breach.json",
        finished,
        &[
            (&later_ok, Outcome::Passed),
            (&later_breach, Outcome::Exceeded),
        ],
    );
    write(
        "after-stops.json",
        finished,
        &[(&later_breach, Outcome::Exceeded)],
    );
    write(
        "after-smaller-roster.json",
        finished,
        &[(&later_partial, Outcome::Inconclusive); 2],
    );
    write(
        "before-smaller-roster.json",
        finished,
        &[(&older_partial, Outcome::Inconclusive); 2],
    );
    write("empty.json", evidence::Status::Canceled, &[]);

    let compare = |args: &[&str]| run(dir, "compare-ssh-group-health-watches", args);
    for (before, after, code, outcome, verified, regressions, unresolved) in [
        (
            "before-smaller-roster.json",
            "after-smaller-roster.json",
            0,
            "passed",
            1,
            0,
            0,
        ),
        (
            "before-breach.json",
            "after-breach.json",
            0,
            "passed",
            2,
            0,
            0,
        ),
        (
            "before-breach.json",
            "after-pass.json",
            0,
            "passed",
            2,
            0,
            0,
        ),
        (
            "before-pass.json",
            "after-stops.json",
            2,
            "exceeded",
            1,
            1,
            1,
        ),
        (
            "before-breach.json",
            "after-stops.json",
            1,
            "inconclusive",
            1,
            0,
            1,
        ),
        ("before-pass.json", "empty.json", 1, "inconclusive", 0, 0, 2),
    ] {
        let output = compare(&[before, after, "--require-no-regressions"]);
        assert_eq!(
            output.status.code(),
            Some(code),
            "{before}, {after}: {output:?}"
        );
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            result["regression_gate"],
            json!({
                "outcome": outcome, "verified_pairs": verified, "regressions": regressions,
                "unresolved_hosts": unresolved, "issues": [],
            }),
            "{before}, {after}",
        );
        if after == "after-breach.json" {
            assert_eq!(result["repeat_gate"]["outcome"], "exceeded");
        }
    }

    for (after, extra, issue) in [
        ("after-smaller-roster.json", &[][..], "roster_changed"),
        ("after-stops.json", &["--swap"][..], "after_not_later"),
    ] {
        let output = compare(
            &[
                &["before-pass.json", after, "--require-no-regressions"][..],
                extra,
            ]
            .concat(),
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            result["regression_gate"],
            json!({
                "outcome": "inconclusive", "verified_pairs": 0, "regressions": 0, "issues": [issue],
            })
        );
    }
    let rejected = compare(&[
        "before-pass.json",
        "after-stops.json",
        "--require-no-regressions",
        "--require-passing-repeat",
    ]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("cannot be combined"));
    let rejected = compare(&[
        "before-pass.json",
        "after-stops.json",
        "--require-no-regressions",
        "--host",
        "ops@east:22",
    ]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("--host requires JSON output"));

    let rechecked = compare(&[
        "before-pass.json",
        "after-stops.json",
        "--require-no-regressions",
        "--max-cpu-increase-pp",
        "10",
    ]);
    assert_eq!(rechecked.status.code(), Some(1));
    let rechecked: Value = serde_json::from_slice(&rechecked.stdout).unwrap();
    assert_eq!(rechecked["regression_gate"]["regressions"], 0);
    assert_eq!(rechecked["regression_gate"]["unresolved_hosts"], 2);

    let archive = compare(&[
        "before-pass.json",
        "after-stops.json",
        "--require-no-regressions",
        "--format",
        "archive",
        "--output-file",
        "pair.json",
    ]);
    assert_eq!(archive.status.code(), Some(2), "{archive:?}");
    fs::remove_file(dir.join("before-pass.json")).unwrap();
    fs::remove_file(dir.join("after-stops.json")).unwrap();
    let subset = compare(&[
        "pair.json",
        "--require-no-regressions",
        "--host-query",
        "east",
        "--format",
        "markdown",
    ]);
    assert_eq!(subset.status.code(), Some(2), "{subset:?}");
    let markdown = String::from_utf8(subset.stdout).unwrap();
    assert!(
        markdown.contains(
            "Regression gate · Regressed · Verified pairs 1 · Regressions 1 · Unresolved 1"
        )
    );
    assert!(markdown.contains("Regression gate scope · Full comparison"));
    assert!(markdown.contains("Shown hosts · 1 of 2"));
    assert!(!markdown.contains("ops@west:22"));
}

#[test]
fn a_watch_comparison_archive_reopens_and_extracts_both_original_watches() {
    use w11term::{
        diagnostic_history::Kind,
        ssh::health::{
            group::watch::evidence::comparison::{ArchiveSide, Comparison},
            saved::artifact_kind,
        },
        transcript,
    };

    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let report = |used| {
        let mut host = group_host("ops@edge:22", "Edge", used, 0.2);
        host["reading"]["memory_total_bytes"] = json!(u64::MAX);
        let stable = group_host("ops@stable:22", "Stable", 0, 0.2);
        GroupReport::from_document(group_report(&[stable, host])).unwrap()
    };
    let baseline = report(0);
    let passed = GroupComparison::new(&baseline, &baseline).unwrap();
    let exceeded = GroupComparison::new(&baseline, &report(u64::MAX)).unwrap();
    let write_watch = |name, status, rounds: &[(&GroupComparison, Outcome)]| {
        evidence::write(
            evidence::Plan {
                group: "Fleet",
                policy: "RAM policy",
                baseline: &baseline,
                limits: GroupLimits {
                    memory_used_increase_bytes: Some(1),
                    ..GroupLimits::default()
                },
                schedule: Schedule::new(4, 5).unwrap(),
                timeout_seconds: 30,
                captured_at: Local::now().fixed_offset(),
            },
            status,
            None,
            rounds,
            fs::File::create(dir.join(name)).unwrap(),
        )
        .unwrap();
    };
    let before_name = "before watch.json";
    let after_name = "after watch.json";
    write_watch(
        before_name,
        evidence::Status::Canceled,
        &[(&passed, Outcome::Passed)],
    );
    write_watch(
        after_name,
        evidence::Status::Finished,
        &[(&passed, Outcome::Passed), (&exceeded, Outcome::Exceeded)],
    );
    let before = dir.join(before_name);
    let after = dir.join(after_name);
    let saved_after = fs::read(&after).unwrap();
    let comparison = Comparison::open(&before, &after).unwrap();
    let shared_policy = || w11term::ssh::health::group::rollout_setup::NamedPolicy {
        name: "Recheck memory".into(),
        limits: GroupLimits {
            memory_used_increase_bytes: Some(u64::MAX),
            ..GroupLimits::default()
        },
    };
    let verify_breach = |comparison: &Comparison| {
        let before = comparison.inspect_watch(ArchiveSide::Before).unwrap();
        assert_eq!(before.rounds.len(), 1);
        assert_eq!(before.summary.status, evidence::Status::Canceled);
        let (host, target) = comparison
            .hosts()
            .iter()
            .find_map(|host| {
                host.breach_location(ArchiveSide::After)
                    .map(|target| (host, target))
            })
            .unwrap();
        assert!(host.breach_location(ArchiveSide::Before).is_none());
        assert_eq!((target.round_index, target.host_index), (1, 1));
        let after = comparison.inspect_watch(ArchiveSide::After).unwrap();
        let original = &after.rounds[target.round_index].hosts()[target.host_index];
        assert_eq!(original.title(), host.title());
        assert!(original.outcome == Outcome::Exceeded);
    };
    verify_breach(&comparison);
    fs::write(&after, [&saved_after[..], b"\n"].concat()).unwrap();
    assert!(
        comparison
            .inspect_watch(ArchiveSide::After)
            .err()
            .unwrap()
            .to_string()
            .contains("After watch changed")
    );
    let error = comparison.recheck(shared_policy()).err().unwrap();
    assert!(format!("{error:#}").contains("After watch changed"));
    let uncommitted = dir.join("changed-input.json");
    let error = transcript::save_with(&uncommitted, false, |file| {
        comparison
            .write_archive(file)
            .map_err(std::io::Error::other)
    })
    .unwrap_err();
    assert!(format!("{error:#}").contains("After watch changed"));
    assert!(!uncommitted.exists());
    fs::write(&after, &saved_after).unwrap();
    let combine = |args: &[&str]| run(dir, "compare-ssh-group-health-watches", args);
    let original = combine(&[before_name, after_name]);
    assert!(original.status.success(), "{original:?}");
    let reverse_pair = combine(&[before_name, after_name, "--swap"]);
    assert!(reverse_pair.status.success(), "{reverse_pair:?}");
    let reversed_files = comparison.swapped().unwrap();
    assert_eq!(reversed_files.source_labels(), [after_name, before_name]);
    let mut reversed_file_json = Vec::new();
    reversed_files.write_json(&mut reversed_file_json).unwrap();
    assert_eq!(reversed_file_json, reverse_pair.stdout);
    let archive = "archive.json";
    let bundle_args = [
        before_name,
        after_name,
        "--format",
        "archive",
        "--output-file",
        archive,
    ];
    let output = combine(&bundle_args);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        artifact_kind(&dir.join(archive)),
        Some(Kind::GroupHealthWatchComparison)
    );
    let original_bundle = fs::read_to_string(dir.join(archive)).unwrap();
    let output = combine(&bundle_args);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        fs::read_to_string(dir.join(archive)).unwrap(),
        original_bundle
    );

    let saved_before = fs::read(&before).unwrap();
    fs::remove_file(&before).unwrap();
    fs::remove_file(&after).unwrap();
    let reopened = combine(&[archive]);
    assert!(reopened.status.success(), "{reopened:?}");
    assert_eq!(reopened.stdout, original.stdout);
    let portable = Comparison::open_archive(&dir.join(archive)).unwrap();
    verify_breach(&portable);
    let reverse_archived = combine(&[archive, "--swap"]);
    assert!(reverse_archived.status.success(), "{reverse_archived:?}");
    assert_eq!(reverse_archived.stdout, reverse_pair.stdout);
    let reversed = portable.swapped().unwrap();
    assert!(reversed.can_save_archive());
    assert_eq!(reversed.source_labels(), [after_name, before_name]);
    let restored = reversed.swapped().unwrap();
    assert!(!restored.can_save_archive());
    assert_eq!(restored.source_labels(), [before_name, after_name]);
    verify_breach(&restored);
    let ordered_rounds = reversed
        .inspect_watches(|side, evidence| Ok((side.label(), evidence.rounds.len())))
        .unwrap();
    assert_eq!(ordered_rounds, [("Before", 2), ("After", 1)]);
    assert_eq!(
        reversed
            .inspect_document(ArchiveSide::Before)
            .unwrap()
            .evidence()
            .rounds
            .len(),
        2
    );
    let history = combine(&[archive, "--swap", "--host", "ops@edge:22"]);
    assert!(history.status.success(), "{history:?}");
    let history: Value = serde_json::from_slice(&history.stdout).unwrap();
    assert_eq!(
        history["before"]["rounds"][1]["host"]["outcome"],
        "exceeded"
    );
    assert_eq!(history["after"]["rounds"].as_array().unwrap().len(), 1);
    let reversed_archive = "reversed.json";
    let output = combine(&[
        archive,
        "--swap",
        "--format",
        "archive",
        "--output-file",
        reversed_archive,
    ]);
    assert!(output.status.success(), "{output:?}");
    let reopened_reversed = combine(&[reversed_archive]);
    assert_eq!(reopened_reversed.stdout, reverse_pair.stdout);

    let checked = portable.recheck(shared_policy()).unwrap();
    assert_eq!(checked.shared_policy().unwrap().name, "Recheck memory");
    assert!(checked.repeat_gate().outcome == Outcome::Inconclusive);
    let reversed_checked = reversed.recheck(shared_policy()).unwrap();
    assert_eq!(
        reversed_checked.shared_policy().unwrap().name,
        "Recheck memory"
    );
    let reversed_recorded = reversed_checked.use_recorded_policies().unwrap();
    assert!(reversed_recorded.shared_policy().is_none());
    assert_eq!(reversed_recorded.source_labels(), [after_name, before_name]);
    fs::write(dir.join(archive), format!("{original_bundle}\n")).unwrap();
    assert!(
        portable
            .inspect_watch(ArchiveSide::Before)
            .err()
            .unwrap()
            .to_string()
            .contains("comparison archive changed")
    );
    let error = portable.recheck(shared_policy()).err().unwrap();
    assert!(format!("{error:#}").contains("comparison archive changed"));
    assert!(reversed.swapped().is_err());
    fs::write(dir.join(archive), &original_bundle).unwrap();
    let markdown = combine(&[archive, "--format", "markdown"]);
    assert!(markdown.status.success(), "{markdown:?}");
    assert!(String::from_utf8_lossy(&markdown.stdout).contains("First breach in round 2"));

    let extract = |file, side| {
        run(
            dir,
            "extract-ssh-group-health-watch",
            &[file, "--side", side],
        )
    };
    for (side, original) in [("before", &saved_after), ("after", &saved_before)] {
        let extracted = extract(reversed_archive, side);
        assert!(extracted.status.success(), "{extracted:?}");
        assert_eq!(&extracted.stdout, original);
    }
    for (side, original) in [("before", saved_before), ("after", saved_after)] {
        let extracted = extract(archive, side);
        assert!(extracted.status.success(), "{extracted:?}");
        assert_eq!(extracted.stdout, original);
    }
    assert!(original_bundle.contains("18446744073709551615"));
    let mut tampered = original_bundle;
    let digest = "\"baseline_sha256\": \"";
    let index = tampered.rfind(digest).unwrap() + digest.len();
    tampered.insert(index, '1');
    fs::write(dir.join("tampered.json"), tampered).unwrap();
    assert!(!combine(&["tampered.json"]).status.success());
    assert!(!extract("tampered.json", "before").status.success());
}

#[test]
fn watch_comparisons_report_exact_peaks_and_coverage_below_the_limits() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let sample = |round, cpu, memory, load| {
        let mut host = group_host("ops@edge:22", "Edge", memory, load);
        host["reading"]["cpu_percent"] = json!(cpu);
        host["reading"]["memory_total_bytes"] = json!(u64::MAX);
        if round != 3 {
            host["reading"]["root_space"] = json!({
                "total_bytes": u64::MAX,
                "used_bytes": memory,
                "available_bytes": u64::MAX - memory,
            });
        }
        if round != 2 {
            host["reading"]["root_inodes"] = json!({"total": 12, "free": 12 - round});
        }
        let mut report = group_report(&[host, gate_host("ops@sparse:22", None, 3, 0.2)]);
        report["completed_at"] = json!(format!("2026-11-01T01:00:{:02}.000-08:00", 12 + round));
        GroupReport::from_document(report).unwrap()
    };
    let baseline = sample(0, Some(20), 10, 0.2);
    let ram_peak = i64::MAX as u64 + 4;
    let round_1 = GroupComparison::new(&baseline, &sample(1, Some(25), 5, 0.1)).unwrap();
    let round_2 = GroupComparison::new(&baseline, &sample(2, None, ram_peak + 10, 0.3)).unwrap();
    let round_3 = GroupComparison::new(&baseline, &sample(3, Some(25), 20, 0.8)).unwrap();
    let write = |path, limits, rounds: &[(&GroupComparison, Outcome)]| {
        evidence::write(
            evidence::Plan {
                group: "Fleet",
                policy: "Rollout policy",
                baseline: &baseline,
                limits,
                schedule: Schedule::new(rounds.len() as u64, 5).unwrap(),
                timeout_seconds: 30,
                captured_at: Local::now().fixed_offset(),
            },
            evidence::Status::Finished,
            None,
            rounds,
            fs::File::create(dir.join(path)).unwrap(),
        )
        .unwrap();
    };
    let ram_only = GroupLimits {
        memory_used_increase_bytes: Some(u64::MAX),
        ..GroupLimits::default()
    };
    write(
        "before.json",
        ram_only,
        &[(&round_1, Outcome::Passed), (&round_1, Outcome::Passed)],
    );
    write(
        "after.json",
        GroupLimits {
            cpu_increase_hundredths_pp: Some(1000),
            load_increase_thousandths: Some(10000),
            root_available_drop_bytes: Some(u64::MAX),
            root_free_drop_inodes: Some(3),
            ..ram_only
        },
        &[
            (&round_1, Outcome::Inconclusive),
            (&round_2, Outcome::Inconclusive),
            (&round_3, Outcome::Inconclusive),
        ],
    );
    let compare = |flags: &[&str]| {
        let mut args = vec!["before.json", "after.json"];
        args.extend_from_slice(flags);
        run(dir, "compare-ssh-group-health-watches", &args)
    };
    let json = compare(&[]);
    assert!(json.status.success(), "{json:?}");
    let json: Value = serde_json::from_slice(&json.stdout).unwrap();
    let edge = &json["hosts"][0];
    assert_eq!(edge["endpoint"], "ops@edge:22");
    assert_eq!(edge["after"]["first_breach"], Value::Null);
    let before = edge["before"]["peaks"].as_object().unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(before["memory_used_increase_bytes"]["peak"]["value"], 0);
    assert_eq!(before["memory_used_increase_bytes"]["measured_rounds"], 2);
    let after = &edge["after"]["peaks"];
    assert_eq!(
        after["cpu_increase_percentage_points"],
        json!({"measured_rounds": 2, "peak": {
            "value": 5.0, "round": 1, "completed_at": "2026-11-01T01:00:13.000-08:00"
        }})
    );
    assert_eq!(after["memory_used_increase_bytes"]["measured_rounds"], 3);
    assert_eq!(
        after["memory_used_increase_bytes"]["peak"]["value"],
        ram_peak
    );
    assert_eq!(after["memory_used_increase_bytes"]["peak"]["round"], 2);
    let disk = &after["root_available_drop_bytes"];
    assert_eq!(disk["measured_rounds"], 2);
    assert_eq!(disk["peak"]["value"], ram_peak);
    assert_eq!(disk["peak"]["round"], 2);
    assert_eq!(
        json["hosts"][1]["after"]["peaks"]["root_available_drop_bytes"],
        json!({"measured_rounds": 0, "peak": null})
    );
    let inodes = &after["root_free_drop_inodes"];
    assert_eq!(inodes["measured_rounds"], 2);
    assert_eq!(inodes["peak"]["value"], 3);
    assert_eq!(inodes["peak"]["round"], 3);
    assert_eq!(
        json["hosts"][1]["after"]["peaks"]["root_free_drop_inodes"],
        json!({"measured_rounds": 0, "peak": null})
    );
    let shared = compare(&[
        "--max-root-space-drop-mib",
        "0",
        "--max-root-inode-drop",
        "0",
    ]);
    assert!(shared.status.success(), "{shared:?}");
    let shared: Value = serde_json::from_slice(&shared.stdout).unwrap();
    assert_eq!(
        shared["hosts"][0]["before"]["peaks"]["root_available_drop_bytes"]["peak"]["value"],
        0
    );
    assert_eq!(
        shared["hosts"][0]["after"]["peaks"]["root_available_drop_bytes"]["peak"]["value"],
        ram_peak
    );
    assert_eq!(
        shared["hosts"][0]["before"]["peaks"]["root_free_drop_inodes"]["peak"]["value"],
        1
    );
    assert_eq!(after["load_one_minute_increase"]["measured_rounds"], 3);
    assert_eq!(after["load_one_minute_increase"]["peak"]["value"], 0.6);
    assert_eq!(after["load_one_minute_increase"]["peak"]["round"], 3);
    assert_eq!(
        json["hosts"][1]["after"]["peaks"]["cpu_increase_percentage_points"],
        json!({"measured_rounds": 0, "peak": null})
    );
    let markdown = compare(&["--format", "markdown"]);
    assert!(markdown.status.success(), "{markdown:?}");
    let text = String::from_utf8(markdown.stdout).unwrap();
    assert!(text.contains("After peak · CPU 5.00 pp · round 1"));
    assert!(text.contains("Before peak · RAM 0 B · round 1"));
    assert!(text.contains("CPU · No measurement · 0 of 3 rounds measured"));
    assert!(text.contains("Root (/) space drop · No measurement · 0 of 3 rounds measured"));
    assert!(text.contains("After peak · Root (/) inode drop 3 · round 3"));
    assert!(text.contains("Root (/) inode drop · No measurement · 0 of 3 rounds measured"));
}

#[test]
fn group_root_space_policy_counts_only_losses_and_preserves_missing_observations() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let flag = "--max-root-space-drop-mib";
    let mib = 1024 * 1024_u64;
    let write = |file, available: Option<u64>| {
        let mut host = gate_host("ops@WEB:22", Some(20), 3, 0.1);
        if let Some(available) = available {
            host["reading"]["root_space"] = json!({
                "total_bytes": u64::MAX, "used_bytes": u64::MAX - available, "available_bytes": available
            });
        }
        fs::write(dir.join(file), group_report(&[host]).to_string()).unwrap();
    };
    let saved = run(
        dir,
        "save-ssh-group-health-policy",
        &[flag, "1", "--output-file", "disk.json"],
    );
    assert!(saved.status.success(), "{saved:?}");
    for (before, after, observed, code) in [
        (Some(mib), Some(0), Some(mib), 0),
        (Some(mib + 1), Some(0), Some(mib + 1), 2),
        (Some(0), Some(u64::MAX), Some(0), 0),
        (Some(u64::MAX), Some(0), Some(u64::MAX), 2),
        (Some(0), None, None, 1),
        (None, Some(0), None, 1),
    ] {
        write("before.json", before);
        write("after.json", after);
        let result = check_group(dir, &[flag, "1"]);
        assert_eq!(result.status.code(), Some(code), "{result:?}");
        assert_eq!(
            result.stdout,
            check_group(dir, &["--policy", "disk.json"]).stdout
        );
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        let check = &report["hosts"][0]["checks"]["root_available_drop_bytes"];
        assert_eq!(check["maximum"], mib);
        assert_eq!(check["observed"], json!(observed));
        assert_eq!(check["outcome"], report["outcome"]);
        let path = dir.join("checked.json");
        fs::write(&path, result.stdout).unwrap();
        w11term::ssh::health::group::comparison::SavedCheck::load(&path).unwrap();
    }
    for args in [
        &[flag, "0", flag, "1"][..],
        &[flag, "1.5"],
        &[flag, "17592186044416"],
        &["--policy", "disk.json", flag, "1"],
        &[flag, "1", "--policy", "disk.json"],
    ] {
        let result = check_group(dir, args);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty(), "{result:?}");
    }
}

#[test]
fn group_root_inode_limit_is_exact_and_rechecks_saved_evaluations() {
    use w11term::ssh::health::group::comparison::SavedCheck;

    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let flag = "--max-root-inode-drop";
    let total = u64::MAX - 1;
    let write = |file, free: Option<u64>| {
        let mut host = gate_host("ops@edge:22", Some(20), 3, 0.1);
        if let Some(free) = free {
            host["reading"]["root_inodes"] = json!({"total": total, "free": free});
        }
        fs::write(dir.join(file), group_report(&[host]).to_string()).unwrap();
    };
    let saved = run(
        dir,
        "save-ssh-group-health-policy",
        &[flag, "1", "--output-file", "inodes.json"],
    );
    assert!(saved.status.success(), "{saved:?}");
    let path = dir.join("check.json");
    for (before, after, observed, code) in [
        (Some(total), Some(total - 1), Some(1), 0),
        (Some(total), Some(total - 2), Some(2), 2),
        (Some(0), Some(total), Some(0), 0),
        (Some(total), Some(0), Some(total), 2),
        (Some(0), None, None, 1),
        (None, Some(0), None, 1),
    ] {
        write("before.json", before);
        write("after.json", after);
        let result = check_group(dir, &[flag, "1"]);
        assert_eq!(result.status.code(), Some(code), "{result:?}");
        assert_eq!(
            result.stdout,
            check_group(dir, &["--policy", "inodes.json"]).stdout
        );
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        let check = &report["hosts"][0]["checks"]["root_free_drop_inodes"];
        assert_eq!(check["maximum"], 1);
        assert_eq!(check["observed"], json!(observed));
        assert_eq!(check["outcome"], report["outcome"]);
        fs::write(&path, result.stdout).unwrap();
        SavedCheck::load(&path).unwrap();
    }
    write("before.json", Some(1));
    write("after.json", Some(0));
    let strict = check_group(dir, &[flag, "0", "--max-root-space-drop-mib", "0"]);
    assert_eq!(strict.status.code(), Some(2), "{strict:?}");
    let mut tampered: Value = serde_json::from_slice(&strict.stdout).unwrap();
    tampered["hosts"][0]["checks"]["root_free_drop_inodes"]["observed"] = json!(2);
    fs::write(&path, tampered.to_string()).unwrap();
    assert!(SavedCheck::load(&path).is_err());
    for args in [
        &[flag, "0", flag, "1"][..],
        &[flag, "1.5"],
        &[flag, "-1"],
        &[flag, "18446744073709551616"],
        &["--policy", "inodes.json", flag, "1"],
        &[flag, "1", "--policy", "inodes.json"],
    ] {
        let invalid = check_group(dir, args);
        assert_eq!(invalid.status.code(), Some(1));
        assert!(invalid.stdout.is_empty(), "{invalid:?}");
    }
}

#[test]
fn offline_group_health_check_uses_inclusive_limits_and_ignores_decreases() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = group_report(&[
        gate_host("ops@WEB:22", Some(20), 3, 0.1),
        gate_host("ops@db:22", Some(30), 4, 0.9),
    ]);
    let after = group_report(&[
        gate_host("ops@web:22", Some(30), 5, 0.3),
        gate_host("ops@db:22", Some(10), 3, 0.2),
    ]);
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();

    let result = check_group(
        dir,
        &[
            "--max-cpu-increase-pp",
            "10",
            "--max-ram-increase-mib",
            "2",
            "--max-load-increase",
            "0.200",
        ],
    );
    assert_eq!(result.status.code(), Some(0), "{result:?}");
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["kind"], "w11term-ssh-group-health-check");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["outcome"], "passed");
    let web = &report["hosts"][0]["checks"];
    assert_eq!(web["cpu_increase_percentage_points"]["observed"], 10.0);
    assert_eq!(
        web["memory_used_increase_bytes"]["observed"],
        2 * 1024 * 1024
    );
    assert_eq!(web["load_one_minute_increase"]["observed"], 0.2);
    let db = &report["hosts"][1]["checks"];
    assert_eq!(db["cpu_increase_percentage_points"]["observed"], 0.0);
    assert_eq!(db["memory_used_increase_bytes"]["observed"], 0);
    assert_eq!(db["load_one_minute_increase"]["observed"], 0.0);

    let mut without_cpu = after;
    without_cpu["hosts"][1]["reading"]["cpu_percent"] = Value::Null;
    fs::write(dir.join("after.json"), without_cpu.to_string()).unwrap();
    let ram_only = check_group(dir, &["--max-ram-increase-mib", "2"]);
    assert_eq!(ram_only.status.code(), Some(0), "{ram_only:?}");
}

#[test]
fn offline_group_health_check_keeps_inconclusive_hosts_and_exits_two_on_a_breach() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = group_report(&[
        gate_host("ops@web:22", Some(20), 3, 0.1),
        gate_host("ops@missing-cpu:22", Some(25), 3, 0.1),
        gate_host("ops@refused:22", Some(25), 3, 0.1),
        gate_host("ops@duplicate:22", Some(25), 3, 0.1),
        gate_host("ops@removed:22", Some(25), 3, 0.1),
    ]);
    let mut refused = gate_host("ops@refused:22", None, 3, 0.1);
    refused["status"] = json!("error");
    refused["reading"] = Value::Null;
    refused["error"] = json!("Exec refused");
    let after = group_report(&[
        gate_host("ops@web:22", Some(27), 3, 0.3),
        gate_host("ops@missing-cpu:22", None, 3, 0.1),
        refused,
        gate_host("ops@duplicate:22", Some(25), 3, 0.1),
        gate_host("ops@DUPLICATE:22", Some(30), 3, 0.1),
        gate_host("ops@added:22", Some(25), 3, 0.1),
    ]);
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();

    let inconclusive = check_group(dir, &["--max-cpu-increase-pp", "7"]);
    assert_eq!(inconclusive.status.code(), Some(1), "{inconclusive:?}");
    let report: Value = serde_json::from_slice(&inconclusive.stdout).unwrap();
    assert_eq!(report["outcome"], "inconclusive");
    let hosts = report["hosts"].as_array().unwrap();
    assert_eq!(hosts[0]["outcome"], "passed");
    assert_eq!(hosts[1]["status"], "compared");
    assert!(hosts[1]["checks"]["cpu_increase_percentage_points"]["observed"].is_null());
    assert_eq!(hosts[2]["current_error"], "Exec refused");
    assert_eq!(hosts[3]["status"], "ambiguous_endpoint");
    assert_eq!(hosts[4]["status"], "only_in_current");
    assert_eq!(hosts[5]["status"], "only_in_baseline");
    assert!(
        hosts[1..]
            .iter()
            .all(|host| host["outcome"] == "inconclusive")
    );

    let args = ["--max-load-increase", "0.199", "--output-file", "gate.json"];
    let exceeded = check_group(dir, &args);
    assert_eq!(exceeded.status.code(), Some(2), "{exceeded:?}");
    let reply: Value = serde_json::from_slice(&exceeded.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    let saved_text = fs::read_to_string(dir.join("gate.json")).unwrap();
    let saved: Value = serde_json::from_str(&saved_text).unwrap();
    assert_eq!(saved["outcome"], "exceeded");
    assert_eq!(
        saved["hosts"][0]["checks"]["load_one_minute_increase"]["outcome"],
        "exceeded"
    );
    assert_eq!(saved["hosts"][5]["outcome"], "inconclusive");
    assert_eq!(check_group(dir, &args).status.code(), Some(1));
    assert_eq!(
        fs::read_to_string(dir.join("gate.json")).unwrap(),
        saved_text
    );

    for flags in [
        &[][..],
        &["--max-load-increase", "0.0001"],
        &["--max-cpu-increase-pp", "101"],
        &["--max-ram-increase-mib", "18446744073709551615"],
        &["--max-cpu-increase-pp", "5", "--max-cpu-increase-pp", "10"],
    ] {
        let invalid = check_group(dir, flags);
        assert_eq!(invalid.status.code(), Some(1), "{flags:?}: {invalid:?}");
        assert!(invalid.stdout.is_empty(), "{flags:?}");
    }
}

#[test]
fn offline_group_health_comparison_preserves_numeric_deltas_and_host_outcomes() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut baseline_only = group_host("ops@retired:22", "Removed", 1024, 0.5);
    baseline_only["status"] = json!("error");
    baseline_only["reading"] = Value::Null;
    baseline_only["error"] = json!("Connection dropped");
    let mut baseline_web = group_host("ops@WEB:22", "Previous name", 2048, 0.75);
    baseline_web["reading"]["uptime_seconds"] = json!(10_000);
    let baseline = group_report(&[
        baseline_web,
        group_host("ops@db:22", "Old database", 1024, 0.25),
        baseline_only,
    ]);
    let mut current_web = group_host("ops@web:22", "New name", 3072, 0.5);
    current_web["pane_id"] = json!(99);
    current_web["reading"]["uptime_seconds"] = json!(0);
    current_web["reading"]["cpu_percent"] = Value::Null;
    let mut current_db = group_host("ops@db:22", "Database", 0, 0.0);
    current_db["status"] = json!("error");
    current_db["reading"] = Value::Null;
    current_db["error"] = json!("Exec refused");
    let current = group_report(&[
        current_web,
        current_db,
        group_host("ops@duplicate:22", "Duplicate one", 1024, 0.25),
        group_host("ops@DUPLICATE:22", "Duplicate two", 1024, 0.25),
        group_host("ops@added:22", "Added", 4096, 0.5),
    ]);
    fs::write(dir.join("before.json"), baseline.to_string()).unwrap();
    fs::write(dir.join("after.json"), current.to_string()).unwrap();

    let output = run(
        dir,
        "compare-ssh-group-health",
        &["before.json", "after.json"],
    );
    assert!(output.status.success(), "{:?}", output);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["kind"], "w11term-ssh-group-health-comparison");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(
        report["current"]["completed_at"],
        "2026-11-01T01:00:12.000-08:00"
    );
    let hosts = report["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 5);
    assert_eq!(hosts[0]["status"], "compared");
    assert_eq!(hosts[0]["name"], "New name");
    assert!(hosts[0]["cpu_delta_percent_points"].is_null());
    assert_eq!(hosts[0]["memory_used_delta_bytes"], 1024);
    assert_eq!(hosts[0]["load_one_minute_delta"], -0.25);
    assert_eq!(hosts[0]["uptime_delta_seconds"], -10_000);
    assert!(
        hosts[1..]
            .iter()
            .all(|host| host.get("uptime_delta_seconds").is_none())
    );
    assert_eq!(hosts[1]["status"], "reading_unavailable");
    assert_eq!(hosts[1]["current_error"], "Exec refused");
    assert_eq!(hosts[2]["status"], "ambiguous_endpoint");
    assert_eq!(hosts[2]["current_entries"], 2);
    assert_eq!(hosts[3]["status"], "only_in_current");
    assert_eq!(hosts[4]["status"], "only_in_baseline");
    assert_eq!(hosts[4]["baseline_error"], "Connection dropped");
}

#[test]
fn offline_group_health_markdown_saves_to_a_new_file_and_rejects_invalid_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let report = group_report(&[group_host("ops@web:22", "Sensitive <label>", 2048, 0.5)]);
    fs::write(dir.join("before.json"), report.to_string()).unwrap();
    fs::write(dir.join("after.json"), report.to_string()).unwrap();
    let args = [
        "before.json",
        "after.json",
        "--format",
        "markdown",
        "--output-file",
        "report.md",
    ];
    let output = run(dir, "compare-ssh-group-health", &args);
    assert!(output.status.success(), "{:?}", output);
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    let text = fs::read_to_string(dir.join("report.md")).unwrap();
    assert!(text.contains("# SSH group Health comparison"));
    assert!(text.contains("## ` Sensitive <label> · ops@web:22 `"));
    let local = DateTime::parse_from_rfc3339("2026-11-01T01:00:12.000-08:00")
        .unwrap()
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string();
    assert!(text.contains(&local));
    assert!(!run(dir, "compare-ssh-group-health", &args).status.success());
    assert_eq!(fs::read_to_string(dir.join("report.md")).unwrap(), text);

    let mut invalid = report;
    invalid["schema_version"] = json!(42);
    fs::write(dir.join("after.json"), invalid.to_string()).unwrap();
    let invalid_result = run(
        dir,
        "compare-ssh-group-health",
        &["before.json", "after.json", "--output-file", "invalid.json"],
    );
    assert!(!invalid_result.status.success());
    assert!(
        String::from_utf8_lossy(&invalid_result.stderr).contains("current group Health report")
    );
    assert!(!dir.join("invalid.json").exists());
}

fn check(directory: &Path, args: &[&str]) -> Output {
    run(directory, "check-ssh-health", args)
}

fn compare_history(directory: &Path, args: &[&str]) -> Output {
    run(directory, "compare-ssh-health-history", args)
}

fn check_history(directory: &Path, args: &[&str]) -> Output {
    run(directory, "check-ssh-health-history", args)
}

fn memory_report(sampled_at: &str, fields: &str) -> Value {
    json!({
        "kind": "w11term-ssh-process-memory",
        "schema_version": 1,
        "endpoint": { "host": "example.test", "user": "ops", "port": 2222 },
        "process": { "pid": 42, "start_time_ticks": 917 },
        "sampled_at": sampled_at,
        "stale": false,
        "reading": format!("w11term-health-process-memory-v1\n{fields}\nend\n"),
    })
}

fn memory_history(recording_seconds: u64, buckets: &[Value]) -> Value {
    json!({
        "kind": "w11term-ssh-process-memory-history",
        "schema_version": 1,
        "recording_seconds": recording_seconds,
        "bucket_seconds": 5,
        "buckets": buckets,
    })
}

fn memory_row<'a>(report: &'a Value, section: &str, metric: &str) -> &'a Value {
    let rows = &report["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["id"] == section)
        .unwrap()["rows"];
    rows.as_array()
        .unwrap()
        .iter()
        .find(|row| row["metric"] == metric)
        .unwrap()
}

fn check_process_memory(directory: &Path, flags: &[&str]) -> Output {
    let mut args = vec!["before.json", "after.json"];
    args.extend_from_slice(flags);
    run(directory, "check-ssh-process-memory", &args)
}

fn memory_check<'a>(report: &'a Value, metric: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["metric"] == metric)
        .unwrap()
}

#[test]
fn process_memory_history_distinguishes_peaks_gaps_and_group_changes() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let first = memory_report(
        "2026-11-01T01:59:58.123-07:00",
        "VmRSS\t1024\nPss\t0\ncgroup.path\tL2E=\ncgroup.memory.current\t100\ncgroup.memory.swap.current\t0",
    );
    let peak = memory_report(
        "2026-11-01T01:00:03.250-08:00",
        "VmRSS\t4096\nPss\t2048\ncgroup.path\tL2E=\ncgroup.memory.current\t300",
    );
    let last = memory_report(
        "2026-11-01T01:00:13.250-08:00",
        "VmRSS\t2048\ncgroup.path\tL2I=\ncgroup.memory.current\t200",
    );
    let history = memory_history(15, &[first.clone(), peak.clone(), Value::Null, last]);
    let summarize = |args: &[&str]| run(dir, "summarize-ssh-process-memory-history", args);
    let path = dir.join("history.json");
    fs::write(&path, history.to_string()).unwrap();
    let output = summarize(&["history.json"]);
    assert!(output.status.success(), "{output:?}");
    let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["buckets"][2], Value::Null);
    assert_eq!(summary["resident"]["measured_buckets"], 3);
    assert_eq!(summary["resident"]["first"]["bytes"], 1048576);
    assert_eq!(summary["resident"]["peak"]["bytes"], 4194304);
    assert_eq!(summary["resident"]["peak"]["seconds"], 5);
    assert_eq!(
        summary["resident"]["peak"]["sampled_at"],
        peak["sampled_at"]
    );
    assert_eq!(
        summary["resident"]["first"]["sampled_at"],
        first["sampled_at"]
    );
    assert_eq!(summary["resident"]["last"]["bytes"], 2097152);
    assert_eq!(summary["resident"]["last"]["seconds"], 15);
    assert_eq!(summary["proportional"]["first"]["bytes"], 0);
    assert_eq!(summary["proportional"]["measured_buckets"], 2);
    assert_eq!(summary["buckets"][3]["pss_bytes"], Value::Null);
    assert_eq!(summary["cgroups"][0]["path"]["base64"], "L2E=");
    assert_eq!(summary["cgroups"][0]["memory"]["peak"]["bytes"], 300);
    assert_eq!(summary["cgroups"][0]["swap"]["last"]["bytes"], 0);
    assert_eq!(summary["cgroups"][1]["path"]["text"], "/b");
    assert_eq!(summary["cgroups"][1]["memory"]["first"]["seconds"], 15);
    assert_eq!(summary["cgroups"][1]["swap"]["peak"], Value::Null);

    let markdown = summarize(&["history.json", "--format", "markdown"]);
    assert!(markdown.status.success(), "{markdown:?}");
    let text = String::from_utf8(markdown.stdout).unwrap();
    assert!(text.contains("Peak 4.0 MiB at +5 s") && text.contains("+10 s · No reading"));

    for (pointer, replacement) in [
        ("/recording_seconds", json!(16)),
        ("/recording_seconds", json!(5)),
        ("/buckets/3/process/start_time_ticks", json!(918)),
        ("/buckets/3/endpoint/host", json!("another.test")),
        ("/buckets/3/stale", json!(true)),
    ] {
        let mut invalid = history.clone();
        *invalid.pointer_mut(pointer).unwrap() = replacement;
        fs::write(&path, invalid.to_string()).unwrap();
        let output = summarize(&["history.json"]);
        assert_eq!(output.status.code(), Some(1), "{pointer}: {output:?}");
    }
}

#[test]
fn process_memory_history_comparison_preserves_coverage_and_exact_group_scope() {
    use w11term::ssh::health::process_memory::history::comparison::Comparison;

    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = memory_history(
        15,
        &[
            memory_report(
                "2026-11-01T01:59:58.123-07:00",
                "VmRSS\t1024\nPss\t0\ncgroup.path\tL2E=\ncgroup.memory.current\t100\ncgroup.memory.swap.current\t0",
            ),
            memory_report(
                "2026-11-01T01:00:03.250-08:00",
                "VmRSS\t4096\nPss\t2048\ncgroup.path\tL2E=\ncgroup.memory.current\t300",
            ),
            Value::Null,
            memory_report(
                "2026-11-01T01:00:13.250-08:00",
                "VmRSS\t2048\ncgroup.path\tL2f/\ncgroup.memory.current\t200",
            ),
        ],
    );
    let mut after = memory_history(
        10,
        &[
            memory_report(
                "2026-11-02T01:00:00.125-08:00",
                "VmRSS\t2048\ncgroup.path\tL2E=\ncgroup.memory.current\t120\ncgroup.memory.swap.current\t0",
            ),
            Value::Null,
            memory_report(
                "2026-11-02T01:00:10.125-08:00",
                "VmRSS\t3072\ncgroup.path\tL2f+\ncgroup.memory.current\t500",
            ),
        ],
    );
    for report in after["buckets"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|report| !report.is_null())
    {
        report["process"]["start_time_ticks"] = json!(918);
    }
    let before_path = dir.join("before.json");
    let after_path = dir.join("after.json");
    fs::write(&before_path, before.to_string()).unwrap();
    fs::write(&after_path, after.to_string()).unwrap();
    let compare = |args: &[&str]| run(dir, "compare-ssh-process-memory-histories", args);
    let parse = |result: Output| {
        assert!(result.status.success(), "{result:?}");
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let report = parse(compare(&["before.json", "after.json"]));
    assert_eq!(
        report["kind"],
        "w11term-ssh-process-memory-history-comparison"
    );
    assert_eq!(report["same_endpoint"], true);
    assert_eq!(report["same_recorded_identity"], false);
    assert_eq!(report["before"]["buckets"][2], Value::Null);
    assert_eq!(report["after"]["recording_seconds"], 10);
    let rss = &report["metrics"][0]["series"];
    assert_eq!(rss["measured_buckets"], json!([3, 2]));
    assert_eq!(
        rss["peak"]["before"]["sampled_at"],
        "2026-11-01T01:00:03.250-08:00"
    );
    assert_eq!(rss["peak"]["after"]["seconds"], 10);
    assert_eq!(
        rss["peak"]["delta"],
        json!({"unit": "bytes", "negative": true, "magnitude": 1048576})
    );
    assert_eq!(
        rss["last"]["delta"],
        json!({"unit": "bytes", "negative": false, "magnitude": 1048576})
    );
    assert_eq!(
        report["metrics"][1]["series"]["first"]["before"]["bytes"],
        0
    );
    assert_eq!(
        report["metrics"][1]["series"]["first"]["delta"],
        Value::Null
    );
    let groups = report["cgroups"].as_array().unwrap();
    let group = |key: &str| {
        groups
            .iter()
            .find(|group| group["path"]["base64"] == key)
            .unwrap()
    };
    assert_eq!(groups.len(), 3);
    assert_eq!(group("L2E=")["present"], json!([true, true]));
    assert_eq!(group("L2E=")["swap"]["peak"]["delta"]["magnitude"], 0);
    assert_eq!(group("L2f/")["path"]["text"], group("L2f+")["path"]["text"]);
    assert_eq!(group("L2f/")["present"], json!([true, false]));
    assert_eq!(group("L2f+")["present"], json!([false, true]));
    assert_eq!(group("L2f/")["memory"]["peak"]["delta"], Value::Null);
    let markdown = compare(&["before.json", "after.json", "--format", "markdown"]);
    assert!(markdown.status.success(), "{markdown:?}");
    let markdown = String::from_utf8(markdown.stdout).unwrap();
    assert!(markdown.contains("- **Before** ` before.json `"));
    assert!(markdown.contains("- **After** ` after.json `"));
    assert!(
        markdown
            .contains("Peak** · Before 4.0 MiB at +5 s · After 3.0 MiB at +10 s · Change −1.0 MiB")
    );

    for report in after["buckets"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|report| !report.is_null())
    {
        report["endpoint"]["host"] = json!("another.test");
    }
    fs::write(&after_path, after.to_string()).unwrap();
    let report = parse(compare(&["before.json", "after.json"]));
    assert_eq!(report["same_endpoint"], false);
    let equal_path: Vec<_> = report["cgroups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|group| group["path"]["base64"] == "L2E=")
        .collect();
    assert_eq!(equal_path.len(), 2);
    assert_eq!(equal_path[0]["present"], json!([true, false]));
    assert_eq!(equal_path[1]["present"], json!([false, true]));
    assert!(
        equal_path
            .iter()
            .all(|group| group["memory"]["peak"]["delta"].is_null())
    );

    let mut swapped = Comparison::open([&before_path, &after_path]).unwrap();
    swapped.swap();
    let mut json = Vec::new();
    swapped.write_json(&mut json).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&json).unwrap(),
        parse(compare(&["after.json", "before.json"]))
    );
}

#[test]
fn process_memory_history_budgets_track_the_peak_and_final_sample_independently() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = memory_history(
        10,
        &[
            memory_report(
                "2026-11-01T01:59:58.123-07:00",
                "VmRSS\t2048\nPss\t512\nVmSwap\t0",
            ),
            memory_report(
                "2026-11-01T01:00:03.250-08:00",
                "VmRSS\t4096\nPss\t2048\nVmSwap\t16",
            ),
            memory_report(
                "2026-11-01T01:00:08.250-08:00",
                "VmRSS\t3072\nPss\t1024\nVmSwap\t0",
            ),
        ],
    );
    let peak = memory_report(
        "2026-11-02T01:00:00.125-08:00",
        "VmRSS\t6144\nPss\t2048\nVmSwap\t0",
    );
    let ending = memory_report(
        "2026-11-02T01:00:05.125-08:00",
        "VmRSS\t2048\nPss\t1536\nVmSwap\t32",
    );
    let after_path = dir.join("after.json");
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(
        &after_path,
        memory_history(5, &[peak.clone(), ending.clone()]).to_string(),
    )
    .unwrap();
    let check = |flags: &[&str], expected_code| {
        let mut args = vec!["before.json", "after.json"];
        args.extend_from_slice(flags);
        let output = run(dir, "check-ssh-process-memory-histories", &args);
        assert_eq!(output.status.code(), Some(expected_code), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let all = check(
        &[
            "--max-rss-peak-increase-bytes",
            "2097152",
            "--max-rss-last-increase-bytes",
            "0",
            "--max-pss-peak-increase-bytes",
            "0",
            "--max-pss-last-increase-bytes",
            "524288",
            "--max-private-swap-peak-increase-bytes",
            "16384",
            "--max-private-swap-last-increase-bytes",
            "32768",
        ],
        0,
    );
    assert_eq!(all["kind"], "w11term-ssh-process-memory-history-check");
    assert_eq!(all["schema_version"], 1);
    assert_eq!(all["outcome"], "passed");
    assert_eq!(all["min_peak_samples"], Value::Null);
    assert_eq!(all["before"]["scheduled_buckets"], 3);
    assert_eq!(all["after"]["scheduled_buckets"], 2);
    assert_eq!(all["checks"][0]["before"]["required_buckets"], 3);
    assert_eq!(all["checks"][0]["after"]["required_buckets"], 2);
    assert_eq!(all["checks"][0]["before"]["sample"]["seconds"], 5);
    assert_eq!(
        all["checks"][0]["before"]["sample"]["sampled_at"],
        "2026-11-01T01:00:03.250-08:00"
    );
    assert_eq!(all["checks"][0]["observed_increase_bytes"], 2097152);
    assert_eq!(all["checks"][1]["observed_increase_bytes"], 0);
    assert_eq!(all["checks"][1]["before"]["sample"]["seconds"], 10);
    assert_eq!(all["checks"][4]["metric"], "private-swap");
    assert_eq!(all["checks"][4]["observed_increase_bytes"], 16384);
    assert_eq!(all["checks"][5]["before"]["sample"]["bytes"], 0);
    assert_eq!(all["checks"][5]["observed_increase_bytes"], 32768);

    let partial = memory_history(10, &[peak.clone(), Value::Null, ending]);
    fs::write(&after_path, partial.to_string()).unwrap();
    let thresholds = [
        "--max-rss-peak-increase-bytes",
        "2097151",
        "--max-rss-last-increase-bytes",
        "0",
    ];
    let inconclusive = check(&thresholds, 1);
    assert_eq!(inconclusive["outcome"], "inconclusive");
    assert_eq!(
        inconclusive["checks"][0]["reason"],
        "insufficient-peak-samples"
    );
    assert_eq!(inconclusive["checks"][0]["after"]["measured_buckets"], 2);
    assert_eq!(
        inconclusive["checks"][0]["observed_increase_bytes"],
        2097152
    );
    assert_eq!(inconclusive["checks"][1]["outcome"], "passed");
    assert_eq!(inconclusive["checks"][1]["after"]["sample"]["seconds"], 10);

    let mut options = thresholds.to_vec();
    options.extend(["--min-peak-samples", "2"]);
    let exceeded = check(&options, 2);
    assert_eq!(exceeded["outcome"], "exceeded");
    assert_eq!(exceeded["min_peak_samples"], 2);
    assert_eq!(exceeded["checks"][0]["after"]["required_buckets"], 2);
    assert_eq!(exceeded["checks"][0]["outcome"], "exceeded");

    let absent_final = memory_history(
        5,
        &[
            peak.clone(),
            memory_report("2026-11-02T01:00:05.125-08:00", "VmRSS\t2048"),
        ],
    );
    fs::write(&after_path, absent_final.to_string()).unwrap();
    let absent_counter = check(&["--max-pss-last-increase-bytes", "0"], 1);
    assert_eq!(absent_counter["checks"][0]["after"]["measured_buckets"], 1);
    assert_eq!(absent_counter["checks"][0]["after"]["sample"], Value::Null);
    assert_eq!(
        absent_counter["checks"][0]["reason"],
        "missing-final-sample"
    );

    fs::write(
        &after_path,
        memory_history(5, &[peak, Value::Null]).to_string(),
    )
    .unwrap();
    *options.last_mut().unwrap() = "1";
    let mixed = check(&options, 2);
    assert_eq!(mixed["checks"][0]["outcome"], "exceeded");
    assert_eq!(mixed["checks"][1]["reason"], "missing-final-sample");
    assert_eq!(mixed["checks"][1]["observed_increase_bytes"], Value::Null);
    for flags in [
        &[][..],
        &["--max-rss-peak-increase-bytes", "-1"][..],
        &[
            "--max-rss-peak-increase-bytes",
            "0",
            "--max-rss-peak-increase-bytes",
            "0",
        ][..],
        &[
            "--max-rss-peak-increase-bytes",
            "0",
            "--min-peak-samples",
            "25",
        ][..],
    ] {
        let mut args = vec!["before.json", "after.json"];
        args.extend_from_slice(flags);
        let invalid = run(dir, "check-ssh-process-memory-histories", &args);
        assert_eq!(invalid.status.code(), Some(1), "{invalid:?}");
        assert!(invalid.stdout.is_empty());
    }
}

#[test]
fn process_memory_history_archive_reopens_without_the_original_files() {
    use w11term::{diagnostic_history::Kind, ssh::health::saved::artifact_kind};

    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    fs::create_dir(dir.join("sources")).unwrap();
    let before = memory_history(
        10,
        &[
            memory_report(
                "2026-11-01T01:59:58.123456789-07:00",
                "VmRSS\t1024\nPss\t0\ncgroup.path\tL3dvcmtlcg==\ncgroup.memory.current\t100",
            ),
            Value::Null,
            memory_report("2026-11-01T01:00:08.500-08:00", "VmRSS\t4096"),
        ],
    );
    let after = memory_history(
        5,
        &[
            memory_report("2026-11-02T01:30:08.500-08:00", "VmRSS\t2048"),
            memory_report("2026-11-02T01:30:13.500-08:00", "VmRSS\t4096"),
        ],
    );
    let before_file = "sources/quiet baseline.json";
    let after_file = "sources/after.json";
    fs::write(dir.join(before_file), before.to_string()).unwrap();
    fs::write(dir.join(after_file), after.to_string()).unwrap();
    let compare = |args: &[&str]| run(dir, "compare-ssh-process-memory-histories", args);
    let expected = compare(&[before_file, after_file]);
    assert!(expected.status.success(), "{expected:?}");
    let expected_markdown = compare(&[before_file, after_file, "--format", "markdown"]);
    assert!(expected_markdown.status.success(), "{expected_markdown:?}");
    let expected_check = run(
        dir,
        "check-ssh-process-memory-histories",
        &[
            before_file,
            after_file,
            "--max-rss-last-increase-bytes",
            "0",
        ],
    );
    assert!(expected_check.status.success(), "{expected_check:?}");
    let conflict = compare(&[before_file, after_file, "--archive", "--format", "markdown"]);
    assert_eq!(conflict.status.code(), Some(1), "{conflict:?}");
    let archive_file = "portable memory comparison.json";
    let packed = compare(&[
        before_file,
        after_file,
        "--archive",
        "--output-file",
        archive_file,
    ]);
    assert!(packed.status.success(), "{packed:?}");
    let path = dir.join(archive_file);
    let bundle: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        artifact_kind(&path),
        Some(Kind::HealthProcessMemoryHistoryComparison)
    );
    assert_eq!(bundle["schema_version"], 1);
    assert_eq!(bundle["before"]["name"], "quiet baseline.json");
    assert_eq!(bundle["after"]["name"], "after.json");
    assert_eq!(bundle["before"]["history"], before);
    assert_eq!(bundle["after"]["history"], after);

    fs::rename(dir.join("sources"), dir.join("relocated")).unwrap();
    let reopened = compare(&[archive_file]);
    assert!(reopened.status.success(), "{reopened:?}");
    assert_eq!(reopened.stdout, expected.stdout);
    let reopened_markdown = compare(&[archive_file, "--format", "markdown"]);
    assert!(reopened_markdown.status.success(), "{reopened_markdown:?}");
    assert_eq!(reopened_markdown.stdout, expected_markdown.stdout);
    let checked = run(
        dir,
        "check-ssh-process-memory-histories",
        &[
            archive_file,
            "--max-rss-last-increase-bytes",
            "0",
            "--output-file",
            "budget.json",
        ],
    );
    assert!(checked.status.success(), "{checked:?}");
    assert_eq!(
        fs::read(dir.join("budget.json")).unwrap(),
        expected_check.stdout
    );
    let mut external = bundle.clone();
    external["before"]["name"] = json!(r"C:\private\quiet baseline.json");
    fs::write(&path, external.to_string()).unwrap();
    let repacked = compare(&[archive_file, "--archive"]);
    assert!(repacked.status.success(), "{repacked:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&repacked.stdout).unwrap(),
        bundle
    );

    for (pointer, invalid, error) in [
        (
            "/schema_version",
            json!(2),
            "Unsupported SSH process memory history comparison archive format",
        ),
        (
            "/after/history/bucket_seconds",
            json!(6),
            "embedded After memory history",
        ),
        (
            "/before/history/buckets/2/process/start_time_ticks",
            json!(777),
            "mixed process identities",
        ),
        (
            "/after/history/buckets/0/stale",
            json!(true),
            "stale readings",
        ),
        (
            "/before/name",
            json!("x".repeat(4097)),
            "Invalid memory history name",
        ),
    ] {
        let mut malformed = bundle.clone();
        *malformed.pointer_mut(pointer).unwrap() = invalid;
        fs::write(&path, malformed.to_string()).unwrap();
        let rejected = compare(&[archive_file]);
        assert_eq!(rejected.status.code(), Some(1), "{pointer}: {rejected:?}");
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains(error),
            "{pointer}: {rejected:?}"
        );
    }
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(7 * 1024 * 1024)
        .unwrap();
    assert_eq!(artifact_kind(&path), None);
    let oversized = compare(&[archive_file]);
    assert_eq!(oversized.status.code(), Some(1), "{oversized:?}");
    assert!(String::from_utf8_lossy(&oversized.stderr).contains("exceeds its file size limit"));
}

#[test]
fn process_memory_archive_keeps_both_readings_after_the_sources_move() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = memory_report(
        "2026-11-01T01:55:00.123-07:00",
        concat!(
            "VmRSS\t1024\nPss\t0\ncgroup.path\tL2dyb3VwL3//\n",
            "cgroup.memory.current\t100\ncgroup.memory.max\tmax",
        ),
    );
    let after = memory_report(
        "2026-11-01T01:02:00.500123456-08:00",
        concat!(
            "VmRSS\t2048\ncgroup.path\tL2dyb3VwL3//\n",
            "cgroup.memory.current\t101\ncgroup.memory.max\tmax",
        ),
    );
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let compare = |args: &[&str]| run(dir, "compare-ssh-process-memory", args);
    let expected = compare(&["before.json", "after.json"]);
    assert!(expected.status.success(), "{expected:?}");
    let budget = check_process_memory(dir, &["--max-rss-increase-bytes", "1048575"]);
    assert_eq!(budget.status.code(), Some(2), "{budget:?}");

    for flags in [
        &["before.json", "after.json", "--archive", "--changes-only"][..],
        &[
            "before.json",
            "after.json",
            "--archive",
            "--format",
            "markdown",
        ],
    ] {
        let result = compare(flags);
        assert_eq!(result.status.code(), Some(1), "{result:?}");
    }
    let packed = compare(&[
        "before.json",
        "after.json",
        "--archive",
        "--output-file",
        "memory comparison.json",
    ]);
    assert!(packed.status.success(), "{packed:?}");
    let archive_path = dir.join("memory comparison.json");
    let archive: Value = serde_json::from_slice(&fs::read(&archive_path).unwrap()).unwrap();
    assert_eq!(
        archive["kind"],
        "w11term-ssh-process-memory-comparison-archive"
    );
    assert_eq!(archive["schema_version"], 1);
    assert_eq!(archive["before"]["name"], "before.json");
    assert_eq!(archive["after"]["name"], "after.json");
    assert_eq!(archive["before"]["report"], before);
    assert_eq!(archive["after"]["report"], after);

    fs::rename(dir.join("before.json"), dir.join("before.moved")).unwrap();
    fs::rename(dir.join("after.json"), dir.join("after.moved")).unwrap();
    let restored = compare(&["memory comparison.json"]);
    assert!(restored.status.success(), "{restored:?}");
    assert_eq!(restored.stdout, expected.stdout);
    let rechecked = run(
        dir,
        "check-ssh-process-memory",
        &[
            "memory comparison.json",
            "--max-rss-increase-bytes",
            "1048575",
        ],
    );
    assert_eq!(rechecked.status.code(), Some(2), "{rechecked:?}");
    assert_eq!(rechecked.stdout, budget.stdout);
    let markdown = compare(&[
        "memory comparison.json",
        "--format",
        "markdown",
        "--changes-only",
    ]);
    assert!(markdown.status.success(), "{markdown:?}");
    let text = String::from_utf8(markdown.stdout).unwrap();
    assert!(text.contains("Change ` +1.0 MiB `") && !text.contains("Group memory hard limit"));
}

#[test]
fn process_memory_budgets_use_exact_bytes_and_hundredths_of_a_percentage_point() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = memory_report(
        "2026-11-01T01:55:00.123-07:00",
        concat!(
            "VmRSS\t4096\nPss\t1024\ncgroup.path\tL2dyb3VwL3//\n",
            "cgroup.memory.current\t0\ncgroup.memory.swap.current\t512\n",
            "cgroup.pressure.full\tavg10=0.17 avg60=0.00 avg300=0.00",
        ),
    );
    let mut after = memory_report(
        "2026-11-01T01:02:00.500-08:00",
        concat!(
            "VmRSS\t4097\nPss\t512\ncgroup.path\tL2dyb3VwL3//\n",
            "cgroup.memory.current\t1\ncgroup.memory.swap.current\t0\n",
            "cgroup.pressure.full\tavg10=0.29 avg60=10.00 avg300=20.00",
        ),
    );
    after["process"]["pid"] = json!(51);
    after["process"]["start_time_ticks"] = json!(1024);
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let passed = check_process_memory(
        dir,
        &[
            "--max-rss-increase-bytes",
            "1024",
            "--max-pss-increase-bytes",
            "0",
            "--max-cgroup-memory-increase-bytes",
            "1",
            "--max-cgroup-swap-increase-bytes",
            "0",
            "--max-cgroup-full-increase-pp",
            "0.12",
        ],
    );
    assert_eq!(passed.status.code(), Some(0), "{passed:?}");
    let passed: Value = serde_json::from_slice(&passed.stdout).unwrap();
    assert_eq!(passed["kind"], "w11term-ssh-process-memory-check");
    assert_eq!(passed["schema_version"], 1);
    assert_eq!(passed["outcome"], "passed");
    assert_eq!(passed["different_process"], true);
    assert_eq!(passed["before"]["sampled_at"], before["sampled_at"]);
    assert_eq!(passed["after"]["sampled_at"], after["sampled_at"]);
    assert_eq!(passed["before_cgroup_path"]["base64"], "L2dyb3VwL3//");
    assert_eq!(passed["before_cgroup_path"], passed["after_cgroup_path"]);
    assert_eq!(memory_check(&passed, "rss")["observed_increase"], 1024);
    assert_eq!(memory_check(&passed, "pss")["observed_increase"], 0);
    assert_eq!(memory_check(&passed, "cgroup-memory")["before"], 0);
    assert_eq!(
        memory_check(&passed, "cgroup-memory")["observed_increase"],
        1
    );
    assert_eq!(memory_check(&passed, "cgroup-swap")["observed_increase"], 0);
    let pressure = memory_check(&passed, "cgroup-full-pressure-10s");
    assert_eq!(pressure["unit"], "hundredths-of-a-percentage-point");
    assert_eq!(pressure["before"], 17);
    assert_eq!(pressure["after"], 29);
    assert_eq!(pressure["observed_increase"], 12);
    assert_eq!(pressure["maximum"], 12);

    let over = check_process_memory(
        dir,
        &[
            "--max-rss-increase-bytes",
            "1023",
            "--max-cgroup-full-increase-pp",
            "0.11",
            "--output-file",
            "budget.json",
        ],
    );
    assert_eq!(over.status.code(), Some(2), "{over:?}");
    let reply: Value = serde_json::from_slice(&over.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    let report: Value =
        serde_json::from_slice(&fs::read(dir.join("budget.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "exceeded");
    assert_eq!(memory_check(&report, "rss")["outcome"], "exceeded");
    assert_eq!(
        memory_check(&report, "cgroup-full-pressure-10s")["outcome"],
        "exceeded"
    );
}

#[test]
fn process_memory_budgets_distinguish_missing_stale_and_unmatched_scopes() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = memory_report(
        "2026-07-14T23:29:58.250-07:00",
        "VmRSS\t1024\nPss\t512\ncgroup.path\tL2E=\ncgroup.memory.current\t1",
    );
    let mut after = memory_report(
        "2026-07-14T23:30:01.000-07:00",
        "VmRSS\t2048\ncgroup.path\tL2I=\ncgroup.memory.current\t10240",
    );
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    let after_path = dir.join("after.json");
    fs::write(&after_path, after.to_string()).unwrap();
    let check = |limit, code| {
        let result = check_process_memory(
            dir,
            &[
                "--max-rss-increase-bytes",
                limit,
                "--max-pss-increase-bytes",
                "0",
                "--max-cgroup-memory-increase-bytes",
                "0",
            ],
        );
        assert_eq!(result.status.code(), Some(code), "{result:?}");
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };

    let incomplete = check("1048576", 1);
    assert_eq!(incomplete["outcome"], "inconclusive");
    assert_eq!(memory_check(&incomplete, "rss")["outcome"], "passed");
    let pss = memory_check(&incomplete, "pss");
    assert_eq!(pss["reason"], "missing-reading");
    assert!(pss["after"].is_null() && pss["observed_increase"].is_null());
    let group = memory_check(&incomplete, "cgroup-memory");
    assert_eq!(group["reason"], "different-cgroup-scope");
    assert_eq!(group["before"], 1);
    assert_eq!(group["after"], 10_240);
    assert!(group["observed_increase"].is_null());
    assert_eq!(incomplete["after_cgroup_path"]["text"], "/b");

    after["reading"] = json!(after["reading"].as_str().unwrap().replace("L2I=", "L2E="));
    after["endpoint"]["host"] = json!("other.example.test");
    fs::write(&after_path, after.to_string()).unwrap();
    let exceeded = check("1048575", 2);
    assert_eq!(exceeded["outcome"], "exceeded");
    assert_eq!(
        memory_check(&exceeded, "cgroup-memory")["reason"],
        "different-cgroup-scope"
    );
    assert_eq!(memory_check(&exceeded, "pss")["outcome"], "inconclusive");

    after["stale"] = json!(true);
    fs::write(&after_path, after.to_string()).unwrap();
    let stale = check("0", 1);
    assert_eq!(stale["outcome"], "inconclusive");
    for check in stale["checks"].as_array().unwrap() {
        assert_eq!(check["reason"], "stale-report");
        assert!(check["observed_increase"].is_null());
    }
    for flags in [
        &[][..],
        &["--max-rss-increase-bytes", "-1"],
        &["--max-rss-increase-bytes", "18446744073709551616"],
        &[
            "--max-rss-increase-bytes",
            "1",
            "--max-rss-increase-bytes",
            "2",
        ],
        &["--max-cgroup-full-increase-pp", "0.001"],
        &["--max-pss-increase-bytes"],
        &[
            "--max-rss-increase-bytes",
            "1",
            "--output-file",
            "before.json",
        ],
    ] {
        let result = check_process_memory(dir, flags);
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let error: Value = serde_json::from_slice(&result.stderr).unwrap();
        assert_eq!(error["ok"], false);
    }
    assert_eq!(
        fs::read_to_string(dir.join("before.json")).unwrap(),
        before.to_string()
    );
}

#[test]
fn process_memory_comparison_writes_exact_offline_json_with_scope_and_coverage() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = memory_report(
        "2026-11-01T01:55:00.123-07:00",
        concat!(
            "VmRSS\t10241\nRssAnon\t0\nPss\t512\n",
            "cgroup.path\tL2dyb3VwL3//\ncgroup.memory.current\t18446744073709551615\ncgroup.memory.max\tmax\n",
            "cgroup.event.oom\t0\ncgroup.pressure.some\tavg10=0.00 avg60=0.00 avg300=0.00\n",
            "cgroup.parent\t1\ncgroup.parent.memory.max\t8388608\ncgroup.parents\tpartial",
        ),
    );
    let mut after = memory_report(
        "2026-11-01T01:02:00.500123456-08:00",
        concat!(
            "VmRSS\t10242\nRssAnon\t0\n",
            "cgroup.path\tL2dyb3VwL3//\ncgroup.memory.current\t0\ncgroup.memory.max\t16777216\n",
            "cgroup.event.oom\t7\ncgroup.pressure.some\tavg10=1.25 avg60=0.00 avg300=0.00\n",
            "cgroup.parent\t1\ncgroup.parent.memory.max\t4194304\ncgroup.parents\tmount-root",
        ),
    );
    after["stale"] = json!(true);
    fs::write(dir.join("before memory.json"), before.to_string()).unwrap();
    let after_path = dir.join("after memory.json");
    fs::write(&after_path, after.to_string()).unwrap();
    let compare = || {
        let output = run(
            dir,
            "compare-ssh-process-memory",
            &["before memory.json", "after memory.json"],
        );
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };

    let report = compare();
    assert_eq!(report["kind"], "w11term-ssh-process-memory-comparison");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["before"]["name"], "before memory.json");
    assert_eq!(
        report["before"]["sampled_at"],
        "2026-11-01T01:55:00.123-07:00"
    );
    assert_eq!(
        report["after"]["sampled_at"],
        "2026-11-01T01:02:00.500123456-08:00"
    );
    assert_eq!(report["after"]["stale"], true);
    assert_eq!(report["after"]["endpoint"], after["endpoint"]);
    assert_eq!(report["after"]["process"], after["process"]);
    assert_eq!(report["different_process"], false);

    let resident = memory_row(&report, "resident", "VmRSS");
    assert_eq!(
        resident["before"],
        json!({"kind": "bytes", "value": 10_241 * 1024})
    );
    assert_eq!(
        resident["delta"],
        json!({"unit": "bytes", "negative": false, "magnitude": 1024})
    );
    assert_eq!(resident["changed"], true);
    assert_eq!(
        memory_row(&report, "resident", "RssAnon")["before"]["value"],
        0
    );
    let proportional = memory_row(&report, "proportional", "Pss");
    assert!(proportional["after"].is_null() && proportional["delta"].is_null());
    let usage = memory_row(&report, "cgroup", "memory.current");
    assert_eq!(usage["before"]["value"], u64::MAX);
    assert_eq!(
        usage["delta"],
        json!({"unit": "bytes", "negative": true, "magnitude": u64::MAX})
    );
    assert_eq!(
        memory_row(&report, "cgroup", "path")["after"]["path"]["base64"],
        "L2dyb3VwL3//"
    );
    assert_eq!(
        memory_row(&report, "cgroup", "memory.max")["before"]["kind"],
        "unlimited"
    );
    let parent_limit = memory_row(&report, "cgroup-parents", "memory.max");
    assert_eq!(parent_limit["cgroup_path"]["base64"], "L2dyb3Vw");
    assert_eq!(parent_limit["delta"]["magnitude"], 4_194_304);
    assert_eq!(
        memory_row(&report, "cgroup-pressure", "some.avg10")["delta"],
        json!({"unit": "percentage-points", "value": 1.25})
    );
    let events = memory_row(&report, "cgroup-events", "oom");
    assert_eq!(events["after"], json!({"kind": "count", "value": 7}));
    assert!(events["delta"].is_null());

    after["endpoint"]["host"] = json!("other.example.test");
    fs::write(&after_path, after.to_string()).unwrap();
    let report = compare();
    assert_eq!(report["different_process"], true);
    assert_eq!(
        memory_row(&report, "resident", "VmRSS")["delta"]["magnitude"],
        1024
    );
    assert!(memory_row(&report, "cgroup", "memory.current")["delta"].is_null());
    assert!(memory_row(&report, "cgroup-parents", "memory.max")["delta"].is_null());
}

#[test]
fn process_memory_comparison_filters_both_formats_and_preserves_input_files() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = memory_report(
        "2026-07-14T23:29:58.250-07:00",
        "VmRSS\t1024\nRssAnon\t0\nPss\t512",
    );
    let after = memory_report("2026-07-14T23:30:01.000-07:00", "VmRSS\t2048\nRssAnon\t0");
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let compare = |args: &[&str]| run(dir, "compare-ssh-process-memory", args);
    let json_report = compare(&["before.json", "after.json", "--changes-only"]);
    assert!(json_report.status.success(), "{json_report:?}");
    let json_report: Value = serde_json::from_slice(&json_report.stdout).unwrap();
    assert_eq!(
        json_report["sections"][0]["rows"].as_array().unwrap().len(),
        1
    );
    assert_eq!(json_report["sections"][0]["rows"][0]["metric"], "VmRSS");

    let markdown = compare(&[
        "before.json",
        "after.json",
        "--format",
        "markdown",
        "--changes-only",
        "--output-file",
        "diff.md",
    ]);
    assert!(markdown.status.success(), "{markdown:?}");
    let reply: Value = serde_json::from_slice(&markdown.stdout).unwrap();
    assert!(reply["ok"].as_bool().unwrap());
    let text = fs::read_to_string(reply["result"]["path"].as_str().unwrap()).unwrap();
    let local = DateTime::parse_from_rfc3339(before["sampled_at"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string();
    assert!(text.contains(&format!("Sampled {local}")));
    assert!(text.contains("Change ` +1.0 MiB `"));
    assert!(text.contains("After ` Unavailable `"));
    assert!(!text.contains("Anonymous RSS"));
    for flags in [
        &["before.json"][..],
        &["before.json", "after.json", "--format", "csv"],
        &[
            "before.json",
            "after.json",
            "--changes-only",
            "--changes-only",
        ],
        &["before.json", "after.json", "--output-file", "before.json"],
    ] {
        let output = compare(flags);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
    }
    assert_eq!(
        fs::read_to_string(dir.join("before.json")).unwrap(),
        before.to_string()
    );
}

#[test]
fn packs_and_restores_only_matching_checked_oom_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut health = history(
        22,
        [
            "2026-11-01T01:59:58.002-07:00",
            "2026-11-01T01:00:03.250-08:00",
        ],
        [history_peaks(1, 0, 1), history_peaks(2, 0, 1)],
    );
    let boot = "9bad41f738254cc5b7e928eba53a1616";
    health["boot_id"] = json!("9bad41f7-3825-4cc5-b7e9-28eba53a1616");
    health["endpoint"]["host"] = json!("Case.Example");
    health["buckets"][23]["oom_increase"] = json!({
        "kills": 2,
        "from": "2026-11-01T01:59:58.002-07:00",
        "observed_at": "2026-11-01T01:00:03.250-08:00"
    });
    let original_history = serde_json::to_string_pretty(&health).unwrap() + "\n";
    let journal_header = format!(
        "w11term SSH log snapshot\r\nSSH dev@case.example:2222\r\nKernel journal\r\n\
         Journal boot · {boot}\r\nFrom 2026-11-01T08:59:58+00:00 · Before 2026-11-01T09:00:04+00:00\r\n\
         Original log timestamps\r\n\r\n"
    );
    let journal = format!(
        "{journal_header}\
         2026-11-01T09:00:00+0000 host kernel: oom-kill:constraint=CONSTRAINT_MEMCG,nodemask=(null),oom_memcg=/builders,task_memcg=/builders/compile,task=cc (stage),pid=891,uid=1000\r\n\
         2026-11-01T09:00:00+0000 host kernel: Memory cgroup out of memory: Killed process 891 (cc (stage)) total-vm:8192kB, anon-rss:512kB, file-rss:16kB, shmem-rss:0kB, UID:1000\r\n\
         2026-11-01T09:00:01+0000 kernel: oom_reaper: reaped process 891 (cc (stage))\r\n\
         2026-11-01T09:00:01+0000 kernel: oom-kill:constraint=CONSTRAINT_NONE,global_oom,task_memcg=/wrong,task=mémoire,pid=902,uid=0\r\n\
         2026-11-01T09:00:03+0000 kernel: Out of memory (oom_kill_allocating_task): Killed process 902 (mémoire)\r\n\
         2026-11-01T09:00:03+0000 service: Out of memory: Killed process 903 (decoy)\r\n\
         2026-11-01T09:00:03+0000 kernel: Killed process 904 (legacy) total-vm:256kB, anon-rss:12kB, file-rss:0kB\r\n"
    );
    fs::write(dir.join("Health history.json"), &original_history).unwrap();
    fs::write(dir.join("kernel.txt"), &journal).unwrap();
    let pack_args = [
        "Health history.json",
        "kernel.txt",
        "--output-file",
        "incident.w11oom",
    ];
    let command = |verb, args, expected_code| {
        let output = run(dir, verb, args);
        assert_eq!(output.status.code(), Some(expected_code), "{:?}", output);
        if expected_code == 0 {
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        } else {
            serde_json::from_slice::<Value>(&output.stderr).unwrap()
        }
    };
    let packed = command("pack-ssh-oom-evidence", &pack_args, 0);
    let original_bundle = fs::read(dir.join("incident.w11oom")).unwrap();
    assert_eq!(packed["result"]["evidence"]["oom_increase"]["kills"], 2);
    assert_eq!(packed["result"]["evidence"]["boot_id"], boot);
    let summary = command("summarize-ssh-oom-evidence", &["incident.w11oom"], 0);
    assert_eq!(summary["result"]["evidence"], packed["result"]["evidence"]);
    let journal_summary = &summary["result"]["journal"];
    assert_eq!(journal_summary["recognized_kill_records"], 3);
    assert_eq!(journal_summary["omitted_records"], 0);
    assert_eq!(journal_summary["oversized_lines"], 0);
    let victims = journal_summary["victims"].as_array().unwrap();
    assert_eq!(victims.len(), 3);
    assert_eq!(victims[0]["line"], 2);
    assert_eq!(victims[0]["scope"], "memory_cgroup");
    assert_eq!(victims[0]["pid"], 891);
    assert_eq!(victims[0]["task"], "cc (stage)");
    assert_eq!(victims[0]["uid"], 1000);
    assert_eq!(victims[0]["rss_bytes"], 528 * 1024);
    assert_eq!(victims[0]["limit_cgroup"], "/builders");
    assert_eq!(victims[0]["task_cgroup"], "/builders/compile");
    let timestamp =
        DateTime::parse_from_rfc3339(victims[0]["timestamp"].as_str().unwrap()).unwrap();
    let source_time = DateTime::parse_from_rfc3339("2026-11-01T09:00:00Z").unwrap();
    assert_eq!(timestamp, source_time);
    assert_eq!(
        *timestamp.offset(),
        *source_time.with_timezone(&Local).offset()
    );
    assert_eq!(victims[1]["line"], 5);
    assert_eq!(victims[1]["scope"], "kernel");
    assert_eq!(victims[1]["task"], "mémoire");
    assert!(victims[1]["task_cgroup"].is_null());
    assert_eq!(victims[2]["line"], 7);
    assert_eq!(victims[2]["scope"], "unspecified");
    assert!(victims[2]["rss_bytes"].is_null());
    let (_, staged) = w11term::ssh::health::saved::history::oom_bundle::inspect(
        &dir.join("incident.w11oom"),
        &w11term::sftp::TransferCancel::default(),
    )
    .unwrap();
    let staged_path = staged.path();
    assert_eq!(staged.seconds_before_latest_interval, 0);
    assert_eq!(fs::read(&staged_path).unwrap(), journal.as_bytes());
    drop(staged);
    assert!(!staged_path.exists());
    command("pack-ssh-oom-evidence", &pack_args, 1);
    assert_eq!(
        fs::read(dir.join("incident.w11oom")).unwrap(),
        original_bundle
    );
    let restored = command(
        "unpack-ssh-oom-evidence",
        &["incident.w11oom", "--output-dir", "restored"],
        0,
    );
    assert_eq!(restored["result"]["evidence"], packed["result"]["evidence"]);
    assert_eq!(
        fs::read(dir.join("restored/health.json")).unwrap(),
        original_history.as_bytes()
    );
    assert_eq!(
        fs::read(dir.join("restored/kernel.txt")).unwrap(),
        journal.as_bytes()
    );
    command(
        "unpack-ssh-oom-evidence",
        &["incident.w11oom", "--output-dir", "restored"],
        1,
    );

    for (modified, expected) in [
        (journal.replace("dev@", "Dev@"), "endpoint does not match"),
        (
            journal.replace(boot, "9bad41f738254cc5b7e928eba53a1617"),
            "boot does not match",
        ),
        (
            journal.replace("09:00:04", "09:00:05"),
            "range does not match",
        ),
        (
            journal.replace("Kernel journal", "System journal"),
            "Choose a kernel journal",
        ),
    ] {
        fs::write(dir.join("kernel.txt"), modified).unwrap();
        let reply = command(
            "pack-ssh-oom-evidence",
            &[
                "Health history.json",
                "kernel.txt",
                "--output-file",
                "invalid.w11oom",
            ],
            1,
        );
        assert!(
            reply["error"].as_str().unwrap().contains(expected),
            "{reply}"
        );
        assert!(!dir.join("invalid.w11oom").exists());
    }
    let mut corrupt = original_bundle.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    for (data, expected) in [
        (&corrupt[..], "kernel journal checksum does not match"),
        (
            &original_bundle[..original_bundle.len() - 1],
            "length does not match",
        ),
    ] {
        fs::write(dir.join("corrupt.w11oom"), data).unwrap();
        let reply = command(
            "unpack-ssh-oom-evidence",
            &["corrupt.w11oom", "--output-dir", "invalid"],
            1,
        );
        assert!(
            reply["error"].as_str().unwrap().contains(expected),
            "{reply}"
        );
        assert!(!dir.join("invalid").exists());
        let reply = command("summarize-ssh-oom-evidence", &["corrupt.w11oom"], 1);
        assert!(reply["error"].as_str().unwrap().contains(expected));
    }

    let bare_kill = "kernel: Out of memory: Killed process 891 (fixture)";
    let oversized = "x".repeat(w11term::ssh::health::log_snapshot::text::LINE_LIMIT);
    let repeated = format!("{bare_kill}\n").repeat(66);
    let large_journal = format!("{journal_header}{bare_kill} {oversized}\n{repeated}");
    fs::write(dir.join("large.txt"), large_journal).unwrap();
    command(
        "pack-ssh-oom-evidence",
        &[
            "Health history.json",
            "large.txt",
            "--output-file",
            "large.w11oom",
        ],
        0,
    );
    let bounded = command("summarize-ssh-oom-evidence", &["large.w11oom"], 0);
    let summarized = &bounded["result"]["journal"];
    assert_eq!(summarized["recognized_kill_records"], 66);
    assert_eq!(summarized["oversized_lines"], 1);
    assert_eq!(summarized["omitted_records"], 2);
    assert_eq!(summarized["victims"].as_array().unwrap().len(), 64);
    assert_eq!(summarized["victims"][0]["line"], 2);
    assert!(summarized["victims"][0]["timestamp"].is_null());

    health["buckets"][23]["oom_increase"]["kills"] = json!(4);
    fs::write(dir.join("after.json"), serde_json::to_vec(&health).unwrap()).unwrap();
    let after = format!(
        "{journal_header}\
         kernel: unrelated message\n\
         kernel: memory: usage 4096kB, limit 4096kB, failcnt 17\n\
         kernel: memory+swap: usage 8192kB, limit 12288kB, failcnt 4\n\
         kernel: kmem: usage 8kB, limit 32kB, failcnt 0\n\
         kernel: Memory cgroup stats for /builders:\n\
         kernel: Tasks state (memory values in pages):\n\
         kernel: oom-kill:constraint=CONSTRAINT_MEMCG,oom_memcg=/builders,task_memcg=/builders/compile,task=cc (stage),pid=989,uid=1000\n\
         kernel: Memory cgroup out of memory: Killed process 989 (cc (stage)) total-vm:8192kB, anon-rss:2048kB, file-rss:0kB, shmem-rss:0kB\n\
         kernel: memory: usage 4192kB, limit 5192kB, failcnt 18\n\
         kernel: Memory cgroup stats for /unrelated:\n\
         kernel: oom-kill:constraint=CONSTRAINT_MEMCG,oom_memcg=/test,task_memcg=/test,task=cc (stage),pid=990,uid=1000\n\
         kernel: Memory cgroup out of memory: Killed process 990 (cc (stage))\n"
    );
    fs::write(dir.join("after.txt"), after).unwrap();
    command(
        "pack-ssh-oom-evidence",
        &["after.json", "after.txt", "--output-file", "after.w11oom"],
        0,
    );
    let comparison = command(
        "compare-ssh-oom-evidence",
        &["incident.w11oom", "after.w11oom"],
        0,
    );
    let result = &comparison["result"];
    assert_eq!(result["before"]["evidence"]["oom_increase"]["kills"], 2);
    assert_eq!(result["after"]["evidence"]["oom_increase"]["kills"], 4);
    assert_eq!(result["before"]["journal"]["recognized_kill_records"], 3);
    assert_eq!(result["after"]["journal"]["recognized_kill_records"], 2);
    assert_eq!(result["groups_complete"], true);
    let groups = result["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 4);
    let recurring = groups.last().unwrap(); // Count changes rank before unchanged groups.
    assert_eq!(recurring["victim"]["task"], "cc (stage)");
    assert_eq!(recurring["victim"]["limit_cgroup"], "/builders");
    assert_eq!(
        recurring["before"],
        json!({"records": 1, "first_line": 2, "peak_rss_bytes": 528 * 1024})
    );
    assert_eq!(recurring["after"]["records"], 1);
    assert_eq!(recurring["after"]["first_line"], 8);
    assert_eq!(recurring["after"]["peak_rss_bytes"], 2 * 1024 * 1024);
    let limits = json!([
        {"resource": "memory", "line": 2, "usage_bytes": 4_194_304, "limit_bytes": 4_194_304, "failcnt": 17},
        {"resource": "memory_and_swap", "line": 3, "usage_bytes": 8_388_608, "limit_bytes": 12_582_912, "failcnt": 4},
        {"resource": "kernel_memory", "line": 4, "usage_bytes": 8192, "limit_bytes": 32768, "failcnt": 0}
    ]);
    assert_eq!(recurring["after"]["cgroup_limits"], limits);
    let after_summary = command("summarize-ssh-oom-evidence", &["after.w11oom"], 0);
    assert_eq!(
        after_summary["result"]["journal"]["victims"][0]["cgroup_limits"],
        limits
    );
    let changed_cgroup = groups
        .iter()
        .find(|group| group["victim"]["limit_cgroup"] == "/test")
        .unwrap();
    assert_eq!(changed_cgroup["before"]["records"], 0);
    assert_eq!(changed_cgroup["after"]["first_line"], 12);
    assert!(changed_cgroup["after"].get("cgroup_limits").is_none());

    let limited = command(
        "compare-ssh-oom-evidence",
        &["large.w11oom", "after.w11oom"],
        0,
    );
    assert_eq!(limited["result"]["groups_complete"], false);
    assert_eq!(
        limited["result"]["before"]["journal"]["recognized_kill_records"],
        66
    );
    let repeated_group = limited["result"]["groups"]
        .as_array()
        .unwrap()
        .first()
        .unwrap();
    assert_eq!(repeated_group["victim"]["task"], "fixture");
    assert_eq!(repeated_group["before"]["records"], 66);
    assert_eq!(limited["result"]["ungrouped_before_records"], 0);

    let mut many = journal_header.clone();
    for number in 0..257 {
        use std::fmt::Write as _;
        writeln!(
            many,
            "kernel: Out of memory: Killed process 891 (task{number})"
        )
        .unwrap();
    }
    many.push_str("kernel: Out of memory: Killed process 892 (task0)\n");
    fs::write(dir.join("many.txt"), many).unwrap();
    command(
        "pack-ssh-oom-evidence",
        &["after.json", "many.txt", "--output-file", "many.w11oom"],
        0,
    );
    let capped = command(
        "compare-ssh-oom-evidence",
        &["many.w11oom", "after.w11oom"],
        0,
    );
    let capped = &capped["result"];
    assert_eq!(capped["groups_complete"], false);
    assert_eq!(capped["ungrouped_before_records"], 1);
    assert_eq!(capped["ungrouped_after_records"], 0);
    let retained = capped["groups"].as_array().unwrap();
    assert_eq!(retained.len(), 258);
    assert_eq!(retained[0]["victim"]["task"], "task0");
    assert_eq!(retained[0]["before"]["records"], 2);
    let rejected = command(
        "compare-ssh-oom-evidence",
        &["incident.w11oom", "corrupt.w11oom"],
        1,
    );
    assert!(
        rejected["error"]
            .as_str()
            .unwrap()
            .contains("Opening After OOM evidence")
    );
}

#[test]
fn compares_oom_evidence_per_capture_across_boots_and_archives() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let peaks = || [history_peaks(10, 0, 1), history_peaks(20, 0, 1)];
    let mut before = history(
        21,
        ["2026-11-01T01:59:56-07:00", "2026-11-01T01:00:06-08:00"],
        peaks(),
    );
    before["boot_id"] = json!("9bad41f7-3825-4cc5-b7e9-28eba53a1616");
    before["buckets"][21]["oom_kills_since_boot"] = json!(9);
    before["buckets"][23]["oom_kills_since_boot"] = json!(9);
    let mut after = history(
        22,
        ["2026-11-01T01:00:40-08:00", "2026-11-01T01:00:45-08:00"],
        peaks(),
    );
    after["boot_id"] = json!("9bad41f7-3825-4cc5-b7e9-28eba53a1617");
    after["buckets"][22]["oom_kills_since_boot"] = json!(21);
    after["buckets"][23]["oom_kills_since_boot"] = json!(24);
    after["buckets"][23]["oom_increase"] = json!({
        "kills": 3, "from": "2026-11-01T01:00:40.000-08:00",
        "observed_at": "2026-11-01T01:00:45.000-08:00",
    });
    fs::write(dir.join("before.json"), before.to_string()).unwrap();
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let loaded = |args| {
        let output = compare_history(dir, args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let report = loaded(&["before.json", "after.json", "--changes-only"]);
    assert_eq!(report["same_boot"], false);
    let before_summary = &report["before"]["oom"];
    let after_summary = &report["after"]["oom"];
    assert_eq!(before_summary["observed_kills"], 0);
    assert_eq!(before_summary["sample_span_milliseconds"], 10_000);
    assert_eq!(after_summary["observed_kills"], 3);
    assert_eq!(after_summary["sample_span_milliseconds"], 5_000);
    assert_eq!(
        after_summary["last_increase"],
        after["buckets"][23]["oom_increase"]
    );
    let markdown = compare_history(dir, &["before.json", "after.json", "--format", "markdown"]);
    assert!(markdown.status.success());
    let markdown = String::from_utf8(markdown.stdout).unwrap();
    let (baseline, candidate) = markdown.split_once("- After ·").unwrap();
    assert!(baseline.contains("Kernel OOM kills during retained samples 0"));
    assert!(candidate.contains("Kernel OOM kills during retained samples 3"));
    assert!(candidate.contains("Last recorded OOM increase 3"));

    after["buckets"][23]
        .as_object_mut()
        .unwrap()
        .remove("oom_kills_since_boot");
    fs::write(dir.join("after.json"), after.to_string()).unwrap();
    let archive = compare_history(
        dir,
        &[
            "before.json",
            "after.json",
            "--archive",
            "--output-file",
            "pair.json",
        ],
    );
    assert!(
        archive.status.success(),
        "{}",
        String::from_utf8_lossy(&archive.stderr)
    );
    fs::remove_file(dir.join("after.json")).unwrap();
    let reopened = loaded(&["pair.json"]);
    assert_eq!(reopened["before"]["oom"], *before_summary);
    let older = &reopened["after"]["oom"];
    assert!(older["observed_kills"].is_null());
    assert_eq!(older["reason"], "missing-boundary-counter");
    assert_eq!(older["last_increase"], after_summary["last_increase"]);
}

#[test]
fn checks_oom_kill_budgets_with_cumulative_counter_coverage() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let mut captured = history(
        21,
        ["2026-11-01T01:59:56-07:00", "2026-11-01T01:00:06-08:00"],
        [history_peaks(10, 0, 1), history_peaks(20, 0, 1)],
    );
    captured["boot_id"] = json!("9bad41f7-3825-4cc5-b7e9-28eba53a1616");
    captured["buckets"][21]["oom_kills_since_boot"] = json!(0);
    captured["buckets"][23]["oom_kills_since_boot"] = json!(0);
    let check = |history: &Value, flags: &[&str], code| {
        fs::write(dir.join("history.json"), history.to_string()).unwrap();
        let args = [&["history.json"][..], flags].concat();
        let output = run(dir, "check-ssh-health-oom", &args);
        assert_eq!(
            output.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        if flags.contains(&"--output-file") {
            assert_eq!(reply["ok"], true);
            serde_json::from_slice::<Value>(&fs::read(dir.join("report.json")).unwrap()).unwrap()
        } else {
            reply
        }
    };
    let report = check(&captured, &["--max-kills", "0"], 0);
    assert_eq!(report["kind"], "w11term-ssh-health-oom-check");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["observed_kills"], 0);
    assert_eq!(report["outcome"], "passed");
    assert_eq!(
        report["first_sample"]["sampled_at"],
        "2026-11-01T01:59:56.000-07:00"
    );
    assert_eq!(
        report["last_sample"]["sampled_at"],
        "2026-11-01T01:00:06.000-08:00"
    );

    captured["buckets"][23]["oom_kills_since_boot"] = json!(2);
    let report = check(
        &captured,
        &["--max-kills", "1", "--output-file", "report.json"],
        2,
    );
    assert_eq!(report["outcome"], "exceeded");
    assert_eq!(report["maximum_kills"], 1);
    assert_eq!(report["observed_kills"], 2);
    assert_eq!(
        check(&captured, &["--max-kills", "2"], 0)["outcome"],
        "passed"
    );

    let assert_inconclusive = |changed: &Value, reason| {
        let report = check(changed, &["--max-kills", "0"], 1);
        assert_eq!(report["outcome"], "inconclusive");
        assert_eq!(report["reason"], reason);
        assert!(report["observed_kills"].is_null());
    };
    let mut changed = captured.clone();
    changed["stale"] = json!(true);
    assert_inconclusive(&changed, "stale-history");
    changed = captured.clone();
    changed.as_object_mut().unwrap().remove("boot_id");
    assert_inconclusive(&changed, "missing-boot-id");
    changed = captured.clone();
    changed["buckets"][21]["oom_kills_since_boot"] = json!(3);
    assert_inconclusive(&changed, "counter-regressed");
    changed = captured.clone();
    changed["buckets"][22]["last_sampled_at"] = json!("2026-11-01T01:00:01-08:00");
    changed["buckets"][22]["peaks"] = history_peaks(15, 0, 1);
    changed["buckets"][22]["oom_kills_since_boot"] = json!(3);
    assert_inconclusive(&changed, "counter-regressed");
    changed["buckets"][21]["last_sampled_at"] = changed["sampled_at"].clone();
    assert_inconclusive(&changed, "invalid-sample-order");
    changed = captured;
    for index in [21, 23] {
        changed["buckets"][index]
            .as_object_mut()
            .unwrap()
            .remove("oom_kills_since_boot");
        assert_inconclusive(&changed, "missing-boundary-counter");
    }
    changed["buckets"][21]["last_sampled_at"] = Value::Null;
    changed["buckets"][21]["peaks"] = Value::Null;
    assert_inconclusive(&changed, "insufficient-samples");
}

#[test]
fn rejects_invalid_oom_budget_arguments_before_opening_the_history() {
    let directory = tempfile::tempdir().unwrap();
    for (flags, message) in [
        (&[][..], "Specify --max-kills"),
        (&["--max-kills"], "requires a value"),
        (&["--max-kills", "-1"], "requires a nonnegative integer"),
        (&["--max-kills", "1.5"], "requires a nonnegative integer"),
        (&["--max-kills", "1", "--max-kills", "0"], "only once"),
        (&["extra.json", "--max-kills", "1"], "unknown option"),
    ] {
        let args = [&["missing.json"][..], flags].concat();
        let output = run(directory.path(), "check-ssh-health-oom", &args);
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{stderr}");
    }
}

#[test]
fn checks_saved_process_storage_peaks_with_directional_coverage() {
    use std::{num::NonZeroU32, time::Duration};
    use w11term::ssh::health::process_io::{
        StorageInterval,
        history::{Observation, Report, Status},
    };

    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let old = DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap();
    let new = DateTime::parse_from_rfc3339("2026-11-01T01:00:08-08:00").unwrap();
    let sample = |time, elapsed_ms, read, write| {
        Some(Observation::new(
            time,
            StorageInterval {
                elapsed: Duration::from_millis(elapsed_ms),
                read,
                write,
            },
        ))
    };
    let mut before = std::array::from_fn(|_| None);
    before[19] = sample(old, 5000, Some(0), Some(8192));
    before[21] = sample(old, 5000, Some(1024), None);
    before[23] = sample(new, 5000, Some(1024), Some(4096));
    Report::new(
        ("before.example", "dev", 22),
        (NonZeroU32::new(42).unwrap(), 700),
        new,
        Status::Paused,
        before,
    )
    .write(fs::File::create(dir.join("before file.json")).unwrap())
    .unwrap();
    let mut after = std::array::from_fn(|_| None);
    after[18] = sample(old, 5000, Some(0), None);
    after[21] = sample(old, 5125, Some(4096), Some(0));
    after[23] = sample(new, 5000, Some(2048), None);
    Report::new(
        ("after.example", "runner", 2222),
        (NonZeroU32::new(43).unwrap(), 800),
        new,
        Status::Stopped,
        after,
    )
    .write(fs::File::create(dir.join("after.json")).unwrap())
    .unwrap();

    let check = |flags: &[&str], code| {
        let mut args = vec!["before file.json", "after.json"];
        args.extend_from_slice(flags);
        let result = run(dir, "check-ssh-process-storage-history", &args);
        assert_eq!(
            result.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let passed = check(&["--max-read-peak-increase-bps", "3072"], 0);
    assert_eq!(passed["kind"], "w11term-ssh-process-storage-history-check");
    assert_eq!(passed["schema_version"], 1);
    assert_eq!(passed["bucket_count"], 24);
    assert_eq!(passed["outcome"], "passed");
    assert_eq!(passed["before"]["endpoint"]["host"], "before.example");
    assert_eq!(passed["after"]["endpoint"]["port"], 2222);
    assert_eq!(passed["after"]["process"]["start_time_ticks"], 800);
    assert_eq!(passed["after"]["status"], "stopped");
    let read = &passed["checks"][0];
    assert_eq!(read["direction"], "read");
    assert_eq!(read["before"]["measured_buckets"], 3);
    assert_eq!(read["before"]["peak"]["seconds_before_latest_interval"], 0);
    assert_eq!(read["after"]["measured_buckets"], 3);
    assert_eq!(read["after"]["peak"]["seconds_before_latest_interval"], 10);
    assert_eq!(read["after"]["peak"]["interval_seconds"], 5.125);
    assert_eq!(read["after"]["peak"]["bytes_per_second"], 4096);
    assert_eq!(read["observed_peak_increase_bytes_per_second"], 3072);
    let peak = DateTime::parse_from_rfc3339(read["after"]["peak"]["sampled_at"].as_str().unwrap())
        .unwrap();
    assert_eq!(peak, old);
    assert_eq!(*peak.offset(), *old.with_timezone(&Local).offset());

    let uncertain = check(&["--max-write-peak-increase-bps", "0"], 1);
    assert_eq!(uncertain["outcome"], "inconclusive");
    let write = &uncertain["checks"][0];
    assert_eq!(write["after"]["measured_buckets"], 1);
    assert_eq!(write["after"]["peak"]["bytes_per_second"], 0);
    assert_eq!(write["reason"], "insufficient-samples");
    assert_eq!(write["observed_peak_increase_bytes_per_second"], 0);
    let one_sample = check(
        &["--max-write-peak-increase-bps", "0", "--min-samples", "1"],
        0,
    );
    assert_eq!(one_sample["outcome"], "passed");

    let receipt = check(
        &[
            "--max-read-peak-increase-bps",
            "3071",
            "--max-write-peak-increase-bps",
            "0",
            "--output-file",
            "budget result.json",
        ],
        2,
    );
    assert_eq!(receipt["ok"], true);
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.join("budget result.json")).unwrap()).unwrap();
    assert_eq!(saved["outcome"], "exceeded");
    assert_eq!(saved["checks"][0]["outcome"], "exceeded");
    assert_eq!(saved["checks"][1]["outcome"], "inconclusive");
}

#[test]
fn rejects_invalid_process_storage_limits_and_reports() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let args = ["before.json", "after.json"];
    let invalid = |extra: &[&str], expected: &str| {
        let mut args = args.to_vec();
        args.extend_from_slice(extra);
        let output = run(dir, "check-ssh-process-storage-history", &args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let report: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(report["ok"], false);
        assert!(
            report["error"].as_str().unwrap().contains(expected),
            "{report}"
        );
    };
    invalid(&[], "Specify at least one peak increase limit");
    invalid(
        &["--max-read-peak-increase-bps", "0", "--min-samples", "0"],
        "--min-samples requires a count from 1 to 24",
    );
    invalid(
        &["--max-read-peak-increase-bps", "18446744073709551616"],
        "--max-read-peak-increase-bps requires a nonnegative integer",
    );
    fs::write(dir.join("before.json"), b"{}").unwrap();
    invalid(
        &["--max-read-peak-increase-bps", "0"],
        "Opening the Before process storage I/O history",
    );
}

#[test]
fn checks_saved_descriptor_history_from_separate_reports_and_a_bundle() {
    const BOOT: &str = "90a364b8-a5d7-405f-8d04-920a94650d99";
    const TIME: &str = "2026-11-01T01:00:08.000-08:00";
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let snapshot = |count| {
        let mut buckets = vec![Value::Null; 24];
        for (index, value) in [(21, 2), (23, count)] {
            buckets[index] =
                json!({"sampled_at": TIME, "usage": {"count": value, "complete": true}});
        }
        json!({
            "kind": "w11term-ssh-process-handles", "schema_version": 1,
            "endpoint": {"user": "dev", "host": "::1", "port": 2222},
            "process": {"pid": 42, "start_time_ticks": 7},
            "current": {
                "sampled_at": TIME, "boot_id": BOOT, "handles": [],
                "descriptor_limit_reached": false, "socket_scan_limit_reached": false,
                "descriptor_history": {"boot_id": BOOT, "bucket_seconds": 5, "buckets": buckets},
            }
        })
    };
    let before = snapshot(10);
    let mut after = snapshot(14);
    write(&dir.join("before file.json"), &before);
    write(&dir.join("after.json"), &after);
    let check = |args: &[&str], code| {
        let output = run(dir, "check-ssh-descriptor-history", args);
        assert_eq!(
            output.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    };
    let from_stdout = |output: Output| serde_json::from_slice::<Value>(&output.stdout).unwrap();
    let passed = from_stdout(check(
        &["before file.json", "after.json", "--max-peak-increase", "4"],
        0,
    ));
    assert_eq!(passed["kind"], "w11term-ssh-descriptor-history-check");
    assert_eq!(passed["process"]["boot_id"], BOOT);
    assert_eq!(passed["before"]["peak"]["count"], 10);
    assert_eq!(passed["after"]["peak"]["count"], 14);
    assert_eq!(passed["after"]["complete_samples"], 2);
    assert_eq!(passed["after"]["missing_buckets"], 22);
    assert_eq!(passed["minimum_observed_peak_increase"], 4);
    assert_eq!(passed["outcome"], "passed");
    let covered = from_stdout(check(
        &[
            "before file.json",
            "after.json",
            "--max-peak-increase",
            "4",
            "--min-samples",
            "3",
        ],
        1,
    ));
    assert_eq!(covered["reason"], "insufficient-complete-samples");

    after["comparison"] = json!({"baseline": before["current"]});
    let bundle = dir.join("comparison.json");
    write(&bundle, &after);
    let exported = check(
        &[
            "comparison.json",
            "--max-peak-increase",
            "3",
            "--output-file",
            "result.json",
        ],
        2,
    );
    let receipt = from_stdout(exported);
    assert_eq!(receipt["ok"], true);
    assert!(
        receipt["result"]["path"]
            .as_str()
            .unwrap()
            .ends_with("result.json")
    );
    let failed: Value =
        serde_json::from_slice(&fs::read(dir.join("result.json")).unwrap()).unwrap();
    assert_eq!(failed["outcome"], "exceeded");

    let partial = json!({"sampled_at": TIME, "usage": {"count": 19, "complete": false}});
    after["current"]["descriptor_history"]["buckets"][22] = partial.clone();
    write(&bundle, &after);
    let proven = from_stdout(check(&["comparison.json", "--max-peak-increase", "8"], 2));
    assert_eq!(proven["after"]["peak"]["lower_bound"], true);
    assert_eq!(proven["after"]["peak"]["seconds_before_latest_interval"], 5);
    assert_eq!(proven["minimum_observed_peak_increase"], 9);
    let unresolved = from_stdout(check(&["comparison.json", "--max-peak-increase", "9"], 1));
    assert_eq!(unresolved["reason"], "partial-after");

    after["comparison"]["baseline"]["descriptor_history"]["buckets"][22] = partial;
    write(&bundle, &after);
    let uncertain = from_stdout(check(&["comparison.json", "--max-peak-increase", "0"], 1));
    assert_eq!(uncertain["reason"], "partial-before");
    assert!(uncertain["minimum_observed_peak_increase"].is_null());

    after["comparison"]["baseline"]["boot_id"] = Value::Null;
    after["comparison"]["baseline"]["descriptor_history"]["boot_id"] = Value::Null;
    write(&bundle, &after);
    let unknown = from_stdout(check(&["comparison.json", "--max-peak-increase", "0"], 1));
    assert_eq!(unknown["reason"], "unknown-boot");

    after["comparison"]["baseline"]["descriptor_history"] = Value::Null;
    write(&bundle, &after);
    let legacy = from_stdout(check(&["comparison.json", "--max-peak-increase", "0"], 1));
    assert_eq!(legacy["reason"], "missing-history");
}

fn history(earlier: usize, timestamps: [&str; 2], peaks: [Value; 2]) -> Value {
    let mut buckets: Vec<_> = (0..24)
        .map(|number| {
            json!({
                "seconds_before_latest_interval": (23 - number) * 5,
                "last_sampled_at": null,
                "peaks": null,
            })
        })
        .collect();
    for ((number, timestamp), peaks) in [earlier, 23].into_iter().zip(timestamps).zip(peaks) {
        buckets[number]["last_sampled_at"] = json!(timestamp);
        buckets[number]["peaks"] = peaks;
    }
    json!({
        "kind": "w11term-ssh-health-history",
        "schema_version": 1,
        "endpoint": {"user": "dev", "host": "::1", "port": 2222},
        "sampled_at": timestamps[1],
        "stale": false,
        "bucket_seconds": 5,
        "buckets": buckets,
    })
}

fn history_peaks(cpu: u8, receive: u64, sequence: u64) -> Value {
    json!({
        "cpu": {"total_percent": cpu, "logical_cpus": [{"id": 0, "percent": cpu}]},
        "memory": {"ram_used_percent": 25, "swap_used_percent": null},
        "pressure": {"window_seconds": 10, "io_full_percent": 2.5},
        "network": {"interfaces": [{
            "name": "eth�", "name_bytes_base64": "ZXRo/w==", "ifindex": 7,
            "receive_bytes_per_second": receive, "transmit_bytes_per_second": 0,
        }]},
        "block_io": {"devices": [{
            "name": "sda", "device_number": "8:0", "device_sequence": sequence,
            "busy_percent": 0, "read_bytes_per_second": 0, "write_bytes_per_second": 0,
        }]},
    })
}

#[test]
fn compares_recorded_peaks_coverage_and_exact_device_identities_offline() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before_times = ["2026-11-01T08:59:45Z", "2026-11-01T08:59:55Z"];
    let after_times = ["2026-11-01T09:00:00Z", "2026-11-01T09:00:05Z"];
    let mut before = history(
        21,
        before_times,
        [history_peaks(40, u64::MAX, 7), history_peaks(40, 0, 7)],
    );
    let mut after = history(
        22,
        after_times,
        [history_peaks(60, 0, 8), history_peaks(10, 0, 8)],
    );
    after["buckets"][23]["peaks"]["memory"]["swap_used_percent"] = json!(0);
    before["buckets"][23]["peaks"]["memory"]["activity"] = json!({
        "swap_in_millipages_per_second": 190, "major_millifaults_per_second": 1000,
    });
    after["buckets"][22]["peaks"]["memory"]["activity"] = json!({
        "swap_in_millipages_per_second": 0,
        "swap_out_millipages_per_second": 4000,
        "major_millifaults_per_second": 0,
    });
    after["buckets"][23]["peaks"]["pressure"]["io_full_percent"] = json!(2.75);
    after["stale"] = json!(true);
    let add_disk = |capture: &mut Value, bucket, timing| {
        capture["buckets"][bucket]["peaks"]["block_io"]["devices"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "name": "sdb", "device_number": "8:16", "device_sequence": 9,
                "busy_percent": 0, "read_bytes_per_second": 0, "write_bytes_per_second": 0,
                "timing": timing
            }));
    };
    before["buckets"][23]["peaks"]["block_io"]["devices"][0]["timing"] =
        json!({"read_wait_micros": 2500});
    after["buckets"][22]["peaks"]["block_io"]["devices"][0]["timing"] =
        json!({"read_wait_micros": 3000});
    add_disk(
        &mut before,
        23usize,
        json!({
            "read_wait_micros": 8333, "write_wait_micros": 0, "average_queue_thousandths": 0
        }),
    );
    for bucket in [22usize, 23] {
        add_disk(
            &mut after,
            bucket,
            json!({
                "read_wait_micros": 16000, "average_queue_thousandths": 1250
            }),
        );
    }
    write(&dir.join("before file.json"), &before);
    write(&dir.join("after.json"), &after);

    let output = compare_history(dir, &["before file.json", "after.json", "--changes-only"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["kind"], "w11term-ssh-health-history-comparison");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["interval_seconds"], 5);
    assert_eq!(report["same_endpoint"], true);
    assert_eq!(report["before"]["measured_intervals"], 2);
    assert_eq!(report["before"]["missing_intervals_within_span"], 1);
    assert_eq!(report["after"]["missing_intervals_within_span"], 0);
    assert_eq!(report["after"]["stale"], true);
    let rows = report["measurements"].as_array().unwrap();
    let metric = |name: &str| rows.iter().find(|row| row["metric"] == name).unwrap();
    let cpu = metric("total_cpu");
    assert_eq!(cpu["before"]["value"], 40);
    assert_eq!(cpu["after"]["value"], 60);
    assert_eq!(cpu["delta"], "20");
    assert_eq!(cpu["before"]["seconds_before_latest_interval"], 0);
    assert_eq!(cpu["after"]["seconds_before_latest_interval"], 5);
    let local = |time| {
        DateTime::parse_from_rfc3339(time)
            .unwrap()
            .with_timezone(&Local)
            .to_rfc3339()
    };
    assert_eq!(cpu["before"]["sampled_at"], local(before_times[1]));
    assert_eq!(cpu["after"]["sampled_at"], local(after_times[0]));

    let swap = metric("swap_used");
    assert!(swap["before"].is_null());
    assert_eq!(swap["after"]["value"], 0);
    assert!(swap["delta"].is_null());
    let swap_in = metric("swap_in");
    assert_eq!(swap_in["unit"], "millipages_per_second");
    assert_eq!(swap_in["before"]["value"], 190);
    assert_eq!(swap_in["after"]["value"], 0);
    assert_eq!(swap_in["delta"], "-190");
    let swap_out = metric("swap_out");
    assert!(swap_out["before"].is_null());
    assert_eq!(swap_out["after"]["value"], 4000);
    assert_eq!(swap_out["after"]["seconds_before_latest_interval"], 5);
    assert!(swap_out["delta"].is_null());
    let fault = metric("major_page_faults");
    assert_eq!(fault["unit"], "millifaults_per_second");
    assert_eq!(fault["delta"], "-1000");
    assert!(rows.iter().all(|row| row["metric"] != "ram_used"));
    let pressure = metric("io_full_stall");
    assert_eq!(pressure["unit"], "basis_points");
    assert_eq!(pressure["delta"], "25");
    let network = metric("network_receive");
    assert_eq!(network["identity"]["name_bytes_base64"], "ZXRo/w==");
    assert_eq!(network["identity"]["ifindex"], 7);
    assert_eq!(network["before"]["value"], u64::MAX);
    assert_eq!(network["delta"], "-18446744073709551615");
    let disks: Vec<_> = rows
        .iter()
        .filter(|row| row["metric"] == "disk_busy" && row["identity"]["name"] == "sda")
        .collect();
    assert_eq!(disks.len(), 2);
    assert_eq!(disks[0]["identity"]["device_sequence"], 7);
    assert_eq!(disks[1]["identity"]["device_sequence"], 8);
    assert!(disks.iter().all(|row| row["delta"].is_null()));
    let waits: Vec<_> = rows
        .iter()
        .filter(|row| row["metric"] == "disk_read_wait")
        .collect();
    assert_eq!(waits.len(), 3);
    assert!(
        waits
            .iter()
            .filter(|row| row["identity"]["name"] == "sda")
            .all(|row| row["delta"].is_null())
    );
    let paired = waits
        .iter()
        .find(|row| row["identity"]["name"] == "sdb")
        .unwrap();
    assert_eq!(paired["unit"], "microseconds");
    assert_eq!(paired["before"]["measured_intervals"], 1);
    assert_eq!(paired["after"]["measured_intervals"], 2);
    assert_eq!(paired["after"]["seconds_before_latest_interval"], 0);
    assert_eq!(paired["delta"], "7667");
    let write = metric("disk_write_wait");
    assert_eq!(write["before"]["value"], 0);
    assert!(write["after"].is_null());
    assert!(write["delta"].is_null());
    let queue = metric("disk_average_queue");
    assert_eq!(queue["unit"], "thousandths_of_request");
    assert_eq!(queue["before"]["value"], 0);
    assert_eq!(queue["delta"], "1250");

    let markdown = compare_history(
        dir,
        &[
            "before file.json",
            "after.json",
            "--format",
            "markdown",
            "--changes-only",
        ],
    );
    assert!(markdown.status.success(), "{:?}", markdown);
    let markdown = String::from_utf8(markdown.stdout).unwrap();
    assert!(markdown.starts_with("# SSH Health history comparison"));
    assert!(markdown.contains(" before file.json "));
    assert!(markdown.contains("Measured intervals 2 · Gaps 1"));
    assert!(markdown.contains("Stale · Last sampled"));
    assert!(markdown.contains("0.190 pages/s"));
    assert!(markdown.contains("4.000 pages/s"));
    assert!(markdown.contains("1.000 faults/s"));
    let peak_stamp = DateTime::parse_from_rfc3339(after_times[0])
        .unwrap()
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string();
    assert!(markdown.contains(&format!("After 60% · 2 intervals measured · {peak_stamp}")));
    assert!(markdown.contains("Change +20 pp"));
    assert!(markdown.contains("Change +0.25 pp"));
    assert!(markdown.contains("Change +7.667 ms"));
    assert!(markdown.contains("Change +1.250"));
    assert!(markdown.contains("Swap used"));
    assert!(markdown.contains("Before unavailable\n  - After 0%"));
    assert!(markdown.contains("Device 8:0 · Seq 7"));
    assert!(markdown.contains("Device 8:0 · Seq 8"));
    assert!(!markdown.contains("RAM used"));
}

#[test]
fn compares_packet_spikes_even_when_byte_rates_stay_flat_in_an_archive() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let times = ["2026-01-01T07:59:55Z", "2026-01-01T08:00:00Z"];
    let sample = |drops: u64| {
        let mut peaks = history_peaks(25, 100, 7);
        peaks["network"]["interfaces"][0]["packet_problem_peaks"] = json!({
            "receive_errors": 0, "receive_drops": drops, "transmit_errors": 0, "transmit_drops": 0
        });
        peaks
    };
    // Keep coverage identical so only a changed counter can surface the link.
    write(
        &dir.join("a.json"),
        &history(22, times, [sample(0), sample(0)]),
    );
    write(
        &dir.join("b.json"),
        &history(22, times, [sample(12), sample(0)]),
    );
    let saved = compare_history(
        dir,
        &[
            "a.json",
            "b.json",
            "--archive",
            "--output-file",
            "pair.json",
        ],
    );
    assert!(saved.status.success(), "{saved:?}");
    let diff = compare_history(dir, &["pair.json", "--changes-only"]);
    assert!(diff.status.success(), "{diff:?}");
    let report: Value = serde_json::from_slice(&diff.stdout).unwrap();
    let rows = report["measurements"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let drops = &rows[0];
    assert_eq!(drops["metric"], "network_receive_drops");
    assert_eq!(drops["unit"], "count");
    assert_eq!(drops["identity"]["ifindex"], 7);
    assert_eq!(drops["before"]["measured_intervals"], 2);
    assert_eq!(drops["after"]["measured_intervals"], 2);
    assert_eq!(drops["after"]["seconds_before_latest_interval"], 5);
    assert_eq!(drops["delta"], "12");
}

#[test]
fn scopes_resource_ids_to_their_endpoint_and_keeps_existing_reports() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let timestamps = ["2026-01-01T07:59:55Z", "2026-01-01T08:00:00Z"];
    let before = history(
        22,
        timestamps,
        [history_peaks(5, 1, 7), history_peaks(10, 2, 7)],
    );
    let mut after = before.clone();
    after["endpoint"]["host"] = json!("different-host");
    write(&dir.join("before.json"), &before);
    write(&dir.join("after.json"), &after);
    let args = [
        "before.json",
        "after.json",
        "--output-file",
        "comparison.json",
    ];
    let output = compare_history(dir, &args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    let dest = dir.join("comparison.json");
    let original = fs::read(&dest).unwrap();
    let report: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(report["same_endpoint"], false);
    let rows = report["measurements"].as_array().unwrap();
    let cpu: Vec<_> = rows
        .iter()
        .filter(|row| row["metric"] == "cpu_core")
        .collect();
    assert_eq!(cpu.len(), 2);
    assert_eq!(cpu[0]["source"], "before");
    assert_eq!(cpu[1]["source"], "after");
    assert!(cpu.iter().all(|row| row["delta"].is_null()));
    let total = rows
        .iter()
        .find(|row| row["metric"] == "total_cpu")
        .unwrap();
    assert_eq!(total["delta"], "0");
    assert!(!compare_history(dir, &args).status.success());
    assert_eq!(fs::read(dest).unwrap(), original);

    after["buckets"][23]["peaks"]["memory"]["ram_used_percent"] = json!(101);
    write(&dir.join("after.json"), &after);
    let invalid = compare_history(
        dir,
        &["before.json", "after.json", "--output-file", "invalid.json"],
    );
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("percentage outside"));
    assert!(!dir.join("invalid.json").exists());
}

#[test]
fn splits_resources_across_known_boots_and_keeps_legacy_pairing() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let boot = "0b95c6a7-b869-42c8-9a3c-061d23ac6001";
    let rebooted = "0b95c6a7-b869-42c8-9a3c-061d23ac6002";
    let timestamps = ["2026-01-01T07:59:55Z", "2026-01-01T08:00:00Z"];
    let peaks = |cpu| {
        let mut readings = history_peaks(cpu, 2048, 7);
        readings["block_io"]["devices"][0]["timing"] = json!({"read_wait_micros": 4000});
        readings
    };
    let mut before = history(22, timestamps, [peaks(40), peaks(40)]);
    before["boot_id"] = json!(boot);
    write(&dir.join("before.json"), &before);
    let mut after = history(22, timestamps, [peaks(60), peaks(60)]);
    after["boot_id"] = json!(rebooted);
    write(&dir.join("after.json"), &after);
    let report = |flags: &[&str]| {
        let output = compare_history(dir, &[&["before.json", "after.json"][..], flags].concat());
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let split = report(&["--changes-only"]);
    assert_eq!(split["same_endpoint"], true);
    assert_eq!(split["same_boot"], false);
    assert_eq!(split["before_boot_id"], boot);
    assert_eq!(split["after_boot_id"], rebooted);
    let scopes = |report: &Value, metric: &str| -> Vec<Value> {
        report["measurements"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["metric"] == metric)
            .cloned()
            .collect()
    };
    assert_eq!(scopes(&split, "total_cpu")[0]["delta"], "20");
    let resources = ["cpu_core", "network_receive", "disk_busy", "disk_read_wait"];
    for metric in resources {
        let readings = scopes(&split, metric);
        assert_eq!(readings.len(), 2, "{metric}");
        assert_eq!(readings[0]["source"], "before");
        assert_eq!(readings[1]["source"], "after");
        assert!(readings[0]["after"].is_null() && readings[1]["before"].is_null());
        assert!(readings.iter().all(|row| row["delta"].is_null()));
    }
    let output = compare_history(dir, &["before.json", "after.json", "--format", "markdown"]);
    assert!(output.status.success());
    let markdown = String::from_utf8(output.stdout).unwrap();
    assert!(markdown.contains("Different Linux boots"));
    assert!(markdown.contains("sda · Read wait · Device 8:0 · Seq 7 · Before boot"));
    assert!(markdown.contains("sda · Read wait · Device 8:0 · Seq 7 · After boot"));
    assert!(markdown.contains(boot) && markdown.contains(rebooted));

    after["boot_id"] = json!(boot);
    write(&dir.join("after.json"), &after);
    let paired = report(&[]);
    assert_eq!(paired["same_boot"], true);
    for metric in resources {
        let readings = scopes(&paired, metric);
        assert_eq!(readings.len(), 1, "{metric}");
        assert!(readings[0].get("source").is_none() && !readings[0]["delta"].is_null());
    }

    after.as_object_mut().unwrap().remove("boot_id");
    write(&dir.join("after.json"), &after);
    let legacy = report(&[]);
    assert!(legacy["same_boot"].is_null());
    assert!(legacy.get("after_boot_id").is_none());
    assert_eq!(legacy["measurements"], paired["measurements"]);
}

#[test]
fn checks_exact_peak_budgets_and_exports_a_failed_check() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before_times = ["2026-11-01T08:59:45Z", "2026-11-01T08:59:50Z"];
    let after_times = ["2026-11-01T08:59:55Z", "2026-11-01T09:00:00Z"];
    let before = history(
        22,
        before_times,
        [history_peaks(20, 0, 1), history_peaks(30, 0, 1)],
    );
    let mut after = history(
        22,
        after_times,
        [history_peaks(45, 0, 1), history_peaks(35, 0, 1)],
    );
    after["buckets"][23]["peaks"]["memory"]["ram_used_percent"] = json!(35);
    after["buckets"][23]["peaks"]["pressure"]["io_full_percent"] = json!(2.75);
    write(&dir.join("before.json"), &before);
    write(&dir.join("after.json"), &after);

    let passed = check_history(
        dir,
        &[
            "before.json",
            "after.json",
            "--max-cpu-peak-increase-pp",
            "15",
            "--max-ram-peak-increase-pp",
            "10",
            "--max-io-full-peak-increase-pp",
            "0.25",
        ],
    );
    assert!(
        passed.status.success(),
        "{}",
        String::from_utf8_lossy(&passed.stderr)
    );
    let report: Value = serde_json::from_slice(&passed.stdout).unwrap();
    assert_eq!(report["kind"], "w11term-ssh-health-history-check");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["outcome"], "passed");
    assert_eq!(report["unit"], "basis_points");
    assert_eq!(report["min_samples"], 2);
    assert_eq!(report["checks"][0]["before"]["value"], 3000);
    assert_eq!(report["checks"][0]["after"]["value"], 4500);
    assert_eq!(report["checks"][0]["after"]["measured_intervals"], 2);
    assert_eq!(report["checks"][0]["observed_increase_basis_points"], 1500);
    assert_eq!(report["checks"][1]["observed_increase_basis_points"], 1000);
    assert_eq!(report["checks"][2]["observed_increase_basis_points"], 25);
    let peak_time = DateTime::parse_from_rfc3339(after_times[0])
        .unwrap()
        .with_timezone(&Local)
        .to_rfc3339();
    assert_eq!(report["checks"][0]["after"]["sampled_at"], peak_time);

    let args = [
        "before.json",
        "after.json",
        "--max-io-full-peak-increase-pp",
        "0.24",
        "--output-file",
        "budget.json",
    ];
    let failed = check_history(dir, &args);
    assert_eq!(failed.status.code(), Some(2));
    let receipt: Value = serde_json::from_slice(&failed.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    let dest = dir.join("budget.json");
    let original = fs::read(&dest).unwrap();
    let report: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(report["outcome"], "exceeded");
    assert_eq!(report["checks"][0]["outcome"], "exceeded");
    assert_eq!(report["checks"][0]["maximum_increase_basis_points"], 24);
    assert_eq!(check_history(dir, &args).status.code(), Some(1));
    assert_eq!(fs::read(dest).unwrap(), original);
}

#[test]
fn handles_sparse_and_stale_history_without_passing_an_unqualified_budget() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let timestamps = ["2026-01-01T08:00:00Z", "2026-01-01T08:00:05Z"];
    let before = history(
        22,
        timestamps,
        [history_peaks(70, 0, 1), history_peaks(60, 0, 1)],
    );
    let mut after = history(
        22,
        timestamps,
        [history_peaks(30, 0, 1), history_peaks(40, 0, 1)],
    );
    after["buckets"][22]["peaks"]["cpu"]["total_percent"] = Value::Null;
    for bucket in [22, 23] {
        after["buckets"][bucket]["peaks"]["memory"]["ram_used_percent"] = json!(35);
        after["buckets"][bucket]["peaks"]["pressure"]["io_full_percent"] = Value::Null;
    }
    write(&dir.join("before.json"), &before);
    write(&dir.join("after.json"), &after);

    let cpu = [
        "before.json",
        "after.json",
        "--max-cpu-peak-increase-pp",
        "0",
    ];
    let sparse = check_history(dir, &cpu);
    assert_eq!(sparse.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&sparse.stdout).unwrap();
    assert_eq!(report["outcome"], "inconclusive");
    assert_eq!(report["checks"][0]["reason"], "insufficient-samples");
    assert_eq!(report["checks"][0]["after"]["measured_intervals"], 1);
    assert!(report["checks"][0]["observed_increase_basis_points"].is_null());

    let override_minimum = [cpu.as_slice(), &["--min-samples", "1"]].concat();
    let allowed = check_history(dir, &override_minimum);
    assert!(allowed.status.success());
    let report: Value = serde_json::from_slice(&allowed.stdout).unwrap();
    assert_eq!(report["checks"][0]["observed_increase_basis_points"], 0);

    let combined = [
        "before.json",
        "after.json",
        "--max-ram-peak-increase-pp",
        "0",
        "--max-io-full-peak-increase-pp",
        "0",
    ];
    let exceeded = check_history(dir, &combined);
    assert_eq!(exceeded.status.code(), Some(2));
    let report: Value = serde_json::from_slice(&exceeded.stdout).unwrap();
    assert_eq!(report["checks"][1]["reason"], "missing-peak");
    assert!(report["checks"][1]["after"].is_null());

    after["stale"] = json!(true);
    write(&dir.join("after.json"), &after);
    let stale = check_history(dir, &combined);
    assert_eq!(stale.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&stale.stdout).unwrap();
    assert_eq!(report["after"]["stale"], true);
    assert_eq!(report["outcome"], "inconclusive");
    assert_eq!(report["checks"][0]["reason"], "stale-history");
    assert!(report["checks"][0]["observed_increase_basis_points"].is_null());
}

#[test]
fn checks_memory_activity_budgets_with_exact_units_and_metric_coverage() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let times = ["2026-11-01T08:59:45Z", "2026-11-01T08:59:50Z"];
    let capture = |rates: [(u64, Option<u64>, u64); 2]| {
        let peaks = rates.map(|(swap_in, swap_out, faults)| {
            let mut sample = history_peaks(20, 0, 1);
            sample["memory"]["activity"] = json!({
                "swap_in_millipages_per_second": swap_in,
                "swap_out_millipages_per_second": swap_out,
                "major_millifaults_per_second": faults,
            });
            sample
        });
        history(22, times, peaks)
    };
    let before = capture([(125, Some(0), 0), (100, Some(0), 100)]);
    let mut after = capture([(500, Some(0), 820), (400, None, 500)]);
    write(&dir.join("before.json"), &before);
    write(&dir.join("after.json"), &after);
    let inputs = ["before.json", "after.json"];
    let swap_in = "--max-swap-in-increase-pages-per-second";
    let swap_out = "--max-swap-out-increase-pages-per-second";
    let faults = "--max-major-fault-increase-per-second";
    let evaluate = |inputs: &[&str], flags: &[&str], exit| {
        let result = check_history(dir, &[inputs, flags].concat());
        assert_eq!(
            result.status.code(),
            Some(exit),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let limits = [swap_in, "0.375", swap_out, "0", faults, "0.720"];
    let sparse = evaluate(&inputs, &limits, 1);
    assert_eq!(
        sparse["memory_activity_checks"][1]["reason"],
        "insufficient-samples"
    );
    assert_eq!(sparse["memory_activity_checks"][1]["after"]["value"], 0);
    assert_eq!(
        sparse["memory_activity_checks"][1]["after"]["measured_intervals"],
        1
    );

    let measured = [
        &limits[..],
        &["--min-samples", "1", "--max-cpu-peak-increase-pp", "0"],
    ]
    .concat();
    let passed = evaluate(&inputs, &measured, 0);
    let checks = &passed["memory_activity_checks"];
    assert_eq!(checks[0]["metric"], "swap-in");
    assert_eq!(checks[0]["unit"], "millipages_per_second");
    assert_eq!(checks[0]["observed_increase"], 375);
    assert_eq!(checks[0]["maximum_increase"], 375);
    assert_eq!(checks[1]["outcome"], "passed");
    assert_eq!(checks[2]["metric"], "major-page-faults");
    assert_eq!(checks[2]["unit"], "millifaults_per_second");
    assert_eq!(checks[2]["observed_increase"], 720);
    assert_eq!(
        checks[2]["after"]["sampled_at"],
        DateTime::parse_from_rfc3339(times[0])
            .unwrap()
            .with_timezone(&Local)
            .to_rfc3339()
    );
    assert_eq!(passed["checks"][0]["observed_increase_basis_points"], 0);

    assert!(
        compare_history(
            dir,
            &[
                "before.json",
                "after.json",
                "--archive",
                "--output-file",
                "pair.json"
            ]
        )
        .status
        .success()
    );
    let failed = evaluate(&["pair.json"], &[swap_out, "0", faults, "0.719"], 2);
    assert_eq!(
        failed["memory_activity_checks"][0]["outcome"],
        "inconclusive"
    );
    assert_eq!(failed["memory_activity_checks"][1]["outcome"], "exceeded");
    let reverse = evaluate(&["after.json", "before.json"], &[faults, "0"], 0);
    assert_eq!(reverse["memory_activity_checks"][0]["observed_increase"], 0);

    for bucket in [22, 23] {
        after["buckets"][bucket]["peaks"]["memory"]
            .as_object_mut()
            .unwrap()
            .remove("activity");
    }
    write(&dir.join("after.json"), &after);
    let legacy = evaluate(&inputs, &[swap_in, "0"], 1);
    assert_eq!(
        legacy["memory_activity_checks"][0]["reason"],
        "missing-peak"
    );
    assert!(legacy["memory_activity_checks"][0]["observed_increase"].is_null());
}

#[test]
fn rejects_invalid_history_budget_arguments() {
    let directory = tempfile::tempdir().unwrap();
    let check = |flags: &[&str]| {
        let args = [&["before.json", "after.json"][..], flags].concat();
        let output = check_history(directory.path(), &args);
        assert_eq!(output.status.code(), Some(1));
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    assert!(check(&[]).contains("at least one"));
    assert!(check(&["--max-cpu-peak-increase-pp", "0.001"]).contains("two decimal places"));
    let faults = "--max-major-fault-increase-per-second";
    assert!(check(&[faults, "0.0001"]).contains("up to three decimal places"));
    assert!(check(&[faults, "1", faults, "2"]).contains("only once"));
    assert!(check(&[faults, "18446744073709552"]).contains("Limit is too large"));
    assert!(check(&["--min-samples", "0"]).contains("from 1 to 24"));
    assert!(check(&["--min-samples", "25"]).contains("from 1 to 24"));
    assert!(check(&["--max-disk-queue-increase", "1"]).contains("require --disk"));
    assert!(check(&["--disk", "8:0"]).contains("at least one disk timing limit"));
    assert!(check(&["--disk", "8:4294967296"]).contains("MAJOR:MINOR"));
    assert!(check(&["--disk", "+8:0"]).contains("MAJOR:MINOR"));
    for invalid in ["-1", "0.0001", "1e3", "0."] {
        assert!(
            check(&["--disk", "8:0", "--max-disk-queue-increase", invalid])
                .contains("up to three decimal places")
        );
    }
    assert!(
        check(&[
            "--disk",
            "8:0",
            "--max-disk-queue-increase",
            "18446744073709551.616"
        ])
        .contains("too large")
    );
    assert!(check(&["--disk", "8:0", "--disk", "8:1"]).contains("only once"));
    assert!(
        check(&[
            "--disk",
            "8:0",
            "--max-disk-queue-increase",
            "0",
            "--max-disk-queue-increase",
            "0"
        ])
        .contains("only once")
    );
    assert!(
        check(&[
            "--max-ram-peak-increase-pp",
            "2",
            "--max-ram-peak-increase-pp",
            "3"
        ])
        .contains("only once")
    );
}

fn disk_budget_history([early, late]: [Value; 2]) -> Value {
    let timestamps = ["2026-11-01T08:59:55Z", "2026-11-01T09:00:00Z"];
    let mut capture = history(
        22,
        timestamps,
        [history_peaks(20, 0, 7), history_peaks(20, 0, 7)],
    );
    capture["boot_id"] = json!("0b95c6a7-b869-42c8-9a3c-061d23ac6001");
    for (bucket, timing) in [(22, early), (23, late)] {
        capture["buckets"][bucket]["peaks"]["block_io"]["devices"][0]["timing"] = timing;
    }
    capture
}

#[test]
fn checks_disk_timing_budgets_from_files_or_a_comparison_archive() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let before = disk_budget_history([
        json!({"read_wait_micros": 8333, "write_wait_micros": 12000, "average_queue_thousandths": 0}),
        json!({"read_wait_micros": 8000, "write_wait_micros": 11000, "average_queue_thousandths": 0}),
    ]);
    let mut after = disk_budget_history([
        json!({"read_wait_micros": 16000, "write_wait_micros": 0, "average_queue_thousandths": 1250}),
        json!({"read_wait_micros": 16000, "write_wait_micros": 0, "average_queue_thousandths": 1200}),
    ]);
    for bucket in [22, 23] {
        after["buckets"][bucket]["peaks"]["cpu"]["total_percent"] = Value::Null;
    }
    write(&dir.join("before.json"), &before);
    write(&dir.join("after.json"), &after);
    let flags = [
        "--disk",
        "8:0",
        "--max-disk-read-wait-increase-ms",
        "7.667",
        "--max-disk-write-wait-increase-ms",
        "0",
        "--max-disk-queue-increase",
        "1.250",
    ];
    let check = |inputs: &[&str], flags: &[&str], code| {
        let result = check_history(dir, &[inputs, flags].concat());
        assert_eq!(
            result.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let inputs = ["before.json", "after.json"];
    let passed = check(&inputs, &flags, 0);
    assert_eq!(passed["kind"], "w11term-ssh-health-history-check");
    assert_eq!(passed["checks"], json!([]));
    assert_eq!(passed["outcome"], "passed");
    let disk = &passed["disk"];
    assert_eq!(disk["device_number"], "8:0");
    assert_eq!(disk["before_boot_id"], before["boot_id"]);
    assert_eq!(disk["after_boot_id"], after["boot_id"]);
    assert_eq!(disk["before_identities"][0]["device_sequence"], 7);
    assert_eq!(disk["before_identities"], disk["after_identities"]);
    let checks = disk["checks"].as_array().unwrap();
    assert_eq!(checks[0]["metric"], "read-wait");
    assert_eq!(checks[0]["unit"], "microseconds");
    assert_eq!(checks[0]["maximum_increase"], 7667);
    assert_eq!(checks[0]["observed_increase"], 7667);
    assert_eq!(checks[0]["after"]["measured_intervals"], 2);
    assert_eq!(checks[0]["after"]["seconds_before_latest_interval"], 0);
    assert_eq!(checks[1]["metric"], "write-wait");
    assert_eq!(checks[1]["after"]["value"], 0);
    assert_eq!(checks[1]["observed_increase"], 0);
    assert_eq!(checks[2]["unit"], "thousandths_of_request");
    assert_eq!(checks[2]["observed_increase"], 1250);

    let failed = check(
        &inputs,
        &[
            "--max-cpu-peak-increase-pp",
            "0",
            "--disk",
            "8:0",
            "--max-disk-read-wait-increase-ms",
            "7.666",
        ],
        2,
    );
    assert_eq!(failed["checks"][0]["reason"], "missing-peak");
    assert_eq!(failed["disk"]["checks"][0]["outcome"], "exceeded");
    let archive = compare_history(
        dir,
        &[
            "before.json",
            "after.json",
            "--archive",
            "--output-file",
            "pair.json",
        ],
    );
    assert!(
        archive.status.success(),
        "{}",
        String::from_utf8_lossy(&archive.stderr)
    );
    fs::remove_file(dir.join("before.json")).unwrap();
    fs::remove_file(dir.join("after.json")).unwrap();
    assert_eq!(check(&["pair.json"], &flags, 0), passed);
    let receipt = check(
        &["pair.json"],
        &[
            "--disk",
            "8:0",
            "--max-disk-queue-increase",
            "1.249",
            "--output-file",
            "disk-budget.json",
        ],
        2,
    );
    assert_eq!(receipt["ok"], true);
    let exported: Value =
        serde_json::from_slice(&fs::read(dir.join("disk-budget.json")).unwrap()).unwrap();
    assert_eq!(exported["disk"]["checks"][0]["observed_increase"], 1250);
}

#[test]
fn disk_peak_checks_require_the_same_verified_device_and_per_metric_coverage() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let capture = disk_budget_history([
        json!({"read_wait_micros": 1000}),
        json!({"read_wait_micros": 1000}),
    ]);
    write(&dir.join("before.json"), &capture);
    let flags = [
        "before.json",
        "after.json",
        "--disk",
        "8:0",
        "--max-disk-read-wait-increase-ms",
        "0",
    ];
    for reason in [
        "different-endpoint",
        "missing-boot-id",
        "different-boot",
        "ambiguous-device",
        "missing-device",
        "unknown-device-sequence",
        "device-changed",
        "missing-peak",
        "insufficient-samples",
        "stale-history",
    ] {
        let mut after = capture.clone();
        match reason {
            "different-endpoint" => after["endpoint"]["port"] = json!(22),
            "missing-boot-id" => {
                after.as_object_mut().unwrap().remove("boot_id");
            }
            "different-boot" => after["boot_id"] = json!("0b95c6a7-b869-42c8-9a3c-061d23ac6002"),
            "ambiguous-device" => {
                after["buckets"][22]["peaks"]["block_io"]["devices"][0]["device_sequence"] =
                    json!(8);
            }
            "missing-device" | "unknown-device-sequence" | "device-changed" | "missing-peak" => {
                for slot in [22, 23] {
                    let devices = &mut after["buckets"][slot]["peaks"]["block_io"]["devices"];
                    match reason {
                        "missing-device" => *devices = json!([]),
                        "unknown-device-sequence" => devices[0]["device_sequence"] = json!(0),
                        "device-changed" => devices[0]["device_sequence"] = json!(8),
                        _ => devices[0]["timing"] = Value::Null,
                    }
                }
            }
            "insufficient-samples" => {
                after["buckets"][22]["peaks"]["block_io"]["devices"][0]["timing"] = Value::Null;
            }
            "stale-history" => after["stale"] = json!(true),
            _ => unreachable!(),
        }
        write(&dir.join("after.json"), &after);
        let output = check_history(dir, &flags);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{reason}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["outcome"], "inconclusive");
        let check = &report["disk"]["checks"][0];
        assert_eq!(check["reason"], reason);
        assert!(check["observed_increase"].is_null());
        if reason == "ambiguous-device" {
            assert_eq!(
                report["disk"]["after_identities"].as_array().unwrap().len(),
                2
            );
            assert!(check["after"].is_null());
        }
        if reason == "insufficient-samples" {
            assert_eq!(check["after"]["measured_intervals"], 1);
            let args = [flags.as_slice(), &["--min-samples", "1"]].concat();
            assert_eq!(check_history(dir, &args).status.code(), Some(0));
        }
    }
}

#[test]
fn saves_reopenable_history_comparisons_and_checks_them_without_the_sources() {
    use w11term::{diagnostic_history::Kind, ssh::health::saved::artifact_kind};

    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let times = ["2026-01-01T07:59:55Z", "2026-01-01T08:00:00Z"];
    let before = history(
        22,
        times,
        [history_peaks(25, 0, 7), history_peaks(30, 0, 7)],
    );
    let after = history(
        22,
        times,
        [history_peaks(45, 0, 7), history_peaks(35, 0, 7)],
    );
    write(&dir.join("before file.json"), &before);
    write(&dir.join("after.json"), &after);
    let args = [
        "before file.json",
        "after.json",
        "--archive",
        "--output-file",
        "pair.json",
    ];
    let created = compare_history(dir, &args);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let path = dir.join("pair.json");
    assert_eq!(artifact_kind(&path), Some(Kind::HealthHistoryComparison));
    let bytes = fs::read(&path).unwrap();
    let archived: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        archived["kind"],
        "w11term-ssh-health-history-comparison-archive"
    );
    assert_eq!(
        archived["before"],
        json!({"name": "before file.json", "history": before})
    );
    assert_eq!(
        archived["after"],
        json!({"name": "after.json", "history": after})
    );
    assert_eq!(archived["schema_version"], 1);
    assert!(!compare_history(dir, &args).status.success());
    assert_eq!(fs::read(&path).unwrap(), bytes);

    fs::remove_file(dir.join("before file.json")).unwrap();
    fs::remove_file(dir.join("after.json")).unwrap();
    let compared = compare_history(dir, &["pair.json", "--changes-only"]);
    assert!(
        compared.status.success(),
        "{}",
        String::from_utf8_lossy(&compared.stderr)
    );
    let report: Value = serde_json::from_slice(&compared.stdout).unwrap();
    assert_eq!(report["measurements"][0]["metric"], "total_cpu");
    assert_eq!(report["measurements"][0]["delta"], "15");
    let markdown = compare_history(
        dir,
        &[
            "pair.json",
            "--format",
            "markdown",
            "--output-file",
            "pair.md",
        ],
    );
    assert!(markdown.status.success(), "{:?}", markdown);
    let markdown = fs::read_to_string(dir.join("pair.md")).unwrap();
    assert!(markdown.contains("RAM used"));
    assert!(markdown.contains("Change +15 pp"));
    assert!(!markdown.contains(dir.to_str().unwrap()));
    let incompatible = compare_history(dir, &["pair.json", "--archive", "--format", "markdown"]);
    assert!(!incompatible.status.success());
    assert!(String::from_utf8_lossy(&incompatible.stderr).contains("--archive requires JSON"));
    let checked = check_history(dir, &["pair.json", "--max-cpu-peak-increase-pp", "14.99"]);
    assert_eq!(checked.status.code(), Some(2));
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["checks"][0]["observed_increase_basis_points"], 1500);
}

#[test]
fn validates_archived_histories_before_copying_them() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let times = ["2026-01-01T07:59:55Z", "2026-01-01T08:00:00Z"];
    let history = history(
        22,
        times,
        [history_peaks(25, 0, 7), history_peaks(30, 0, 7)],
    );
    let mut artifact = json!({
        "kind": "w11term-ssh-health-history-comparison-archive",
        "schema_version": 1,
        "before": {"name": "C:\\private\\before.json", "history": history},
        "after": {"name": "after.json", "history": history},
    });
    let path = dir.join("pair.json");
    write(&path, &artifact);
    let copied = compare_history(dir, &["pair.json", "--archive"]);
    assert!(copied.status.success());
    let normalized: Value = serde_json::from_slice(&copied.stdout).unwrap();
    assert_eq!(normalized["before"]["name"], "before.json");

    artifact["after"]["history"]["buckets"][23]["peaks"]["memory"]["ram_used_percent"] = json!(101);
    write(&path, &artifact);
    let bad = compare_history(
        dir,
        &["pair.json", "--archive", "--output-file", "rejected.json"],
    );
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("percentage outside"));
    assert!(!dir.join("rejected.json").exists());
    let incompatible = compare_history(dir, &["pair.json", "--archive", "--changes-only"]);
    assert!(!incompatible.status.success());
    assert!(
        String::from_utf8_lossy(&incompatible.stderr)
            .contains("Choose --archive or --changes-only")
    );
}

fn sample(available_mib: u64, sampled_at: &str) -> Value {
    json!({
        "kind": "w11term-ssh-health",
        "schema_version": 1,
        "endpoint": {"user": "dev", "host": "::1", "port": 2222},
        "sampled_at": sampled_at,
        "stale": false,
        "uptime_seconds": 100,
        "load_average": {"one_minute": 0.5, "five_minutes": 0.5, "fifteen_minutes": 0.5},
        "cpu": {"total_percent": 0, "logical_cpus": [{"id": 0, "percent": 0}]},
        "memory": {
            "total_bytes": 8 * 1024 * 1024,
            "available_bytes": available_mib * 1024 * 1024,
            "used_bytes": (8 - available_mib) * 1024 * 1024,
            "free_bytes": 0,
            "cache_bytes": 0,
            "buffers_bytes": 0,
            "in_use_excluding_cache_bytes": 0,
            "swap_total_bytes": 0,
            "swap_free_bytes": 0
        },
        "pressure": {"windows_seconds": [10, 60, 300]},
        "mounts": [],
        "processes": {"state": "not_requested"}
    })
}

fn write(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

#[test]
fn checks_exact_process_storage_groups_from_snapshots_and_an_archive() {
    const READ: &str = "--max-process-read-increase-bps";
    const WRITE: &str = "--max-process-write-increase-bps";
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let entry = |pid, name, read, write| {
        json!({
            "pid": pid, "name": name, "resident_bytes": 0,
            "storage_io": { "read_bytes_per_second": read, "write_bytes_per_second": write },
        })
    };
    let snapshot = |entries: Vec<Value>| {
        let mut snapshot = sample(4, "2026-11-01T01:00:08.000-08:00");
        snapshot["processes"] = json!({
            "state": "complete",
            "storage_io": {
                "readable_processes": entries.len(),
                "interval_seconds": 5.0,
                "baseline_partial": false,
            },
            "entries": entries,
        });
        snapshot
    };
    let before = snapshot(vec![
        entry(1, "render=job", 200, 300),
        entry(2, "render=job", 100, 100),
        entry(3, "Render=job", 0, 0),
    ]);
    let after = snapshot(vec![
        entry(10, "render=job", 1200, 90),
        entry(20, "render=job", 200, 0),
        entry(30, "Render=job", 10_000, 0),
    ]);
    let save = |before: &Value, after: &Value| {
        write(&dir.join("before.json"), before);
        write(&dir.join("after.json"), after);
    };
    let checked = |args: &[&str], expected| {
        let output = check(dir, args);
        assert_eq!(
            output.status.code(),
            Some(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    save(&before, &after);
    let passed = checked(
        &[
            "before.json",
            "after.json",
            READ,
            "render=job=1100",
            WRITE,
            "render=job=0",
            READ,
            "Render=job=10000",
        ],
        0,
    );
    let read = &passed["checks"][0];
    assert_eq!(read["metric"], "process-read-increase");
    assert_eq!(read["process"], "render=job");
    assert_eq!(read["unit"], "bytes-per-second");
    assert_eq!(read["before"], 300);
    assert_eq!(read["after"], 1400);
    assert_eq!(read["observed"], 1100);
    assert_eq!(passed["checks"][1]["metric"], "process-write-increase");
    assert_eq!(passed["checks"][1]["observed"], 0);
    assert_eq!(passed["checks"][2]["observed"], 10_000);

    let bundled = compare(
        dir,
        &[
            "before.json",
            "after.json",
            "--format",
            "json",
            "--output-file",
            "pair.json",
        ],
    );
    assert!(
        bundled.status.success(),
        "{}",
        String::from_utf8_lossy(&bundled.stderr)
    );
    let exceeded = checked(
        &["pair.json", READ, "render=job=1099", READ, "missing=0"],
        2,
    );
    assert_eq!(exceeded["checks"][0]["outcome"], "exceeded");
    assert_eq!(exceeded["checks"][1]["outcome"], "inconclusive");
    assert!(exceeded["checks"][1]["after"].is_null());

    let mut partial_after = after.clone();
    partial_after["processes"]["entries"][1]["storage_io"] = Value::Null;
    save(&before, &partial_after);
    let exceeded = checked(&["before.json", "after.json", READ, "render=job=899"], 2);
    let rate = &exceeded["checks"][0];
    assert_eq!(rate["after_lower_bound"], true);
    assert_eq!(rate["minimum_observed"], 900);
    assert!(rate["observed"].is_null());
    let inconclusive = checked(&["before.json", "after.json", READ, "render=job=900"], 1);
    assert_eq!(inconclusive["reason"], "missing-reading");

    let mut partial_before = before.clone();
    partial_before["processes"]["storage_io"]["baseline_partial"] = json!(true);
    save(&partial_before, &after);
    let inconclusive = checked(&["before.json", "after.json", WRITE, "render=job=0"], 1);
    let rate = &inconclusive["checks"][0];
    assert_eq!(rate["before_lower_bound"], true);
    assert!(rate["observed"].is_null());
    assert!(rate.get("minimum_observed").is_none());

    partial_after["stale"] = json!(true);
    save(&before, &partial_after);
    assert_eq!(
        checked(&["before.json", "after.json", READ, "render=job=899"], 1)["reason"],
        "stale-snapshot"
    );
    save(&sample(4, "2026-11-01T01:00:00-08:00"), &after);
    let legacy = checked(&["before.json", "after.json", READ, "render=job=0"], 1);
    assert!(legacy["checks"][0]["before"].is_null());
    assert!(legacy["checks"][0]["observed"].is_null());
}

#[test]
fn compares_saved_major_fault_rates_and_checks_named_process_coverage() {
    const FLAG: &str = "--max-process-major-fault-increase-per-second";
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let entry = |pid, name, rate: Option<u64>| json!({"pid":pid, "name":name, "resident_bytes":0, "major_millifaults_per_second":rate});
    let capture = |entries, swap, major| {
        let mut data = sample(4, "2026-11-01T01:00:08.000-08:00");
        data["memory"]["activity"] = json!({
            "swap_in_millipages_per_second": swap,
            "swap_out_millipages_per_second": 0,
            "major_millifaults_per_second": major,
        });
        data["processes"] = json!({
            "state": "complete",
            "cpu_baseline_partial": false,
            "entries": entries,
        });
        data
    };
    let mut before = capture(
        vec![
            entry(1, "compile=job", Some(125)),
            entry(2, "compile=job", Some(250)),
            entry(3, "Compile=job", Some(0)),
        ],
        Some(0),
        300,
    );
    let mut after = capture(
        vec![
            entry(9, "compile=job", Some(999)),
            entry(10, "compile=job", Some(41)),
            entry(11, "Compile=job", Some(0)),
        ],
        None,
        1700,
    );
    let save = |before: &Value, after: &Value| {
        write(&dir.join("before.json"), before);
        write(&dir.join("after.json"), after);
    };
    let markdown = |args: &[&str]| {
        let result = compare(dir, args);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    let checked = |args: &[&str], expected| {
        let result = check(dir, args);
        assert_eq!(result.status.code(), Some(expected), "{:?}", result);
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let files = ["before.json", "after.json"];
    save(&before, &after);
    let report = markdown(&files);
    assert!(
        report.contains("Before 0.300 faults/s · After 1.700 faults/s · Change +1.400 faults/s")
    );
    assert!(report.contains("Before 0.000 pages/s · After Unavailable"));
    assert!(
        report.contains("Before 0.375 faults/s · After 1.040 faults/s · Change +0.665 faults/s")
    );
    let changed = markdown(&[files.as_slice(), &["--changes-only"]].concat());
    let faults = changed
        .split("## Process major page faults")
        .nth(1)
        .unwrap();
    assert!(faults.contains("compile=job"));
    assert!(!faults.contains("Compile=job"));

    assert!(
        compare(
            dir,
            &[
                "before.json",
                "after.json",
                "--format",
                "json",
                "--output-file",
                "pair.json"
            ]
        )
        .status
        .success()
    );
    assert_eq!(markdown(&["pair.json"]), report);
    let passed = checked(
        &[
            "pair.json",
            FLAG,
            "compile=job=0.665",
            FLAG,
            "Compile=job=0",
        ],
        0,
    );
    assert_eq!(passed["checks"][0]["unit"], "millifaults-per-second");
    assert_eq!(
        passed["checks"][0]["metric"],
        "process-major-fault-increase"
    );
    assert_eq!(passed["checks"][0]["observed"], 665);
    assert_eq!(passed["checks"][1]["observed"], 0);
    assert_eq!(
        checked(&["pair.json", FLAG, "compile=job=0.664"], 2)["checks"][0]["outcome"],
        "exceeded"
    );

    after["processes"]["entries"][1]["major_millifaults_per_second"] = Value::Null;
    save(&before, &after);
    let partial = markdown(&files);
    assert!(partial.contains("Before 2 of 2 measured · After 1 of 2 measured"));
    assert!(partial.contains("Before 0.375 faults/s · After At least 0.999 faults/s"));
    assert!(!partial.contains("Change +0.624"));
    let proven = checked(&["before.json", "after.json", FLAG, "compile=job=0.623"], 2);
    assert_eq!(proven["checks"][0]["minimum_observed"], 624);
    assert_eq!(proven["checks"][0]["after_lower_bound"], true);
    let inconclusive = checked(&["before.json", "after.json", FLAG, "compile=job=0.624"], 1);
    assert!(inconclusive["checks"][0]["observed"].is_null());

    before["processes"]["cpu_baseline_partial"] = json!(true);
    save(&before, &after);
    let unqualified = checked(&["before.json", "after.json", FLAG, "compile=job=0"], 1);
    assert_eq!(unqualified["checks"][0]["before_lower_bound"], true);
    assert!(unqualified["checks"][0].get("minimum_observed").is_none());
    assert!(markdown(&files).contains("Partial baseline"));
    let legacy = sample(4, "2026-11-01T01:00:08.000-08:00");
    save(&legacy, &after);
    let missing = checked(&["before.json", "after.json", FLAG, "compile=job=0"], 1);
    assert!(missing["checks"][0]["before"].is_null());

    for flags in [
        &[FLAG, "=1"][..],
        &[FLAG, "worker=0.0001"],
        &[FLAG, "worker=1", FLAG, "worker=2"],
    ] {
        let result = check(dir, &[files.as_slice(), flags].concat());
        assert_eq!(result.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&result.stderr).contains(FLAG));
    }
}

#[test]
fn rejects_invalid_named_process_storage_budgets() {
    const READ: &str = "--max-process-read-increase-bps";
    let directory = tempfile::tempdir().unwrap();
    for flags in [
        &["before.json", "after.json", READ][..],
        &["before.json", "after.json", READ, "=20"],
        &["before.json", "after.json", READ, "worker=-1"],
        &[
            "before.json",
            "after.json",
            READ,
            "worker=18446744073709551616",
        ],
        &[
            "before.json",
            "after.json",
            READ,
            "worker=1",
            READ,
            "worker=2",
        ],
    ] {
        let output = check(directory.path(), flags);
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains(READ));
    }
}

#[test]
fn reports_deltas_and_coverage_without_starting_w11term() {
    let directory = tempfile::tempdir().unwrap();
    let timestamp = "2026-01-15T07:30:00+00:00";
    let mut before = sample(6, timestamp);
    before["network"] = json!({
        "partial": false,
        "interfaces": [{"name": "eth0", "receive_bytes_per_second": 0,
            "packet_problems": {"state": "unavailable"}}]
    });
    let mut after = sample(8, timestamp);
    for (snapshot, timing) in [
        (
            &mut before,
            json!({"read_wait_micros": 8333, "average_queue_thousandths": 2500}),
        ),
        (
            &mut after,
            json!({"read_wait_micros": 16000, "write_wait_micros": 0, "average_queue_thousandths": 0}),
        ),
    ] {
        snapshot["block_io"] = json!({
            "partial": false,
            "devices": [{
                "name": "nvme0n1", "device_number": "259:0", "in_flight": 0,
                "interval": {
                    "read_bytes_per_second": 2048, "write_bytes_per_second": 4096,
                    "busy_percent": 60, "timing": timing
                }
            }]
        });
    }
    write(&directory.path().join("before file.json"), &before);
    write(&directory.path().join("after.json"), &after);

    let full = compare(directory.path(), &["before file.json", "after.json"]);
    assert!(
        full.status.success(),
        "{}",
        String::from_utf8_lossy(&full.stderr)
    );
    let full = String::from_utf8(full.stdout).unwrap();
    let local = DateTime::parse_from_rfc3339(timestamp)
        .unwrap()
        .with_timezone(&Local);
    assert!(full.contains(&format!(
        "Sampled {}",
        local.format("%Y-%m-%d %H:%M:%S %:z")
    )));
    assert!(full.contains("SSH endpoint ` dev@[::1]:2222 `"));
    assert!(full.contains("Swap total"));

    let changed = compare(
        directory.path(),
        &["before file.json", "after.json", "--changes-only"],
    );
    assert!(
        changed.status.success(),
        "{}",
        String::from_utf8_lossy(&changed.stderr)
    );
    let changed = String::from_utf8(changed.stdout).unwrap();
    assert!(changed.contains("Before 6.0 MiB · After 8.0 MiB · Change +2.0 MiB"));
    assert!(changed.contains("RX · Before 0 B/s · After Unavailable"));
    assert!(changed.contains("Reported only in Before"));
    assert!(changed.contains("Read wait · Before 8.333 ms · After 16.000 ms · Change +7.667 ms"));
    assert!(changed.contains("Write wait · Before Unavailable · After 0.000 ms"));
    assert!(changed.contains("Avg queue · Before 2.500 · After 0.000 · Change −2.500"));
    assert!(!changed.contains("Swap total"));
    assert!(!changed.contains("## CPU"));

    let same = compare(
        directory.path(),
        &["after.json", "after.json", "--changes-only"],
    );
    assert!(same.status.success());
    assert!(
        String::from_utf8(same.stdout)
            .unwrap()
            .contains("No differences in the readings.")
    );
}

#[test]
fn writes_a_reopenable_comparison_and_can_render_it_after_inputs_are_removed() {
    let directory = tempfile::tempdir().unwrap();
    let before = sample(6, "2026-01-15T07:30:00+00:00");
    let after = sample(8, "2026-07-15T06:30:00+00:00");
    write(&directory.path().join("before.json"), &before);
    write(&directory.path().join("after.json"), &after);
    let args = [
        "before.json",
        "after.json",
        "--format",
        "json",
        "--output-file",
        "comparison.json",
    ];
    let created = compare(directory.path(), &args);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let reply: Value = serde_json::from_slice(&created.stdout).unwrap();
    assert!(reply["ok"].as_bool().unwrap());
    let report_path = directory.path().join("comparison.json");
    let original = fs::read(&report_path).unwrap();
    let archived: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(archived["kind"], "w11term-ssh-health-comparison");
    assert_eq!(archived["before"]["sample"], before);
    assert_eq!(archived["after"]["sample"], after);
    assert!(!compare(directory.path(), &args).status.success());
    assert_eq!(fs::read(&report_path).unwrap(), original);

    fs::remove_file(directory.path().join("before.json")).unwrap();
    fs::remove_file(directory.path().join("after.json")).unwrap();
    assert!(
        Document::open_archive(&report_path)
            .unwrap()
            .after
            .is_some()
    );
    let rendered = compare(directory.path(), &["comparison.json", "--changes-only"]);
    assert!(rendered.status.success());
    assert!(
        String::from_utf8(rendered.stdout)
            .unwrap()
            .contains("Change +2.0 MiB")
    );
    let checked = check(
        directory.path(),
        &["comparison.json", "--max-memory-drop-mib", "0"],
    );
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let report: Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["outcome"], "passed");
    assert_eq!(report["checks"][0]["observed"], 0);
}

#[test]
fn checks_exact_limits_and_saves_a_report_for_exceeded_budgets() {
    let directory = tempfile::tempdir().unwrap();
    let timestamp = "2026-01-15T07:30:00+00:00";
    let mut before = sample(6, timestamp);
    before["cpu"]["total_percent"] = json!(20);
    before["pressure"]["io_full_percent"] = json!([0.1, 30.0, 40.0]);
    let mut after = sample(5, timestamp);
    after["cpu"]["total_percent"] = json!(35);
    after["pressure"]["windows_seconds"] = json!([60, 10, 300]);
    after["pressure"]["io_full_percent"] = json!([32.0, 0.3, 38.0]);
    write(&directory.path().join("before.json"), &before);
    write(&directory.path().join("after.json"), &after);

    let at_limits = check(
        directory.path(),
        &[
            "before.json",
            "after.json",
            "--max-cpu-increase-pp",
            "15",
            "--max-memory-drop-mib",
            "1",
            "--max-io-full-increase-pp",
            "0.20",
        ],
    );
    assert!(
        at_limits.status.success(),
        "{}",
        String::from_utf8_lossy(&at_limits.stderr)
    );
    let passed: Value = serde_json::from_slice(&at_limits.stdout).unwrap();
    assert_eq!(passed["outcome"], "passed");
    assert_eq!(passed["checks"][0]["observed"], 1500);
    assert_eq!(passed["checks"][1]["observed"], 1024 * 1024);
    assert_eq!(passed["checks"][2]["metric"], "io-full-10s-increase");
    assert_eq!(passed["checks"][2]["observed"], 20);

    let exceeded = check(
        directory.path(),
        &[
            "before.json",
            "after.json",
            "--max-cpu-increase-pp",
            "14.99",
            "--max-memory-drop-mib",
            "0",
            "--max-io-full-increase-pp",
            "0.19",
            "--output-file",
            "budget.json",
        ],
    );
    assert_eq!(exceeded.status.code(), Some(2));
    let report: Value =
        serde_json::from_slice(&fs::read(directory.path().join("budget.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "exceeded");
    assert!(
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|check| check["outcome"] == "exceeded")
    );
}

#[test]
fn distinguishes_an_inconclusive_check_from_an_observed_regression() {
    let directory = tempfile::tempdir().unwrap();
    let timestamp = "2026-01-15T07:30:00+00:00";
    let before = sample(6, timestamp);
    let mut after = sample(5, timestamp);
    after["cpu"]["total_percent"] = Value::Null;
    write(&directory.path().join("before.json"), &before);
    write(&directory.path().join("after.json"), &after);
    let run = |memory_limit| {
        check(
            directory.path(),
            &[
                "before.json",
                "after.json",
                "--max-cpu-increase-pp",
                "0",
                "--max-memory-drop-mib",
                memory_limit,
            ],
        )
    };
    let missing = run("1");
    assert_eq!(missing.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(report["outcome"], "inconclusive");
    assert_eq!(report["reason"], "missing-reading");
    assert_eq!(report["checks"][0]["before"], 0);
    assert!(report["checks"][0]["after"].is_null());
    assert!(report["checks"][0]["observed"].is_null());
    assert_eq!(run("0").status.code(), Some(2));

    after["stale"] = json!(true);
    write(&directory.path().join("after.json"), &after);
    let stale = run("0");
    assert_eq!(stale.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&stale.stdout).unwrap();
    assert_eq!(report["reason"], "stale-snapshot");
    assert_eq!(report["checks"][1]["outcome"], "exceeded");
}
