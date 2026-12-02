use super::{
    Comparison, Row,
    export::Sample,
    values::{CgroupPath, Observation},
};
use crate::ssh::health::saved::Outcome;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Metric {
    Rss,
    Pss,
    CgroupMemory,
    CgroupSwap,
    #[serde(rename = "cgroup-full-pressure-10s")]
    CgroupFullPressure,
}

impl Metric {
    fn row(self, comparison: &Comparison) -> Option<&Row> {
        let (section, counter) = match self {
            Self::Rss => ("resident", "VmRSS"),
            Self::Pss => ("proportional", "Pss"),
            Self::CgroupMemory => ("cgroup", "memory.current"),
            Self::CgroupSwap => ("cgroup", "memory.swap.current"),
            Self::CgroupFullPressure => ("cgroup-pressure", "full.avg10"),
        };
        comparison
            .sections
            .iter()
            .find(|candidate| candidate.id == section)?
            .rows
            .iter()
            .find(|row| row.metric == counter)
    }

    fn reading(self, value: &Observation) -> Option<u64> {
        match (self, value) {
            (Self::CgroupFullPressure, Observation::Percent { value }) => {
                // Use the same fixed precision for readings and the threshold.
                Some((value * 100.0).round() as u64)
            }
            (
                Self::Rss | Self::Pss | Self::CgroupMemory | Self::CgroupSwap,
                Observation::Bytes { value },
            ) => Some(*value),
            _ => None,
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Self::CgroupFullPressure => "hundredths-of-a-percentage-point",
            _ => "bytes",
        }
    }
}

pub struct Budget {
    pub metric: Metric,
    /// Bytes, or hundredths of a percentage point for memory pressure.
    pub maximum: u64,
}

#[derive(Serialize)]
pub struct BudgetReport<'a> {
    kind: &'static str,
    schema_version: u8,
    pub outcome: Outcome,
    before: Sample<'a>,
    after: Sample<'a>,
    different_process: bool,
    before_cgroup_path: Option<CgroupPath>,
    after_cgroup_path: Option<CgroupPath>,
    checks: Vec<Check>,
}

impl BudgetReport<'_> {
    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self)?;
        writeln!(output)?;
        output.flush()
    }
}

#[derive(Serialize)]
struct Check {
    metric: Metric,
    unit: &'static str,
    maximum: u64,
    before: Option<u64>,
    after: Option<u64>,
    observed_increase: Option<u64>,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<Reason>,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum Reason {
    StaleReport,
    MissingReading,
    DifferentCgroupScope,
}

impl Check {
    fn new(comparison: &Comparison, budget: &Budget, stale: bool) -> Self {
        let metric = budget.metric;
        let row = metric.row(comparison);
        let [before, after] = row.map_or([None, None], |row| {
            [&row.before, &row.after]
                .map(|reading| reading.as_ref().and_then(|value| metric.reading(value)))
        });
        let (observed_increase, reason) = if stale {
            (None, Some(Reason::StaleReport))
        } else if let (Some(before), Some(after)) = (before, after) {
            if row.is_some_and(|row| row.delta.is_some()) {
                (Some(after.saturating_sub(before)), None)
            } else {
                (None, Some(Reason::DifferentCgroupScope))
            }
        } else {
            (None, Some(Reason::MissingReading))
        };
        let outcome = match observed_increase {
            Some(increase) if increase > budget.maximum => Outcome::Exceeded,
            Some(_) => Outcome::Passed,
            None => Outcome::Inconclusive,
        };
        Self {
            metric,
            unit: metric.unit(),
            maximum: budget.maximum,
            before,
            after,
            observed_increase,
            outcome,
            reason,
        }
    }
}

impl Comparison {
    pub fn check(&self, paths: [&Path; 2], budgets: &[Budget]) -> Result<BudgetReport<'_>> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one process memory increase limit"
        );
        let stale = self.sides.iter().any(|sample| sample.stale);
        let checks: Vec<_> = budgets
            .iter()
            .map(|budget| Check::new(self, budget, stale))
            .collect();
        let outcome = checks.iter().fold(Outcome::Passed, |result, check| {
            match (result, check.outcome) {
                (Outcome::Exceeded, _) | (_, Outcome::Exceeded) => Outcome::Exceeded,
                (Outcome::Inconclusive, _) | (_, Outcome::Inconclusive) => Outcome::Inconclusive,
                _ => Outcome::Passed,
            }
        });
        let [before, after] = [0, 1].map(|index| Sample::new(paths[index], &self.sides[index]));
        let [before_cgroup_path, after_cgroup_path] = self.sides.each_ref().map(|sample| {
            sample
                .memory
                .cgroup
                .as_deref()
                .map(|group| CgroupPath::new(&group.path))
        });
        Ok(BudgetReport {
            kind: "w11term-ssh-process-memory-check",
            schema_version: 1,
            outcome,
            before,
            after,
            different_process: self.different_process(),
            before_cgroup_path,
            after_cgroup_path,
            checks,
        })
    }
}
