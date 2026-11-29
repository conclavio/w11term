use super::{Archive, Snapshot};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::io::{self, Write};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Metric {
    CpuIncrease,
    AvailableMemoryDrop,
    #[serde(rename = "io-full-10s-increase")]
    IoFull10sIncrease,
}

impl Metric {
    fn reading(self, sample: &Snapshot) -> Option<u64> {
        match self {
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
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Self::AvailableMemoryDrop => "bytes",
            Self::CpuIncrease | Self::IoFull10sIncrease => "hundredths-of-a-percentage-point",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Budget {
    pub metric: Metric,
    /// Bytes for memory, or hundredths of a percentage point for utilization and pressure.
    pub maximum: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Passed,
    Exceeded,
    Inconclusive,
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
    metric: Metric,
    unit: &'static str,
    maximum: u64,
    before: Option<u64>,
    after: Option<u64>,
    observed: Option<u64>,
    outcome: Outcome,
}

impl Evaluation {
    fn new(budget: Budget, before: &Snapshot, after: &Snapshot) -> Self {
        let metric = budget.metric;
        let before = metric.reading(before);
        let after = metric.reading(after);
        let observed = before.zip(after).map(|(before, after)| {
            if metric == Metric::AvailableMemoryDrop {
                before.saturating_sub(after)
            } else {
                after.saturating_sub(before)
            }
        });
        let outcome = match observed {
            None => Outcome::Inconclusive,
            Some(observed) if observed > budget.maximum => Outcome::Exceeded,
            Some(_) => Outcome::Passed,
        };
        Self {
            metric,
            unit: metric.unit(),
            maximum: budget.maximum,
            before,
            after,
            observed,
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
            .map(|&budget| Evaluation::new(budget, &before, &after))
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
