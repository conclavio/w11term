use chrono::{DateTime, Local};
use serde_json::Value;
use std::{
    fs::{self, File},
    path::Path,
    process::{Command, Output},
};
use w11term::ssh::health::log_snapshot::archive;

fn run(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .arg("compare-ssh-logs")
        .args(args)
        .output()
        .unwrap()
}

fn report(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn compares_snapshots_and_saved_groups_offline_with_the_same_json() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    fs::write(
        path.join("old.txt"),
        "w11term SSH log snapshot\nSSH old@example:22\nSystem journal\nRetained live output\nOriginal log timestamps\n2 earlier live lines dropped\n\n\
        2026-11-01T00:05:00Z request 100 failed\nrequest 101 failed\nhealthy\n",
    ).unwrap();
    fs::write(
        path.join("new.txt"),
        "w11term SSH log snapshot\nSSH new@example:2222\nSystem journal\nFrom 2026-11-01T00:05:00Z · Before 2026-11-01T09:30:00Z\nOriginal log timestamps\n\n\
        request 201 failed\nrequest 202 failed\nrequest 203 failed\nrequest 204 failed\nrequest 205 failed\nnew alert\nhealthy\n",
    ).unwrap();

    let original = report(run(path, &["old.txt", "new.txt"]));
    assert_eq!(original["kind"], "w11term-ssh-log-comparison");
    assert_eq!(original["version"], 1);
    assert_eq!(original["metadata"]["view"]["scope"], "all");
    assert_eq!(original["metadata"]["counts"]["new"], 6);
    assert_eq!(original["metadata"]["counts"]["missing"], 2);
    assert_eq!(original["metadata"]["counts"]["unchanged"], 1);
    assert_eq!(original["rows"].as_array().unwrap().len(), 8);

    let rule = "[0-9]+";
    let archived = path.join("pair.w11log");
    archive::write(
        &mut File::create(&archived).unwrap(),
        [
            ("old.txt".into(), File::open(path.join("old.txt")).unwrap()),
            ("new.txt".into(), File::open(path.join("new.txt")).unwrap()),
        ],
        Some(rule),
    )
    .unwrap();
    let view = [
        "--category",
        "all",
        "--sort",
        "change",
        "--filter",
        r"^(request \* failed|new alert)$",
        "--regex",
        "--match-case",
        "--swap",
    ];
    let mut raw_args = vec!["old.txt", "new.txt", "--group-regex", rule];
    raw_args.extend(view);
    let direct = report(run(path, &raw_args));
    let mut saved_args = vec!["pair.w11log"];
    saved_args.extend(view);
    fs::rename(path.join("old.txt"), path.join("moved-old.txt")).unwrap();
    fs::rename(path.join("new.txt"), path.join("moved-new.txt")).unwrap();
    let saved = report(run(path, &saved_args));
    assert_eq!(saved, direct);
    assert_eq!(saved["metadata"]["grouping_regex"], rule);
    assert_eq!(saved["metadata"]["before"]["file_name"], "new.txt");
    assert_eq!(saved["metadata"]["after"]["dropped_lines"], 2);
    let scope = &saved["metadata"]["before"]["scope"];
    for (bound, value) in [
        ("from", "2026-11-01T00:05:00Z"),
        ("before", "2026-11-01T09:30:00Z"),
    ] {
        assert_eq!(
            scope[bound],
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Local)
                .to_rfc3339()
        );
    }
    let rows = saved["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["message"], "request * failed");
    assert_eq!(rows[0]["category"], "frequency");
    assert_eq!(rows[0]["delta"], -3);
    assert_eq!(rows[0]["before_line"], 1);
    assert_eq!(rows[0]["after_line"], 3);
    assert_eq!(rows[1]["category"], "missing");
    assert!(rows[1]["after_line"].is_null());

    let args = [
        "pair.w11log",
        "--clear-grouping",
        "--output-file",
        "result.json",
    ];
    let receipt = report(run(path, &args));
    assert_eq!(receipt["ok"], true);
    let written = fs::read(path.join("result.json")).unwrap();
    let restored: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(restored, original);
    let refused = run(path, &args);
    assert!(!refused.status.success());
    assert_eq!(fs::read(path.join("result.json")).unwrap(), written);
}

#[test]
fn rejects_invalid_arguments_and_malformed_inputs_without_creating_a_report() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path();
    fs::write(path.join("broken.w11log"), b"invalid archive").unwrap();
    for args in [
        vec!["broken.w11log", "--regex"],
        vec!["broken.w11log", "--filter", "--swap"],
        vec!["broken.w11log", "--clear-grouping", "--group-regex", "x"],
        vec!["broken.w11log", "--sort", "unknown"],
        vec!["broken.w11log", "--output-file", "bad.json"],
    ] {
        let output = run(path, &args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["ok"], false);
    }
    assert!(!path.join("bad.json").exists());
}
