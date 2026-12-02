use super::{Reading, SavedHistory};
use crate::ssh::health::saved::Outcome;
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::Serialize;
use std::io::{self, Write};

#[derive(Serialize)]
pub struct Report {
    kind: &'static str,
    schema_version: u8,
    endpoint: String,
    boot_id: Option<String>,
    first_sample: Option<Sample>,
    last_sample: Option<Sample>,
    maximum_kills: u64,
    pub observed_kills: Option<u64>,
    pub outcome: Outcome,
    pub reason: Option<MissingEvidence>,
}

#[derive(Clone, Copy, Serialize)]
pub struct Sample {
    #[serde(serialize_with = "write_timestamp")]
    pub sampled_at: DateTime<FixedOffset>,
    pub oom_kills_since_boot: Option<u64>,
}

fn write_timestamp<S>(time: &DateTime<FixedOffset>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(&time.to_rfc3339_opts(SecondsFormat::Millis, false))
}

impl From<&Reading> for Sample {
    fn from(reading: &Reading) -> Self {
        Self {
            sampled_at: reading.sampled_at,
            oom_kills_since_boot: reading.oom_kills_since_boot,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MissingEvidence {
    StaleHistory,
    MissingBootId,
    InsufficientSamples,
    MissingBoundaryCounter,
    InvalidSampleOrder,
    CounterRegressed,
}

impl MissingEvidence {
    pub fn explanation(self) -> &'static str {
        match self {
            Self::StaleHistory => "The history ends with a stale sample.",
            Self::MissingBootId => "The history has no Linux boot ID.",
            Self::InsufficientSamples => "At least two samples are needed.",
            Self::MissingBoundaryCounter => "The first or last sample has no OOM counter.",
            Self::InvalidSampleOrder => "The sample times are out of order.",
            Self::CounterRegressed => "The OOM counter decreased during the history.",
        }
    }
}

pub struct Evidence {
    endpoint: String,
    boot_id: Option<String>,
    first_sample: Option<Sample>,
    last_sample: Option<Sample>,
    counted: Result<u64, MissingEvidence>,
}

impl Evidence {
    pub fn new(
        endpoint: String,
        boot_id: Option<&str>,
        stale: bool,
        samples: impl IntoIterator<Item = Sample>,
    ) -> Self {
        let samples = samples.into_iter().collect::<Vec<_>>();
        Self {
            endpoint,
            first_sample: samples.first().copied(),
            last_sample: samples.last().copied(),
            counted: count(stale, boot_id.is_some(), &samples),
            boot_id: boot_id.map(str::to_owned),
        }
    }

    pub fn span(&self) -> Option<[DateTime<FixedOffset>; 2]> {
        let (first, last) = (self.first_sample?.sampled_at, self.last_sample?.sampled_at);
        (first < last).then_some([first, last])
    }

    pub fn check(&self, maximum_kills: u64) -> Report {
        let (observed_kills, outcome, reason) = match self.counted {
            Ok(kills) if kills > maximum_kills => (Some(kills), Outcome::Exceeded, None),
            Ok(kills) => (Some(kills), Outcome::Passed, None),
            Err(reason) => (None, Outcome::Inconclusive, Some(reason)),
        };
        Report {
            kind: "w11term-ssh-health-oom-check",
            schema_version: 1,
            endpoint: self.endpoint.clone(),
            boot_id: self.boot_id.clone(),
            first_sample: self.first_sample,
            last_sample: self.last_sample,
            maximum_kills,
            observed_kills,
            outcome,
            reason,
        }
    }
}

impl Report {
    pub fn new(history: &SavedHistory, maximum_kills: u64) -> Self {
        Evidence::new(
            history.endpoint_label(),
            history.boot_id.as_deref(),
            history.stale,
            history.measured.iter().map(Sample::from),
        )
        .check(maximum_kills)
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self).map_err(io::Error::other)?;
        output.write_all(b"\n")
    }
}

fn count(stale: bool, known_boot: bool, samples: &[Sample]) -> Result<u64, MissingEvidence> {
    if stale {
        return Err(MissingEvidence::StaleHistory);
    }
    if !known_boot {
        return Err(MissingEvidence::MissingBootId);
    }
    let [first, .., last] = samples else {
        return Err(MissingEvidence::InsufficientSamples);
    };
    let (Some(first), Some(last)) = (first.oom_kills_since_boot, last.oom_kills_since_boot) else {
        return Err(MissingEvidence::MissingBoundaryCounter);
    };
    if !samples
        .iter()
        .map(|sample| sample.sampled_at)
        .is_sorted_by(|before, after| before < after)
    {
        return Err(MissingEvidence::InvalidSampleOrder);
    }
    // A cumulative counter on the same boot can cover gaps between the endpoints.
    if !samples
        .iter()
        .filter_map(|sample| sample.oom_kills_since_boot)
        .is_sorted()
    {
        return Err(MissingEvidence::CounterRegressed);
    }
    Ok(last - first)
}
