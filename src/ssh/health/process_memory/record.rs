use super::{Target, history::History};
use crate::ssh::health::{HISTORY_INTERVAL, ProcessRecordingEnd, validate_record_duration};
use anyhow::{Context, Result, bail, ensure};
use std::num::NonZeroU32;
use tokio::{
    sync::oneshot,
    time::{self, Instant},
};

impl Target {
    pub fn record_process_memory_blocking(
        self,
        pid: NonZeroU32,
        start_ticks: u64,
        seconds: u64,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<History> {
        crate::ssh::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("Process memory recording canceled"),
                result = self.record_process_memory_history(pid, start_ticks, seconds) => result,
            }
        })
    }

    pub(crate) async fn record_process_memory_history(
        &self,
        pid: NonZeroU32,
        start_ticks: u64,
        seconds: u64,
    ) -> Result<History> {
        validate_record_duration(seconds)?;
        let _recording = self.link.try_lock_health_recording()?;
        let mut lease = self.lease.clone();
        let slots = (seconds / HISTORY_INTERVAL.as_secs() + 1) as u32;
        let mut buckets = Vec::with_capacity(slots as usize);
        let mut termination = None;
        let start = Instant::now();
        for index in 0..slots {
            let scheduled = start + HISTORY_INTERVAL * index;
            tokio::select! {
                biased;
                _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
                _ = time::sleep_until(scheduled) => {}
            }
            let deadline = scheduled + HISTORY_INTERVAL;
            if Instant::now() >= deadline {
                buckets.push(None);
                continue;
            }
            let bucket = match time::timeout_at(
                deadline,
                self.collect_process_memory_report(pid, start_ticks),
            )
            .await
            {
                Ok(Ok(report)) => Some(report),
                Ok(Err(error)) => {
                    if let Some(end) = ProcessRecordingEnd::from_error(&error, index)
                        && buckets.iter().any(Option::is_some)
                    {
                        termination = Some(end);
                        buckets.resize_with(slots as usize, || None);
                        break;
                    }
                    return Err(error).with_context(|| {
                        format!("Collecting process memory sample {}", index + 1)
                    });
                }
                Err(_) => None,
            };
            buckets.push(bucket);
        }
        ensure!(
            matches!(lease.has_changed(), Ok(false)),
            "The selected SSH connection closed or changed"
        );
        History::new(seconds, buckets, termination)
    }
}
