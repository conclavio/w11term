use super::{HISTORY_INTERVAL, triage::RemoteDiagnosticExit};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProcessRecordingEnd {
    /// Zero-based index of the first scheduled sample that found the process gone.
    pub sample_index: u32,
    pub reason: ProcessRecordingEndReason,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessRecordingEndReason {
    NoLongerVisible,
    PidReused,
}

impl ProcessRecordingEnd {
    pub fn label(&self) -> String {
        let reason = match self.reason {
            ProcessRecordingEndReason::NoLongerVisible => {
                "The selected process was no longer visible"
            }
            ProcessRecordingEndReason::PidReused => "The PID belonged to a different process",
        };
        let seconds = u64::from(self.sample_index) * HISTORY_INTERVAL.as_secs();
        format!("Recording ended at the {seconds} s sample · {reason}")
    }

    pub(crate) fn from_error(error: &anyhow::Error, sample_index: u32) -> Option<Self> {
        let status = error.downcast_ref::<RemoteDiagnosticExit>()?.status?;
        let reason = match status {
            // Reserved by health-process-identity.sh.
            81 => ProcessRecordingEndReason::NoLongerVisible,
            82 => ProcessRecordingEndReason::PidReused,
            _ => return None,
        };
        Some(Self {
            sample_index,
            reason,
        })
    }

    pub(crate) fn validate<T>(&self, buckets: &[Option<T>]) -> Result<()> {
        let index = self.sample_index as usize;
        ensure!(
            index < buckets.len()
                && buckets[..index].iter().any(Option::is_some)
                && buckets[index..].iter().all(Option::is_none),
            "Invalid process recording termination index or samples"
        );
        Ok(())
    }
}
