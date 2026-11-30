use super::{DescriptorUsage, validate_boot_id};
use crate::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
pub struct DescriptorHistory {
    pub boot_id: Option<String>,
    bucket_seconds: u64,
    pub buckets: [Option<DescriptorObservation>; HISTORY_SLOTS],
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
