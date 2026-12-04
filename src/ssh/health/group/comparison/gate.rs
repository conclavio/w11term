use super::{Check, Comparison, HostChange, Outcome as Change};
use crate::ssh::health::saved::Outcome;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::io::{self, BufWriter, Write};

#[derive(Default)]
pub struct Limits {
    pub cpu_increase_hundredths_pp: Option<u16>,
    pub memory_used_increase_bytes: Option<u64>,
    pub load_increase_thousandths: Option<u64>,
}

#[derive(Serialize)]
pub struct CheckReport<'a> {
    kind: &'static str,
    schema_version: u32,
    pub outcome: Outcome,
    baseline: &'a Check,
    current: &'a Check,
    hosts: Vec<HostReview<'a>>,
}

#[derive(Serialize)]
struct HostReview<'a> {
    #[serde(flatten)]
    host: &'a HostChange,
    outcome: Outcome,
    checks: Checks,
}

#[derive(Serialize)]
struct Checks {
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_increase_percentage_points: Option<Evaluation<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_used_increase_bytes: Option<Evaluation<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    load_one_minute_increase: Option<Evaluation<f64>>,
}

#[derive(Serialize)]
struct Evaluation<T> {
    maximum: T,
    observed: Option<T>,
    outcome: Outcome,
}

impl Limits {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.cpu_increase_hundredths_pp.is_some()
                || self.memory_used_increase_bytes.is_some()
                || self.load_increase_thousandths.is_some(),
            "Specify at least one SSH group Health limit"
        );
        Ok(())
    }
}

impl Comparison {
    pub fn check(&self, limits: &Limits) -> Result<CheckReport<'_>> {
        limits.validate()?;
        let hosts: Vec<_> = self
            .hosts
            .iter()
            .map(|host| HostReview::new(host, limits))
            .collect();
        let outcome = hosts
            .iter()
            .map(|host| host.outcome)
            .fold(Outcome::Passed, combine);
        Ok(CheckReport {
            kind: "w11term-ssh-group-health-check",
            schema_version: 1,
            outcome,
            baseline: &self.baseline,
            current: &self.current,
            hosts,
        })
    }
}

impl CheckReport<'_> {
    pub fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, self)?;
        writeln!(output)?;
        output.flush()
    }
}

impl<'a> HostReview<'a> {
    fn new(host: &'a HostChange, limits: &Limits) -> Self {
        let (cpu, memory, load) = match host.outcome {
            Change::Compared {
                cpu_delta_percent_points,
                memory_used_delta_bytes,
                load_one_minute_delta,
            } => (
                cpu_delta_percent_points.map(|value| f64::from(value.max(0))),
                // The signed difference comes from two u64 readings.
                Some(memory_used_delta_bytes.max(0) as u64),
                Some(load_increase(load_one_minute_delta)),
            ),
            _ => (None, None, None),
        };
        let checks = Checks {
            cpu_increase_percentage_points: limits
                .cpu_increase_hundredths_pp
                .map(|value| Evaluation::new(f64::from(value) / 100.0, cpu)),
            memory_used_increase_bytes: limits
                .memory_used_increase_bytes
                .map(|value| Evaluation::new(value, memory)),
            load_one_minute_increase: limits
                .load_increase_thousandths
                .map(|value| Evaluation::new(value as f64 / 1000.0, load)),
        };
        let outcome = [
            checks
                .cpu_increase_percentage_points
                .as_ref()
                .map(|check| check.outcome),
            checks
                .memory_used_increase_bytes
                .as_ref()
                .map(|check| check.outcome),
            checks
                .load_one_minute_increase
                .as_ref()
                .map(|check| check.outcome),
        ]
        .into_iter()
        .flatten()
        .fold(Outcome::Passed, combine);
        Self {
            host,
            outcome,
            checks,
        }
    }
}

impl<T: Copy + PartialOrd> Evaluation<T> {
    fn new(maximum: T, observed: Option<T>) -> Self {
        let outcome = match observed {
            None => Outcome::Inconclusive,
            Some(value) if value > maximum => Outcome::Exceeded,
            Some(_) => Outcome::Passed,
        };
        Self {
            maximum,
            observed,
            outcome,
        }
    }
}

fn combine(left: Outcome, right: Outcome) -> Outcome {
    match (left, right) {
        (Outcome::Exceeded, _) | (_, Outcome::Exceeded) => Outcome::Exceeded,
        (Outcome::Inconclusive, _) | (_, Outcome::Inconclusive) => Outcome::Inconclusive,
        _ => Outcome::Passed,
    }
}

fn load_increase(delta: f64) -> f64 {
    let increase = delta.max(0.0);
    let scaled = increase * 1000.0;
    // Compare at the CLI's documented precision so decimal boundary checks are stable.
    if scaled.is_finite() {
        scaled.round() / 1000.0
    } else {
        increase
    }
}
