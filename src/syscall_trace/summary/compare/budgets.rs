use super::{SummaryChange, SummaryComparison, SummarySort};
use crate::syscall_trace::{Filter, Trace, errno, syscall_name};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::cmp::Reverse;

pub struct SummaryBudget {
    metric: SummaryBudgetMetric,
    /// The largest allowed increase per syscall, in nanoseconds or calls.
    maximum: u64,
    syscall: Option<String>,
}

impl SummaryBudget {
    pub fn new(metric: SummaryBudgetMetric, maximum: u64, syscall: Option<&str>) -> Result<Self> {
        ensure!(
            syscall.is_none_or(syscall_name),
            "Choose an exact syscall name using up to 80 ASCII letters, digits, or underscores"
        );
        Ok(Self {
            metric,
            maximum,
            syscall: syscall.map(str::to_owned),
        })
    }

    pub fn same_target(&self, other: &Self) -> bool {
        self.metric == other.metric && self.syscall == other.syscall
    }
}

#[derive(PartialEq, Eq, Serialize)]
#[serde(tag = "metric", content = "errno", rename_all = "snake_case")]
pub enum SummaryBudgetMetric {
    Total,
    Slowest,
    P95,
    Calls,
    Errors,
    Errno(String),
}

impl SummaryBudgetMetric {
    pub fn for_errno(code: &str) -> Option<Self> {
        errno(code).then(|| Self::Errno(code.to_owned()))
    }

    pub fn is_duration(&self) -> bool {
        matches!(self, Self::Total | Self::Slowest | Self::P95)
    }

    fn delta(&self, comparison: &SummaryComparison, row: &SummaryChange) -> Option<i128> {
        let sort = match self {
            Self::Total => SummarySort::Total,
            Self::Slowest => SummarySort::Slowest,
            Self::P95 => SummarySort::P95,
            Self::Calls => SummarySort::Calls,
            Self::Errors => SummarySort::Errors,
            Self::Errno(code) => return Some(i128::from(comparison.errno_delta(row, code))),
        };
        row.delta(sort)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SummaryBudgetStatus {
    Passed,
    Inconclusive,
    Exceeded,
}

#[derive(Serialize)]
pub(super) struct BudgetReport<'a> {
    pub(super) status: SummaryBudgetStatus,
    selected_syscalls: usize,
    working_incomplete_records: usize,
    failing_incomplete_records: usize,
    limits: Vec<Limit<'a>>,
}

#[derive(Serialize)]
struct Limit<'a> {
    #[serde(flatten)]
    metric: &'a SummaryBudgetMetric,
    #[serde(skip_serializing_if = "Option::is_none")]
    syscall: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    matched_syscalls: Option<usize>,
    maximum: Amount,
    status: SummaryBudgetStatus,
    unavailable_syscalls: usize,
    largest_increase: Option<Increase<'a>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Amount {
    Nanoseconds(String),
    Count(u128),
}

impl Amount {
    fn new(metric: &SummaryBudgetMetric, value: u128) -> Self {
        if metric.is_duration() {
            Self::Nanoseconds(value.to_string())
        } else {
            Self::Count(value)
        }
    }
}

#[derive(Serialize)]
struct Increase<'a> {
    syscall: &'a str,
    delta: Amount,
}

impl<'a> BudgetReport<'a> {
    pub(super) fn evaluate(
        comparison: &'a SummaryComparison,
        budgets: &'a [SummaryBudget],
        capture_inconclusive: bool,
    ) -> Self {
        let [working_incomplete_records, failing_incomplete_records] =
            std::array::from_fn(|side| {
                incomplete_records(&comparison.traces[side], comparison.summaries[side].pid)
            });
        let incomplete = working_incomplete_records != 0 || failing_incomplete_records != 0;
        let limits: Vec<_> = budgets
            .iter()
            .map(|budget| {
                let metric = &budget.metric;
                let syscall = budget.syscall.as_deref();
                let mut matched_syscalls = 0;
                let mut unavailable_syscalls = 0;
                let mut largest = None;
                for row in &comparison.rows {
                    if syscall.is_some_and(|name| name != row.syscall.as_ref()) {
                        continue;
                    }
                    matched_syscalls += 1;
                    if let Some(value) = metric.delta(comparison, row) {
                        if value > 0 {
                            let candidate = (value as u128, Reverse(row.syscall.as_ref()));
                            largest = Some(largest.map_or(candidate, |prior| candidate.max(prior)));
                        }
                    } else {
                        unavailable_syscalls += 1;
                    }
                }
                let exceeded = largest.is_some_and(|(value, _)| value > u128::from(budget.maximum));
                let status = if exceeded && !capture_inconclusive {
                    SummaryBudgetStatus::Exceeded
                } else if capture_inconclusive
                    || matched_syscalls == 0
                    || incomplete
                    || unavailable_syscalls != 0
                {
                    SummaryBudgetStatus::Inconclusive
                } else {
                    SummaryBudgetStatus::Passed
                };
                Limit {
                    metric,
                    syscall,
                    matched_syscalls: syscall.map(|_| matched_syscalls),
                    maximum: Amount::new(metric, u128::from(budget.maximum)),
                    status,
                    unavailable_syscalls,
                    largest_increase: largest.map(|(value, Reverse(syscall))| Increase {
                        syscall,
                        delta: Amount::new(metric, value),
                    }),
                }
            })
            .collect();
        let status = limits
            .iter()
            .map(|limit| limit.status)
            .max()
            .unwrap_or(SummaryBudgetStatus::Passed);
        Self {
            status,
            selected_syscalls: comparison.rows.len(),
            working_incomplete_records,
            failing_incomplete_records,
            limits,
        }
    }
}

fn incomplete_records(trace: &Trace, pid: Option<u32>) -> usize {
    let Some(pid) = pid else {
        return trace.incomplete;
    };
    trace
        .events()
        .iter()
        .filter(|event| {
            (event.pid.is_none() || event.pid == Some(pid)) && event.matches(Filter::Incomplete)
        })
        .count()
}
