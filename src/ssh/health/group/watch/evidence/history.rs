use super::{Evidence, Limits, Outcome, SavedCheck, Status, Summary, local_time};
use crate::{
    diagnostic_text::safe_text,
    ssh::{Endpoint, health::group::comparison::SavedHostReview},
};
use anyhow::{Context, Result};
use serde::Serialize;
use std::sync::Arc;

mod comparison;
pub use comparison::{ComparedHostHistory, HostHistoryComparison};

#[derive(Serialize)]
pub struct HostHistory<'a> {
    kind: &'static str,
    schema_version: u32,
    name: &'a str,
    endpoint: &'a str,
    group: &'a str,
    pub policy: &'a str,
    #[serde(skip)]
    pub limits: Limits,
    baseline_sha256: &'a str,
    status: Status,
    pub samples_requested: u64,
    samples_completed: usize,
    pub rounds: Vec<HostHistoryRound<'a>>,
}

#[derive(Serialize)]
pub struct HostHistoryRound<'a> {
    pub round: usize,
    completed_at: &'a str,
    pub host: Option<&'a SavedHostReview>,
    #[serde(skip)]
    pub host_index: Option<usize>,
}

impl Evidence {
    pub fn host_history(&self, endpoint: &str) -> Result<HostHistory<'_>> {
        HostHistory::from_rounds(&self.summary, &self.summary.policy, &self.rounds, endpoint)
    }

    pub fn host_rounds(&self, endpoint: &str) -> Result<Vec<HostHistoryRound<'_>>> {
        host_rounds(&self.rounds, endpoint)
    }
}

impl<'a> HostHistory<'a> {
    pub fn from_rounds(
        summary: &'a Summary,
        policy: &'a str,
        rounds: &'a [Arc<SavedCheck>],
        endpoint: &str,
    ) -> Result<Self> {
        let limits = rounds
            .first()
            .map_or(summary.limits, |report| report.limits());
        let rounds = host_rounds(rounds, endpoint)?;
        let (name, endpoint) = rounds
            .iter()
            .find_map(|round| round.host.map(SavedHostReview::identity))
            .with_context(|| format!("No recorded rounds contain {}", safe_text(endpoint)))?;
        Ok(Self {
            kind: "w11term-ssh-group-health-watch-host-history",
            schema_version: 1,
            name,
            endpoint,
            group: &summary.group,
            policy,
            limits,
            baseline_sha256: &summary.baseline_sha256,
            status: summary.status,
            samples_requested: summary.samples_requested,
            samples_completed: rounds.len(),
            rounds,
        })
    }

    pub fn title(&self) -> String {
        format!("{} · {}", safe_text(self.name), safe_text(self.endpoint))
    }
}

impl HostHistoryRound<'_> {
    pub fn caption(&self) -> String {
        round_caption(
            self.round,
            self.completed_at,
            self.host.map(|host| host.outcome),
        )
    }
}

fn round_caption(round: usize, completed_at: &str, outcome: Option<Outcome>) -> String {
    let status = outcome.map_or("No host entry", |value| value.label());
    format!("Round {round} · {} · {status}", local_time(completed_at))
}

fn host_rounds<'a>(
    rounds: &'a [Arc<SavedCheck>],
    endpoint: &str,
) -> Result<Vec<HostHistoryRound<'a>>> {
    let key = Endpoint::from_display(endpoint)
        .context("Specify an SSH endpoint as user@host:port or user@[IPv6]:port")?;
    Ok(rounds
        .iter()
        .enumerate()
        .map(|(index, report)| {
            let entry = report.hosts().iter().enumerate().find(|(_, host)| {
                host.endpoint() == endpoint
                    || Endpoint::from_display(host.endpoint()).as_ref() == Some(&key)
            });
            HostHistoryRound {
                round: index + 1,
                completed_at: report.current_completed_at(),
                host: entry.map(|(_, host)| host),
                host_index: entry.map(|(index, _)| index),
            }
        })
        .collect())
}
