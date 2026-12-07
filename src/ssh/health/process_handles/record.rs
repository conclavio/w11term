use super::{
    COUNT_MAX_RESPONSE, DEADLINE, DescriptorHistory, DescriptorObservation, MAX_HANDLES,
    MAX_RESPONSE, Target, handle_command, parse,
    saved::{Endpoint, Report, Snapshot},
};
use crate::ssh::health::{
    HISTORY_INTERVAL, HISTORY_SLOTS, ProcessRecordingEnd, record::sample_recording_slot,
    validate_record_duration,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::Local;
use std::{num::NonZeroU32, sync::Arc};
use tokio::time::{self, Instant};

impl Target {
    pub(crate) async fn record_descriptor_history(
        &self,
        pid: NonZeroU32,
        start_time_ticks: u64,
        seconds: u64,
    ) -> Result<Report> {
        validate_record_duration(seconds)?;
        let _recording = self.link.try_lock_health_recording()?;
        let mut lease = self.lease.clone();
        let mut history = DescriptorHistory::default();
        let mut last_snapshot = None;
        let slots = (seconds / HISTORY_INTERVAL.as_secs()) as usize + 1;
        let start = Instant::now();
        for index in 0..slots {
            let scheduled = start + HISTORY_INTERVAL * index as u32;
            tokio::select! {
                biased;
                _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
                _ = time::sleep_until(scheduled) => {}
            }
            let is_final = index + 1 == slots;
            let (detail_rows, response_limit) = if is_final {
                (MAX_HANDLES, MAX_RESPONSE)
            } else {
                (0, COUNT_MAX_RESPONSE)
            };
            let command = handle_command(pid, start_time_ticks, detail_rows);
            // The final sample requests descriptor details as well as the count.
            // Give it the full read budget because no next slot is waiting.
            let slot_budget = if is_final { DEADLINE } else { HISTORY_INTERVAL };
            let response = sample_recording_slot(
                scheduled + slot_budget,
                self.read_on_connection(
                    "SSH descriptor recording",
                    command,
                    DEADLINE,
                    response_limit,
                    false,
                ),
            )
            .await;
            let response = match response {
                Ok(Some(response)) => response,
                Ok(None) => continue,
                Err(error) => {
                    if let Some(termination) = ProcessRecordingEnd::from_error(&error, index as u32)
                        && last_snapshot.is_some()
                    {
                        history.finish_early(termination)?;
                        break;
                    }
                    return Err(error);
                }
            };
            let handles = parse(&response)?;
            ensure!(
                is_final || handles.entries.is_empty(),
                "Unexpected process handle details in count response"
            );
            if let Some(known) = &history.boot_id {
                ensure!(
                    handles.boot_id.as_ref() == Some(known),
                    "The Linux boot identity changed or is unavailable"
                );
            }
            history.boot_id.clone_from(&handles.boot_id);
            let usage = handles.usage.context("Missing open descriptor count")?;
            let observed_at = Local::now().fixed_offset();
            history.buckets[HISTORY_SLOTS - slots + index] =
                Some(DescriptorObservation::new(observed_at, usage));
            last_snapshot = Some((observed_at, handles));
        }
        ensure!(
            matches!(lease.has_changed(), Ok(false)),
            "The selected SSH connection closed or changed"
        );
        let (observed_at, handles) = last_snapshot.context("No descriptor sample was collected")?;
        history.anchor_latest()?;
        let current = Snapshot {
            observed_at,
            handles: Arc::new(handles),
            descriptor_history: Some(Arc::new(history)),
        };
        let (host, user, port, _) = self.link.verified_endpoint();
        Ok(Report {
            endpoint: Endpoint {
                host: host.into(),
                user: user.into(),
                port,
            },
            pid,
            start_time_ticks,
            current,
            baseline: None,
        })
    }
}
