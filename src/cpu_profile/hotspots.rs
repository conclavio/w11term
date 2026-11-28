use super::{
    Profile,
    profile::{symbol_pattern, symbol_query},
    sample_share,
};
use serde::Serialize;
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::HashMap,
    io::{self, BufWriter, Write},
    path::Path,
};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HotspotSort {
    #[serde(rename = "self")]
    SelfSamples,
    Inclusive,
}

#[derive(Default)]
struct Counts {
    self_samples: u64,
    inclusive_samples: u64,
    covered_end: u64,
}

#[derive(Serialize)]
pub struct HotspotSummary<'a> {
    total_samples: u64,
    distinct_stacks: usize,
    matching_samples: u64,
    matching_percent: f64,
    matching_symbols: usize,
    sort: HotspotSort,
    filter: String,
    hotspots: Vec<Hotspot<'a>>,
}

#[derive(Serialize)]
struct Hotspot<'a> {
    symbol: &'a str,
    self_samples: u64,
    self_percent: f64,
    inclusive_samples: u64,
    inclusive_percent: f64,
}

impl Profile {
    pub fn hotspots(&self, query: &str, sort: HotspotSort, limit: usize) -> HotspotSummary<'_> {
        let filter = symbol_query(query).to_owned();
        let pattern = symbol_pattern(&filter);
        let total_samples = self.frame(0).samples;
        let mut distinct_stacks = 0;
        let mut matching_samples = 0;
        let mut matching_end = 0;
        let mut by_symbol = HashMap::<&str, Counts>::new();
        for id in 1..self.frame_count() {
            let frame = self.frame(id);
            distinct_stacks += usize::from(frame.own_samples > 0);
            if pattern
                .as_ref()
                .is_some_and(|needle| !needle.is_match(&frame.name))
            {
                continue;
            }
            let counts = by_symbol.entry(self.symbol(id)).or_default();
            counts.self_samples += frame.own_samples;
            counts.inclusive_samples += frame.add_coverage(&mut counts.covered_end);
            matching_samples += frame.add_coverage(&mut matching_end);
        }
        let mut ranked: Vec<_> = by_symbol.into_iter().collect();
        ranked.sort_unstable_by_key(|(symbol, counts)| {
            let samples = match sort {
                HotspotSort::SelfSamples => counts.self_samples,
                HotspotSort::Inclusive => counts.inclusive_samples,
            };
            (Reverse(samples), *symbol)
        });
        HotspotSummary {
            total_samples,
            distinct_stacks,
            matching_samples,
            matching_percent: sample_share(matching_samples, total_samples),
            matching_symbols: ranked.len(),
            sort,
            filter,
            hotspots: ranked
                .into_iter()
                .take(limit)
                .map(|(symbol, counts)| Hotspot {
                    symbol,
                    self_samples: counts.self_samples,
                    self_percent: sample_share(counts.self_samples, total_samples),
                    inclusive_samples: counts.inclusive_samples,
                    inclusive_percent: sample_share(counts.inclusive_samples, total_samples),
                })
                .collect(),
        }
    }
}

impl HotspotSummary<'_> {
    pub fn write_json(&self, input: &Path, output: impl Write) -> io::Result<()> {
        #[derive(Serialize)]
        struct Report<'a> {
            schema_version: u8,
            file_name: Option<Cow<'a, str>>,
            #[serde(flatten)]
            summary: &'a HotspotSummary<'a>,
        }
        let report = Report {
            schema_version: 1,
            file_name: input.file_name().map(|name| name.to_string_lossy()),
            summary: self,
        };
        let mut writer = BufWriter::new(output);
        serde_json::to_writer(&mut writer, &report).map_err(io::Error::other)?;
        writer.write_all(b"\n")?;
        writer.flush()
    }
}
