use super::{
    ShareDelta,
    export::{IncreaseCheck, ReportSources, SampleShareChange, write_json},
};
use crate::{
    cpu_profile::{
        HotspotSort, Profile,
        profile::{symbol_pattern, symbol_query},
    },
    ssh::CpuProfileCaptureReport,
};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use std::{
    cmp::Reverse,
    collections::HashMap,
    io::{self, Write},
    path::Path,
    sync::Arc,
};

pub struct SymbolComparison {
    profiles: [Arc<Profile>; 2],
    totals: [u64; 2],
    sort: HotspotSort,
    filter: String,
    matches_symbols: bool,
    changes: Vec<SymbolChange>,
}

pub struct SymbolChange {
    frames: [Option<usize>; 2],
    self_counts: [u64; 2],
    inclusive_counts: [u64; 2],
    deltas: [ShareDelta; 2],
}

#[derive(Clone, Copy)]
struct Occurrence {
    frame: usize,
    counts: [u64; 2],
}

impl SymbolComparison {
    pub fn new(profiles: [Arc<Profile>; 2], query: &str, sort: HotspotSort) -> Self {
        let totals = profiles.each_ref().map(|profile| profile.frame(0).samples);
        let filter = symbol_query(query).to_owned();
        let pattern = symbol_pattern(&filter);
        let mut by_symbol = HashMap::<&str, [Option<Occurrence>; 2]>::new();
        for (side, profile) in profiles.iter().enumerate() {
            let samples = profile.collect_symbols(pattern.as_ref(), sort);
            for (symbol, counts) in samples.by_symbol {
                by_symbol.entry(symbol).or_default()[side] = Some(Occurrence {
                    frame: counts.representative_frame(),
                    counts: counts.samples(),
                });
            }
        }
        let matches_symbols = !by_symbol.is_empty();
        let mut changes: Vec<_> = by_symbol
            .into_values()
            .filter_map(|sides| {
                let [
                    [before_self, before_inclusive],
                    [after_self, after_inclusive],
                ] = sides.map(|side| side.map_or([0; 2], |side| side.counts));
                let self_counts = [before_self, after_self];
                let inclusive_counts = [before_inclusive, after_inclusive];
                let deltas =
                    [self_counts, inclusive_counts].map(|counts| ShareDelta::new(counts, totals));
                deltas
                    .iter()
                    .any(|delta| delta.magnitude != 0)
                    .then_some(SymbolChange {
                        frames: sides.map(|side| side.map(|side| side.frame)),
                        self_counts,
                        inclusive_counts,
                        deltas,
                    })
            })
            .collect();
        changes.sort_unstable_by_key(|change| {
            let magnitude = sort.metric(change.deltas.map(|delta| delta.magnitude));
            let (side, frame) = change.source_frame();
            (Reverse(magnitude), profiles[side].symbol(frame))
        });
        Self {
            profiles,
            totals,
            sort,
            filter,
            matches_symbols,
            changes,
        }
    }

    pub fn sort(&self) -> HotspotSort {
        self.sort
    }

    pub fn matches_query(&self, query: &str) -> bool {
        self.filter == symbol_query(query)
    }

    pub fn query(&self) -> &str {
        &self.filter
    }

    pub fn totals(&self) -> [u64; 2] {
        self.totals
    }

    pub fn changes(&self) -> &[SymbolChange] {
        &self.changes
    }

    pub fn display_symbol(&self, change: &SymbolChange) -> &str {
        let (side, frame) = change.source_frame();
        &self.profiles[side].frame(frame).name
    }

    pub fn delta(&self, change: &SymbolChange, metric: HotspotSort) -> String {
        metric.metric(change.deltas).label(self.totals)
    }

    pub fn symbol(&self, change: &SymbolChange) -> &str {
        let (side, frame) = change.source_frame();
        self.profiles[side].symbol(frame)
    }

    pub fn write_json(
        &self,
        paths: [&Path; 2],
        reports: [Option<&CpuProfileCaptureReport>; 2],
        output: impl Write,
    ) -> io::Result<()> {
        self.write_report(paths, reports, None, output)
    }

    /// Writes the full comparison and returns whether the largest selected symbol
    /// increase in the active metric stays within the limit.
    pub fn write_json_with_symbol_increase_limit(
        &self,
        paths: [&Path; 2],
        reports: [Option<&CpuProfileCaptureReport>; 2],
        limit_hundredths: u16,
        output: impl Write,
    ) -> io::Result<bool> {
        if limit_hundredths > 10_000 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The symbol increase limit must be from 0 to 100 percentage points",
            ));
        }
        if !self.matches_symbols {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The regression filter matched no symbol in either profile",
            ));
        }
        let largest = self.changes.iter().find_map(|change| {
            let delta = self.sort.metric(change.deltas);
            delta
                .increased
                .then(|| (delta, SymbolRow::new(self, change)))
        });
        let check = IncreaseCheck::new(limit_hundredths, self.totals, largest);
        let passed = check.passed;
        self.write_report(paths, reports, Some(check), output)?;
        Ok(passed)
    }

    fn write_report(
        &self,
        paths: [&Path; 2],
        reports: [Option<&CpuProfileCaptureReport>; 2],
        symbol_increase_check: Option<IncreaseCheck<SymbolRow<'_>>>,
        output: impl Write,
    ) -> io::Result<()> {
        let report = Report {
            schema_version: 1,
            sources: ReportSources::new(self.profiles.each_ref().map(Arc::as_ref), paths, reports)?,
            filter: &self.filter,
            sort: self.sort,
            changed_symbols: self.changes.len(),
            changes: Changes(self),
            symbol_increase_check,
        };
        write_json(output, &report)
    }
}

impl SymbolChange {
    pub fn frame_ids(&self) -> [Option<usize>; 2] {
        self.frames
    }

    pub fn counts(&self, metric: HotspotSort) -> [u64; 2] {
        metric.metric([self.self_counts, self.inclusive_counts])
    }

    fn source_frame(&self) -> (usize, usize) {
        if let Some(before) = self.frames[0] {
            (0, before)
        } else {
            (
                1,
                self.frames[1].expect("changed symbol exists in one profile"),
            )
        }
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    #[serde(flatten)]
    sources: ReportSources<'a>,
    filter: &'a str,
    sort: HotspotSort,
    changed_symbols: usize,
    changes: Changes<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    symbol_increase_check: Option<IncreaseCheck<SymbolRow<'a>>>,
}

struct Changes<'a>(&'a SymbolComparison);

impl Serialize for Changes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let comparison = self.0;
        let mut rows = serializer.serialize_seq(Some(comparison.changes.len()))?;
        for change in &comparison.changes {
            rows.serialize_element(&SymbolRow::new(comparison, change))?;
        }
        rows.end()
    }
}

#[derive(Serialize)]
struct SymbolRow<'a> {
    symbol: &'a str,
    #[serde(rename = "self")]
    self_samples: SampleShareChange,
    inclusive: SampleShareChange,
}

impl<'a> SymbolRow<'a> {
    fn new(comparison: &'a SymbolComparison, change: &SymbolChange) -> Self {
        let [self_delta, inclusive_delta] = change.deltas;
        Self {
            symbol: comparison.symbol(change),
            self_samples: SampleShareChange::new(change.self_counts, comparison.totals, self_delta),
            inclusive: SampleShareChange::new(
                change.inclusive_counts,
                comparison.totals,
                inclusive_delta,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_side_keeps_its_strongest_call_path_for_the_selected_metric() {
        let profiles = [
            "left;lookup;child 8\nleft;lookup 1\nright;lookup 4\nidle 2",
            "after;lookup 10\nidle 10",
        ]
        .map(|text| Arc::new(Profile::parse(text).unwrap()));
        let check = |sort, before| {
            let comparison = SymbolComparison::new(profiles.clone(), "lookup", sort);
            let change = &comparison.changes()[0];
            assert_eq!(
                change.frame_ids(),
                [
                    profiles[0].stack_frame(before),
                    profiles[1].stack_frame("after;lookup")
                ]
            );
        };
        check(HotspotSort::SelfSamples, "right;lookup");
        check(HotspotSort::Inclusive, "left;lookup");
    }
}
