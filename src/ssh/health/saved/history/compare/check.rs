use super::{
    Comparison, Coverage, Metric, Peak, PeakReport, SavedHistory, host_readings, local_timestamp,
};
use crate::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS, saved::Outcome};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::io::{self, Write};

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
    MissingPeak,
    InsufficientSamples,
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
        let readings = [before, after].map(|history| history.host_peak(budget.metric));
        let [before_peak, after_peak] = &readings;
        let stale = before.stale || after.stale;
        let (observed, reason) = match before_peak.as_ref().zip(after_peak.as_ref()) {
            _ if stale => (None, Some(InconclusiveReason::StaleHistory)),
            None => (None, Some(InconclusiveReason::MissingPeak)),
            Some((before, after))
                if before.measured_intervals.min(after.measured_intervals) < min_samples =>
            {
                (None, Some(InconclusiveReason::InsufficientSamples))
            }
            Some((before, after)) => (Some(after.value.saturating_sub(before.value)), None),
        };
        let outcome = match observed {
            None => Outcome::Inconclusive,
            Some(increase) if increase > u64::from(budget.maximum_basis_points) => {
                Outcome::Exceeded
            }
            Some(_) => Outcome::Passed,
        };
        let [before, after] = readings;
        Self {
            metric: budget.metric,
            maximum_increase_basis_points: budget.maximum_basis_points,
            before,
            after,
            observed_increase_basis_points: observed,
            outcome,
            reason,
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
}

impl CheckReport<'_> {
    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    }
}

impl Comparison {
    pub fn check(&self, budgets: &[PeakBudget], min_samples: usize) -> Result<CheckReport<'_>> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one SSH Health history budget"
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
        let checks: Vec<_> = budgets
            .iter()
            .map(|&budget| Evaluation::new(budget, &self.before, &self.after, min_samples))
            .collect();
        let outcome = if checks
            .iter()
            .any(|check| check.outcome == Outcome::Exceeded)
        {
            Outcome::Exceeded
        } else if checks
            .iter()
            .any(|check| check.outcome == Outcome::Inconclusive)
        {
            Outcome::Inconclusive
        } else {
            Outcome::Passed
        };
        Ok(CheckReport {
            kind: "w11term-ssh-health-history-check",
            schema_version: 1,
            outcome,
            same_endpoint: self.before.endpoint == self.after.endpoint,
            interval_seconds: HISTORY_INTERVAL.as_secs(),
            unit: "basis_points",
            min_samples,
            before: self.before.coverage(),
            after: self.after.coverage(),
            checks,
        })
    }
}

impl SavedHistory {
    fn host_peak(&self, budget_metric: PeakMetric) -> Option<PeakReport<String>> {
        let (metric, scale) = budget_metric.measurement();
        let mut peak = None;
        for sample in &self.measured {
            if let Some((_, value)) =
                host_readings(sample).find(|(candidate, _)| *candidate == metric)
            {
                Peak::observe(&mut peak, value * scale, sample.number);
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
