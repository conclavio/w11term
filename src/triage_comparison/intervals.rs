//! Interval evidence for a selected comparison row, derived from saved output.
use super::{Change, Comparison, ProcessIntervals, check_complete};
use crate::ssh::{
    TriageSampleStatus,
    triage::{Metric, vmstat_intervals},
};
use serde::Serialize;

#[derive(Serialize)]
#[serde(untagged)]
pub enum Intervals<'a> {
    Process(ProcessIntervals<'a>),
    Metric(MetricIntervals<'a>),
}

#[derive(Serialize)]
pub struct MetricIntervals<'a> {
    pub metric: Metric,
    pub unit: &'static str,
    pub reported: usize,
    pub complete: bool,
    pub mean: Option<f64>,
    pub observations: Vec<MetricInterval<'a>>,
}

#[derive(Serialize)]
pub struct MetricInterval<'a> {
    pub interval: usize,
    pub value: f64,
    pub stdout_line: usize,
    pub text: &'a str,
    pub peak: bool,
}

pub struct Reading<'a> {
    pub interval: usize,
    pub label: String,
    pub stdout_line: usize,
    pub text: &'a str,
}

impl Comparison {
    pub fn interval_metric(&self, change: &Change) -> Option<Metric> {
        let metric = self
            .observation_metric(change, 0)
            .or_else(|| self.observation_metric(change, 1))?;
        match metric {
            Metric::ProcessCpu
            | Metric::CpuBusy
            | Metric::RunnableTasks
            | Metric::SwapIn
            | Metric::SwapOut => Some(metric),
            _ => None,
        }
    }

    pub fn intervals<'a>(&'a self, change: &Change, side: usize) -> Option<Intervals<'a>> {
        let metric = self.interval_metric(change)?;
        let unit = match metric {
            Metric::ProcessCpu => {
                return self.process_intervals(change, side).map(Intervals::Process);
            }
            Metric::CpuBusy => "%",
            Metric::RunnableTasks => "tasks",
            Metric::SwapIn | Metric::SwapOut => "KiB/s",
            _ => return None,
        };
        let report = &self.reports[side];
        let sample = &report.collection.samples[change.probe];
        let peak = self.observation_line(change, side).map(|(line, _)| line);
        let (reported, readings) = if matches!(
            sample.status,
            TriageSampleStatus::Ok | TriageSampleStatus::OutputLimit
        ) {
            vmstat_intervals(sample, metric)
        } else {
            (0, Vec::new())
        };
        let mut observations = Vec::with_capacity(readings.len());
        let mut mean = 0.0;
        for row in readings {
            observations.push(MetricInterval {
                interval: row.interval,
                value: row.value,
                stdout_line: row.line,
                text: self.stdout_line(change.probe, side, row.line)?,
                peak: Some(row.line) == peak,
            });
            mean += (row.value - mean) / observations.len() as f64;
        }
        Some(Intervals::Metric(MetricIntervals {
            metric,
            unit,
            reported,
            complete: check_complete(report, change.probe) && sample.exit_status == Some(0),
            mean: (!observations.is_empty()).then_some(mean),
            observations,
        }))
    }
}

impl MetricIntervals<'_> {
    pub fn value_label(&self, value: f64) -> String {
        match self.unit {
            "%" => format!("{value:.1}%"),
            "tasks" if value == 1.0 => "1 task".into(),
            unit => format!("{value:.1} {unit}"),
        }
    }
}

impl<'a> Intervals<'a> {
    pub fn reported(&self) -> usize {
        match self {
            Self::Process(series) => series.reported,
            Self::Metric(series) => series.reported,
        }
    }

    pub fn coverage_label(&self, side: &str) -> String {
        match self {
            Self::Process(series) => series.coverage_label(side),
            Self::Metric(series) => {
                let count = series.observations.len();
                let total = series.reported;
                let mut text = format!("{side} · {count} of {total} intervals");
                if let Some(mean) = series.mean {
                    text.push_str(&format!(" · Mean {}", series.value_label(mean)));
                }
                if !series.complete {
                    text.push_str(" · Incomplete probe");
                }
                text
            }
        }
    }

    fn count(&self) -> usize {
        match self {
            Self::Process(series) => series.observations.len(),
            Self::Metric(series) => series.observations.len(),
        }
    }

    pub fn points(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        (0..self.count()).map(|index| match self {
            Self::Process(series) => {
                let row = &series.observations[index];
                (row.interval, row.cpu_percent)
            }
            Self::Metric(series) => {
                let row = &series.observations[index];
                (row.interval, row.value)
            }
        })
    }

    pub fn readings(&self, local: bool) -> impl Iterator<Item = Reading<'a>> + '_ {
        (0..self.count()).map(move |index| match self {
            Self::Process(series) => {
                let row = &series.observations[index];
                Reading {
                    interval: row.interval,
                    stdout_line: row.stdout_line,
                    text: row.text,
                    label: row.label(local),
                }
            }
            Self::Metric(series) => {
                let row = &series.observations[index];
                let peak = if row.peak { " · Peak" } else { "" };
                Reading {
                    interval: row.interval,
                    stdout_line: row.stdout_line,
                    text: row.text,
                    label: format!(
                        "Interval {} · {}{peak} · {} output line {}",
                        row.interval,
                        series.value_label(row.value),
                        series.metric.probe(),
                        row.stdout_line
                    ),
                }
            }
        })
    }
}
