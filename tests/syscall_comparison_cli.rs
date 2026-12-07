use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn compare(directory: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .arg("compare-syscall-traces")
        .args(options)
        .output()
        .unwrap()
}

fn report(output: &Output) -> Value {
    report_with_code(output, 0)
}

fn report_with_code(output: &Output, code: i32) -> Value {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn compares_offline_with_matching_error_evidence_and_optional_timing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("working trace.strace"),
        concat!(
            "21 1700000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0 <0.000001>\n",
            "21 1700000000.001000 access(\"/tmp/settings\", R_OK) = 0 <0.000001>\n",
            "21 1700000000.002000 access(\"/tmp/settings\", R_OK) = 0 <0.000001>\n",
            "21 1700000000.003000 clock_nanosleep(0, 0, 0x0, NULL) = 0 <0.002000>\n",
        ),
    )
    .unwrap();
    fs::write(path.join("failing trace.strace"), concat!(
        "87 1800000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0 <0.000001>\n",
        "87 1800000000.001000 access(\"/tmp/settings\", R_OK) = -1 ENOENT (No such file or directory) <0.000001>\n",
        "87 1800000000.002000 access(\"/tmp/settings\", R_OK) = -1 EACCES (Permission denied) <0.000001>\n",
        "87 1800000000.003000 clock_nanosleep(0, 0, 0x0, NULL) = 0 <0.005000>\n",
    )).unwrap();
    let inputs = [
        "--working",
        "working trace.strace",
        "--failing",
        "failing trace.strace",
    ];
    let all = report(&compare(path, &inputs));
    assert_eq!(all["schema_version"], 1);
    assert_eq!(all["limited"], false);
    assert_eq!(all["total_changes"], 2);
    assert_eq!(all["changes"].as_array().unwrap().len(), 1);
    assert!(all.get("timing_anchor").is_none());
    assert!(all.get("change_check").is_none());
    assert!(all.get("change_kind").is_none());
    let with_timing = [&inputs[..], &["--include-timing"]].concat();
    let timed = report(&compare(path, &with_timing));
    assert_eq!(timed["changes"].as_array().unwrap().len(), 2);
    assert_eq!(timed["changes"][1]["kind"], "timing");
    assert_eq!(timed["changes"][1]["duration_delta_ms"], 3.0);

    let filtered = [&inputs[..], &["--filter", " access EACCES "]].concat();
    let result = compare(path, &filtered);
    let filtered_report = report(&result);
    assert_eq!(filtered_report["filter"], "access EACCES");
    assert_eq!(
        filtered_report["working"]["file_names"],
        json!(["working trace.strace"])
    );
    assert_eq!(filtered_report["changes"].as_array().unwrap().len(), 1);
    let change = &filtered_report["changes"][0];
    assert_eq!(change["kind"], "result");
    assert_eq!(change["syscall"], "access");
    assert_eq!(change["first_divergence"], true);
    assert_eq!(change["count_delta"], 0);
    assert_eq!(change["result_changes"], 2);
    assert_eq!(change["representative_failing_result"], "ENOENT");
    assert_eq!(change["evidence_pair"], 2);
    assert_eq!(change["working_evidence"]["elapsed_ns"], 2_000_000);
    assert_eq!(
        change["failing_evidence"],
        json!({
            "pid": 87,
            "outcome": "error",
            "errno": "EACCES",
            "elapsed_ns": 2_000_000,
            "duration_ns": 1_000,
            "sources": [{ "file_name": "failing trace.strace", "line": 3 }],
        })
    );
    let typed = [
        &filtered[..],
        &["--change-kind", "result", "--include-timing"],
    ]
    .concat();
    let typed = report(&compare(path, &typed));
    assert_eq!(typed["change_kind"], "result");
    assert_eq!(typed["changes"], filtered_report["changes"]);
    let no_missing = [
        &filtered[..],
        &["--change-kind", "missing", "--fail-on-change"],
    ]
    .concat();
    let no_missing = report(&compare(path, &no_missing));
    assert_eq!(no_missing["change_kind"], "missing");
    assert_eq!(no_missing["changes"], json!([]));
    assert_eq!(no_missing["change_check"]["status"], "unchanged");

    let destination = "syscall comparison.json";
    let save = [&filtered[..], &["--output-file", destination]].concat();
    let receipt = report(&compare(path, &save));
    assert_eq!(receipt["ok"], true);
    assert_eq!(fs::read(path.join(destination)).unwrap(), result.stdout);
    let collision = compare(
        path,
        &[&inputs[..], &["--output-file", destination]].concat(),
    );
    assert!(!collision.status.success());
    assert_eq!(fs::read(path.join(destination)).unwrap(), result.stdout);

    let destination = "failed change check.json";
    let save = [
        &filtered[..],
        &["--fail-on-change", "--output-file", destination],
    ]
    .concat();
    let receipt = report_with_code(&compare(path, &save), 2);
    assert!(Path::new(receipt["result"]["path"].as_str().unwrap()).ends_with(destination));
    let saved: Value = serde_json::from_slice(&fs::read(path.join(destination)).unwrap()).unwrap();
    assert_eq!(saved["changes"], filtered_report["changes"]);
    assert_eq!(
        saved["change_check"],
        json!({
            "status": "changed",
            "confirmed_changes": 1,
            "uncertain_changes": 0,
            "working_incomplete_records": 0,
            "failing_incomplete_records": 0,
        }),
    );
    let timing_scope = [
        &inputs[..],
        &["--filter", "clock_nanosleep", "--fail-on-change"],
    ]
    .concat();
    let hidden = report(&compare(path, &timing_scope));
    assert_eq!(hidden["changes"], json!([]));
    assert_eq!(hidden["change_check"]["status"], "unchanged");
    let visible = [&timing_scope, &["--include-timing"][..]].concat();
    let visible = report_with_code(&compare(path, &visible), 2);
    assert_eq!(visible["changes"], json!([timed["changes"][1]]));
    assert_eq!(visible["change_check"]["confirmed_changes"], 1);
    let timing_only = [&timing_scope, &["--change-kind", "timing"][..]].concat();
    let timing_only = report_with_code(&compare(path, &timing_only), 2);
    assert_eq!(timing_only["change_kind"], "timing");
    assert_eq!(timing_only["include_timing"], true);
    assert_eq!(timing_only["changes"], visible["changes"]);
}

#[test]
fn custom_timing_cutoffs_pick_qualifying_evidence_and_preserve_outcome_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let enter = "5 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n";
    fs::write(
        path.join("working.strace"),
        format!(
            "{enter}{}",
            concat!(
                "5 access(\"/tmp/config\", F_OK) = 0 <0.000100>\n",
                "5 access(\"/tmp/config\", F_OK) = 0 <0.000800>\n",
                "5 access(\"/tmp/large\", F_OK) = 0 <0.100000>\n",
                "5 chdir(\"/tmp/target\") = 0 <0.001000>\n",
            )
        ),
    )
    .unwrap();
    fs::write(
        path.join("failing.strace"),
        format!(
            "{enter}{}",
            concat!(
                "5 access(\"/tmp/config\", F_OK) = 0 <0.000300>\n",
                "5 access(\"/tmp/config\", F_OK) = 0 <0.001200>\n",
                "5 access(\"/tmp/large\", F_OK) = 0 <0.120000>\n",
                "5 chdir(\"/tmp/target\") = -1 EACCES (Permission denied) <0.001000>\n",
            )
        ),
    )
    .unwrap();
    let files = ["--working", "working.strace", "--failing", "failing.strace"];
    let run = |options: &[&str]| compare(path, &[files.as_slice(), options].concat());
    let default = report(&run(&["--include-timing"]));
    assert_eq!(default["total_changes"], 1);
    assert!(default.get("timing_thresholds").is_none());
    assert_eq!(default["changes"][0]["kind"], "result");

    let small = report_with_code(
        &run(&[
            "--include-timing",
            "--min-timing-ms",
            "0.200000",
            "--min-timing-percent",
            "50",
            "--filter",
            "access /tmp/config",
            "--fail-on-change",
        ]),
        2,
    );
    assert_eq!(
        small["timing_thresholds"],
        json!({"minimum_delta_ns": 200000, "minimum_slower_percent": 50})
    );
    assert_eq!(small["changes"][0]["evidence_pair"], 1);
    assert_eq!(
        small["changes"][0]["failing_evidence"]["duration_ns"],
        300000
    );
    assert_eq!(small["change_check"]["confirmed_changes"], 1);

    let later = report(&run(&["--include-timing", "--min-timing-ms", "0.300001"]));
    assert_eq!(later["total_changes"], 2);
    let timing = later["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "timing")
        .unwrap();
    assert_eq!(timing["evidence_pair"], 2);
    assert_eq!(timing["failing_evidence"]["duration_ns"], 1200000);
    let relative = report(&run(&["--include-timing", "--min-timing-percent", "10"]));
    assert_eq!(relative["total_changes"], 2);
    assert!(
        relative["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "timing" && row["duration_delta_ms"] == 20.0)
    );
    let strict = report(&run(&[
        "--include-timing",
        "--min-timing-ms",
        "30",
        "--min-timing-percent",
        "0",
    ]));
    assert_eq!(strict["changes"], default["changes"]);

    for (options, expected) in [
        (&["--min-timing-ms", "1"][..], "require --include-timing"),
        (
            &["--include-timing", "--min-timing-ms", "-1"],
            "nonnegative milliseconds",
        ),
        (
            &["--include-timing", "--min-timing-ms", "0.0000001"],
            "six decimal places",
        ),
        (
            &[
                "--include-timing",
                "--min-timing-ms",
                "18446744073709.551616",
            ],
            "nonnegative milliseconds",
        ),
        (
            &["--include-timing", "--min-timing-percent", "101"],
            "whole percent from 0 to 100",
        ),
    ] {
        let error = run(options);
        assert_eq!(error.status.code(), Some(1), "{error:?}");
        assert!(error.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&error.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(expected),
            "{reply:?}"
        );
    }
}

#[test]
fn completed_exits_pass_unchanged_and_budget_checks_but_unknown_calls_do_not() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let working = path.join("working.strace");
    let failing = path.join("failing.strace");
    let finished = |pid, status, unknown| {
        let read = if unknown {
            format!("{pid} read(0, 0x0, 1) = ?\n")
        } else {
            String::new()
        };
        format!(
            "{pid} execve(\"/bin/true\", [\"true\"], NULL) = 0\n{read}\
             {pid} exit_group({status}) = ?\n{pid} +++ exited with 0 +++\n"
        )
    };
    let args = ["--working", "working.strace", "--failing", "failing.strace"];
    let checked = [&args[..], &["--fail-on-change"]].concat();
    let summary = |code| {
        let output = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(path)
            .env_remove("LOCALAPPDATA")
            .arg("compare-syscall-summaries")
            .args(args)
            .args(["--max-call-increase", "exit_group=0"])
            .output()
            .unwrap();
        report_with_code(&output, code)
    };

    fs::write(&working, finished(21, 0, false)).unwrap();
    fs::write(&failing, finished(77, 0, false)).unwrap();
    let unchanged = report(&compare(path, &checked));
    assert_eq!(unchanged["changes"], json!([]));
    assert_eq!(unchanged["change_check"]["status"], "unchanged");
    assert_eq!(unchanged["change_check"]["working_incomplete_records"], 0);
    let budgets = summary(0);
    assert_eq!(budgets["budget_check"]["status"], "passed");
    assert_eq!(budgets["budget_check"]["limits"][0]["matched_syscalls"], 1);

    // Linux masks the exit status to eight bits for the process exit marker.
    fs::write(&failing, finished(77, 256, false)).unwrap();
    let changed = report_with_code(&compare(path, &checked), 2);
    let rows = changed["changes"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "result");
    assert_eq!(rows[0]["syscall"], "exit_group");
    assert_eq!(
        rows[0]["representative_working_result"],
        "No return (exit status 0)"
    );
    assert_eq!(
        rows[0]["representative_failing_result"],
        "No return (exit status 256)"
    );
    assert_eq!(changed["change_check"]["status"], "changed");

    fs::write(&working, finished(21, 0, true)).unwrap();
    fs::write(&failing, finished(77, 0, true)).unwrap();
    let unknown = report_with_code(&compare(path, &checked), 1);
    assert_eq!(unknown["change_check"]["status"], "inconclusive");
    assert_eq!(unknown["change_check"]["working_incomplete_records"], 1);
    let budgets = summary(1);
    assert_eq!(budgets["budget_check"]["status"], "inconclusive");
    assert_eq!(budgets["budget_check"]["working_incomplete_records"], 1);
}

#[test]
fn change_check_reports_uncertain_matches_and_incomplete_records_as_inconclusive() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let working = path.join("working.strace");
    let failing = path.join("failing.strace");
    let enter = "5 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n";
    fs::write(&working, format!("{enter}5 access(\"/old\", R_OK) = 0\n")).unwrap();
    fs::write(&failing, format!("{enter}5 chdir(\"/new\") = 0\n")).unwrap();
    let args = ["--working", "working.strace", "--failing", "failing.strace"];
    let checked = [&args[..], &["--fail-on-change"]].concat();
    let comparison = report_with_code(&compare(path, &checked), 1);
    assert_eq!(comparison["changes"][0]["kind"], "unaligned");
    assert_eq!(comparison["change_check"]["status"], "inconclusive");
    assert_eq!(comparison["change_check"]["confirmed_changes"], 0);
    assert_eq!(comparison["change_check"]["uncertain_changes"], 1);

    let truncated = format!("{enter}5 read(3,  <unfinished ...>\n");
    fs::write(&working, &truncated).unwrap();
    fs::write(&failing, &truncated).unwrap();
    let report = report_with_code(&compare(path, &checked), 1);
    assert_eq!(report["change_check"]["status"], "inconclusive");
    assert_eq!(report["change_check"]["working_incomplete_records"], 1);
    assert_eq!(report["change_check"]["failing_incomplete_records"], 1);

    let duplicate = [&checked, &["--fail-on-change"][..]].concat();
    let invalid = compare(path, &duplicate);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(invalid.stdout.is_empty());
    let reply: Value = serde_json::from_slice(&invalid.stderr).unwrap();
    assert!(
        reply["error"]
            .as_str()
            .unwrap()
            .contains("specify --fail-on-change only once")
    );
}

#[test]
fn alignment_scope_keeps_hidden_uncertainty_in_a_reliable_only_check() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("working.strace"),
        concat!(
            "21 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "21 access(\"/tmp/known\", R_OK) = 0\n",
            "21 read(90</tmp/recovered>, \"a\", 1) = 1\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("failing.strace"),
        concat!(
            "77 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "77 access(\"/tmp/known\", R_OK) = -1 EACCES (Permission denied)\n",
            "77 read(4</tmp/recovered>, \"a\", 1) = -1 EBADF (Bad file descriptor)\n",
        ),
    )
    .unwrap();
    let files = ["--working", "working.strace", "--failing", "failing.strace"];
    let all = report(&compare(path, &files));
    assert!(all.get("alignment_filter").is_none());
    assert_eq!(all["changes"].as_array().unwrap().len(), 2);
    assert_eq!(all["changes"][0]["kind"], "result");
    assert_eq!(all["changes"][0]["uncertain"], false);
    assert_eq!(all["changes"][1]["kind"], "result");
    assert_eq!(all["changes"][1]["uncertain"], true);

    let checked = [&files[..], &["--fail-on-change", "--change-kind", "result"]].concat();
    let check = |flags: &[&str], exit| {
        report_with_code(&compare(path, &[&checked[..], flags].concat()), exit)
    };
    let reliable = check(&["--alignment", "reliable"], 2);
    assert_eq!(reliable["alignment_filter"], "reliable");
    assert_eq!(reliable["changes"], json!([all["changes"][0]]));
    assert_eq!(reliable["change_check"]["excluded_uncertain_changes"], 1);

    let hidden = check(&["--alignment", "reliable", "--filter", "read EBADF"], 1);
    assert_eq!(hidden["changes"], json!([]));
    assert_eq!(hidden["change_check"]["status"], "inconclusive");
    assert_eq!(hidden["change_check"]["confirmed_changes"], 0);
    assert_eq!(hidden["change_check"]["uncertain_changes"], 0);
    assert_eq!(hidden["change_check"]["excluded_uncertain_changes"], 1);

    let uncertain = check(&["--alignment", "uncertain", "--filter", "read EBADF"], 1);
    assert_eq!(uncertain["alignment_filter"], "uncertain");
    assert_eq!(
        uncertain["changes"][0]["failing_evidence"]["errno"],
        "EBADF"
    );
    assert_eq!(uncertain["change_check"]["uncertain_changes"], 1);
    assert!(
        uncertain["change_check"]
            .get("excluded_uncertain_changes")
            .is_none()
    );

    let unrelated = check(
        &["--alignment", "reliable", "--filter", "missing fixture"],
        0,
    );
    assert_eq!(unrelated["change_check"]["status"], "unchanged");
    assert!(
        unrelated["change_check"]
            .get("excluded_uncertain_changes")
            .is_none()
    );
}

#[test]
fn change_check_cannot_pass_a_filtered_comparison_that_hit_its_row_limit() {
    use std::fmt::Write as _;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut input = "5 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n".to_owned();
    fs::write(path.join("working.strace"), &input).unwrap();
    for index in 0..20_010 {
        writeln!(input, "5 access(\"/observed/{index}\", R_OK) = 0").unwrap();
    }
    fs::write(path.join("failing.strace"), input).unwrap();
    let args = [
        "--working",
        "working.strace",
        "--failing",
        "failing.strace",
        "--fail-on-change",
    ];
    let filtered = [&args[..], &["--filter", "unseen-marker"]].concat();
    let output = report_with_code(&compare(path, &filtered), 1);
    assert_eq!(output["limited"], true);
    assert_eq!(output["changes"], json!([]));
    assert_eq!(output["change_check"]["status"], "inconclusive");

    let observed = [&args[..], &["--filter", "/observed/0"]].concat();
    let output = report_with_code(&compare(path, &observed), 2);
    assert_eq!(output["limited"], true);
    assert_eq!(output["change_check"]["status"], "changed");
    assert_eq!(output["change_check"]["confirmed_changes"], 1);
}

#[test]
fn timing_rows_cannot_displace_later_call_changes_or_make_hidden_timing_inconclusive() {
    use std::fmt::Write as _;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut working = String::from(
        "5 1700000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0 <0.001000>\n",
    );
    let mut failing = working.clone();
    for index in 1..=20_010 {
        let line = format!("5 1700000000.{index:06} access(\"/jitter/{index}\", F_OK) = 0");
        writeln!(working, "{line} <0.001000>").unwrap();
        writeln!(failing, "{line} <0.005000>").unwrap();
    }
    for (time, name) in [(20_011, "z-first"), (20_012, "a-second")] {
        let call = format!("5 1700000000.{time:06} access(\"/late/{name}\", F_OK)");
        writeln!(working, "{call} = 0 <0.001000>").unwrap();
        writeln!(failing, "{call} = -1 EACCES (Permission denied) <0.001000>").unwrap();
    }
    failing.push_str("5 1700000000.020013 access(\"/late/added\", F_OK) = 0 <0.001000>\n");
    fs::write(path.join("working.strace"), working).unwrap();
    fs::write(path.join("failing.strace"), failing).unwrap();
    let files = [
        "--working",
        "working.strace",
        "--failing",
        "failing.strace",
        "--fail-on-change",
    ];
    let check = |flags: &[&str], exit| {
        report_with_code(&compare(path, &[files.as_slice(), flags].concat()), exit)
    };

    let changes = check(&["--anchor", "1:20012,1:20012"], 2);
    assert_eq!(changes["total_changes"], 20_000);
    assert_eq!(changes["limited"], false);
    assert_eq!(changes["timing_limited"], true);
    assert_eq!(changes["change_check"]["confirmed_changes"], 3);
    let rows = changes["changes"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["resource"], "\"/late/z-first\"");
    assert_eq!(rows[0]["first_divergence"], true);
    assert_eq!(rows[0]["failing_evidence"]["errno"], "EACCES");
    assert_eq!(rows[1]["resource"], "\"/late/a-second\"");
    assert_eq!(rows[2]["kind"], "added");
    assert_eq!(changes["timing_anchor"]["working"]["line"], 20_012);
    assert_eq!(rows[0]["working_evidence"]["offset_from_anchor_ns"], 0);

    let added = check(&["--change-kind", "added"], 2);
    assert_eq!(added["changes"].as_array().unwrap().len(), 1);
    assert_eq!(added["changes"][0]["kind"], "added");
    assert_eq!(added["changes"][0]["resource"], rows[2]["resource"]);
    let counts = check(&["--change-kind", "count", "--include-timing"], 0);
    assert_eq!(counts["change_kind"], "count");
    assert_eq!(counts["changes"], json!([]));
    assert_eq!(counts["limited"], false);
    assert_eq!(counts["change_check"]["status"], "unchanged");

    let no_behavioral_changes = check(&["--filter", "absent-resource"], 0);
    assert_eq!(no_behavioral_changes["change_check"]["status"], "unchanged");
    let omitted_timing = check(&["--include-timing", "--filter", "/jitter/20010"], 1);
    assert_eq!(omitted_timing["limited"], true);
    assert_eq!(omitted_timing["timing_limited"], true);
    assert_eq!(omitted_timing["changes"], json!([]));
    assert_eq!(omitted_timing["change_check"]["status"], "inconclusive");
    let both = check(&["--include-timing", "--filter", "/late"], 2);
    assert_eq!(both["limited"], true);
    assert_eq!(both["change_check"]["confirmed_changes"], 3);
}

#[test]
fn uses_even_an_unchanged_call_as_a_timing_reference() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("working.strace"),
        concat!(
            "1700000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "1700000000.001000 access(\"/tmp/before\", F_OK) = 0\n",
            "1700000000.006000 access(\"/tmp/phase\", F_OK) = 0\n",
            "1700000000.010000 access(\"/tmp/after\", F_OK) = 0\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("failing.strace"),
        concat!(
            "execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "1800000000.004000 access(\"/tmp/before\", F_OK) = -1 ENOENT (Missing)\n",
            "1800000000.008000 access(\"/tmp/phase\", F_OK) = 0\n",
            "1800000000.013000 access(\"/tmp/after\", F_OK) = -1 EACCES (Permission denied)\n",
        ),
    )
    .unwrap();
    let inputs = ["--working", "working.strace", "--failing", "failing.strace"];
    let anchored = [&inputs[..], &["--anchor", "1:3,1:3"]].concat();
    let result = report(&compare(path, &anchored));
    assert_eq!(
        result["timing_anchor"],
        json!({
            "syscall": "access",
            "working": {"file_number": 1, "file_name": "working.strace", "line": 3},
            "failing": {"file_number": 1, "file_name": "failing.strace", "line": 3},
        })
    );
    let changes = result["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["working_evidence"]["elapsed_ns"], 1_000_000);
    assert!(changes[0]["failing_evidence"]["elapsed_ns"].is_null());
    assert_eq!(
        changes[0]["working_evidence"]["offset_from_anchor_ns"],
        -5_000_000
    );
    assert_eq!(
        changes[0]["failing_evidence"]["offset_from_anchor_ns"],
        -4_000_000
    );
    assert_eq!(
        changes[1]["working_evidence"]["offset_from_anchor_ns"],
        4_000_000
    );
    assert_eq!(
        changes[1]["failing_evidence"]["offset_from_anchor_ns"],
        5_000_000
    );

    let filtered = [&anchored[..], &["--filter", "EACCES"]].concat();
    let filtered = report(&compare(path, &filtered));
    assert_eq!(filtered["timing_anchor"], result["timing_anchor"]);
    assert_eq!(filtered["changes"], json!([changes[1]]));

    for (selector, message) in [
        ("0:3,1:3", "one-based file and line"),
        ("1:1,1:1", "reliably aligned call"),
        ("1:3,1:4", "reliably aligned call"),
        ("2:3,1:3", "reliably aligned call"),
    ] {
        let failed = compare(path, &[&inputs[..], &["--anchor", selector]].concat());
        assert!(!failed.status.success());
        assert!(failed.stdout.is_empty());
        let error: Value = serde_json::from_slice(&failed.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(message),
            "{error}"
        );
    }
}

#[test]
fn time_window_requires_a_changed_pair_and_applies_errno_to_that_pair() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("working.strace"),
        concat!(
            "21 1700000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "21 1700000000.001000 access(\"/tmp/settings\", R_OK) = -1 ENOENT (Missing)\n",
            "21 1700000000.002000 access(\"/tmp/settings\", R_OK) = 0\n",
            "21 1700000000.004000 access(\"/tmp/settings\", R_OK) = 0\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("failing.strace"),
        concat!(
            "87 1800000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "87 1800000000.001000 access(\"/tmp/settings\", R_OK) = -1 ENOENT (Missing)\n",
            "87 1800000000.002501 access(\"/tmp/settings\", R_OK) = -1 EACCES (Denied)\n",
            "87 1800000000.004000 access(\"/tmp/settings\", R_OK) = -1 EROFS (Read-only)\n",
        ),
    )
    .unwrap();
    let inputs = ["--working", "working.strace", "--failing", "failing.strace"];
    let checked = [&inputs[..], &["--fail-on-change"]].concat();

    let unchanged = report(&compare(
        path,
        &[&checked[..], &["--time-through-ms", "1"]].concat(),
    ));
    assert_eq!(unchanged["time_window"], json!({"through_ns": 1_000_000}));
    assert_eq!(unchanged["changes"], json!([]));
    assert_eq!(unchanged["change_check"]["status"], "unchanged");

    let anchored = [
        &checked[..],
        &[
            "--anchor",
            "1:4,1:4",
            "--time-from-ms",
            "-1.499",
            "--time-through-ms",
            "-1.499",
            "--change-kind",
            "result",
        ],
    ]
    .concat();
    let match_output = compare(
        path,
        &[&anchored[..], &["--filter", "access EACCES"]].concat(),
    );
    let change = report_with_code(&match_output, 2);
    let [pair] = change["changes"].as_array().unwrap().as_slice() else {
        panic!("{change}");
    };
    assert_eq!(pair["evidence_pair"], 2);
    assert_eq!(
        pair["working_evidence"]["offset_from_anchor_ns"],
        -2_000_000
    );
    assert_eq!(
        pair["failing_evidence"]["offset_from_anchor_ns"],
        -1_499_000
    );
    assert_eq!(
        change["time_window"],
        json!({"from_ns": -1_499_000, "through_ns": -1_499_000})
    );
    let different_pair = report(&compare(
        path,
        &[&anchored[..], &["--filter", "access EROFS"]].concat(),
    ));
    assert_eq!(different_pair["changes"], json!([]));
    assert_eq!(different_pair["change_check"]["status"], "unchanged");

    for (options, message) in [
        (
            &["--time-from-ms", "0.0000001"][..],
            "up to six decimal places",
        ),
        (
            &["--time-from-ms", "4", "--time-through-ms", "-1"][..],
            "start must be at or before its end",
        ),
        (
            &["--time-from-ms", "0", "--time-from-ms", "3"][..],
            "specify --time-from-ms only once",
        ),
    ] {
        let failed = compare(path, &[&inputs[..], options].concat());
        assert_eq!(failed.status.code(), Some(1));
        assert!(failed.stdout.is_empty());
        let error: Value = serde_json::from_slice(&failed.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(message),
            "{error}"
        );
    }
}

#[test]
fn time_window_reports_unplaced_changes_and_keeps_known_one_sided_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("working.strace"),
        concat!(
            "21 1700000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "21 1700000000.010000 access(\"/tmp/settings\", R_OK) = 0\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("failing.strace"),
        concat!(
            "87 1800000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "87 access(\"/tmp/settings\", R_OK) = -1 EACCES (Denied)\n",
            "87 1800000000.002000 access(\"/tmp/extra\", R_OK) = 0\n",
        ),
    )
    .unwrap();
    let inputs = ["--working", "working.strace", "--failing", "failing.strace"];
    let timed = [&inputs[..], &["--time-through-ms", "+2"]].concat();
    let result = report(&compare(path, &timed));
    let [addition] = result["changes"].as_array().unwrap().as_slice() else {
        panic!("{result}");
    };
    assert_eq!(result["time_window"], json!({"through_ns": 2_000_000}));
    assert_eq!(result["unplaced_time_changes"], 1);
    assert_eq!(addition["kind"], "added");
    assert!(addition["working_evidence"].is_null());
    assert_eq!(addition["failing_evidence"]["elapsed_ns"], 2_000_000);
    let checked = [&timed[..], &["--fail-on-change", "--change-kind", "result"]].concat();
    let inconclusive = report_with_code(&compare(path, &checked), 1);
    assert_eq!(inconclusive["change_check"]["status"], "inconclusive");
    assert_eq!(inconclusive["changes"], json!([]));
    assert_eq!(inconclusive["unplaced_time_changes"], 1);
    let no_match = report(&compare(
        path,
        &[&checked[..], &["--filter", "ENOENT"]].concat(),
    ));
    assert_eq!(no_match["change_check"]["status"], "unchanged");
    assert!(no_match.get("unplaced_time_changes").is_none());

    let before_run = report(&compare(
        path,
        &[
            &inputs[..],
            &["--time-through-ms", "-0.000001", "--fail-on-change"],
        ]
        .concat(),
    ));
    assert_eq!(before_run["changes"], json!([]));
    assert_eq!(before_run["change_check"]["status"], "unchanged");
    assert!(before_run.get("unplaced_time_changes").is_none());

    let working_inside = [
        &inputs[..],
        &[
            "--time-from-ms",
            "10",
            "--fail-on-change",
            "--filter",
            "EACCES",
        ],
    ]
    .concat();
    let match_report = report_with_code(&compare(path, &working_inside), 2);
    assert_eq!(match_report["change_check"]["status"], "changed");
    assert!(match_report.get("unplaced_time_changes").is_none());
}

#[test]
fn time_window_uses_extra_calls_for_count_changes_and_thresholds_for_timing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("working.strace"),
        concat!(
            "21 1700000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "21 1700000000.001000 access(\"/tmp/counter\", R_OK) = 0\n",
            "21 1700000000.002000 access(\"/tmp/counter\", R_OK) = 0\n",
            "21 1700000000.004000 clock_nanosleep(0, 0, 0x0, NULL) = 0 <0.002000>\n",
            "21 1700000000.006000 clock_nanosleep(0, 0, 0x0, NULL) = 0 <0.002000>\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("failing.strace"),
        concat!(
            "87 1800000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
            "87 1800000000.001000 access(\"/tmp/counter\", R_OK) = 0\n",
            "87 1800000000.004000 clock_nanosleep(0, 0, 0x0, NULL) = 0 <0.002200>\n",
            "87 1800000000.006000 clock_nanosleep(0, 0, 0x0, NULL) = 0 <0.005000>\n",
        ),
    )
    .unwrap();
    let inputs = ["--working", "working.strace", "--failing", "failing.strace"];
    for (kind, before, at) in [("count", "1", "2"), ("timing", "4", "6")] {
        let scoped = [&inputs[..], &["--change-kind", kind]].concat();
        let early = report(&compare(
            path,
            &[&scoped[..], &["--time-through-ms", before]].concat(),
        ));
        assert_eq!(early["changes"], json!([]), "{kind}");
        let exact = report(&compare(
            path,
            &[
                &scoped[..],
                &["--time-from-ms", at, "--time-through-ms", at],
            ]
            .concat(),
        ));
        let [pair] = exact["changes"].as_array().unwrap().as_slice() else {
            panic!("{exact}");
        };
        assert_eq!(pair["kind"], kind);
        assert_eq!(pair["evidence_pair"], 2);
        assert_eq!(
            pair["working_evidence"]["elapsed_ns"],
            at.parse::<u64>().unwrap() * 1_000_000
        );
    }
}

#[test]
fn replays_applied_options_from_a_comparison_report_with_explicit_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (file, epoch, duration) in [
        ("working trace.strace", 1700000000, "0.002000"),
        ("failing trace.strace", 1800000000, "0.005000"),
    ] {
        fs::write(
            path.join(file),
            format!(
                "{epoch}.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n\
                 {epoch}.002500 clock_nanosleep(0, 0, 0x0, NULL) = 0 <{duration}>\n\
                 {epoch}.004000 access(\"/tmp/phase\", R_OK) = 0\n"
            ),
        )
        .unwrap();
    }
    let inputs = [
        "--working",
        "working trace.strace",
        "--failing",
        "failing trace.strace",
    ];
    let exact_options = [
        "--filter",
        "clock_nanosleep",
        "--change-kind",
        "timing",
        "--alignment",
        "reliable",
        "--min-timing-ms",
        "0.200001",
        "--min-timing-percent",
        "15",
        "--time-from-ms",
        "-1.500001",
        "--time-through-ms",
        "-1.5",
        "--anchor",
        "1:3,1:3",
        "--fail-on-change",
    ];
    let direct = report_with_code(&compare(path, &[&inputs[..], &exact_options].concat()), 2);
    assert_eq!(direct["changes"].as_array().unwrap().len(), 1);
    let mut saved = direct.clone();
    saved["changes"] = json!([]);
    saved["working"]["file_names"] = json!(["unavailable original trace.strace"]);
    saved["failing"]["file_names"] = json!(["different original trace.strace"]);
    saved["change_check"]["status"] = json!("unchanged");
    let file = "saved comparison.json";
    fs::write(path.join(file), serde_json::to_vec(&saved).unwrap()).unwrap();
    let replay = [&inputs[..], &["--options-from-report", file]].concat();
    let without_check = report(&compare(path, &replay));
    let mut expected = direct.clone();
    expected.as_object_mut().unwrap().remove("change_check");
    assert_eq!(without_check, expected);
    assert_eq!(
        report_with_code(
            &compare(path, &[&replay[..], &["--fail-on-change"]].concat()),
            2,
        ),
        direct
    );

    let directory_report = "comparison directory.json";
    fs::create_dir(path.join(directory_report)).unwrap();
    let oversized_report = "oversized comparison.json";
    fs::File::create(path.join(oversized_report))
        .unwrap()
        .set_len(256 * 1024 * 1024 + 1)
        .unwrap();
    for (report, message) in [
        (directory_report, "regular file"),
        (
            oversized_report,
            "Syscall comparison report exceeds 256 MiB",
        ),
    ] {
        let rejected = compare(
            path,
            &[&inputs[..], &["--options-from-report", report]].concat(),
        );
        assert_eq!(rejected.status.code(), Some(1), "{report}: {rejected:?}");
        assert!(rejected.stdout.is_empty(), "{report}: {rejected:?}");
        let error: Value = serde_json::from_slice(&rejected.stderr).unwrap();
        assert_eq!(error["ok"], false, "{error}");
        assert!(
            error["error"].as_str().unwrap().contains(message),
            "{error}"
        );
    }
    fs::remove_file(path.join(oversized_report)).unwrap();

    let missing_inputs = compare(path, &["--options-from-report", file]);
    assert_eq!(missing_inputs.status.code(), Some(1));
    let failure: Value = serde_json::from_slice(&missing_inputs.stderr).unwrap();
    assert!(
        failure["error"]
            .as_str()
            .unwrap()
            .contains("provide at least one --working")
    );

    for options in [
        &["--filter", "getpid"][..],
        &["--include-timing"],
        &["--change-kind", "added"],
        &["--alignment", "uncertain"],
        &["--working-pid", "21"],
        &["--failing-pid", "77"],
        &["--min-timing-ms", "1"],
        &["--min-timing-percent", "25"],
        &["--time-from-ms", "0"],
        &["--time-through-ms", "1"],
        &["--anchor", "1:1,1:1"],
    ] {
        let rejected = compare(path, &[&replay[..], options].concat());
        assert_eq!(rejected.status.code(), Some(1), "{options:?}");
        assert!(rejected.stdout.is_empty(), "{options:?}");
        let error: Value = serde_json::from_slice(&rejected.stderr).unwrap();
        assert!(
            error["error"]
                .as_str()
                .unwrap()
                .contains("explicit comparison options")
        );
    }

    for (field, value, message) in [
        (
            "schema_version",
            json!(5),
            "Unsupported syscall comparison report schema version",
        ),
        (
            "time_window",
            json!({"from_ns": 1, "through_ns": -1}),
            "Invalid time window bounds",
        ),
        ("time_window", json!({}), "Invalid time window bounds"),
        (
            "timing_thresholds",
            json!({"minimum_delta_ns": 1, "minimum_slower_percent": 101}),
            "threshold must be from 0 to 100",
        ),
        (
            "timing_anchor",
            json!({"working": {"file_number": 0, "line": 3}, "failing": {"file_number": 1, "line": 3}}),
            "requires one-based file and line positions",
        ),
        (
            "timing_anchor",
            json!({"working": {"file_number": 2, "line": 3}, "failing": {"file_number": 1, "line": 3}}),
            "The report's timing reference must identify a reliably aligned call",
        ),
    ] {
        let mut invalid = saved.clone();
        invalid[field] = value;
        fs::write(path.join(file), serde_json::to_vec(&invalid).unwrap()).unwrap();
        let rejected = compare(path, &replay);
        assert_eq!(rejected.status.code(), Some(1), "{field}");
        assert!(rejected.stdout.is_empty(), "{field}");
        let error: Value = serde_json::from_slice(&rejected.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(message),
            "{error}"
        );
    }

    fs::write(
        path.join(file),
        r#"{"schema_version":1,"filter":"clock_nanosleep","include_timing":false,"changes":[]}"#,
    )
    .unwrap();
    let old = report(&compare(path, &replay));
    assert_eq!(old["filter"], "clock_nanosleep");
    assert_eq!(old["include_timing"], false);
    assert_eq!(old["changes"], json!([]));
    assert!(old.get("time_window").is_none());
}

#[test]
fn scopes_changes_to_paired_processes_and_keeps_one_sided_calls() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("working.strace"),
        concat!(
            "21 execve(\"/bin/launcher-a\", [\"a\"], NULL) = 0\n",
            "21 clone(flags=SIGCHLD) = 22\n",
            "22 execve(\"/bin/worker\", [\"worker\"], NULL) = 0\n",
            "22 access(\"/tmp/settings\", R_OK) = 0\n",
            "22 access(\"/tmp/removed\", R_OK) = 0\n",
            "22 getuid() = 1000\n",
            "31 execve(\"/bin/launcher-b\", [\"b\"], NULL) = 0\n",
            "31 clone(flags=SIGCHLD) = 32\n",
            "32 execve(\"/bin/worker\", [\"worker\"], NULL) = 0\n",
            "32 access(\"/tmp/settings\", R_OK) = 0\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("failing.strace"),
        concat!(
            "81 execve(\"/bin/launcher-a\", [\"a\"], NULL) = 0\n",
            "81 clone(flags=SIGCHLD) = 82\n",
            "82 execve(\"/bin/worker\", [\"worker\"], NULL) = 0\n",
            "82 access(\"/tmp/settings\", R_OK) = -1 EACCES (Denied)\n",
            "82 getuid() = 1000\n",
            "82 access(\"/tmp/added\", R_OK) = 0\n",
            "91 execve(\"/bin/launcher-b\", [\"b\"], NULL) = 0\n",
            "91 clone(flags=SIGCHLD) = 92\n",
            "92 execve(\"/bin/worker\", [\"worker\"], NULL) = 0\n",
            "92 access(\"/tmp/settings\", R_OK) = -1 ENOENT (Missing)\n",
        ),
    )
    .unwrap();
    let inputs = ["--working", "working.strace", "--failing", "failing.strace"];
    let all = report(&compare(path, &inputs));
    assert_eq!(all["changes"].as_array().unwrap().len(), 4);
    assert!(all.get("working_pid_filter").is_none());
    let scoped = [
        &inputs[..],
        &[
            "--working-pid",
            "22",
            "--failing-pid",
            "82",
            "--alignment",
            "reliable",
        ],
    ]
    .concat();
    let result = report(&compare(path, &scoped));
    assert_eq!(result["working_pid_filter"], 22);
    assert_eq!(result["failing_pid_filter"], 82);
    let changes = result["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 3);
    assert!(changes.iter().all(|change| {
        change["executable"] == "/bin/worker"
            && change["working_pid"] == 22
            && change["failing_pid"] == 82
    }));
    let added = changes
        .iter()
        .find(|change| change["kind"] == "added")
        .unwrap();
    assert!(added["working_evidence"].is_null());
    let missing = changes
        .iter()
        .find(|change| change["kind"] == "missing")
        .unwrap();
    assert!(missing["failing_evidence"].is_null());
    let checked = [
        &scoped[..],
        &["--fail-on-change", "--filter", "access EACCES"],
    ]
    .concat();
    let checked = report_with_code(&compare(path, &checked), 2);
    assert_eq!(checked["change_check"]["confirmed_changes"], 1);
    assert_eq!(checked["changes"][0]["failing_evidence"]["errno"], "EACCES");

    let saved = "process filter.json";
    fs::write(path.join(saved), serde_json::to_vec(&result).unwrap()).unwrap();
    let replay = [&inputs[..], &["--options-from-report", saved]].concat();
    assert_eq!(report(&compare(path, &replay)), result);

    let quiet = [&inputs[..], &["--working-pid", "21", "--fail-on-change"]].concat();
    let quiet = report(&compare(path, &quiet));
    assert_eq!(quiet["change_check"]["status"], "unchanged");
    assert_eq!(quiet["changes"], json!([]));

    for (options, message) in [
        (
            &["--working-pid", "0"][..],
            "requires a positive process ID",
        ),
        (
            &["--failing-pid", "22", "--fail-on-change"][..],
            "Failing PID 22 was not present",
        ),
        (
            &[
                "--working-pid",
                "22",
                "--failing-pid",
                "92",
                "--fail-on-change",
            ][..],
            "do not form a process pair",
        ),
    ] {
        let failed = compare(path, &[&inputs[..], options].concat());
        assert_eq!(failed.status.code(), Some(1));
        assert!(failed.stdout.is_empty());
        let error: Value = serde_json::from_slice(&failed.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(message),
            "{error}"
        );
    }
}

#[test]
fn compares_split_runs_and_rejects_mismatched_input_sets() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (name, text) in [
        (
            "ok.21",
            concat!(
                "1700000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
                "1700000000.001000 clone(flags=SIGCHLD) = 22\n",
            ),
        ),
        (
            "ok.22",
            concat!(
                "1700000000.002000 execve(\"/bin/helper\", [\"helper\"], NULL) = 0\n",
                "1700000000.003000 openat(AT_FDCWD, \"/tmp/settings\", O_RDONLY) = 3</tmp/settings>\n",
            ),
        ),
        (
            "failed.77",
            concat!(
                "1800000000.000000 execve(\"/bin/diag\", [\"diag\"], NULL) = 0\n",
                "1800000000.001000 clone(flags=SIGCHLD) = 78\n",
            ),
        ),
        (
            "failed.78",
            concat!(
                "1800000000.002000 execve(\"/bin/helper\", [\"helper\"], NULL) = 0\n",
                "1800000000.003000 openat(AT_FDCWD, \"/tmp/settings\", O_RDONLY) = -1 ENOENT (No such file or directory)\n",
            ),
        ),
    ] {
        fs::write(path.join(name), text).unwrap();
    }
    let result = report(&compare(
        path,
        &[
            "--working",
            "ok.22",
            "--working",
            "ok.21",
            "--failing",
            "failed.78",
            "--failing",
            "failed.77",
            "--anchor",
            "1:1,1:1",
        ],
    ));
    assert_eq!(result["working"]["merge_order"], "epoch");
    assert_eq!(
        result["failing"]["file_names"],
        json!(["failed.78", "failed.77"])
    );
    assert_eq!(result["total_changes"], 1);
    let change = &result["changes"][0];
    assert_eq!(change["syscall"], "openat");
    assert_eq!(change["executable"], "/bin/helper");
    assert_eq!(change["working_evidence"]["pid"], 22);
    assert_eq!(change["failing_evidence"]["elapsed_ns"], 3_000_000);
    assert_eq!(
        change["failing_evidence"]["offset_from_anchor_ns"],
        1_000_000
    );
    assert_eq!(result["timing_anchor"]["working"]["file_name"], "ok.22");
    assert_eq!(
        change["failing_evidence"]["sources"],
        json!([{"file_name": "failed.78", "line": 2}])
    );

    let failed = compare(
        path,
        &[
            "--working",
            "ok.21",
            "--working",
            "failed.78",
            "--failing",
            "failed.77",
            "--output-file",
            "invalid.json",
        ],
    );
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    let error: Value = serde_json::from_slice(&failed.stderr).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("Reading the working trace")
    );
    assert!(!path.join("invalid.json").exists());
}
