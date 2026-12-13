use super::{
    Coverage, Endpoint, HISTORY_INTERVAL, HISTORY_SLOTS, Process, Report, Status, StorageDirection,
};
use crate::ssh::health::{ProcessRecordingEnd, saved::Outcome};
use anyhow::{Result, ensure};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde::Serialize;
use std::io::{self, Write};

#[derive(Serialize)]
pub struct BudgetReport {
    kind: &'static str,
    schema_version: u32,
    pub outcome: Outcome,
    bucket_seconds: u64,
    bucket_count: usize,
    min_samples: usize,
    before: Source,
    after: Source,
    pub checks: Vec<Evaluation>,
}

impl BudgetReport {
    pub fn new(
        reports: [&Report; 2],
        budgets: &[(StorageDirection, u64)],
        min_samples: usize,
    ) -> Result<Self> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one peak increase limit"
        );
        ensure!(
            (1..=HISTORY_SLOTS).contains(&min_samples),
            "Minimum measured buckets must be from 1 to {HISTORY_SLOTS}"
        );
        let checks = budgets
            .iter()
            .map(|&(direction, limit)| Evaluation::new(direction, limit, reports, min_samples))
            .collect::<Result<Vec<_>>>()?;
        let outcome = checks.iter().fold(Outcome::Passed, |total, check| {
            match (total, check.outcome) {
                (Outcome::Exceeded, _) | (_, Outcome::Exceeded) => Outcome::Exceeded,
                (Outcome::Inconclusive, _) | (_, Outcome::Inconclusive) => Outcome::Inconclusive,
                _ => Outcome::Passed,
            }
        });
        Ok(Self {
            kind: "w11term-ssh-process-storage-history-check",
            schema_version: 1,
            outcome,
            bucket_seconds: HISTORY_INTERVAL.as_secs(),
            bucket_count: HISTORY_SLOTS,
            min_samples,
            before: Source::new(reports[0])?,
            after: Source::new(reports[1])?,
            checks,
        })
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    }
}

#[derive(Serialize)]
struct Source {
    endpoint: Endpoint,
    process: Process,
    saved_at: String,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    recording_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    termination: Option<ProcessRecordingEnd>,
}

impl Source {
    fn new(report: &Report) -> Result<Self> {
        Ok(Self {
            endpoint: report.endpoint.clone(),
            process: report.process.clone(),
            saved_at: local_stamp(report.saved_at()?),
            status: report.status,
            recording_seconds: report.recording_seconds,
            termination: report.termination,
        })
    }
}

#[derive(Serialize)]
pub struct Evaluation {
    pub direction: StorageDirection,
    pub maximum_peak_increase_bytes_per_second: u64,
    pub before: Reading,
    pub after: Reading,
    pub observed_peak_increase_bytes_per_second: Option<u64>,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

impl Evaluation {
    fn new(
        direction: StorageDirection,
        limit: u64,
        reports: [&Report; 2],
        min_samples: usize,
    ) -> Result<Self> {
        let [before, after] = reports.map(|report| Reading::new(report.coverage(direction)));
        let (before, after) = (before?, after?);
        let observed = before
            .peak
            .as_ref()
            .zip(after.peak.as_ref())
            .map(|(before, after)| {
                after
                    .bytes_per_second
                    .saturating_sub(before.bytes_per_second)
            });
        let enough_samples = before.measured_buckets.min(after.measured_buckets) >= min_samples;
        let outcome = match observed {
            Some(increase) if enough_samples && increase > limit => Outcome::Exceeded,
            Some(_) if enough_samples => Outcome::Passed,
            _ => Outcome::Inconclusive,
        };
        Ok(Self {
            direction,
            maximum_peak_increase_bytes_per_second: limit,
            before,
            after,
            observed_peak_increase_bytes_per_second: observed,
            outcome,
            reason: (outcome == Outcome::Inconclusive).then_some("insufficient-samples"),
        })
    }
}

#[derive(Serialize)]
pub struct Reading {
    pub measured_buckets: usize,
    peak: Option<PeakReading>,
}

impl Reading {
    fn new(coverage: Coverage<'_>) -> Result<Self> {
        let peak = coverage
            .peak
            .map(|peak| {
                Ok::<_, anyhow::Error>(PeakReading {
                    bytes_per_second: peak.bytes_per_second,
                    sampled_at: local_stamp(peak.sample.sample_time()?),
                    seconds_before_latest_interval: peak.seconds_before_latest_interval,
                    interval_seconds: peak.sample.interval_seconds,
                })
            })
            .transpose()?;
        Ok(Self {
            measured_buckets: coverage.measured_buckets,
            peak,
        })
    }
}

#[derive(Serialize)]
struct PeakReading {
    bytes_per_second: u64,
    sampled_at: String,
    seconds_before_latest_interval: u64,
    interval_seconds: f64,
}

fn local_stamp(time: DateTime<FixedOffset>) -> String {
    time.with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::Millis, false)
}
