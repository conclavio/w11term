use super::{HotspotSort, Profile, sample_share, write_json_report};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use std::{
    borrow::Cow,
    cmp::Reverse,
    io::{self, Write},
    path::Path,
};

pub struct SymbolCallPath {
    pub frame: usize,
    pub self_samples: u64,
    pub inclusive_samples: u64,
}

pub struct SymbolCallPaths<'a> {
    profile: &'a Profile,
    symbol: &'a str,
    sort: HotspotSort,
    self_samples: u64,
    inclusive_samples: u64,
    paths: Vec<SymbolCallPath>,
}

impl Profile {
    /// Enumerates every call path for the representative frame's original symbol.
    pub fn symbol_call_paths(
        &self,
        representative: usize,
        sort: HotspotSort,
    ) -> Vec<SymbolCallPath> {
        if representative == 0 || !self.has_frame(representative) {
            return Vec::new();
        }
        self.find_symbol_call_paths(self.symbol(representative), sort)
            .map(|report| report.paths)
            .unwrap_or_default()
    }

    /// Collects call paths for one exact original symbol, using the hotspot ranking.
    pub fn find_symbol_call_paths(
        &self,
        symbol: &str,
        sort: HotspotSort,
    ) -> Option<SymbolCallPaths<'_>> {
        let mut paths = Vec::new();
        let mut self_samples = 0;
        let mut inclusive_samples = 0;
        let mut covered_end = 0;
        for id in (1..self.frame_count()).filter(|&id| self.symbol(id) == symbol) {
            let frame = self.frame(id);
            self_samples += frame.own_samples;
            inclusive_samples += frame.add_coverage(&mut covered_end);
            paths.push(SymbolCallPath {
                frame: id,
                self_samples: frame.own_samples,
                inclusive_samples: frame.samples,
            });
        }
        let symbol = self.symbol(paths.first()?.frame);
        paths.sort_unstable_by_key(|path| {
            (
                Reverse(sort.frame_score(path.self_samples, path.inclusive_samples)),
                path.frame,
            )
        });
        Some(SymbolCallPaths {
            profile: self,
            symbol,
            sort,
            self_samples,
            inclusive_samples,
            paths,
        })
    }
}

impl SymbolCallPaths<'_> {
    pub fn write_json(
        &self,
        input: &Path,
        offset: usize,
        limit: usize,
        output: impl Write,
    ) -> io::Result<()> {
        let total_samples = self.profile.frame(0).samples;
        let start = offset.min(self.paths.len());
        let end = start + limit.min(self.paths.len() - start);
        let report = Report {
            schema_version: 1,
            file_name: input.file_name().map(|name| name.to_string_lossy()),
            total_samples,
            symbol: self.symbol,
            sort: self.sort,
            symbol_samples: Samples::new(total_samples, self.self_samples, self.inclusive_samples),
            total_call_paths: self.paths.len(),
            offset,
            paths: PathRows {
                profile: self.profile,
                rows: &self.paths[start..end],
                total_samples,
            },
        };
        write_json_report(output, &report)
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    file_name: Option<Cow<'a, str>>,
    total_samples: u64,
    symbol: &'a str,
    sort: HotspotSort,
    symbol_samples: Samples,
    total_call_paths: usize,
    offset: usize,
    paths: PathRows<'a>,
}

#[derive(Serialize)]
struct Samples {
    self_samples: u64,
    self_percent: f64,
    inclusive_samples: u64,
    inclusive_percent: f64,
}

impl Samples {
    fn new(total: u64, self_samples: u64, inclusive_samples: u64) -> Self {
        Self {
            self_samples,
            self_percent: sample_share(self_samples, total),
            inclusive_samples,
            inclusive_percent: sample_share(inclusive_samples, total),
        }
    }
}

struct PathRows<'a> {
    profile: &'a Profile,
    rows: &'a [SymbolCallPath],
    total_samples: u64,
}

impl Serialize for PathRows<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut rows = serializer.serialize_seq(Some(self.rows.len()))?;
        for path in self.rows {
            rows.serialize_element(&PathRow {
                stack: self
                    .profile
                    .call_path(path.frame)
                    .into_iter()
                    .map(|frame| self.profile.symbol(frame))
                    .collect(),
                samples: Samples::new(
                    self.total_samples,
                    path.self_samples,
                    path.inclusive_samples,
                ),
            })?;
        }
        rows.end()
    }
}

#[derive(Serialize)]
struct PathRow<'a> {
    stack: Vec<&'a str>,
    #[serde(flatten)]
    samples: Samples,
}
