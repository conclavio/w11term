use super::{Check, Comparison, HostChange, Outcome as Change};
use crate::diagnostic_text::bytes;
use crate::ssh::health::saved::Outcome;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::{self, BufWriter, Write};

mod policy;
mod saved;
pub(in crate::ssh::health) use saved::CHECK_MAX_BYTES;
pub use saved::{BaselineMatch, SavedCheck, SavedHostReview, VerdictChange, VerdictComparison};

pub(in crate::ssh::health) const CHECK_KIND: &str = "w11term-ssh-group-health-check";
const CHECK_VERSION: u32 = 1;

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_increase_hundredths_pp: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_used_increase_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_increase_thousandths: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_available_drop_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_free_drop_inodes: Option<u64>,
}

#[derive(Serialize)]
pub struct CheckReport<'a> {
    kind: &'static str,
    schema_version: u32,
    pub outcome: Outcome,
    baseline: &'a Check,
    current: &'a Check,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline_sha256: Option<&'a str>,
    limits: Limits,
    hosts: Vec<HostReview<'a>>,
}

#[derive(Serialize)]
struct HostReview<'a> {
    #[serde(flatten)]
    host: &'a HostChange,
    outcome: Outcome,
    checks: Checks,
}

#[derive(Clone, PartialEq, Serialize)]
pub(in crate::ssh::health::group) struct Checks {
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_increase_percentage_points: Option<Evaluation<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_used_increase_bytes: Option<Evaluation<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    load_one_minute_increase: Option<Evaluation<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_available_drop_bytes: Option<Evaluation<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_free_drop_inodes: Option<Evaluation<u64>>,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
struct Evaluation<T> {
    maximum: T,
    observed: Option<T>,
    outcome: Outcome,
}

impl Limits {
    pub fn is_empty(&self) -> bool {
        self.cpu_increase_hundredths_pp.is_none()
            && self.memory_used_increase_bytes.is_none()
            && self.load_increase_thousandths.is_none()
            && self.root_available_drop_bytes.is_none()
            && self.root_free_drop_inodes.is_none()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.is_empty(),
            "Specify at least one SSH group Health limit"
        );
        ensure!(
            self.cpu_increase_hundredths_pp
                .is_none_or(|value| value <= 10_000),
            "The CPU increase limit must be from 0 to 100 percentage points"
        );
        Ok(())
    }
}

impl Comparison {
    pub fn check(&self, limits: &Limits) -> Result<CheckReport<'_>> {
        CheckReport::new(
            &self.baseline,
            &self.current,
            Some(&self.baseline_sha256),
            self.hosts.iter(),
            limits,
        )
    }
}

impl<'a> CheckReport<'a> {
    fn new(
        baseline: &'a Check,
        current: &'a Check,
        baseline_sha256: Option<&'a str>,
        hosts: impl Iterator<Item = &'a HostChange>,
        limits: &Limits,
    ) -> Result<Self> {
        limits.validate()?;
        let hosts: Vec<_> = hosts.map(|host| HostReview::new(host, limits)).collect();
        let outcome = hosts
            .iter()
            .map(|host| host.outcome)
            .fold(Outcome::Passed, combine);
        Ok(Self {
            kind: CHECK_KIND,
            schema_version: CHECK_VERSION,
            outcome,
            baseline,
            current,
            baseline_sha256,
            limits: *limits,
            hosts,
        })
    }
    /// Policy results in comparison row order.
    pub fn host_results(&self) -> impl Iterator<Item = (Outcome, String)> + '_ {
        self.hosts
            .iter()
            .map(|host| (host.outcome, host.checks.caption()))
    }

    /// Current report addresses with a measured breach. Ambiguous addresses are inconclusive.
    pub fn exceeded_endpoints(&self) -> impl Iterator<Item = &str> {
        self.hosts
            .iter()
            .filter(|review| review.outcome == Outcome::Exceeded)
            .map(|review| review.host.endpoint.as_str())
    }

    pub(in crate::ssh::health::group) fn host_verdict(
        &self,
        index: usize,
    ) -> Option<(Outcome, &Checks)> {
        self.hosts
            .get(index)
            .map(|host| (host.outcome, &host.checks))
    }

    pub fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, self)?;
        writeln!(output)?;
        output.flush()
    }
}

impl Checks {
    pub(in crate::ssh::health::group) fn observed_cpu(&self) -> Option<f64> {
        self.cpu_increase_percentage_points.as_ref()?.observed
    }

    pub(in crate::ssh::health::group) fn observed_ram(&self) -> Option<u64> {
        self.memory_used_increase_bytes.as_ref()?.observed
    }

    pub(in crate::ssh::health::group) fn observed_load(&self) -> Option<f64> {
        self.load_one_minute_increase.as_ref()?.observed
    }

    pub(in crate::ssh::health::group) fn observed_root_drop(&self) -> Option<u64> {
        self.root_available_drop_bytes.as_ref()?.observed
    }

    pub(in crate::ssh::health::group) fn observed_inode_drop(&self) -> Option<u64> {
        self.root_free_drop_inodes.as_ref()?.observed
    }

    pub(in crate::ssh::health::group) fn caption(&self) -> String {
        [
            self.cpu_increase_percentage_points
                .as_ref()
                .map(|check| check.caption("CPU", |value| format!("{value:.2} pp"))),
            self.memory_used_increase_bytes
                .as_ref()
                .map(|check| check.caption("RAM used", bytes)),
            self.load_one_minute_increase
                .as_ref()
                .map(|check| check.caption("1 min load", |value| format!("{value:.3}"))),
            self.root_available_drop_bytes
                .as_ref()
                .map(|check| check.caption("Root (/) space drop", bytes)),
            self.root_free_drop_inodes
                .as_ref()
                .map(|check| check.caption("Root (/) inode drop", |value| value.to_string())),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

impl<'a> HostReview<'a> {
    fn new(host: &'a HostChange, limits: &Limits) -> Self {
        let (cpu, memory, load, root_drop, inode_drop) = match host.outcome {
            Change::Compared {
                cpu_delta_percent_points,
                memory_used_delta_bytes,
                load_one_minute_delta,
                root_available_delta_bytes,
                root_free_delta_inodes,
                ..
            } => (
                cpu_delta_percent_points.map(|value| f64::from(value.max(0))),
                // The signed difference comes from two u64 readings.
                Some(memory_used_delta_bytes.max(0) as u64),
                Some(load_increase(load_one_minute_delta)),
                // Only a loss of space or free inodes counts against the policy.
                // Both deltas are current minus baseline in their original units.
                root_available_delta_bytes.map(|delta| (-delta).max(0) as u64),
                root_free_delta_inodes.map(|delta| (-delta).max(0) as u64),
            ),
            _ => (None, None, None, None, None),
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
            root_available_drop_bytes: limits
                .root_available_drop_bytes
                .map(|value| Evaluation::new(value, root_drop)),
            root_free_drop_inodes: limits
                .root_free_drop_inodes
                .map(|value| Evaluation::new(value, inode_drop)),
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
            checks
                .root_available_drop_bytes
                .as_ref()
                .map(|check| check.outcome),
            checks
                .root_free_drop_inodes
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

    fn map<U>(self, convert: impl Fn(T) -> U) -> Evaluation<U> {
        Evaluation {
            maximum: convert(self.maximum),
            observed: self.observed.map(convert),
            outcome: self.outcome,
        }
    }

    fn caption(&self, metric: &str, format_value: impl Fn(T) -> String) -> String {
        let observed = self
            .observed
            .map_or_else(|| "unavailable".into(), &format_value);
        format!(
            "{metric} {observed}, limit {} ({})",
            format_value(self.maximum),
            self.outcome.label()
        )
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
