use super::report::{self, FileReport, Report};
use crate::ssh::health::{
    HISTORY_INTERVAL, HISTORY_SLOTS, ProcessRecordingEnd, saved::read_bounded,
    validate_record_duration,
};
use anyhow::{Context, Result, ensure};
use chrono::SecondsFormat;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    io::{self, Write},
    path::Path,
};

pub mod comparison;
pub mod summary;

pub(crate) const KIND: &str = "w11term-ssh-process-memory-history";
pub(crate) const MAX_BYTES: u64 = HISTORY_SLOTS as u64 * (report::MAX_BYTES + 1024);
const TOO_LARGE: &str = "SSH process memory history exceeds its file size limit";
const VERSION: u32 = 1;

#[derive(Clone)]
pub struct History {
    recording_seconds: u64,
    buckets: Vec<Option<Report>>,
    termination: Option<ProcessRecordingEnd>,
}

#[derive(Deserialize, Serialize)]
struct FileHistory<T> {
    kind: T,
    schema_version: u32,
    recording_seconds: u64,
    bucket_seconds: u64,
    buckets: Vec<Option<FileReport<T>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    termination: Option<ProcessRecordingEnd>,
}

impl History {
    pub fn recording_seconds(&self) -> u64 {
        self.recording_seconds
    }

    pub fn buckets(&self) -> &[Option<Report>] {
        &self.buckets
    }

    pub fn termination(&self) -> Option<ProcessRecordingEnd> {
        self.termination
    }

    pub fn coverage_label(&self) -> String {
        let mut label = format!(
            "{} s · {} of {} samples · Every {} s",
            self.recording_seconds,
            self.buckets.iter().flatten().count(),
            self.buckets.len(),
            HISTORY_INTERVAL.as_secs()
        );
        if let Some(end) = self.termination {
            label.push_str(" · ");
            label.push_str(&end.label());
        }
        label
    }

    pub fn first_reading(&self) -> &Report {
        self.buckets
            .iter()
            .flatten()
            .next()
            .expect("validated memory history")
    }

    pub(super) fn new(
        recording_seconds: u64,
        buckets: Vec<Option<Report>>,
        termination: Option<ProcessRecordingEnd>,
    ) -> Result<Self> {
        validate_record_duration(recording_seconds)?;
        let slots = recording_seconds / HISTORY_INTERVAL.as_secs() + 1;
        ensure!(
            buckets.len() as u64 == slots,
            "Invalid process memory history bucket count"
        );
        let mut reports = buckets.iter().flatten();
        let first = reports
            .next()
            .context("No process memory readings were recorded")?;
        ensure!(
            !first.stale
                && reports.all(|report| !report.stale
                    && report.endpoint() == first.endpoint()
                    && report.identity() == first.identity()),
            "Process memory history contains stale readings or mixed process identities"
        );
        if let Some(end) = termination {
            end.validate(&buckets)?;
        }
        Ok(Self {
            recording_seconds,
            buckets,
            termination,
        })
    }

    pub fn open(path: &Path) -> Result<Self> {
        let data = read_bounded(path, MAX_BYTES, TOO_LARGE)?;
        let file: FileHistory<String> =
            serde_json::from_slice(&data).context("Reading the SSH process memory history")?;
        Self::from_file_history(file)
    }

    fn from_file_history(file: FileHistory<String>) -> Result<Self> {
        ensure!(
            file.kind == KIND
                && file.schema_version == VERSION
                && file.bucket_seconds == HISTORY_INTERVAL.as_secs(),
            "Unsupported SSH process memory history format"
        );
        validate_record_duration(file.recording_seconds)?;
        ensure!(
            file.buckets.len() as u64 == file.recording_seconds / HISTORY_INTERVAL.as_secs() + 1,
            "Invalid process memory history bucket count"
        );
        let buckets = file
            .buckets
            .into_iter()
            .enumerate()
            .map(|(index, report)| {
                report
                    .map(Report::from_file_report)
                    .transpose()
                    .with_context(|| format!("Reading process memory history bucket {}", index + 1))
            })
            .collect::<Result<Vec<_>>>()?;
        Self::new(file.recording_seconds, buckets, file.termination)
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        let file = self.file_history().map_err(io::Error::other)?;
        let bytes = serde_json::to_vec_pretty(&file)?;
        if bytes.len() as u64 >= MAX_BYTES {
            return Err(io::Error::other(TOO_LARGE));
        }
        output.write_all(&bytes)?;
        writeln!(output)?;
        output.flush()
    }

    fn file_history(&self) -> Result<FileHistory<Cow<'_, str>>> {
        let buckets = self
            .buckets
            .iter()
            .map(|bucket| {
                bucket
                    .as_ref()
                    .map(|report| {
                        report.file_report(Cow::Owned(
                            report
                                .sampled_at
                                .to_rfc3339_opts(SecondsFormat::AutoSi, false),
                        ))
                    })
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(FileHistory {
            kind: Cow::Borrowed(KIND),
            schema_version: VERSION,
            recording_seconds: self.recording_seconds,
            bucket_seconds: HISTORY_INTERVAL.as_secs(),
            buckets,
            termination: self.termination,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::ProcessRecordingEndReason;
    use chrono::DateTime;
    use std::{num::NonZeroU32, sync::Arc};

    #[test]
    fn analysis_tracks_measured_zero_gaps_and_process_group_changes_without_names() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let report = |path: &str, rss: u64| {
            let encoded = STANDARD.encode(path);
            let probe = format!(
                "w11term-health-process-memory-v1\nVmRSS\t{rss}\nVmSwap\t0\n\
                cgroup.path\t{encoded}\ncgroup.memory.current\t1000\ncgroup.memory.swap.current\t0\nend\n"
            );
            Report::new(
                ("secret-host", "operator", 22),
                (NonZeroU32::new(17773).unwrap(), 91827),
                DateTime::parse_from_rfc3339("2025-04-05T11:59:58-07:00").unwrap(),
                false,
                Arc::new(super::super::parse(probe.as_bytes()).unwrap()),
            )
        };
        let first = report("/private.slice", 4);
        let other = report("/another.slice", 5);
        let history = History::new(
            15,
            vec![Some(first.clone()), None, Some(other), Some(first)],
            None,
        )
        .unwrap();
        let preview = history.analysis(2).unwrap();
        for expected in [
            "Selected sample at +10 s",
            "[sample:1] +0 s | 4096 | ? | 0 | G1 | 1000 | 0",
            "+5 s | Missing sample",
            "[sample:3] +10 s | 5120 | ? | 0 | G2 | 1000 | 0",
            "[sample:4] +15 s | 4096 | ? | 0 | G1 | 1000 | 0",
            "Resident (RSS) = 5120",
        ] {
            assert!(
                preview.contains(expected),
                "{expected} missing from {preview}"
            );
        }
        for hidden in [
            "secret-host",
            "operator",
            "17773",
            "91827",
            "2025-04-05",
            "private.slice",
            "another.slice",
            "Resident (RSS) = 4096",
        ] {
            assert!(!preview.contains(hidden));
        }
        assert!(!preview.contains("[sample:2]"));
        assert!(history.analysis(1).is_none());
        assert!(history.analysis(4).is_none());
        assert!(preview.len() < crate::openrouter::MAX_INPUT);
    }

    #[test]
    fn two_measured_slots_form_a_reopenable_comparison_in_the_chosen_order() -> Result<()> {
        use super::super::comparison::Comparison;
        let report = |rss| {
            let data = format!("w11term-health-process-memory-v1\nVmRSS\t{rss}\nend\n");
            Report::new(
                ("host", "user", 22),
                (NonZeroU32::new(42).unwrap(), 7),
                DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap(),
                false,
                Arc::new(super::super::parse(data.as_bytes()).unwrap()),
            )
        };
        let history = History::new(10, vec![Some(report(0)), None, Some(report(5))], None)?;
        for pair in [[0, 0], [0, 1], [1, 2], [3, 0], [0, usize::MAX]] {
            assert!(Comparison::from_recording(&history, pair).is_none());
        }
        let mut pair = Comparison::from_recording(&history, [2, 0]).unwrap();
        assert_eq!(pair.names(), ["Sample 3 · +10 s", "Sample 1 · +0 s"]);
        assert!(pair.analysis(true).contains("0 B (-5120 B)"));
        assert!(!pair.different_process());
        pair.swap();
        let file = tempfile::NamedTempFile::new()?;
        pair.archive().write(file.reopen()?)?;
        let reopened = Comparison::open_archive(file.path())?;
        assert_eq!(reopened.names(), ["Sample 1 · +0 s", "Sample 3 · +10 s"]);
        assert_eq!(reopened.analysis(false), pair.analysis(false));
        assert!(reopened.analysis(true).contains("5120 B (+5120 B)"));
        Ok(())
    }

    #[test]
    fn early_termination_preserves_memory_readings_and_scheduled_gaps() {
        let reading = Report::new(
            ("host", "user", 22),
            (NonZeroU32::new(42).unwrap(), 7),
            DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap(),
            false,
            Arc::new(
                super::super::parse(b"w11term-health-process-memory-v1\nVmRSS\t4096\nend\n")
                    .unwrap(),
            ),
        );
        let end = ProcessRecordingEnd {
            sample_index: 1,
            reason: ProcessRecordingEndReason::NoLongerVisible,
        };
        let history = History::new(10, vec![Some(reading.clone()), None, None], Some(end)).unwrap();
        let mut output = Vec::new();
        history.write(&mut output).unwrap();
        let file = serde_json::from_slice(&output).unwrap();
        let opened = History::from_file_history(file).unwrap();
        assert_eq!(opened.termination(), Some(end));
        assert!(opened.coverage_label().contains(&end.label()));
        let preview = opened.analysis(0).unwrap();
        assert!(preview.contains(&end.label()));
        assert!(!preview.contains("Missing sample"));
        assert_eq!(
            opened
                .buckets()
                .iter()
                .filter(|sample| sample.is_some())
                .count(),
            1
        );
        assert!(
            History::new(
                10,
                vec![Some(reading.clone()), None, Some(reading)],
                Some(end)
            )
            .is_err()
        );
    }
}
