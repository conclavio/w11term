use super::{CallStats, ReportStats, Summary, SummarySort, Trace};
use anyhow::{Result, ensure};
use serde::{Serialize, Serializer};
use std::{
    borrow::Cow,
    collections::HashMap,
    io::{self, BufWriter, Write},
    sync::Arc,
};

pub struct SummaryComparison {
    traces: [Arc<Trace>; 2],
    summaries: [Summary; 2],
    sort: SummarySort,
    filter: String,
    rows: Vec<Change>,
}

struct Change {
    syscall: Arc<str>,
    sides: [Option<usize>; 2],
    counts: CountDeltas,
    timing: TimingDeltas,
}

#[derive(Serialize)]
struct CountDeltas {
    call_delta: i64,
    error_delta: i64,
    incomplete_call_delta: i64,
}

struct TimingDeltas {
    total_ns: Option<i128>,
    max_ns: Option<i128>,
}

impl SummaryComparison {
    pub fn new(
        traces: [Arc<Trace>; 2],
        pids: [Option<u32>; 2],
        sort: SummarySort,
        filter: &str,
    ) -> Result<Self> {
        let summaries = std::array::from_fn(|side| traces[side].summarize(pids[side]));
        for (summary, label) in summaries.iter().zip(["working", "failing"]) {
            if let Some(pid) = summary.pid {
                ensure!(
                    summary.calls != 0 || summary.other_events != 0,
                    "PID {pid} was not found in the {label} trace"
                );
            }
        }
        let filter = filter.trim().to_owned();
        let needle = filter.to_ascii_lowercase();
        let mut by_name = HashMap::<Arc<str>, [Option<usize>; 2]>::new();
        for (side, summary) in summaries.iter().enumerate() {
            for (index, row) in summary.rows.iter().enumerate() {
                if row.syscall.to_ascii_lowercase().contains(&needle) {
                    by_name.entry(row.syscall.clone()).or_default()[side] = Some(index);
                }
            }
        }
        let mut rows: Vec<_> = by_name
            .into_iter()
            .map(|(syscall, sides)| {
                let stats = std::array::from_fn(|side| {
                    sides[side].map(|index| &summaries[side].rows[index])
                });
                let count_delta = |field: fn(&CallStats) -> usize| {
                    let [working, failing] = stats.map(|row| row.map_or(0, field));
                    failing as i64 - working as i64
                };
                Change {
                    syscall,
                    sides,
                    counts: CountDeltas {
                        call_delta: count_delta(|row| row.calls),
                        error_delta: count_delta(|row| row.errors),
                        incomplete_call_delta: count_delta(|row| row.incomplete_calls),
                    },
                    timing: TimingDeltas::new(stats),
                }
            })
            .collect();
        rows.sort_unstable_by(|left, right| {
            right
                .rank(sort)
                .cmp(&left.rank(sort))
                .then_with(|| left.syscall.cmp(&right.syscall))
        });
        Ok(Self {
            traces,
            summaries,
            sort,
            filter,
            rows,
        })
    }

    pub fn write_json(&self, output: impl Write) -> io::Result<()> {
        let [working, failing] =
            std::array::from_fn(|side| Source::new(&self.traces[side], &self.summaries[side]));
        let mut output = BufWriter::new(output);
        serde_json::to_writer(
            &mut output,
            &Report {
                schema_version: 1,
                working,
                failing,
                sort: self.sort,
                filter: &self.filter,
                syscalls: Rows(self),
            },
        )?;
        output.write_all(b"\n")?;
        output.flush()
    }
}

impl Change {
    fn rank(&self, sort: SummarySort) -> Option<u128> {
        match sort {
            SummarySort::Total => self.timing.total_ns.map(i128::unsigned_abs),
            SummarySort::Slowest => self.timing.max_ns.map(i128::unsigned_abs),
            SummarySort::Calls => Some(u128::from(self.counts.call_delta.unsigned_abs())),
            SummarySort::Errors => Some(u128::from(self.counts.error_delta.unsigned_abs())),
        }
    }
}

impl TimingDeltas {
    fn new(stats: [Option<&CallStats>; 2]) -> Self {
        let [working, failing] = stats.map(|row| match row {
            None => Some(0),
            Some(row) => row
                .timing
                .as_ref()
                .filter(|time| time.calls == row.calls)
                .map(|time| time.total_ns),
        });
        // The trace record cap bounds the sum well below i128::MAX.
        let total_ns = working
            .zip(failing)
            .map(|(working, failing)| failing as i128 - working as i128);
        let max_ns = total_ns.and_then(|_| {
            let [Some(working), Some(failing)] = stats else {
                return None;
            };
            let working = working.timing.as_ref()?.max_ns;
            let failing = failing.timing.as_ref()?.max_ns;
            Some(i128::from(failing) - i128::from(working))
        });
        Self { total_ns, max_ns }
    }
}

#[derive(Serialize)]
struct Source<'a> {
    file_names: Vec<Cow<'a, str>>,
    pid: Option<u32>,
    calls: usize,
    errors: usize,
    incomplete_calls: usize,
    other_events: usize,
    timed_calls: usize,
    total_duration_ns: Option<String>,
}

impl<'a> Source<'a> {
    fn new(trace: &'a Trace, summary: &Summary) -> Self {
        Self {
            file_names: trace
                .sources
                .iter()
                .map(|source| {
                    source
                        .path
                        .file_name()
                        .unwrap_or(source.path.as_os_str())
                        .to_string_lossy()
                })
                .collect(),
            pid: summary.pid,
            calls: summary.calls,
            errors: summary.errors,
            incomplete_calls: summary.incomplete_calls,
            other_events: summary.other_events,
            timed_calls: summary.timed_calls,
            total_duration_ns: (summary.timed_calls != 0).then(|| summary.total_ns.to_string()),
        }
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    working: Source<'a>,
    failing: Source<'a>,
    sort: SummarySort,
    filter: &'a str,
    syscalls: Rows<'a>,
}

struct Rows<'a>(&'a SummaryComparison);

impl Serialize for Rows<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let comparison = self.0;
        serializer.collect_seq(comparison.rows.iter().map(|change| {
            let [working, failing] = std::array::from_fn(|side| {
                change.sides[side].map(|index| {
                    ReportStats::new(
                        &comparison.summaries[side].rows[index],
                        &comparison.traces[side],
                    )
                })
            });
            Row {
                syscall: &change.syscall,
                working,
                failing,
                counts: &change.counts,
                total_duration_delta_ns: change.timing.total_ns.map(|value| value.to_string()),
                max_duration_delta_ns: change.timing.max_ns.map(|value| value.to_string()),
            }
        }))
    }
}

#[derive(Serialize)]
struct Row<'a> {
    syscall: &'a str,
    working: Option<ReportStats<'a>>,
    failing: Option<ReportStats<'a>>,
    #[serde(flatten)]
    counts: &'a CountDeltas,
    total_duration_delta_ns: Option<String>,
    max_duration_delta_ns: Option<String>,
}
