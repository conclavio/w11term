use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const OTHER: &str = "abababababababababababababababababababababababababababababababab";

fn fixture() -> Value {
    let file = json!({"bytes": 3, "sha256": ABC});
    let host = |id: usize| {
        json!({
            "pane_id": id, "display_name": format!("Host {id}"), "address": format!("dev@host{id}:22"),
            "reviewed_generation": 1, "status": "readable", "version": 1,
            "current": file, "first": file, "matches_expected": true, "change": "unchanged"
        })
    };
    json!({
        "kind": "ssh-group-file-comparison", "schema_version": 1, "mode": "sha256",
        "remote_path": "/opt/app", "expected_sha256": ABC,
        "completed_at": "2026-01-02T03:04:05-08:00", "first_completed_at": "2026-01-01T03:04:05-08:00",
        "counts": {"hosts": 2, "readable": 2, "unavailable": 0, "versions": 1},
        "hosts": [host(1), host(2)]
    })
}

fn run(dir: &Path, data: &Value, args: &[&str], code: i32) -> Value {
    fs::write(dir.join("report.json"), serde_json::to_vec(data).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(dir)
        .env_remove("LOCALAPPDATA")
        .env("W11TERM_DATA_DIR", dir)
        .args(["check-ssh-group-files", "report.json"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(code), "{result:?}");
    if result.stdout.is_empty() {
        assert!(!result.stderr.is_empty());
        return Value::Null;
    }
    assert!(result.stderr.is_empty(), "{result:?}");
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn a_saved_baseline_follows_unique_addresses_and_the_latest_file_not_the_pane() {
    use w11term::sftp::group_file_report::{FileChange, Report};
    let mut data = fixture();
    data["hosts"][1]["current"]["sha256"] = json!(OTHER);
    data["hosts"][1]["matches_expected"] = json!(false);
    data["hosts"][1]["version"] = json!(2);
    data["hosts"][1]["change"] = json!("changed");
    data["counts"]["versions"] = json!(2);
    let open = |data: &Value| Report::parse(&serde_json::to_vec(data).unwrap()).unwrap();
    let hosts = ["dev@host2:22".to_string(), "dev@host1:22".to_string()];
    let baseline = open(&data).baseline_for("/opt/app", &hosts).unwrap();
    let before = baseline.files[0].as_ref();
    assert_eq!(
        FileChange::between(before, Some((3, OTHER))),
        FileChange::Same
    );
    assert_eq!(
        FileChange::between(before, Some((3, ABC))),
        FileChange::Changed
    );
    assert_eq!(
        FileChange::between(before, Some((4, OTHER))),
        FileChange::Changed
    );
    assert_eq!(FileChange::between(before, None), FileChange::Lost);
    assert_eq!(
        FileChange::between(None, Some((3, OTHER))),
        FileChange::Recovered
    );
    assert_eq!(FileChange::between(None, None), FileChange::Unavailable);
    assert!(open(&data).baseline_for("/other", &hosts).is_err());
    assert!(open(&data).baseline_for("/opt/app", &hosts[..1]).is_err());
    for second in ["dev@host2:22", "dev@host1:23", "ops@host1:22"] {
        let wrong = [hosts[0].clone(), second.to_owned()];
        assert!(open(&data).baseline_for("/opt/app", &wrong).is_err());
    }
    data["hosts"][1]["address"] = json!("dev@host1:22");
    assert!(open(&data).baseline_for("/opt/app", &hosts).is_err());
}

#[test]
fn checks_the_whole_report_offline_and_can_pin_the_build_and_scope() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let report = fixture();
    fs::write(dir.join("build"), "abc").unwrap();
    let result = run(
        dir,
        &report,
        &[
            "--require-unchanged",
            "--require-path",
            "/opt/app",
            "--require-address",
            "dev@host1:22",
            "--require-address",
            "dev@host2:22",
            "--local-file",
            "build",
        ],
        0,
    );
    assert_eq!(result["status"], "passed");
    assert_eq!(result["expectation_source"], "local_file");
    assert_eq!(result["expected_sha256"], ABC);
    assert_eq!(
        run(dir, &report, &["--require-path", "/wrong"], 1)["path_matches"],
        false
    );
    assert_eq!(
        run(dir, &report, &["--require-address", "dev@other:22"], 1)["missing_addresses"],
        json!(["dev@other:22"])
    );
    let result = run(
        dir,
        &report,
        &[
            "--expected-sha256",
            &OTHER.to_uppercase(),
            "--output-file",
            "result.json",
        ],
        2,
    );
    assert_eq!(result["ok"], true);
    let file = fs::read(dir.join("result.json")).unwrap();
    let saved: Value = serde_json::from_slice(&file).unwrap();
    assert_eq!(saved["status"], "failed");
    assert_eq!(saved["hosts"][0]["matches_expected"], false);
    assert!(run(dir, &report, &["--output-file", "result.json"], 1).is_null());
    assert_eq!(file, fs::read(dir.join("result.json")).unwrap());
}

#[test]
fn distinguishes_changed_mixed_and_unavailable_files_from_complete_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut data = fixture();
    data["hosts"][1]["first"]["sha256"] = json!(OTHER);
    data["hosts"][1]["change"] = json!("changed");
    assert_eq!(run(dir, &data, &[], 0)["expectation_source"], "report");
    assert_eq!(
        run(dir, &data, &["--require-unchanged"], 2)["hosts"][1]["unchanged"],
        false
    );
    data["mode"] = json!("text");
    data["expected_sha256"] = Value::Null;
    for host in data["hosts"].as_array_mut().unwrap() {
        host["matches_expected"] = Value::Null;
    }
    data["hosts"][1]["current"]["sha256"] = json!(OTHER);
    data["hosts"][1]["change"] = json!("unchanged");
    data["hosts"][1]["version"] = json!(2);
    data["counts"]["versions"] = json!(2);
    assert_eq!(run(dir, &data, &[], 2)["versions"], 2);
    data["hosts"][1]["current"] = Value::Null;
    data["hosts"][1]["version"] = Value::Null;
    data["hosts"][1]["status"] = json!("unavailable");
    data["hosts"][1]["change"] = json!("lost");
    data["counts"] = json!({"hosts":2,"readable":1,"unavailable":1,"versions":1});
    assert_eq!(run(dir, &data, &[], 1)["status"], "inconclusive");
}

#[test]
fn rejects_inconsistent_evidence_and_conflicting_options_before_writing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for (pointer, value) in [
        ("/schema_version", json!(2)),
        ("/counts/hosts", json!(1)),
        ("/hosts/0/status", json!("unavailable")),
        ("/hosts/1/pane_id", json!(1)),
        ("/hosts/0/current/sha256", json!("truncated")),
        ("/hosts/0/current/bytes", json!(999_999_999)),
        ("/hosts/0/matches_expected", json!(false)),
        ("/hosts/1/change", json!("changed")),
        ("/hosts/1/version", json!(2)),
    ] {
        let mut report = fixture();
        *report.pointer_mut(pointer).unwrap() = value;
        assert!(run(dir, &report, &["--output-file", "out.json"], 1).is_null());
        assert!(!dir.join("out.json").exists());
    }
    assert!(
        run(
            dir,
            &fixture(),
            &["--local-file", "file", "--expected-sha256", ABC],
            1
        )
        .is_null()
    );
}

#[test]
fn baseline_checks_allow_distinct_versions_and_require_each_pair_to_be_readable() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let save = |value: &Value| {
        fs::write(dir.join("before.json"), serde_json::to_vec(value).unwrap()).unwrap()
    };
    let mut before = fixture();
    before["hosts"][1]["current"]["sha256"] = json!(OTHER);
    before["hosts"][1]["version"] = json!(2);
    before["hosts"][1]["matches_expected"] = json!(false);
    before["hosts"][1]["change"] = json!("changed");
    before["counts"]["versions"] = json!(2);
    save(&before);
    let mut after = before.clone();
    after["hosts"].as_array_mut().unwrap().reverse();
    for row in 0..2 {
        after["hosts"][row]["version"] = json!(row + 1);
        after["hosts"][row]["pane_id"] = json!(row + 31);
    }
    let args = ["--baseline", "before.json"];
    let verdict = run(dir, &after, &args, 0);
    assert_eq!(verdict["versions"], 2);
    assert_eq!(verdict["expectation_source"], "baseline");
    assert_eq!(verdict["baseline_completed_at"], before["completed_at"]);
    assert_eq!(verdict["hosts"][0]["baseline_sha256"], OTHER);
    assert_eq!(verdict["hosts"][0]["change_since_baseline"], "unchanged");
    assert_eq!(
        run(dir, &fixture(), &args, 2)["hosts"][1]["change_since_baseline"],
        "changed"
    );
    let mut gap = before.clone();
    gap["hosts"][1]["current"] = Value::Null;
    gap["hosts"][1]["status"] = json!("unavailable");
    gap["hosts"][1]["matches_expected"] = Value::Null;
    gap["hosts"][1]["version"] = Value::Null;
    gap["hosts"][1]["change"] = json!("lost");
    gap["counts"] = json!({"hosts":2,"versions":1,"unavailable":1,"readable":1});
    assert_eq!(
        run(dir, &gap, &args, 1)["hosts"][1]["change_since_baseline"],
        "lost"
    );
    save(&gap);
    let recovered = run(dir, &after, &args, 1);
    assert_eq!(recovered["hosts"][0]["change_since_baseline"], "recovered");
    assert!(recovered["hosts"][0]["matches_expected"].is_null());
    assert_eq!(recovered["complete"], false);
    assert!(
        run(
            dir,
            &after,
            &["--baseline", "before.json", "--expected-sha256", ABC],
            1
        )
        .is_null()
    );
    after["hosts"][0]["address"] = json!("dev@other:22");
    assert!(run(dir, &after, &args, 1).is_null());
}

#[test]
fn exact_rosters_require_unique_addresses_and_cover_every_pane() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut report = fixture();
    let mut args = [
        "--require-address",
        "dev@host2:22",
        "--exact-roster",
        "--require-address",
        "dev@host1:22",
    ];
    let verdict = run(dir, &report, &args, 0);
    assert_eq!(verdict["exact_roster"], true);
    assert_eq!(
        verdict["required_addresses"],
        json!(["dev@host1:22", "dev@host2:22"])
    );
    args[1] = "dev@host2:2222";
    assert!(run(dir, &report, &args, 1).is_null());
    args[1] = "dev@host2:22";
    let mut third = report["hosts"][0].clone();
    third["pane_id"] = json!(3);
    report["hosts"].as_array_mut().unwrap().push(third);
    report["counts"]["hosts"] = json!(3);
    report["counts"]["readable"] = json!(3);
    for address in ["dev@host1:22", "dev@host3:22"] {
        report["hosts"][2]["address"] = json!(address);
        assert!(run(dir, &report, &args, 1).is_null());
        // Minimum coverage still accepts additional addresses and duplicate panes.
        assert_eq!(run(dir, &report, &args[..2], 0)["complete"], true);
    }
}

#[test]
fn live_file_checks_validate_criteria_and_local_inputs_before_connecting() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("taken"), "retained").unwrap();
    for (extra, expected) in [
        ("--local-file absent --expected-sha256 bad", "SHA-256"),
        ("--require-unchanged", "Unknown live check option"),
        (
            "--exact-roster --require-address dev@east:22",
            "at least two",
        ),
        ("--exact-roster --exact-roster", "Repeated"),
        ("--attempts 0", "1..=20"),
        ("--attempts 21", "1..=20"),
        ("--attempts 2 --attempts 3", "repeated"),
        ("--interval 0", "1..=300"),
        ("--interval 301", "1..=300"),
        ("--interval 5", "at least two attempts"),
        ("--attempts 2", "Repeated checks need"),
        (
            &format!("--attempts 2 --expected-sha256 {ABC}"),
            "need --exact-roster",
        ),
        ("--require-address --exact-roster", "requires a value"),
        ("--path", "--path requires a value"),
        ("--output-file taken", "already exists"),
        (
            "--require-address dev@east:22 --require-address dev@east:22",
            "repeated",
        ),
        ("--tab 9", "repeated"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(temp.path())
            .env_remove("LOCALAPPDATA")
            .args([
                "--pid",
                "99999999",
                "check-live-ssh-group-files",
                "--window",
                "1",
                "--tab",
                "3",
                "--path",
                "/app",
            ])
            .args(extra.split_whitespace())
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let error: Value = serde_json::from_slice(&result.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(expected),
            "{error}"
        );
    }
    assert_eq!(fs::read(temp.path().join("taken")).unwrap(), b"retained");
}
