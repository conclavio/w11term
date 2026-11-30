use super::{Comparison, check_complete, same_recipe};
use crate::ssh::{
    TriageReport,
    health::saved::Outcome,
    triage::{DiskRows, Unit},
};
use serde::Serialize;
use std::{
    borrow::Cow,
    io::{self, Write},
};

pub use crate::ssh::triage::Metric as BudgetMetric;

pub struct Budget {
    pub metric: BudgetMetric,
    pub maximum_hundredths: u64,
    pub device: Option<String>,
}

#[derive(Serialize)]
pub struct BudgetReport<'a> {
    kind: &'static str,
    version: u8,
    before: Option<Cow<'a, str>>,
    after: Option<Cow<'a, str>>,
    same_endpoint: bool,
    pub outcome: Outcome,
    limits: Vec<Limit<'a>>,
}

#[derive(Serialize)]
struct Limit<'a> {
    metric: BudgetMetric,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<&'a str>,
    probe: &'static str,
    unit: Unit,
    direction: Direction,
    maximum: f64,
    before: Option<Reading<'a>>,
    after: Option<Reading<'a>>,
    delta: Option<f64>,
    observed: Option<f64>,
    outcome: Outcome,
    reason: Option<CoverageIssue>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Increase,
    Drop,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum CoverageIssue {
    DifferentEndpoint,
    IncompleteCollection,
    ChangedRecipe,
    IncompleteProbe,
    DeviceNotObserved,
    MeasurementUnavailable,
    DifferentSubject,
}

#[derive(Serialize)]
struct Reading<'a> {
    value: f64,
    subject: Option<&'a str>,
    stdout_line: usize,
    text: &'a str,
    #[serde(skip)]
    hundredths: u64,
}

impl Comparison {
    pub fn check<'a>(&'a self, budgets: &'a [Budget]) -> BudgetReport<'a> {
        let same_endpoint = self.same_endpoint();
        let reports = self.reports.each_ref().map(|report| report.as_ref());
        let disks = if budgets.iter().any(|budget| budget.device.is_some()) {
            reports.map(|report| {
                report
                    .collection
                    .samples
                    .iter()
                    .find(|sample| sample.id == "iostat")
                    .map(DiskRows::new)
            })
        } else {
            [None, None]
        };
        let disks = disks.each_ref().map(Option::as_ref);
        let limits: Vec<_> = budgets
            .iter()
            .map(|budget| Limit::evaluate(reports, disks, same_endpoint, budget))
            .collect();
        let outcome = if limits
            .iter()
            .any(|limit| limit.outcome == Outcome::Exceeded)
        {
            Outcome::Exceeded
        } else if limits
            .iter()
            .any(|limit| limit.outcome == Outcome::Inconclusive)
        {
            Outcome::Inconclusive
        } else {
            Outcome::Passed
        };
        BudgetReport {
            kind: "w11term-linux-triage-check",
            version: 1,
            before: self.file_name(0),
            after: self.file_name(1),
            same_endpoint,
            outcome,
            limits,
        }
    }
}

impl BudgetReport<'_> {
    pub fn write(&self, output: &mut dyn Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut *output, self)?;
        writeln!(output)
    }
}

impl<'a> Limit<'a> {
    fn evaluate(
        reports: [&'a TriageReport; 2],
        disks: [Option<&DiskRows<'a>>; 2],
        same_endpoint: bool,
        budget: &'a Budget,
    ) -> Self {
        let metric = budget.metric;
        let probe = reports[0]
            .target
            .probes
            .iter()
            .position(|probe| probe.id == metric.probe())
            .expect("validated triage report contains the probe");
        let device = budget.device.as_deref();
        let [before, after] = if let Some(device) = device {
            std::array::from_fn(|side| {
                let peak = disks[side]?.peak(metric, Some(device))?;
                reading_at(
                    reports[side],
                    probe,
                    peak.line,
                    peak.value,
                    Some(peak.device),
                )
            })
        } else {
            reports.map(|report| reading(report, probe, metric))
        };
        let device_observed = device.is_none_or(|device| {
            disks
                .into_iter()
                .all(|rows| rows.is_some_and(|rows| rows.has_device(device)))
        });
        let direction = match metric {
            BudgetMetric::AvailableMemory => Direction::Drop,
            _ => Direction::Increase,
        };
        let qualified = qualify(
            reports,
            probe,
            same_endpoint,
            device_observed,
            [before.as_ref(), after.as_ref()],
        );
        let (delta, observed, outcome, reason) = match qualified {
            Ok([before, after]) => {
                let delta = i128::from(after) - i128::from(before);
                let observed = match direction {
                    Direction::Increase => delta,
                    Direction::Drop => -delta,
                }
                .max(0) as u64;
                let outcome = if observed > budget.maximum_hundredths {
                    Outcome::Exceeded
                } else {
                    Outcome::Passed
                };
                (
                    Some(delta as f64 / 100.0),
                    Some(decimal(observed)),
                    outcome,
                    None,
                )
            }
            Err(reason) => (None, None, Outcome::Inconclusive, Some(reason)),
        };
        Self {
            metric,
            device,
            probe: metric.probe(),
            unit: metric.unit(),
            direction,
            maximum: decimal(budget.maximum_hundredths),
            before,
            after,
            delta,
            observed,
            outcome,
            reason,
        }
    }
}

fn qualify(
    reports: [&TriageReport; 2],
    probe: usize,
    same_endpoint: bool,
    device_observed: bool,
    [before, after]: [Option<&Reading<'_>>; 2],
) -> Result<[u64; 2], CoverageIssue> {
    if !same_endpoint {
        return Err(CoverageIssue::DifferentEndpoint);
    }
    if reports
        .iter()
        .any(|report| report.collection.stopped_by_user || report.collection.supervisor_status != 0)
    {
        return Err(CoverageIssue::IncompleteCollection);
    }
    if !same_recipe(reports, probe) {
        return Err(CoverageIssue::ChangedRecipe);
    }
    if reports.iter().any(|report| {
        !check_complete(report, probe) || report.collection.samples[probe].exit_status != Some(0)
    }) {
        return Err(CoverageIssue::IncompleteProbe);
    }
    if !device_observed {
        return Err(CoverageIssue::DeviceNotObserved);
    }
    let (before, after) = before
        .zip(after)
        .ok_or(CoverageIssue::MeasurementUnavailable)?;
    if before.subject != after.subject {
        return Err(CoverageIssue::DifferentSubject);
    }
    Ok([before.hundredths, after.hundredths])
}

fn reading(report: &TriageReport, probe: usize, metric: BudgetMetric) -> Option<Reading<'_>> {
    let (finding, measurement) = report.findings.iter().find_map(|finding| {
        (finding.sample_id == metric.probe()).then_some(())?;
        Some((finding, finding.measurement(metric)?))
    })?;
    reading_at(
        report,
        probe,
        finding.stdout_line?,
        measurement.amount,
        measurement.subject.as_deref(),
    )
}

fn reading_at<'a>(
    report: &'a TriageReport,
    probe: usize,
    stdout_line: usize,
    amount: f64,
    subject: Option<&'a str>,
) -> Option<Reading<'a>> {
    let text = report.collection.samples[probe]
        .stdout
        .text
        .lines()
        .nth(stdout_line.checked_sub(1)?)?;
    // Compare decimal hundredths so an inclusive limit does not depend on binary subtraction.
    let scaled = (amount * 100.0).round();
    if !(0.0..(1_u64 << 53) as f64).contains(&scaled) {
        return None;
    }
    let hundredths = scaled as u64;
    Some(Reading {
        value: decimal(hundredths),
        subject,
        stdout_line,
        text: text.trim(),
        hundredths,
    })
}

fn decimal(hundredths: u64) -> f64 {
    hundredths as f64 / 100.0
}
