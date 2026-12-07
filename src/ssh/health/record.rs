use super::{OomIncrease, ProcessScope, Snapshot, Target, is_health_timeout};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, Local};
use std::{
    future::Future,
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

/// Keep the recording on its own schedule even when an interactive read would
/// wait longer for the shared Health channel.
pub(super) async fn sample_recording_slot<T>(
    deadline: TokioInstant,
    probe: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    if TokioInstant::now() >= deadline {
        return Ok(None);
    }
    match time::timeout_at(deadline, probe).await {
        Ok(Ok(sample)) => Ok(Some(sample)),
        Ok(Err(error)) if !is_health_timeout(&error) => Err(error),
        Ok(Err(_)) | Err(_) => Ok(None),
    }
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
            let started_at = Local::now().fixed_offset();
            let result = sample_recording_slot(
                scheduled + HISTORY_INTERVAL,
                self.sample(ProcessScope::None),
            )
            .await;
            if !matches!(lease.has_changed(), Ok(false)) {
                bail!("The selected SSH connection closed or changed");
            }
            let sample = match result {
                Ok(Some(snapshot)) => {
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
                Err(error) if samples.iter().all(Option::is_none) => {
                    return Err(error).context("Taking the first SSH Health recording sample");
                }
                Ok(None) | Err(_) => None,
            };
            samples.push(sample);
        }
        if !matches!(lease.has_changed(), Ok(false)) {
            bail!("The selected SSH connection closed or changed");
        }
        ensure!(
            samples.iter().any(Option::is_some),
            "No SSH Health recording sample was collected"
        );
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

#[cfg(test)]
mod tests {
    use super::{HISTORY_INTERVAL, TokioInstant, sample_recording_slot, time};
    use crate::ssh::health::HealthTimeout;

    #[tokio::test(start_paused = true)]
    async fn expired_recording_slots_leave_gaps_and_release_the_next_slot() {
        let start = TokioInstant::now();
        let first = sample_recording_slot(start + HISTORY_INTERVAL, async { Ok(1) })
            .await
            .unwrap();
        time::sleep_until(start + HISTORY_INTERVAL).await;
        let middle = sample_recording_slot(start + HISTORY_INTERVAL * 2, std::future::pending())
            .await
            .unwrap();
        assert_eq!(TokioInstant::now(), start + HISTORY_INTERVAL * 2);
        let expired = sample_recording_slot(start + HISTORY_INTERVAL * 2, async {
            panic!("an expired slot must not start another SSH read")
        })
        .await
        .unwrap();
        let last = sample_recording_slot(start + HISTORY_INTERVAL * 3, async { Ok(3) })
            .await
            .unwrap();
        assert_eq!(
            [first, middle, expired, last],
            [Some(1), None, None, Some(3)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn recording_slots_distinguish_health_timeouts_from_hard_errors() {
        let deadline = TokioInstant::now() + HISTORY_INTERVAL;
        for timeout in [HealthTimeout::Queue, HealthTimeout::Probe("SSH Health")] {
            let sample = sample_recording_slot::<()>(deadline, async {
                Err(anyhow::anyhow!("elapsed deadline").context(timeout))
            })
            .await
            .unwrap();
            assert!(sample.is_none());
        }

        let error = sample_recording_slot::<()>(deadline, async {
            anyhow::bail!("The remote system restarted")
        })
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), "The remote system restarted");
    }
}
