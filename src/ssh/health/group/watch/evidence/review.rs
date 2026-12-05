use super::{Evidence, Outcome, Summary};
use crate::ssh::health::group::{
    comparison::CheckReport,
    rollout_setup::NamedPolicy,
    watch::{Progress, Schedule},
};
use anyhow::Result;
use serde::Serialize;
use std::io::{self, BufWriter, Write};

#[derive(Serialize)]
pub struct PolicyReview<'a> {
    kind: &'static str,
    schema_version: u32,
    watch: &'a Summary,
    policy: NamedPolicy,
    pub outcome: Outcome,
    reason: Reason,
    samples_completed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_breach_round: Option<usize>,
    rounds: Vec<Round<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    LimitExceeded,
    AllSamplesPassed,
    MissingRounds,
    InconclusiveReadings,
}

#[derive(Serialize)]
struct Round<'a> {
    round: usize,
    report: CheckReport<'a>,
}

impl Evidence {
    pub fn check_policy(&self, policy: NamedPolicy) -> Result<PolicyReview<'_>> {
        let policy = policy.validate()?;
        let schedule = Schedule::new(
            self.summary.samples_requested,
            self.summary.interval_seconds,
        )?;
        let mut progress = Progress::new(schedule);
        let mut first_breach_round = None;
        let mut rounds = Vec::with_capacity(self.rounds.len());
        for (index, saved) in self.rounds.iter().enumerate() {
            let round = index + 1;
            let report = saved.check(&policy.limits)?;
            if first_breach_round.is_none() {
                progress.record(report.outcome);
                if report.outcome == Outcome::Exceeded {
                    first_breach_round = Some(round);
                }
            }
            rounds.push(Round { round, report });
        }
        let (outcome, reason) = if first_breach_round.is_some() {
            (Outcome::Exceeded, Reason::LimitExceeded)
        } else if progress.completed < schedule.samples() {
            (Outcome::Inconclusive, Reason::MissingRounds)
        } else if progress.outcome == Outcome::Passed {
            (Outcome::Passed, Reason::AllSamplesPassed)
        } else {
            (Outcome::Inconclusive, Reason::InconclusiveReadings)
        };
        Ok(PolicyReview {
            kind: "w11term-ssh-group-health-watch-policy-check",
            schema_version: 1,
            watch: &self.summary,
            policy,
            outcome,
            reason,
            samples_completed: rounds.len(),
            first_breach_round,
            rounds,
        })
    }
}

impl PolicyReview<'_> {
    pub fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, self)?;
        writeln!(output)?;
        output.flush()
    }
}
