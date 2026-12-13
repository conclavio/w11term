use super::{DescriptorUsage, validate_boot_id};
use crate::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS, ProcessRecordingEnd};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
pub struct DescriptorHistory {
    pub boot_id: Option<String>,
    bucket_seconds: u64,
    pub buckets: [Option<DescriptorObservation>; HISTORY_SLOTS],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination: Option<ProcessRecordingEnd>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct DescriptorObservation {
    pub sampled_at: String,
    pub usage: DescriptorUsage,
}

impl Default for DescriptorHistory {
    fn default() -> Self {
        Self {
            boot_id: None,
            bucket_seconds: HISTORY_INTERVAL.as_secs(),
            buckets: std::array::from_fn(|_| None),
            termination: None,
        }
    }
}

impl DescriptorHistory {
    pub fn latest(&self) -> Option<&DescriptorObservation> {
        self.buckets.last().and_then(Option::as_ref)
    }

    pub fn complete_counts(&self) -> [Option<u64>; HISTORY_SLOTS] {
        std::array::from_fn(|index| {
            let observation = self.buckets[index].as_ref()?;
            observation
                .usage
                .complete
                .then_some(observation.usage.count.into())
        })
    }

    pub(super) fn finish_early(&mut self, termination: ProcessRecordingEnd) -> Result<()> {
        self.anchor_latest()?;
        self.termination = Some(termination);
        Ok(())
    }

    pub(super) fn anchor_latest(&mut self) -> Result<()> {
        let latest = self
            .buckets
            .iter()
            .rposition(Option::is_some)
            .context("No descriptor sample was collected")?;
        // Move the unused tail ahead of the recorded buckets so latest() still
        // identifies the last measured count and the recorded gaps stay intact.
        self.buckets.rotate_right(HISTORY_SLOTS - 1 - latest);
        Ok(())
    }

    pub(super) fn validate(&self, snapshot_boot_id: Option<&str>) -> Result<()> {
        ensure!(
            self.bucket_seconds == HISTORY_INTERVAL.as_secs() && self.latest().is_some(),
            "Invalid descriptor history intervals"
        );
        if let Some(boot_id) = &self.boot_id {
            validate_boot_id(boot_id)?;
            ensure!(
                snapshot_boot_id.is_none_or(|snapshot| snapshot == boot_id),
                "The descriptor history is from a different Linux boot than its snapshot"
            );
        }
        for observation in self.buckets.iter().flatten() {
            observation.sample_time()?;
            observation.usage.validate_count()?;
        }
        if let Some(termination) = self.termination {
            let failed_sample = termination.sample_index as usize;
            let earliest = self
                .buckets
                .iter()
                .position(Option::is_some)
                .context("Missing samples in the ended descriptor history")?;
            ensure!(
                (HISTORY_SLOTS - earliest..HISTORY_SLOTS).contains(&failed_sample),
                "Invalid early termination sample in descriptor history"
            );
            ensure!(
                snapshot_boot_id == self.boot_id.as_deref(),
                "The ended descriptor history and snapshot have different Linux boot identities"
            );
        }
        Ok(())
    }
}

impl DescriptorObservation {
    pub fn new(sampled_at: DateTime<FixedOffset>, usage: DescriptorUsage) -> Self {
        Self {
            sampled_at: sampled_at.to_rfc3339_opts(SecondsFormat::Millis, false),
            usage,
        }
    }

    pub fn sample_time(&self) -> Result<DateTime<FixedOffset>> {
        DateTime::parse_from_rfc3339(&self.sampled_at)
            .context("Invalid descriptor history sample time")
    }
}
