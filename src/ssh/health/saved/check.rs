use super::{Archive, MeasuredValue, Snapshot, StorageDirection, process_faults, process_storage};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};

#[derive(Clone, PartialEq, Eq)]
pub enum Metric {
    CpuIncrease,
    AvailableMemoryDrop,
    IoFull10sIncrease,
    ProcessStorageIncrease {
        name: String,
        direction: StorageDirection,
    },
    ProcessMajorFaultIncrease {
        name: String,
    },
}

impl Metric {
    fn reading(&self, sample: &Snapshot) -> Option<MeasuredValue> {
        let value = match self {
            Self::CpuIncrease => sample
                .cpu
                .total_percent
                .filter(|percent| *percent <= 100)
                .map(|percent| u64::from(percent) * 100),
            Self::AvailableMemoryDrop => (sample.memory.available_bytes
                <= sample.memory.total_bytes)
                .then_some(sample.memory.available_bytes),
            Self::IoFull10sIncrease => {
                let index = sample
                    .pressure
                    .windows_seconds
                    .iter()
                    .position(|&window| window == 10)?;
                let value = sample.pressure.io_full_percent?[index];
                (0.0..=100.0)
                    .contains(&value)
                    .then_some((value * 100.0).round() as u64)
            }
            Self::ProcessStorageIncrease { name, direction } => {
                return process_storage::rate_evidence(&sample.processes, name, *direction);
            }
            Self::ProcessMajorFaultIncrease { name } => {
                return process_faults::rate_evidence(&sample.processes, name);
            }
        }?;
        Some(MeasuredValue {
            value,
            lower_bound: false,
        })
    }

    fn label(&self) -> &'static str {
        match self {
            Self::CpuIncrease => "cpu-increase",
            Self::AvailableMemoryDrop => "available-memory-drop",
            Self::IoFull10sIncrease => "io-full-10s-increase",
            Self::ProcessStorageIncrease {
                direction: StorageDirection::Read,
                ..
            } => "process-read-increase",
            Self::ProcessStorageIncrease {
                direction: StorageDirection::Write,
                ..
            } => "process-write-increase",
            Self::ProcessMajorFaultIncrease { .. } => "process-major-fault-increase",
        }
    }

    fn unit(&self) -> &'static str {
        match self {
            Self::AvailableMemoryDrop => "bytes",
            Self::CpuIncrease | Self::IoFull10sIncrease => "hundredths-of-a-percentage-point",
            Self::ProcessStorageIncrease { .. } => "bytes-per-second",
            Self::ProcessMajorFaultIncrease { .. } => "millifaults-per-second",
        }
    }
}

#[derive(Clone)]
pub struct Budget {
    pub metric: Metric,
    /// Bytes, bytes per second, millifaults per second, or hundredths of a percentage point.
    pub maximum: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Passed,
    Exceeded,
    Inconclusive,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Passed => "Passed",
            Self::Exceeded => "Exceeded",
            Self::Inconclusive => "Inconclusive",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum InconclusiveReason {
    StaleSnapshot,
    MissingReading,
}

#[derive(Serialize)]
struct Reading {
    name: String,
    endpoint: String,
    sampled_at: String,
    stale: bool,
}

impl Reading {
    fn new(name: String, sample: &Snapshot) -> Result<Self> {
        let header = sample.header()?;
        Ok(Self {
            name,
            endpoint: header.endpoint,
            sampled_at: header.sampled_at,
            stale: header.stale,
        })
    }
}

#[derive(Serialize)]
struct Evaluation {
    metric: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    process: Option<String>,
    unit: &'static str,
    maximum: u64,
    before: Option<u64>,
    after: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    before_lower_bound: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    after_lower_bound: bool,
    observed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    minimum_observed: Option<u64>,
    outcome: Outcome,
}

impl Evaluation {
    fn new(budget: &Budget, before: &Snapshot, after: &Snapshot) -> Self {
        let metric = &budget.metric;
        let before = metric.reading(before);
        let after = metric.reading(after);
        let increase = |(before, after): (MeasuredValue, MeasuredValue)| {
            if matches!(metric, Metric::AvailableMemoryDrop) {
                before.value.saturating_sub(after.value)
            } else {
                after.value.saturating_sub(before.value)
            }
        };
        let before_exact = before.filter(|value| !value.lower_bound);
        let observed = before_exact
            .zip(after.filter(|value| !value.lower_bound))
            .map(increase);
        let minimum_observed = before_exact
            .zip(after.filter(|value| value.lower_bound))
            .map(increase);
        let outcome = if observed
            .or(minimum_observed)
            .is_some_and(|value| value > budget.maximum)
        {
            Outcome::Exceeded
        } else if observed.is_some() {
            Outcome::Passed
        } else {
            Outcome::Inconclusive
        };
        Self {
            metric: metric.label(),
            process: match metric {
                Metric::ProcessStorageIncrease { name, .. }
                | Metric::ProcessMajorFaultIncrease { name } => Some(name.clone()),
                _ => None,
            },
            unit: metric.unit(),
            maximum: budget.maximum,
            before: before.map(|value| value.value),
            after: after.map(|value| value.value),
            before_lower_bound: before.is_some_and(|value| value.lower_bound),
            after_lower_bound: after.is_some_and(|value| value.lower_bound),
            observed,
            minimum_observed,
            outcome,
        }
    }
}

#[derive(Serialize)]
pub struct Report {
    kind: &'static str,
    schema_version: u8,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<InconclusiveReason>,
    same_endpoint: bool,
    before: Reading,
    after: Reading,
    checks: Vec<Evaluation>,
}

impl Report {
    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    }
}

impl Archive {
    pub fn check(&self, budgets: &[Budget]) -> Result<Report> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one SSH Health budget"
        );
        let [before, after] = self.snapshots()?;
        let checks: Vec<_> = budgets
            .iter()
            .map(|budget| Evaluation::new(budget, &before, &after))
            .collect();
        let (outcome, reason) = if before.stale || after.stale {
            (
                Outcome::Inconclusive,
                Some(InconclusiveReason::StaleSnapshot),
            )
        } else if checks
            .iter()
            .any(|check| check.outcome == Outcome::Exceeded)
        {
            (Outcome::Exceeded, None)
        } else if checks
            .iter()
            .any(|check| check.outcome == Outcome::Inconclusive)
        {
            (
                Outcome::Inconclusive,
                Some(InconclusiveReason::MissingReading),
            )
        } else {
            (Outcome::Passed, None)
        };
        let [before_name, after_name] = self.names();
        Ok(Report {
            kind: "w11term-ssh-health-check",
            schema_version: 1,
            outcome,
            reason,
            same_endpoint: before.endpoint == after.endpoint,
            before: Reading::new(before_name, &before)?,
            after: Reading::new(after_name, &after)?,
            checks,
        })
    }
}
