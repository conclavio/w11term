use super::{
    Comparison, Coverage, Metric, Peak, PeakReport, Reading, SavedHistory, host_readings,
    local_timestamp,
};
use crate::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS, saved::Outcome};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::io::{self, Write};

mod disk;
pub use disk::{DiskBudgets, DiskCheck, DiskPeakBudget, DiskPeakMetric, parse_disk_limit};

pub const DEFAULT_MIN_SAMPLES: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PeakMetric {
    TotalCpu,
    RamUsed,
    #[serde(rename = "io-full-10s")]
    IoFullStall,
}

impl PeakMetric {
    fn measurement(self) -> (Metric, u64) {
        match self {
            Self::TotalCpu => (Metric::TotalCpu, 100),
            Self::RamUsed => (Metric::RamUsed, 100),
            Self::IoFullStall => (Metric::IoFullStall, 1),
        }
    }
}

#[derive(Clone, Copy)]
pub struct PeakBudget {
    pub metric: PeakMetric,
    pub maximum_basis_points: u16,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
enum InconclusiveReason {
    StaleHistory,
    DifferentEndpoint,
    MissingBootId,
    DifferentBoot,
    AmbiguousDevice,
    MissingDevice,
    UnknownDeviceSequence,
    DeviceChanged,
    MissingPeak,
    InsufficientSamples,
}

struct Decision {
    observed: Option<u64>,
    outcome: Outcome,
    reason: Option<InconclusiveReason>,
}

impl Decision {
    fn new(
        readings: &[Option<PeakReport<String>>; 2],
        maximum: u64,
        min_samples: usize,
        disqualified: Option<InconclusiveReason>,
    ) -> Self {
        let [before, after] = readings.each_ref().map(Option::as_ref);
        let (observed, reason) = match (disqualified, before.zip(after)) {
            (Some(reason), _) => (None, Some(reason)),
            (_, None) => (None, Some(InconclusiveReason::MissingPeak)),
            (_, Some((before, after)))
                if before.measured_intervals.min(after.measured_intervals) < min_samples =>
            {
                (None, Some(InconclusiveReason::InsufficientSamples))
            }
            (_, Some((before, after))) => (Some(after.value.saturating_sub(before.value)), None),
        };
        let outcome = match observed {
            None => Outcome::Inconclusive,
            Some(increase) if increase > maximum => Outcome::Exceeded,
            Some(_) => Outcome::Passed,
        };
        Self {
            observed,
            outcome,
            reason,
        }
    }
}

#[derive(Serialize)]
struct Evaluation {
    metric: PeakMetric,
    maximum_increase_basis_points: u16,
    before: Option<PeakReport<String>>,
    after: Option<PeakReport<String>>,
    observed_increase_basis_points: Option<u64>,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<InconclusiveReason>,
}

impl Evaluation {
    fn new(
        budget: PeakBudget,
        before: &SavedHistory,
        after: &SavedHistory,
        min_samples: usize,
    ) -> Self {
        let (metric, scale) = budget.metric.measurement();
        let readings = [before, after].map(|history| {
            history.peak(|sample| {
                host_readings(sample)
                    .find(|(candidate, _)| *candidate == metric)
                    .map(|(_, value)| value * scale)
            })
        });
        let decision = Decision::new(
            &readings,
            u64::from(budget.maximum_basis_points),
            min_samples,
            (before.stale || after.stale).then_some(InconclusiveReason::StaleHistory),
        );
        let [before, after] = readings;
        Self {
            metric: budget.metric,
            maximum_increase_basis_points: budget.maximum_basis_points,
            before,
            after,
            observed_increase_basis_points: decision.observed,
            outcome: decision.outcome,
            reason: decision.reason,
        }
    }
}

#[derive(Serialize)]
pub struct CheckReport<'a> {
    kind: &'static str,
    schema_version: u8,
    pub outcome: Outcome,
    same_endpoint: bool,
    interval_seconds: u64,
    unit: &'static str,
    min_samples: usize,
    before: Coverage<'a>,
    after: Coverage<'a>,
    checks: Vec<Evaluation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disk: Option<disk::Report>,
}

impl CheckReport<'_> {
    pub fn disk_checks(&self) -> &[DiskCheck] {
        self.disk.as_ref().map_or(&[], |report| &report.checks)
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    }
}

impl Comparison {
    pub fn check(&self, budgets: &[PeakBudget], min_samples: usize) -> Result<CheckReport<'_>> {
        self.check_with_disk(budgets, None, min_samples)
    }

    pub fn check_with_disk(
        &self,
        budgets: &[PeakBudget],
        disk: Option<DiskBudgets<'_>>,
        min_samples: usize,
    ) -> Result<CheckReport<'_>> {
        self.check_in_order(budgets, disk, min_samples, false)
    }

    pub fn check_in_order(
        &self,
        budgets: &[PeakBudget],
        disk: Option<DiskBudgets<'_>>,
        min_samples: usize,
        swapped: bool,
    ) -> Result<CheckReport<'_>> {
        ensure!(
            !budgets.is_empty() || disk.is_some(),
            "Specify at least one SSH Health history budget"
        );
        ensure!(
            disk.as_ref().is_none_or(|disk| !disk.budgets.is_empty()),
            "Specify at least one disk timing limit"
        );
        ensure!(
            (1..=HISTORY_SLOTS).contains(&min_samples),
            "--min-samples requires a count from 1 to {HISTORY_SLOTS}"
        );
        ensure!(
            budgets
                .iter()
                .all(|budget| budget.maximum_basis_points <= 10_000),
            "SSH Health history budget limits must be at most 100 percentage points"
        );
        let [before, after] = if swapped {
            [&self.after, &self.before]
        } else {
            [&self.before, &self.after]
        };
        let checks: Vec<_> = budgets
            .iter()
            .map(|&budget| Evaluation::new(budget, before, after, min_samples))
            .collect();
        let disk = disk.map(|budgets| disk::Report::new([before, after], budgets, min_samples));
        let outcome = checks
            .iter()
            .map(|check| check.outcome)
            .chain(disk.iter().flat_map(disk::Report::outcomes))
            .fold(Outcome::Passed, |all, current| match (all, current) {
                (Outcome::Exceeded, _) | (_, Outcome::Exceeded) => Outcome::Exceeded,
                (Outcome::Inconclusive, _) | (_, Outcome::Inconclusive) => Outcome::Inconclusive,
                _ => Outcome::Passed,
            });
        Ok(CheckReport {
            kind: "w11term-ssh-health-history-check",
            schema_version: 1,
            outcome,
            same_endpoint: before.endpoint == after.endpoint,
            interval_seconds: HISTORY_INTERVAL.as_secs(),
            unit: "basis_points",
            min_samples,
            before: before.coverage(),
            after: after.coverage(),
            checks,
            disk,
        })
    }
}

impl SavedHistory {
    fn peak(&self, value: impl Fn(&Reading) -> Option<u64>) -> Option<PeakReport<String>> {
        let mut peak = None;
        for sample in &self.measured {
            if let Some(value) = value(sample) {
                Peak::observe(&mut peak, value, sample.number);
            }
        }
        let peak = peak?;
        let sample = self
            .measured
            .iter()
            .find(|sample| sample.number == peak.number)?;
        Some(peak.report(local_timestamp(sample.sampled_at)))
    }
}
