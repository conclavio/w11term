use super::{
    super::{Profile, sample_share},
    Change, Comparison, FilteredComparison, ShareDelta,
};
use crate::ssh::{CpuProfileCaptureReport, CpuProfileSamplingField};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use std::{
    borrow::Cow,
    io::{self, BufWriter, Write},
    path::Path,
};

impl FilteredComparison {
    pub fn write_json(&self, output: impl Write) -> io::Result<()> {
        self.write_json_with_capture_reports(output, [None, None])
    }

    pub fn write_json_with_capture_reports(
        &self,
        output: impl Write,
        capture_reports: [Option<&CpuProfileCaptureReport>; 2],
    ) -> io::Result<()> {
        self.write_report(output, capture_reports, None)
    }

    /// Writes the full comparison and returns whether the largest selected
    /// stack increase stays within the limit, in hundredths of a percentage point.
    pub fn write_json_with_stack_increase_limit(
        &self,
        output: impl Write,
        capture_reports: [Option<&CpuProfileCaptureReport>; 2],
        limit_hundredths: u16,
    ) -> io::Result<bool> {
        if limit_hundredths > 10_000 || !self.matches_stacks {
            let message = if limit_hundredths > 10_000 {
                "The stack increase limit must be from 0 to 100 percentage points"
            } else {
                "The regression filter matched no stack in either profile"
            };
            return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
        }
        let comparison = &self.comparison;
        let largest = self
            .indices
            .iter()
            .map(|&index| &comparison.changes[index])
            .find(|change| change.delta.increased);
        let check = IncreaseCheck::new(
            limit_hundredths,
            comparison.totals,
            largest.map(|change| (change.delta, StackChange::new(comparison, change))),
        );
        let passed = check.passed;
        self.write_report(output, capture_reports, Some(check))?;
        Ok(passed)
    }

    fn write_report(
        &self,
        output: impl Write,
        capture_reports: [Option<&CpuProfileCaptureReport>; 2],
        stack_increase_check: Option<IncreaseCheck<StackChange<'_>>>,
    ) -> io::Result<()> {
        let comparison = &self.comparison;
        let sources = ReportSources::new(
            comparison
                .profiles
                .each_ref()
                .map(|profile| profile.as_ref()),
            comparison.paths.each_ref().map(|path| path.as_path()),
            capture_reports,
        )?;
        let report = Report {
            schema_version: 1,
            sources,
            filter: &self.filter,
            total_changed_stacks: comparison.changes.len(),
            changes: Changes(self),
            stack_increase_check,
        };
        write_json(output, &report)
    }
}

pub(super) fn write_json(output: impl Write, report: &impl Serialize) -> io::Result<()> {
    let mut output = BufWriter::new(output);
    serde_json::to_writer(&mut output, report).map_err(io::Error::other)?;
    output.write_all(b"\n")?;
    output.flush()
}

#[derive(Serialize)]
struct Source<'a> {
    file_name: Option<Cow<'a, str>>,
    total_samples: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture_report: Option<&'a CpuProfileCaptureReport>,
}

#[derive(Serialize)]
pub(super) struct ReportSources<'a> {
    before: Source<'a>,
    after: Source<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sampling_differences: Option<Vec<CpuProfileSamplingField>>,
}

impl<'a> ReportSources<'a> {
    pub(super) fn new(
        profiles: [&Profile; 2],
        paths: [&'a Path; 2],
        capture_reports: [Option<&'a CpuProfileCaptureReport>; 2],
    ) -> io::Result<Self> {
        for (side, label) in ["Before", "After"].into_iter().enumerate() {
            if capture_reports[side].is_some_and(|report| !report.matches_profile(profiles[side])) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{label} capture report does not match the loaded profile"),
                ));
            }
        }
        let source = |side: usize| Source {
            file_name: paths[side].file_name().map(|name| name.to_string_lossy()),
            total_samples: profiles[side].frame(0).samples,
            capture_report: capture_reports[side],
        };
        Ok(Self {
            before: source(0),
            after: source(1),
            sampling_differences: capture_reports[0]
                .zip(capture_reports[1])
                .map(|(before, after)| before.sampling().differences(&after.sampling())),
        })
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    #[serde(flatten)]
    sources: ReportSources<'a>,
    filter: &'a str,
    total_changed_stacks: usize,
    changes: Changes<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_increase_check: Option<IncreaseCheck<StackChange<'a>>>,
}

#[derive(Serialize)]
pub(super) struct IncreaseCheck<Row> {
    limit_percentage_points: f64,
    pub(super) passed: bool,
    largest_increase: Option<Row>,
}

impl<Row> IncreaseCheck<Row> {
    pub(super) fn new(
        limit_hundredths: u16,
        totals: [u64; 2],
        largest: Option<(ShareDelta, Row)>,
    ) -> Self {
        let passed = largest.as_ref().is_none_or(|(delta, _)| {
            let [before, after] = totals.map(u128::from);
            let denominator = before * after;
            let limit = u128::from(limit_hundredths);
            // Compute floor(denominator * limit / 10_000) without overflowing
            // even when both source profiles have u64::MAX total samples.
            let allowed = (denominator / 10_000) * limit + (denominator % 10_000) * limit / 10_000;
            delta.magnitude <= allowed
        });
        Self {
            limit_percentage_points: f64::from(limit_hundredths) / 100.0,
            passed,
            largest_increase: largest.map(|(_, row)| row),
        }
    }
}

struct Changes<'a>(&'a FilteredComparison);

impl Serialize for Changes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let snapshot = self.0;
        let comparison = &snapshot.comparison;
        let mut rows = serializer.serialize_seq(Some(snapshot.indices.len()))?;
        for &index in snapshot.indices.iter() {
            rows.serialize_element(&StackChange::new(comparison, &comparison.changes[index]))?;
        }
        rows.end()
    }
}

#[derive(Serialize)]
struct StackChange<'a> {
    stack: Vec<&'a str>,
    #[serde(flatten)]
    samples: SampleShareChange,
}

#[derive(Serialize)]
pub(super) struct SampleShareChange {
    before_samples: u64,
    after_samples: u64,
    before_percent: f64,
    after_percent: f64,
    delta_percentage_points: f64,
}

impl<'a> StackChange<'a> {
    fn new(comparison: &'a Comparison, change: &Change) -> Self {
        let (profile, frames) = change.stack_frames(comparison);
        Self {
            stack: frames.into_iter().map(|id| profile.symbol(id)).collect(),
            samples: SampleShareChange::new(change.counts, comparison.totals, change.delta),
        }
    }
}

impl SampleShareChange {
    pub(super) fn new(
        [before_samples, after_samples]: [u64; 2],
        totals: [u64; 2],
        delta: ShareDelta,
    ) -> Self {
        Self {
            before_samples,
            after_samples,
            before_percent: sample_share(before_samples, totals[0]),
            after_percent: sample_share(after_samples, totals[1]),
            delta_percentage_points: delta.points(totals),
        }
    }
}
