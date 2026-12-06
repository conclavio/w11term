use super::{Evidence, Outcome, SavedHostReview, Summary, round_caption};
use crate::{
    diagnostic_text::safe_text,
    ssh::{
        Endpoint,
        health::{
            group::{rollout_setup::NamedPolicy, watch::evidence::comparison::Comparison},
            log_snapshot::WatchRound,
        },
    },
};
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    io::{self, Write},
    num::NonZeroUsize,
};

#[derive(Serialize)]
pub struct HostHistoryComparison {
    kind: &'static str,
    schema_version: u32,
    name: String,
    endpoint: String,
    pub baseline_match: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    shared_policy: Option<NamedPolicy>,
    pub before: ComparedHostHistory,
    pub after: ComparedHostHistory,
}

#[derive(Serialize)]
pub struct ComparedHostHistory {
    pub label: String,
    pub watch: Summary,
    pub policy: NamedPolicy,
    pub rounds: Vec<ComparedRound>,
    #[serde(skip)]
    document_sha256: String,
}

#[derive(Serialize)]
pub struct ComparedRound {
    round: usize,
    completed_at: String,
    pub host: Option<SavedHostReview>,
    #[serde(skip)]
    pub host_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recorded_outcome: Option<Outcome>,
}

impl Comparison {
    pub fn host_history_comparison(&self, endpoint: &str) -> Result<HostHistoryComparison> {
        let key = Endpoint::from_display(endpoint)
            .context("Specify an SSH endpoint as user@host:port or user@[IPv6]:port")?;
        let host = self
            .hosts()
            .iter()
            .find(|host| {
                host.endpoint() == endpoint
                    || Endpoint::from_display(host.endpoint()).as_ref() == Some(&key)
            })
            .with_context(|| format!("No recorded rounds contain {}", safe_text(endpoint)))?;
        let shared = self.shared_policy();
        let [before, after] = self.inspect_watches(|side, evidence| {
            ComparedHostHistory::from_evidence(
                &evidence,
                host.endpoint(),
                side.pick(self.source_labels()),
                shared,
            )
            .with_context(|| format!("Reading {} host history", side.label()))
        })?;
        Ok(HostHistoryComparison {
            kind: "w11term-ssh-group-health-watch-host-history-comparison",
            schema_version: 1,
            name: host.name().to_owned(),
            endpoint: host.endpoint().to_owned(),
            baseline_match: self.baselines_match(),
            shared_policy: shared.cloned(),
            before,
            after,
        })
    }
}

impl HostHistoryComparison {
    pub fn title(&self) -> String {
        format!("{} · {}", safe_text(&self.name), safe_text(&self.endpoint))
    }

    pub fn sides(&self) -> [&ComparedHostHistory; 2] {
        [&self.before, &self.after]
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer(&mut output, self)?;
        writeln!(output)
    }
}

impl ComparedHostHistory {
    fn from_evidence(
        evidence: &Evidence,
        endpoint: &str,
        label: &str,
        shared: Option<&NamedPolicy>,
    ) -> Result<Self> {
        let policy = shared.cloned().unwrap_or_else(|| evidence.rollout_policy());
        let rounds = evidence
            .host_rounds(endpoint)?
            .into_iter()
            .map(|round| {
                let (host, recorded_outcome) = match (round.host, shared) {
                    (Some(host), Some(policy)) => {
                        (Some(host.recheck(&policy.limits)), Some(host.outcome))
                    }
                    (host, None) => (host.cloned(), None),
                    (None, Some(_)) => (None, None),
                };
                ComparedRound {
                    round: round.round,
                    completed_at: round.completed_at.to_owned(),
                    host,
                    host_index: round.host_index,
                    recorded_outcome,
                }
            })
            .collect();
        Ok(Self {
            label: label.to_owned(),
            policy,
            watch: evidence.summary.clone(),
            rounds,
            document_sha256: evidence.document_sha256.clone(),
        })
    }

    pub fn journal_provenance(&self, index: usize) -> Option<WatchRound> {
        let round = self.rounds.get(index)?;
        let number = NonZeroUsize::new(round.number())?;
        let completed_at = chrono::DateTime::parse_from_rfc3339(round.completed_at())
            .ok()?
            .to_utc();
        Some(WatchRound::new(
            &self.label,
            &self.document_sha256,
            number,
            completed_at,
        ))
    }
}

impl ComparedRound {
    pub fn number(&self) -> usize {
        self.round
    }

    pub fn completed_at(&self) -> &str {
        &self.completed_at
    }

    pub fn caption(&self) -> String {
        round_caption(
            self.round,
            &self.completed_at,
            self.host.as_ref().map(|host| host.outcome),
        )
    }
}
