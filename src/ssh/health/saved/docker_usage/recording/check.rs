use super::{ContainerSummary, Endpoint, Gap, ObservedPeak, Recording, Scope, Sort};
use crate::ssh::health::saved::{Outcome, docker_usage::Budget};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
};

#[derive(Serialize)]
pub struct PeakCheckReport<'a> {
    kind: &'static str,
    schema_version: u8,
    pub outcome: Outcome,
    recording: Cow<'a, str>,
    endpoint: &'a Endpoint,
    scope: &'a Scope,
    started_at: &'a str,
    duration_seconds: u64,
    interval_seconds: u64,
    scheduled_samples: usize,
    captured_samples: usize,
    gaps: Vec<Gap>,
    filter: &'a str,
    pub selected_containers: usize,
    pub checks: Vec<MetricCheck<'a>>,
}

#[derive(Serialize)]
pub struct MetricCheck<'a> {
    pub metric: Sort,
    unit: &'static str,
    pub maximum: u64,
    pub outcome: Outcome,
    pub containers: Vec<ContainerCheck<'a>>,
}

#[derive(Serialize)]
pub struct ContainerCheck<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub outcome: Outcome,
    pub present_samples: usize,
    pub measured_samples: usize,
    pub peak: Option<ObservedPeak<'a>>,
}

impl Recording {
    pub fn check_peaks<'a>(
        &'a self,
        path: &'a Path,
        filter: &'a str,
        budgets: &[Budget],
    ) -> Result<PeakCheckReport<'a>> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one Docker usage budget"
        );
        let mut selected = self.container_summaries();
        let terms: Vec<_> = filter.split_whitespace().map(str::to_lowercase).collect();
        selected.retain(|container| terms.iter().all(|term| container.matches_term(term)));
        let observed_times = self.observed_times();
        let complete = observed_times.len() == self.scheduled_samples();
        let checks: Vec<_> = budgets
            .iter()
            .map(|&budget| MetricCheck::evaluate(budget, &selected, &observed_times, complete))
            .collect();
        Ok(PeakCheckReport {
            kind: "w11term-docker-usage-recording-check",
            schema_version: 1,
            outcome: summarize(checks.iter().map(|check| check.outcome)),
            recording: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy(),
            endpoint: self.endpoint(),
            scope: self.scope(),
            started_at: self.started_at(),
            duration_seconds: self.duration_seconds,
            interval_seconds: self.interval_seconds,
            scheduled_samples: self.scheduled_samples(),
            captured_samples: observed_times.len(),
            gaps: self.gaps().collect(),
            filter,
            selected_containers: selected.len(),
            checks,
        })
    }
}

impl<'a> MetricCheck<'a> {
    fn evaluate(
        budget: Budget,
        selected: &[ContainerSummary<'a>],
        observed_times: &BTreeMap<u64, &'a str>,
        complete: bool,
    ) -> Self {
        let mut containers: Vec<_> = selected
            .iter()
            .map(|container| {
                let metric = container
                    .metrics
                    .iter()
                    .find(|metric| metric.metric == budget.metric)
                    .expect("container summaries include each Docker usage metric");
                let peak = metric.observed_peak(observed_times);
                let outcome = if peak
                    .as_ref()
                    .is_some_and(|peak| peak.value > budget.maximum)
                {
                    Outcome::Exceeded
                } else if complete && metric.measured_samples == container.present_samples {
                    Outcome::Passed
                } else {
                    Outcome::Inconclusive
                };
                ContainerCheck {
                    id: container.id,
                    name: container.name,
                    outcome,
                    present_samples: container.present_samples,
                    measured_samples: metric.measured_samples,
                    peak,
                }
            })
            .collect();
        containers.sort_unstable_by_key(|row| {
            (Reverse(row.peak.as_ref().map(|peak| peak.value)), row.id)
        });
        Self {
            metric: budget.metric,
            unit: budget.metric.absolute_unit(),
            maximum: budget.maximum,
            outcome: summarize(containers.iter().map(|container| container.outcome)),
            containers,
        }
    }
}

fn summarize(outcomes: impl Iterator<Item = Outcome>) -> Outcome {
    outcomes
        .reduce(|combined, next| match (combined, next) {
            (Outcome::Exceeded, _) | (_, Outcome::Exceeded) => Outcome::Exceeded,
            (Outcome::Passed, Outcome::Passed) => Outcome::Passed,
            _ => Outcome::Inconclusive,
        })
        .unwrap_or(Outcome::Inconclusive)
}

impl PeakCheckReport<'_> {
    pub fn write(&self, mut out: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut out, self).map_err(io::Error::other)?;
        writeln!(out)
    }
}
