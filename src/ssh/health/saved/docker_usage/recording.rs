use super::{
    Budget, Endpoint, MAX_BYTES, Report, Row, Scope, Sort, read_bounded, validate_identity,
    validate_rows,
};
use crate::ssh::health::saved::Outcome;
use crate::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS, validate_record_duration};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    path::Path,
};

mod archive;
mod check;
mod comparison;
mod peak_evidence;
pub(in crate::ssh::health::saved) use archive::{ARCHIVE_KIND, MAX_ARCHIVE_BYTES};
pub use archive::{
    Archive as RecordingArchive, RecordingArchiveGate, View as RecordingArchiveView,
};
pub use check::PeakCheckReport;
pub use comparison::{
    Comparison as RecordingComparison, Direction as RecordingChangeDirection,
    MatchKind as RecordingMatchKind, Options as RecordingComparisonOptions,
    Row as RecordingComparisonRow,
};
pub use comparison::{PeakRegressionReason, PeakRegressionReport};
pub use peak_evidence::{DockerPeakEvidencePlan, DockerPeakEvidenceSample};

pub(in crate::ssh::health::saved) const KIND: &str = "w11term-docker-usage-recording";
pub(in crate::ssh::health::saved) const MAX_RECORDING_BYTES: u64 =
    MAX_BYTES * HISTORY_SLOTS as u64 + 64 * 1024;
const TOO_LARGE: &str = "Docker usage recording exceeds its maximum size";

/// Check live or archived regression budgets before evaluating a recording.
pub fn validate_recording_budgets(budgets: &[Budget]) -> Result<()> {
    ensure!(
        (1..=Sort::OPTIONS.len()).contains(&budgets.len()),
        "Specify one to three Docker recording budgets"
    );
    for (index, budget) in budgets.iter().enumerate() {
        ensure!(
            !budgets[..index]
                .iter()
                .any(|before| before.metric == budget.metric),
            "Specify each Docker recording budget metric only once"
        );
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
pub struct Recording {
    kind: String,
    schema_version: u8,
    endpoint: Endpoint,
    pub(crate) scope: Scope,
    sort: Sort,
    started_at: String,
    duration_seconds: u64,
    interval_seconds: u64,
    samples: Vec<Slot>,
}

#[derive(Deserialize, Serialize)]
pub struct Slot {
    pub offset_seconds: u64,
    #[serde(flatten)]
    pub sample: Sample,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum Sample {
    Captured {
        sampled_at: String,
        containers: Vec<Row>,
    },
    Gap {
        reason: GapReason,
    },
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GapReason {
    MissedInterval,
    CaptureFailed,
}

impl Recording {
    pub(crate) fn new(
        endpoint: Endpoint,
        scope: Scope,
        sort: Sort,
        started_at: DateTime<FixedOffset>,
        duration_seconds: u64,
    ) -> Self {
        Self {
            kind: KIND.into(),
            schema_version: 1,
            endpoint,
            scope,
            sort,
            started_at: started_at.to_rfc3339_opts(SecondsFormat::Millis, false),
            duration_seconds,
            interval_seconds: HISTORY_INTERVAL.as_secs(),
            samples: Vec::new(),
        }
    }

    pub(crate) fn push_capture(&mut self, sampled_at: DateTime<FixedOffset>, containers: Vec<Row>) {
        self.push(Sample::Captured {
            sampled_at: sampled_at.to_rfc3339_opts(SecondsFormat::Millis, false),
            containers,
        });
    }

    pub(crate) fn push_gap(&mut self, reason: GapReason) {
        self.push(Sample::Gap { reason });
    }

    fn push(&mut self, sample: Sample) {
        self.samples.push(Slot {
            offset_seconds: self.samples.len() as u64 * self.interval_seconds,
            sample,
        });
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_bounded(path, MAX_RECORDING_BYTES, TOO_LARGE)?;
        let recording: Self =
            serde_json::from_slice(&bytes).context("Invalid Docker usage recording")?;
        recording.validate()?;
        Ok(recording)
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.kind == KIND, "Choose a Docker usage recording");
        ensure!(
            self.schema_version == 1,
            "Unsupported Docker usage recording version"
        );
        validate_record_duration(self.duration_seconds)?;
        ensure!(
            self.interval_seconds == HISTORY_INTERVAL.as_secs()
                && self.samples.len() as u64 == self.duration_seconds / self.interval_seconds + 1,
            "Invalid Docker usage recording schedule"
        );
        validate_identity(&self.endpoint, &self.scope)?;
        DateTime::parse_from_rfc3339(&self.started_at)
            .context("Invalid Docker usage recording start time")?;
        ensure!(
            matches!(
                self.samples.first(),
                Some(Slot {
                    sample: Sample::Captured { .. },
                    ..
                })
            ),
            "The Docker usage recording needs an initial sample"
        );
        for (index, slot) in self.samples.iter().enumerate() {
            ensure!(
                slot.offset_seconds == index as u64 * self.interval_seconds,
                "Invalid Docker usage recording sample offset"
            );
            if let Sample::Captured {
                sampled_at,
                containers,
            } = &slot.sample
            {
                DateTime::parse_from_rfc3339(sampled_at)
                    .context("Invalid Docker usage recording sample time")?;
                validate_rows(containers)?;
            }
        }
        Ok(())
    }

    pub fn write(&self, mut out: impl Write) -> io::Result<()> {
        self.validate().map_err(io::Error::other)?;
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        if bytes.len() as u64 >= MAX_RECORDING_BYTES {
            return Err(io::Error::other(TOO_LARGE));
        }
        out.write_all(&bytes)?;
        writeln!(out)
    }

    pub fn captured_samples(&self) -> usize {
        self.samples
            .iter()
            .filter(|slot| matches!(slot.sample, Sample::Captured { .. }))
            .count()
    }

    pub fn scheduled_samples(&self) -> usize {
        self.samples.len()
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    fn ensure_same_endpoint(&self, after: &Self) -> Result<()> {
        ensure!(
            self.endpoint() == after.endpoint(),
            "Docker usage recordings must have the same SSH endpoint"
        );
        Ok(())
    }

    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    pub fn started_at(&self) -> &str {
        &self.started_at
    }

    pub fn duration_seconds(&self) -> u64 {
        self.duration_seconds
    }

    pub fn sort(&self) -> Sort {
        self.sort
    }

    pub fn slots(&self) -> &[Slot] {
        &self.samples
    }

    pub fn snapshot_at(&self, offset_seconds: u64) -> Result<Report> {
        let slot = self
            .samples
            .iter()
            .find(|slot| slot.offset_seconds == offset_seconds)
            .context("Choose a scheduled Docker usage sample offset")?;
        let Sample::Captured {
            sampled_at,
            containers,
        } = &slot.sample
        else {
            bail!("The scheduled Docker usage sample at {offset_seconds} seconds is missing");
        };
        Ok(Report::new(
            self.endpoint.clone(),
            DateTime::parse_from_rfc3339(sampled_at)?,
            false,
            self.scope.clone(),
            self.sort,
            containers.clone(),
        ))
    }

    pub fn container_summaries(&self) -> Vec<ContainerSummary<'_>> {
        let mut containers = BTreeMap::new();
        for slot in &self.samples {
            if let Sample::Captured {
                containers: rows, ..
            } = &slot.sample
            {
                for row in rows {
                    containers
                        .entry(row.id.as_str())
                        .or_insert_with(|| ContainerSummary::new(row))
                        .observe(row, slot.offset_seconds);
                }
            }
        }
        containers.into_values().collect()
    }

    fn observed_times(&self) -> BTreeMap<u64, &str> {
        self.samples
            .iter()
            .filter_map(|slot| match &slot.sample {
                Sample::Captured { sampled_at, .. } => {
                    Some((slot.offset_seconds, sampled_at.as_str()))
                }
                Sample::Gap { .. } => None,
            })
            .collect()
    }

    pub fn write_summary(&self, mut out: impl Write) -> io::Result<()> {
        let summary = Summary {
            kind: "w11term-docker-usage-recording-summary",
            schema_version: 1,
            endpoint: &self.endpoint,
            scope: &self.scope,
            started_at: &self.started_at,
            duration_seconds: self.duration_seconds,
            interval_seconds: self.interval_seconds,
            scheduled_samples: self.scheduled_samples(),
            captured_samples: self.captured_samples(),
            gaps: self.gaps().collect(),
            containers: self.container_summaries(),
        };
        serde_json::to_writer_pretty(&mut out, &summary).map_err(io::Error::other)?;
        writeln!(out)
    }

    fn gaps(&self) -> impl Iterator<Item = Gap> + '_ {
        self.samples.iter().filter_map(|slot| match slot.sample {
            Sample::Gap { reason } => Some(Gap {
                offset_seconds: slot.offset_seconds,
                reason,
            }),
            Sample::Captured { .. } => None,
        })
    }
}

#[derive(Serialize)]
struct Summary<'a> {
    kind: &'static str,
    schema_version: u8,
    endpoint: &'a Endpoint,
    scope: &'a Scope,
    started_at: &'a str,
    duration_seconds: u64,
    interval_seconds: u64,
    scheduled_samples: usize,
    captured_samples: usize,
    gaps: Vec<Gap>,
    containers: Vec<ContainerSummary<'a>>,
}

#[derive(Serialize)]
struct Gap {
    offset_seconds: u64,
    reason: GapReason,
}

#[derive(Serialize)]
pub struct ContainerSummary<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub present_samples: usize,
    pub metrics: [MetricSummary; 3],
    #[serde(skip)]
    previous_names: BTreeSet<&'a str>,
}

impl<'a> ContainerSummary<'a> {
    fn new(row: &'a Row) -> Self {
        Self {
            id: &row.id,
            name: &row.name,
            present_samples: 0,
            previous_names: BTreeSet::new(),
            metrics: Sort::OPTIONS.map(|(metric, _)| MetricSummary {
                metric,
                measured_samples: 0,
                peak: None,
            }),
        }
    }

    fn observe(&mut self, row: &'a Row, offset_seconds: u64) {
        if self.name != row.name {
            self.previous_names.insert(self.name);
            self.name = &row.name;
            self.previous_names.remove(self.name);
        }
        self.present_samples += 1;
        if let Some(reading) = &row.usage {
            for metric in &mut self.metrics {
                if let Some(value) = metric.metric.saved_value(reading) {
                    metric.measured_samples += 1;
                    if metric.peak.as_ref().is_none_or(|peak| value > peak.value) {
                        metric.peak = Some(Peak {
                            offset_seconds,
                            value,
                        });
                    }
                }
            }
        }
    }

    fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        std::iter::once(self.name).chain(self.previous_names.iter().copied())
    }

    fn matches_term(&self, term: &str) -> bool {
        self.id.contains(term) || self.names().any(|name| name.to_lowercase().contains(term))
    }
}

#[derive(Serialize)]
pub struct MetricSummary {
    pub metric: Sort,
    pub measured_samples: usize,
    pub peak: Option<Peak>,
}

impl MetricSummary {
    fn observed_peak<'a>(&self, times: &BTreeMap<u64, &'a str>) -> Option<ObservedPeak<'a>> {
        let peak = self.peak.as_ref()?;
        Some(ObservedPeak {
            value: peak.value,
            offset_seconds: peak.offset_seconds,
            sampled_at: times.get(&peak.offset_seconds)?,
        })
    }
}

#[derive(Serialize)]
pub struct Peak {
    pub offset_seconds: u64,
    pub value: u64,
}

#[derive(Serialize)]
pub struct ObservedPeak<'a> {
    pub value: u64,
    pub offset_seconds: u64,
    pub sampled_at: &'a str,
}

fn summarize_outcomes(outcomes: impl Iterator<Item = Outcome>) -> Outcome {
    outcomes
        .reduce(|combined, next| match (combined, next) {
            (Outcome::Exceeded, _) | (_, Outcome::Exceeded) => Outcome::Exceeded,
            (Outcome::Passed, Outcome::Passed) => Outcome::Passed,
            _ => Outcome::Inconclusive,
        })
        .unwrap_or(Outcome::Inconclusive)
}
