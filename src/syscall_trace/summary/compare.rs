use super::{
    CallStats, CaptureCoverage, CaptureOutcome, CapturePresetMismatch, ErrorStats, Evidence,
    ReportStats, Summary, SummarySort, Trace,
};
use anyhow::{Result, ensure};
use serde::{Serialize, Serializer};
use std::{
    borrow::Cow,
    collections::HashMap,
    io::{self, BufWriter, Write},
    sync::Arc,
};

mod budgets;
use budgets::BudgetReport;
pub use budgets::{SummaryBudget, SummaryBudgetMetric, SummaryBudgetStatus};

pub struct SummaryComparison {
    traces: [Arc<Trace>; 2],
    summaries: [Arc<Summary>; 2],
    sort: SummarySort,
    filter: String,
    rows: Vec<SummaryChange>,
}

pub struct SummaryChange {
    pub syscall: Arc<str>,
    sides: [Option<usize>; 2],
    counts: CountDeltas,
    timing: TimingDeltas,
    errnos: Vec<ErrnoChange>,
}

#[derive(Serialize)]
pub struct CountDeltas {
    pub call_delta: i64,
    pub error_delta: i64,
    pub incomplete_call_delta: i64,
}

pub struct TimingDeltas {
    pub total_ns: Option<i128>,
    pub max_ns: Option<i128>,
}

pub struct ErrnoChange {
    pub errno: Arc<str>,
    pub sides: [Option<ErrorStats>; 2],
}

impl SummaryComparison {
    pub fn new(
        traces: [Arc<Trace>; 2],
        pids: [Option<u32>; 2],
        sort: SummarySort,
        filter: &str,
    ) -> Result<Self> {
        let summaries = std::array::from_fn(|side| Arc::new(traces[side].summarize(pids[side])));
        Self::rank(traces, summaries, sort, filter)
    }

    pub fn update(&self, pids: [Option<u32>; 2], sort: SummarySort, filter: &str) -> Result<Self> {
        let summaries = std::array::from_fn(|side| {
            let summary = &self.summaries[side];
            if summary.pid == pids[side] {
                summary.clone()
            } else {
                Arc::new(self.traces[side].summarize(pids[side]))
            }
        });
        Self::rank(self.traces.clone(), summaries, sort, filter)
    }

    fn rank(
        traces: [Arc<Trace>; 2],
        summaries: [Arc<Summary>; 2],
        sort: SummarySort,
        filter: &str,
    ) -> Result<Self> {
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
                if needle.is_empty() || row.syscall.to_ascii_lowercase().contains(&needle) {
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
                SummaryChange {
                    syscall,
                    sides,
                    counts: CountDeltas {
                        call_delta: count_delta(|row| row.calls),
                        error_delta: count_delta(|row| row.errors),
                        incomplete_call_delta: count_delta(|row| row.incomplete_calls),
                    },
                    timing: TimingDeltas::new(stats),
                    errnos: ErrnoChange::compare(stats),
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

    pub fn pids(&self) -> [Option<u32>; 2] {
        self.summaries.each_ref().map(|summary| summary.pid)
    }

    pub fn sort(&self) -> SummarySort {
        self.sort
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn rows(&self) -> &[SummaryChange] {
        &self.rows
    }

    pub fn source(&self, side: usize) -> (&Arc<Trace>, &Summary) {
        (&self.traces[side], &self.summaries[side])
    }

    pub fn stats(&self, row: usize, side: usize) -> Option<&CallStats> {
        let index = self.rows.get(row)?.sides.get(side).copied().flatten()?;
        self.summaries[side].rows.get(index)
    }

    fn errno_delta(&self, row: &SummaryChange, errno: &str) -> i64 {
        ErrorStats::delta(std::array::from_fn(|side| {
            let index = row.sides[side]?;
            self.summaries[side].rows[index].errnos.get(errno).copied()
        }))
    }

    pub fn write_json(&self, output: impl Write) -> io::Result<()> {
        self.write_report(CaptureCoverage::new(&self.traces), None, output)
    }

    pub fn write_json_with_budgets(
        &self,
        budgets: &[SummaryBudget],
        output: impl Write,
    ) -> io::Result<SummaryBudgetStatus> {
        let coverage = CaptureCoverage::new(&self.traces);
        let report = BudgetReport::evaluate(self, budgets, coverage.inconclusive());
        let status = report.status;
        self.write_report(coverage, Some(report), output)?;
        Ok(status)
    }

    fn write_report(
        &self,
        coverage: CaptureCoverage,
        budget_check: Option<BudgetReport<'_>>,
        output: impl Write,
    ) -> io::Result<()> {
        let [working, failing] = coverage.outcomes;
        let mut output = BufWriter::new(output);
        serde_json::to_writer(
            &mut output,
            &Report {
                schema_version: 1,
                working: Source::new(&self.traces[0], &self.summaries[0], working),
                failing: Source::new(&self.traces[1], &self.summaries[1], failing),
                sort: self.sort,
                filter: &self.filter,
                capture_preset_mismatch: coverage.preset_mismatch,
                budget_check,
                syscalls: Rows(self),
            },
        )?;
        output.write_all(b"\n")?;
        output.flush()
    }
}

impl SummaryChange {
    pub fn counts(&self) -> &CountDeltas {
        &self.counts
    }

    pub fn timing(&self) -> &TimingDeltas {
        &self.timing
    }

    pub fn errnos(&self) -> &[ErrnoChange] {
        &self.errnos
    }

    fn rank(&self, sort: SummarySort) -> Option<u128> {
        self.delta(sort).map(i128::unsigned_abs)
    }

    fn delta(&self, sort: SummarySort) -> Option<i128> {
        match sort {
            SummarySort::Total => self.timing.total_ns,
            SummarySort::Slowest => self.timing.max_ns,
            SummarySort::Calls => Some(i128::from(self.counts.call_delta)),
            SummarySort::Errors => Some(i128::from(self.counts.error_delta)),
        }
    }
}

impl ErrnoChange {
    fn compare(stats: [Option<&CallStats>; 2]) -> Vec<Self> {
        let mut by_errno = HashMap::<Arc<str>, [Option<ErrorStats>; 2]>::new();
        for (side, row) in stats.into_iter().enumerate() {
            if let Some(row) = row {
                for (errno, stats) in &row.errnos {
                    by_errno.entry(errno.clone()).or_default()[side] = Some(*stats);
                }
            }
        }
        let mut errnos: Vec<_> = by_errno
            .into_iter()
            .map(|(errno, sides)| Self { errno, sides })
            .collect();
        errnos.sort_unstable_by(|left, right| {
            right
                .delta()
                .unsigned_abs()
                .cmp(&left.delta().unsigned_abs())
                .then_with(|| left.errno.cmp(&right.errno))
        });
        errnos
    }

    pub fn delta(&self) -> i64 {
        ErrorStats::delta(self.sides)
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
    #[serde(skip_serializing_if = "Option::is_none")]
    capture_outcome: Option<CaptureOutcome>,
}

impl<'a> Source<'a> {
    fn new(trace: &'a Trace, summary: &Summary, capture_outcome: Option<CaptureOutcome>) -> Self {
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
            capture_outcome,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    capture_preset_mismatch: Option<CapturePresetMismatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    budget_check: Option<BudgetReport<'a>>,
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
                errno_changes: Errnos {
                    rows: change.errnos(),
                    traces: &comparison.traces,
                },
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
    #[serde(skip_serializing_if = "Errnos::is_empty")]
    errno_changes: Errnos<'a>,
}

struct Errnos<'a> {
    rows: &'a [ErrnoChange],
    traces: &'a [Arc<Trace>; 2],
}

impl Errnos<'_> {
    fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

impl Serialize for Errnos<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.rows.iter().map(|row| {
            let [working, failing] = std::array::from_fn(|side| {
                row.sides[side].map(|stats| ErrnoStats {
                    count: stats.count,
                    later_successes: stats.later_successes,
                    first: Evidence::new(&self.traces[side], stats.first_event),
                })
            });
            ErrnoRow {
                errno: &row.errno,
                count_delta: row.delta(),
                working,
                failing,
            }
        }))
    }
}

#[derive(Serialize)]
struct ErrnoRow<'a> {
    errno: &'a str,
    count_delta: i64,
    working: Option<ErrnoStats<'a>>,
    failing: Option<ErrnoStats<'a>>,
}

#[derive(Serialize)]
struct ErrnoStats<'a> {
    count: usize,
    later_successes: usize,
    first: Evidence<'a>,
}
