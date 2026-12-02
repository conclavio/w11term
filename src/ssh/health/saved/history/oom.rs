use super::{Reading, SavedHistory};
use crate::ssh::health::saved::Outcome;
use chrono::SecondsFormat;
use serde::Serialize;
use std::io::{self, Write};

#[derive(Serialize)]
pub struct Report<'a> {
    kind: &'static str,
    schema_version: u8,
    endpoint: String,
    boot_id: Option<&'a str>,
    first_sample: Option<Sample>,
    last_sample: Option<Sample>,
    maximum_kills: u64,
    observed_kills: Option<u64>,
    pub outcome: Outcome,
    reason: Option<MissingEvidence>,
}

#[derive(Serialize)]
struct Sample {
    sampled_at: String,
    oom_kills_since_boot: Option<u64>,
}

impl From<&Reading> for Sample {
    fn from(reading: &Reading) -> Self {
        Self {
            sampled_at: reading
                .sampled_at
                .to_rfc3339_opts(SecondsFormat::Millis, false),
            oom_kills_since_boot: reading.oom_kills_since_boot,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum MissingEvidence {
    StaleHistory,
    MissingBootId,
    InsufficientSamples,
    MissingBoundaryCounter,
    InvalidSampleOrder,
    CounterRegressed,
}

impl<'a> Report<'a> {
    pub fn new(history: &'a SavedHistory, maximum_kills: u64) -> Self {
        let (observed_kills, outcome, reason) = match count(history) {
            Ok(kills) if kills > maximum_kills => (Some(kills), Outcome::Exceeded, None),
            Ok(kills) => (Some(kills), Outcome::Passed, None),
            Err(reason) => (None, Outcome::Inconclusive, Some(reason)),
        };
        Self {
            kind: "w11term-ssh-health-oom-check",
            schema_version: 1,
            endpoint: history.endpoint_label(),
            boot_id: history.boot_id.as_deref(),
            first_sample: history.measured.first().map(Sample::from),
            last_sample: history.measured.last().map(Sample::from),
            maximum_kills,
            observed_kills,
            outcome,
            reason,
        }
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self).map_err(io::Error::other)?;
        output.write_all(b"\n")
    }
}

fn count(history: &SavedHistory) -> Result<u64, MissingEvidence> {
    if history.stale {
        return Err(MissingEvidence::StaleHistory);
    }
    if history.boot_id.is_none() {
        return Err(MissingEvidence::MissingBootId);
    }
    let [first, .., last] = history.measured.as_slice() else {
        return Err(MissingEvidence::InsufficientSamples);
    };
    let (Some(first), Some(last)) = (first.oom_kills_since_boot, last.oom_kills_since_boot) else {
        return Err(MissingEvidence::MissingBoundaryCounter);
    };
    if !history
        .measured
        .iter()
        .map(|sample| sample.sampled_at)
        .is_sorted_by(|before, after| before < after)
    {
        return Err(MissingEvidence::InvalidSampleOrder);
    }
    // A cumulative counter on the same boot can cover gaps between the endpoints.
    if !history
        .measured
        .iter()
        .filter_map(|sample| sample.oom_kills_since_boot)
        .is_sorted()
    {
        return Err(MissingEvidence::CounterRegressed);
    }
    Ok(last - first)
}
