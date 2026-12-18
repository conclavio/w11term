use serde_json::{Value, json};

/// Two comparable kernel tables. The captured output also has a quiet CPU
/// and a disk which must not appear in the selected measurement preview.
pub fn kernel_readings(report: &mut Value, busy: u32) {
    let cpu = format!(
        "cpu 100 0 0 100 0 0 0 0 0 0\ncpu0 60 0 0 40 0 0 0 0 0 0\ncpu1 40 0 0 60 0 0 0 0 0 0\n\
         cpu {} 0 0 {} 0 0 0 0 0 0\ncpu0 {} 0 0 {} 0 0 0 0 0 0\ncpu1 40 0 0 160 0 0 0 0 0 0\n",
        100 + busy,
        300 - busy,
        60 + busy,
        140 - busy
    );
    let quiet = "8 16 quiet 1 0 2 0 1 0 2 0 0 0 0";
    let disk = format!(
        "8 0 sda 1 0 2 0 1 0 2 0 0 0 0\n{quiet}\n{quiet}\n8 0 sda 2 0 {busy} 0 1 0 2 0 0 0 0\n"
    );
    for (index, source, text) in [(3, "/proc/stat", cpu), (5, "/proc/diskstats", disk)] {
        report["target"]["probes"][index]["fallback_source"] = json!(source);
        let sample = &mut report["collection"]["samples"][index];
        sample["status"] = json!("missing");
        sample["exit_status"] = json!(127);
        sample["started_unix_ms"] = json!(100);
        sample["finished_unix_ms"] = json!(2100);
        sample["fallback_source"] = json!(source);
        sample["stdout"]["text"] = json!(text);
        sample["stderr"]["text"] = json!("command not found\n");
    }
    report["collection"]["finished_unix_ms"] = json!(2100);
}
