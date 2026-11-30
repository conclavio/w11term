use super::*;
use std::cmp::Reverse;

pub(super) const TITLE: &str = "Process storage I/O";

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum StorageDirection {
    Read,
    Write,
}

#[derive(Default)]
pub(super) struct Group {
    processes: usize,
    measured: usize,
    read: u128,
    write: u128,
}

impl Group {
    pub(super) fn add(&mut self, process: &Process) {
        self.processes += 1;
        if let Some(rate) = process.storage_io {
            self.measured += 1;
            self.read += u128::from(rate.read_bytes_per_second);
            self.write += u128::from(rate.write_bytes_per_second);
        }
    }

    pub(super) fn activity(&self) -> u128 {
        self.read + self.write
    }

    pub(super) fn has_rates(&self) -> bool {
        self.measured != 0
    }

    pub(super) fn counts(&self) -> Option<(usize, usize)> {
        (self.processes != 0).then_some((self.measured, self.processes))
    }

    pub(super) fn fully_measured(&self) -> bool {
        self.has_rates() && self.measured == self.processes
    }

    pub(super) fn rate(&self, direction: StorageDirection) -> Option<u64> {
        if !self.has_rates() {
            return None;
        }
        u64::try_from(match direction {
            StorageDirection::Read => self.read,
            StorageDirection::Write => self.write,
        })
        .ok()
    }
}

pub(super) fn scan_complete(storage: &ProcessStorage, partial: bool) -> bool {
    !partial && storage.baseline_partial == Some(false)
}

pub(super) struct RateEvidence {
    pub(super) value: u64,
    pub(super) lower_bound: bool,
}

pub(super) fn rate_evidence(
    processes: &Processes,
    name: &str,
    direction: StorageDirection,
) -> Option<RateEvidence> {
    let (rows, storage, partial) = sample(processes)?;
    let mut group = Group::default();
    for entry in rows.entries.iter().filter(|entry| entry.name == name) {
        group.add(entry);
    }
    Some(RateEvidence {
        value: group.rate(direction)?,
        lower_bound: !scan_complete(storage, partial) || !group.fully_measured(),
    })
}

pub(super) fn validate(sample: &ProcessRows) -> Result<()> {
    let measured = sample
        .entries
        .iter()
        .filter(|row| row.storage_io.is_some())
        .count();
    if let Some(coverage) = &sample.storage_io {
        let elapsed = coverage.interval_seconds;
        ensure!(
            measured <= coverage.readable_processes
                && coverage.readable_processes <= sample.entries.len()
                && elapsed.is_some() == coverage.baseline_partial.is_some()
                && elapsed.is_none_or(|value| value > 0.0 && value <= 30.0)
                && (elapsed.is_some() || measured == 0),
            "Invalid SSH Health process storage coverage"
        );
    } else {
        ensure!(
            measured == 0,
            "SSH Health process storage coverage is missing"
        );
    }
    Ok(())
}

pub(super) fn sample(processes: &Processes) -> Option<(&ProcessRows, &ProcessStorage, bool)> {
    let (rows, partial) = processes.sample()?;
    Some((rows, rows.storage_io.as_ref()?, partial))
}

pub(super) fn coverage(rows: &ProcessRows, data: &ProcessStorage, partial: bool) -> String {
    let measured = rows
        .entries
        .iter()
        .filter(|row| row.storage_io.is_some())
        .count();
    let interval = data.interval_seconds.map_or_else(
        || "Interval unavailable".into(),
        |elapsed| format!("{elapsed:.2} s interval"),
    );
    let mut status = format!(
        "{measured} of {} processes measured · {} readable · {interval}",
        rows.entries.len(),
        data.readable_processes,
    );
    if partial {
        status.push_str(" · Partial sample");
    }
    if data.baseline_partial == Some(true) {
        status.push_str(" · Partial baseline");
    }
    status
}

pub(super) fn section(processes: &Processes) -> Option<Section> {
    let (rows, data, partial) = sample(processes)?;
    let mut measured: Vec<_> = rows
        .entries
        .iter()
        .filter_map(|process| Some((process, process.storage_io?)))
        .collect();
    measured.sort_unstable_by_key(|(process, rate)| {
        let total =
            u128::from(rate.read_bytes_per_second) + u128::from(rate.write_bytes_per_second);
        (Reverse(total), process.pid)
    });
    Some(Section::new(
        TITLE,
        coverage(rows, data, partial),
        measured.into_iter().map(|(process, rate)| {
            (
                format!("{} (PID {})", display(&process.name), process.pid),
                format!(
                    "Read {}/s · Write {}/s",
                    bytes(rate.read_bytes_per_second),
                    bytes(rate.write_bytes_per_second)
                ),
            )
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn reads_ranked_storage_and_validates_coverage_without_changing_legacy_snapshots() {
        let snapshot = json!({
            "state": "complete",
            "storage_io": { "readable_processes": 2, "interval_seconds": 5.0, "baseline_partial": false },
            "entries": [
                { "pid": 2, "name": "idle", "resident_bytes": 0, "storage_io":
                    { "read_bytes_per_second": 0, "write_bytes_per_second": 0 } },
                { "pid": 3, "name": "hidden", "resident_bytes": 0, "storage_io": null },
                { "pid": 4, "name": "busy", "resident_bytes": 0, "storage_io":
                    { "read_bytes_per_second": 512, "write_bytes_per_second": 1024 } }
            ]
        });
        let validate_rows = |data: Value| {
            let processes: Processes = serde_json::from_value(data).unwrap();
            validate(processes.sample().unwrap().0)?;
            Ok::<_, anyhow::Error>(processes)
        };
        let processes = validate_rows(snapshot.clone()).unwrap();
        let saved_section = section(&processes).unwrap();
        assert!(
            saved_section
                .summary
                .contains("2 of 3 processes measured · 2 readable")
        );
        assert_eq!(
            &*saved_section.rows,
            [
                (
                    "busy (PID 4)".into(),
                    "Read 512 B/s · Write 1.0 KiB/s".into()
                ),
                ("idle (PID 2)".into(), "Read 0 B/s · Write 0 B/s".into()),
            ]
        );

        for invalid in [
            json!({"readable_processes": 1, "interval_seconds": 5, "baseline_partial": false}),
            json!({"readable_processes": 4, "interval_seconds": 5, "baseline_partial": false}),
            json!({"readable_processes": 2, "interval_seconds": 31, "baseline_partial": false}),
            json!({"readable_processes": 2, "interval_seconds": null, "baseline_partial": null}),
            Value::Null,
        ] {
            let mut bad = snapshot.clone();
            bad["storage_io"] = invalid;
            assert!(validate_rows(bad).is_err());
        }
        let legacy = validate_rows(json!({ "state": "partial", "entries": [
            {"pid": 2, "name": "worker", "resident_bytes": 0, "cpu_tenths_percent": 10 }
        ] }))
        .unwrap();
        assert!(section(&legacy).is_none());
    }
}
