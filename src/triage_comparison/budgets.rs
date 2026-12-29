use super::{Comparison, check_complete, processes, same_recipe};
use crate::ssh::{
    TriageReport,
    health::saved::Outcome,
    triage::{CpuRows, DiskRows, InterfaceRows, Unit},
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    io::{self, Write},
};

pub use crate::ssh::triage::Metric as BudgetMetric;

pub struct Budget {
    pub metric: BudgetMetric,
    pub maximum_hundredths: u64,
    pub device: Option<String>,
    pub cpu: Option<u32>,
    pub interface: Option<String>,
    pub process: Option<ProcessTarget>,
}

#[derive(Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessTarget {
    pub uid: u32,
    pub command: String,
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
pub(crate) struct Limit<'a> {
    pub(crate) metric: BudgetMetric,
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interface: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    process: Option<&'a ProcessTarget>,
    probe: &'static str,
    unit: Unit,
    direction: Direction,
    pub(crate) maximum: f64,
    before: Option<Reading<'a>>,
    after: Option<Reading<'a>>,
    delta: Option<f64>,
    pub(crate) observed: Option<f64>,
    pub(crate) outcome: Outcome,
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
    CpuNotObserved,
    InterfaceNotObserved,
    ProcessNotObserved,
    MeasurementUnavailable,
    DifferentSubject,
}

impl CoverageIssue {
    fn label(&self) -> &'static str {
        match self {
            Self::DifferentEndpoint => "The reports identify different SSH endpoints",
            Self::IncompleteCollection => "At least one collection was incomplete",
            Self::ChangedRecipe => "The reports used different probe commands or sampling settings",
            Self::IncompleteProbe => "The required probe was incomplete in at least one report",
            Self::DeviceNotObserved => "The selected device was absent from at least one report",
            Self::CpuNotObserved => "The selected logical CPU was absent from at least one report",
            Self::InterfaceNotObserved => {
                "The selected interface was absent from at least one report"
            }
            Self::ProcessNotObserved => "The selected process was absent from at least one report",
            Self::MeasurementUnavailable => {
                "The measurement was unavailable in at least one report"
            }
            Self::DifferentSubject => "The reports measured different subjects",
        }
    }
}

#[derive(Serialize)]
struct Reading<'a> {
    value: f64,
    subject: Option<&'a str>,
    stdout_line: usize,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip)]
    hundredths: u64,
}

struct ProbeRows<'a> {
    disks: Option<DiskRows<'a>>,
    cpus: Option<CpuRows<'a>>,
    interfaces: Option<InterfaceRows<'a>>,
    processes: Option<processes::Peaks<'a>>,
}

impl Comparison {
    pub fn check<'a>(&'a self, budgets: &'a [Budget]) -> BudgetReport<'a> {
        let same_endpoint = self.same_endpoint();
        let reports = self.reports.each_ref().map(|report| report.as_ref());
        let needs_disks = budgets.iter().any(|budget| budget.device.is_some());
        let needs_cpus = budgets.iter().any(|budget| budget.cpu.is_some());
        let needs_interfaces = budgets.iter().any(|budget| budget.interface.is_some());
        let needs_processes = budgets.iter().any(|budget| budget.process.is_some());
        let rows = reports.map(|report| {
            let sample = |id| {
                report
                    .collection
                    .samples
                    .iter()
                    .find(|sample| sample.id == id)
            };
            ProbeRows {
                disks: needs_disks
                    .then(|| sample("iostat").map(DiskRows::new))
                    .flatten(),
                cpus: needs_cpus
                    .then(|| sample("mpstat").map(CpuRows::new))
                    .flatten(),
                interfaces: needs_interfaces
                    .then(|| sample("sar-dev").map(InterfaceRows::new))
                    .flatten(),
                processes: needs_processes.then(|| processes::peaks(report)),
            }
        });
        let limits: Vec<_> = budgets
            .iter()
            .map(|budget| Limit::evaluate(reports, rows.each_ref(), same_endpoint, budget))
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
    pub(crate) fn nonpassing_limits(&self) -> impl Iterator<Item = &Limit<'_>> {
        self.limits
            .iter()
            .filter(|limit| limit.outcome != Outcome::Passed)
    }

    pub fn write(&self, output: &mut dyn Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut *output, self)?;
        writeln!(output)
    }
}

impl<'a> Limit<'a> {
    pub(crate) fn evidence_label(&self) -> String {
        let direction = match self.direction {
            Direction::Increase => "increase",
            Direction::Drop => "drop",
        };
        let label = format!("{} {direction}", self.metric.label());
        if let Some(device) = self.device {
            format!("{label} · {device}")
        } else if let Some(cpu) = self.cpu {
            format!("{label} · CPU {cpu}")
        } else if let Some(interface) = self.interface {
            format!("{label} · {interface}")
        } else if let Some(process) = self.process {
            format!("{label} · {} (UID {})", process.command, process.uid)
        } else {
            label
        }
    }

    pub(crate) fn unit_label(&self) -> &'static str {
        match self.unit {
            Unit::LoadAverage => "load",
            Unit::Percent => "pp",
            Unit::Tasks => "tasks",
            Unit::Mebibytes => "MiB",
            Unit::KibibytesPerSecond => "KiB/s",
            Unit::OperationsPerSecond => "IOPS",
            Unit::Queue => "requests",
            Unit::Milliseconds => "ms",
            Unit::EventsPerSecond => "events/s",
        }
    }

    pub(crate) fn coverage_reason(&self) -> Option<&'static str> {
        self.reason.as_ref().map(CoverageIssue::label)
    }

    fn evaluate(
        reports: [&'a TriageReport; 2],
        rows: [&ProbeRows<'a>; 2],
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
        let cpu = budget.cpu.map(|cpu| cpu.to_string());
        let interface = budget.interface.as_deref();
        let process = budget.process.as_ref();
        let process_peaks = rows.map(|rows| {
            let target = process?;
            rows.processes
                .as_ref()?
                .get(&(target.command.as_str(), target.uid))
                .copied()
        });
        let [before, after] = std::array::from_fn(|side| {
            if let Some(device) = device {
                let peak = rows[side].disks.as_ref()?.peak(metric, Some(device))?;
                reading_at(
                    reports[side],
                    probe,
                    peak.line,
                    peak.value,
                    Some(peak.device),
                )
            } else if let Some(cpu) = cpu.as_deref() {
                let peak = rows[side].cpus.as_ref()?.peak(metric, cpu)?;
                reading_at(reports[side], probe, peak.line, peak.value, None)
            } else if let Some(interface) = interface {
                let peak = rows[side].interfaces.as_ref()?.peak(metric, interface)?;
                reading_at(reports[side], probe, peak.line, peak.value, Some(interface))
            } else if let Some(process) = process {
                let peak = process_peaks[side]?;
                Some(Reading {
                    pid: Some(peak.pid),
                    ..reading_at(
                        reports[side],
                        probe,
                        peak.line,
                        peak.cpu,
                        Some(process.command.as_str()),
                    )?
                })
            } else {
                reading(reports[side], probe, metric)
            }
        });
        let target_issue = if let Some(device) = device {
            rows.iter()
                .any(|rows| {
                    rows.disks
                        .as_ref()
                        .is_none_or(|rows| !rows.has_device(device))
                })
                .then_some(CoverageIssue::DeviceNotObserved)
        } else if let Some(cpu) = cpu.as_deref() {
            rows.iter()
                .any(|rows| rows.cpus.as_ref().is_none_or(|rows| !rows.has_cpu(cpu)))
                .then_some(CoverageIssue::CpuNotObserved)
        } else if let Some(interface) = interface {
            rows.iter()
                .any(|rows| {
                    rows.interfaces
                        .as_ref()
                        .is_none_or(|rows| !rows.has_interface(interface))
                })
                .then_some(CoverageIssue::InterfaceNotObserved)
        } else if process.is_some() && process_peaks.iter().any(Option::is_none) {
            Some(CoverageIssue::ProcessNotObserved)
        } else {
            None
        };
        let direction = match metric {
            BudgetMetric::AvailableMemory => Direction::Drop,
            _ => Direction::Increase,
        };
        let qualified = qualify(
            reports,
            probe,
            same_endpoint,
            target_issue,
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
            cpu: budget.cpu,
            interface,
            process,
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
    target_issue: Option<CoverageIssue>,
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
    if let Some(issue) = target_issue {
        return Err(issue);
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
        pid: None,
        hundredths,
    })
}

fn decimal(hundredths: u64) -> f64 {
    hundredths as f64 / 100.0
}
