use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::Path,
    process::{Command, Output},
    sync::Arc,
};
use w11term::{
    cpu_profile::{Comparison, Profile},
    ssh::{CpuCaptureSettings, verify_cpu_profile_report},
};

fn compare(directory: &Path, after: &str, options: &[&str]) -> Output {
    run_offline(
        directory,
        &["compare-cpu-profiles", "before capture.folded", after],
        options,
    )
}

fn run_offline(directory: &Path, command: &[&str], options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .args(command)
        .args(options)
        .output()
        .unwrap()
}

fn artifact(file_name: &str, bytes: &[u8]) -> Value {
    let sha256: String = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    json!({
        "file_name": file_name,
        "bytes": bytes.len(),
        "sha256": sha256,
    })
}

fn process_report(file_name: &str, stacks: &[u8], samples: u64) -> Value {
    json!({
        "schema_version": 1,
        "kind": "cpu-profile-capture",
        "folded": artifact(file_name, stacks),
        "reviewed": {
            "host": "bench.example",
            "user": "reviewed",
            "port": 22,
            "host_key_fingerprint": "SHA256:fixture",
            "event": "cpu-clock:u",
            "target": {
                "mode": "process",
                "process_name": "main",
                "process_start_ticks": 800,
                "options": { "target_pid": 42, "seconds": 2, "frequency": 99, "call_graph": "fp" },
            },
            "raw_perf_data_requested": false,
        },
        "samples": samples,
        "distinct_stacks": 1,
        "unresolved_frames": 0,
        "stopped_by_user": false,
    })
}

fn assert_rejected(output: Output, expected: &str) {
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
    let error = reply["error"].as_str().unwrap();
    assert!(error.contains(expected), "{error}");
}

#[test]
fn writes_reusable_cpu_settings_for_both_modes_and_preserves_existing_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let save = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(path)
            .env_remove("LOCALAPPDATA")
            .arg("save-cpu-capture-settings")
            .args(args)
            .output()
            .unwrap()
    };
    let process = save(&[
        "--mode",
        "process",
        "--frequency",
        "57",
        "--call-graph",
        "dwarf",
    ]);
    assert!(process.status.success(), "{process:?}");
    let process: Value = serde_json::from_slice(&process.stdout).unwrap();
    assert_eq!(
        process,
        json!({
            "schema_version": 1,
            "options": { "mode": "process", "seconds": 10, "frequency": 57, "call_graph": "dwarf" }
        })
    );

    let filename = "launch settings.json";
    let command = [
        "--mode",
        "command",
        "--program",
        "./bench command",
        "--directory",
        "/tmp/work tree",
        "--arg",
        "it's $literal",
        "--arg",
        "",
        "--arg",
        "--worker",
        "--seconds",
        "3",
        "--frequency",
        "71",
        "--output-file",
        filename,
    ];
    let output = save(&command);
    assert!(output.status.success(), "{output:?}");
    let original = fs::read(path.join(filename)).unwrap();
    let contents: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(
        contents,
        json!({
            "schema_version": 1,
            "options": {
                "mode": "command",
                "program": "./bench command",
                "directory": "/tmp/work tree",
                "arguments": ["it's $literal", "", "--worker"],
                "seconds": 3, "frequency": 71, "call_graph": "fp",
            },
        })
    );
    assert_rejected(save(&command), "Saving");
    assert_eq!(fs::read(path.join(filename)).unwrap(), original);
    assert_rejected(
        save(&["--mode", "process", "--target-pid", "42"]),
        "Unsupported option --target-pid",
    );
    assert_rejected(
        save(&["--mode", "command", "--program", "bench", "--seconds", "31"]),
        "1..=30 seconds",
    );
}

#[test]
fn rejects_malformed_cpu_settings_before_using_them() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("process.json");
    let mut saved = json!({
        "schema_version": 1,
        "options": { "mode": "process", "seconds": 10, "frequency": 57, "call_graph": "dwarf" }
    });
    let load = |document: &Value| {
        fs::write(&path, serde_json::to_vec(document).unwrap()).unwrap();
        CpuCaptureSettings::load_settings(&path)
    };
    assert!(matches!(
        load(&saved).unwrap(),
        CpuCaptureSettings::Process { frequency: 57, .. }
    ));
    saved["schema_version"] = json!(2);
    assert!(load(&saved).unwrap_err().to_string().contains("version 2"));
    saved["schema_version"] = json!(1);
    saved["options"]["target_pid"] = json!(42);
    assert!(format!("{:#}", load(&saved).unwrap_err()).contains("unknown field"));
    fs::write(&path, vec![b' '; 64 * 1024 + 1]).unwrap();
    assert!(
        CpuCaptureSettings::load_settings(&path)
            .unwrap_err()
            .to_string()
            .contains("64 KiB")
    );
}

#[test]
fn verifies_renamed_cpu_artifacts_and_reports_distinct_mismatches() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let folded = b"main 3\n";
    let raw = b"PERFILE2 fixture";
    fs::write(path.join("renamed profile.folded"), folded).unwrap();
    fs::write(path.join("renamed raw.data"), raw).unwrap();
    let mut report = process_report("original.folded", folded, 3);
    report["reviewed"]["raw_perf_data_requested"] = json!(true);
    report["raw_perf_data"] = artifact("original.perf.data", raw);
    let save_report = |report: &Value| {
        fs::write(
            path.join("report.json"),
            serde_json::to_vec(report).unwrap(),
        )
        .unwrap();
    };
    save_report(&report);
    let verify = |options: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(path)
            .env_remove("LOCALAPPDATA")
            .args([
                "verify-cpu-profile-report",
                "renamed profile.folded",
                "report.json",
            ])
            .args(options)
            .output()
            .unwrap()
    };
    let options = ["--perf-data", "renamed raw.data"];
    let both = verify(&options);
    assert!(both.status.success(), "{both:?}");
    let reply: Value = serde_json::from_slice(&both.stdout).unwrap();
    assert_eq!(reply["result"]["report"], report);
    assert!(
        Path::new(reply["result"]["verified_perf_data_path"].as_str().unwrap())
            .ends_with("renamed raw.data")
    );
    let extracted = "CPU settings from report.json";
    let output = verify(&["--save-settings", extracted, options[0], options[1]]);
    assert!(output.status.success(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(Path::new(reply["result"]["settings_path"].as_str().unwrap()).ends_with(extracted));
    let contents: Value = serde_json::from_slice(&fs::read(path.join(extracted)).unwrap()).unwrap();
    assert_eq!(
        contents,
        json!({
            "schema_version": 1,
            "options": { "mode": "process", "seconds": 2, "frequency": 99, "call_graph": "fp" }
        })
    );

    fs::write(path.join("renamed raw.data"), b"PERFILE2 modified").unwrap();
    assert_rejected(verify(&options), "byte count differs");
    fs::write(path.join("renamed raw.data"), b"PERFILE2 Fixture").unwrap();
    assert_rejected(verify(&options), "Raw perf recording SHA-256 differs");
    let invalid = "settings from invalid raw.json";
    assert_rejected(
        verify(&[options[0], options[1], "--save-settings", invalid]),
        "Raw perf recording SHA-256 differs",
    );
    assert!(!path.join(invalid).exists());
    let folded_only = verify(&[]);
    assert!(folded_only.status.success(), "{folded_only:?}");
    let reply: Value = serde_json::from_slice(&folded_only.stdout).unwrap();
    assert!(reply["result"]["verified_perf_data_path"].is_null());

    fs::write(path.join("renamed profile.folded"), b"main 4\n").unwrap();
    assert_rejected(verify(&[]), "Folded profile SHA-256 differs");
    report["schema_version"] = json!(2);
    save_report(&report);
    assert_rejected(verify(&[]), "Unsupported CPU profile report version 2");
    fs::write(path.join("report.json"), vec![b' '; 256 * 1024 + 1]).unwrap();
    assert_rejected(verify(&[]), "CPU profile report exceeds 256 KiB");
}

#[test]
fn comparison_exports_verified_reports_and_only_compares_available_sampling_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let [before, after] = [b"main 3\n", b"main 9\n"];
    let after_file = "after capture.folded";
    fs::write(path.join("before capture.folded"), before).unwrap();
    fs::write(path.join(after_file), after).unwrap();
    let before_report = process_report("original before.folded", before, 3);
    let mut after_report = process_report("original after.folded", after, 9);
    let save = |file, report: &Value| {
        fs::write(path.join(file), serde_json::to_vec(report).unwrap()).unwrap();
    };
    save("before report.json", &before_report);
    save("after report.json", &after_report);

    let read = |options: &[&str]| -> Value {
        let output = compare(path, after_file, options);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let both = [
        "--before-report",
        "before report.json",
        "--after-report",
        "after report.json",
    ];
    let same = read(&both);
    assert_eq!(same["sampling_differences"], json!([]));
    assert_eq!(same["before"]["capture_report"], before_report);
    assert_eq!(same["after"]["capture_report"], after_report);

    after_report["reviewed"]["event"] = json!("cycles:u");
    after_report["reviewed"]["target"]["options"]["seconds"] = json!(4);
    after_report["reviewed"]["target"]["options"]["frequency"] = json!(67);
    after_report["reviewed"]["target"]["options"]["call_graph"] = json!("dwarf");
    save("after report.json", &after_report);
    let changed = read(&both);
    assert_eq!(
        changed["sampling_differences"],
        json!(["event", "duration", "frequency", "unwind-mode"])
    );
    assert_eq!(changed["after"]["capture_report"], after_report);
    assert_eq!(changed["changes"], json!([]));
    let symbols_command = ["compare-cpu-symbols", "before capture.folded", after_file];
    let grouped = run_offline(path, &symbols_command, &both);
    assert!(grouped.status.success(), "{grouped:?}");
    let grouped: Value = serde_json::from_slice(&grouped.stdout).unwrap();
    for key in ["before", "after", "sampling_differences"] {
        assert_eq!(grouped[key], changed[key]);
    }
    assert_eq!(grouped["changed_symbols"], 0);
    assert_rejected(
        run_offline(
            path,
            &symbols_command,
            &[
                "--after-report",
                "before report.json",
                "--output-file",
                "invalid symbol report.json",
            ],
        ),
        "Verifying the After capture report",
    );
    assert!(!path.join("invalid symbol report.json").exists());

    let one = read(&both[2..]);
    assert!(one.get("sampling_differences").is_none());
    assert!(one["before"].get("capture_report").is_none());
    assert_eq!(one["after"]["capture_report"], after_report);

    let wrong = compare(
        path,
        after_file,
        &[
            "--after-report",
            "before report.json",
            "--output-file",
            "should not exist.json",
        ],
    );
    assert_rejected(wrong, "Verifying the After capture report");
    assert!(!path.join("should not exist.json").exists());
    let paths = [path.join("before capture.folded"), path.join(after_file)];
    let folded = paths
        .each_ref()
        .map(|path| Arc::new(Profile::open(path).unwrap()));
    let verified_before =
        verify_cpu_profile_report(&paths[0], &path.join("before report.json"), None).unwrap();
    let comparison = Arc::new(Comparison::new(folded, paths));
    let mut invalid_json = Vec::new();
    let error = comparison
        .filter("")
        .write_json_with_capture_reports(&mut invalid_json, [None, Some(&verified_before)])
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(invalid_json.is_empty());
    assert_rejected(
        compare(
            path,
            after_file,
            &["--format", "svg", "--before-report", "before report.json"],
        ),
        "apply to JSON comparisons",
    );
}

#[test]
fn compares_offline_and_writes_the_same_report_to_a_new_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("before capture.folded"),
        "main;work[1] 3\nidle 1\n",
    )
    .unwrap();
    let after = "after capture.folded";
    fs::write(path.join(after), "main;work[1] 5\nread 15\n").unwrap();

    let filter = ["--filter", " WoRK[1] "];
    let output = compare(path, after, &filter);
    assert!(output.status.success(), "{:?}", output);
    assert!(output.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({
            "schema_version": 1,
            "before": { "file_name": "before capture.folded", "total_samples": 4 },
            "after": { "file_name": "after capture.folded", "total_samples": 20 },
            "filter": "WoRK[1]",
            "total_changed_stacks": 3,
            "changes": [{
                "stack": ["main", "work[1]"],
                "before_samples": 3,
                "after_samples": 5,
                "before_percent": 75.0,
                "after_percent": 25.0,
                "delta_percentage_points": -50.0
            }]
        })
    );

    let destination = "CPU comparison.json";
    let options = ["--output-file", destination, filter[0], filter[1]];
    let saved = compare(path, after, &options);
    assert!(saved.status.success(), "{:?}", saved);
    let reply: Value = serde_json::from_slice(&saved.stdout).unwrap();
    let output_path = Path::new(reply["result"]["path"].as_str().unwrap());
    assert!(output_path.is_absolute());
    assert_eq!(output_path.file_name().unwrap(), destination);
    assert_eq!(fs::read(path.join(destination)).unwrap(), output.stdout);

    let collision = compare(path, after, &["--output-file", destination]);
    assert!(!collision.status.success());
    assert!(collision.stdout.is_empty());
    assert_eq!(fs::read(path.join(destination)).unwrap(), output.stdout);
}

#[test]
fn compares_normalized_symbol_shares_across_callers_and_recursive_frames() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let after = "after capture.folded";
    fs::write(
        path.join("before capture.folded"),
        "old;steady 40\nroot;f;f;leaf 10\nroot;f 10\nother;io 10\nidle 30\n",
    )
    .unwrap();
    fs::write(
        path.join(after),
        "new;steady 80\nroot;f;f;leaf 80\nroot;f 20\nother;io 10\nidle 10\n",
    )
    .unwrap();
    let command = ["compare-cpu-symbols", "before capture.folded", after];
    let symbols = |flags: &[&str]| run_offline(path, &command, flags);
    let read = |output: Output| -> Value {
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };

    let stacks = read(compare(path, after, &["--filter", "steady"]));
    assert_eq!(stacks["changes"].as_array().unwrap().len(), 2);
    let same_symbol = read(symbols(&["--filter", "steady"]));
    assert_eq!(same_symbol["changed_symbols"], 0);

    let by_self = read(symbols(&["--filter", " F "]));
    assert_eq!(by_self["schema_version"], 1);
    assert_eq!(by_self["before"]["total_samples"], 100);
    assert_eq!(by_self["after"]["total_samples"], 200);
    assert_eq!(by_self["filter"], "F");
    assert_eq!(by_self["sort"], "self");
    assert_eq!(by_self["changed_symbols"], 2);
    assert_eq!(by_self["changes"][0]["symbol"], "leaf");
    let recursive = &by_self["changes"][1];
    assert_eq!(recursive["symbol"], "f");
    assert_eq!(
        recursive["self"],
        json!({
            "before_samples": 10, "after_samples": 20, "before_percent": 10.0,
            "after_percent": 10.0, "delta_percentage_points": 0.0,
        })
    );
    assert_eq!(
        recursive["inclusive"],
        json!({
            "before_samples": 20, "after_samples": 100, "before_percent": 20.0,
            "after_percent": 50.0, "delta_percentage_points": 30.0,
        })
    );

    let options = ["--sort", "inclusive"];
    let all = symbols(&options);
    let report = read(symbols(&options));
    assert_eq!(report["sort"], "inclusive");
    assert_eq!(report["changes"][0]["symbol"], "new");
    assert_eq!(report["changes"][0]["inclusive"]["before_samples"], 0);
    assert_eq!(
        report["changes"][0]["inclusive"]["delta_percentage_points"],
        40.0
    );
    assert_eq!(report["changes"][1]["symbol"], "old");
    assert_eq!(report["changes"][1]["inclusive"]["after_samples"], 0);
    assert_eq!(
        report["changes"][1]["inclusive"]["delta_percentage_points"],
        -40.0
    );
    assert_eq!(report["changes"][2]["symbol"], "f");

    let destination = "changed CPU symbols.json";
    let save = [options[0], options[1], "--output-file", destination];
    let reply = read(symbols(&save));
    assert!(Path::new(reply["result"]["path"].as_str().unwrap()).ends_with(destination));
    assert_eq!(fs::read(path.join(destination)).unwrap(), all.stdout);
    assert!(!symbols(&save).status.success());
    assert_eq!(fs::read(path.join(destination)).unwrap(), all.stdout);
    assert_rejected(
        symbols(&["--sort", "delta"]),
        "--sort requires self or inclusive",
    );
}

#[test]
fn compares_changed_caller_paths_with_capture_wide_shares_and_paging() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let [before, after] = ["before caller paths.folded", "after caller paths.folded"];
    fs::write(
        path.join(before),
        concat!(
            "app;old;lookup 20\napp;steady;lookup 10\napp;walk;lookup 10\n",
            "app;walk;lookup;lookup;leaf 10\napp;idle 50\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join(after),
        concat!(
            "app;new;lookup 40\napp;steady;lookup 20\napp;walk;lookup 20\n",
            "app;walk;lookup;lookup;leaf 80\napp;idle 40\n",
        ),
    )
    .unwrap();
    let compare =
        |flags: &[&str]| run_offline(path, &["compare-cpu-symbols", before, after], flags);
    let read = |output: Output| -> Value {
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let by_self = read(compare(&["--symbol", "lookup", "--limit", "2"]));
    assert_eq!(by_self["schema_version"], 1);
    assert_eq!(by_self["before"]["file_name"], before);
    assert_eq!(by_self["before"]["total_samples"], 100);
    assert_eq!(by_self["after"]["total_samples"], 200);
    assert_eq!(by_self["symbol"], "lookup");
    assert_eq!(by_self["sort"], "self");
    assert_eq!(by_self["total_call_paths"], 5);
    assert_eq!(by_self["changed_call_paths"], 4);
    assert_eq!(by_self["offset"], 0);
    assert_eq!(by_self["changes"].as_array().unwrap().len(), 2);
    assert_eq!(
        by_self["symbol_samples"]["self"]["delta_percentage_points"],
        0.0
    );
    assert_eq!(
        by_self["symbol_samples"]["inclusive"],
        json!({
            "before_samples": 50, "after_samples": 160,
            "before_percent": 50.0, "after_percent": 80.0,
            "delta_percentage_points": 30.0,
        }),
    );
    let [added, removed] = [&by_self["changes"][0], &by_self["changes"][1]];
    assert_eq!(added["stack"], json!(["app", "new", "lookup"]));
    assert_eq!(added["self"]["before_samples"], 0);
    assert_eq!(added["self"]["delta_percentage_points"], 20.0);
    assert_eq!(removed["stack"], json!(["app", "old", "lookup"]));
    assert_eq!(removed["self"]["after_samples"], 0);
    assert_eq!(removed["self"]["delta_percentage_points"], -20.0);

    let by_inclusive = read(compare(&["--symbol", "lookup", "--sort", "inclusive"]));
    let [outer, inner] = [&by_inclusive["changes"][0], &by_inclusive["changes"][1]];
    assert_eq!(outer["stack"], json!(["app", "walk", "lookup"]));
    assert_eq!(outer["self"]["delta_percentage_points"], 0.0);
    assert_eq!(outer["inclusive"]["delta_percentage_points"], 30.0);
    assert_eq!(inner["stack"], json!(["app", "walk", "lookup", "lookup"]));
    assert_eq!(inner["self"]["after_samples"], 0);
    assert_eq!(inner["inclusive"]["delta_percentage_points"], 30.0);
    let next = read(compare(&[
        "--symbol",
        "lookup",
        "--sort",
        "inclusive",
        "--offset",
        "2",
        "--limit",
        "2",
    ]));
    assert_eq!(next["offset"], 2);
    assert_eq!(next["changes"], json!([added, removed]));
    assert_eq!(next["symbol_samples"], by_inclusive["symbol_samples"]);
    let empty = read(compare(&[
        "--symbol",
        "lookup",
        "--offset",
        &usize::MAX.to_string(),
    ]));
    assert_eq!(empty["changed_call_paths"], 4);
    assert_eq!(empty["changes"], json!([]));
    let unchanged = read(compare(&["--symbol", "steady"]));
    assert_eq!(unchanged["total_call_paths"], 1);
    assert_eq!(unchanged["changed_call_paths"], 0);
    assert_eq!(unchanged["changes"], json!([]));
}

#[test]
fn compares_original_call_paths_with_verified_reports_and_preserves_output_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let [before, after] = ["before.folded", "after.folded"];
    let symbol = "foo\u{202e}bar";
    let old = format!("root;{symbol} 3\n");
    let new = "root;foo\\u{202e}bar 5\n";
    fs::write(path.join(before), &old).unwrap();
    fs::write(path.join(after), new).unwrap();
    fs::write(
        path.join("before report.json"),
        process_report(before, old.as_bytes(), 3).to_string(),
    )
    .unwrap();
    let invoke =
        |options: &[&str]| run_offline(path, &["compare-cpu-symbols", before, after], options);
    let flags = ["--symbol", symbol, "--before-report", "before report.json"];
    let output = invoke(&flags);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["total_call_paths"], 1);
    assert_eq!(report["symbol_samples"]["inclusive"]["after_samples"], 0);
    assert_eq!(report["changes"][0]["stack"], json!(["root", symbol]));
    assert_eq!(
        report["changes"][0]["inclusive"]["delta_percentage_points"],
        -100.0
    );
    assert_eq!(report["before"]["capture_report"]["samples"], 3);

    let file = "call path comparison.json";
    let save = [flags.as_slice(), &["--output-file", file]].concat();
    let reply = invoke(&save);
    assert!(reply.status.success(), "{reply:?}");
    let reply: Value = serde_json::from_slice(&reply.stdout).unwrap();
    assert!(Path::new(reply["result"]["path"].as_str().unwrap()).ends_with(file));
    assert_eq!(fs::read(path.join(file)).unwrap(), output.stdout);
    assert!(!invoke(&save).status.success());
    assert_eq!(fs::read(path.join(file)).unwrap(), output.stdout);

    for (options, expected) in [
        (
            &["--symbol", "FOO", "--output-file", "absent.json"][..],
            "No call paths for exact symbol",
        ),
        (
            &["--symbol", symbol, "--filter", "foo"],
            "Choose --symbol or --filter",
        ),
        (
            &["--symbol", symbol, "--max-symbol-increase-pp", "5"],
            "applies to aggregate symbol",
        ),
        (
            &["--symbol", symbol, "--offset", "-1"],
            "nonnegative integer",
        ),
        (
            &["--symbol", symbol, "--limit", "501"],
            "integer from 1 to 500",
        ),
        (&["--limit", "1"], "require --symbol"),
    ] {
        assert_rejected(invoke(options), expected);
    }
    assert!(!path.join("absent.json").exists());
    assert_rejected(
        invoke(&["--symbol", symbol, "--after-report", "before report.json"]),
        "Verifying the After capture report",
    );
}

#[test]
fn checks_symbol_increase_across_callers_in_the_selected_metric() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let after = "after capture.folded";
    fs::write(
        path.join("before capture.folded"),
        "main;job 8\nother;job 2\nmain;job;leaf 5\nother;job;leaf 5\nmain;job_stable 2\nidle 78\n",
    )
    .unwrap();
    fs::write(
        path.join(after),
        "main;job 20\nother;job 10\nmain;job;leaf 13\nother;job;leaf 9\nmain;job_stable 4\nidle 144\n",
    )
    .unwrap();
    let command = ["compare-cpu-symbols", "before capture.folded", after];
    let symbols = |flags: &[&str]| run_offline(path, &command, flags);
    let check = |output: Output, code: i32| -> Value {
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let per_stack = compare(
        path,
        after,
        &["--filter", "job", "--max-stack-increase-pp", "4.99"],
    );
    assert!(per_stack.status.success(), "{per_stack:?}");

    let at_limit = check(symbols(&["--max-symbol-increase-pp", "5"]), 0);
    assert_eq!(at_limit["sort"], "self");
    assert_eq!(at_limit["changes"][0]["symbol"], "idle");
    let increase = &at_limit["symbol_increase_check"];
    assert_eq!(increase["passed"], true);
    assert_eq!(increase["limit_percentage_points"], 5.0);
    assert_eq!(increase["largest_increase"]["symbol"], "job");
    assert_eq!(
        increase["largest_increase"]["self"]["delta_percentage_points"],
        5.0
    );
    assert_eq!(
        increase["largest_increase"]["inclusive"]["delta_percentage_points"],
        6.0
    );

    let destination = "symbol regression.json";
    let failed = check(
        symbols(&[
            "--filter",
            "JOB",
            "--max-symbol-increase-pp",
            "4.99",
            "--output-file",
            destination,
        ]),
        2,
    );
    assert!(Path::new(failed["result"]["path"].as_str().unwrap()).ends_with(destination));
    let saved: Value = serde_json::from_slice(&fs::read(path.join(destination)).unwrap()).unwrap();
    assert_eq!(saved["filter"], "JOB");
    assert_eq!(saved["symbol_increase_check"]["passed"], false);
    assert_eq!(
        saved["symbol_increase_check"]["largest_increase"],
        saved["changes"][0]
    );

    let inclusive = check(
        symbols(&[
            "--sort",
            "inclusive",
            "--filter",
            "job",
            "--max-symbol-increase-pp",
            "5.00",
        ]),
        2,
    );
    assert_eq!(inclusive["sort"], "inclusive");
    assert_eq!(inclusive["symbol_increase_check"]["passed"], false);
    assert_eq!(
        inclusive["symbol_increase_check"]["largest_increase"]["symbol"],
        "job"
    );

    let stable = check(
        symbols(&["--filter", "job_stable", "--max-symbol-increase-pp", "0"]),
        0,
    );
    assert_eq!(stable["changes"], json!([]));
    assert_eq!(stable["symbol_increase_check"]["passed"], true);
    assert!(stable["symbol_increase_check"]["largest_increase"].is_null());
}

#[test]
fn checks_symbol_limits_at_extreme_totals_and_rejects_missing_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let after = "after capture.folded";
    fs::write(
        path.join("before capture.folded"),
        format!("idle {}\n", u64::MAX),
    )
    .unwrap();
    fs::write(path.join(after), format!("root;job {}\n", u64::MAX)).unwrap();
    let command = ["compare-cpu-symbols", "before capture.folded", after];
    let symbols = |flags: &[&str]| run_offline(path, &command, flags);

    let at_limit = symbols(&["--max-symbol-increase-pp", "100"]);
    assert!(at_limit.status.success(), "{at_limit:?}");
    let below_limit = symbols(&["--max-symbol-increase-pp", "99.99"]);
    assert_eq!(below_limit.status.code(), Some(2), "{below_limit:?}");

    for invalid in ["100.01", "-1", "NaN", "3.141"] {
        let rejected = symbols(&["--max-symbol-increase-pp", invalid]);
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert_rejected(
            rejected,
            "--max-symbol-increase-pp requires a number from 0 to 100",
        );
    }
    let missing = symbols(&[
        "--filter",
        "absent",
        "--max-symbol-increase-pp",
        "10",
        "--output-file",
        "missing.json",
    ]);
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert_rejected(missing, "matched no symbol in either profile");
    assert!(!path.join("missing.json").exists());
}

#[test]
fn checks_the_largest_call_path_increase_even_outside_the_requested_page() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let [before, after] = ["before.folded", "after.folded"];
    fs::write(
        path.join(before),
        concat!(
            "root;a;lookup;work 30\nroot;a;lookup 20\n",
            "root;b;lookup;work 10\nroot;b;lookup 20\nidle 20\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join(after),
        concat!(
            "root;a;lookup;work 20\nroot;a;lookup 30\n",
            "root;b;lookup;work 60\nroot;b;lookup 40\nroot;c;lookup 10\nidle 40\n",
        ),
    )
    .unwrap();
    let compare =
        |flags: &[&str]| run_offline(path, &["compare-cpu-symbols", before, after], flags);
    let read = |output: Output, code: i32| -> Value {
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let flag = "--max-call-path-increase-pp";
    let at_limit = read(
        compare(&["--symbol", "lookup", flag, "5", "--limit", "1"]),
        0,
    );
    assert_eq!(
        at_limit["symbol_samples"]["self"]["delta_percentage_points"],
        0.0
    );
    assert_eq!(
        at_limit["symbol_samples"]["inclusive"]["delta_percentage_points"],
        0.0
    );
    assert_eq!(
        at_limit["changes"][0]["stack"],
        json!(["root", "a", "lookup"])
    );
    let result = &at_limit["call_path_increase_check"];
    assert_eq!(result["passed"], true);
    assert_eq!(result["limit_percentage_points"], 5.0);
    assert_eq!(
        result["largest_increase"]["stack"],
        json!(["root", "c", "lookup"])
    );
    assert_eq!(result["largest_increase"]["self"]["before_samples"], 0);
    assert_eq!(
        result["largest_increase"]["self"]["delta_percentage_points"],
        5.0
    );

    let file = "call path regression.json";
    let save = read(
        compare(&[
            "--symbol",
            "lookup",
            flag,
            "4.99",
            "--offset",
            "2",
            "--limit",
            "1",
            "--output-file",
            file,
        ]),
        2,
    );
    assert!(Path::new(save["result"]["path"].as_str().unwrap()).ends_with(file));
    let saved: Value = serde_json::from_slice(&fs::read(path.join(file)).unwrap()).unwrap();
    assert_eq!(saved["offset"], 2);
    assert_eq!(saved["changes"][0]["stack"], json!(["root", "b", "lookup"]));
    assert_eq!(saved["call_path_increase_check"]["passed"], false);
    assert_eq!(
        saved["call_path_increase_check"]["largest_increase"],
        result["largest_increase"]
    );

    let inclusive = read(
        compare(&[
            "--symbol",
            "lookup",
            "--sort",
            "inclusive",
            flag,
            "20",
            "--offset",
            "4",
        ]),
        0,
    );
    assert_eq!(inclusive["changes"], json!([]));
    let check = &inclusive["call_path_increase_check"];
    assert_eq!(
        check["largest_increase"]["stack"],
        json!(["root", "b", "lookup"])
    );
    assert_eq!(
        check["largest_increase"]["inclusive"]["delta_percentage_points"],
        20.0
    );
    let failed = read(
        compare(&["--symbol", "lookup", "--sort", "inclusive", flag, "19.99"]),
        2,
    );
    assert_eq!(failed["call_path_increase_check"]["passed"], false);
    assert_eq!(
        failed["changes"][0]["inclusive"]["delta_percentage_points"],
        -25.0
    );
    assert_eq!(
        failed["call_path_increase_check"]["largest_increase"],
        failed["changes"][1]
    );

    for symbol in ["a", "idle"] {
        let pass = read(
            compare(&["--symbol", symbol, "--sort", "inclusive", flag, "0"]),
            0,
        );
        assert_eq!(pass["call_path_increase_check"]["passed"], true);
        assert!(pass["call_path_increase_check"]["largest_increase"].is_null());
    }
}

#[test]
fn checks_call_path_limits_at_extreme_totals_and_rejects_invalid_requests() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let [before, after] = ["before.folded", "after.folded"];
    fs::write(path.join(before), format!("idle {}\n", u64::MAX)).unwrap();
    fs::write(path.join(after), format!("root;work {}\n", u64::MAX)).unwrap();
    let compare =
        |flags: &[&str]| run_offline(path, &["compare-cpu-symbols", before, after], flags);
    let flag = "--max-call-path-increase-pp";
    assert_eq!(
        compare(&["--symbol", "work", flag, "100"]).status.code(),
        Some(0)
    );
    assert_eq!(
        compare(&["--symbol", "work", flag, "99.99"]).status.code(),
        Some(2)
    );
    for invalid in ["100.01", "-1", "NaN", "3.141"] {
        let rejected = compare(&["--symbol", "work", flag, invalid]);
        assert_eq!(rejected.status.code(), Some(1));
        assert_rejected(
            rejected,
            "--max-call-path-increase-pp requires a number from 0 to 100",
        );
    }
    assert_rejected(
        compare(&[flag, "0"]),
        "--max-call-path-increase-pp requires --symbol",
    );
    let missing = compare(&[
        "--symbol",
        "absent",
        flag,
        "0",
        "--output-file",
        "missing.json",
    ]);
    assert_eq!(missing.status.code(), Some(1));
    assert_rejected(missing, "No call paths for exact symbol");
    assert!(!path.join("missing.json").exists());
}

#[test]
fn checks_only_selected_stack_increases_and_keeps_the_report_on_failure() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let after = "after capture.folded";
    fs::write(
        path.join("before capture.folded"),
        "main;hot 20\nmain;warm 4\nmain;stable 4\nidle 52\n",
    )
    .unwrap();
    fs::write(
        path.join(after),
        "main;hot 44\nmain;warm 9\nmain;stable 8\nother 99\n",
    )
    .unwrap();

    let at_limit = compare(
        path,
        after,
        &["--filter", " MAIN ", "--max-stack-increase-pp", "2.50"],
    );
    assert!(at_limit.status.success(), "{at_limit:?}");
    let report: Value = serde_json::from_slice(&at_limit.stdout).unwrap();
    assert_eq!(report["changes"].as_array().unwrap().len(), 2);
    let check = &report["stack_increase_check"];
    assert_eq!(check["passed"], true);
    assert_eq!(check["limit_percentage_points"], 2.5);
    assert_eq!(check["largest_increase"], report["changes"][0]);
    assert_eq!(check["largest_increase"]["stack"], json!(["main", "hot"]));
    assert_eq!(check["largest_increase"]["delta_percentage_points"], 2.5);

    let over_limit = compare(path, after, &["--max-stack-increase-pp", "60"]);
    assert_eq!(over_limit.status.code(), Some(2), "{over_limit:?}");
    assert!(over_limit.stderr.is_empty(), "{over_limit:?}");
    let report: Value = serde_json::from_slice(&over_limit.stdout).unwrap();
    assert_eq!(report["changes"][0]["stack"], json!(["idle"]));
    assert_eq!(
        report["stack_increase_check"]["largest_increase"]["stack"],
        json!(["other"])
    );

    let destination = "regression check.json";
    let saved = compare(
        path,
        after,
        &[
            "--filter",
            "main",
            "--max-stack-increase-pp",
            "2.49",
            "--output-file",
            destination,
        ],
    );
    assert_eq!(saved.status.code(), Some(2), "{saved:?}");
    assert!(saved.stderr.is_empty(), "{saved:?}");
    let reply: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert!(Path::new(reply["result"]["path"].as_str().unwrap()).ends_with(destination));
    let report: Value = serde_json::from_slice(&fs::read(path.join(destination)).unwrap()).unwrap();
    assert_eq!(report["stack_increase_check"]["passed"], false);
    assert_eq!(
        report["stack_increase_check"]["limit_percentage_points"],
        2.49
    );

    let stable = compare(
        path,
        after,
        &["--filter", "stable", "--max-stack-increase-pp", "0"],
    );
    assert!(stable.status.success(), "{stable:?}");
    let report: Value = serde_json::from_slice(&stable.stdout).unwrap();
    assert_eq!(report["changes"], json!([]));
    assert_eq!(report["stack_increase_check"]["passed"], true);
    assert!(report["stack_increase_check"]["largest_increase"].is_null());
}

#[test]
fn checks_extreme_sample_totals_and_rejects_invalid_regression_checks() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let after = "after capture.folded";
    fs::write(
        path.join("before capture.folded"),
        format!("idle {}\n", u64::MAX),
    )
    .unwrap();
    fs::write(path.join(after), format!("work {}\n", u64::MAX)).unwrap();

    let at_limit = compare(path, after, &["--max-stack-increase-pp", "100"]);
    assert!(at_limit.status.success(), "{at_limit:?}");
    let above_limit = compare(path, after, &["--max-stack-increase-pp", "99.99"]);
    assert_eq!(above_limit.status.code(), Some(2), "{above_limit:?}");
    for invalid in ["100.01", "2.001", "2.", "-1", "NaN", "inf", "1e1"] {
        assert_rejected(
            compare(path, after, &["--max-stack-increase-pp", invalid]),
            "requires a number from 0 to 100",
        );
    }
    assert_rejected(
        compare(
            path,
            after,
            &["--format", "svg", "--max-stack-increase-pp", "20"],
        ),
        "applies to JSON comparisons",
    );
    let missing = compare(
        path,
        after,
        &[
            "--filter",
            "unknown",
            "--max-stack-increase-pp",
            "10.1",
            "--output-file",
            "missing.json",
        ],
    );
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert_rejected(missing, "matched no stack in either profile");
    assert!(!path.join("missing.json").exists());
}

#[test]
fn invalid_inputs_fail_before_creating_a_report() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(path.join("before capture.folded"), "main 1\n").unwrap();
    fs::write(path.join("bad.folded"), "missing-count\n").unwrap();

    let output = compare(path, "bad.folded", &["--output-file", "report.json"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["ok"], false);
    let error = error["error"].as_str().unwrap();
    assert!(error.contains("after CPU profile bad.folded"), "{error}");
    assert!(error.contains("Invalid folded stack on line 1"), "{error}");
    assert!(!path.join("report.json").exists());
}

#[test]
fn inspects_self_and_inclusive_hotspots_across_recursive_and_disjoint_branches() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let source = "single profile.folded";
    fs::write(
        path.join(source),
        concat!(
            "main;work;work;workleaf 25\nmain;work 10\nmain;work;workleaf 5\n",
            "main;ready 20\nother;work;otherleaf 20\n[unknown] 15\nmain 5\n",
        ),
    )
    .unwrap();
    let read = |options: &[&str]| -> Value {
        let output = run_offline(path, &["inspect-cpu-profile", source], options);
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty());
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let default = read(&[]);
    assert_eq!(default["schema_version"], 1);
    assert_eq!(default["file_name"], source);
    assert_eq!(default["total_samples"], 100);
    assert_eq!(default["matching_samples"], 100);
    assert_eq!(default["distinct_stacks"], 7);
    assert_eq!(default["matching_symbols"], 7);
    assert_eq!(default["sort"], "self");
    let rows = default["hotspots"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["symbol"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "workleaf",
            "otherleaf",
            "ready",
            "[unknown]",
            "work",
            "main",
            "other"
        ]
    );
    assert_eq!(rows[0]["self_samples"], 30);
    assert_eq!(rows[0]["inclusive_samples"], 30);
    assert_eq!(rows[3]["self_percent"], 15.0);

    let inclusive = read(&["--sort", "inclusive", "--limit", "2"]);
    assert_eq!(inclusive["sort"], "inclusive");
    assert_eq!(inclusive["matching_symbols"], 7);
    let rows = inclusive["hotspots"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["symbol"], "main");
    assert_eq!(rows[0]["inclusive_samples"], 65);
    assert_eq!(
        rows[1],
        json!({
            "symbol": "work",
            "self_samples": 10,
            "self_percent": 10.0,
            "inclusive_samples": 60,
            "inclusive_percent": 60.0
        })
    );

    let filtered = read(&["--filter", " WoRK ", "--limit", "1"]);
    assert_eq!(filtered["filter"], "WoRK");
    assert_eq!(filtered["matching_symbols"], 2);
    assert_eq!(filtered["matching_samples"], 60);
    assert_eq!(filtered["matching_percent"], 60.0);
    let profile = Profile::open(&path.join(source)).unwrap();
    assert_eq!(filtered["matching_samples"], profile.search("work").samples);
    assert_eq!(filtered["hotspots"][0]["symbol"], "workleaf");
    assert_eq!(filtered["hotspots"].as_array().unwrap().len(), 1);

    let no_match = read(&["--filter", "work.*"]);
    assert_eq!(no_match["matching_samples"], 0);
    assert_eq!(no_match["matching_symbols"], 0);
    assert_eq!(no_match["hotspots"], json!([]));
}

#[test]
fn inspects_exact_call_paths_with_rank_order_and_capture_wide_counts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let source = "callers profile.folded";
    fs::write(
        path.join(source),
        concat!(
            "app;parse;lookup 12\napp;render;lookup 3\n",
            "app;load;lookup;lookup;child 20\napp;load;lookup 1\napp;idle 4\n",
        ),
    )
    .unwrap();
    let command = ["inspect-cpu-profile", source, "--symbol", "lookup"];
    let inspect = |options: &[&str]| run_offline(path, &command, options);
    let json_output = |output: &Output| -> Value {
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let first = json_output(&inspect(&["--limit", "2"]));
    assert_eq!(first["schema_version"], 1);
    assert_eq!(first["file_name"], source);
    assert_eq!(first["total_samples"], 40);
    assert_eq!(first["symbol"], "lookup");
    assert_eq!(first["sort"], "self");
    assert_eq!(first["offset"], 0);
    assert_eq!(first["total_call_paths"], 4);
    assert_eq!(
        first["symbol_samples"],
        json!({
            "self_samples": 16,
            "self_percent": 40.0,
            "inclusive_samples": 36,
            "inclusive_percent": 90.0,
        })
    );
    assert_eq!(
        first["paths"][0],
        json!({
            "stack": ["app", "parse", "lookup"],
            "self_samples": 12,
            "self_percent": 30.0,
            "inclusive_samples": 12,
            "inclusive_percent": 30.0,
        })
    );
    assert_eq!(
        first["paths"][1]["stack"],
        json!(["app", "render", "lookup"])
    );
    assert_eq!(first["paths"].as_array().unwrap().len(), 2);

    let next = json_output(&inspect(&["--offset", "2", "--limit", "2"]));
    assert_eq!(next["offset"], 2);
    assert_eq!(next["symbol_samples"], first["symbol_samples"]);
    assert_eq!(next["paths"][0]["inclusive_samples"], 21);
    assert_eq!(
        next["paths"][1]["stack"],
        json!(["app", "load", "lookup", "lookup"])
    );
    assert_eq!(next["paths"][1]["self_samples"], 0);
    assert_eq!(next["paths"][1]["inclusive_samples"], 20);
    let empty = json_output(&inspect(&["--offset", &usize::MAX.to_string()]));
    assert_eq!(empty["total_call_paths"], 4);
    assert_eq!(empty["paths"], json!([]));

    let flags = ["--sort", "inclusive", "--limit", "1"];
    let inclusive = inspect(&flags);
    let summary = json_output(&inclusive);
    assert_eq!(summary["sort"], "inclusive");
    assert_eq!(
        summary["paths"][0]["stack"],
        json!(["app", "load", "lookup"])
    );

    let destination = "call path report.json";
    let save = [flags.as_slice(), &["--output-file", destination]].concat();
    let reply = json_output(&inspect(&save));
    assert!(Path::new(reply["result"]["path"].as_str().unwrap()).ends_with(destination));
    assert_eq!(fs::read(path.join(destination)).unwrap(), inclusive.stdout);
    assert!(!inspect(&save).status.success());
    assert_eq!(fs::read(path.join(destination)).unwrap(), inclusive.stdout);

    let path_stack = first["paths"][1]["stack"]
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| symbol.as_str().unwrap())
        .collect::<Vec<_>>()
        .join(";");
    let flame_graph = run_offline(
        path,
        &["export-cpu-flame-graph", source],
        &["--stack", &path_stack],
    );
    assert!(flame_graph.status.success(), "{flame_graph:?}");
    let svg = std::str::from_utf8(&flame_graph.stdout).unwrap();
    assert!(svg.contains("lookup — 3 samples (7.5% of capture)"));
}

#[test]
fn call_path_reports_require_an_exact_original_symbol_and_valid_paging() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let source = "profile.folded";
    fs::write(
        path.join(source),
        "root;foo\u{202e}bar 3\nroot;foo\\u{202e}bar 4\n",
    )
    .unwrap();
    let command = ["inspect-cpu-profile", source];
    let inspect = |options: &[&str]| run_offline(path, &command, options);
    let symbol = "foo\u{202e}bar";
    let result = inspect(&["--symbol", symbol]);
    assert!(result.status.success(), "{result:?}");
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["symbol"], symbol);
    assert_eq!(report["total_call_paths"], 1);
    assert_eq!(report["paths"][0]["stack"], json!(["root", symbol]));
    assert_eq!(report["paths"][0]["self_samples"], 3);

    assert_rejected(
        inspect(&["--symbol", "Foo\u{202e}bar", "--output-file", "absent.json"]),
        "No call paths for exact symbol",
    );
    assert!(!path.join("absent.json").exists());
    assert_rejected(
        inspect(&["--symbol", symbol, "--filter", "foo"]),
        "Choose --symbol or --filter",
    );
    assert_rejected(inspect(&["--offset", "1"]), "--offset requires --symbol");
    assert_rejected(
        inspect(&["--symbol", symbol, "--offset", "-1"]),
        "--offset requires a nonnegative integer",
    );
}

#[test]
fn saves_the_same_hotspot_report_and_preserves_original_symbol_identity() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let source = "profile.folded";
    fs::write(
        path.join(source),
        "root;foo\u{202e}bar 3\nroot;foo\\u{202e}bar 4\n",
    )
    .unwrap();
    let inspect = |options: &[&str]| run_offline(path, &["inspect-cpu-profile", source], options);
    let filter = ["--filter", "foo\\u{202e}bar"];
    let expected = inspect(&filter);
    assert!(expected.status.success(), "{expected:?}");
    let report: Value = serde_json::from_slice(&expected.stdout).unwrap();
    assert_eq!(report["matching_symbols"], 2);
    assert_eq!(report["matching_samples"], 7);
    assert_eq!(report["hotspots"][0]["symbol"], "foo\\u{202e}bar");
    assert_eq!(report["hotspots"][0]["self_samples"], 4);
    assert_eq!(report["hotspots"][1]["symbol"], "foo\u{202e}bar");
    assert_eq!(report["hotspots"][1]["self_samples"], 3);

    let target = "CPU hotspot report.json";
    let save = [filter[0], filter[1], "--output-file", target];
    let saved = inspect(&save);
    assert!(saved.status.success(), "{saved:?}");
    let reply: Value = serde_json::from_slice(&saved.stdout).unwrap();
    let reported = Path::new(reply["result"]["path"].as_str().unwrap());
    assert!(reported.is_absolute() && reported.ends_with(target));
    assert_eq!(fs::read(path.join(target)).unwrap(), expected.stdout);
    assert!(!inspect(&save).status.success());
    assert_eq!(fs::read(path.join(target)).unwrap(), expected.stdout);

    for limit in ["0", "501", "many"] {
        assert_rejected(
            inspect(&["--limit", limit, "--output-file", "invalid.json"]),
            "--limit requires an integer from 1 to 500",
        );
    }
    assert_rejected(
        inspect(&["--sort", "bad"]),
        "--sort requires self or inclusive",
    );
    assert!(!path.join("invalid.json").exists());
}

#[test]
fn exports_a_single_flame_graph_and_preserves_capture_shares_when_zoomed() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let source = "single profile.folded";
    fs::write(
        path.join(source),
        "process;Wait 5\nprocess;work<&>;dispatch 40\nprocess;work<&>;work<&> 20\nprocess;work<&> 10\nother;work<&>;detour 25\n",
    )
    .unwrap();
    let export = |options: &[&str]| run_offline(path, &["export-cpu-flame-graph", source], options);
    let full = export(&[]);
    assert!(full.status.success(), "{full:?}");
    assert!(full.stderr.is_empty());
    let svg = std::str::from_utf8(&full.stdout).unwrap();
    assert!(svg.contains("<title>CPU flame graph — All samples</title>"));
    assert!(svg.contains("100 samples (100.0% of capture)"));
    assert!(svg.contains("<title>detour — 25 samples"));

    let zoom = ["--stack", "process;work<&>"];
    let zoomed = export(&zoom);
    assert!(zoomed.status.success(), "{zoomed:?}");
    let svg = std::str::from_utf8(&zoomed.stdout).unwrap();
    assert!(svg.contains("<title>CPU flame graph — work&lt;&amp;&gt;</title>"));
    assert!(svg.contains("70 samples (70.0% of capture)"));
    assert!(svg.contains("<title>dispatch — 40 samples"));
    assert!(svg.contains("<title>work&lt;&amp;&gt; — 20 samples"));
    assert!(!svg.contains("All samples"));
    assert!(!svg.contains("detour"));
    assert!(!svg.contains("<title>Wait"));

    let destination = "focused flame graph.svg";
    let save = [zoom[0], zoom[1], "--output-file", destination];
    let saved = export(&save);
    assert!(saved.status.success(), "{saved:?}");
    let reply: Value = serde_json::from_slice(&saved.stdout).unwrap();
    let reported = Path::new(reply["result"]["path"].as_str().unwrap());
    assert!(reported.is_absolute() && reported.ends_with(destination));
    let output_path = path.join(destination);
    assert_eq!(fs::read(&output_path).unwrap(), zoomed.stdout);
    let existing = export(&["--output-file", destination]);
    assert!(!existing.status.success(), "{existing:?}");
    assert!(existing.stdout.is_empty());
    assert_eq!(fs::read(&output_path).unwrap(), zoomed.stdout);
}

#[test]
fn flame_graph_zoom_requires_an_exact_path_with_the_original_symbol_spelling() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let source = "single.folded";
    fs::write(
        path.join(source),
        "main;worker 1\nother;worker 2\nmain;foo\u{202e}bar 3\nmain;foo\\u{202e}bar 4\n",
    )
    .unwrap();
    let export = |options: &[&str]| run_offline(path, &["export-cpu-flame-graph", source], options);
    for stack in ["", "worker", "Main;worker", "main;;worker", "main;work"] {
        let destination = "unmatched.svg";
        assert_rejected(
            export(&["--stack", stack, "--output-file", destination]),
            "No call path matches --stack",
        );
        assert!(!path.join(destination).exists());
    }
    for (stack, count) in [("main;foo\u{202e}bar", 3), ("main;foo\\u{202e}bar", 4)] {
        let output = export(&["--stack", stack]);
        assert!(output.status.success(), "{output:?}");
        let svg = std::str::from_utf8(&output.stdout).unwrap();
        assert!(svg.contains(&format!("<title>foo\\u{{202e}}bar — {count} samples")));
    }
    let help = run_offline(path, &["export-cpu-flame-graph"], &["--help"]);
    assert!(help.status.success(), "{help:?}");
    assert!(
        std::str::from_utf8(&help.stdout)
            .unwrap()
            .contains("--stack")
    );
}

#[test]
fn exports_differential_svg_with_both_widths_and_preserves_existing_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let after = "after capture.folded";
    fs::write(
        path.join("before capture.folded"),
        "main;work<&> 3\nidle 1\n",
    )
    .unwrap();
    fs::write(path.join(after), "main;work<&> 5\nread 15\n").unwrap();

    let output = compare(path, after, &["--format", "svg"]);
    assert!(output.status.success(), "{output:?}");
    let svg = std::str::from_utf8(&output.stdout).unwrap();
    assert!(svg.contains("<desc>After widths."));
    assert!(svg.contains("work&lt;&amp;&gt;"));
    assert!(svg.contains("Before 0 · After 15 · +75.00 pp"));
    assert!(!svg.contains("idle"));
    assert!(output.stderr.is_empty());

    let widths = ["--format", "svg", "--widths", "before"];
    let output = compare(path, after, &widths);
    assert!(output.status.success(), "{output:?}");
    let svg = std::str::from_utf8(&output.stdout).unwrap();
    assert!(svg.contains("<desc>Before widths."));
    assert!(svg.contains("Before 1 · After 0 · -25.00 pp"));
    assert!(!svg.contains("<title>read"));

    let destination = "differential graph.svg";
    let mut options = widths.to_vec();
    options.extend(["--output-file", destination]);
    let saved = compare(path, after, &options);
    assert!(saved.status.success(), "{saved:?}");
    let reply: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert!(Path::new(reply["result"]["path"].as_str().unwrap()).is_absolute());
    assert_eq!(fs::read(path.join(destination)).unwrap(), output.stdout);
    let collision = compare(path, after, &options);
    assert!(!collision.status.success());
    assert!(collision.stdout.is_empty());
    assert_eq!(fs::read(path.join(destination)).unwrap(), output.stdout);

    for options in [
        ["--format", "svg", "--widths", "unknown"].as_slice(),
        ["--format", "svg", "--filter", "read"].as_slice(),
        ["--widths", "before"].as_slice(),
        ["--format", "png"].as_slice(),
    ] {
        let error = compare(path, after, options);
        assert!(!error.status.success(), "{options:?}");
        assert!(error.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&error.stderr).unwrap();
        assert_eq!(reply["ok"], false);
    }
}
