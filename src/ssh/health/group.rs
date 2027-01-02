use super::{Inodes, ProcessScope, Space, Target};
use crate::diagnostic_text::bytes;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, Local};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::OnceLock, time::Duration};
use tokio::{
    sync::oneshot,
    task::JoinSet,
    time::{Instant, timeout_at},
};

pub mod comparison;
pub mod failed_services;
pub mod report;
pub mod rollout_setup;
pub mod unhealthy_containers;
pub mod watch;

const MAX_CONCURRENT_HOSTS: usize = 4;
const TIMEOUT_ERROR: &str =
    "The SSH group Health collection timed out before this reading finished";
pub const SNAPSHOT_TIMEOUT_MAX_SECONDS: u64 = 300;

pub const fn default_snapshot_timeout() -> u64 {
    30
}

pub fn validate_snapshot_timeout(seconds: u64) -> Result<Duration> {
    ensure!(
        (1..=SNAPSHOT_TIMEOUT_MAX_SECONDS).contains(&seconds),
        "SSH group Health timeout must be from 1 to {SNAPSHOT_TIMEOUT_MAX_SECONDS} seconds"
    );
    Ok(Duration::from_secs(seconds))
}

#[derive(Debug)]
pub struct Reading {
    pub uptime_seconds: u64,
    pub cpu_percent: Option<u8>,
    pub memory_used: u64,
    pub memory_total: u64,
    pub load_one_minute: f64,
    pub root_space: Option<Space>,
    pub root_inodes: Option<Inodes>,
    pub sampled_at: DateTime<FixedOffset>,
}

pub fn uptime_duration(seconds: u64) -> String {
    let (days, hours, minutes, seconds) = (
        seconds / 86_400,
        seconds / 3_600 % 24,
        seconds / 60 % 60,
        seconds % 60,
    );
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, _) => format!("{minutes}m {seconds:02}s"),
        (0, _, _) => format!("{hours}h {minutes:02}m {seconds:02}s"),
        _ => format!("{days}d {hours:02}h {minutes:02}m {seconds:02}s"),
    }
}

pub fn root_space_caption(space: Option<Space>) -> String {
    let Some(space) = space else {
        return "Root (/) unavailable".into();
    };
    let used = space
        .used_percent()
        .map_or_else(String::new, |percent| format!(" ({percent}% used)"));
    format!("Root (/) {} available{used}", bytes(space.available))
}

pub fn root_inodes_caption(inodes: Option<Inodes>) -> String {
    let Some(inodes) = inodes else {
        return "Root (/) inodes unavailable".into();
    };
    if inodes.free == 0 {
        return format!("Root (/) inodes exhausted · 0 of {} free", inodes.total);
    }
    format!(
        "Root (/) inodes · {} of {} free ({}% used)",
        inodes.free,
        inodes.total,
        inodes.used_percent()
    )
}

pub type Results<T = Reading> = Vec<(u64, Result<T, String>)>;

#[derive(Debug)]
pub struct SnapshotPlan {
    pub label: String,
    pub hosts: Vec<SnapshotHost>,
}

#[derive(Debug)]
pub struct SnapshotHost {
    pub pane_id: u64,
    pub name: String,
    pub profile: Option<String>,
    pub endpoint: String,
    pub source: Result<Target, String>,
}

/// Bind a checked roster to this process, its panes and destinations, independent of display order.
pub fn snapshot_roster_token<'a>(
    hosts: impl IntoIterator<Item = (u64, &'a str)>,
) -> Result<String> {
    static INSTANCE: OnceLock<[u8; 16]> = OnceLock::new();
    let mut hosts: Vec<_> = hosts.into_iter().collect();
    hosts.sort_unstable();
    let mut digest = Sha256::new();
    digest.update(INSTANCE.get_or_init(rand::random));
    digest.update(serde_json::to_vec(&hosts)?);
    Ok(crate::sftp::digest_hex(digest))
}

impl SnapshotPlan {
    /// Identify the selected SSH addresses independently of pane IDs and display labels.
    pub(crate) fn rollout_roster_digest(&self) -> Result<String> {
        report::RolloutRoster::from_addresses(self.hosts.iter().map(|host| host.endpoint.as_str()))?
            .digest()
    }

    /// Bind later snapshots to the same process, panes and destinations, independent of display order.
    pub fn roster_token(&self) -> Result<String> {
        snapshot_roster_token(
            self.hosts
                .iter()
                .map(|host| (host.pane_id, host.endpoint.as_str())),
        )
    }

    pub fn collect_blocking(
        self,
        timeout: Duration,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<report::Report> {
        crate::ssh::NETWORK.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH group Health collection canceled"),
                result = self.collect(timeout) => result,
            }
        })
    }

    pub async fn collect(self, timeout: Duration) -> Result<report::Report> {
        let started_at = Local::now().fixed_offset();
        let deadline = Instant::now() + timeout;
        let mut rows = Vec::with_capacity(self.hosts.len());
        let mut targets = Vec::new();
        let mut readings = BTreeMap::new();
        for SnapshotHost {
            pane_id,
            name,
            profile,
            endpoint,
            source,
        } in self.hosts
        {
            match source {
                Ok(source) => targets.push((pane_id, source)),
                Err(error) => {
                    readings.insert(pane_id, Err(error));
                }
            }
            rows.push((pane_id, name, profile, endpoint));
        }
        readings.extend(collect_with(targets, Some(deadline), read_health).await?);
        let hosts = rows
            .into_iter()
            .map(|(pane_id, name, profile, endpoint)| {
                let reading = readings
                    .remove(&pane_id)
                    .context("A group Health reading is missing")?;
                Ok(report::Host::new(
                    pane_id,
                    &name,
                    profile.as_deref(),
                    &endpoint,
                    reading.as_ref().map_err(String::as_str),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(report::Report::new(
            &self.label,
            started_at,
            Local::now().fixed_offset(),
            report::Sort::Roster,
            hosts,
        ))
    }
}

/// Collect two bounded samples per host on the existing authenticated connections.
pub fn check_blocking(
    targets: Vec<(u64, Target)>,
    cancel: oneshot::Receiver<()>,
) -> Result<Results> {
    check_with(targets, cancel, read_health)
}

fn check_with<T, F>(
    targets: Vec<(u64, Target)>,
    mut cancel: oneshot::Receiver<()>,
    probe: fn(Target) -> F,
) -> Result<Results<T>>
where
    T: Send + 'static,
    F: Future<Output = Result<T>> + Send + 'static,
{
    crate::ssh::NETWORK.block_on(async move {
        tokio::select! {
            biased;
            _ = &mut cancel => bail!("SSH group health check canceled"),
            result = collect_with(targets, None, probe) => result,
        }
    })
}

async fn read_health(target: Target) -> Result<Reading> {
    Ok(target
        .collect_report(ProcessScope::None)
        .await?
        .group_reading())
}

async fn collect_with<T, F>(
    targets: Vec<(u64, Target)>,
    deadline: Option<Instant>,
    probe: fn(Target) -> F,
) -> Result<Results<T>>
where
    T: Send + 'static,
    F: Future<Output = Result<T>> + Send + 'static,
{
    let mut pending = targets.into_iter();
    let mut checked = Vec::with_capacity(pending.len());
    let mut workers = JoinSet::new();
    loop {
        while workers.len() < MAX_CONCURRENT_HOSTS
            && let Some((pane, target)) = pending.next()
        {
            workers.spawn(async move {
                let probe = async { probe(target).await.map_err(|error| format!("{error:#}")) };
                let reading = match deadline {
                    Some(deadline) if Instant::now() >= deadline => Err(TIMEOUT_ERROR.into()),
                    Some(deadline) => timeout_at(deadline, probe)
                        .await
                        .unwrap_or_else(|_| Err(TIMEOUT_ERROR.into())),
                    None => probe.await,
                };
                (pane, reading)
            });
        }
        let Some(result) = workers.join_next().await else {
            return Ok(checked);
        };
        checked.push(result.context("SSH group health worker stopped")?);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_durations_keep_seconds_and_do_not_wrap_at_day_boundaries() {
        assert_eq!(uptime_duration(0), "0s");
        assert_eq!(uptime_duration(12), "12s");
        assert_eq!(uptime_duration(60), "1m 00s");
        assert_eq!(uptime_duration(3601), "1h 00m 01s");
        assert_eq!(uptime_duration(86400 * 7 + 62), "7d 00h 01m 02s");
    }

    #[test]
    fn no_usable_blocks_has_no_invented_percentage() {
        let space = Space {
            total: 512,
            used: 0,
            available: 0,
        };
        assert_eq!(root_space_caption(Some(space)), "Root (/) 0 B available");
    }

    #[test]
    fn snapshot_roster_token_tracks_panes_and_destinations_but_not_order_or_labels() {
        let host = |pane_id: u64, endpoint: &str| SnapshotHost {
            pane_id,
            name: format!("Host {pane_id}"),
            profile: None,
            endpoint: endpoint.into(),
            source: Err("disconnected".into()),
        };
        let mut plan = SnapshotPlan {
            label: "Fleet".into(),
            hosts: vec![host(1, "ops@east:22"), host(2, "ops@west:22")],
        };
        let token = plan.roster_token().unwrap();
        let rollout = plan.rollout_roster_digest().unwrap();
        plan.hosts.reverse();
        plan.hosts[0].name = "Renamed".into();
        assert_eq!(plan.roster_token().unwrap(), token);
        assert_eq!(plan.rollout_roster_digest().unwrap(), rollout);

        plan.hosts[0].endpoint = "ops@south:22".into();
        assert_ne!(plan.roster_token().unwrap(), token);
        assert_ne!(plan.rollout_roster_digest().unwrap(), rollout);
        plan.hosts[0] = host(3, "ops@WEST:22");
        assert_ne!(plan.roster_token().unwrap(), token);
        assert_eq!(plan.rollout_roster_digest().unwrap(), rollout);
        plan.hosts[0].endpoint = "ops@EAST:22".into();
        assert!(plan.rollout_roster_digest().is_err());
        plan.hosts.pop();
        assert_ne!(plan.roster_token().unwrap(), token);
    }
}
