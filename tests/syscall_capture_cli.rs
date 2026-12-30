use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    process::{Command, Output},
    sync::Arc,
};
use w11term::control::{SyscallFilter, SyscallOptions};
use w11term::syscall_trace::{ChangeCheckStatus, Comparison, Trace, TraceInput};

fn checksum(trace: &[u8]) -> String {
    Sha256::digest(trace)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn capture_report(trace: &[u8], stop: &str, exit: Option<u8>) -> Value {
    json!({
        "schema_version": 1, "kind": "syscall-capture", "file_name": "original.strace",
        "bytes": trace.len(), "sha256": checksum(trace).to_ascii_uppercase(),
        "stop_reason": stop, "command_exit_status": exit,
        "reviewed": {
            "host": "example.test", "user": "test", "port": 22, "host_key_fingerprint": "SHA256:fixture",
            "program": "/bin/true", "directory": "/tmp", "strace_arguments": ["--", "/bin/true"],
            "options": {"program": "true", "arguments": ["$literal", "--"], "directory": "/tmp", "seconds": 15,
                        "max_mib": 1, "string_size": 128, "filter": "all"}
        }
    })
}

#[test]
fn reopening_a_stale_report_keeps_the_trace_and_records_a_warning() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("capture.strace");
    let report = root.path().join("capture.json");
    let bytes = b"21 close(3) = 0\n";
    fs::write(&path, bytes).unwrap();
    let remembered = || {
        TraceInput::remembered(vec![path.clone()], Some(report.clone()))
            .open()
            .unwrap()
    };
    let absent = remembered();
    assert_eq!(absent.events().len(), 1);
    assert!(
        absent
            .capture_report_warning()
            .unwrap()
            .contains("Opening the syscall capture report")
    );

    let wrong = capture_report(b"21 close(4) = 0\n", "command-exited", Some(0));
    fs::write(&report, wrong.to_string()).unwrap();
    assert!(
        TraceInput::new(vec![path.clone()], Some(report.clone()))
            .open()
            .is_err()
    );
    let failing = Arc::new(remembered());
    assert!(failing.capture_outcome().is_none());
    assert!(
        failing
            .capture_report_warning()
            .unwrap()
            .contains("SHA-256 differs")
    );
    let comparison = Comparison::build(
        Arc::new(Trace::open(vec![path.clone()]).unwrap()),
        failing.clone(),
    );
    let mut output = Vec::new();
    let checked = comparison
        .write_json_with_change_check("", false, None, &mut output)
        .unwrap();
    assert!(matches!(checked, ChangeCheckStatus::Inconclusive));
    let report_json: Value = serde_json::from_slice(&output).unwrap();
    assert!(
        report_json["failing"]["capture_report_warning"]
            .as_str()
            .unwrap()
            .contains("SHA-256 differs")
    );

    fs::write(
        &report,
        capture_report(bytes, "command-exited", Some(0)).to_string(),
    )
    .unwrap();
    let (failing, _) = failing
        .prepare_capture_report(report.clone())
        .unwrap()
        .attach();
    assert!(failing.capture_report_warning().is_none());
    assert_eq!(
        failing.take_report_path_to_remember().as_ref(),
        Some(&report)
    );
    assert!(failing.take_report_path_to_remember().is_none());
    let reopened = remembered();
    assert!(reopened.take_report_path_to_remember().is_none());
    assert_eq!(reopened.verified_capture_report().unwrap().0, report);
}

#[test]
fn attaching_a_report_requires_the_bytes_already_loaded_in_the_viewer() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("capture.strace");
    let report = root.path().join("capture.json");
    let original = b"21 close(3) = 0\n";
    let replacement = b"21 close(4) = 0\n";
    fs::write(&path, original).unwrap();
    let loaded = Arc::new(Trace::open(vec![path.clone()]).unwrap());

    let write_report = |bytes: &[u8]| {
        fs::write(&path, bytes).unwrap();
        fs::write(
            &report,
            capture_report(bytes, "time-limit", None).to_string(),
        )
        .unwrap();
    };
    write_report(replacement);
    let error = match loaded.prepare_capture_report(report.clone()) {
        Ok(_) => panic!("The on-disk report unexpectedly matched the loaded capture"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("The loaded trace differs"));
    assert!(loaded.capture_outcome().is_none());

    write_report(original);
    let attachment = loaded.prepare_capture_report(report.clone()).unwrap();
    assert!(loaded.capture_outcome().is_none());
    let (loaded, bytes) = attachment.attach();
    assert_eq!(bytes, original.len() as u64);
    assert_eq!(loaded.capture_outcome().unwrap().stop_reason, "time-limit");
    assert_eq!(loaded.verified_capture_report().unwrap().0, report);
}

#[test]
fn verifies_a_renamed_syscall_trace_and_rejects_mismatched_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let trace = root.join("renamed trace.strace");
    let report = root.join("capture report.json");
    let recorded_trace = b"1234 1700000000.000000 close(3) = 0 <0.000001>\n";
    fs::write(&trace, recorded_trace).unwrap();
    let mut recorded = capture_report(recorded_trace, "command-exited", Some(0));
    let checksum = checksum(recorded_trace);
    let save = |value: &Value| fs::write(&report, serde_json::to_vec(value).unwrap()).unwrap();
    let verify = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .args([
                "verify-syscall-capture-report",
                "renamed trace.strace",
                "capture report.json",
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    let reject = |extra: &[&str], expected: &str| {
        let output = verify(extra);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(expected),
            "{reply}"
        );
    };
    save(&recorded);
    let result = verify(&[]);
    assert!(result.status.success(), "{result:?}");
    let verified: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(verified["result"]["capture_path"], json!(trace));
    assert_eq!(verified["result"]["report_path"], json!(report));
    assert_eq!(verified["result"]["report"]["sha256"], checksum);
    assert_eq!(verified["result"]["report"]["file_name"], "original.strace");
    assert_eq!(
        verified["result"]["report"]["reviewed"],
        recorded["reviewed"]
    );
    assert!(verified["result"].get("settings_path").is_none());
    let output = root.join("settings to rerun.json");
    let export = ["--save-settings", "settings to rerun.json"];
    let saved = verify(&export);
    assert!(saved.status.success(), "{saved:?}");
    let reply: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(reply["result"]["settings_path"], json!(output));
    let settings = fs::read(&output).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&settings).unwrap(),
        json!({"schema_version": 1, "options": recorded["reviewed"]["options"]})
    );
    let loaded = SyscallOptions::load_settings(&output).unwrap();
    assert_eq!(loaded.program, "true");
    assert_eq!(loaded.arguments, ["$literal", "--"]);
    reject(&export, "Saving verified syscall capture settings");
    assert_eq!(fs::read(&output).unwrap(), settings);
    reject(&["--save-settings"], "use --save-settings PATH");
    let invalid_output = root.join("invalid settings.json");
    let invalid_export = ["--save-settings", "invalid settings.json"];
    fs::write(&trace, &recorded_trace[..recorded_trace.len() - 1]).unwrap();
    reject(&invalid_export, "File byte count differs");
    let mut edited = recorded_trace.to_vec();
    edited[0] ^= 1;
    fs::write(&trace, edited).unwrap();
    reject(&invalid_export, "Trace SHA-256 differs");
    assert!(!invalid_output.exists());
    recorded["schema_version"] = json!(2);
    save(&recorded);
    reject(&[], "Unsupported syscall capture report version");
    recorded["schema_version"] = json!(1);
    recorded["bytes"] = json!(2 * 1024 * 1024);
    save(&recorded);
    reject(&[], "invalid byte count");
    recorded["bytes"] = json!(recorded_trace.len());
    recorded["stop_reason"] = json!("stopped");
    save(&recorded);
    reject(&[], "invalid capture outcome");
    fs::write(report, vec![b' '; 256 * 1024 + 1]).unwrap();
    reject(&[], "Syscall capture report exceeds 256 KiB");
}

const THREAD_TRACE: &[u8] = b"1700000000.000000 close(3) = 0 <0.000001>\n";

fn thread_report() -> Value {
    let mut report = capture_report(THREAD_TRACE, "detached", None);
    let review = &mut report["reviewed"];
    review["process_start_ticks"] = json!(700);
    review["thread_start_ticks"] = json!(710);
    review["options"] = json!({
        "target_pid": 42, "target_tid": 43, "program": "", "arguments": [], "directory": "",
        "seconds": 15, "max_mib": 1, "string_size": 128, "filter": "all"
    });
    review["strace_arguments"] = json!([
        "-I",
        "1",
        "-ttt",
        "-T",
        "-yy",
        "-s",
        "128",
        "-e",
        "trace=all",
        "-o",
        "<private trace stream>",
        "-p",
        "43"
    ]);
    report
}

#[test]
fn verified_thread_reports_require_both_start_times_and_single_thread_arguments() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::write(root.join("thread.strace"), THREAD_TRACE).unwrap();
    let mut report = thread_report();
    let verify = |document: &Value, flags: &[&str]| {
        fs::write(root.join("thread.json"), document.to_string()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .args([
                "verify-syscall-capture-report",
                "thread.strace",
                "thread.json",
            ])
            .args(flags)
            .output()
            .unwrap()
    };
    let verified = verify(&report, &[]);
    assert!(verified.status.success(), "{verified:?}");
    let reply: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(reply["result"]["report"]["reviewed"], report["reviewed"]);
    let saved = verify(&report, &["--save-settings", "settings.json"]);
    assert!(!saved.status.success());
    assert!(!root.join("settings.json").exists());
    for field in ["process_start_ticks", "thread_start_ticks"] {
        let mut missing = report.clone();
        missing["reviewed"].as_object_mut().unwrap().remove(field);
        assert!(!verify(&missing, &[]).status.success(), "missing {field}");
    }
    let args = report["reviewed"]["strace_arguments"]
        .as_array_mut()
        .unwrap();
    args.insert(0, json!("-f"));
    assert!(!verify(&report, &[]).status.success());
}

#[test]
fn inspection_reports_thread_scope_only_for_one_matching_trace() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let path = root.join("thread.strace");
    fs::write(&path, THREAD_TRACE).unwrap();
    fs::write(root.join("thread.json"), thread_report().to_string()).unwrap();
    let inspect = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .args(["inspect-syscall-trace", "--trace", "thread.strace"])
            .args(flags)
            .output()
            .unwrap()
    };
    let plain: Value = serde_json::from_slice(&inspect(&[]).stdout).unwrap();
    assert!(plain.get("capture_outcome").is_none());
    let flags = ["--report", "thread.json"];
    let result = inspect(&flags);
    assert!(result.status.success(), "{result:?}");
    let summary: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(summary["calls"], 1);
    assert_eq!(summary["capture_outcome"]["stop_reason"], "detached");
    assert_eq!(
        summary["capture_outcome"]["thread_only"],
        json!({"pid": 42, "tid": 43, "process_start_ticks": 700, "thread_start_ticks": 710})
    );
    for extra in [flags, ["--trace", "thread.strace"]] {
        let output = inspect(&[flags, extra].concat());
        assert!(!output.status.success() && output.stdout.is_empty());
    }
    fs::write(&path, b"1700000000.000000 close(4) = 0 <0.000001>\n").unwrap();
    let mismatch = inspect(&flags);
    assert!(!mismatch.status.success() && mismatch.stdout.is_empty());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("SHA-256 differs"));
}

#[test]
fn late_thread_verification_rebuilds_call_pairs_and_descriptors_from_the_loaded_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("thread.strace");
    let report = directory.path().join("thread.json");
    let bytes = concat!(
        "1700000000.000001 openat(AT_FDCWD, \"/tmp/test\", O_RDONLY) = 3 <0.000002>\n",
        "1700000000.000100 read(3,  <unfinished ...>\n",
        "43 1700000000.000200 <... read resumed>\"x\", 1) = 1 <0.000100>\n",
        "43 1700000000.000300 close(3) = 0 <0.000010>\n",
    )
    .as_bytes();
    fs::write(&path, bytes).unwrap();
    let mut doc = thread_report();
    doc["bytes"] = json!(bytes.len());
    doc["sha256"] = json!(checksum(bytes));
    fs::write(&report, doc.to_string()).unwrap();
    let plain = Arc::new(Trace::open(vec![path.clone()]).unwrap());
    let pending = plain.prepare_capture_report(report.clone()).unwrap();
    assert_eq!(plain.events().len(), 4);
    assert!(plain.captured_thread().is_none());
    assert_eq!(pending.trace().events().len(), 3);
    let (indexed, _) = pending.attach();
    assert_eq!(indexed.captured_thread().unwrap().tid, 43);
    assert_eq!(indexed.summarize(Some(43)).calls, 3);
    assert_eq!(indexed.events()[1].originals().count(), 2);
    let descriptors = indexed.descriptor_report();
    assert_eq!(descriptors.lifetimes().len(), 1);
    assert_eq!(descriptors.lifetimes()[0].pid, Some(43));
    let comparison = Comparison::build(indexed.clone(), indexed.clone());
    comparison
        .validate_pids([std::num::NonZeroU32::new(43); 2])
        .unwrap();
    // Replacing the sidecar and clearing it must not alter an existing
    // comparison, or reload a changed file from disk.
    doc["reviewed"]["options"]["target_tid"] = json!(44);
    *doc["reviewed"]["strace_arguments"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap() = json!("44");
    fs::write(&report, doc.to_string()).unwrap();
    let (other, _) = indexed.prepare_capture_report(report).unwrap().attach();
    assert_eq!(other.events()[0].pid, Some(44));
    assert_eq!(other.events().len(), 4);
    fs::write(&path, b"changed").unwrap();
    let cleared = other.clear_verified_capture_report().unwrap();
    assert!(cleared.capture_outcome().is_none());
    assert_eq!(cleared.events()[0].pid, None);
    assert_eq!(cleared.events().len(), 4);
    assert_eq!(comparison.traces()[0].events()[0].pid, Some(43));
    assert!(plain.verified_capture_report().is_none());
}

#[test]
fn verified_thread_identity_fills_only_missing_ids_and_preserves_raw_records() {
    use w11term::syscall_trace::Filter;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("thread.strace");
    let report = directory.path().join("thread.json");
    fs::write(&path, THREAD_TRACE).unwrap();
    fs::write(&report, thread_report().to_string()).unwrap();
    let plain = Trace::open(vec![path.clone()]).unwrap();
    assert_eq!(plain.events()[0].pid, None);
    assert_eq!(plain.summarize(Some(43)).calls, 0);

    let remembered = || {
        TraceInput::remembered(vec![path.clone()], Some(report.clone()))
            .open()
            .unwrap()
    };
    for trace in [
        Trace::open_with_capture_report(path.clone(), &report).unwrap(),
        remembered(),
    ] {
        let event = &trace.events()[0];
        assert_eq!(event.pid, Some(43));
        let raw = event.originals().next().unwrap();
        assert_eq!(trace.original(raw).1, THREAD_TRACE);
        assert_eq!(trace.filtered(Filter::All, "43"), [0]);
        let summary = trace.summarize(Some(43));
        assert_eq!(summary.calls, 1);
        assert_eq!(trace.calls_at_or_above_p95(&summary, 0), [0]);
        assert_eq!(trace.summarize(Some(99)).calls, 0);
    }

    // A remembered report that no longer matches the bytes cannot supply a TID.
    let prefixed = [b"77 ".as_slice(), THREAD_TRACE].concat();
    let mixed = [THREAD_TRACE, &prefixed].concat();
    fs::write(&path, &mixed).unwrap();
    let stale = remembered();
    assert!(stale.capture_report_warning().is_some());
    assert_eq!(stale.events()[0].pid, None);
    assert_eq!(stale.events()[1].pid, Some(77));

    let mut matching = thread_report();
    matching["bytes"] = json!(mixed.len());
    matching["sha256"] = json!(checksum(&mixed));
    fs::write(&report, matching.to_string()).unwrap();
    let trace = TraceInput::new(vec![path.clone()], Some(report))
        .open()
        .unwrap();
    assert_eq!(trace.events()[0].pid, Some(43));
    assert_eq!(trace.events()[1].pid, Some(77));
    assert_eq!(trace.filtered(Filter::All, "77"), [1]);
    assert_eq!(trace.summarize(Some(43)).calls, 1);
    assert_eq!(fs::read(path).unwrap(), mixed);
}

#[test]
fn cli_pid_filters_use_the_verified_thread_id_for_inspection_and_comparison() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::write(root.join("thread.strace"), THREAD_TRACE).unwrap();
    fs::write(root.join("thread.json"), thread_report().to_string()).unwrap();
    fs::write(root.join("other.77"), THREAD_TRACE).unwrap();
    let run = |args: &[&str]| -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let inspect = |pid| {
        run(&[
            "inspect-syscall-trace",
            "--trace",
            "thread.strace",
            "--report",
            "thread.json",
            "--pid",
            pid,
        ])
    };
    let summary = inspect("43");
    assert_eq!(summary["calls"], 1);
    assert_eq!(summary["syscalls"][0]["slowest"]["pid"], 43);
    assert_eq!(summary["capture_outcome"]["thread_only"]["pid"], 42);
    assert_eq!(inspect("99")["calls"], 0);

    let comparison = run(&[
        "compare-syscall-summaries",
        "--working",
        "thread.strace",
        "--working-report",
        "thread.json",
        "--working-pid",
        "43",
        "--failing",
        "other.77",
        "--failing-pid",
        "77",
    ]);
    let row = &comparison["syscalls"][0];
    assert_eq!(row["syscall"], "close");
    assert_eq!(row["call_delta"], 0);
    assert_eq!(row["working"]["slowest"]["pid"], 43);
    assert_eq!(row["failing"]["slowest"]["pid"], 77);
}

#[test]
fn checks_comparison_coverage_against_the_actual_trace_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let working = concat!(
        "21 1700000000.000000 execve(\"/bin/true\", [\"true\"], NULL) = 0\n",
        "21 1700000000.001000 openat(AT_FDCWD, \"/file\", O_RDONLY) = 3\n",
    );
    let changed = working.replace("= 3", "= -1 EACCES (Permission denied)");
    let mut byte_limited = changed.as_bytes().to_vec();
    byte_limited.pop();
    byte_limited.resize(1024 * 1024 - 1, b' ');
    byte_limited.push(b'\n');
    let save = |side: &str, bytes: &[u8], stop: &str, exit: Option<u8>| {
        fs::write(root.join(format!("{side}.strace")), bytes).unwrap();
        let report = capture_report(bytes, stop, exit);
        fs::write(root.join(format!("{side}.report.json")), report.to_string()).unwrap();
    };
    let set_preset = |side: &str, preset: &str| {
        let path = root.join(format!("{side}.report.json"));
        let mut report: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        report["reviewed"]["options"]["filter"] = json!(preset);
        fs::write(path, report.to_string()).unwrap();
    };
    let run = |verb: &str, flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .args([
                verb,
                "--working",
                "working.strace",
                "--failing",
                "failing.strace",
            ])
            .args(flags)
            .output()
            .unwrap()
    };
    fn parse(output: Output, exit: i32) -> Value {
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }
    let reports = [
        "--working-report",
        "working.report.json",
        "--failing-report",
        "failing.report.json",
    ];
    for (verb, gate, check, passed, exceeded) in [
        (
            "compare-syscall-traces",
            &["--fail-on-change"][..],
            "change_check",
            "unchanged",
            "changed",
        ),
        (
            "compare-syscall-summaries",
            &["--max-errno-increase", "EACCES=0"],
            "budget_check",
            "passed",
            "exceeded",
        ),
        (
            "compare-syscall-summaries",
            &["--max-errno-increase", "openat:EACCES=0"],
            "budget_check",
            "passed",
            "exceeded",
        ),
    ] {
        let checked = [reports.as_slice(), gate].concat();
        save("working", working.as_bytes(), "command-exited", Some(7));
        save("failing", working.as_bytes(), "command-exited", Some(0));
        let complete = parse(run(verb, &checked), 0);
        assert_eq!(complete[check]["status"], passed);
        assert!(complete.get("capture_preset_mismatch").is_none());
        assert_eq!(
            complete["working"]["capture_outcome"]["command_exit_status"],
            7
        );
        let imported = parse(run(verb, gate), 0);
        assert!(imported["working"].get("capture_outcome").is_none());

        set_preset("failing", "files");
        let mismatched = parse(run(verb, &checked), 1);
        assert_eq!(mismatched[check]["status"], "inconclusive");
        assert_eq!(
            mismatched["capture_preset_mismatch"],
            json!({"working":"all", "failing":"files"})
        );
        assert_eq!(mismatched["working"]["capture_outcome"]["preset"], "all");
        assert_eq!(mismatched["failing"]["capture_outcome"]["preset"], "files");
        let only_failing = parse(run(verb, &[&reports[2..], gate].concat()), 0);
        assert_eq!(only_failing[check]["status"], passed);
        assert!(only_failing.get("capture_preset_mismatch").is_none());
        let evidence_only = parse(run(verb, &reports), 0);
        assert!(evidence_only.get(check).is_none());
        assert_eq!(
            evidence_only["capture_preset_mismatch"],
            mismatched["capture_preset_mismatch"]
        );

        save("failing", working.as_bytes(), "time-limit", None);
        let limited = parse(run(verb, &[&reports[2..], gate].concat()), 1);
        assert_eq!(limited[check]["status"], "inconclusive");
        assert!(limited["working"].get("capture_outcome").is_none());
        assert_eq!(limited[check]["failing_incomplete_records"], 0);
        assert_eq!(
            limited["failing"]["capture_outcome"],
            json!({
                "stop_reason": "time-limit", "command_exit_status": null,
                "bytes": working.len(), "sha256": checksum(working.as_bytes()), "preset": "all"
            })
        );
        let report_only = parse(run(verb, &reports), 0);
        assert!(report_only.get(check).is_none());
        assert_eq!(
            report_only["failing"]["capture_outcome"],
            limited["failing"]["capture_outcome"]
        );

        save("failing", changed.as_bytes(), "command-exited", Some(0));
        let complete_change = parse(run(verb, &checked), 2);
        assert_eq!(complete_change[check]["status"], exceeded);
        set_preset("working", "files");
        let scope_change = parse(run(verb, &checked), 1);
        assert_eq!(scope_change[check]["status"], "inconclusive");
        assert_eq!(
            scope_change["capture_preset_mismatch"],
            json!({"working":"files", "failing":"all"})
        );
        let evidence = if check == "change_check" {
            "changes"
        } else {
            "syscalls"
        };
        assert_eq!(scope_change[evidence], complete_change[evidence]);

        save("working", working.as_bytes(), "stopped", None);
        let partial_change = parse(run(verb, &checked), 1);
        assert_eq!(partial_change[check]["status"], "inconclusive");
        assert_eq!(
            partial_change["working"]["capture_outcome"]["stop_reason"],
            "stopped"
        );
        if check == "change_check" {
            assert_eq!(partial_change["changes"], complete_change["changes"]);
        } else {
            assert_eq!(partial_change["syscalls"], complete_change["syscalls"]);
            assert_eq!(
                partial_change[check]["limits"][0]["largest_increase"]["delta"],
                1
            );
        }

        save("working", working.as_bytes(), "command-exited", Some(0));
        save("failing", &byte_limited, "byte-budget", None);
        let budget = parse(run(verb, &checked), 1);
        assert_eq!(budget[check]["status"], "inconclusive");
        assert_eq!(budget[check]["failing_incomplete_records"], 0);
        assert_eq!(
            budget["failing"]["capture_outcome"]["stop_reason"],
            "byte-budget"
        );

        let reject = |flags: &[&str], message: &str| {
            let result = run(verb, flags);
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            assert!(result.stdout.is_empty());
            let reply: Value = serde_json::from_slice(&result.stderr).unwrap();
            assert!(
                reply["error"].as_str().unwrap().contains(message),
                "{reply}"
            );
        };
        reject(
            &[reports.as_slice(), &["--failing", "extra.strace"]].concat(),
            "--failing-report requires exactly one --failing trace file",
        );
        reject(
            &[
                reports.as_slice(),
                &["--working-report", "working.report.json"],
            ]
            .concat(),
            "specify --working-report only once",
        );
        fs::write(root.join("failing.strace"), changed.as_bytes()).unwrap();
        reject(&checked, "Trace byte count differs");
        byte_limited[0] = b'3';
        fs::write(root.join("failing.strace"), &byte_limited).unwrap();
        reject(&checked, "Trace SHA-256 differs");
        byte_limited[0] = b'2';
    }
}

#[test]
fn saves_portable_syscall_settings_with_literal_arguments_and_no_overwrite() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let save = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .args([
                "save-syscall-capture-settings",
                "--program",
                "/usr/bin/cat",
                "--arg",
                "--",
                "--arg",
                "a $file 'name'\n",
                "--arg",
                "",
                "--directory",
                "/tmp",
                "--filter",
                "files",
                "--max-mib",
                "4",
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    let printed = save(&[]);
    assert!(printed.status.success(), "{printed:?}");
    assert!(printed.stderr.is_empty());
    let settings: Value = serde_json::from_slice(&printed.stdout).unwrap();
    assert_eq!(
        settings,
        json!({"schema_version": 1, "options": {
            "program": "/usr/bin/cat", "arguments": ["--", "a $file 'name'\n", ""],
            "directory": "/tmp", "filter": "files", "seconds": 15, "max_mib": 4, "string_size": 128,
        }})
    );

    let name = "working capture.json";
    let path = root.join(name);
    let output = save(&["--output-file", name]);
    assert!(output.status.success(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["result"]["path"], json!(path));
    assert_eq!(fs::read(&path).unwrap(), printed.stdout);
    let loaded = SyscallOptions::load_settings(&path).unwrap();
    assert!(matches!(loaded.filter, SyscallFilter::Files));
    assert_eq!(loaded.arguments, ["--", "a $file 'name'\n", ""]);
    for flags in [
        &["--seconds", "20", "--output-file", name][..],
        &["--seconds", "61", "--output-file", "invalid.json"],
        &["--pane", "1", "--output-file", "invalid.json"],
        &["--review-id", "old-review"],
    ] {
        let failed = save(flags);
        assert!(!failed.status.success(), "{failed:?}");
        assert!(failed.stdout.is_empty());
    }
    assert_eq!(fs::read(path).unwrap(), printed.stdout);
    assert!(!root.join("invalid.json").exists());
}

#[test]
fn loads_only_bounded_versioned_syscall_options() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("trace settings.json");
    let options = SyscallOptions {
        target_pid: None,
        target_tid: None,
        program: "/bin/true".into(),
        arguments: vec!["\u{1}".repeat(8192 - "/bin/true".len())],
        directory: String::new(),
        seconds: 60,
        max_mib: 64,
        string_size: 256,
        filter: SyscallFilter::All,
    };
    let original = options.clone().settings_json().unwrap();
    fs::write(&path, &original).unwrap();
    assert_eq!(
        SyscallOptions::load_settings(&path).unwrap().arguments,
        options.arguments
    );
    let mut json: Value = serde_json::from_str(&original).unwrap();
    let load = |document: &Value| {
        fs::write(&path, serde_json::to_vec(document).unwrap()).unwrap();
        SyscallOptions::load_settings(&path)
    };
    json["schema_version"] = json!(2);
    assert!(load(&json).unwrap_err().to_string().contains("version 2"));
    json["schema_version"] = json!(1);
    let mut thread = json.clone();
    thread["options"]["target_tid"] = json!(43);
    assert!(load(&thread).is_err());
    thread["options"]["program"] = json!("");
    thread["options"]["arguments"] = json!([]);
    thread["options"]["target_pid"] = json!(42);
    assert!(load(&thread).is_err());
    json["options"]["connection_generation"] = json!(8);
    assert!(load(&json).is_err());
    json["options"]
        .as_object_mut()
        .unwrap()
        .remove("connection_generation");
    json["output_file"] = json!("stale.strace");
    assert!(load(&json).is_err());
    json.as_object_mut().unwrap().remove("output_file");
    json["options"]["seconds"] = json!(61);
    assert!(
        load(&json)
            .unwrap_err()
            .to_string()
            .contains("1..=60 seconds")
    );
    fs::write(&path, vec![b' '; 64 * 1024 + 1]).unwrap();
    assert!(
        SyscallOptions::load_settings(&path)
            .unwrap_err()
            .to_string()
            .contains("64 KiB")
    );
}
