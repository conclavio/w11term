use super::{ContainerSummary, Endpoint, Gap, ObservedPeak, Recording, Scope, Sort};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    borrow::Cow,
    cmp::{Ordering, Reverse},
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
};

#[derive(Default, Serialize)]
pub struct Options<'a> {
    pub filter: &'a str,
    pub sort: Sort,
    pub match_replacements_by_name: bool,
}

#[derive(Serialize)]
pub struct Comparison<'a> {
    kind: &'static str,
    schema_version: u8,
    endpoint: &'a Endpoint,
    before: Capture<'a>,
    after: Capture<'a>,
    pub scope_matches: bool,
    pub schedule_matches: bool,
    #[serde(flatten)]
    options: Options<'a>,
    pub counts: Counts,
    pub containers: Vec<Row<'a>>,
}

#[derive(Serialize)]
struct Capture<'a> {
    recording: Cow<'a, str>,
    started_at: &'a str,
    scope: &'a Scope,
    duration_seconds: u64,
    interval_seconds: u64,
    scheduled_samples: usize,
    captured_samples: usize,
    gaps: Vec<Gap>,
}

impl<'a> Capture<'a> {
    fn new(recording: &'a Recording, path: &'a Path) -> Self {
        Self {
            recording: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy(),
            started_at: recording.started_at(),
            scope: recording.scope(),
            duration_seconds: recording.duration_seconds,
            interval_seconds: recording.interval_seconds,
            scheduled_samples: recording.scheduled_samples(),
            captured_samples: recording.captured_samples(),
            gaps: recording.gaps().collect(),
        }
    }
}

#[derive(Default, Serialize)]
pub struct Counts {
    pub matched_by_id: usize,
    pub matched_by_name: usize,
    pub before_only: usize,
    pub after_only: usize,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MatchKind {
    Id,
    Name,
    BeforeOnly,
    AfterOnly,
}

struct Pair<'a> {
    matched_by: MatchKind,
    containers: [Option<ContainerSummary<'a>>; 2],
}

#[derive(Serialize)]
pub struct Row<'a> {
    pub matched_by: MatchKind,
    pub before: Option<Container<'a>>,
    pub after: Option<Container<'a>>,
    pub metrics: [MetricChange<'a>; 3],
}

#[derive(Serialize)]
pub struct Container<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub present_samples: usize,
}

impl<'a> From<&ContainerSummary<'a>> for Container<'a> {
    fn from(summary: &ContainerSummary<'a>) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            present_samples: summary.present_samples,
        }
    }
}

#[derive(Serialize)]
pub struct MetricChange<'a> {
    metric: Sort,
    unit: &'static str,
    pub before: Option<Reading<'a>>,
    pub after: Option<Reading<'a>>,
    pub observed_change: Option<Change>,
    pub comparable: bool,
}

#[derive(Serialize)]
pub struct Reading<'a> {
    pub measured_samples: usize,
    pub peak: Option<ObservedPeak<'a>>,
}

#[derive(Clone, Copy, Serialize)]
pub struct Change {
    pub direction: Direction,
    pub magnitude: u64,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    Increase,
    Decrease,
    Unchanged,
}

impl Change {
    fn between(before: u64, after: u64) -> Self {
        Self {
            direction: match after.cmp(&before) {
                Ordering::Greater => Direction::Increase,
                Ordering::Less => Direction::Decrease,
                Ordering::Equal => Direction::Unchanged,
            },
            magnitude: after.abs_diff(before),
        }
    }
}

impl Recording {
    pub fn compare_peaks<'a>(
        &'a self,
        after: &'a Self,
        [before_path, after_path]: [&'a Path; 2],
        options: Options<'a>,
    ) -> Result<Comparison<'a>> {
        ensure!(
            self.endpoint() == after.endpoint(),
            "Docker usage recordings must have the same SSH endpoint"
        );
        let before_capture = Capture::new(self, before_path);
        let after_capture = Capture::new(after, after_path);
        let scope_matches = before_capture.scope == after_capture.scope;
        let schedule_matches = before_capture.interval_seconds == after_capture.interval_seconds
            && before_capture.duration_seconds == after_capture.duration_seconds;
        let complete = scope_matches
            && schedule_matches
            && before_capture.gaps.is_empty()
            && after_capture.gaps.is_empty();
        let times = [self.observed_times(), after.observed_times()];
        let terms: Vec<_> = options
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut counts = Counts::default();
        let mut containers = Vec::new();
        for pair in pair_containers(
            self.container_summaries(),
            after.container_summaries(),
            options.match_replacements_by_name,
        ) {
            if !terms.iter().all(|term| {
                pair.containers
                    .iter()
                    .flatten()
                    .any(|container| container.matches_term(term))
            }) {
                continue;
            }
            match pair.matched_by {
                MatchKind::Id => counts.matched_by_id += 1,
                MatchKind::Name => counts.matched_by_name += 1,
                MatchKind::BeforeOnly => counts.before_only += 1,
                MatchKind::AfterOnly => counts.after_only += 1,
            }
            containers.push(pair.compare(&times, complete));
        }
        let rank = Sort::OPTIONS
            .iter()
            .position(|(sort, _)| *sort == options.sort)
            .expect("recordings summarize every sortable metric");
        containers.sort_unstable_by_key(|row| {
            let magnitude = row.metrics[rank]
                .observed_change
                .map(|change| change.magnitude);
            (
                Reverse(magnitude),
                row.before.as_ref().map(|row| row.id),
                row.after.as_ref().map(|row| row.id),
            )
        });
        Ok(Comparison {
            kind: "w11term-docker-usage-recording-comparison",
            schema_version: 1,
            endpoint: self.endpoint(),
            before: before_capture,
            after: after_capture,
            scope_matches,
            schedule_matches,
            options,
            counts,
            containers,
        })
    }
}

impl<'a> Pair<'a> {
    fn compare(self, times: &[BTreeMap<u64, &'a str>; 2], complete: bool) -> Row<'a> {
        let summaries = self.containers.each_ref().map(Option::as_ref);
        let [before, after] = summaries.map(|side| side.map(Container::from));
        let metrics = std::array::from_fn(|index| {
            let metric = Sort::OPTIONS[index].0;
            let readings = std::array::from_fn(|side| {
                summaries[side].map(|summary| {
                    let data = &summary.metrics[index];
                    Reading {
                        measured_samples: data.measured_samples,
                        peak: data.observed_peak(&times[side]),
                    }
                })
            });
            let [before, after] = readings;
            let observed_change = before.as_ref().and_then(|before| {
                Some(Change::between(
                    before.peak.as_ref()?.value,
                    after.as_ref()?.peak.as_ref()?.value,
                ))
            });
            let comparable = complete
                && observed_change.is_some()
                && [before.as_ref(), after.as_ref()]
                    .into_iter()
                    .zip(summaries)
                    .all(|(reading, summary)| {
                        reading.zip(summary).is_some_and(|(reading, summary)| {
                            reading.measured_samples == summary.present_samples
                        })
                    });
            MetricChange {
                metric,
                unit: metric.absolute_unit(),
                before,
                after,
                observed_change,
                comparable,
            }
        });
        Row {
            matched_by: self.matched_by,
            before,
            after,
            metrics,
        }
    }
}

fn pair_containers<'a>(
    before: Vec<ContainerSummary<'a>>,
    after: Vec<ContainerSummary<'a>>,
    match_names: bool,
) -> Vec<Pair<'a>> {
    let name_indices = match_names.then(|| [unique_names(&before), unique_names(&after)]);
    let mut after_by_id: BTreeMap<_, _> = after.into_iter().map(|row| (row.id, row)).collect();
    let mut pairs = Vec::new();
    let mut unmatched_before = Vec::new();
    for row in before {
        if let Some(after) = after_by_id.remove(row.id) {
            pairs.push(Pair {
                matched_by: MatchKind::Id,
                containers: [Some(row), Some(after)],
            });
        } else {
            unmatched_before.push(row);
        }
    }
    for row in unmatched_before {
        let after = name_indices
            .as_ref()
            .and_then(|[before, after]| {
                if before.get(row.name).copied().flatten() != Some(row.id) {
                    return None;
                }
                let id = (*after.get(row.name)?)?;
                // Old aliases count against uniqueness, but a pair must share its latest recorded name.
                (after_by_id.get(id)?.name == row.name).then_some(id)
            })
            .and_then(|id| after_by_id.remove(id));
        let matched_by = if after.is_some() {
            MatchKind::Name
        } else {
            MatchKind::BeforeOnly
        };
        pairs.push(Pair {
            matched_by,
            containers: [Some(row), after],
        });
    }
    pairs.extend(after_by_id.into_values().map(|row| Pair {
        matched_by: MatchKind::AfterOnly,
        containers: [None, Some(row)],
    }));
    pairs
}

fn unique_names<'a>(rows: &[ContainerSummary<'a>]) -> BTreeMap<&'a str, Option<&'a str>> {
    let mut names = BTreeMap::new();
    for row in rows {
        for name in row.names() {
            names
                .entry(name)
                .and_modify(|id| *id = None)
                .or_insert(Some(row.id));
        }
    }
    names
}

impl Comparison<'_> {
    pub fn write(&self, mut out: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut out, self).map_err(io::Error::other)?;
        writeln!(out)
    }
}
