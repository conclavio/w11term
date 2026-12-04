use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command};
use w11term::sftp::{
    FolderChange, FolderComparison, FolderComparisonReport, FolderDifference, FolderEntry,
    FolderFileCheck, FolderMatchedFile, FolderReportEndpoint, VerifiedFolderFile,
    folder_check::{Criteria, DeploymentPolicy},
    write_folder_comparison_report,
};

fn fixture(directory: &Path) {
    let file: FolderEntry =
        serde_json::from_value(json!({"kind": 0o100000, "size": 3, "mtime": 1_700_000_000}))
            .unwrap();
    let mut changed_file = file;
    changed_file.size = Some(5);
    let mut unmeasured_file = file;
    unmeasured_file.mtime = None;
    let mut differences: Vec<_> = [
        "configuration/other.txt",
        "config/service.toml",
        "config/expected/change.txt",
    ]
    .into_iter()
    .map(|path| FolderDifference {
        path: path.into(),
        change: FolderChange::Metadata,
        reference: Some(file),
        current: Some(changed_file),
    })
    .collect();
    differences.push(FolderDifference {
        path: "secrets/token".into(),
        change: FolderChange::Unknown,
        reference: Some(file),
        current: Some(unmeasured_file),
    });
    let report = FolderComparison {
        reference_root: "/releases/before".into(),
        current_root: "/releases/current".into(),
        metadata_changed: 3,
        unknown: 1,
        matching: 3,
        differences,
        matching_files: ["bin/tool", "checked/same.txt", "docs/help.md"]
            .into_iter()
            .map(|path| FolderMatchedFile {
                path: path.into(),
                reference: file,
                current: file,
            })
            .collect(),
        ..Default::default()
    };
    let checks = BTreeMap::from([
        ("bin/tool".into(), sha256_check("b")),
        ("checked/same.txt".into(), sha256_check("a")),
        ("config/service.toml".into(), sha256_check("b")),
    ]);
    let mut bytes = Vec::new();
    write_folder_comparison_report(
        &mut bytes,
        FolderReportEndpoint {
            host: "current.example".into(),
            port: 2200,
            user: "ops".into(),
        },
        &report,
        &checks,
        Some(("ops@before.example:22", "ops@current.example:2200")),
    )
    .unwrap();
    fs::write(directory.join("report.json"), &bytes).unwrap();
    let mut legacy: Value = serde_json::from_slice(&bytes).unwrap();
    legacy.as_object_mut().unwrap().remove("matching_files");
    fs::write(
        directory.join("legacy.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
}

fn sha256_check(current: &str) -> FolderFileCheck {
    FolderFileCheck {
        completed_at_unix_seconds: Some(1_700_000_050),
        digests: VerifiedFolderFile {
            reference_sha256: "a".repeat(64),
            current_sha256: current.repeat(64),
        },
    }
}

#[test]
fn verifies_saved_deployment_settings_offline_and_exits_on_local_findings() {
    use w11term::sftp::{
        DeploymentCheckSettings, FolderInventory, FolderOrigin,
        folder_check::{SourcePolicy, write_policy},
        write_folder_reference,
    };

    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let reference_file = root.join("known good.w11folder");
    let policy_file = root.join("fleet policy.json");
    let settings = DeploymentCheckSettings {
        reference_file: reference_file.clone(),
        policy_file: policy_file.clone(),
        current_root: "/deployment".into(),
        earlier_evidence: None,
        timeout_seconds: 30,
    };
    write_folder_reference(
        fs::File::create(&reference_file).unwrap(),
        &FolderInventory {
            root: "/baseline".into(),
            origin: FolderOrigin::Remote,
            entries: BTreeMap::new(),
            saved_source: None,
            sha256: BTreeMap::new(),
            inventory_scope: None,
        },
        Some("test@reference.example:22".into()),
    )
    .unwrap();
    write_policy(
        Criteria::default(),
        &mut fs::File::create(&policy_file).unwrap(),
    )
    .unwrap();
    settings.save(&root.join("settings.json")).unwrap();
    let run = || {
        command(root, "verify-sftp-deployment-settings")
            .arg("settings.json")
            .output()
            .unwrap()
    };

    let ready = run();
    assert!(ready.status.success(), "{ready:?}");
    let reply: Value = serde_json::from_slice(&ready.stdout).unwrap();
    assert_eq!(
        reply["result"]["options"]["reference_file"],
        json!(reference_file)
    );
    assert_eq!(reply["result"]["check"]["ready"], true);
    assert_eq!(reply["result"]["check"]["baseline"]["path"], "/baseline");
    assert_eq!(reply["result"]["check"]["earlier_comparison"], Value::Null);

    write_policy(
        Criteria {
            require_matching_sha256: ["verify.txt".into()].into(),
            reference: SourcePolicy {
                root: Some("/other".into()),
                destination: Some("test@elsewhere.example:22".into()),
            },
            current: SourcePolicy {
                root: Some("/other-deployment".into()),
                destination: Some("test@checked.example:22".into()),
            },
            ..Criteria::default()
        },
        &mut fs::File::create(&policy_file).unwrap(),
    )
    .unwrap();
    let findings = run();
    assert_eq!(findings.status.code(), Some(2), "{findings:?}");
    let reply: Value = serde_json::from_slice(&findings.stdout).unwrap();
    let check = &reply["result"]["check"];
    assert_eq!(reply["ok"], true);
    assert_eq!(check["ready"], false);
    assert_eq!(check["missing_baseline_sha256"], json!(["verify.txt"]));
    assert_eq!(
        check["source_issues"],
        json!([
            {"side":"reference", "field":"path", "expected":"/other", "recorded":"/baseline"},
            {"side":"reference", "field":"ssh_destination", "expected":"test@elsewhere.example:22",
             "recorded":"test@reference.example:22"},
            {"side":"current", "field":"path", "expected":"/other-deployment", "recorded":"/deployment"}
        ])
    );

    fs::write(reference_file, b"not a baseline").unwrap();
    let invalid = run();
    assert_eq!(invalid.status.code(), Some(1), "{invalid:?}");
    assert!(invalid.stdout.is_empty(), "{invalid:?}");
    let reply: Value = serde_json::from_slice(&invalid.stderr).unwrap();
    assert!(
        reply["error"]
            .as_str()
            .unwrap()
            .contains("Invalid saved folder reference")
    );
}

fn cli(directory: &Path) -> Command {
    command(directory, "check-sftp-folder-comparison")
}

fn command(directory: &Path, verb: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_w11term-cli"));
    command
        .current_dir(directory)
        .env("W11TERM_DATA_DIR", directory)
        .env_remove("LOCALAPPDATA")
        .arg(verb);
    command
}

fn run(directory: &Path, args: &[&str], exit_code: i32) -> Value {
    let output = cli(directory).args(args).output().unwrap();
    assert_eq!(output.status.code(), Some(exit_code), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn counts_scoped_changes_once_and_enforces_the_budget() {
    let temp = tempfile::tempdir().unwrap();
    fixture(temp.path());
    let args = [
        "report.json",
        "--path-prefix",
        "config",
        "--exclude-path-prefix",
        "config/expected",
        "--path-prefix",
        "bin/tool",
    ];
    let result = run(temp.path(), &args, 2);
    assert_eq!(result["format"], "w11term-sftp-folder-comparison-check");
    assert_eq!(result["schema_version"], 1);
    assert_eq!(result["status"], "exceeded");
    assert_eq!(result["observed_paths"], 2);
    assert_eq!(result["changed_path_count"], 2);
    assert_eq!(result["changed_paths"][0]["path"], "bin/tool");
    assert!(result["changed_paths"][0]["metadata_change"].is_null());
    assert_eq!(result["changed_paths"][1]["path"], "config/service.toml");
    assert_eq!(
        result["changed_paths"][1]["metadata_change"],
        "metadata_changed"
    );
    assert_eq!(
        result["changed_paths"][1]["sha256"]["current_sha256"],
        "b".repeat(64)
    );
    assert_eq!(
        result["reference"]["ssh_destination"],
        "ops@before.example:22"
    );
    assert_eq!(result["current"]["path"], "/releases/current");

    let mut args = args.to_vec();
    args.extend(["--max-changed-paths", "2", "--output-file", "check.json"]);
    let receipt = run(temp.path(), &args, 0);
    assert_eq!(receipt["ok"], true);
    let saved_file = temp.path().join("check.json");
    let saved: Value = serde_json::from_slice(&fs::read(saved_file).unwrap()).unwrap();
    assert_eq!(saved["status"], "passed");
    assert_eq!(
        cli(temp.path()).args(&args).output().unwrap().status.code(),
        Some(1)
    );
}

#[test]
fn deployment_report_replays_the_recorded_policy_unless_criteria_are_explicit() {
    let temp = tempfile::tempdir().unwrap();
    fixture(temp.path());
    let mut report = FolderComparisonReport::open(&temp.path().join("report.json")).unwrap();
    report
        .comparison
        .differences
        .retain(|row| row.change != FolderChange::Unknown);
    report.comparison.unknown = 0;
    report.deployment_policy = Some(DeploymentPolicy::new(
        &temp.path().join("external-policy.json"),
        Criteria {
            max_changed_paths: 4,
            ..Default::default()
        },
    ));
    let output = fs::File::create(temp.path().join("deployment.json")).unwrap();
    report.write(output).unwrap();

    let replay = run(temp.path(), &["deployment.json"], 0);
    assert_eq!(replay["changed_path_count"], 4);
    assert_eq!(replay["criteria"]["max_changed_paths"], 4);
    let explicit = run(
        temp.path(),
        &["deployment.json", "--max-changed-paths", "0"],
        2,
    );
    assert_eq!(explicit["criteria"]["max_changed_paths"], 0);
    let saved = run(
        temp.path(),
        &["deployment.json", "--output-file", "outcome.json"],
        0,
    );
    assert_eq!(saved["ok"], true);
    let written: Value =
        serde_json::from_slice(&fs::read(temp.path().join("outcome.json")).unwrap()).unwrap();
    assert_eq!(written, replay);
}

#[test]
fn requires_captured_hashes_and_reports_unobserved_scopes_in_legacy_reports() {
    let temp = tempfile::tempdir().unwrap();
    fixture(temp.path());
    let args = [
        "--path-prefix",
        "docs",
        "--path-prefix",
        "checked",
        "--require-matching-sha256",
        "checked/same.txt",
    ];
    let old = run(
        temp.path(),
        &[&["legacy.json"], args.as_slice()].concat(),
        1,
    );
    assert_eq!(old["status"], "inconclusive");
    assert_eq!(old["report_has_matching_file_rows"], false);
    assert_eq!(old["unobserved_path_prefixes"], json!(["docs"]));
    assert_eq!(old["required_sha256"]["checked/same.txt"], "match");

    let mut new_args = [&["report.json"], args.as_slice()].concat();
    let current = run(temp.path(), &new_args, 0);
    assert_eq!(current["observed_paths"], 2);
    new_args.extend(["--require-matching-sha256", "docs/help.md"]);
    let missing = run(temp.path(), &new_args, 1);
    assert_eq!(missing["required_sha256"]["docs/help.md"], "missing");
}

#[test]
fn hash_mismatch_exceeds_even_a_larger_budget_and_unknowns_are_inconclusive() {
    let temp = tempfile::tempdir().unwrap();
    fixture(temp.path());
    let result = run(
        temp.path(),
        &["report.json", "--max-changed-paths", "100"],
        1,
    );
    assert_eq!(result["status"], "inconclusive");
    assert_eq!(result["needs_inspection_paths"], json!(["secrets/token"]));
    let result = run(
        temp.path(),
        &[
            "report.json",
            "--max-changed-paths",
            "100",
            "--require-matching-sha256",
            "bin/tool",
        ],
        2,
    );
    assert_eq!(result["required_sha256"]["bin/tool"], "mismatch");
    assert_eq!(result["needs_inspection_paths"], json!(["secrets/token"]));

    let invalid = cli(temp.path())
        .args(["report.json", "--path-prefix", "../config"])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(1));
    let error: Value = serde_json::from_slice(&invalid.stderr).unwrap();
    assert_eq!(error["ok"], false);
}

#[test]
fn saved_policy_repeats_inline_scope_budget_digest_and_source_requirements() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path();
    fixture(directory);
    let criteria = [
        "--path-prefix",
        "checked",
        "--exclude-path-prefix",
        "checked/generated",
        "--max-changed-paths",
        "0",
        "--require-matching-sha256",
        "checked/same.txt",
        "--reference-root",
        "/releases/before",
        "--current-root",
        "/releases/current",
        "--reference-destination",
        "ops@before.example:22",
        "--current-destination",
        "ops@current.example:2200",
    ];
    let save = || {
        command(directory, "save-sftp-folder-check-policy")
            .args(criteria)
            .args(["--output-file", "deployment.json"])
            .output()
            .unwrap()
    };
    let result = save();
    assert!(result.status.success(), "{result:?}");
    let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(receipt["ok"], true);
    let path = directory.join("deployment.json");
    let written = fs::read(&path).unwrap();
    let document: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(document["format"], "w11term-sftp-folder-check-policy");
    assert_eq!(document["schema_version"], 1);
    assert_eq!(document["criteria"]["current"]["root"], "/releases/current");
    assert_eq!(save().status.code(), Some(1));
    assert_eq!(fs::read(&path).unwrap(), written);

    let with_bom = [b"\xef\xbb\xbf".as_slice(), &written].concat();
    fs::write(&path, with_bom).unwrap();
    let mut inline_args = vec!["report.json"];
    inline_args.extend(criteria);
    let inline = run(directory, &inline_args, 0);
    let saved = run(
        directory,
        &["report.json", "--policy", "deployment.json"],
        0,
    );
    assert_eq!(saved, inline);
    assert_eq!(saved["required_sha256"]["checked/same.txt"], "match");

    let mut changed_report: Value =
        serde_json::from_slice(&fs::read(directory.join("report.json")).unwrap()).unwrap();
    changed_report["current"]["path"] = json!("/releases/unexpected");
    fs::write(
        directory.join("other.json"),
        serde_json::to_vec(&changed_report).unwrap(),
    )
    .unwrap();
    let unexpected = run(directory, &["other.json", "--policy", "deployment.json"], 2);
    assert_eq!(unexpected["changed_path_count"], 0);
    assert_eq!(
        unexpected["source_issues"],
        json!([{
            "side": "current",
            "field": "path",
            "expected": "/releases/current",
            "recorded": "/releases/unexpected"
        }])
    );

    changed_report["reference"] = json!({"origin": "windows", "path": r"C:\backups\reference"});
    fs::write(
        directory.join("other.json"),
        serde_json::to_vec(&changed_report).unwrap(),
    )
    .unwrap();
    let missing = run(
        directory,
        &[
            "other.json",
            "--path-prefix",
            "checked",
            "--reference-destination",
            "ops@before.example:22",
        ],
        1,
    );
    assert_eq!(
        missing["source_issues"],
        json!([{
            "side": "reference",
            "field": "ssh_destination",
            "expected": "ops@before.example:22",
            "recorded": null
        }])
    );
}

#[test]
fn invalid_policies_and_mixed_inline_criteria_fail_before_publishing_a_check() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path();
    fixture(directory);
    let file = directory.join("deployment.json");
    let valid = json!({
        "format": "w11term-sftp-folder-check-policy",
        "schema_version": 1,
        "criteria": {"path_prefixes": ["checked"]}
    });
    for (document, message) in [
        (
            json!({"schema_version": 2}),
            "Unsupported folder check policy version",
        ),
        (
            json!({"path_prefixes": ["checked"], "require_matching_sha256": ["config/service.toml"]}),
            "falls outside the selected scope",
        ),
        (
            json!({"path_prefixes": ["../checked"]}),
            "relative SFTP path",
        ),
        (json!({"max_changed_path": 2}), "unknown field"),
    ] {
        let mut invalid = valid.clone();
        if document.get("schema_version").is_some() {
            invalid["schema_version"] = document["schema_version"].clone();
        } else {
            invalid["criteria"] = document;
        }
        fs::write(&file, serde_json::to_vec(&invalid).unwrap()).unwrap();
        let args = [
            "report.json",
            "--policy",
            "deployment.json",
            "--output-file",
            "check.json",
        ];
        let result = cli(directory).args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let failure: Value = serde_json::from_slice(&result.stderr).unwrap();
        assert!(
            failure["error"].as_str().unwrap().contains(message),
            "{failure}"
        );
        assert!(!directory.join("check.json").exists());
    }

    fs::write(&file, serde_json::to_vec(&valid).unwrap()).unwrap();
    let mixed = cli(directory)
        .args([
            "report.json",
            "--policy",
            "deployment.json",
            "--max-changed-paths",
            "0",
        ])
        .output()
        .unwrap();
    assert_eq!(mixed.status.code(), Some(1));
    let error: Value = serde_json::from_slice(&mixed.stderr).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("Use --policy by itself")
    );
}
