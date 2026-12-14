//! Only fixed labels and typed measurements cross into an analysis draft.
//! Keep paths, identities and raw probe text out, including on stale reports.

use super::{MemoryValue, ParentCoverage, ProcessMemory};
use std::fmt::Write;

pub fn snapshot(memory: &ProcessMemory, stale: bool) -> String {
    let mut text = String::from("Linux process memory · one sample\n");
    if stale {
        text.push_str("Stale reading retained after a failed refresh.\n");
    }
    text.push_str("Missing measurements are unknown. Names and paths omitted.\n");
    let mut rows = memory.resident().chain(memory.rollup()).peekable();
    if rows.peek().is_none() {
        text.push_str("Process counters unavailable\n");
    } else {
        text.push_str("Process sizes in bytes\n");
        for (label, bytes) in rows {
            writeln!(text, "{label} = {bytes}").unwrap();
        }
    }
    let Some(group) = memory.cgroup.as_deref() else {
        text.push_str("Cgroup v2 unavailable");
        return text;
    };
    text.push_str("\nCgroup v2 · shared scope · sizes in bytes\n");
    for (label, size) in group.sizes() {
        match size {
            MemoryValue::Bytes(n) => writeln!(text, "{label} = {n}"),
            MemoryValue::Unlimited => writeln!(text, "{label} = unlimited"),
        }
        .unwrap();
    }
    for (label, size) in group.memory_breakdown() {
        writeln!(text, "{label} = {size}").unwrap();
    }
    let coverage = match group.parent_coverage() {
        Some(ParentCoverage::MountRoot) => "reached visible mount root",
        Some(ParentCoverage::Partial) => "partial",
        None => "unknown",
    };
    writeln!(text, "Ancestor coverage = {coverage}").unwrap();
    for (label, margin) in group.limit_margins() {
        let scope = if margin.path == group.path {
            "this group"
        } else {
            "ancestor"
        };
        let remaining = i128::from(margin.limit) - i128::from(margin.usage);
        writeln!(text, "{label} · smallest observed margin ({scope}) = {remaining} bytes (usage {}, threshold {})", margin.usage, margin.limit).unwrap();
    }
    for (scope, averages) in [("some", group.pressure.some), ("full", group.pressure.full)] {
        if let Some([short, medium, long]) = averages {
            writeln!(
                text,
                "Memory PSI {scope} · 10s {short}% · 60s {medium}% · 300s {long}%"
            )
            .unwrap();
        }
    }
    for (label, count) in group.events() {
        writeln!(text, "Local event count · {label} = {count}").unwrap();
    }
    for (label, count) in group.reclaim_counters() {
        writeln!(text, "Cumulative count · {label} = {count}").unwrap();
    }
    text.pop();
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::process_memory::parse;
    use base64::{Engine, engine::general_purpose::STANDARD};

    #[test]
    fn process_snapshot_keeps_measured_zero_and_marks_missing_and_stale_readings() {
        let sample =
            parse(b"w11term-health-process-memory-v1\nVmRSS\t20\nVmSwap\t0\nend\n").unwrap();
        let review = snapshot(&sample, true);
        assert!(review.contains("Stale reading"));
        assert!(review.contains("Resident (RSS) = 20480\n"));
        assert!(review.contains("Private anonymous swap = 0\n"));
        assert!(!review.contains("PSS"));
        assert!(review.ends_with("Cgroup v2 unavailable"));
    }

    #[test]
    fn snapshot_distinguishes_scope_and_omits_paths_and_raw_probe_values() {
        let private = STANDARD.encode(b"/private.slice/test.service");
        let input = format!(
            "w11term-health-process-memory-v1\n\
            cgroup.path\t{private}\ncgroup.memory.current\t600\ncgroup.memory.max\tmax\n\
            cgroup.memory.high\t500\ncgroup.event.oom_kill\t0\n\
            cgroup.stat.file\t1024\ncgroup.stat.pgmajfault\t2\ncgroup.stat.extra\tsecret\n\
            cgroup.pressure.some\tavg10=1.00 avg60=0.50 avg300=0.25 total=3\n\
            cgroup.parent\t1\ncgroup.parent.memory.current\t900\n\
            cgroup.parent.memory.max\t950\ncgroup.parents\tpartial\nend\n"
        );
        let review = snapshot(&parse(input.as_bytes()).unwrap(), false);
        for expected in [
            "Process counters unavailable",
            "Group memory hard limit = unlimited",
            "Ancestor coverage = partial",
            "margin (ancestor) = 50 bytes",
            "margin (this group) = -100 bytes",
            "10s 1% · 60s 0.5% · 300s 0.25%",
            "Local event count · Processes killed by OOM = 0",
            "Major page faults = 2",
            "File cache including shared memory = 1024",
        ] {
            assert!(review.contains(expected), "{review}");
        }
        for hidden in [
            "private.slice",
            "test.service",
            &private,
            "extra",
            "secret",
            "Stale",
        ] {
            assert!(!review.contains(hidden));
        }
    }
}
