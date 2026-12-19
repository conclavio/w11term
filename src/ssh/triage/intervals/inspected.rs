//! Local summaries for the two checks offered by a live process inspection.
use super::{ReviewedCheck, clean_stdout, counter};
use crate::{diagnostic_text::bytes, ssh::health::process_scratchpad_checks};
use std::{collections::BTreeMap, num::NonZeroU32};

pub struct ProcessCheckSummary {
    /// The scratchpad row can identify a PID. Summary-only attachments never do.
    pub label: String,
    pub summary: String,
}

pub fn summarize_process_check(
    command: &str,
    check: &ReviewedCheck,
) -> Option<ProcessCheckSummary> {
    // Read just enough to rebuild the trusted command. A prefix or a matching
    // stdout shape alone must never authorize a summary of a custom check.
    let pid: NonZeroU32 = command
        .strip_prefix("/bin/sh -c '# PID ")?
        .split_once(' ')?
        .0
        .parse()
        .ok()?;
    let started = counter(command.split_once(r#"[ "${20}" = ""#)?.1.split_once('"')?.0)?;
    let stdout = clean_stdout(check)?.strip_suffix('\n')?;
    if stdout.len() > 1024 || !stdout.is_ascii() {
        return None;
    }
    let [status, io] = process_scratchpad_checks(pid, started);
    if command == status {
        Some(ProcessCheckSummary {
            label: format!("PID {pid} · Memory and threads"),
            summary: memory_summary(stdout)?,
        })
    } else if command == io {
        Some(ProcessCheckSummary {
            label: format!("PID {pid} · I/O counters"),
            summary: io_summary(stdout)?,
        })
    } else {
        None
    }
}

fn memory_summary(stdout: &str) -> Option<String> {
    let mut values = BTreeMap::new();
    // Ignore the text description. Share only numbers with fixed local labels.
    let mut rows = stdout.lines();
    let state = rows.next()?.strip_prefix("State:")?.trim_ascii();
    if state.is_empty() {
        return None;
    }
    for row in rows {
        let (name, value) = row.split_once(':')?;
        let value = value.trim_ascii();
        let number = match name {
            "Threads" | "voluntary_ctxt_switches" | "nonvoluntary_ctxt_switches" => counter(value)?,
            "VmRSS" | "VmHWM" | "RssAnon" | "RssFile" | "RssShmem" | "VmSwap" => {
                counter(value.strip_suffix(" kB")?)?.checked_mul(1024)?
            }
            _ => return None,
        };
        if values.insert(name, number).is_some() {
            return None;
        }
    }
    let threads = *values.get("Threads")?;
    let rss = *values.get("VmRSS")?;
    let peak = *values.get("VmHWM")?;
    if threads == 0 || peak < rss {
        return None;
    }
    let mut summary = format!(
        "Process RSS {} · Peak RSS {} · Threads {threads}",
        bytes(rss),
        bytes(peak)
    );
    if let Some(&swap) = values.get("VmSwap") {
        summary.push_str(&format!(" · Swap {}", bytes(swap)));
    }
    Some(summary)
}

fn io_sample(sample: &str) -> Option<BTreeMap<&str, u64>> {
    let mut values = BTreeMap::new();
    for row in sample.lines() {
        let (name, value) = row.split_once(": ")?;
        if !matches!(
            name,
            "rchar"
                | "wchar"
                | "syscr"
                | "syscw"
                | "read_bytes"
                | "write_bytes"
                | "cancelled_write_bytes"
        ) || values.insert(name, counter(value)?).is_some()
        {
            return None;
        }
    }
    (values.len() == 7).then_some(values)
}

fn io_summary(stdout: &str) -> Option<String> {
    let (before, after) = stdout
        .strip_prefix("Before\n")?
        .split_once("\nAfter one second\n")?;
    let before = io_sample(before)?;
    let mut delta = io_sample(after)?;
    for (key, value) in &mut delta {
        *value = value.checked_sub(*before.get(key)?)?;
    }
    // The commands request a sleep, not a measured sample duration. These
    // are changes between readings. Cancelled writeback is a separate counter.
    let mut summary = format!(
        "Process I/O change · Storage reads {} · Writes accounted {} · Read calls {} · Write calls {}",
        bytes(delta["read_bytes"]),
        bytes(delta["write_bytes"]),
        delta["syscr"],
        delta["syscw"]
    );
    let cancelled = delta["cancelled_write_bytes"];
    if cancelled > 0 {
        summary.push_str(&format!(" · Cancelled writeback {}", bytes(cancelled)));
    }
    Some(summary)
}

#[cfg(test)]
mod tests {
    use super::super::tests::complete;
    use super::*;

    const STATUS: &str = "State:\tS (private)\nVmHWM:\t12288 kB\nVmRSS:\t4096 kB\nVmSwap: 0 kB\nThreads:\t3\nvoluntary_ctxt_switches: 123456\n";
    const IO: &str = concat!(
        "Before\nrchar: 75311\nwchar: 100\nsyscr: 120\nsyscw: 200\n",
        "read_bytes: 9000\nwrite_bytes: 3000\ncancelled_write_bytes: 0\n",
        "After one second\nrchar: 75312\nwchar: 100\nsyscr: 123\nsyscw: 200\n",
        "read_bytes: 13096\nwrite_bytes: 3000\ncancelled_write_bytes: 1024\n",
    );

    fn checks() -> [String; 2] {
        process_scratchpad_checks(NonZeroU32::new(31415).unwrap(), 654321)
    }

    #[test]
    fn process_summaries_hide_identity_and_keep_counter_changes_separate() {
        let [status, io] = checks();
        let summary = summarize_process_check(&status, &complete(STATUS)).unwrap();
        assert_eq!(summary.label, "PID 31415 · Memory and threads");
        assert_eq!(
            summary.summary,
            "Process RSS 4.0 MiB · Peak RSS 12.0 MiB · Threads 3 · Swap 0 B"
        );
        let summary = summarize_process_check(&io, &complete(IO)).unwrap();
        assert_eq!(summary.label, "PID 31415 · I/O counters");
        assert_eq!(
            summary.summary,
            "Process I/O change · Storage reads 4.0 KiB · Writes accounted 0 B · Read calls 3 · Write calls 0 · Cancelled writeback 1.0 KiB"
        );
    }

    #[test]
    fn require_the_exact_check_and_a_clean_complete_reading() {
        let [status, io] = checks();
        for (command, stdout) in [(status, STATUS), (io, IO)] {
            for changed in [
                command.replace("exit 82", "exit 0"),
                command.replace("cd /proc/31415", "cd /proc/9"),
                format!("{command} # edited"),
            ] {
                assert!(summarize_process_check(&changed, &complete(stdout)).is_none());
            }
            for check in [
                complete(stdout.trim_end()),
                ReviewedCheck {
                    partial: true,
                    ..complete(stdout)
                },
                ReviewedCheck {
                    stdout_truncated: true,
                    ..complete(stdout)
                },
                ReviewedCheck {
                    stderr: "warning".into(),
                    ..complete(stdout)
                },
                ReviewedCheck {
                    exit_status: Some(82),
                    ..complete(stdout)
                },
            ] {
                assert!(summarize_process_check(&command, &check).is_none());
            }
        }
    }

    #[test]
    fn incomplete_or_contradictory_numeric_evidence_keeps_only_raw_results() {
        let [status, io] = checks();
        for malformed in [
            STATUS.replace("4096 kB", "4096 bytes"),
            STATUS.replace("4096 kB", "18446744073709551615 kB"),
            STATUS.replace("4096 kB", "16384 kB"),
            STATUS.replace("Threads:\t3\n", ""),
            format!("{STATUS}VmRSS: 2 kB\n"),
            format!("{STATUS}unknown: 2\n"),
        ] {
            assert!(summarize_process_check(&status, &complete(&malformed)).is_none());
        }
        for malformed in [
            IO.replace("13096", "8999"),
            IO.replace("75312", "1"),
            IO.replace("syscr: 123\n", ""),
            IO.replace("syscr: 123", "syscr: 123\nsyscr: 456"),
            IO.replace("After one second", "Before"),
            IO.replace("13096", "+13096"),
        ] {
            assert!(summarize_process_check(&io, &complete(&malformed)).is_none());
        }
    }
}
