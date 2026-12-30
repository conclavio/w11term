use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .env("W11TERM_DATA_DIR", directory)
        .arg("list-saved-diagnostics")
        .args(args)
        .output()
        .unwrap()
}

fn result(directory: &Path, args: &[&str]) -> Value {
    let output = run(directory, args);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    reply["result"].clone()
}

fn usage_command(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .env("W11TERM_DATA_DIR", directory)
        .arg("analysis-usage")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn analysis_usage_provider_scopes_each_window_and_rejects_partial_budgets() {
    let data = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| usage_command(data.path(), args);
    for (flag, label) in [
        ("openai", "OpenAI"),
        ("openrouter", "OpenRouter"),
        ("compatible", "Compatible"),
        ("webui", "WebUI"),
    ] {
        let output = run(&[
            "--period",
            "last-7-days",
            "--provider",
            flag,
            "--daily",
            "--compare",
        ]);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        let result = &reply["result"];
        assert_eq!(result["provider"], label);
        for period in [result, &result["previous"]] {
            assert_eq!(period["providers"].as_array().unwrap().len(), 1);
            assert_eq!(period["providers"][0]["provider"], label);
            for key in ["average_charged_usd", "average_estimated_usd"] {
                assert_eq!(period["totals"].get(key), Some(&Value::Null));
                assert_eq!(period["providers"][0].get(key), Some(&Value::Null));
            }
            let days = period["daily"].as_array().unwrap();
            assert_eq!(days.len(), 7);
            for day in days {
                assert_eq!(day["providers"], period["providers"]);
                assert_eq!(day["replies"], 0);
                assert_eq!(day.get("average_charged_usd"), Some(&Value::Null));
                assert_eq!(day.get("average_estimated_usd"), Some(&Value::Null));
            }
        }
    }
    let yesterday = (chrono::Local::now().date_naive() - chrono::Days::new(1)).to_string();
    let output = run(&[
        "--provider",
        "openai",
        "--from",
        &yesterday,
        "--through",
        &yesterday,
    ]);
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["result"]["period"], "custom");
    assert_eq!(reply["result"]["providers"].as_array().unwrap().len(), 1);
    assert_failure(run(&["--provider"]), "Choose --provider");
    assert_failure(run(&["--provider", "unknown"]), "Choose --provider");
    assert_failure(
        run(&["--provider", "openai", "--provider", "openrouter"]),
        "only one --provider",
    );
    assert_failure(
        run(&["--budget", "5", "--provider", "openai"]),
        "budget includes all providers",
    );
    assert_failure(
        run(&["--provider", "webui", "--budget"]),
        "budget includes all providers",
    );
    assert_eq!(fs::read_dir(data.path()).unwrap().count(), 0);
}

#[test]
fn analysis_usage_accepts_inclusive_local_dates_and_checks_the_comparison_window() {
    use chrono::{Days, Local};

    let data = tempfile::tempdir().unwrap();
    let invoke = |args: &[&str]| usage_command(data.path(), args);
    let today = Local::now().date_naive();
    let ago = |days| (today - Days::new(days)).to_string();
    let from = ago(2);
    let through = ago(1);
    let output = invoke(&[
        "--from",
        &from,
        "--through",
        &through,
        "--daily",
        "--compare",
    ]);
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    let current = &reply["result"];
    assert_eq!(current["version"], 1);
    assert_eq!(current["period"], "custom");
    assert_eq!(current["undated_replies"], 0);
    for (range, first) in [(current, 2), (&current["previous"], 4)] {
        assert_eq!(range["from"], ago(first));
        assert_eq!(range["through"], ago(first - 1));
        assert_eq!(range["totals"]["replies"], 0);
        assert_eq!(range["providers"].as_array().unwrap().len(), 4);
        let days = range["daily"].as_array().unwrap();
        assert_eq!(days.len(), 2);
        for (day, bound) in days.iter().zip(["from", "through"]) {
            let mut expected = range["totals"].clone();
            expected["date"] = range[bound].clone();
            expected["providers"] = range["providers"].clone();
            assert_eq!(*day, expected);
        }
    }
    assert_failure(invoke(&["--from", &from]), "--through");
    assert_failure(invoke(&["--through", &through]), "--from");
    let future = (today + Days::new(2)).to_string();
    for args in [
        &["--from", "not-a-date", "--through", &through][..],
        &["--from", &from, "--through", "2025-02-29"],
        &["--from", &through, "--through", &from],
        &["--from", &from, "--through", &future],
        &["--from", &ago(90), "--through", &through],
        // The selected days fit, but the preceding four would include expired dates.
        &["--from", &ago(88), "--through", &ago(85), "--compare"],
        &["--from", &from, "--through", &through, "--period", "today"],
        &["--from", &from, "--through", &through, "--budget", "10"],
    ] {
        let rejected = invoke(args);
        assert_eq!(rejected.status.code(), Some(1), "{args:?}: {rejected:?}");
        assert!(rejected.stdout.is_empty());
        let error: Value = serde_json::from_slice(&rejected.stderr).unwrap();
        assert_eq!(error["ok"], false);
        assert!(!error["error"].as_str().unwrap().is_empty());
    }
    assert_eq!(fs::read_dir(data.path()).unwrap().count(), 0);
}

#[test]
fn analysis_usage_is_offline_read_only_and_fails_closed_on_invalid_data() {
    let data = tempfile::tempdir().unwrap();
    let invoke = |args: &[&str]| usage_command(data.path(), args);
    let output = invoke(&[]);
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    let report = &reply["result"];
    assert_eq!(report["version"], 1);
    assert_eq!(report.as_object().unwrap().len(), 3);
    let totals = &report["totals"];
    assert_eq!(totals["replies"], 0);
    assert_eq!(totals["total_tokens"], 0);
    assert_eq!(totals["unpriced_replies"], 0);
    assert_eq!(totals["unmetered_replies"], 0);
    assert_eq!(totals.get("charged_usd"), Some(&Value::Null));
    assert_eq!(totals.get("estimated_usd"), Some(&Value::Null));
    assert_eq!(totals.get("average_charged_usd"), Some(&Value::Null));
    assert_eq!(totals.get("average_estimated_usd"), Some(&Value::Null));
    let rows = report["providers"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    for (row, provider) in rows
        .iter()
        .zip(["OpenRouter", "OpenAI", "Compatible", "WebUI"])
    {
        let mut expected = totals.clone();
        expected["provider"] = json!(provider);
        assert_eq!(row, &expected);
    }
    for period in [
        "since-reset",
        "today",
        "last-7-days",
        "last-30-days",
        "this-month",
        "last-month",
    ] {
        let before = chrono::Local::now().date_naive();
        let output = invoke(&["--period", period]);
        let after = chrono::Local::now().date_naive();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["ok"], true);
        let filtered = &reply["result"];
        assert!(filtered.get("daily").is_none());
        assert_eq!(filtered["version"], 1);
        assert_eq!(filtered["period"], period);
        assert_eq!(filtered["undated_replies"], 0);
        assert_eq!(filtered["totals"], *totals);
        assert_eq!(filtered["providers"], report["providers"]);
        if period == "since-reset" {
            assert_eq!(filtered.get("from"), Some(&Value::Null));
            assert_eq!(filtered.get("through"), Some(&Value::Null));
        } else {
            let date = |field: &str| {
                filtered[field]
                    .as_str()
                    .unwrap()
                    .parse::<chrono::NaiveDate>()
                    .unwrap()
            };
            let (start, end) = (date("from"), date("through"));
            assert!(start <= end && end <= after);
            if period == "today" {
                assert!(before <= start && start == end);
            }
        }
    }
    for args in [
        ["--daily", "--period", "last-7-days"],
        ["--period", "last-7-days", "--daily"],
    ] {
        let output = invoke(&args);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        let dated = &reply["result"];
        assert_eq!(dated["version"], 1);
        assert_eq!(dated["period"], "last-7-days");
        assert_eq!(dated["totals"], *totals);
        assert_eq!(dated["providers"], report["providers"]);
        let days = dated["daily"].as_array().unwrap();
        assert_eq!(days.len(), 7);
        let first = dated["from"]
            .as_str()
            .unwrap()
            .parse::<chrono::NaiveDate>()
            .unwrap();
        for (index, day) in days.iter().enumerate() {
            let mut expected = totals.clone();
            expected["date"] = json!((first + chrono::Days::new(index as u64)).to_string());
            expected["providers"] = report["providers"].clone();
            assert_eq!(*day, expected);
        }
        assert_eq!(days[6]["date"], dated["through"]);
    }
    for args in [
        vec!["--period", "last-7-days", "--compare"],
        vec!["--daily", "--compare", "--period", "last-7-days"],
        vec!["--compare", "--period", "last-7-days", "--daily"],
        vec!["--period", "last-7-days", "--daily", "--compare"],
    ] {
        let output = invoke(&args);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        let current = &reply["result"];
        let prior = &current["previous"];
        let first: chrono::NaiveDate = current["from"].as_str().unwrap().parse().unwrap();
        assert_eq!(prior["from"], (first - chrono::Days::new(7)).to_string());
        assert_eq!(prior["through"], first.pred_opt().unwrap().to_string());
        assert_eq!(prior["totals"], *totals);
        assert_eq!(prior["providers"], report["providers"]);
        assert!(report.get("spend_changes").is_none());
        assert_eq!(current["spend_changes"], json!([]));
        if args.contains(&"--daily") {
            assert_eq!(prior["daily"].as_array().unwrap().len(), 7);
            assert_eq!(prior["daily"][0]["date"], prior["from"]);
            assert_eq!(prior["daily"][6]["date"], prior["through"]);
            assert_eq!(prior["daily"][0]["providers"], report["providers"]);
        } else {
            assert!(prior.get("daily").is_none());
        }
    }
    for args in [
        vec!["--compare"],
        vec!["--compare", "--period", "since-reset"],
        vec!["--budget", "2.50", "--compare"],
    ] {
        assert_failure(invoke(&args), "--compare requires --period");
    }
    assert_failure(
        invoke(&["--compare", "--period", "today", "--compare"]),
        "Expected analysis-usage",
    );
    let disabled = invoke(&["--budget"]);
    assert!(disabled.status.success());
    let empty: Value = serde_json::from_slice(&disabled.stdout).unwrap();
    assert_eq!(empty["result"].get("budget"), Some(&Value::Null));
    assert_eq!(empty["result"]["period"], "this-month");
    let one_time = invoke(&["--budget", "2.5", "--daily"]);
    assert!(one_time.status.success());
    let reply: Value = serde_json::from_slice(&one_time.stdout).unwrap();
    assert_eq!(reply["result"]["period"], "this-month");
    assert!(reply["result"]["daily"].is_array());
    let check = &reply["result"]["budget"];
    assert_eq!(check["target_usd"], "2.500000000");
    assert_eq!(check["remaining_usd"], "2.500000000");
    let through = reply["result"]["through"]
        .as_str()
        .unwrap()
        .parse::<chrono::NaiveDate>()
        .unwrap();
    let next_month =
        (chrono::Datelike::with_day(&through, 1).unwrap() + chrono::Months::new(1)) - through;
    let days = next_month.num_days();
    assert_eq!(check["days_remaining"], days);
    let nanos = 2_500_000_000i64 / days;
    assert_eq!(
        check["remaining_per_day_usd"],
        format!("{}.{:09}", nanos / 1_000_000_000, nanos % 1_000_000_000)
    );
    assert_eq!(check["reached"], false);
    assert_failure(invoke(&["--budget", "0.001"]), "Enter a USD amount");
    assert_failure(
        invoke(&["--period", "today", "--budget"]),
        "Expected analysis-usage",
    );
    assert_eq!(fs::read_dir(data.path()).unwrap().count(), 0);
    let config = data.path().join("analysis-budget.dpapi");
    fs::write(&config, b"broken").unwrap();
    assert_failure(invoke(&["--budget"]), "Unrecognized analysis budget");
    assert!(invoke(&["--budget", "15"]).status.success());
    assert!(invoke(&[]).status.success());
    assert_eq!(fs::read(&config).unwrap(), b"broken");
    let path = data.path().join("analysis-usage.dpapi");
    fs::write(&path, b"private-invalid-data").unwrap();
    let help = invoke(&["--help"]);
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help.status.success() && help_text.contains("analysis-usage [--period PERIOD]"));
    assert!(help_text.contains("last-month"));
    assert!(help_text.contains("--daily"));
    assert!(help_text.contains("average_charged_usd"));
    assert!(help_text.contains("average_estimated_usd"));
    for args in [
        &["--reset"][..],
        &["--pid", "42"],
        &["--unknown"],
        &["--period"],
        &["--period", "today", "--period", "last-month"],
        &["--period", "today", "extra"],
        &["--daily", "--period", "today", "--daily"],
        &["--daily", "--period", "today", "--period", "today"],
        &["--period", "--daily", "today"],
    ] {
        assert_failure(invoke(args), "Expected analysis-usage");
    }
    assert_failure(invoke(&["--period", "tomorrow"]), "Choose --period");
    assert_failure(invoke(&["--daily"]), "--daily requires --period");
    assert_failure(
        invoke(&["--period", "since-reset", "--daily"]),
        "--daily requires --period",
    );
    assert_failure(
        invoke(&["--daily", "--period", "today"]),
        "Unrecognized analysis usage file",
    );
    assert_failure(
        invoke(&["--period", "today"]),
        "Unrecognized analysis usage file",
    );
    let failure = invoke(&[]);
    assert!(!String::from_utf8_lossy(&failure.stderr).contains("private-invalid-data"));
    assert_failure(failure, "Unrecognized analysis usage file");
    assert_eq!(fs::read(path).unwrap(), b"private-invalid-data");
}

#[test]
fn lists_and_filters_catalog_files_and_ordered_comparisons_without_a_gui() {
    let data = tempfile::tempdir().unwrap();
    let path = data.path();
    let bundle = path.join("Portable fleet.w11deployment");
    let [first, second] = [path.join("run.11"), path.join("run.22")];
    let [before, after] = [path.join("Older fleet.zip"), path.join("Later fleet.zip")];
    let [working, failing] = [path.join("working.strace"), path.join("failing.strace")];
    let receipt = path.join("Verified capture.json");
    let pinned = json!({
        "kind": "deployment-comparison-bundle",
        "paths": [bundle],
        "pinned": true
    });
    let recent = json!({"kind": "syscall-trace", "paths": [first, second]});
    let fleet = json!({
        "kind": "deployment-evidence",
        "sides": [[before], [after]],
        "capture_reports": [null, null]
    });
    let traces = json!({
        "kind": "syscall-trace",
        "sides": [[working], [failing]],
        "capture_reports": [null, receipt]
    });
    let catalog = path.join("recent-diagnostics.json");
    let original = serde_json::to_vec(&json!({
        "version": 1,
        "entries": [pinned, recent],
        "comparisons": [fleet, traces]
    }))
    .unwrap();
    fs::write(&catalog, &original).unwrap();

    assert_eq!(
        result(path, &[]),
        json!({ "entries": [pinned, recent], "comparisons": [fleet, traces] })
    );
    assert_eq!(
        result(
            path,
            &[
                "--section",
                "pinned",
                "--kind",
                "deployment-comparison-bundle"
            ]
        ),
        json!({ "entries": [pinned], "comparisons": [] })
    );
    assert_eq!(
        result(path, &["--section", "recent", "--path-contains", "RUN.22"]),
        json!({ "entries": [recent], "comparisons": [] })
    );
    assert_eq!(
        result(
            path,
            &[
                "--kind",
                "deployment-evidence",
                "--path-contains",
                "LATER FLEET"
            ]
        ),
        json!({ "entries": [], "comparisons": [fleet] })
    );
    assert_eq!(
        result(
            path,
            &[
                "--section",
                "comparisons",
                "--path-contains",
                "verified capture"
            ]
        ),
        json!({ "entries": [], "comparisons": [traces] })
    );
    assert_eq!(fs::read(&catalog).unwrap(), original);
    assert_eq!(fs::read_dir(path).unwrap().count(), 1);
}

#[test]
fn returns_empty_history_on_first_run_and_fails_on_invalid_input() {
    let data = tempfile::tempdir().unwrap();
    let path = data.path();
    assert_eq!(
        result(path, &[]),
        json!({ "entries": [], "comparisons": [] })
    );
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);

    for (args, expected) in [
        (&["--kind", "unknown"][..], "Unknown diagnostic kind"),
        (&["--section", "all"][..], "Choose --section"),
        (&["--path-contains", ""][..], "Provide text"),
        (
            &["--section", "recent", "--section", "pinned"][..],
            "only once",
        ),
    ] {
        assert_failure(run(path, args), expected);
    }

    fs::write(
        path.join("recent-diagnostics.json"),
        br#"{"version":1,"entries":[{"kind":"deployment-evidence","paths":["relative.zip"]}]}"#,
    )
    .unwrap();
    assert_failure(run(path, &[]), "invalid entries");
}

fn assert_failure(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(reply["ok"], false);
    assert!(
        reply["error"].as_str().unwrap().contains(expected),
        "{reply}"
    );
}

fn text_command(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env("W11TERM_DATA_DIR", directory.join("unused"))
        .args(args)
        .output()
        .unwrap()
}

fn comparison(directory: &Path, args: &[&str], code: i32) -> Value {
    let output = text_command(directory, args);
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    assert!(!reply.to_string().contains("private"));
    reply["result"].clone()
}

#[test]
fn compares_time_stamped_messages_without_rewriting_the_archive() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let left = "2026-12-13T02:00:00Z private\r\n[2026-12-13T02:00:01Z] done\r\n";
    let right = "2026-12-13 04:00:00+0200 private\n[2026-12-13T03:00:01Z] done\n";
    fs::write(dir.join("before.txt"), left).unwrap();
    fs::write(dir.join("after.txt"), right).unwrap();
    let reply = comparison(
        dir,
        &[
            "compare-text-files",
            "before.txt",
            "after.txt",
            "--ignore-timestamps",
            "--require-match",
            "--save-comparison",
            "saved.w11diff",
        ],
        2,
    );
    assert_eq!(reply["first_difference"]["reason"], "line-ending");
    assert_eq!(reply["ignore_timestamps"], true);
    let reply = comparison(
        dir,
        &[
            "check-file-comparison",
            "saved.w11diff",
            "--ignore-timestamps",
            "--ignore-line-endings",
            "--require-match",
        ],
        0,
    );
    assert_eq!(reply["matches"], true);
    assert_eq!(reply["exact_output_matches"], false);
    let exact = comparison(
        dir,
        &["check-file-comparison", "saved.w11diff", "--require-match"],
        2,
    );
    assert_eq!(exact["first_difference"]["reason"], "content");
    let saved: Value =
        serde_json::from_slice(&fs::read(dir.join("saved.w11diff")).unwrap()).unwrap();
    assert_eq!(saved["before"]["text"], left);
    assert_eq!(saved["after"]["text"], right);
}

#[test]
fn rechecks_original_text_offline_after_the_source_files_change() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let original = "private\r\nhéllo\r";
    let changed = "private\nhéllo";
    fs::write(dir.join("first output.txt"), original).unwrap();
    fs::write(dir.join("second.txt"), changed).unwrap();
    let check = [
        "compare-text-files",
        "first output.txt",
        "second.txt",
        "--require-match",
        "--save-comparison",
        "saved pair.w11diff",
    ];
    let result = comparison(dir, &check, 2);
    assert_eq!(result["kind"], "file");
    assert_eq!(result["before"], json!({"lines":2,"bytes":original.len()}));
    assert_eq!(result["after"], json!({"lines":2,"bytes":changed.len()}));
    assert_eq!(
        result["first_difference"],
        json!({"line":1,"reason":"line-ending"})
    );
    let path = dir.join("saved pair.w11diff");
    assert_eq!(result["saved_comparison"], json!(path));
    let bytes = fs::read(&path).unwrap();
    let pair: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(pair["before"]["text"], original);
    assert_eq!(pair["after"]["text"], changed);
    assert_eq!(pair["before"]["label"], "Before · first output.txt");
    fs::write(dir.join("first output.txt"), "different").unwrap();
    assert_failure(text_command(dir, &check), "Saving");
    assert_eq!(bytes, fs::read(&path).unwrap());
    let exact = comparison(dir, &["check-file-comparison", "saved pair.w11diff"], 0);
    assert_eq!(exact["matches"], false);
    assert_eq!(exact["first_difference"], result["first_difference"]);
    let normalized = comparison(
        dir,
        &[
            "check-file-comparison",
            "saved pair.w11diff",
            "--ignore-line-endings",
            "--require-match",
        ],
        0,
    );
    assert_eq!(normalized["matches"], true);
    assert!(normalized["first_difference"].is_null());
    assert_eq!(bytes, fs::read(&path).unwrap());
}

#[test]
fn offline_comparison_checks_command_status_without_parsing_labels() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let archive = w11term::sftp::ComparisonArchive::pane_text(
        ("private exit 0".into(), String::new()),
        ("private exit 7".into(), String::new()),
    )
    .unwrap();
    let path = dir.join("runs.w11diff");
    archive.save_new(&path).unwrap();
    let check = ["check-file-comparison", "runs.w11diff", "--require-match"];
    let legacy = comparison(dir, &check, 0);
    assert_eq!(legacy["matches"], true);
    assert_eq!(legacy["exit_codes_compared"], false);
    assert!(legacy["exit_codes_match"].is_null());

    let mut pair = serde_json::to_value(archive).unwrap();
    for codes in [
        json!([7, 0]),
        json!([null, 0]),
        json!([null, null]),
        json!([0, 0]),
    ] {
        pair["command_exit_codes"] = codes.clone();
        fs::write(&path, serde_json::to_vec(&pair).unwrap()).unwrap();
        let equal = codes[0] == codes[1];
        let exact = comparison(dir, &check, if equal { 0 } else { 2 });
        assert_eq!(exact["matches"], equal);
        assert_eq!(exact["exit_codes_compared"], true);
        assert_eq!(exact["exit_codes_match"], equal);
        assert_eq!(exact["before"]["exit_code"], codes[0]);
        assert_eq!(exact["after"]["exit_code"], codes[1]);
        assert_eq!(exact["output_matches"], true);
        assert!(exact["first_difference"].is_null());
        let output = comparison(dir, &[&check[..], &["--output-only"]].concat(), 0);
        assert_eq!(output["matches"], true);
        assert_eq!(output["exit_codes_compared"], false);
        assert_eq!(output["exit_codes_match"], equal);
    }
    pair["format"] = json!("w11term-file-comparison");
    fs::write(&path, serde_json::to_vec(&pair).unwrap()).unwrap();
    assert_failure(
        text_command(dir, &check),
        "cannot contain command exit codes",
    );
}

#[test]
fn offline_command_comparison_keeps_signed_durations_out_of_match_status() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let path = dir.join("runs.w11diff");
    let check = ["check-file-comparison", "runs.w11diff", "--require-match"];
    let mut pair = json!({
        "format": "w11term-pane-comparison",
        "version": 1,
        "before": {"label":"private 123 ms", "text":"private output"},
        "after": {"label":"private 456 ms", "text":"private output"},
        "command_exit_codes": [0, 0]
    });
    // A legacy command pair has statuses but no elapsed times. Labels are not evidence.
    fs::write(&path, pair.to_string()).unwrap();
    let legacy = comparison(dir, &check, 0);
    for side in ["before", "after"] {
        assert_eq!(legacy[side].get("duration_ms"), Some(&Value::Null));
    }
    assert_eq!(legacy.get("duration_delta_ms"), Some(&Value::Null));

    for (times, delta) in [
        (json!([0, 0]), json!(0)),
        (json!([500, 500]), json!(0)),
        (json!([0, 15]), json!(15)),
        (json!([86, 12]), json!(-74)),
        (json!([0, i64::MAX]), json!(i64::MAX)),
        (json!([i64::MAX, 0]), json!(-i64::MAX)),
        (json!([null, 0]), Value::Null),
        (json!([0, null]), Value::Null),
        (json!([null, null]), Value::Null),
    ] {
        pair["command_durations_ms"] = times.clone();
        fs::write(&path, pair.to_string()).unwrap();
        let result = comparison(dir, &check, 0);
        assert_eq!(result["matches"], true);
        assert_eq!(result["output_matches"], true);
        assert_eq!(result["exit_codes_match"], true);
        assert!(result["first_difference"].is_null());
        assert_eq!(result["before"].get("duration_ms"), Some(&times[0]));
        assert_eq!(result["after"].get("duration_ms"), Some(&times[1]));
        assert_eq!(result.get("duration_delta_ms"), Some(&delta));
    }

    pair["command_exit_codes"] = json!([0, 5]);
    pair["command_durations_ms"] = json!([42, 0]);
    fs::write(&path, pair.to_string()).unwrap();
    let different = comparison(dir, &check, 2);
    assert_eq!(different["duration_delta_ms"], -42);
    assert_eq!(different["exit_codes_match"], false);
    let output = comparison(dir, &[&check[..], &["--output-only"]].concat(), 0);
    assert_eq!(output["matches"], true);
    assert_eq!(output["duration_delta_ms"], -42);
}

#[test]
fn offline_command_duration_limits_are_inclusive_and_keep_independent_failures() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("runs.w11diff");
    let mut pair = json!({
        "format":"w11term-pane-comparison", "version":1,
        "before":{"label":"private reference","text":"same"},
        "after":{"label":"private selected","text":"same"},
        "command_exit_codes":[0,0],
    });
    let check = [
        "check-file-comparison",
        "runs.w11diff",
        "--max-duration-increase-ms",
    ];
    for (times, limit, increase, expected, code) in [
        (json!([100, 110]), "10", json!(10), "passed", 0),
        (json!([100, 110]), "9", json!(10), "exceeded", 2),
        (json!([100, 50]), "0", json!(0), "passed", 0),
        (json!([0, 0]), "0", json!(0), "passed", 0),
        (json!([0, 1]), "0", json!(1), "exceeded", 2),
        (json!([null, 0]), "99", Value::Null, "inconclusive", 1),
        (json!([100, null]), "0", Value::Null, "inconclusive", 1),
    ] {
        pair["command_durations_ms"] = times;
        fs::write(&file, pair.to_string()).unwrap();
        let result = comparison(dir, &[&check[..], &[limit]].concat(), code);
        assert_eq!(result["matches"], code == 0);
        assert_eq!(result["output_matches"], true);
        assert!(result["first_difference"].is_null());
        assert_eq!(
            result["duration_check"],
            json!({
                "maximum_increase_ms": limit.parse::<u64>().unwrap(),
                "increase_ms": increase, "outcome": expected,
            })
        );
    }
    pair["command_durations_ms"] = json!([0, 1]);
    pair["command_exit_codes"] = json!([0, 7]);
    fs::write(&file, pair.to_string()).unwrap();
    let run = |options: &[&str], code| comparison(dir, &[&check[..], options].concat(), code);
    assert_eq!(run(&["1"], 2)["duration_check"]["outcome"], "passed");
    assert_eq!(
        run(&["1", "--output-only"], 0)["exit_codes_compared"],
        false
    );
    assert_eq!(
        run(&["0", "--output-only"], 2)["duration_check"]["outcome"],
        "exceeded"
    );
    pair["after"]["text"] = json!("changed");
    fs::write(&file, pair.to_string()).unwrap();
    assert_eq!(
        run(&["1", "--output-only", "--require-match"], 2)["output_matches"],
        false
    );
    for flags in [
        &[][..],
        &["-1"],
        &["1.5"],
        &["0", "--max-duration-increase-ms", "1"],
    ] {
        let raw = text_command(dir, &[&check[..], flags].concat());
        assert_eq!(raw.status.code(), Some(1));
        assert!(raw.stdout.is_empty());
    }
}

#[test]
fn offline_command_comparison_rejects_invalid_durations() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let path = dir.join("runs.w11diff");
    let check = ["check-file-comparison", "runs.w11diff"];
    let mut pair = json!({
        "format": "w11term-pane-comparison",
        "version": 1,
        "before": {"label":"before", "text":"private"},
        "after": {"label":"after", "text":"private"}
    });
    for times in [json!([-1, 0]), json!([1]), json!([1, 2, 3])] {
        pair["command_durations_ms"] = times;
        fs::write(&path, pair.to_string()).unwrap();
        assert_failure(text_command(dir, &check), "Invalid saved file comparison");
    }
    for times in [json!([i64::MAX as u64 + 1, 0]), json!([null, u64::MAX])] {
        pair["command_durations_ms"] = times;
        fs::write(&path, pair.to_string()).unwrap();
        assert_failure(text_command(dir, &check), "duration exceeds");
    }
    pair["format"] = json!("w11term-file-comparison");
    pair["command_durations_ms"] = json!([0, 1]);
    fs::write(&path, pair.to_string()).unwrap();
    assert_failure(
        text_command(dir, &check),
        "cannot contain command durations",
    );
}

#[test]
fn checks_pane_archives_without_using_their_labels_and_rejects_bad_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let pair = w11term::sftp::ComparisonArchive::pane_text(
        ("private path".into(), "a\r\nb".into()),
        ("private host".into(), "a\n\nb".into()),
    )
    .unwrap();
    pair.save_new(&dir.join("pane.w11diff")).unwrap();
    let result = comparison(
        dir,
        &[
            "check-file-comparison",
            "pane.w11diff",
            "--require-match",
            "--ignore-line-endings",
        ],
        2,
    );
    assert_eq!(result["kind"], "pane");
    assert_eq!(
        result["first_difference"],
        json!({"line":2,"reason":"content"})
    );
    fs::write(dir.join("empty"), []).unwrap();
    let empty = comparison(
        dir,
        &["compare-text-files", "empty", "empty", "--require-match"],
        0,
    );
    assert_eq!(empty["before"], json!({"lines":0,"bytes":0}));
    assert_failure(
        text_command(dir, &["check-file-comparison", "empty"]),
        "Invalid saved file comparison",
    );
    for (data, message) in [
        (vec![0], "NUL"),
        (vec![255], "UTF-8"),
        (vec![b'x'; 256 * 1024 + 1], "256 KiB"),
    ] {
        fs::write(dir.join("bad.txt"), data).unwrap();
        assert_failure(
            text_command(
                dir,
                &[
                    "compare-text-files",
                    "empty",
                    "bad.txt",
                    "--save-comparison",
                    "bad.w11diff",
                ],
            ),
            message,
        );
        assert!(!dir.join("bad.w11diff").exists());
    }
}
