use super::{Comparison, Kind, Scope, check_complete, processes, same_recipe};
use crate::ssh::{
    TriageReport,
    health::saved::Outcome,
    triage::{CpuRows, DiskRows, InterfaceRows, Unit},
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::HashMap,
    io::{self, Write},
};

pub use crate::ssh::triage::Metric as BudgetMetric;

mod review;

#[derive(Clone, PartialEq, Eq)]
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
    #[serde(skip)]
    sources: [&'a TriageReport; 2],
}

/// One limit in settings order. The target indexes the unfiltered comparison
/// for that scope in the same report order, regardless of the current view.
pub struct VerdictRow {
    pub label: String,
    /// Numeric evidence with report-local aliases, independent of display labels and raw rows.
    pub review_text: String,
    pub unit: &'static str,
    pub observed: Option<f64>,
    /// Smallest inclusive maximum accepted by the editor for these readings.
    pub observed_limit: Result<String, &'static str>,
    pub maximum: f64,
    pub outcome: Outcome,
    pub reason: Option<&'static str>,
    pub target: Option<(Scope, usize)>,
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
    #[serde(skip)]
    maximum_hundredths: u64,
    before: Option<Reading<'a>>,
    after: Option<Reading<'a>>,
    delta: Option<f64>,
    pub(crate) observed: Option<f64>,
    // Preserve the actual comparison operand. At the high end of the range
    // the display value can no longer distinguish consecutive hundredths.
    #[serde(skip)]
    observed_hundredths: Option<u64>,
    pub(crate) outcome: Outcome,
    reason: Option<CoverageIssue>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Direction {
    Increase,
    Drop,
}

impl Direction {
    fn for_metric(metric: BudgetMetric) -> Self {
        match metric {
            BudgetMetric::AvailableMemory => Self::Drop,
            _ => Self::Increase,
        }
    }
}

fn limit_label(
    metric: BudgetMetric,
    device: Option<&str>,
    cpu: Option<u32>,
    interface: Option<&str>,
    process: Option<&ProcessTarget>,
) -> String {
    let direction = match Direction::for_metric(metric) {
        Direction::Increase => "increase",
        Direction::Drop => "drop",
    };
    let label = format!("{} {direction}", metric.label());
    if let Some(device) = device {
        format!("{label} · {device}")
    } else if let Some(cpu) = cpu {
        format!("{label} · CPU {cpu}")
    } else if let Some(interface) = interface {
        format!("{label} · {interface}")
    } else if let Some(process) = process {
        format!("{label} · {} (UID {})", process.command, process.uid)
    } else {
        label
    }
}

fn limit_unit(unit: Unit) -> &'static str {
    match unit {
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

impl Budget {
    pub fn label(&self) -> String {
        limit_label(
            self.metric,
            self.device.as_deref(),
            self.cpu,
            self.interface.as_deref(),
            self.process.as_ref(),
        )
    }

    pub fn unit_label(&self) -> &'static str {
        limit_unit(self.metric.unit())
    }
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
    /// Session-local identity of a pair of validated reports. Hash the complete
    /// deserialized captures, including observations outside the budget.
    pub fn report_fingerprint(&self) -> serde_json::Result<[u8; 32]> {
        use sha2::{Digest, Sha256};
        struct Sink(Sha256);
        impl Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.update(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut sink = Sink(Sha256::new());
        serde_json::to_writer(
            &mut sink,
            &self.reports.each_ref().map(std::sync::Arc::as_ref),
        )?;
        Ok(sink.0.finalize().into())
    }

    /// Evaluate one target without building the lists used by verdict navigation.
    pub fn observed_limit(&self, target: &Budget) -> Result<String, &'static str> {
        self.check(std::slice::from_ref(target)).limits[0].observed_limit()
    }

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
            sources: reports,
        }
    }

    pub fn verdict_rows(&self, report: &BudgetReport<'_>) -> Vec<VerdictRow> {
        let mut aliases = review::Aliases::default();
        let mut rows: Vec<_> = report
            .limits
            .iter()
            .map(|limit| VerdictRow {
                label: limit.evidence_label(),
                review_text: aliases.line(limit),
                unit: limit.unit_label(),
                observed: limit.observed,
                observed_limit: limit.observed_limit(),
                maximum: limit.maximum,
                outcome: limit.outcome,
                reason: limit.coverage_reason(),
                target: None,
            })
            .collect();
        // The same probe and line numbers can exist in unrelated captures.
        if !self
            .reports
            .iter()
            .zip(report.sources)
            .all(|(current, source)| std::ptr::eq(current.as_ref(), source))
        {
            return rows;
        }
        // Index only requested limits. Build each needed scope once, even on
        // hosts with thousands of process or device rows.
        for (_, scope) in Scope::CHOICES {
            let mut wanted = HashMap::new();
            for (index, limit) in report.limits.iter().enumerate() {
                if limit.scope() != scope || (limit.before.is_none() && limit.after.is_none()) {
                    continue;
                }
                let lines = [&limit.before, &limit.after]
                    .map(|reading| reading.as_ref().map(|r| r.stdout_line));
                wanted
                    .entry((limit.metric, lines))
                    .or_insert_with(Vec::new)
                    .push(index);
            }
            if wanted.is_empty() {
                continue;
            }
            let scoped;
            let model = if scope == self.scope() {
                self
            } else {
                scoped = self.with_scope(scope);
                &scoped
            };
            for (index, change) in model.changes().iter().enumerate() {
                let Some(metric) = model
                    .observation_metric(change, 0)
                    .or_else(|| model.observation_metric(change, 1))
                else {
                    continue;
                };
                let lines =
                    [0, 1].map(|side| model.observation_line(change, side).map(|(line, _)| line));
                if let Some(indices) = wanted.get(&(metric, lines)) {
                    for &i in indices {
                        if report.limits[i].matches_subject(&change.kind) {
                            rows[i].target = Some((scope, index));
                        }
                    }
                }
            }
        }
        rows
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
    fn scope(&self) -> Scope {
        if self.device.is_some() {
            Scope::Disks
        } else if self.cpu.is_some() {
            Scope::Cpus
        } else if self.interface.is_some() {
            Scope::Interfaces
        } else if self.process.is_some() {
            Scope::Processes
        } else {
            // Summary omits unchanged measurements, including passing limits.
            Scope::Overview
        }
    }

    fn matches_subject(&self, kind: &Kind) -> bool {
        match kind {
            Kind::Check => false,
            Kind::Finding(_) => self.scope() == Scope::Overview,
            Kind::Named(row) => match self.cpu {
                Some(cpu) => row.name.parse::<u32>() == Ok(cpu),
                None => self.device.or(self.interface) == Some(row.name.as_str()),
            },
            Kind::Process(row) => self
                .process
                .is_some_and(|target| target.uid == row.uid && target.command == row.command),
        }
    }

    pub(crate) fn evidence_label(&self) -> String {
        limit_label(
            self.metric,
            self.device,
            self.cpu,
            self.interface,
            self.process,
        )
    }

    pub(crate) fn unit_label(&self) -> &'static str {
        limit_unit(self.unit)
    }

    pub(crate) fn coverage_reason(&self) -> Option<&'static str> {
        self.reason.as_ref().map(CoverageIssue::label)
    }

    fn observed_limit(&self) -> Result<String, &'static str> {
        let Some(maximum_hundredths) = self.observed_hundredths else {
            return Err(self
                .coverage_reason()
                .unwrap_or("No comparable readings were recorded"));
        };
        let threshold = Budget {
            metric: self.metric,
            maximum_hundredths,
            device: self.device.map(str::to_owned),
            cpu: self.cpu,
            interface: self.interface.map(str::to_owned),
            process: self.process.cloned(),
        };
        Budget::validate_limits(std::slice::from_ref(&threshold)).map_err(|_| {
            if self.unit == Unit::Percent && maximum_hundredths > 10_000 {
                "The observed increase exceeds the maximum limit of 100 percentage points"
            } else {
                "The observed change cannot be used as a limit for this measurement"
            }
        })?;
        Ok(threshold.maximum_text())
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
        let direction = Direction::for_metric(metric);
        let qualified = qualify(
            reports,
            probe,
            same_endpoint,
            target_issue,
            [before.as_ref(), after.as_ref()],
        );
        let (delta, observed_hundredths, outcome, reason) = match qualified {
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
                (Some(delta as f64 / 100.0), Some(observed), outcome, None)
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
            maximum_hundredths: budget.maximum_hundredths,
            before,
            after,
            delta,
            observed: observed_hundredths.map(decimal),
            observed_hundredths,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::triage::PROBES;
    use serde_json::json;
    use std::sync::Arc;

    fn report(after: bool) -> Arc<TriageReport> {
        let probes = PROBES.map(
            |(id, command, sampling)| json!({ "id": id, "command": command, "sampling": sampling }),
        );
        let samples = PROBES.map(|(id, _, _)| {
            let text = match id {
                "iostat" if after => "Device %util await\nsda 60 8\nsdb 30 10\n",
                "iostat" => "Device %util await\nsdb 30 10\nsda 20 2\n",
                "free" if after => "total available\nMem: 256 32\n",
                "free" => "total available\nMem: 256 64\n",
                "mpstat" => "00:00:00 CPU %idle %iowait %steal\n00:00:01 002 50 0 0\n",
                "pidstat" => concat!(
                    "00:00:00 UID PID %CPU Command\n",
                    "00:00:01 8 42 99 worker\n00:00:01 7 9 5 worker\n",
                ),
                "sar-dev" if after => "00:00:00 IFACE rxkB/s txkB/s\n00:00:01 eth0 10 1\n",
                _ => "",
            };
            json!({
                "id": id, "status": "ok", "exit_status": 0,
                "stdout": { "text": text, "at_byte_limit": false },
                "stderr": { "text": "", "at_byte_limit": false }
            })
        });
        let report: TriageReport = serde_json::from_value(json!({
            "version": 1,
            "target": {
                "connection_generation": 1, "host": "fixture", "user": "admin", "port": 22,
                "host_key_fingerprint": "SHA256:test", "deadline_seconds": 60,
                "max_bytes_per_stream": 16384, "probes": probes
            },
            "collection": {
                "started_unix_ms": 100, "finished_unix_ms": 200,
                "supervisor_status": 0, "samples": samples
            }
        }))
        .unwrap();
        Arc::new(report.validate_loaded().unwrap())
    }

    #[test]
    fn observed_limits_reuse_exact_checked_hundredths_and_coverage_reasons() {
        let reports = [false, true].map(|after| {
            let mut report = Arc::into_inner(report(after)).unwrap();
            report.collection.samples[5].stdout.text = if after {
                "Device %util await\nsda 32.04 90071992547409.91\nsdb 100.01 2\n"
            } else {
                "Device %util await\nsda 20 0.01\nsdb 0 1\n"
            }
            .into();
            Arc::new(report.validate_loaded().unwrap())
        });
        let model = Comparison::new(reports, [None, None]);
        let limits = [
            ("--max-device-busy-increase-pp", "sda=80"),
            ("--max-available-memory-drop-mib", "0"),
            ("--max-io-latency-increase-ms", "sda=0"),
            ("--max-device-busy-increase-pp", "missing=0"),
            ("--max-device-busy-increase-pp", "sdb=100"),
        ]
        .map(|(flag, value)| Budget::from_flag(flag, value).unwrap());
        let report = model.check(&limits);
        let rows = model.verdict_rows(&report);
        let swapped = model.swapped();
        // The third result rounds to 90071992547409.91 when converted through f64.
        for (i, (exact, lower)) in [
            ("12.04", "12.03"),
            ("32.00", "31.99"),
            ("90071992547409.90", "90071992547409.89"),
        ]
        .into_iter()
        .enumerate()
        {
            let limit = &limits[i];
            assert_eq!(model.observed_limit(limit).as_deref(), Ok(exact));
            assert_eq!(rows[i].observed_limit.as_deref(), Ok(exact));
            assert_eq!(
                model.check(&[limit.with_maximum(exact).unwrap()]).outcome,
                Outcome::Passed
            );
            assert_eq!(
                model.check(&[limit.with_maximum(lower).unwrap()]).outcome,
                Outcome::Exceeded
            );
            assert_eq!(swapped.observed_limit(limit).as_deref(), Ok("0.00"));
        }
        assert_eq!(rows[3].outcome, Outcome::Inconclusive);
        assert_eq!(rows[3].observed_limit, Err(rows[3].reason.unwrap()));
        assert_eq!(model.observed_limit(&limits[3]), rows[3].observed_limit);
        assert_eq!(rows[4].outcome, Outcome::Exceeded);
        assert!(
            rows[4]
                .observed_limit
                .as_ref()
                .unwrap_err()
                .contains("100 percentage points")
        );
        assert_eq!(model.observed_limit(&limits[4]), rows[4].observed_limit);
        let mut json = Vec::new();
        report.write(&mut json).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&json).unwrap();
        let first = &saved["limits"][0];
        assert_eq!(first["observed"], 12.04);
        assert!(first.get("observed_hundredths").is_none());
        assert!(first.get("observed_limit").is_none());
    }

    #[test]
    fn summary_limits_use_the_recorded_subject_when_the_metric_requires_one() {
        let model = Comparison::new([report(false), report(true)], [None, None]);
        let overview = model.with_scope(Scope::Overview);
        let index = |view: &Comparison, metric| {
            view.changes()
                .iter()
                .position(|change| view.observation_metric(change, 1) == Some(metric))
                .unwrap()
        };
        let cpu = overview
            .budget_for_row(index(&overview, BudgetMetric::LogicalCpuBusy))
            .unwrap();
        assert_eq!(cpu.cpu, Some(2));
        assert!(cpu.label().ends_with("CPU 2"));
        let interface = model
            .budget_for_row(index(&model, BudgetMetric::InterfaceTraffic))
            .unwrap();
        assert_eq!(interface.interface.as_deref(), Some("eth0"));
        let disk = overview
            .budget_for_row(index(&overview, BudgetMetric::IoLatency))
            .unwrap();
        assert!(disk.device.is_none());
        let named = Budget::from_flag("--max-io-latency-increase-ms", "sdb=0").unwrap();
        assert!(!disk.same_target(&named));
        assert!(overview.budget_for_row(usize::MAX).is_none());
        let check = overview
            .changes()
            .iter()
            .position(|c| matches!(c.kind, Kind::Check))
            .unwrap();
        assert!(overview.budget_for_row(check).is_none());

        let mut before = Arc::into_inner(report(false)).unwrap();
        let samples = &mut before.collection.samples;
        samples[2].stdout.text = "r b us sy id\n0 0 2 3 95\n1 0 5 5 90\n".into();
        samples[3].stdout.text = "00:00:00 CPU %idle %iowait %steal\n00:00:01 001 90 0 0\n".into();
        samples[7].stdout.text = "00:00:00 IFACE rxkB/s txkB/s\n00:00:01 bad=name 30 5\n".into();
        let before = Arc::new(before.validate_loaded().unwrap());
        let changed = Comparison::new([before, report(true)], [None, None]);
        for metric in [
            BudgetMetric::DeviceBusy,
            BudgetMetric::LogicalCpuBusy,
            BudgetMetric::InterfaceTraffic,
        ] {
            assert!(changed.budget_for_row(index(&changed, metric)).is_none());
        }
        let reversed = changed.swapped();
        assert!(
            reversed
                .budget_for_row(index(&reversed, BudgetMetric::RunnableTasks))
                .is_none()
        );
        let interfaces = changed.with_scope(Scope::Interfaces);
        for (i, change) in interfaces.changes().iter().enumerate() {
            let Kind::Named(item) = &change.kind else {
                panic!("Expected interface rows")
            };
            assert_eq!(interfaces.budget_for_row(i).is_some(), item.name == "eth0");
        }
    }

    #[test]
    fn review_lines_keep_exact_limits_and_anonymize_each_resource_consistently() {
        let model = Comparison::new([report(false), report(true)], [None, None]);
        let settings = [
            ("--max-io-latency-increase-ms", "sda=6"),
            ("--max-device-busy-increase-pp", "sda=20"),
            ("--max-process-cpu-increase-pp", "7:worker=0"),
            ("--max-process-cpu-increase-pp", "8:worker=0"),
            ("--max-available-memory-drop-mib", "31"),
            ("--max-interface-traffic-increase-kib-per-second", "eth0=1"),
            ("--max-logical-cpu-busy-increase-pp", "2=0"),
            ("--max-io-latency-increase-ms", "absent=90071992547409.91"),
        ]
        .map(|(flag, value)| Budget::from_flag(flag, value).unwrap());
        let rows = model.verdict_rows(&model.check(&settings));
        let lines: Vec<_> = rows.iter().map(|row| row.review_text.as_str()).collect();
        assert!(lines[0].contains("Disk 1 · Peak average I/O latency increase · Passed"));
        assert!(lines[1].contains("Disk 1 · Peak device busy time increase · Exceeded · Before 20.00 % · After 60.00 % · Observed 40.00 pp · Limit 20.00 pp"));
        assert!(lines[2].contains("Process group 1"));
        assert!(lines[3].contains("Process group 2"));
        assert!(lines[4].contains("Available memory drop · Exceeded · Before 64.00 MiB · After 32.00 MiB · Observed 32.00 MiB"));
        assert!(lines[5].contains("Interface 1") && lines[5].contains("Before unavailable"));
        assert!(lines[6].contains("Logical CPU 1"));
        assert!(lines[7].contains("Disk 2") && lines[7].contains("Limit 90071992547409.91 ms"));
        assert!(!lines[7].contains("Observed"));
        assert!(lines[7].contains(rows[7].reason.unwrap()));
        let review = lines.join("\n");
        for hidden in [
            "sda", "sdb", "worker", "eth0", "UID", "admin", "fixture", "00:00:", "SHA256",
        ] {
            assert!(!review.contains(hidden), "{hidden}");
        }
    }

    #[test]
    fn verdicts_link_exact_peaks_for_this_pair_even_when_hidden_from_summary() {
        let model = Comparison::new([report(false), report(true)], [None, None]);
        let settings = [
            ("--max-io-latency-increase-ms", "sda=6"),
            ("--max-device-busy-increase-pp", "sda=20"),
            ("--max-process-cpu-increase-pp", "7:worker=0"),
            ("--max-available-memory-drop-mib", "31"),
            ("--max-interface-traffic-increase-kib-per-second", "eth0=1"),
            ("--max-logical-cpu-busy-increase-pp", "2=0"),
            ("--max-io-latency-increase-ms", "0"),
            ("--max-io-latency-increase-ms", "missing=1"),
        ]
        .map(|(flag, value)| Budget::from_flag(flag, value).unwrap());
        Budget::validate_limits(&settings).unwrap();
        let verdict = model.check(&settings);
        let rows = model.with_scope(Scope::Processes).verdict_rows(&verdict);
        assert_eq!(rows.len(), settings.len());
        assert_eq!(rows[0].outcome, Outcome::Passed);
        assert_eq!(rows[0].unit, "ms");
        assert_eq!(rows[1].observed, Some(40.0));
        assert_eq!(rows[1].maximum, 20.0);
        assert_eq!(rows[1].outcome, Outcome::Exceeded);
        assert_eq!(rows[3].observed, Some(32.0));
        assert!(rows[3].label.ends_with("drop"));
        assert_eq!(rows[4].outcome, Outcome::Inconclusive);
        assert!(rows[4].reason.is_some());
        assert_eq!(rows[6].observed, Some(0.0));
        assert!(rows[7].target.is_none());
        for (i, (expected, lines)) in [
            (Scope::Disks, [Some(3), Some(2)]),
            (Scope::Disks, [Some(3), Some(2)]),
            (Scope::Processes, [Some(3), Some(3)]),
            (Scope::Overview, [Some(2), Some(2)]),
            (Scope::Interfaces, [None, Some(2)]),
            (Scope::Cpus, [Some(2), Some(2)]),
            (Scope::Overview, [Some(2), Some(3)]),
        ]
        .into_iter()
        .enumerate()
        {
            let (scope, index) = rows[i].target.unwrap();
            assert!(scope == expected);
            let view = model.with_scope(scope);
            let change = &view.changes()[index];
            assert!(view.observation_metric(change, 1) == Some(settings[i].metric));
            let draft = view.budget_for_row(index).unwrap();
            assert_eq!(draft.maximum_hundredths, 0);
            assert_eq!(draft.label(), rows[i].label);
            assert_eq!(draft.unit_label(), rows[i].unit);
            assert!(draft.same_target(&settings[i]));
            assert!(draft.with_maximum(&settings[i].maximum_text()).unwrap() == settings[i]);
            assert_eq!(
                [0, 1].map(|side| view.observation_line(change, side).map(|r| r.0)),
                lines
            );
        }
        assert!(
            model
                .swapped()
                .verdict_rows(&verdict)
                .iter()
                .all(|row| row.target.is_none())
        );
    }
}
