use super::report::{self, FileReport, Report};
use crate::ssh::health::{
    HISTORY_INTERVAL, HISTORY_SLOTS, saved::read_bounded, validate_record_duration,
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
}

#[derive(Deserialize, Serialize)]
struct FileHistory<T> {
    kind: T,
    schema_version: u32,
    recording_seconds: u64,
    bucket_seconds: u64,
    buckets: Vec<Option<FileReport<T>>>,
}

impl History {
    pub fn recording_seconds(&self) -> u64 {
        self.recording_seconds
    }

    pub fn buckets(&self) -> &[Option<Report>] {
        &self.buckets
    }

    pub fn coverage_label(&self) -> String {
        format!(
            "{} s · {} of {} samples · Every {} s",
            self.recording_seconds,
            self.buckets.iter().flatten().count(),
            self.buckets.len(),
            HISTORY_INTERVAL.as_secs()
        )
    }

    pub fn first_reading(&self) -> &Report {
        self.buckets
            .iter()
            .flatten()
            .next()
            .expect("validated memory history")
    }

    pub(super) fn new(recording_seconds: u64, buckets: Vec<Option<Report>>) -> Result<Self> {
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
        Ok(Self {
            recording_seconds,
            buckets,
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
        Self::new(file.recording_seconds, buckets)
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
        })
    }
}
