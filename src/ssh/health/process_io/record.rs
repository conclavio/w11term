use super::{
    StorageSample, Target,
    history::{Observation, Report, Status},
};
use crate::ssh::health::{
    HISTORY_INTERVAL, HISTORY_SLOTS, ProcessRecordingEnd, record::sample_recording_slot,
    validate_record_duration,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::Local;
use std::num::NonZeroU32;
use tokio::{
    sync::oneshot,
    time::{self, Instant},
};

impl Target {
    pub fn record_process_storage_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        seconds: u64,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Report> {
        crate::ssh::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("Process storage recording canceled"),
                result = self.record_process_storage_history(pid, started, seconds) => result,
            }
        })
    }

    pub(crate) async fn record_process_storage_history(
        &self,
        pid: NonZeroU32,
        started: u64,
        seconds: u64,
    ) -> Result<Report> {
        validate_record_duration(seconds)?;
        let _recording = self.link.try_lock_health_recording()?;
        let mut lease = self.lease.clone();
        let mut buckets = std::array::from_fn(|_| None);
        let slots = (seconds / HISTORY_INTERVAL.as_secs()) as usize + 1;
        let start = Instant::now();
        let mut previous: Option<StorageSample> = None;
        let mut termination = None;
        let mut measured = false;
        for (index, bucket) in buckets[HISTORY_SLOTS - slots..].iter_mut().enumerate() {
            let scheduled = start + HISTORY_INTERVAL * index as u32;
            tokio::select! {
                biased;
                _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
                _ = time::sleep_until(scheduled) => {}
            }
            let sample = match sample_recording_slot(
                scheduled + HISTORY_INTERVAL,
                self.process_storage_sample(pid, started),
            )
            .await
            {
                Ok(Some(sample)) => sample,
                Ok(None) => {
                    previous = None;
                    continue;
                }
                Err(error) => {
                    if let Some(end) = ProcessRecordingEnd::from_error(&error, index as u32)
                        && measured
                    {
                        termination = Some(end);
                        break;
                    }
                    return Err(error).with_context(|| {
                        format!("Collecting process storage sample {}", index + 1)
                    });
                }
            };
            *bucket = previous
                .as_ref()
                .and_then(|before| sample.rates_since(before))
                .filter(|rates| rates.read.is_some() || rates.write.is_some())
                .map(|rates| Observation::new(Local::now().fixed_offset(), rates));
            measured |= bucket.is_some();
            previous = Some(sample);
        }
        ensure!(
            matches!(lease.has_changed(), Ok(false)),
            "The selected SSH connection closed or changed"
        );
        ensure!(
            measured,
            "No comparable process storage I/O rates were recorded"
        );
        if let Some(end) = termination {
            // Keep the last chart bucket at the actual end of the recording.
            let elapsed_slots = end.sample_index as usize + 1;
            buckets.rotate_right(slots - elapsed_slots);
        }
        let (host, user, port, _) = self.link.verified_endpoint();
        let mut report = Report::new(
            (host, user, port),
            (pid, started),
            Local::now().fixed_offset(),
            Status::Stopped,
            buckets,
        );
        report.recording_seconds = Some(seconds);
        report.termination = termination;
        Ok(report)
    }
}
