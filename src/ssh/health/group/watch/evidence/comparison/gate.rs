use super::super::{Evidence, Status, Summary, review::PolicyVerdict};
use crate::ssh::health::{group::report::RolloutRoster, saved::Outcome};
use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset};
use serde::Serialize;

pub(super) struct RecordedInputs {
    roster: Result<Option<RolloutRoster>>,
    baseline_roster: Option<RolloutRoster>,
    first_round: Option<DateTime<FixedOffset>>,
    last_round: Option<DateTime<FixedOffset>>,
}

impl RecordedInputs {
    pub(super) fn new(evidence: &Evidence) -> Self {
        Self {
            roster: evidence.observed_roster(),
            baseline_roster: evidence
                .baseline_report()
                .and_then(|report| report.rollout_roster().ok()),
            first_round: None,
            last_round: None,
        }
    }

    pub(super) fn record_time(&mut self, completed_at: &str) -> Result<()> {
        let time = DateTime::parse_from_rfc3339(completed_at)
            .context("Reading the Health watch round completion time")?;
        self.first_round = Some(self.first_round.map_or(time, |first| first.min(time)));
        self.last_round = Some(self.last_round.map_or(time, |last| last.max(time)));
        Ok(())
    }
}

#[derive(Serialize)]
pub struct RepeatGate {
    pub outcome: Outcome,
    issues: Vec<Issue>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Issue {
    BaselineChanged,
    LimitsChanged,
    ScheduleChanged,
    RoundTimeoutChanged,
    BeforeRosterUnverified,
    AfterRosterUnverified,
    RosterChanged,
    AfterNotLater,
    AfterIncomplete,
    AfterInconclusive,
}

impl RepeatGate {
    pub(super) fn check(
        before: &Summary,
        before_inputs: RecordedInputs,
        after: &Summary,
        after_inputs: RecordedInputs,
        baseline_match: bool,
        limits_match: bool,
        after_recheck: Option<PolicyVerdict>,
    ) -> Self {
        let mut issues = Vec::new();
        if !baseline_match {
            issues.push(Issue::BaselineChanged);
        }
        if !limits_match {
            issues.push(Issue::LimitsChanged);
        }
        if before.samples_requested != after.samples_requested
            || before.interval_seconds != after.interval_seconds
        {
            issues.push(Issue::ScheduleChanged);
        }
        if before.timeout_seconds != after.timeout_seconds {
            issues.push(Issue::RoundTimeoutChanged);
        }

        let before_roster = match before_inputs.roster {
            Ok(Some(roster)) => Some(roster),
            Ok(None) if baseline_match => before_inputs
                .baseline_roster
                .or(after_inputs.baseline_roster),
            Ok(None) => before_inputs.baseline_roster,
            Err(_) => None,
        };
        if before_roster.is_none() {
            issues.push(Issue::BeforeRosterUnverified);
        }
        match after_inputs.roster {
            Ok(Some(roster)) if before_roster.is_some_and(|before| before != roster) => {
                issues.push(Issue::RosterChanged);
            }
            Err(_) => issues.push(Issue::AfterRosterUnverified),
            _ => {}
        }

        let before_end = before_inputs
            .last_round
            .or_else(|| DateTime::parse_from_rfc3339(&before.captured_at).ok());
        if let Some((after_first, before_end)) = after_inputs.first_round.zip(before_end)
            && after_first <= before_end
        {
            issues.push(Issue::AfterNotLater);
        }

        let (after_outcome, incomplete) = match after_recheck {
            Some(recheck) => (recheck.outcome, recheck.missing_rounds()),
            None => (after.outcome, after.status != Status::Finished),
        };
        if incomplete {
            issues.push(Issue::AfterIncomplete);
        } else if after_outcome == Outcome::Inconclusive {
            issues.push(Issue::AfterInconclusive);
        }
        let outcome = if issues.is_empty() {
            after_outcome
        } else {
            Outcome::Inconclusive
        };
        Self { outcome, issues }
    }

    pub fn caption(&self) -> String {
        let outcome = self.outcome.label();
        if self.issues.is_empty() {
            return format!("Repeat gate · {outcome}");
        }
        let details = self
            .issues
            .iter()
            .map(Issue::label)
            .collect::<Vec<_>>()
            .join(" · ");
        format!("Repeat gate · {outcome} · {details}")
    }
}

impl Issue {
    fn label(&self) -> &'static str {
        match self {
            Self::BaselineChanged => "Baseline changed",
            Self::LimitsChanged => "Limits changed",
            Self::ScheduleChanged => "Sample count or interval changed",
            Self::RoundTimeoutChanged => "Round timeout changed",
            Self::BeforeRosterUnverified => "Before roster could not be verified",
            Self::AfterRosterUnverified => "After roster could not be verified",
            Self::RosterChanged => "SSH roster changed",
            Self::AfterNotLater => "After contains rounds at or before the end of Before",
            Self::AfterIncomplete => "After stopped before it settled",
            Self::AfterInconclusive => "After finished with inconclusive readings",
        }
    }
}
