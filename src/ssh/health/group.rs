use super::{ProcessScope, Target};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, FixedOffset};
use tokio::{sync::oneshot, task::JoinSet};

pub mod comparison;
pub mod report;

const MAX_CONCURRENT_HOSTS: usize = 4;

#[derive(Debug)]
pub struct Reading {
    pub cpu_percent: Option<u8>,
    pub memory_used: u64,
    pub memory_total: u64,
    pub load_one_minute: f64,
    pub sampled_at: DateTime<FixedOffset>,
}

pub type Results = Vec<(u64, Result<Reading, String>)>;

/// Collect two bounded samples per host on the existing authenticated connections.
pub fn check_blocking(
    targets: Vec<(u64, Target)>,
    mut cancel: oneshot::Receiver<()>,
) -> Result<Results> {
    crate::ssh::NETWORK.block_on(async move {
        let mut pending = targets.into_iter();
        let mut checked = Vec::with_capacity(pending.len());
        let mut workers = JoinSet::new();
        loop {
            while workers.len() < MAX_CONCURRENT_HOSTS && let Some((pane, target)) = pending.next() {
                workers.spawn(async move {
                    let reading = target.collect_report(ProcessScope::None).await
                        .map(|report| report.group_reading())
                        .map_err(|error| format!("{error:#}"));
                    (pane, reading)
                });
            }
            if workers.is_empty() {
                return Ok(checked);
            }
            let result = tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH group health check canceled"),
                result = workers.join_next() => result.context("SSH group health worker disappeared")?,
            };
            checked.push(result.context("SSH group health worker stopped")?);
        }
    })
}
