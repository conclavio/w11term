use super::{
    ShareDelta,
    export::{ReportSources, SampleShareChange, write_json},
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
};

pub struct SymbolComparison<'a> {
    profiles: [&'a Profile; 2],
    totals: [u64; 2],
    sort: HotspotSort,
    filter: String,
    changes: Vec<SymbolChange<'a>>,
}

struct SymbolChange<'a> {
    symbol: &'a str,
    self_counts: [u64; 2],
    inclusive_counts: [u64; 2],
    deltas: [ShareDelta; 2],
}

impl<'a> SymbolComparison<'a> {
    pub fn new(profiles: [&'a Profile; 2], query: &str, sort: HotspotSort) -> Self {
        let totals = profiles.map(|profile| profile.frame(0).samples);
        let filter = symbol_query(query).to_owned();
        let pattern = symbol_pattern(&filter);
        let mut by_symbol = HashMap::<&str, [[u64; 2]; 2]>::new();
        for (side, profile) in profiles.into_iter().enumerate() {
            let samples = profile.collect_symbols(pattern.as_ref(), sort);
            for (symbol, counts) in samples.by_symbol {
                by_symbol.entry(symbol).or_default()[side] = counts.samples();
            }
        }
        let mut changes: Vec<_> = by_symbol
            .into_iter()
            .filter_map(
                |(
                    symbol,
                    [
                        [before_self, before_inclusive],
                        [after_self, after_inclusive],
                    ],
                )| {
                    let self_counts = [before_self, after_self];
                    let inclusive_counts = [before_inclusive, after_inclusive];
                    let deltas = [self_counts, inclusive_counts]
                        .map(|counts| ShareDelta::new(counts, totals));
                    deltas
                        .iter()
                        .any(|delta| delta.magnitude != 0)
                        .then_some(SymbolChange {
                            symbol,
                            self_counts,
                            inclusive_counts,
                            deltas,
                        })
                },
            )
            .collect();
        changes.sort_unstable_by_key(|change| {
            let magnitude = sort.metric(change.deltas.map(|delta| delta.magnitude));
            (Reverse(magnitude), change.symbol)
        });
        Self {
            profiles,
            totals,
            sort,
            filter,
            changes,
        }
    }

    pub fn write_json(
        &self,
        paths: [&Path; 2],
        reports: [Option<&CpuProfileCaptureReport>; 2],
        output: impl Write,
    ) -> io::Result<()> {
        let report = Report {
            schema_version: 1,
            sources: ReportSources::new(self.profiles, paths, reports)?,
            filter: &self.filter,
            sort: self.sort,
            changed_symbols: self.changes.len(),
            changes: Changes(self),
        };
        write_json(output, &report)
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
}

struct Changes<'a>(&'a SymbolComparison<'a>);

impl Serialize for Changes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let comparison = self.0;
        let mut rows = serializer.serialize_seq(Some(comparison.changes.len()))?;
        for change in &comparison.changes {
            let [self_delta, inclusive_delta] = change.deltas;
            rows.serialize_element(&SymbolRow {
                symbol: change.symbol,
                self_samples: SampleShareChange::new(
                    change.self_counts,
                    comparison.totals,
                    self_delta,
                ),
                inclusive: SampleShareChange::new(
                    change.inclusive_counts,
                    comparison.totals,
                    inclusive_delta,
                ),
            })?;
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
