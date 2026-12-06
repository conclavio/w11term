use super::{Check, Limits, Outcome, SavedCheck, SavedHostReview};
use crate::{
    diagnostic_text::{markdown_literal, safe_text},
    ssh::Endpoint,
};
use anyhow::{Context, Result};
use chrono::DateTime;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::{self, BufWriter, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BaselineMatch {
    MatchingDigest,
    MatchingMetadata,
    Different,
}

impl BaselineMatch {
    pub fn label(self) -> &'static str {
        match self {
            Self::MatchingDigest => "Matching baseline SHA-256",
            Self::MatchingMetadata => "Matching recorded baseline group and time",
            Self::Different => "Different baselines",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictChange {
    Regressed,
    Recovered,
    BecameInconclusive,
    NowConclusive,
    Added,
    Removed,
    Incomparable,
    Unchanged,
}

impl VerdictChange {
    pub(in crate::ssh::health::group) fn new(
        before: Option<Outcome>,
        after: Option<Outcome>,
        comparable: bool,
    ) -> Self {
        use Outcome::{Exceeded, Inconclusive, Passed};
        match (before, after) {
            (None, Some(_)) => Self::Added,
            (Some(_), None) => Self::Removed,
            (Some(_), Some(_)) if !comparable => Self::Incomparable,
            (Some(Passed), Some(Exceeded)) => Self::Regressed,
            (Some(Exceeded), Some(Passed)) => Self::Recovered,
            (Some(Passed | Exceeded), Some(Inconclusive)) => Self::BecameInconclusive,
            (Some(Inconclusive), Some(Passed | Exceeded)) => Self::NowConclusive,
            _ => Self::Unchanged,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Regressed => "Regressed",
            Self::Recovered => "Recovered",
            Self::BecameInconclusive => "Became inconclusive",
            Self::NowConclusive => "Now conclusive",
            Self::Added => "Added",
            Self::Removed => "Removed",
            Self::Incomparable => "Not comparable",
            Self::Unchanged => "Unchanged",
        }
    }
}

#[derive(Serialize)]
pub struct HostVerdictChange {
    name: String,
    endpoint: String,
    pub before: Option<Outcome>,
    pub after: Option<Outcome>,
    pub change: VerdictChange,
}

impl HostVerdictChange {
    fn new(
        host: &SavedHostReview,
        before: Option<Outcome>,
        after: Option<Outcome>,
        comparable: bool,
    ) -> Self {
        Self {
            name: host.host.name.clone(),
            endpoint: host.host.endpoint.clone(),
            before,
            after,
            change: VerdictChange::new(before, after, comparable),
        }
    }

    pub fn title(&self) -> String {
        format!("{} · {}", safe_text(&self.name), safe_text(&self.endpoint))
    }

    pub fn caption(&self) -> String {
        format!(
            "{} · Before {} · After {}",
            self.change.label(),
            self.before.map_or("—", Outcome::label),
            self.after.map_or("—", Outcome::label)
        )
    }
}

#[derive(Serialize)]
struct Scope {
    baseline: Check,
    current: Check,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline_sha256: Option<String>,
    limits: Limits,
    outcome: Outcome,
}

impl From<SavedCheck> for Scope {
    fn from(check: SavedCheck) -> Self {
        Self {
            baseline: check.baseline,
            current: check.current,
            baseline_sha256: check.baseline_sha256,
            limits: check.limits,
            outcome: check.outcome,
        }
    }
}

pub struct VerdictComparison {
    before: Scope,
    after: Scope,
    pub baseline_match: BaselineMatch,
    pub limits_match: bool,
    rows: Vec<HostVerdictChange>,
}

#[derive(Serialize)]
struct Document<'a> {
    kind: &'static str,
    schema_version: u32,
    before: &'a Scope,
    after: &'a Scope,
    baseline_match: BaselineMatch,
    limits_match: bool,
    changes_only: bool,
    hosts: Vec<&'a HostVerdictChange>,
}

impl VerdictComparison {
    pub fn open(before: &Path, after: &Path) -> Result<Self> {
        let before = SavedCheck::load(before).context("Loading the Before group Health check")?;
        let after = SavedCheck::load(after).context("Loading the After group Health check")?;
        Self::new(before, after)
    }

    fn new(before: SavedCheck, after: SavedCheck) -> Result<Self> {
        let baseline_match = baseline_match(&before, &after);
        let limits_match = before.limits == after.limits;
        let comparable = limits_match && baseline_match != BaselineMatch::Different;
        let mut remaining: BTreeMap<_, _> = before
            .hosts
            .iter()
            .map(|host| Ok((endpoint(host)?, host.outcome)))
            .collect::<Result<_>>()?;
        let mut rows = Vec::with_capacity(before.hosts.len().max(after.hosts.len()));
        for host in &after.hosts {
            let prior = remaining.remove(&endpoint(host)?);
            rows.push(HostVerdictChange::new(
                host,
                prior,
                Some(host.outcome),
                comparable,
            ));
        }
        for host in &before.hosts {
            if let Some(prior) = remaining.remove(&endpoint(host)?) {
                rows.push(HostVerdictChange::new(host, Some(prior), None, comparable));
            }
        }
        Ok(Self {
            before: before.into(),
            after: after.into(),
            baseline_match,
            limits_match,
            rows,
        })
    }

    pub fn hosts(&self) -> &[HostVerdictChange] {
        &self.rows
    }

    pub fn check_captions(&self) -> [String; 2] {
        [("Before", &self.before), ("After", &self.after)].map(|(label, scope)| {
            format!(
                "{} · {}",
                scope.current.caption(label),
                scope.outcome.label()
            )
        })
    }

    pub fn baseline_captions(&self) -> [String; 2] {
        [
            self.before.baseline.caption("Before baseline"),
            self.after.baseline.caption("After baseline"),
        ]
    }

    pub fn limit_captions(&self) -> [String; 2] {
        [
            format!("Before limits · {}", self.before.limits.caption()),
            format!("After limits · {}", self.after.limits.caption()),
        ]
    }

    pub fn comparability_caption(&self) -> String {
        let limits = if self.limits_match {
            "Matching limits"
        } else {
            "Different limits"
        };
        format!("{} · {limits}", self.baseline_match.label())
    }

    pub fn write_json(&self, output: impl Write, changes_only: bool) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        let report = Document {
            kind: "w11term-ssh-group-health-verdict-comparison",
            schema_version: 1,
            before: &self.before,
            after: &self.after,
            baseline_match: self.baseline_match,
            limits_match: self.limits_match,
            changes_only,
            hosts: self.shown(changes_only).collect(),
        };
        serde_json::to_writer_pretty(&mut output, &report)?;
        writeln!(output)?;
        output.flush()
    }

    pub fn write_markdown(&self, mut output: impl Write, changes_only: bool) -> io::Result<()> {
        writeln!(output, "# SSH group Health verdict comparison\n")?;
        for caption in self
            .check_captions()
            .into_iter()
            .chain(self.baseline_captions())
            .chain(self.limit_captions())
            .chain([self.comparability_caption()])
        {
            writeln!(output, "- {}", markdown_literal(&caption))?;
        }
        writeln!(output)?;
        let mut rows = self.shown(changes_only).peekable();
        if rows.peek().is_none() {
            writeln!(output, "No changed host verdicts.")?;
        }
        for row in rows {
            writeln!(
                output,
                "- {} · {}",
                markdown_literal(&row.title()),
                row.caption()
            )?;
        }
        Ok(())
    }

    fn shown(&self, changes_only: bool) -> impl Iterator<Item = &HostVerdictChange> {
        self.rows
            .iter()
            .filter(move |row| !changes_only || row.change != VerdictChange::Unchanged)
    }
}

fn endpoint(host: &SavedHostReview) -> Result<Endpoint> {
    Endpoint::from_display(&host.host.endpoint).context("Invalid SSH endpoint in check")
}

fn baseline_match(before: &SavedCheck, after: &SavedCheck) -> BaselineMatch {
    if before.baseline.group != after.baseline.group
        || DateTime::parse_from_rfc3339(&before.baseline.completed_at).ok()
            != DateTime::parse_from_rfc3339(&after.baseline.completed_at).ok()
    {
        return BaselineMatch::Different;
    }
    match (&before.baseline_sha256, &after.baseline_sha256) {
        (Some(a), Some(b)) if a == b => BaselineMatch::MatchingDigest,
        (Some(_), Some(_)) => BaselineMatch::Different,
        _ => BaselineMatch::MatchingMetadata,
    }
}
