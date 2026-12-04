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
