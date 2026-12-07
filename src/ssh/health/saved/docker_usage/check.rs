use super::{Change, Endpoint, Report, Scope, Selection, Sort};
use crate::ssh::health::saved::Outcome;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    borrow::Cow,
    cmp::Reverse,
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Copy)]
pub struct Budget {
    pub metric: Sort,
    /// Bytes for memory used, hundredths of a percent (or percentage point for an increase).
    pub maximum: u64,
}

impl Budget {
    pub fn parse(metric: Sort, text: &str) -> Option<Self> {
        let maximum = match metric {
            Sort::Memory if text.bytes().all(|byte| byte.is_ascii_digit()) => text.parse().ok()?,
            Sort::Memory => return None,
            Sort::Cpu | Sort::MemoryLimit => {
                crate::diagnostic_text::parse_unsigned_hundredths(text)?
            }
        };
        Some(Self { metric, maximum })
    }
}

#[derive(Serialize)]
pub struct CheckReport<'a> {
    kind: &'static str,
    schema_version: u8,
    pub outcome: Outcome,
    endpoint: &'a Endpoint,
    before: Capture<'a>,
    after: Capture<'a>,
    filter: &'a str,
    selected_containers: usize,
    reasons: Vec<Reason>,
    checks: Vec<MetricCheck<'a>>,
}

#[derive(Serialize)]
struct Capture<'a> {
    name: Cow<'a, str>,
    sampled_at: &'a str,
    stale: bool,
    scope: &'a Scope,
}

impl<'a> Capture<'a> {
    fn new(report: &'a Report, path: &'a Path) -> Self {
        Self {
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy(),
            sampled_at: &report.sampled_at,
            stale: report.stale,
            scope: &report.scope,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum Reason {
    StaleSnapshot,
    DifferentCaptureScopes,
    NoSelectedContainers,
}

#[derive(Serialize)]
struct MetricCheck<'a> {
    metric: Sort,
    unit: &'static str,
    maximum: u64,
    outcome: Outcome,
    measured_containers: usize,
    missing_container_ids: Vec<&'a str>,
    over_limit_container_ids: Vec<&'a str>,
    largest_increase: Option<Increase<'a>>,
}

#[derive(Serialize)]
struct Increase<'a> {
    container_id: &'a str,
    before: u64,
    after: u64,
    increase: u64,
}

impl<'a> MetricCheck<'a> {
    fn evaluate(budget: Budget, changes: &[Change<'a>], comparable: bool) -> Self {
        let mut missing_container_ids = Vec::new();
        let mut over_limit_container_ids = Vec::new();
        let mut largest_increase: Option<Increase<'a>> = None;
        for change in changes {
            let container_id = change.row().id.as_str();
            let Some((before, after)) = change.readings(budget.metric) else {
                missing_container_ids.push(container_id);
                continue;
            };
            let increase = after.saturating_sub(before);
            if increase > budget.maximum {
                over_limit_container_ids.push(container_id);
            }
            let key = (increase, Reverse(container_id));
            if largest_increase
                .as_ref()
                .is_none_or(|current| key > (current.increase, Reverse(current.container_id)))
            {
                largest_increase = Some(Increase {
                    container_id,
                    before,
                    after,
                    increase,
                });
            }
        }
        let measured_containers = changes.len() - missing_container_ids.len();
        let outcome = if !comparable {
            Outcome::Inconclusive
        } else if !over_limit_container_ids.is_empty() {
            Outcome::Exceeded
        } else if measured_containers == changes.len() {
            Outcome::Passed
        } else {
            Outcome::Inconclusive
        };
        let unit = match budget.metric {
            Sort::Memory => "bytes",
            Sort::Cpu | Sort::MemoryLimit => "hundredths-of-a-percentage-point",
        };
        missing_container_ids.sort_unstable();
        over_limit_container_ids.sort_unstable();
        Self {
            metric: budget.metric,
            unit,
            maximum: budget.maximum,
            outcome,
            measured_containers,
            missing_container_ids,
            over_limit_container_ids,
            largest_increase,
        }
    }
}

impl Report {
    pub fn check_increases<'a>(
        &'a self,
        after: &'a Self,
        [before_path, after_path]: [&'a Path; 2],
        filter: &'a str,
        budgets: &[Budget],
    ) -> Result<CheckReport<'a>> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one Docker usage budget"
        );
        let mut selected = self.compare(after)?;
        Selection {
            query: filter,
            sort: Sort::Cpu,
            changes_only: false,
        }
        .apply(&mut selected);
        let mut reasons = Vec::new();
        if self.stale || after.stale {
            reasons.push(Reason::StaleSnapshot);
        }
        if self.scope != after.scope {
            reasons.push(Reason::DifferentCaptureScopes);
        }
        if selected.is_empty() {
            reasons.push(Reason::NoSelectedContainers);
        }
        let checks: Vec<_> = budgets
            .iter()
            .map(|&budget| MetricCheck::evaluate(budget, &selected, reasons.is_empty()))
            .collect();
        let outcome = if checks
            .iter()
            .any(|check| check.outcome == Outcome::Exceeded)
        {
            Outcome::Exceeded
        } else if checks.iter().all(|check| check.outcome == Outcome::Passed) {
            Outcome::Passed
        } else {
            Outcome::Inconclusive
        };
        Ok(CheckReport {
            kind: "w11term-docker-usage-check",
            schema_version: 1,
            outcome,
            endpoint: &self.endpoint,
            before: Capture::new(self, before_path),
            after: Capture::new(after, after_path),
            filter,
            selected_containers: selected.len(),
            reasons,
            checks,
        })
    }
}

impl CheckReport<'_> {
    pub fn write(&self, mut out: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut out, self).map_err(io::Error::other)?;
        writeln!(out)
    }
}
