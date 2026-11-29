use chrono::{DateTime, Local};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use w11term::ssh::health::saved::Document;

fn compare(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .arg("compare-ssh-health")
        .args(args)
        .output()
        .unwrap()
}

fn sample(available_mib: u64, sampled_at: &str) -> Value {
    json!({
        "kind": "w11term-ssh-health",
        "schema_version": 1,
        "endpoint": {"user": "dev", "host": "::1", "port": 2222},
        "sampled_at": sampled_at,
        "stale": false,
        "uptime_seconds": 100,
        "load_average": {"one_minute": 0.5, "five_minutes": 0.5, "fifteen_minutes": 0.5},
        "cpu": {"total_percent": 0, "logical_cpus": [{"id": 0, "percent": 0}]},
        "memory": {
            "total_bytes": 8 * 1024 * 1024,
            "available_bytes": available_mib * 1024 * 1024,
            "used_bytes": (8 - available_mib) * 1024 * 1024,
            "free_bytes": 0,
            "cache_bytes": 0,
            "buffers_bytes": 0,
            "in_use_excluding_cache_bytes": 0,
            "swap_total_bytes": 0,
            "swap_free_bytes": 0
        },
        "pressure": {"windows_seconds": [10, 60, 300]},
        "mounts": [],
        "processes": {"state": "not_requested"}
    })
}

fn write(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

#[test]
fn reports_deltas_and_coverage_without_starting_w11term() {
    let directory = tempfile::tempdir().unwrap();
    let timestamp = "2026-01-15T07:30:00+00:00";
    let mut before = sample(6, timestamp);
    before["network"] = json!({
        "partial": false,
        "interfaces": [{"name": "eth0", "receive_bytes_per_second": 0,
            "packet_problems": {"state": "unavailable"}}]
    });
    write(&directory.path().join("before file.json"), &before);
    write(&directory.path().join("after.json"), &sample(8, timestamp));

    let full = compare(directory.path(), &["before file.json", "after.json"]);
    assert!(
        full.status.success(),
        "{}",
        String::from_utf8_lossy(&full.stderr)
    );
    let full = String::from_utf8(full.stdout).unwrap();
    let local = DateTime::parse_from_rfc3339(timestamp)
        .unwrap()
        .with_timezone(&Local);
    assert!(full.contains(&format!(
        "Sampled {}",
        local.format("%Y-%m-%d %H:%M:%S %:z")
    )));
    assert!(full.contains("SSH endpoint ` dev@[::1]:2222 `"));
    assert!(full.contains("Swap total"));

    let changed = compare(
        directory.path(),
        &["before file.json", "after.json", "--changes-only"],
    );
    assert!(
        changed.status.success(),
        "{}",
        String::from_utf8_lossy(&changed.stderr)
    );
    let changed = String::from_utf8(changed.stdout).unwrap();
    assert!(changed.contains("Before 6.0 MiB · After 8.0 MiB · Change +2.0 MiB"));
    assert!(changed.contains("RX · Before 0 B/s · After Unavailable"));
    assert!(changed.contains("Reported only in Before"));
    assert!(!changed.contains("Swap total"));
    assert!(!changed.contains("## CPU"));

    let same = compare(
        directory.path(),
        &["after.json", "after.json", "--changes-only"],
    );
    assert!(same.status.success());
    assert!(
        String::from_utf8(same.stdout)
            .unwrap()
            .contains("No differences in the readings.")
    );
}

#[test]
fn writes_a_reopenable_comparison_and_can_render_it_after_inputs_are_removed() {
    let directory = tempfile::tempdir().unwrap();
    let before = sample(6, "2026-01-15T07:30:00+00:00");
    let after = sample(8, "2026-07-15T06:30:00+00:00");
    write(&directory.path().join("before.json"), &before);
    write(&directory.path().join("after.json"), &after);
    let args = [
        "before.json",
        "after.json",
        "--format",
        "json",
        "--output-file",
        "comparison.json",
    ];
    let created = compare(directory.path(), &args);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let reply: Value = serde_json::from_slice(&created.stdout).unwrap();
    assert!(reply["ok"].as_bool().unwrap());
    let report_path = directory.path().join("comparison.json");
    let original = fs::read(&report_path).unwrap();
    let archived: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(archived["kind"], "w11term-ssh-health-comparison");
    assert_eq!(archived["before"]["sample"], before);
    assert_eq!(archived["after"]["sample"], after);
    assert!(!compare(directory.path(), &args).status.success());
    assert_eq!(fs::read(&report_path).unwrap(), original);

    fs::remove_file(directory.path().join("before.json")).unwrap();
    fs::remove_file(directory.path().join("after.json")).unwrap();
    assert!(
        Document::open_archive(&report_path)
            .unwrap()
            .after
            .is_some()
    );
    let rendered = compare(directory.path(), &["comparison.json", "--changes-only"]);
    assert!(rendered.status.success());
    assert!(
        String::from_utf8(rendered.stdout)
            .unwrap()
            .contains("Change +2.0 MiB")
    );
}
