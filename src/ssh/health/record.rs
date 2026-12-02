use super::{OomIncrease, ProcessScope, Snapshot, Target};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, Local};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::oneshot,
    time::{self, Instant as TokioInstant},
};

pub const HISTORY_INTERVAL: Duration = Duration::from_secs(5);
pub const HISTORY_SLOTS: usize = 24;
pub const RECORD_MAX_SECONDS: u64 = HISTORY_INTERVAL.as_secs() * (HISTORY_SLOTS as u64 - 1);

pub fn validate_record_duration(seconds: u64) -> Result<()> {
    ensure!(
        (HISTORY_INTERVAL.as_secs()..=RECORD_MAX_SECONDS).contains(&seconds)
            && seconds.is_multiple_of(HISTORY_INTERVAL.as_secs()),
        "SSH Health recording requires a multiple of 5 seconds from 5 through 115"
    );
    Ok(())
}

#[derive(Debug)]
pub struct Recording {
    pub host: String,
    pub user: String,
    pub port: u16,
    pub start: Instant,
    pub samples: Vec<Option<RecordedSample>>,
}

#[derive(Debug)]
pub struct RecordedSample {
    pub snapshot: Arc<Snapshot>,
    pub timestamp: DateTime<FixedOffset>,
    pub oom_increase: Option<OomIncrease>,
    started_at: DateTime<FixedOffset>,
}

impl Target {
    /// Record on the existing SSH transport until the duration ends or the caller cancels.
    pub fn record_blocking(
        self,
        seconds: u64,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Recording> {
        super::super::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH Health recording canceled"),
                result = self.record(seconds) => result,
            }
        })
    }

    pub(crate) async fn record(&self, seconds: u64) -> Result<Recording> {
        validate_record_duration(seconds)?;
        let _recording = self.link.try_lock_health_recording()?;
        let slots = seconds / HISTORY_INTERVAL.as_secs() + 1;
        let start = TokioInstant::now();
        let mut lease = self.lease.clone();
        let mut samples: Vec<Option<RecordedSample>> = Vec::with_capacity(slots as usize);
        for index in 0..slots as u32 {
            let scheduled = start + HISTORY_INTERVAL * index;
            if index != 0 {
                tokio::select! {
                    biased;
                    _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
                    _ = time::sleep_until(scheduled) => {}
                }
            }
            if TokioInstant::now() >= scheduled + HISTORY_INTERVAL {
                samples.push(None);
                continue;
            }
            let started_at = Local::now().fixed_offset();
            let result = self.sample(ProcessScope::None).await;
            if !matches!(lease.has_changed(), Ok(false)) {
                bail!("The selected SSH connection closed or changed");
            }
            let sample = match result {
                Ok(snapshot) => {
                    let previous = samples.iter().rev().find_map(Option::as_ref);
                    ensure!(
                        previous.is_none_or(|prior| {
                            let changed_boot = snapshot
                                .boot_id
                                .as_ref()
                                .zip(prior.snapshot.boot_id.as_ref())
                                .is_some_and(|(current, before)| current != before);
                            !changed_boot
                                && snapshot.uptime_seconds >= prior.snapshot.uptime_seconds
                        }),
                        "The remote system restarted during the SSH Health recording"
                    );
                    let timestamp = Local::now().fixed_offset();
                    let oom_increase = previous.and_then(|prior| {
                        OomIncrease::observe(
                            snapshot.oom_kill_delta(&prior.snapshot),
                            [prior.started_at, prior.timestamp],
                            [started_at, timestamp],
                        )
                    });
                    Some(RecordedSample {
                        snapshot: Arc::new(snapshot),
                        timestamp,
                        oom_increase,
                        started_at,
                    })
                }
                Err(error) if index == 0 => {
                    return Err(error).context("Taking the first SSH Health recording sample");
                }
                Err(_) => None,
            };
            samples.push(sample);
        }
        if !matches!(lease.has_changed(), Ok(false)) {
            bail!("The selected SSH connection closed or changed");
        }
        let (host, user, port, _) = self.link.verified_endpoint();
        Ok(Recording {
            host: host.into(),
            user: user.into(),
            port,
            start: start.into_std(),
            samples,
        })
    }
}
