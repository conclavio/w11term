use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    process::{Command, Output},
};
use w11term::sftp::{
    DeploymentCheckSettings, FolderEntry, FolderInventory, FolderOrigin, TransferCancel,
    deployment_evidence::{EarlierEvidence, Export},
    deployment_settings_bundle,
    folder_check::{Criteria, write_policy},
    write_folder_reference,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

fn inputs(directory: &Path) -> DeploymentCheckSettings {
    let reference_file = directory.join("known good.w11folder");
    let policy_file = directory.join("fleet policy.json");
    baseline(&reference_file, "test@reference.example:22");
    write_policy(
        Criteria::default(),
        &mut File::create(&policy_file).unwrap(),
    )
    .unwrap();
    DeploymentCheckSettings {
        reference_file,
        policy_file,
        current_root: "/deployment".into(),
        earlier_evidence: None,
        timeout_seconds: 41,
    }
}

fn baseline(path: &Path, destination: &str) {
    write_folder_reference(
        File::create(path).unwrap(),
        &FolderInventory {
            root: "/baseline".into(),
            origin: FolderOrigin::Remote,
            entries: BTreeMap::new(),
            saved_source: None,
            sha256: BTreeMap::new(),
            inventory_scope: None,
        },
        Some(destination.into()),
    )
    .unwrap();
}

fn evidence(path: &Path, policy: &str) {
    let run = json!({
        "format": "w11term-sftp-deployment-batch",
        "schema_version": 1,
        "status": "inconclusive",
        "reference": { "path": "/baseline", "saved_unix_seconds": 1 },
        "policy": policy,
        "targets": [{ "pane": 1, "path": "/deployment", "error": "Unavailable" }]
    });
    Export::new(path.to_owned())
        .unwrap()
        .publish(&run, &TransferCancel::default())
        .unwrap();
}

fn cli(verb: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_w11term-cli"));
    command.arg(verb);
    command
}

fn bundle(settings: &Path, destination: &Path) -> Output {
    cli("bundle-sftp-deployment-settings")
        .arg(settings)
        .arg("--output-file")
        .arg(destination)
        .output()
        .unwrap()
}

fn unpack(bundle: &Path, destination: &Path) -> Output {
    cli("unpack-sftp-deployment-settings")
        .arg(bundle)
        .arg("--output-directory")
        .arg(destination)
        .output()
        .unwrap()
}

fn inspect(bundle: &Path, temporary: &Path) -> Output {
    cli("inspect-sftp-deployment-settings-package")
        .arg(bundle)
        .env("TEMP", temporary)
        .env("TMP", temporary)
        .output()
        .unwrap()
}

fn success(output: Output) -> Value {
    reply(output, 0)
}

fn reply(output: Output, exit: i32) -> Value {
    assert_eq!(output.status.code(), Some(exit), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    reply["result"].clone()
}

fn compare(before: &Path, after: &Path) -> Output {
    cli("compare-sftp-deployment-settings-packages")
        .args([before, after])
        .output()
        .unwrap()
}

fn compare_markdown(before: &Path, after: &Path) -> Command {
    let mut command = cli("compare-sftp-deployment-settings-packages");
    command
        .arg(before)
        .arg(after)
        .args(["--format", "markdown"]);
    command
}

fn failure(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(reply["ok"], false);
    assert!(
        reply["error"].as_str().unwrap().contains(expected),
        "{reply}"
    );
}

fn live_failure(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], false);
    assert!(
        reply["error"].as_str().unwrap().contains(expected),
        "{reply}"
    );
}

#[test]
fn single_deployment_with_earlier_evidence_rejects_before_staging_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = inputs(directory.path());
    let earlier = directory.path().join("earlier.zip");
    evidence(&earlier, "policy.json");
    settings.earlier_evidence = Some(EarlierEvidence::Unpinned(earlier));
    let file = directory.path().join("settings.json");
    settings.save(&file).unwrap();
    fs::remove_file(&settings.reference_file).unwrap();
    live_failure(
        cli("check-sftp-deployment")
            .arg("--settings")
            .arg(&file)
            .args(["--current-pane", "4"])
            .output()
            .unwrap(),
        "Use check-sftp-deployments with settings that include earlier evidence",
    );
}

#[test]
fn a_referenced_directory_is_rejected_by_verify_pack_and_live_check() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = inputs(directory.path());
    settings.reference_file = directory.path().join("baseline folder");
    fs::create_dir(&settings.reference_file).unwrap();
    let file = directory.path().join("settings.json");
    settings.save(&file).unwrap();
    let output = directory.path().join("deployment.w11rollout");
    let expected = "Unexpected local path type";

    failure(
        cli("verify-sftp-deployment-settings")
            .arg(&file)
            .output()
            .unwrap(),
        expected,
    );
    failure(bundle(&file, &output), expected);
    live_failure(
        cli("check-sftp-deployments")
            .arg("--settings")
            .arg(&file)
            .args(["--current-pane", "4"])
            .output()
            .unwrap(),
        expected,
    );
    assert!(!output.exists());
}

#[test]
fn restores_exact_inputs_with_a_pin_after_the_source_folder_is_gone() {
    let local = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir_in(local.path()).unwrap();
    let mut settings = inputs(source.path());
    let earlier = source.path().join("previous run.zip");
    evidence(&earlier, "before.json");
    settings.earlier_evidence = Some(EarlierEvidence::Unpinned(earlier.clone()));
    let original = [&settings.reference_file, &settings.policy_file, &earlier]
        .map(|path| fs::read(path).unwrap());
    let legacy = source.path().join("legacy.json");
    fs::write(
        &legacy,
        serde_json::to_vec(&json!({
            "format": "w11term-sftp-deployment-settings",
            "schema_version": 2,
            "options": settings
        }))
        .unwrap(),
    )
    .unwrap();
    let path = local.path().join("fleet.w11rollout");
    let packed = success(bundle(&legacy, &path));
    assert_eq!(packed["bundle"], json!(path));
    assert_eq!(packed["check"]["ready"], false);
    assert_eq!(packed["check"]["earlier_comparison"]["eligible_reports"], 0);

    let pinned = source.path().join("pinned.json");
    let expected = settings.save(&pinned).unwrap().unwrap();
    fs::remove_file(&earlier).unwrap();
    evidence(&earlier, "replacement.json");
    let rejected = local.path().join("rejected.w11rollout");
    failure(bundle(&pinned, &rejected), "SHA-256 differs");
    assert!(!rejected.exists());
    source.close().unwrap();

    let temporary = tempfile::tempdir_in(local.path()).unwrap();
    let inspected = inspect(&path, temporary.path());
    assert_eq!(inspected.status.code(), Some(2), "{inspected:?}");
    let reply: Value = serde_json::from_slice(&inspected.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["result"]["current_root"], "/deployment");
    assert_eq!(reply["result"]["timeout_seconds"], 41);
    assert_eq!(reply["result"]["check"], packed["check"]);
    assert_eq!(fs::read_dir(temporary.path()).unwrap().count(), 0);

    let prepared = deployment_settings_bundle::prepare(&path, &TransferCancel::default()).unwrap();
    let prepared_settings = prepared.options();
    let stage = prepared_settings
        .reference_file
        .parent()
        .unwrap()
        .to_owned();
    assert_eq!(
        [
            prepared_settings.reference_file.as_path(),
            prepared_settings.policy_file.as_path(),
            prepared_settings.earlier_evidence.as_ref().unwrap().path(),
        ]
        .map(|path| fs::read(path).unwrap()),
        original
    );
    drop(prepared);
    assert!(!stage.exists());

    let destination = local.path().join("different install");
    let restored = success(unpack(&path, &destination));
    let settings_path = destination.join("deployment-settings.json");
    assert_eq!(restored["settings"], json!(settings_path));
    assert_eq!(restored["directory"], json!(destination));
    assert_eq!(restored["check"]["ready"], false);
    let restored_settings = DeploymentCheckSettings::load(&settings_path).unwrap();
    assert_eq!(restored_settings.current_root, "/deployment");
    assert_eq!(restored_settings.timeout_seconds, 41);
    let Some(EarlierEvidence::Pinned { path, sha256 }) = restored_settings.earlier_evidence else {
        panic!("expected a restored SHA-256 pin");
    };
    let EarlierEvidence::Pinned {
        sha256: original_pin,
        ..
    } = expected
    else {
        panic!("expected a saved SHA-256 pin");
    };
    assert_eq!(sha256, original_pin);
    assert_eq!(path, destination.join("earlier.zip"));
    assert_eq!(
        [
            restored_settings.reference_file,
            restored_settings.policy_file,
            path
        ]
        .map(|path| fs::read(path).unwrap()),
        original
    );
    let stored: Value = serde_json::from_slice(&fs::read(settings_path).unwrap()).unwrap();
    assert_eq!(stored["schema_version"], 3);
    assert_eq!(stored["options"]["reference_file"], "baseline.w11folder");
    assert_eq!(stored["options"]["policy_file"], "policy.json");
    assert_eq!(stored["options"]["earlier_evidence"]["path"], "earlier.zip");
}

#[test]
fn rejects_a_modified_payload_with_a_valid_zip_crc_and_protects_existing_destinations() {
    let local = tempfile::tempdir().unwrap();
    let settings = inputs(local.path());
    let source = local.path().join("settings.json");
    settings.save(&source).unwrap();
    let path = local.path().join("plain.w11rollout");
    assert_eq!(success(bundle(&source, &path))["check"]["ready"], true);
    let temporary = tempfile::tempdir_in(local.path()).unwrap();
    let inspected = success(inspect(&path, temporary.path()));
    assert_eq!(inspected["check"]["ready"], true);
    assert!(inspected["check"]["earlier_comparison"].is_null());
    assert_eq!(fs::read_dir(temporary.path()).unwrap().count(), 0);
    let plain = local.path().join("plain restored");
    assert_eq!(success(unpack(&path, &plain))["check"]["ready"], true);
    assert!(
        DeploymentCheckSettings::load(&plain.join("deployment-settings.json"))
            .unwrap()
            .earlier_evidence
            .is_none()
    );
    let packed = fs::read(&path).unwrap();
    failure(bundle(&source, &path), "destination already exists");
    assert_eq!(fs::read(&path).unwrap(), packed);

    let destination = local.path().join("existing");
    fs::create_dir(&destination).unwrap();
    fs::write(destination.join("keep.txt"), b"keep").unwrap();
    failure(unpack(&path, &destination), "destination already exists");
    assert_eq!(fs::read(destination.join("keep.txt")).unwrap(), b"keep");

    let mut archive = ZipArchive::new(File::open(&path).unwrap()).unwrap();
    let modified = local.path().join("modified.w11rollout");
    let mut output = ZipWriter::new(File::create(&modified).unwrap());
    for index in 0..archive.len() {
        let mut member = archive.by_index(index).unwrap();
        let name = member.name().unwrap();
        output
            .start_file(&name, SimpleFileOptions::default())
            .unwrap();
        if name == "policy.json" {
            let mut bytes = Vec::new();
            member.read_to_end(&mut bytes).unwrap();
            bytes[0] = b'!';
            output.write_all(&bytes).unwrap();
        } else {
            io::copy(&mut member, &mut output).unwrap();
        }
    }
    output.finish().unwrap();
    failure(
        inspect(&modified, temporary.path()),
        "SHA-256 differs for policy.json",
    );
    failure(compare(&path, &modified), "Verifying the after package");
    failure(compare(&modified, &path), "Verifying the before package");
    let rejected_report = local.path().join("rejected.md");
    failure(
        compare_markdown(&path, &modified)
            .arg("--output-file")
            .arg(&rejected_report)
            .output()
            .unwrap(),
        "Verifying the after package",
    );
    assert!(!rejected_report.exists());
    for command in ["check-sftp-deployment", "check-sftp-deployments"] {
        let output = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .args(["--pid", "4294967295", command, "--settings-package"])
            .arg(&modified)
            .args(["--current-pane", "1"])
            .env("TEMP", temporary.path())
            .env("TMP", temporary.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["ok"], false);
        assert!(
            reply["error"]
                .as_str()
                .unwrap()
                .contains("SHA-256 differs for policy.json"),
            "{reply}"
        );
    }
    assert_eq!(fs::read_dir(temporary.path()).unwrap().count(), 0);
    let rejected = local.path().join("rejected");
    failure(
        unpack(&modified, &rejected),
        "SHA-256 differs for policy.json",
    );
    assert!(!rejected.exists());
    assert!(fs::read_dir(local.path()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".w11term-rollout-")
    }));
}

#[test]
fn compares_verified_package_settings_and_separates_policy_formatting_from_criteria() {
    let local = tempfile::tempdir().unwrap();
    let mut settings = inputs(local.path());
    let before_settings = local.path().join("before.json");
    let before = local.path().join("before.w11rollout");
    let copy = local.path().join("before copy.w11rollout");
    let formatted = local.path().join("formatted.w11rollout");
    let after_settings = local.path().join("after.json");
    let after = local.path().join("after.w11rollout");
    settings.save(&before_settings).unwrap();
    success(bundle(&before_settings, &before));
    fs::copy(&before, &copy).unwrap();
    let unchanged = success(compare(&before, &copy));
    assert_eq!(unchanged["identical"], true);
    assert_eq!(unchanged["changes"]["earlier_evidence"], "absent");

    fs::OpenOptions::new()
        .append(true)
        .open(&settings.policy_file)
        .unwrap()
        .write_all(b"\n\n")
        .unwrap();
    success(bundle(&before_settings, &formatted));
    let formatting = reply(compare(&before, &formatted), 2);
    assert_eq!(formatting["changes"]["policy_file"], true);
    assert_eq!(formatting["changes"]["policy_criteria"], false);
    assert_eq!(formatting["changes"]["baseline_archive"], false);
    assert!(formatting.get("baseline_changes").is_none());
    assert!(formatting.get("policy_changes").is_none());
    assert_ne!(
        formatting["before"]["sha256"]["policy"],
        formatting["after"]["sha256"]["policy"]
    );

    baseline(&settings.reference_file, "test@refreshed.example:22");
    write_policy(
        Criteria {
            max_changed_paths: 2,
            ..Criteria::default()
        },
        &mut File::create(&settings.policy_file).unwrap(),
    )
    .unwrap();
    let earlier = local.path().join("previous run.zip");
    evidence(&earlier, "earlier policy.json");
    settings.earlier_evidence = Some(EarlierEvidence::Unpinned(earlier));
    settings.current_root = "/candidate".into();
    settings.timeout_seconds = 24;
    settings.save(&after_settings).unwrap();
    success(bundle(&after_settings, &after));
    let changes = reply(compare(&before, &after), 2);
    let explicit_json = cli("compare-sftp-deployment-settings-packages")
        .args([&before, &after])
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert_eq!(reply(explicit_json, 2), changes);
    assert_eq!(changes["identical"], false);
    assert_eq!(
        changes["changes"],
        json!({
            "remote_folder": true, "timeout": true, "baseline_archive": true,
            "policy_file": true, "policy_criteria": true, "earlier_evidence": "added"
        })
    );
    assert_eq!(changes["before"]["current_root"], "/deployment");
    assert_eq!(changes["after"]["current_root"], "/candidate");
    assert_eq!(changes["after"]["timeout_seconds"], 24);
    assert_eq!(changes["before"]["check"]["ready"], true);
    assert_eq!(changes["after"]["check"]["ready"], false);
    assert_eq!(changes["baseline_changes"]["paths"], json!([]));
    assert_eq!(
        changes["policy_changes"],
        json!({ "max_changed_paths": { "before": 0, "after": 2 } })
    );
    assert_eq!(
        reply(compare(&after, &before), 2)["changes"]["earlier_evidence"],
        "removed"
    );
    let markdown = compare_markdown(&before, &after).output().unwrap();
    assert_eq!(markdown.status.code(), Some(2));
    let markdown = String::from_utf8(markdown.stdout).unwrap();
    for line in [
        "# Deployment settings comparison",
        "- Preflight: **Ready**",
        "- Preflight: **Needs attention**",
        "- Maximum changed paths: 0 → 2",
        "- Earlier evidence: Added",
        "No recorded path or SHA-256 changes.",
    ] {
        assert!(markdown.contains(line), "Missing {line}");
    }
    assert!(!markdown.contains(&local.path().to_string_lossy().to_string()));

    let identical = compare_markdown(&before, &before).output().unwrap();
    assert!(identical.status.success());
    let identical = String::from_utf8(identical.stdout).unwrap();
    assert!(identical.contains("Package inputs match."));
    assert!(identical.contains("Baseline archives match."));
}

#[test]
fn compares_baseline_inventory_rows_and_recorded_hashes_offline() {
    let local = tempfile::tempdir().unwrap();
    let settings = inputs(local.path());
    let source = local.path().join("settings.json");
    settings.save(&source).unwrap();
    let before = local.path().join("before.w11rollout");
    let after = local.path().join("after.w11rollout");
    let entry = |kind, size, mtime| -> FolderEntry {
        serde_json::from_value(json!({ "kind": kind, "size": size, "mtime": mtime })).unwrap()
    };
    let file = entry(0o100000, Some(3), Some(7));
    let partial = entry(0o100000, Some(3), None);
    let mut inventory = FolderInventory {
        root: "/baseline".into(),
        origin: FolderOrigin::Remote,
        entries: BTreeMap::from([
            ("contents".into(), file),
            ("coverage-add".into(), file),
            ("coverage-drop".into(), file),
            ("metadata".into(), file),
            ("removed".into(), file),
            ("type".into(), file),
            ("uncertain".into(), partial),
        ]),
        saved_source: None,
        sha256: BTreeMap::from([
            ("contents".into(), "1".repeat(64)),
            ("coverage-drop".into(), "2".repeat(64)),
            ("metadata".into(), "5".repeat(64)),
            ("removed".into(), "6".repeat(64)),
        ]),
        inventory_scope: None,
    };
    let write = |inventory: &FolderInventory| {
        write_folder_reference(
            File::create(&settings.reference_file).unwrap(),
            inventory,
            Some("test@reference.example:22".into()),
        )
        .unwrap();
    };
    write(&inventory);
    success(bundle(&source, &before));
    inventory.entries.remove("removed");
    inventory.entries.insert("added".into(), file);
    inventory
        .entries
        .insert("metadata".into(), entry(0o100000, Some(3), Some(8)));
    inventory
        .entries
        .insert("type".into(), entry(0o040000, None, None));
    inventory.sha256.insert("contents".into(), "3".repeat(64));
    inventory
        .sha256
        .insert("coverage-add".into(), "4".repeat(64));
    inventory.sha256.remove("coverage-drop");
    inventory.sha256.remove("removed");
    inventory.sha256.insert("added".into(), "7".repeat(64));
    write(&inventory);
    success(bundle(&source, &after));
    let compared = reply(compare(&before, &after), 2);
    let changes = &compared["baseline_changes"];
    assert_eq!(changes["before_entries"], 7);
    assert_eq!(changes["after_entries"], 7);
    assert_eq!(changes["before_hashed_files"], 4);
    assert_eq!(changes["after_hashed_files"], 4);
    assert_eq!(
        changes["counts"],
        json!({
            "added": 1, "removed": 1, "types_changed": 1, "metadata_changed": 1,
            "needs_inspection": 1, "sha256_changed": 1, "sha256_added": 1, "sha256_removed": 1,
        })
    );
    let paths = changes["paths"].as_array().unwrap();
    assert_eq!(
        paths
            .iter()
            .map(|row| row["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "added",
            "contents",
            "coverage-add",
            "coverage-drop",
            "metadata",
            "removed",
            "type",
            "uncertain"
        ]
    );
    assert_eq!(paths[0]["entry_change"], "CurrentOnly");
    assert_eq!(paths[0]["after_sha256"], "7".repeat(64));
    assert!(paths[0].get("before_sha256").is_none());
    assert!(paths[0].get("sha256_change").is_none());
    assert!(paths[1].get("entry_change").is_none());
    assert_eq!(paths[1]["before"], paths[1]["after"]);
    assert_eq!(
        paths[1]["sha256_change"],
        json!({"before": "1".repeat(64), "after": "3".repeat(64)})
    );
    assert_eq!(
        paths[1]["before_sha256"],
        paths[1]["sha256_change"]["before"]
    );
    assert_eq!(paths[1]["after_sha256"], paths[1]["sha256_change"]["after"]);
    assert!(paths[2]["sha256_change"]["before"].is_null());
    assert!(paths[3]["sha256_change"]["after"].is_null());
    assert_eq!(paths[4]["entry_change"], "Metadata");
    assert_eq!(paths[4]["before_sha256"], "5".repeat(64));
    assert_eq!(paths[4]["after_sha256"], paths[4]["before_sha256"]);
    assert!(paths[4].get("sha256_change").is_none());
    assert_eq!(paths[5]["entry_change"], "ReferenceOnly");
    assert_eq!(paths[5]["before_sha256"], "6".repeat(64));
    assert!(paths[5].get("after_sha256").is_none());
    assert!(paths[5].get("sha256_change").is_none());
    assert_eq!(paths[6]["entry_change"], "Type");
    assert_eq!(paths[7]["entry_change"], "Unknown");

    let report_file = local.path().join("deployment review.md");
    let receipt = reply(
        compare_markdown(&before, &after)
            .arg("--output-file")
            .arg(&report_file)
            .output()
            .unwrap(),
        2,
    );
    assert_eq!(receipt["path"], report_file.to_string_lossy().as_ref());
    let report = fs::read_to_string(&report_file).unwrap();
    for line in [
        "- ` added ` · Added",
        "  - Before: Path absent",
        "- ` contents ` · SHA-256 changed",
        "- ` removed ` · Removed",
        "  - After: Path absent",
        "- ` uncertain ` · Needs inspection",
    ] {
        assert!(report.contains(line), "Missing {line}");
    }
    for digit in ['1', '3', '5', '6', '7'] {
        assert!(report.contains(&digit.to_string().repeat(64)));
    }
    failure(
        compare_markdown(&after, &before)
            .arg("--output-file")
            .arg(&report_file)
            .output()
            .unwrap(),
        "Saving",
    );
    assert_eq!(fs::read_to_string(&report_file).unwrap(), report);
}

#[test]
fn can_gate_candidate_packages_on_preserving_policy_checks() {
    let local = tempfile::tempdir().unwrap();
    let settings = inputs(local.path());
    let source = local.path().join("settings.json");
    settings.save(&source).unwrap();
    let make_package = |name, criteria| {
        write_policy(criteria, &mut File::create(&settings.policy_file).unwrap()).unwrap();
        let package = local.path().join(name);
        success(bundle(&source, &package));
        package
    };
    let mut approved_policy = Criteria {
        max_changed_paths: 5,
        ..Criteria::default()
    };
    approved_policy.current.destination = Some("ops@approved.example:22".into());
    let approved = make_package("approved.w11rollout", approved_policy.clone());
    let mut narrower_limit = approved_policy.clone();
    narrower_limit.max_changed_paths = 4;
    narrower_limit.reference.root = Some("/baseline".into());
    let stricter = make_package("stricter.w11rollout", narrower_limit);
    let mut weaker_policy = approved_policy.clone();
    weaker_policy.max_changed_paths = 6;
    weaker_policy
        .exclude_path_prefixes
        .insert("app/cache".into());
    weaker_policy.current.destination = None;
    let weaker = make_package("weaker.w11rollout", weaker_policy);
    approved_policy.current.destination = Some("ops@new.example:22".into());
    let retargeted = make_package("retargeted.w11rollout", approved_policy);

    assert_eq!(reply(compare(&approved, &stricter), 2)["identical"], false);
    let gate = |candidate: &Path| {
        let mut command = cli("compare-sftp-deployment-settings-packages");
        command
            .args([approved.as_path(), candidate])
            .arg("--require-preserved-policy");
        command
    };
    let passed = reply(gate(&stricter).output().unwrap(), 0);
    assert_eq!(
        passed["policy_assessment"],
        json!({"status": "preserved", "findings": []})
    );
    let blocked = reply(gate(&weaker).output().unwrap(), 2);
    assert_eq!(
        blocked["policy_assessment"],
        json!({
            "status": "weakened",
            "findings": [
                {"kind": "change_limit_increased", "before": 5, "after": 6},
                {"kind": "path_coverage_reduced"},
                {"kind": "source_constraint_removed", "field": "Current SSH destination"}
            ],
        })
    );
    let review = reply(gate(&retargeted).output().unwrap(), 2);
    assert_eq!(review["policy_assessment"]["status"], "review_required");
    let markdown = gate(&retargeted)
        .args(["--format", "markdown"])
        .output()
        .unwrap();
    assert_eq!(markdown.status.code(), Some(2));
    let report = String::from_utf8(markdown.stdout).unwrap();
    assert!(report.contains("## Policy assessment\n\nPolicy source changes need review."));
    assert!(report.contains("- Current SSH destination requirement replaced"));
    failure(
        gate(&local.path().join("missing.w11rollout"))
            .output()
            .unwrap(),
        "Verifying the after package",
    );
}

#[test]
fn reviewed_restore_rejects_replacement_settings_and_payloads_before_publication() {
    let local = tempfile::tempdir().unwrap();
    let settings = inputs(local.path());
    let cancel = TransferCancel::default();
    let package = local.path().join("reviewed.w11rollout");
    deployment_settings_bundle::pack(&settings, &package, &cancel).unwrap();
    let reviewed = deployment_settings_bundle::inspect(&package, &cancel)
        .unwrap()
        .reviewed_inputs();
    let destination = local.path().join("restored");
    let check_replacement = |candidate: &DeploymentCheckSettings, name: &str| {
        let replacement = local.path().join(name);
        deployment_settings_bundle::pack(candidate, &replacement, &cancel).unwrap();
        let result = deployment_settings_bundle::unpack_reviewed(
            &replacement,
            &destination,
            &reviewed,
            &cancel,
        );
        assert!(
            result
                .err()
                .unwrap()
                .to_string()
                .contains("changed since it was reviewed"),
            "Replaced input {name} should be rejected"
        );
        assert!(!destination.exists());
    };

    let mut candidate = settings.clone();
    candidate.current_root = "/replacement".into();
    check_replacement(&candidate, "changed root.w11rollout");
    candidate = settings.clone();
    candidate.timeout_seconds += 1;
    check_replacement(&candidate, "changed timeout.w11rollout");
    candidate = settings.clone();
    candidate.reference_file = local.path().join("other baseline.w11folder");
    baseline(&candidate.reference_file, "test@new.example:22");
    check_replacement(&candidate, "changed baseline.w11rollout");
    candidate = settings.clone();
    candidate.policy_file = local.path().join("other policy.json");
    write_policy(
        Criteria {
            max_changed_paths: 1,
            ..Criteria::default()
        },
        &mut File::create(&candidate.policy_file).unwrap(),
    )
    .unwrap();
    check_replacement(&candidate, "changed policy.w11rollout");
    candidate = settings.clone();
    let earlier = local.path().join("added evidence.zip");
    evidence(&earlier, "earlier policy.json");
    candidate.earlier_evidence = Some(EarlierEvidence::Unpinned(earlier));
    check_replacement(&candidate, "changed earlier evidence.w11rollout");

    let restored =
        deployment_settings_bundle::unpack_reviewed(&package, &destination, &reviewed, &cancel)
            .unwrap();
    assert_eq!(restored.options.current_root, settings.current_root);
    assert_eq!(restored.options.timeout_seconds, settings.timeout_seconds);
    assert!(restored.check.ready);
    assert!(restored.settings.is_file());
}
