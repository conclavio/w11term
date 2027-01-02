use super::{
    super::saved::read_bounded, Inodes, Reading, Space, root_inodes_caption, root_space_caption,
};
use crate::{
    diagnostic_text::{bytes, safe_text, ssh_endpoint},
    ssh::Endpoint,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufWriter, Write},
    path::Path,
};

pub(in crate::ssh::health) const KIND: &str = "w11term-ssh-group-health";
const VERSION: u32 = 1;
pub(in crate::ssh::health) const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Roster,
    Cpu,
    Memory,
    Load,
    RootAvailable,
    RootFreeInodes,
    ShortestUptime,
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    kind: String,
    schema_version: u32,
    pub(super) group: String,
    started_at: String,
    pub(super) completed_at: String,
    sort: Sort,
    pub(super) hosts: Vec<Host>,
}

#[derive(Eq, PartialEq)]
pub struct RolloutRoster(BTreeSet<Endpoint>);

pub struct RolloutAddressDifferences {
    pub missing: Vec<String>,
    pub extra: Vec<String>,
}

pub struct RolloutPaneMatches {
    pub panes: BTreeMap<u64, String>,
    pub unavailable: Vec<String>,
    pub ambiguous: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Host {
    pane_id: u64,
    pub(super) name: String,
    profile: Option<String>,
    pub(super) endpoint: String,
    status: Status,
    pub(super) reading: Option<Sample>,
    pub(super) error: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Sampled,
    Error,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Sample {
    sampled_at: String,
    pub(super) cpu_percent: Option<u8>,
    pub(super) memory_used_bytes: u64,
    memory_total_bytes: u64,
    pub(super) load_one_minute: f64,
    // Preserve the serialized baseline (and its digest) for older rollout watches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) root_space: Option<Space>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) root_inodes: Option<Inodes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) uptime_seconds: Option<u64>,
}

impl Report {
    pub fn new(
        group: &str,
        started_at: DateTime<FixedOffset>,
        completed_at: DateTime<FixedOffset>,
        sort: Sort,
        hosts: Vec<Host>,
    ) -> Self {
        Self {
            kind: KIND.into(),
            schema_version: VERSION,
            group: group.into(),
            started_at: stamp(started_at),
            completed_at: stamp(completed_at),
            sort,
            hosts,
        }
    }

    pub fn write(&self, file: impl Write) -> io::Result<()> {
        let mut file = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut file, self)?;
        file.write_all(b"\n")?;
        file.flush()
    }

    pub fn group_name(&self) -> &str {
        &self.group
    }

    pub fn caption(&self) -> String {
        format!(
            "{} · {}",
            safe_text(&self.group),
            local_time(&self.completed_at)
        )
    }

    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    pub fn sampled_hosts(&self) -> usize {
        self.hosts
            .iter()
            .filter(|host| host.reading.is_some())
            .count()
    }

    pub fn match_rollout_roster<'a>(
        &self,
        addresses: impl IntoIterator<Item = &'a str>,
    ) -> Result<usize> {
        let saved = self.rollout_roster()?;
        let selected = RolloutRoster::from_addresses(addresses)?;
        ensure!(
            saved == selected,
            "The saved baseline and the checked, shown hosts must have the same SSH addresses"
        );
        Ok(self.sampled_hosts())
    }

    pub fn rollout_roster_digest(&self) -> Result<String> {
        self.rollout_roster()?.digest()
    }

    pub fn rollout_addresses(&self) -> Result<Vec<Endpoint>> {
        let endpoints = self
            .hosts
            .iter()
            .map(|host| {
                host.key()
                    .context("The saved baseline has an invalid SSH address")
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            endpoints.iter().collect::<BTreeSet<_>>().len() == endpoints.len(),
            "The saved baseline lists the same SSH address more than once"
        );
        Ok(endpoints)
    }

    pub fn rollout_roster(&self) -> Result<RolloutRoster> {
        Ok(RolloutRoster(
            self.rollout_addresses()?.into_iter().collect(),
        ))
    }

    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&read_bounded(
            path,
            MAX_BYTES,
            "SSH group Health report exceeds 8 MiB",
        )?)
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        let report: Self =
            serde_json::from_slice(bytes).context("Invalid SSH group Health report")?;
        report.validate()?;
        Ok(report)
    }

    pub fn from_document(document: serde_json::Value) -> Result<Self> {
        let report: Self =
            serde_json::from_value(document).context("Invalid SSH group Health report")?;
        report.validate()?;
        Ok(report)
    }

    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.kind == KIND && self.schema_version == VERSION && !self.hosts.is_empty(),
            "Expected a version 1 SSH group Health report with at least one host"
        );
        DateTime::parse_from_rfc3339(&self.started_at).context("Invalid check start time")?;
        DateTime::parse_from_rfc3339(&self.completed_at)
            .context("Invalid check completion time")?;
        for host in &self.hosts {
            host.validate()
                .with_context(|| format!("Invalid host {}", host.endpoint))?;
        }
        Ok(())
    }
}

fn endpoint_caption(endpoint: &Endpoint) -> String {
    ssh_endpoint(&endpoint.user, &endpoint.host, endpoint.port)
}

impl RolloutRoster {
    pub fn addresses(&self) -> impl Iterator<Item = &Endpoint> {
        self.0.iter()
    }

    pub fn from_addresses<'a>(addresses: impl IntoIterator<Item = &'a str>) -> Result<Self> {
        let mut selected = BTreeSet::new();
        for address in addresses {
            let endpoint = Endpoint::from_display(address)
                .context("A checked host has an invalid SSH address")?;
            ensure!(
                selected.insert(endpoint),
                "Check only one pane for each SSH address in the rollout roster"
            );
        }
        Ok(Self(selected))
    }

    pub fn digest(&self) -> Result<String> {
        let addresses: Vec<_> = self
            .0
            .iter()
            .map(|endpoint| (&endpoint.user, &endpoint.host, endpoint.port))
            .collect();
        let mut digest = Sha256::new();
        digest.update(serde_json::to_vec(&addresses)?);
        Ok(crate::sftp::digest_hex(digest))
    }

    pub fn address_differences<'a>(
        &self,
        addresses: impl IntoIterator<Item = &'a str>,
    ) -> Result<RolloutAddressDifferences> {
        let selected = Self::from_addresses(addresses)?;
        Ok(RolloutAddressDifferences {
            missing: self
                .0
                .difference(&selected.0)
                .map(endpoint_caption)
                .collect(),
            extra: selected
                .0
                .difference(&self.0)
                .map(endpoint_caption)
                .collect(),
        })
    }

    pub fn pane_matches<'a>(
        &self,
        panes: impl IntoIterator<Item = (u64, &'a str)>,
    ) -> RolloutPaneMatches {
        let mut candidates = BTreeMap::<_, Vec<_>>::new();
        for (pane, address) in panes {
            if let Some(endpoint) = Endpoint::from_display(address)
                && self.0.contains(&endpoint)
            {
                candidates
                    .entry(endpoint)
                    .or_default()
                    .push((pane, address));
            }
        }
        let mut matches = RolloutPaneMatches {
            panes: BTreeMap::new(),
            unavailable: Vec::new(),
            ambiguous: Vec::new(),
        };
        for address in &self.0 {
            match candidates
                .get(address)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                [] => matches.unavailable.push(endpoint_caption(address)),
                [(pane, raw)] => {
                    matches.panes.insert(*pane, (*raw).to_owned());
                }
                _ => matches.ambiguous.push(endpoint_caption(address)),
            }
        }
        matches
    }
}

impl Host {
    pub fn new(
        pane_id: u64,
        name: &str,
        profile: Option<&str>,
        endpoint: &str,
        result: Result<&Reading, &str>,
    ) -> Self {
        let (status, reading, error) = match result {
            Ok(reading) => (
                Status::Sampled,
                Some(Sample {
                    sampled_at: stamp(reading.sampled_at),
                    cpu_percent: reading.cpu_percent,
                    memory_used_bytes: reading.memory_used,
                    memory_total_bytes: reading.memory_total,
                    load_one_minute: reading.load_one_minute,
                    root_space: reading.root_space,
                    root_inodes: reading.root_inodes,
                    uptime_seconds: Some(reading.uptime_seconds),
                }),
                None,
            ),
            Err(error) => (Status::Error, None, Some(error.into())),
        };
        Self {
            pane_id,
            name: name.into(),
            profile: profile.map(str::to_owned),
            endpoint: endpoint.into(),
            status,
            reading,
            error,
        }
    }

    pub(super) fn key(&self) -> Option<Endpoint> {
        Endpoint::from_display(&self.endpoint)
    }

    pub fn title(&self) -> String {
        format!("{} · {}", safe_text(&self.name), safe_text(&self.endpoint))
    }

    pub fn detail(&self) -> String {
        if let Some(sample) = &self.reading {
            let cpu = sample
                .cpu_percent
                .map_or_else(|| "Unavailable".into(), |n| format!("{n}%"));
            let inodes = sample.root_inodes.map_or_else(String::new, |counts| {
                format!(" · {}", root_inodes_caption(Some(counts)))
            });
            let uptime = sample.uptime_seconds.map_or_else(String::new, |seconds| {
                format!(" · Uptime {}", super::uptime_duration(seconds))
            });
            format!(
                "CPU {cpu} · RAM {} / {} · 1 min load {:.2} · {}{inodes} · {}{uptime}",
                bytes(sample.memory_used_bytes),
                bytes(sample.memory_total_bytes),
                sample.load_one_minute,
                root_space_caption(sample.root_space),
                local_time(&sample.sampled_at)
            )
        } else {
            safe_text(self.error.as_deref().unwrap_or("Reading unavailable"))
        }
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.key().is_some(),
            "Expected an SSH username, host, and port"
        );
        match (&self.status, &self.reading, &self.error) {
            (Status::Sampled, Some(reading), None) => {
                DateTime::parse_from_rfc3339(&reading.sampled_at).context("Invalid sample time")?;
                ensure!(
                    reading.cpu_percent.is_none_or(|cpu| cpu <= 100)
                        && reading.memory_used_bytes <= reading.memory_total_bytes
                        && reading.load_one_minute.is_finite()
                        && reading.load_one_minute >= 0.0,
                    "Invalid CPU, memory, or load measurement"
                );
                ensure!(
                    reading.root_space.as_ref().is_none_or(Space::is_consistent),
                    "Invalid root filesystem capacity"
                );
            }
            (Status::Error, None, Some(error)) if !error.is_empty() => {}
            _ => anyhow::bail!("Expected a single reading or error"),
        }
        Ok(())
    }
}

pub(super) fn stamp(timestamp: DateTime<FixedOffset>) -> String {
    timestamp.to_rfc3339_opts(SecondsFormat::Millis, false)
}

pub(super) fn local_time(timestamp: &str) -> String {
    DateTime::parse_from_rfc3339(timestamp).map_or_else(
        |_| safe_text(timestamp),
        |time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollout_roster_matches_unique_ssh_addresses_and_counts_only_samples() {
        let now = Local::now().fixed_offset();
        let reading = Reading {
            cpu_percent: Some(12),
            memory_used: 1024,
            memory_total: 4096,
            load_one_minute: 0.25,
            root_space: None,
            root_inodes: None,
            uptime_seconds: 12,
            sampled_at: now,
        };
        let mut report = Report::new(
            "Fleet",
            now,
            now,
            Sort::Roster,
            vec![
                Host::new(81, "Old web", None, "dev@WEB.example:22", Ok(&reading)),
                Host::new(
                    82,
                    "Old db",
                    None,
                    "root@[2001:db8::1]:2222",
                    Err("Offline"),
                ),
            ],
        );
        let roster = ["root@[2001:0db8:0::1]:2222", "dev@web.example:22"];
        assert_eq!(report.match_rollout_roster(roster).unwrap(), 1);
        let required = report.rollout_roster().unwrap();
        let difference = required
            .address_differences([roster[0], "ops@New.Example:2222"])
            .unwrap();
        assert_eq!(difference.missing, ["dev@web.example:22"]);
        assert_eq!(difference.extra, ["ops@new.example:2222"]);
        let matched = required.pane_matches([
            (9, roster[0]),
            (10, "dev@WEB.example:22"),
            (11, "dev@extra.example:22"),
        ]);
        assert!(matched.unavailable.is_empty());
        assert!(matched.ambiguous.is_empty());
        assert_eq!(
            matched.panes,
            BTreeMap::from([(9, roster[0].into()), (10, "dev@WEB.example:22".into())])
        );
        let ambiguous = required.pane_matches([(10, roster[1]), (12, "dev@WEB.example:22")]);
        assert!(ambiguous.panes.is_empty());
        assert_eq!(ambiguous.ambiguous, ["dev@web.example:22"]);
        assert_eq!(ambiguous.unavailable, ["root@[2001:db8::1]:2222"]);
        assert!(
            report
                .match_rollout_roster([roster[0], "Dev@web.example:22"])
                .is_err()
        );
        assert!(report.match_rollout_roster([roster[0], roster[0]]).is_err());
        report.hosts[0].endpoint = "root@[2001:0DB8:0::1]:2222".into();
        assert!(report.match_rollout_roster(roster).is_err());
    }
}
