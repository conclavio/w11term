use super::*;
use serde::Serializer;
use std::collections::BTreeMap;
use std::io::{self, Write};

mod compare;
pub use compare::{
    CountDeltas, ErrnoChange, SummaryBudget, SummaryBudgetMetric, SummaryBudgetStatus,
    SummaryChange, SummaryComparison, TimingDeltas,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SummarySort {
    #[default]
    Total,
    Slowest,
    Calls,
    Errors,
    P95,
}

impl SummarySort {
    pub const CHOICES: [(&'static str, &'static str, Self); 5] = [
        ("Total recorded time", "total", Self::Total),
        ("Slowest call", "slowest", Self::Slowest),
        ("Call count", "calls", Self::Calls),
        ("Error count", "errors", Self::Errors),
        ("95th percentile", "p95", Self::P95),
    ];
}

pub struct Timing {
    pub calls: usize,
    pub total_ns: u128,
    pub max_ns: u64,
    pub p50_duration_ns: u64,
    pub p95_duration_ns: u64,
    pub p99_duration_ns: u64,
    pub slowest_event: usize,
}

pub struct CallStats {
    pub syscall: Arc<str>,
    pub calls: usize,
    pub errors: usize,
    pub incomplete_calls: usize,
    pub timing: Option<Timing>,
    errnos: BTreeMap<Arc<str>, ErrorStats>,
}

impl CallStats {
    pub fn p50_duration_ns(&self) -> Option<u64> {
        self.timing.as_ref().map(|time| time.p50_duration_ns)
    }

    pub fn p95_duration_ns(&self) -> Option<u64> {
        self.timing.as_ref().map(|time| time.p95_duration_ns)
    }

    pub fn p99_duration_ns(&self) -> Option<u64> {
        self.timing.as_ref().map(|time| time.p99_duration_ns)
    }
}

// For n measured calls, the nearest rank is ceil(p * n / 100), starting at
// one. MAX_RECORDS bounds the product. Selection avoids a full sort and
// keeps each observed nanosecond value exact, even above f64 precision.
fn percentiles(durations: &mut [u64]) -> [u64; 3] {
    debug_assert!(!durations.is_empty() && durations.len() <= MAX_RECORDS);
    [50usize, 95, 99].map(|p| {
        let rank = (p * durations.len()).div_ceil(100);
        *durations.select_nth_unstable(rank - 1).1
    })
}

#[derive(Clone, Copy)]
pub struct ErrorStats {
    pub count: usize,
    pub later_successes: usize,
    pub first_event: usize,
}

impl ErrorStats {
    fn delta(sides: [Option<Self>; 2]) -> i64 {
        let [working, failing] = sides.map(|stats| stats.map_or(0, |stats| stats.count));
        failing as i64 - working as i64
    }
}

pub struct Summary {
    pub pid: Option<u32>,
    pub calls: usize,
    pub errors: usize,
    pub incomplete_calls: usize,
    pub other_events: usize,
    pub timed_calls: usize,
    pub total_ns: u128,
    pub rows: Vec<CallStats>,
}

impl Trace {
    /// Use a row in this trace's summary, before applying the display sort.
    /// Return event indices in trace order, including all ties at the observed
    /// percentile. A resumed call has one index and both original records.
    pub fn calls_at_or_above_p95(&self, summary: &Summary, row: usize) -> Vec<usize> {
        let Some(stats) = summary.rows.get(row) else {
            return Vec::new();
        };
        let Some(cutoff) = stats.p95_duration_ns() else {
            return Vec::new();
        };
        // A group can straddle the cutoff and include untimed calls.
        self.events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| {
                ((summary.pid.is_none() || event.pid == summary.pid)
                    && event.name == stats.syscall
                    && matches!(
                        event.outcome,
                        Outcome::Success | Outcome::ZeroRead | Outcome::Error
                    )
                    && event.duration.is_some_and(|ns| ns >= cutoff))
                .then_some(index)
            })
            .collect()
    }

    pub fn summarize(&self, pid: Option<u32>) -> Summary {
        let mut summary = Summary {
            pid,
            calls: 0,
            errors: 0,
            incomplete_calls: 0,
            other_events: 0,
            timed_calls: 0,
            total_ns: 0,
            rows: Vec::new(),
        };
        let mut by_name = HashMap::new();
        for (index, event) in self.events.iter().enumerate() {
            if pid.is_some() && event.pid != pid {
                continue;
            }
            if !matches!(
                event.outcome,
                Outcome::Success | Outcome::ZeroRead | Outcome::Error | Outcome::Incomplete
            ) || !syscall_name(&event.name)
                || &*event.name == "Signal"
            {
                summary.other_events += 1;
                continue;
            }
            let (row, durations) = by_name.entry(event.name.as_ref()).or_insert_with(|| {
                (
                    CallStats {
                        syscall: event.name.clone(),
                        calls: 0,
                        errors: 0,
                        incomplete_calls: 0,
                        timing: None,
                        errnos: BTreeMap::new(),
                    },
                    Vec::new(),
                )
            });
            summary.calls += 1;
            row.calls += 1;
            if event.outcome == Outcome::Incomplete {
                row.incomplete_calls += 1;
                summary.incomplete_calls += 1;
                continue;
            }
            if event.outcome == Outcome::Error {
                row.errors += 1;
                summary.errors += 1;
                if let Some(errno) = &event.error {
                    let stats = row.errnos.entry(errno.clone()).or_insert(ErrorStats {
                        count: 0,
                        later_successes: 0,
                        first_event: index,
                    });
                    stats.count += 1;
                    stats.later_successes += usize::from(event.later_success);
                }
            }
            if let Some(ns) = event.duration {
                let timing = row.timing.get_or_insert(Timing {
                    calls: 0,
                    total_ns: 0,
                    max_ns: ns,
                    p50_duration_ns: ns,
                    p95_duration_ns: ns,
                    p99_duration_ns: ns,
                    slowest_event: index,
                });
                // A singleton needs no allocation. When the second timed
                // call arrives, the first duration is still the maximum.
                if timing.calls > 0 {
                    if timing.calls == 1 {
                        durations.push(timing.max_ns);
                    }
                    durations.push(ns);
                }
                timing.calls += 1;
                timing.total_ns += u128::from(ns);
                if ns > timing.max_ns {
                    timing.max_ns = ns;
                    timing.slowest_event = index;
                }
                summary.timed_calls += 1;
                summary.total_ns += u128::from(ns);
            }
        }
        summary.rows = by_name
            .into_values()
            .map(|(mut row, mut durations)| {
                if let Some(time) = &mut row.timing
                    && time.calls > 1
                {
                    debug_assert_eq!(time.calls, durations.len());
                    [
                        time.p50_duration_ns,
                        time.p95_duration_ns,
                        time.p99_duration_ns,
                    ] = percentiles(&mut durations);
                }
                row
            })
            .collect();
        summary
    }
}

impl Summary {
    pub fn order(&self, sort: SummarySort) -> Vec<usize> {
        let key = |row: &CallStats| match sort {
            SummarySort::Total => row.timing.as_ref().map(|time| time.total_ns),
            SummarySort::Slowest => row.timing.as_ref().map(|time| u128::from(time.max_ns)),
            SummarySort::Calls => Some(row.calls as u128),
            SummarySort::Errors => Some(row.errors as u128),
            SummarySort::P95 => row.p95_duration_ns().map(u128::from),
        };
        let mut order: Vec<_> = (0..self.rows.len()).collect();
        order.sort_unstable_by(|&a, &b| {
            let a = &self.rows[a];
            let b = &self.rows[b];
            key(b).cmp(&key(a)).then_with(|| a.syscall.cmp(&b.syscall))
        });
        order
    }

    pub fn write_json(
        &self,
        trace: &Trace,
        sort: SummarySort,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        serde_json::to_writer(
            &mut *output,
            &Report {
                schema_version: 1,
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
                pid: self.pid,
                capture_outcome: trace
                    .capture_outcome()
                    .filter(|outcome| outcome.thread_only.is_some()),
                sort,
                calls: self.calls,
                errors: self.errors,
                incomplete_calls: self.incomplete_calls,
                other_events: self.other_events,
                timed_calls: self.timed_calls,
                total_duration_ns: (self.timed_calls != 0).then(|| self.total_ns.to_string()),
                syscalls: Rows {
                    summary: self,
                    trace,
                    order: self.order(sort),
                },
            },
        )?;
        output.write_all(b"\n")
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u8,
    file_names: Vec<std::borrow::Cow<'a, str>>,
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture_outcome: Option<CaptureOutcome>,
    sort: SummarySort,
    calls: usize,
    errors: usize,
    incomplete_calls: usize,
    other_events: usize,
    timed_calls: usize,
    total_duration_ns: Option<String>,
    syscalls: Rows<'a>,
}

struct Rows<'a> {
    summary: &'a Summary,
    trace: &'a Trace,
    order: Vec<usize>,
}

impl Serialize for Rows<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.order.iter().map(|&index| {
            let row = &self.summary.rows[index];
            Row {
                syscall: &row.syscall,
                stats: ReportStats::new(row, self.trace),
            }
        }))
    }
}

#[derive(Serialize)]
struct Row<'a> {
    syscall: &'a str,
    #[serde(flatten)]
    stats: ReportStats<'a>,
}

#[derive(Serialize)]
struct ReportStats<'a> {
    calls: usize,
    errors: usize,
    incomplete_calls: usize,
    timed_calls: usize,
    total_duration_ns: Option<String>,
    max_duration_ns: Option<String>,
    p50_duration_ns: Option<String>,
    p95_duration_ns: Option<String>,
    p99_duration_ns: Option<String>,
    slowest: Option<Evidence<'a>>,
}

impl<'a> ReportStats<'a> {
    fn new(row: &CallStats, trace: &'a Trace) -> Self {
        let time = row.timing.as_ref();
        Self {
            calls: row.calls,
            errors: row.errors,
            incomplete_calls: row.incomplete_calls,
            timed_calls: time.map_or(0, |time| time.calls),
            total_duration_ns: time.map(|time| time.total_ns.to_string()),
            max_duration_ns: time.map(|time| time.max_ns.to_string()),
            p50_duration_ns: row.p50_duration_ns().map(|ns| ns.to_string()),
            p95_duration_ns: row.p95_duration_ns().map(|ns| ns.to_string()),
            p99_duration_ns: row.p99_duration_ns().map(|ns| ns.to_string()),
            slowest: time.map(|time| Evidence::new(trace, time.slowest_event)),
        }
    }
}

#[derive(Serialize)]
struct Evidence<'a> {
    pid: Option<u32>,
    outcome: Outcome,
    errno: Option<&'a str>,
    sources: Vec<SourceLine>,
}

impl<'a> Evidence<'a> {
    fn new(trace: &'a Trace, index: usize) -> Self {
        let event = &trace.events[index];
        Self {
            pid: event.pid,
            outcome: event.outcome,
            errno: event.error.as_deref(),
            sources: event
                .originals()
                .map(|raw| SourceLine {
                    file: raw.source_number(),
                    line: raw.line,
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct SourceLine {
    file: usize,
    line: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(records: &str) -> Trace {
        Trace::parse(vec![Source {
            path: "read.strace".into(),
            pid: None,
            bytes: records.as_bytes().to_vec(),
        }])
        .unwrap()
    }

    fn row(summary: &Summary, name: &str) -> usize {
        summary
            .rows
            .iter()
            .position(|row| row.syscall.as_ref() == name)
            .unwrap()
    }

    #[test]
    fn p95_matches_individual_calls_in_trace_order_for_the_applied_pid() {
        let mut records = "30 read(3, \"a\", 1) = 1 <0.000002>\n".repeat(17);
        records.push_str(concat!(
            "30 read(3,  <unfinished ...>\n",
            "31 read(3, \"x\", 1) = 1 <0.000006>\n",
            "30 <... read resumed>\"b\", 1) = 1 <0.000003>\n",
            "30 read(3, \"c\", 1) = 1 <0.000004>\n",
            "30 read(3, \"\", 1) = -1 EIO (Input/output error) <0.000003>\n",
            "30 pread64(3, \"d\", 1, 0) = 1 <0.000999>\n",
            "30 read(3, \"e\", 1) = 1\n",
            "30 read(3, \"\", 1) = ? <0.009999>\n",
        ));
        let trace = trace(&records);
        // The first group includes seventeen faster calls and the resume.
        assert_eq!(trace.groups()[0].range, 0..18);
        let scoped = trace.summarize(Some(30));
        let read = row(&scoped, "read");
        assert_eq!(scoped.rows[read].p95_duration_ns(), Some(3_000));
        let hits = trace.calls_at_or_above_p95(&scoped, read);
        assert_eq!(hits, [17, 19, 20]);
        let lines: Vec<_> = trace.events()[hits[0]]
            .originals()
            .map(|raw| raw.line)
            .collect();
        assert_eq!(lines, [18, 20]);
        assert_eq!(trace.events()[hits[2]].outcome, Outcome::Error);
        let all = trace.summarize(None);
        assert_eq!(
            trace.calls_at_or_above_p95(&all, row(&all, "read")),
            [18, 19]
        );
    }

    #[test]
    fn p95_keeps_zero_duration_ties_and_omits_unmeasured_calls() {
        let mut records = "read(3, \"\", 1) = 0 <0.000000>\n".repeat(65);
        records.push_str("read(3, \"\", 1) = 0\nclose(3) = 0\n");
        let trace = trace(&records);
        let summary = trace.summarize(None);
        let hits = trace.calls_at_or_above_p95(&summary, row(&summary, "read"));
        assert!(hits.into_iter().eq(0..65));
        assert!(
            trace
                .calls_at_or_above_p95(&summary, row(&summary, "close"))
                .is_empty()
        );
        assert!(
            trace
                .calls_at_or_above_p95(&summary, summary.rows.len())
                .is_empty()
        );
    }

    #[test]
    fn nearest_ranks_use_measured_values_even_for_ties_and_extremes() {
        assert_eq!(percentiles(&mut [0]), [0; 3]);
        assert_eq!(percentiles(&mut [u64::MAX, 0]), [0, u64::MAX, u64::MAX]);
        assert_eq!(percentiles(&mut [9, 1, 9]), [9; 3]);
        let mut calls: Vec<_> = (1..=100).rev().collect();
        calls[0] = u64::MAX;
        assert_eq!(percentiles(&mut calls), [50, 95, 99]);
        calls.push(101);
        assert_eq!(percentiles(&mut calls), [51, 96, 101]);
    }

    #[test]
    fn measured_calls_are_scoped_by_syscall_and_pid_and_count_resumes_once() {
        let records = concat!(
            "30 1700000000.000000 read(3,  <unfinished ...>\n",
            "31 1700000000.000001 read(3, \"y\", 1) = 1 <0.000000>\n",
            "30 1700000000.000002 <... read resumed>\"x\", 1) = 1 <0.000002>\n",
            "30 1700000000.000003 read(3, \"\", 1) = 0 <0.000001>\n",
            "30 1700000000.000004 read(3, \"\", 1) = -1 EIO (Input/output error) <0.000003>\n",
            "30 1700000000.000005 close(3) = 0\n",
            "30 1700000000.000006 read(3, \"\", 1) = 0\n",
            "30 1700000000.000007 read(3,  <unfinished ...>\n",
        );
        let trace = Arc::new(trace(records));
        let summary = trace.summarize(Some(30));
        let read = summary
            .rows
            .iter()
            .find(|row| &*row.syscall == "read")
            .unwrap();
        assert_eq!((read.calls, read.errors, read.incomplete_calls), (5, 1, 1));
        assert_eq!(read.timing.as_ref().unwrap().calls, 3);
        assert_eq!(read.p50_duration_ns(), Some(2_000));
        assert_eq!(read.p95_duration_ns(), Some(3_000));
        assert_eq!(read.p99_duration_ns(), Some(3_000));
        let close = summary
            .rows
            .iter()
            .find(|row| &*row.syscall == "close")
            .unwrap();
        assert_eq!(close.p50_duration_ns(), None);
        let json = serde_json::to_value(ReportStats::new(close, &trace)).unwrap();
        for key in ["p50_duration_ns", "p95_duration_ns", "p99_duration_ns"] {
            assert_eq!(json.get(key), Some(&serde_json::Value::Null));
        }

        let pair = SummaryComparison::new(
            [trace.clone(), trace],
            [Some(30), Some(31)],
            SummarySort::Total,
            "read",
        )
        .unwrap();
        let mut bytes = Vec::new();
        pair.write_json(&mut bytes).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let read = &json["syscalls"][0];
        assert_eq!(read["working"]["p50_duration_ns"], "2000");
        assert_eq!(read["working"]["p95_duration_ns"], "3000");
        assert_eq!(read["working"]["p99_duration_ns"], "3000");
        for key in ["p50_duration_ns", "p95_duration_ns", "p99_duration_ns"] {
            assert_eq!(read["failing"][key], "0");
        }
    }
}
