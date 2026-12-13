use super::super::{
    History,
    summary::{Endpoint, Point, Process, Series, Summary},
};
use super::Comparison;
use crate::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS, ProcessRecordingEnd, saved::Outcome};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::io::{self, Write};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Metric {
    Rss,
    Pss,
    PrivateSwap,
}

impl Metric {
    fn series<'a>(self, summary: &'a Summary<'_>) -> &'a Series {
        match self {
            Self::Rss => &summary.resident,
            Self::Pss => &summary.proportional,
            Self::PrivateSwap => &summary.private_swap,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Statistic {
    Peak,
    Last,
}

pub struct Budget {
    pub metric: Metric,
    pub statistic: Statistic,
    pub maximum_increase_bytes: u64,
}

#[derive(Serialize)]
pub struct Report<'a> {
    kind: &'static str,
    schema_version: u8,
    pub outcome: Outcome,
    bucket_seconds: u64,
    min_peak_samples: Option<usize>,
    same_recorded_identity: bool,
    before: Source<'a>,
    after: Source<'a>,
    checks: Vec<Check>,
}

#[derive(Serialize)]
struct Source<'a> {
    name: &'a str,
    endpoint: Endpoint<'a>,
    process: Process,
    recording_seconds: u64,
    scheduled_buckets: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    termination: Option<ProcessRecordingEnd>,
}

#[derive(Serialize)]
pub struct Check {
    pub metric: Metric,
    pub statistic: Statistic,
    pub maximum_increase_bytes: u64,
    pub before: Reading,
    pub after: Reading,
    pub observed_increase_bytes: Option<u64>,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<Reason>,
}

#[derive(Serialize)]
pub struct Reading {
    pub measured_buckets: usize,
    pub required_buckets: usize,
    sample: Option<Point>,
}

impl Reading {
    pub fn has_sample(&self) -> bool {
        self.sample.is_some()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum Reason {
    InsufficientPeakSamples,
    MissingFinalSample,
}

impl Comparison {
    pub fn check(&self, budgets: &[Budget], min_peak_samples: Option<usize>) -> Result<Report<'_>> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one process memory history increase limit"
        );
        ensure!(
            min_peak_samples.is_none_or(|count| (1..=HISTORY_SLOTS).contains(&count)),
            "Minimum peak samples must be from 1 to {HISTORY_SLOTS}"
        );
        let histories = self.histories();
        let summaries = histories.map(History::summary);
        let names = self.names();
        let [before, after] = std::array::from_fn(|side| Source {
            name: names[side],
            endpoint: summaries[side].endpoint,
            process: summaries[side].process,
            recording_seconds: histories[side].recording_seconds(),
            scheduled_buckets: histories[side].buckets().len(),
            termination: histories[side].termination(),
        });
        let checks: Vec<_> = budgets
            .iter()
            .map(|budget| {
                Check::new(
                    budget,
                    [&before, &after],
                    summaries.each_ref(),
                    min_peak_samples,
                )
            })
            .collect();
        let outcome = checks.iter().fold(Outcome::Passed, |result, check| {
            match (result, check.outcome) {
                (Outcome::Exceeded, _) | (_, Outcome::Exceeded) => Outcome::Exceeded,
                (Outcome::Inconclusive, _) | (_, Outcome::Inconclusive) => Outcome::Inconclusive,
                _ => Outcome::Passed,
            }
        });
        Ok(Report {
            kind: "w11term-ssh-process-memory-history-check",
            schema_version: 1,
            outcome,
            bucket_seconds: HISTORY_INTERVAL.as_secs(),
            min_peak_samples,
            same_recorded_identity: self.same_recorded_identity,
            before,
            after,
            checks,
        })
    }
}

impl Check {
    fn new(
        budget: &Budget,
        sources: [&Source<'_>; 2],
        summaries: [&Summary<'_>; 2],
        min_peak_samples: Option<usize>,
    ) -> Self {
        let [before, after] = std::array::from_fn(|side| {
            let series = budget.metric.series(summaries[side]);
            let source = sources[side];
            let (required_buckets, sample) = match budget.statistic {
                Statistic::Peak => (
                    min_peak_samples.unwrap_or(source.scheduled_buckets),
                    series.peak,
                ),
                Statistic::Last => (
                    1,
                    series
                        .last
                        .filter(|point| point.seconds == source.recording_seconds),
                ),
            };
            Reading {
                required_buckets,
                measured_buckets: series.measured_buckets,
                sample,
            }
        });
        let observed_increase_bytes = before
            .sample
            .zip(after.sample)
            .map(|(before, after)| after.bytes.saturating_sub(before.bytes));
        let covered = [&before, &after].into_iter().all(|reading| {
            reading.sample.is_some() && reading.measured_buckets >= reading.required_buckets
        });
        let (outcome, reason) = match observed_increase_bytes {
            Some(increase) if covered && increase > budget.maximum_increase_bytes => {
                (Outcome::Exceeded, None)
            }
            Some(_) if covered => (Outcome::Passed, None),
            _ => (
                Outcome::Inconclusive,
                Some(match budget.statistic {
                    Statistic::Peak => Reason::InsufficientPeakSamples,
                    Statistic::Last => Reason::MissingFinalSample,
                }),
            ),
        };
        Self {
            metric: budget.metric,
            statistic: budget.statistic,
            maximum_increase_bytes: budget.maximum_increase_bytes,
            before,
            after,
            observed_increase_bytes,
            outcome,
            reason,
        }
    }
}

impl Report<'_> {
    pub fn checks(&self) -> &[Check] {
        &self.checks
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self)?;
        writeln!(output)?;
        output.flush()
    }
}
