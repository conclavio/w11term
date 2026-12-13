use super::{Comparison, Direction, Row, Sort};
use crate::ssh::health::saved::{Outcome, docker_usage::Budget};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};

#[derive(Serialize)]
pub struct PeakRegressionReport<'a> {
    kind: &'static str,
    schema_version: u8,
    pub outcome: Outcome,
    pub comparison: Comparison<'a>,
    pub checks: Vec<MetricCheck<'a>>,
}

#[derive(Serialize)]
pub struct MetricCheck<'a> {
    pub metric: Sort,
    unit: &'static str,
    pub maximum: u64,
    pub outcome: Outcome,
    pub containers: Vec<ContainerCheck<'a>>,
}

#[derive(Serialize)]
pub struct ContainerCheck<'a> {
    before_id: Option<&'a str>,
    after_id: Option<&'a str>,
    pub observed_increase: Option<u64>,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    DifferentCaptureScopes,
    DifferentSamplingSchedules,
    UnpairedContainer,
    MissingPeak,
    IncompleteBefore,
    IncompleteAfter,
}

impl Reason {
    pub fn label(self) -> &'static str {
        match self {
            Self::DifferentCaptureScopes => "Capture scopes differ",
            Self::DifferentSamplingSchedules => "Sampling schedules differ",
            Self::UnpairedContainer => "No matching container in the other run",
            Self::MissingPeak => "Before or After peak unavailable",
            Self::IncompleteBefore => "Incomplete Before readings",
            Self::IncompleteAfter => "Incomplete After readings",
        }
    }
}

impl<'a> Comparison<'a> {
    pub fn check_increases(self, budgets: &[Budget]) -> Result<PeakRegressionReport<'a>> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one Docker usage budget"
        );
        let checks: Vec<_> = budgets
            .iter()
            .map(|&budget| MetricCheck::evaluate(&self, budget))
            .collect();
        Ok(PeakRegressionReport {
            kind: "w11term-docker-usage-recording-regression-check",
            schema_version: 1,
            outcome: super::super::summarize_outcomes(checks.iter().map(|check| check.outcome)),
            comparison: self,
            checks,
        })
    }
}

impl<'a> MetricCheck<'a> {
    fn evaluate(comparison: &Comparison<'a>, budget: Budget) -> Self {
        let index = Sort::OPTIONS
            .iter()
            .position(|(metric, _)| *metric == budget.metric)
            .expect("recordings summarize each Docker usage metric");
        let problem = if !comparison.scope_matches {
            Some(Reason::DifferentCaptureScopes)
        } else if !comparison.schedule_matches {
            Some(Reason::DifferentSamplingSchedules)
        } else {
            None
        };
        let full_before = comparison.before.gaps.is_empty();
        let full_after = comparison.after.gaps.is_empty();
        let containers: Vec<_> = comparison
            .containers
            .iter()
            .map(|row| {
                ContainerCheck::evaluate(
                    row,
                    index,
                    budget.maximum,
                    problem,
                    full_before,
                    full_after,
                )
            })
            .collect();
        Self {
            metric: budget.metric,
            unit: budget.metric.increase_unit(),
            maximum: budget.maximum,
            outcome: super::super::summarize_outcomes(containers.iter().map(|row| row.outcome)),
            containers,
        }
    }
}

impl<'a> ContainerCheck<'a> {
    fn evaluate(
        row: &Row<'a>,
        index: usize,
        limit: u64,
        problem: Option<Reason>,
        full_before: bool,
        full_after: bool,
    ) -> Self {
        let metric = &row.metrics[index];
        let observed_increase = metric.observed_change.map(|change| match change.direction {
            Direction::Increase => change.magnitude,
            Direction::Decrease | Direction::Unchanged => 0,
        });
        let verdict = || {
            let before = row.before.as_ref().ok_or(Reason::UnpairedContainer)?;
            let after = row.after.as_ref().ok_or(Reason::UnpairedContainer)?;
            if let Some(problem) = problem {
                return Err(problem);
            }
            let increase = observed_increase.ok_or(Reason::MissingPeak)?;
            let before_reading = metric.before.as_ref().ok_or(Reason::MissingPeak)?;
            let after_reading = metric.after.as_ref().ok_or(Reason::MissingPeak)?;
            if !full_before || before_reading.measured_samples != before.present_samples {
                return Err(Reason::IncompleteBefore);
            }
            // With a complete baseline, this After peak provides a lower bound on the increase.
            if increase > limit {
                return Ok(Outcome::Exceeded);
            }
            if !full_after || after_reading.measured_samples != after.present_samples {
                return Err(Reason::IncompleteAfter);
            }
            Ok(Outcome::Passed)
        };
        let (outcome, reason) = match verdict() {
            Ok(outcome) => (outcome, None),
            Err(reason) => (Outcome::Inconclusive, Some(reason)),
        };
        Self {
            before_id: row.before.as_ref().map(|row| row.id),
            after_id: row.after.as_ref().map(|row| row.id),
            observed_increase,
            outcome,
            reason,
        }
    }
}

impl PeakRegressionReport<'_> {
    pub fn write(&self, mut out: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut out, self).map_err(io::Error::other)?;
        writeln!(out)
    }
}
