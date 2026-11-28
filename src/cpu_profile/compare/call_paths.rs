use super::{
    ShareDelta,
    export::{ReportSources, SampleShareChange, write_json},
    paired_frames,
};
use crate::{
    cpu_profile::{HotspotSort, Profile},
    ssh::CpuProfileCaptureReport,
};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use std::{
    cmp::Reverse,
    io::{self, Write},
    path::Path,
    sync::Arc,
};

pub struct CallPathComparison {
    profiles: [Arc<Profile>; 2],
    symbol: String,
    sort: HotspotSort,
    totals: [u64; 2],
    symbol_counts: [[u64; 2]; 2],
    total_call_paths: usize,
    changes: Vec<CallPathChange>,
}

pub struct CallPathChange {
    frames: [Option<usize>; 2],
    counts: [[u64; 2]; 2],
    deltas: [ShareDelta; 2],
}

impl CallPathComparison {
    /// Compares every caller path ending at one exact original symbol.
    pub fn new(profiles: [Arc<Profile>; 2], symbol: &str, sort: HotspotSort) -> Option<Self> {
        let totals = profiles.each_ref().map(|profile| profile.frame(0).samples);
        let mut changes = Vec::new();
        let mut total_call_paths = 0;
        let mut symbol_counts = [[0; 2]; 2];
        let mut covered_end = [0; 2];
        for frames in paired_frames(profiles.each_ref().map(Arc::as_ref)).skip(1) {
            let (side, id) = source_frame(frames);
            if profiles[side].symbol(id) != symbol {
                continue;
            }
            total_call_paths += 1;
            let mut counts = [[0; 2]; 2];
            for (side, id) in frames.into_iter().enumerate() {
                if let Some(id) = id {
                    let frame = profiles[side].frame(id);
                    counts[0][side] = frame.own_samples;
                    counts[1][side] = frame.samples;
                    symbol_counts[0][side] += frame.own_samples;
                    symbol_counts[1][side] += frame.add_coverage(&mut covered_end[side]);
                }
            }
            let deltas = counts.map(|counts| ShareDelta::new(counts, totals));
            if deltas.iter().any(|delta| delta.magnitude != 0) {
                changes.push(CallPathChange {
                    frames,
                    counts,
                    deltas,
                });
            }
        }
        if total_call_paths == 0 {
            return None;
        }
        // Keep caller paths in stack order when their deltas tie.
        changes.sort_by_key(|change| Reverse(sort.metric(change.deltas).magnitude));
        Some(Self {
            profiles,
            symbol: symbol.to_owned(),
            sort,
            totals,
            symbol_counts,
            total_call_paths,
            changes,
        })
    }

    pub fn changes(&self) -> &[CallPathChange] {
        &self.changes
    }

    pub fn total_call_paths(&self) -> usize {
        self.total_call_paths
    }

    pub fn totals(&self) -> [u64; 2] {
        self.totals
    }

    pub fn display_path(&self, change: &CallPathChange, max_chars: usize) -> String {
        let (side, frame) = source_frame(change.frames);
        self.profiles[side].display_call_path(frame, max_chars)
    }

    pub fn delta(&self, change: &CallPathChange, metric: HotspotSort) -> String {
        metric.metric(change.deltas).label(self.totals)
    }

    pub fn write_json(
        &self,
        paths: [&Path; 2],
        reports: [Option<&CpuProfileCaptureReport>; 2],
        offset: usize,
        limit: usize,
        output: impl Write,
    ) -> io::Result<()> {
        let start = offset.min(self.changes.len());
        let end = start + limit.min(self.changes.len() - start);
        let sources =
            ReportSources::new(self.profiles.each_ref().map(Arc::as_ref), paths, reports)?;
        write_json(
            output,
            &Report {
                schema_version: 1,
                sources,
                symbol: &self.symbol,
                sort: self.sort,
                symbol_samples: Metrics::new(self.symbol_counts, self.totals),
                total_call_paths: self.total_call_paths,
                changed_call_paths: self.changes.len(),
                offset,
                changes: Changes {
                    comparison: self,
                    rows: &self.changes[start..end],
                },
            },
        )
    }
}

impl CallPathChange {
    pub fn frame_ids(&self) -> [Option<usize>; 2] {
        self.frames
    }

    pub fn counts(&self, metric: HotspotSort) -> [u64; 2] {
        metric.metric(self.counts)
    }
}

fn source_frame([before, after]: [Option<usize>; 2]) -> (usize, usize) {
    before.map_or_else(|| (1, after.expect("path in either profile")), |id| (0, id))
}

#[derive(Serialize)]
struct Metrics {
    #[serde(rename = "self")]
    self_samples: SampleShareChange,
    inclusive: SampleShareChange,
}

impl Metrics {
    fn new([own, inclusive]: [[u64; 2]; 2], totals: [u64; 2]) -> Self {
        Self {
            self_samples: SampleShareChange::new(own, totals, ShareDelta::new(own, totals)),
            inclusive: SampleShareChange::new(
                inclusive,
                totals,
                ShareDelta::new(inclusive, totals),
            ),
        }
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    #[serde(flatten)]
    sources: ReportSources<'a>,
    symbol: &'a str,
    sort: HotspotSort,
    symbol_samples: Metrics,
    total_call_paths: usize,
    changed_call_paths: usize,
    offset: usize,
    changes: Changes<'a>,
}

struct Changes<'a> {
    comparison: &'a CallPathComparison,
    rows: &'a [CallPathChange],
}

impl Serialize for Changes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Row<'a> {
            stack: Vec<&'a str>,
            #[serde(flatten)]
            samples: Metrics,
        }

        let mut rows = serializer.serialize_seq(Some(self.rows.len()))?;
        for change in self.rows {
            let (side, frame) = source_frame(change.frames);
            let profile = &self.comparison.profiles[side];
            rows.serialize_element(&Row {
                stack: profile
                    .call_path(frame)
                    .into_iter()
                    .map(|id| profile.symbol(id))
                    .collect(),
                samples: Metrics::new(change.counts, self.comparison.totals),
            })?;
        }
        rows.end()
    }
}
