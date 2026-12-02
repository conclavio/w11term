use super::{
    Comparison, Coverage, Metric, Peak, PeakReport, Reading, SavedHistory, Unit, host_readings,
    local_timestamp,
};
use crate::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS, memory_activity, saved::Outcome};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::io::{self, Write};

mod disk;
pub use disk::{DiskBudgets, DiskCheck, DiskPeakBudget, DiskPeakMetric};
pub use parse_thousandths as parse_disk_limit;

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

pub type MemoryPeakBudget = MeasurementBudget<memory_activity::Metric>;
pub type MemoryCheck = MeasurementCheck<memory_activity::Metric>;

#[derive(Clone, Copy)]
pub struct MeasurementBudget<M> {
    pub metric: M,
    pub maximum_increase: u64,
}

#[derive(Default)]
pub struct Budgets<'a> {
    pub host: &'a [PeakBudget],
    pub disk: Option<DiskBudgets<'a>>,
    pub memory_activity: &'a [MemoryPeakBudget],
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

#[derive(Serialize)]
pub struct MeasurementCheck<M> {
    pub metric: M,
    pub unit: Unit,
    pub maximum_increase: u64,
    pub before: Option<PeakReport<String>>,
    pub after: Option<PeakReport<String>>,
    pub observed_increase: Option<u64>,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<InconclusiveReason>,
}

impl<M> MeasurementCheck<M> {
    fn new(
        budget: MeasurementBudget<M>,
        unit: Unit,
        readings: [Option<PeakReport<String>>; 2],
        min_samples: usize,
        disqualified: Option<InconclusiveReason>,
    ) -> Self {
        let decision = Decision::new(
            &readings,
            budget.maximum_increase,
            min_samples,
            disqualified,
        );
        let [before, after] = readings;
        Self {
            metric: budget.metric,
            unit,
            maximum_increase: budget.maximum_increase,
            before,
            after,
            observed_increase: decision.observed,
            outcome: decision.outcome,
            reason: decision.reason,
        }
    }

    pub fn reason(&self) -> Option<&'static str> {
        use InconclusiveReason::*;
        Some(match self.reason? {
            StaleHistory => "One or both captures are stale.",
            DifferentEndpoint => "The captures came from different SSH endpoints.",
            MissingBootId => "One or both captures lack a Linux boot ID.",
            DifferentBoot => "The captures came from different Linux boots.",
            AmbiguousDevice => "A capture contains multiple identities for this device number.",
            MissingDevice => "One or both captures lack this device.",
            UnknownDeviceSequence => {
                "Linux did not report a device sequence in one or both captures."
            }
            DeviceChanged => "The device identity changed between captures.",
            MissingPeak => "One or both captures lack this measurement.",
            InsufficientSamples => "One or both captures have too few measured intervals.",
        })
    }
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    memory_activity_checks: Vec<MemoryCheck>,
}

impl CheckReport<'_> {
    pub fn disk_checks(&self) -> &[DiskCheck] {
        self.disk.as_ref().map_or(&[], |report| &report.checks)
    }

    pub fn memory_activity_checks(&self) -> &[MemoryCheck] {
        &self.memory_activity_checks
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
        self.check_budgets(
            Budgets {
                host: budgets,
                disk,
                ..Budgets::default()
            },
            min_samples,
            swapped,
        )
    }

    pub fn check_budgets(
        &self,
        Budgets {
            host,
            disk,
            memory_activity,
        }: Budgets<'_>,
        min_samples: usize,
        swapped: bool,
    ) -> Result<CheckReport<'_>> {
        ensure!(
            !host.is_empty() || disk.is_some() || !memory_activity.is_empty(),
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
            host.iter()
                .all(|budget| budget.maximum_basis_points <= 10_000),
            "SSH Health history budget limits must be at most 100 percentage points"
        );
        let [before, after] = if swapped {
            [&self.after, &self.before]
        } else {
            [&self.before, &self.after]
        };
        let checks: Vec<_> = host
            .iter()
            .map(|&budget| Evaluation::new(budget, before, after, min_samples))
            .collect();
        let disk = disk.map(|budgets| disk::Report::new([before, after], budgets, min_samples));
        let stale = (before.stale || after.stale).then_some(InconclusiveReason::StaleHistory);
        let memory_activity_checks: Vec<_> = memory_activity
            .iter()
            .map(|&budget| {
                let unit = match budget.metric {
                    memory_activity::Metric::SwapIn | memory_activity::Metric::SwapOut => {
                        Unit::MillipagesPerSecond
                    }
                    memory_activity::Metric::MajorFaults => Unit::MillifaultsPerSecond,
                };
                let readings = [before, after].map(|history| {
                    history.peak(|sample| sample.memory_activity.get(budget.metric))
                });
                MemoryCheck::new(budget, unit, readings, min_samples, stale)
            })
            .collect();
        let outcome = checks
            .iter()
            .map(|check| check.outcome)
            .chain(disk.iter().flat_map(disk::Report::outcomes))
            .chain(memory_activity_checks.iter().map(|check| check.outcome))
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
            memory_activity_checks,
        })
    }
}

pub fn parse_thousandths(value: &str) -> Result<u64> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, fraction) = value
        .split_once('.')
        .map_or((value, None), |(whole, fraction)| (whole, Some(fraction)));
    ensure!(
        digits(whole) && fraction.is_none_or(|part| digits(part) && part.len() <= 3),
        "Use a nonnegative number with up to three decimal places"
    );
    let whole = whole.parse::<u64>().context("Limit is too large")?;
    let fraction = fraction.map_or(Ok(0), |part| {
        part.parse::<u64>()
            .map(|value| value * 10u64.pow((3 - part.len()) as u32))
    })?;
    whole
        .checked_mul(1000)
        .and_then(|value| value.checked_add(fraction))
        .context("Limit is too large")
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
