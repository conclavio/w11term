use super::{Evidence, Outcome, Summary};
use crate::ssh::health::group::{
    comparison::{CheckReport, SavedCheck},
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
    #[serde(flatten)]
    verdict: PolicyVerdict,
    samples_completed: usize,
    rounds: Vec<Round<'a>>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    LimitExceeded,
    AllSamplesPassed,
    MissingRounds,
    InconclusiveReadings,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct PolicyVerdict {
    pub(super) outcome: Outcome,
    reason: Reason,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_breach_round: Option<usize>,
}

impl PolicyVerdict {
    pub(super) fn missing_rounds(&self) -> bool {
        matches!(self.reason, Reason::MissingRounds)
    }

    pub(super) fn reason_caption(&self) -> String {
        match self.reason {
            Reason::LimitExceeded => format!(
                "First breach in round {}",
                self.first_breach_round
                    .expect("an exceeded review has a first breach")
            ),
            Reason::AllSamplesPassed => "All requested rounds passed".into(),
            Reason::MissingRounds => "The recorded watch is missing requested rounds".into(),
            Reason::InconclusiveReadings => "One or more readings were inconclusive".into(),
        }
    }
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
            verdict: PolicyVerdict {
                outcome,
                reason,
                first_breach_round,
            },
            samples_completed: rounds.len(),
            rounds,
        })
    }
}

impl PolicyReview<'_> {
    pub fn outcome(&self) -> Outcome {
        self.verdict.outcome
    }

    pub fn first_breach_round(&self) -> Option<usize> {
        self.verdict.first_breach_round
    }

    pub fn caption(&self) -> String {
        let outcome = self.verdict.outcome.label();
        let reason = self.verdict.reason_caption();
        format!(
            "Recheck · {outcome} · {} of {} rounds · {reason}",
            self.samples_completed, self.watch.samples_requested
        )
    }

    pub(super) fn verdict(&self) -> PolicyVerdict {
        self.verdict
    }

    pub(super) fn round_report(&self, index: usize) -> Option<&CheckReport<'_>> {
        self.rounds.get(index).map(|round| &round.report)
    }

    pub fn host_outcome(&self, round: usize, host: usize) -> Option<Outcome> {
        self.round_report(round)
            .and_then(|report| report.host_verdict(host))
            .map(|(outcome, _)| outcome)
    }

    pub fn into_rounds(self) -> impl Iterator<Item = SavedCheck> {
        self.rounds
            .into_iter()
            .map(|round| round.report.into_saved())
    }

    pub fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, self)?;
        writeln!(output)?;
        output.flush()
    }
}
