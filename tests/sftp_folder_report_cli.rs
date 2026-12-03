use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command};
use w11term::sftp::{
    FolderChange, FolderComparison, FolderDifference, FolderEntry, FolderFileCheck,
    FolderMatchedFile, FolderReportEndpoint, VerifiedFolderFile, write_folder_comparison_report,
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

fn cli(directory: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_w11term-cli"));
    command
        .current_dir(directory)
        .env("W11TERM_DATA_DIR", directory)
        .env_remove("LOCALAPPDATA")
        .arg("check-sftp-folder-comparison");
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
