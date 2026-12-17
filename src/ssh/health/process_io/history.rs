use super::{StorageDirection, StorageInterval};
use crate::ssh::health::{
    HISTORY_INTERVAL, HISTORY_SLOTS, ProcessRecordingEnd, saved::read_bounded,
    validate_record_duration,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufWriter, Write},
    num::NonZeroU32,
    path::Path,
};

pub mod analysis;
mod archive;
pub mod budget;
pub use archive::{ARCHIVE_KIND, ARCHIVE_MAX_BYTES, Archive, ArchiveEntry};

pub const KIND: &str = "w11term-ssh-process-storage-history";
pub const MAX_BYTES: u64 = 48 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Observation {
    sampled_at: String,
    pub interval_seconds: f64,
    pub read_bytes_per_second: Option<u64>,
    pub write_bytes_per_second: Option<u64>,
}

impl Observation {
    pub fn new(sampled_at: DateTime<FixedOffset>, rates: StorageInterval) -> Self {
        Self {
            sampled_at: stamp(sampled_at),
            interval_seconds: rates.elapsed.as_secs_f64(),
            read_bytes_per_second: rates.read,
            write_bytes_per_second: rates.write,
        }
    }

    pub fn sample_time(&self) -> Result<DateTime<FixedOffset>> {
        DateTime::parse_from_rfc3339(&self.sampled_at).context("Invalid storage sample time")
    }

    pub fn rate(&self, direction: StorageDirection) -> Option<u64> {
        match direction {
            StorageDirection::Read => self.read_bytes_per_second,
            StorageDirection::Write => self.write_bytes_per_second,
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Paused,
    Stopped,
}

pub struct Coverage<'a> {
    pub measured_buckets: usize,
    pub peak: Option<Peak<'a>>,
}

pub struct Peak<'a> {
    pub bytes_per_second: u64,
    pub seconds_before_latest_interval: u64,
    pub sample: &'a Observation,
}

#[derive(Clone, Deserialize, Serialize)]
struct Endpoint {
    host: String,
    user: String,
    port: u16,
}

#[derive(Clone, Deserialize, Serialize)]
struct Process {
    pid: NonZeroU32,
    start_time_ticks: u64,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Report {
    kind: String,
    schema_version: u32,
    endpoint: Endpoint,
    process: Process,
    saved_at: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination: Option<ProcessRecordingEnd>,
    bucket_seconds: u64,
    pub buckets: [Option<Observation>; HISTORY_SLOTS],
}

impl Report {
    pub fn new(
        (host, user, port): (&str, &str, u16),
        (pid, start_time_ticks): (NonZeroU32, u64),
        saved_at: DateTime<FixedOffset>,
        status: Status,
        buckets: [Option<Observation>; HISTORY_SLOTS],
    ) -> Self {
        Self {
            kind: KIND.into(),
            schema_version: 1,
            endpoint: Endpoint {
                host: host.into(),
                user: user.into(),
                port,
            },
            process: Process {
                pid,
                start_time_ticks,
            },
            saved_at: stamp(saved_at),
            status,
            recording_seconds: None,
            termination: None,
            bucket_seconds: HISTORY_INTERVAL.as_secs(),
            buckets,
        }
    }

    pub fn endpoint(&self) -> (&str, &str, u16) {
        (&self.endpoint.host, &self.endpoint.user, self.endpoint.port)
    }

    pub fn identity(&self) -> (NonZeroU32, u64) {
        (self.process.pid, self.process.start_time_ticks)
    }

    pub fn saved_at(&self) -> Result<DateTime<FixedOffset>> {
        DateTime::parse_from_rfc3339(&self.saved_at).context("Invalid storage history save time")
    }

    pub fn coverage(&self, direction: StorageDirection) -> Coverage<'_> {
        let mut measured_buckets = 0;
        // An equal peak in a later bucket takes precedence.
        let peak = self
            .buckets
            .iter()
            .enumerate()
            .filter_map(|(index, bucket)| {
                let sample = bucket.as_ref()?;
                let bytes_per_second = sample.rate(direction)?;
                measured_buckets += 1;
                Some(Peak {
                    bytes_per_second,
                    seconds_before_latest_interval: (HISTORY_SLOTS - 1 - index) as u64
                        * self.bucket_seconds,
                    sample,
                })
            })
            .max_by_key(|peak| peak.bytes_per_second);
        Coverage {
            measured_buckets,
            peak,
        }
    }

    pub fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, self).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_bounded(
            path,
            MAX_BYTES,
            "SSH process storage history exceeds 48 KiB",
        )?;
        Self::parse(&bytes)
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        let report: Self =
            serde_json::from_slice(bytes).context("Invalid SSH process storage history")?;
        report.validate()?;
        Ok(report)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.kind == KIND && self.schema_version == 1,
            "Unsupported SSH process storage history format"
        );
        ensure!(
            self.bucket_seconds == HISTORY_INTERVAL.as_secs()
                && !self.endpoint.host.is_empty()
                && !self.endpoint.user.is_empty()
                && self.endpoint.port != 0,
            "Invalid SSH process storage history metadata"
        );
        self.saved_at()?;
        if let Some(seconds) = self.recording_seconds {
            validate_record_duration(seconds)?;
            ensure!(
                matches!(self.status, Status::Stopped),
                "Invalid process storage recording status"
            );
            if let Some(end) = self.termination {
                let elapsed = u64::from(end.sample_index);
                ensure!(
                    elapsed <= seconds / HISTORY_INTERVAL.as_secs(),
                    "Process storage termination is outside the recording window"
                );
                let window = HISTORY_SLOTS - (elapsed as usize + 1);
                ensure!(
                    self.buckets[..=window].iter().all(Option::is_none),
                    "Process storage samples precede the first measured interval"
                );
                end.validate(&self.buckets[window..])?;
            }
        } else {
            ensure!(
                self.termination.is_none(),
                "Termination requires a timed process storage recording"
            );
        }
        for sample in self.buckets.iter().flatten() {
            sample.sample_time()?;
            ensure!(
                sample.interval_seconds > 0.0 && sample.interval_seconds <= 30.0,
                "Invalid storage rate interval"
            );
        }
        Ok(())
    }
}

fn stamp(time: DateTime<FixedOffset>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::ProcessRecordingEndReason;
    use std::time::Duration;

    #[test]
    fn early_termination_preserves_the_previous_comparable_storage_interval() {
        let when = DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap();
        let mut buckets = std::array::from_fn(|_| None);
        buckets[HISTORY_SLOTS - 2] = Some(Observation::new(
            when,
            StorageInterval {
                elapsed: Duration::from_secs(5),
                read: Some(0),
                write: None,
            },
        ));
        let mut report = Report::new(
            ("host", "user", 22),
            (NonZeroU32::new(42).unwrap(), 7),
            when,
            Status::Stopped,
            buckets,
        );
        report.recording_seconds = Some(15);
        let end = ProcessRecordingEnd {
            sample_index: 2,
            reason: ProcessRecordingEndReason::PidReused,
        };
        report.termination = Some(end);
        let mut output = Vec::new();
        report.write(&mut output).unwrap();
        let opened = Report::parse(&output).unwrap();
        assert_eq!(opened.termination, Some(end));
        assert_eq!(
            opened.buckets[HISTORY_SLOTS - 2]
                .as_ref()
                .unwrap()
                .read_bytes_per_second,
            Some(0)
        );
        assert!(opened.buckets[HISTORY_SLOTS - 1].is_none());

        report.termination.as_mut().unwrap().sample_index = 1;
        assert!(report.validate().is_err());
        report.termination.as_mut().unwrap().sample_index = 4;
        assert!(report.validate().is_err());
        report.termination = Some(end);
        report.recording_seconds = None;
        assert!(report.validate().is_err());
    }

    #[test]
    fn round_trip_keeps_identity_gaps_zeroes_and_offsets() {
        let first = DateTime::parse_from_rfc3339("2026-11-01T01:59:58-07:00").unwrap();
        let last = DateTime::parse_from_rfc3339("2026-11-01T01:00:08-08:00").unwrap();
        let mut buckets = std::array::from_fn(|_| None);
        buckets[HISTORY_SLOTS - 3] = Some(Observation::new(
            first,
            StorageInterval {
                elapsed: Duration::from_secs(5),
                read: Some(0),
                write: None,
            },
        ));
        buckets[HISTORY_SLOTS - 1] = Some(Observation::new(
            last,
            StorageInterval {
                elapsed: Duration::from_millis(5020),
                read: Some(4096),
                write: Some(2048),
            },
        ));
        let pid = NonZeroU32::new(42).unwrap();
        let report = Report::new(
            ("::1", "worker", 2222),
            (pid, 7),
            last,
            Status::Paused,
            buckets,
        );
        let file = tempfile::NamedTempFile::new().unwrap();
        report.write(file.reopen().unwrap()).unwrap();
        assert_eq!(
            crate::ssh::health::saved::artifact_kind(file.path()),
            Some(crate::diagnostic_history::Kind::HealthProcessStorageHistory)
        );
        let opened = Report::open(file.path()).unwrap();
        assert_eq!(opened.identity(), (pid, 7));
        assert_eq!(opened.endpoint(), ("::1", "worker", 2222));
        assert_eq!(opened.recording_seconds, None);
        assert_eq!(opened.saved_at().unwrap().offset(), last.offset());
        let old = opened.buckets[HISTORY_SLOTS - 3].as_ref().unwrap();
        assert_eq!(old.read_bytes_per_second, Some(0));
        assert_eq!(old.write_bytes_per_second, None);
        assert_eq!(old.sample_time().unwrap().offset(), first.offset());
        assert!(opened.buckets[HISTORY_SLOTS - 2].is_none());
        let recent = opened.buckets[HISTORY_SLOTS - 1].as_ref().unwrap();
        assert_eq!(recent.interval_seconds, 5.02);
        assert_eq!(recent.sample_time().unwrap().offset(), last.offset());

        let mut invalid: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file.path()).unwrap()).unwrap();
        invalid["recording_seconds"] = serde_json::json!(10);
        assert!(Report::parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
        invalid["status"] = serde_json::json!("stopped");
        assert_eq!(
            Report::parse(&serde_json::to_vec(&invalid).unwrap())
                .unwrap()
                .recording_seconds,
            Some(10)
        );
        invalid["recording_seconds"] = serde_json::json!(6);
        assert!(Report::parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
        invalid["recording_seconds"] = serde_json::json!(10);
        invalid["buckets"][HISTORY_SLOTS - 1]["interval_seconds"] = serde_json::json!(0);
        assert!(Report::parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
        file.as_file().set_len(MAX_BYTES + 1).unwrap();
        assert!(Report::open(file.path()).is_err());
    }
}
