use super::{SummaryComparison, SummarySort};
use crate::syscall_trace::{Filter, Trace};
use serde::Serialize;
use std::cmp::Reverse;

pub struct SummaryBudget {
    pub metric: SummarySort,
    /// The largest allowed increase per syscall, in nanoseconds or calls.
    pub maximum: u64,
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
    metric: SummarySort,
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
    fn new(metric: SummarySort, value: u128) -> Self {
        match metric {
            SummarySort::Total | SummarySort::Slowest => Self::Nanoseconds(value.to_string()),
            SummarySort::Calls | SummarySort::Errors => Self::Count(value),
        }
    }
}

#[derive(Serialize)]
struct Increase<'a> {
    syscall: &'a str,
    delta: Amount,
}

impl<'a> BudgetReport<'a> {
    pub(super) fn evaluate(comparison: &'a SummaryComparison, budgets: &[SummaryBudget]) -> Self {
        let [working_incomplete_records, failing_incomplete_records] =
            std::array::from_fn(|side| {
                incomplete_records(&comparison.traces[side], comparison.summaries[side].pid)
            });
        let incomplete = working_incomplete_records != 0 || failing_incomplete_records != 0;
        let limits: Vec<_> = budgets
            .iter()
            .map(|budget| {
                let metric = budget.metric;
                let mut unavailable_syscalls = 0;
                let mut largest = None;
                for row in &comparison.rows {
                    if let Some(value) = row.delta(metric) {
                        if value > 0 {
                            let candidate = (value as u128, Reverse(row.syscall.as_ref()));
                            largest = Some(largest.map_or(candidate, |prior| candidate.max(prior)));
                        }
                    } else {
                        unavailable_syscalls += 1;
                    }
                }
                let status = if largest.is_some_and(|(value, _)| value > u128::from(budget.maximum))
                {
                    SummaryBudgetStatus::Exceeded
                } else if comparison.rows.is_empty() || incomplete || unavailable_syscalls != 0 {
                    SummaryBudgetStatus::Inconclusive
                } else {
                    SummaryBudgetStatus::Passed
                };
                Limit {
                    metric,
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
