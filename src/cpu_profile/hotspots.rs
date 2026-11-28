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

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HotspotSort {
    #[default]
    #[serde(rename = "self")]
    SelfSamples,
    Inclusive,
}

impl HotspotSort {
    pub(super) fn metric<T>(self, [own, inclusive]: [T; 2]) -> T {
        match self {
            Self::SelfSamples => own,
            Self::Inclusive => inclusive,
        }
    }
}

#[derive(Default)]
pub(super) struct Counts {
    self_samples: u64,
    inclusive_samples: u64,
    covered_end: u64,
    representative_frame: usize,
    representative_score: [u64; 2],
}

impl Counts {
    pub(super) fn samples(&self) -> [u64; 2] {
        [self.self_samples, self.inclusive_samples]
    }

    pub(super) fn representative_frame(&self) -> usize {
        self.representative_frame
    }
}

pub(super) struct CollectedSymbols<'a> {
    pub(super) by_symbol: HashMap<&'a str, Counts>,
    distinct_stacks: usize,
    matching_samples: u64,
}

#[derive(Serialize)]
pub struct HotspotSummary<'a> {
    total_samples: u64,
    distinct_stacks: usize,
    pub matching_samples: u64,
    pub matching_percent: f64,
    pub matching_symbols: usize,
    sort: HotspotSort,
    filter: String,
    pub hotspots: Vec<Hotspot<'a>>,
}

#[derive(Serialize)]
pub struct Hotspot<'a> {
    symbol: &'a str,
    pub self_samples: u64,
    pub self_percent: f64,
    pub inclusive_samples: u64,
    pub inclusive_percent: f64,
    #[serde(skip)]
    pub representative_frame: usize,
}

impl Profile {
    pub fn hotspots(&self, query: &str, sort: HotspotSort, limit: usize) -> HotspotSummary<'_> {
        let filter = symbol_query(query).to_owned();
        let pattern = symbol_pattern(&filter);
        let CollectedSymbols {
            by_symbol,
            distinct_stacks,
            matching_samples,
        } = self.collect_symbols(pattern.as_ref(), sort);
        let total_samples = self.frame(0).samples;
        let mut ranked: Vec<_> = by_symbol.into_iter().collect();
        ranked.sort_unstable_by_key(|(symbol, counts)| {
            (Reverse(sort.metric(counts.samples())), *symbol)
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
                    representative_frame: counts.representative_frame,
                })
                .collect(),
        }
    }

    pub(super) fn collect_symbols(
        &self,
        pattern: Option<&regex::Regex>,
        sort: HotspotSort,
    ) -> CollectedSymbols<'_> {
        let mut distinct_stacks = 0;
        let mut matching_samples = 0;
        let mut matching_end = 0;
        let mut by_symbol = HashMap::<&str, Counts>::new();
        for id in 1..self.frame_count() {
            let frame = self.frame(id);
            distinct_stacks += usize::from(frame.own_samples > 0);
            if pattern.is_some_and(|needle| !needle.is_match(&frame.name)) {
                continue;
            }
            let counts = by_symbol.entry(self.symbol(id)).or_default();
            counts.self_samples += frame.own_samples;
            counts.inclusive_samples += frame.add_coverage(&mut counts.covered_end);
            matching_samples += frame.add_coverage(&mut matching_end);
            let score = match sort {
                HotspotSort::SelfSamples => [frame.own_samples, frame.samples],
                HotspotSort::Inclusive => [frame.samples, frame.own_samples],
            };
            if score > counts.representative_score {
                counts.representative_frame = id;
                counts.representative_score = score;
            }
        }
        CollectedSymbols {
            by_symbol,
            distinct_stacks,
            matching_samples,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_the_strongest_call_path_for_each_ranking() {
        let profile = Profile::parse("left;lookup;child 8\nleft;lookup 1\nright;lookup 4").unwrap();
        let by_self = profile.hotspots("lookup", HotspotSort::SelfSamples, 10);
        let by_inclusive = profile.hotspots("lookup", HotspotSort::Inclusive, 10);
        let frame = |summary: HotspotSummary<'_>| Some(summary.hotspots[0].representative_frame);
        assert_eq!(frame(by_self), profile.stack_frame("right;lookup"));
        assert_eq!(frame(by_inclusive), profile.stack_frame("left;lookup"));
    }
}
