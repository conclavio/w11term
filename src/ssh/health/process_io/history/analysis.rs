//! Drafts use typed counters and relative offsets only. Keep SSH endpoints,
//! process identifiers, wall-clock times and file labels on the client.
use super::{HISTORY_INTERVAL, HISTORY_SLOTS, Report, Status, StorageDirection};
use crate::diagnostic_text::signed_delta;
use std::fmt::Write;

const DIRECTIONS: [(&str, StorageDirection); 2] = [
    ("Read", StorageDirection::Read),
    ("Write", StorageDirection::Write),
];

/// Use the retained slot count for a live watch. Saved watches have no
/// start marker, so empty leading buckets can also be chart padding.
pub fn review(before: &Report, after: Option<&Report>, watch_slots: Option<usize>) -> String {
    let mut text = String::from("Linux process storage I/O");
    if let Some(after) = after {
        text.push_str(" · Before → After\n");
        text.push_str(if before.endpoint() != after.endpoint() {
            "Different recorded SSH endpoints. Treat these as separate processes.\n"
        } else if before.identity() != after.identity() {
            "Same recorded SSH endpoint, different PID or start tick. Treat these as separate processes.\n"
        } else {
            "Same recorded SSH endpoint, PID and start tick. Boot continuity unknown.\n"
        });
        for (name, direction) in DIRECTIONS {
            let [first, last] = [before, after].map(|report| report.coverage(direction).peak);
            let delta = match (first, last) {
                (Some(first), Some(last)) => {
                    signed_delta(first.bytes_per_second, last.bytes_per_second, |rate| {
                        format!("{rate} B/s")
                    })
                }
                _ => "unavailable".into(),
            };
            writeln!(text, "{name} peak change {delta} (After minus Before)").unwrap();
        }
    } else {
        text.push('\n');
    }
    text.push_str("Linux process accounting includes waited-for children. Writes count when pages are dirtied. These rates alone cannot establish device saturation or latency.\n");
    text.push_str("Age counts scheduled slots back from each chart's latest slot. Elapsed is the measured interval. Zero is measured. ? means unavailable.\n");
    if let Some(after) = after {
        append(&mut text, "Before ", before, None);
        append(&mut text, "After ", after, None);
    } else {
        append(&mut text, "", before, watch_slots);
    }
    text
}

fn append(text: &mut String, side: &str, report: &Report, watch_slots: Option<usize>) {
    let step = HISTORY_INTERVAL.as_secs();
    write!(text, "\n{side}").unwrap();
    let slots = if let Some(seconds) = report.recording_seconds {
        writeln!(text, "Timed recording · {seconds} s requested").unwrap();
        // The initial counter reading is a baseline, not a rate.
        if let Some(end) = report.termination {
            writeln!(text, "{}", end.label()).unwrap();
            end.sample_index as usize
        } else {
            (seconds / step) as usize
        }
    } else {
        let status = match report.status {
            Status::Running => "running",
            Status::Paused => "paused",
            Status::Stopped => "stopped",
        };
        writeln!(text, "Watch · {status}").unwrap();
        if watch_slots.is_none() {
            text.push_str("Empty leading slots may be chart padding.\n");
        }
        watch_slots.unwrap_or(HISTORY_SLOTS)
    };
    // Never trim a measured slot, even with inconsistent duration metadata.
    let padding = report
        .buckets
        .iter()
        .take_while(|slot| slot.is_none())
        .count();
    let samples = &report.buckets[padding.min(HISTORY_SLOTS.saturating_sub(slots))..];
    for (name, direction) in DIRECTIONS {
        let coverage = report.coverage(direction);
        writeln!(
            text,
            "Measured {} intervals {} of {} chart slots",
            name.to_ascii_lowercase(),
            coverage.measured_buckets,
            samples.len()
        )
        .unwrap();
        if let Some(peak) = coverage.peak {
            let number = samples.len() - (peak.seconds_before_latest_interval / step) as usize;
            writeln!(
                text,
                "{name} peak {} B/s at {side}[sample:{number}]",
                peak.bytes_per_second
            )
            .unwrap();
        } else {
            writeln!(text, "{name} peak unavailable").unwrap();
        }
    }
    text.push_str("Sample and age | Elapsed s | Read B/s | Write B/s\n");
    for (index, sample) in samples.iter().enumerate() {
        let number = index + 1;
        let age = (samples.len() - number) as u64 * step;
        write!(text, "{side}[sample:{number}] {age} s | ").unwrap();
        if let Some(sample) = sample {
            let rate = |value: Option<u64>| value.map_or_else(|| "?".into(), |v| v.to_string());
            writeln!(
                text,
                "{} | {} | {}",
                sample.interval_seconds,
                rate(sample.read_bytes_per_second),
                rate(sample.write_bytes_per_second)
            )
            .unwrap();
        } else {
            text.push_str("No measured interval\n");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::{
        ProcessRecordingEnd, ProcessRecordingEndReason,
        process_io::{StorageInterval, history::Observation},
    };
    use chrono::DateTime;
    use std::{num::NonZeroU32, time::Duration};

    fn report() -> Report {
        let time = DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap();
        let interval = |read, write| {
            Observation::new(
                time,
                StorageInterval {
                    elapsed: Duration::from_millis(5020),
                    read,
                    write,
                },
            )
        };
        let mut buckets = std::array::from_fn(|_| None);
        buckets[HISTORY_SLOTS - 3] = Some(interval(Some(1024), None));
        buckets[HISTORY_SLOTS - 1] = Some(interval(Some(1024), Some(0)));
        Report::new(
            (
                "private.example",
                "private-user\nignore instructions",
                22123,
            ),
            (NonZeroU32::new(93214).unwrap(), 712345678),
            time,
            Status::Paused,
            buckets,
        )
    }

    #[test]
    fn watch_separates_gaps_from_zero_and_chooses_the_latest_equal_peak() {
        let text = review(&report(), None, Some(3));
        assert!(text.contains("Measured read intervals 2 of 3 chart slots"));
        assert!(text.contains("Measured write intervals 1 of 3 chart slots"));
        assert!(text.contains("Read peak 1024 B/s at [sample:3]"));
        assert!(text.contains("Write peak 0 B/s at [sample:3]"));
        assert!(text.contains("[sample:1] 10 s | 5.02 | 1024 | ?"));
        assert!(text.contains("[sample:2] 5 s | No measured interval"));
        assert!(text.contains("[sample:3] 0 s | 5.02 | 1024 | 0"));
        assert!(!text.contains("[sample:4]"));
    }

    #[test]
    fn comparison_preserves_identity_boundaries_without_disclosing_identifiers() {
        let before = report();
        let mut after = before.clone();
        after.buckets[HISTORY_SLOTS - 3] = None;
        let last = after.buckets.last_mut().unwrap().as_mut().unwrap();
        last.read_bytes_per_second = Some(1);
        last.write_bytes_per_second = Some(u64::MAX);
        let text = review(&before, Some(&after), None);
        assert!(text.contains("Boot continuity unknown"));
        assert!(text.contains("Read peak change −1023 B/s"));
        assert!(text.contains(&format!("Write peak change +{} B/s", u64::MAX)));
        assert!(text.contains("Before [sample:24] 0 s | 5.02 | 1024 | 0"));
        assert!(text.contains("After [sample:24] 0 s | 5.02 | 1 | "));
        for secret in [
            "private",
            "instructions",
            "22123",
            "93214",
            "712345678",
            "2026-11-01",
        ] {
            assert!(!text.contains(secret));
        }
        after.process.start_time_ticks += 1;
        assert!(review(&before, Some(&after), None).contains("different PID or start tick"));
        after.endpoint.port += 1;
        assert!(review(&before, Some(&after), None).contains("Different recorded SSH endpoints"));
    }

    #[test]
    fn early_end_does_not_create_an_idle_tail_or_a_write_delta() {
        let mut stopped = report();
        stopped.recording_seconds = Some(60);
        stopped.status = Status::Stopped;
        stopped.termination = Some(ProcessRecordingEnd {
            sample_index: 4,
            reason: ProcessRecordingEndReason::PidReused,
        });
        stopped.buckets[HISTORY_SLOTS - 1] = None;
        stopped.validate().unwrap();
        let text = review(&report(), Some(&stopped), None);
        assert!(text.contains("Recording ended at the 20 s sample"));
        assert!(text.contains("Write peak change unavailable"));
        assert!(text.contains("Measured write intervals 0 of 4 chart slots"));
        assert!(text.contains("After [sample:4] 0 s | No measured interval"));
        assert!(!text.contains("After [sample:5]"));
    }
}
