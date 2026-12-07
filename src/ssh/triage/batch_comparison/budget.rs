use super::{
    TriageBatchComparison, TriageBatchStatus, TriageBatchTarget,
    export::{Batch, Side},
};
use crate::{
    diagnostic_text::safe_text,
    ssh::health::saved::Outcome,
    triage_comparison::{Budget, Comparison},
};
use anyhow::Result;
use serde::Serialize;
use serde_json::Value;
use std::{
    io::{self, Write},
    sync::Arc,
};

#[derive(Serialize)]
pub struct TriageFleetBudgetReport<'a> {
    kind: &'static str,
    schema_version: u8,
    pub outcome: Outcome,
    before: Batch<'a>,
    after: Batch<'a>,
    counts: Counts,
    rows: Vec<Row<'a>>,
}

#[derive(Default, Serialize)]
struct Counts {
    passed: usize,
    exceeded: usize,
    inconclusive: usize,
}

impl Counts {
    fn record(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Passed => self.passed += 1,
            Outcome::Exceeded => self.exceeded += 1,
            Outcome::Inconclusive => self.inconclusive += 1,
        }
    }

    fn outcome(&self) -> Outcome {
        if self.exceeded > 0 {
            Outcome::Exceeded
        } else if self.inconclusive > 0 {
            Outcome::Inconclusive
        } else {
            Outcome::Passed
        }
    }
}

#[derive(Serialize)]
struct Row<'a> {
    endpoint: &'a str,
    before: Side<'a>,
    after: Side<'a>,
    outcome: Outcome,
    #[serde(flatten)]
    evidence: Evidence<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Evidence<'a> {
    Checked { check: Value },
    Unavailable { issues: Vec<Issue<'a>> },
}

#[derive(Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
enum Issue<'a> {
    Absent { side: &'static str },
    CollectionFailed { side: &'static str, reason: &'a str },
    ReportPairUnavailable { reason: String },
}

impl TriageBatchComparison {
    /// Evaluate the requested budgets for each verified report pair in saved row order.
    pub fn check_budgets(&self, budgets: &[Budget]) -> Result<TriageFleetBudgetReport<'_>> {
        Budget::validate_limits(budgets)?;
        let [before, after] = self
            .batches
            .each_ref()
            .map(|batch| Batch::from(batch.as_ref()));
        let mut counts = Counts::default();
        let mut rows = Vec::with_capacity(self.rows().len());
        for (index, row) in self.rows().iter().enumerate() {
            let targets = [self.side(index, 0), self.side(index, 1)];
            let (outcome, evidence) = self.check_row(index, targets, budgets)?;
            counts.record(outcome);
            rows.push(Row {
                endpoint: row.endpoint(),
                before: targets[0].into(),
                after: targets[1].into(),
                outcome,
                evidence,
            });
        }
        Ok(TriageFleetBudgetReport {
            kind: "w11term-linux-triage-batch-check",
            schema_version: 1,
            outcome: counts.outcome(),
            before,
            after,
            counts,
            rows,
        })
    }

    fn check_row<'a>(
        &self,
        index: usize,
        targets: [Option<&'a TriageBatchTarget>; 2],
        budgets: &[Budget],
    ) -> Result<(Outcome, Evidence<'a>)> {
        let issues: Vec<_> = ["before", "after"]
            .into_iter()
            .zip(targets)
            .filter_map(|(side, target)| match target.map(|target| &target.status) {
                None => Some(Issue::Absent { side }),
                Some(TriageBatchStatus::Failed { error }) => Some(Issue::CollectionFailed {
                    side,
                    reason: error,
                }),
                Some(TriageBatchStatus::Collected { .. }) => None,
            })
            .collect();
        if !issues.is_empty() {
            return Ok((Outcome::Inconclusive, Evidence::Unavailable { issues }));
        }
        let (reports, paths) = match self.load_reports(index) {
            Ok(pair) => pair,
            Err(error) => {
                let reason = safe_text(&format!("{error:#}")).chars().take(512).collect();
                let issues = vec![Issue::ReportPairUnavailable { reason }];
                return Ok((Outcome::Inconclusive, Evidence::Unavailable { issues }));
            }
        };
        let comparison = Comparison::new(reports.map(Arc::new), paths.map(Some));
        let check = comparison.check(budgets);
        Ok((
            check.outcome,
            Evidence::Checked {
                check: serde_json::to_value(check)?,
            },
        ))
    }
}

impl TriageFleetBudgetReport<'_> {
    pub fn write(&self, output: &mut dyn Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut *output, self)?;
        writeln!(output)
    }
}
