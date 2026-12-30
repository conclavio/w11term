use super::{Budget, BudgetMetric, Comparison, Kind, ProcessTarget, Scope};
use crate::ssh::triage::capture_settings;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

const LIMITS: [(&str, BudgetMetric, bool); 22] = [
    ("--max-load-1m-increase", BudgetMetric::Load1m, false),
    ("--max-load-5m-increase", BudgetMetric::Load5m, false),
    ("--max-load-15m-increase", BudgetMetric::Load15m, false),
    ("--max-cpu-busy-increase-pp", BudgetMetric::CpuBusy, true),
    // An individual process can use more than one CPU in the same interval.
    (
        "--max-process-cpu-increase-pp",
        BudgetMetric::ProcessCpu,
        false,
    ),
    (
        "--max-logical-cpu-busy-increase-pp",
        BudgetMetric::LogicalCpuBusy,
        true,
    ),
    (
        "--max-logical-cpu-io-wait-increase-pp",
        BudgetMetric::LogicalCpuIoWait,
        true,
    ),
    (
        "--max-logical-cpu-steal-increase-pp",
        BudgetMetric::LogicalCpuSteal,
        true,
    ),
    (
        "--max-available-memory-drop-mib",
        BudgetMetric::AvailableMemory,
        false,
    ),
    (
        "--max-device-busy-increase-pp",
        BudgetMetric::DeviceBusy,
        true,
    ),
    (
        "--max-io-latency-increase-ms",
        BudgetMetric::IoLatency,
        false,
    ),
    ("--max-disk-queue-increase", BudgetMetric::DiskQueue, false),
    (
        "--max-disk-read-increase-kib-per-second",
        BudgetMetric::DiskRead,
        false,
    ),
    (
        "--max-disk-write-increase-kib-per-second",
        BudgetMetric::DiskWrite,
        false,
    ),
    (
        "--max-disk-throughput-increase-kib-per-second",
        BudgetMetric::DiskThroughput,
        false,
    ),
    (
        "--max-disk-read-iops-increase",
        BudgetMetric::DiskReadIops,
        false,
    ),
    (
        "--max-disk-write-iops-increase",
        BudgetMetric::DiskWriteIops,
        false,
    ),
    ("--max-disk-iops-increase", BudgetMetric::DiskIops, false),
    (
        "--max-tcp-retransmits-increase-per-second",
        BudgetMetric::TcpRetransmits,
        false,
    ),
    (
        "--max-interface-receive-increase-kib-per-second",
        BudgetMetric::InterfaceReceive,
        false,
    ),
    (
        "--max-interface-transmit-increase-kib-per-second",
        BudgetMetric::InterfaceTransmit,
        false,
    ),
    (
        "--max-interface-traffic-increase-kib-per-second",
        BudgetMetric::InterfaceTraffic,
        false,
    ),
];
const MAX_HUNDREDTHS: u64 = (1_u64 << 53) - 1;
const SETTINGS_MAX_KIB: u64 = 16;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Options {
    limits: Vec<SavedLimit>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedLimit {
    metric: BudgetMetric,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    process: Option<ProcessTarget>,
    maximum: String,
}

impl Comparison {
    /// Create a zero-threshold limit from an unfiltered comparison row.
    /// Named views follow their resource. The overview keeps aggregate
    /// limits unless the metric requires a particular CPU or interface.
    pub fn budget_for_row(&self, index: usize) -> Option<Budget> {
        let change = self.changes().get(index)?;
        let metric = self
            .observation_metric(change, 0)
            .or_else(|| self.observation_metric(change, 1))?;
        let mut budget = Budget {
            metric,
            maximum_hundredths: 0,
            device: None,
            cpu: None,
            interface: None,
            process: None,
        };
        match &change.kind {
            Kind::Check => return None,
            Kind::Process(row) => {
                budget.process = Some(ProcessTarget {
                    uid: row.uid,
                    command: row.command.clone(),
                });
            }
            Kind::Named(row) => match self.scope() {
                Scope::Cpus => budget.cpu = Some(numeric_id(&row.name)?),
                Scope::Interfaces => budget.interface = Some(row.name.clone()),
                Scope::Disks => budget.device = Some(row.name.clone()),
                _ => return None,
            },
            Kind::Finding(indices) => {
                let mut findings = indices
                    .iter()
                    .zip(self.reports())
                    .filter_map(|(index, report)| index.map(|i| &report.findings[i]));
                let subject = findings.next()?.measurement(metric)?.subject.as_deref();
                // A pair of peaks on different resources has no single target.
                if let Some(peer) = findings.next()
                    && peer.measurement(metric)?.subject.as_deref() != subject
                {
                    return None;
                }
                if needs_cpu(metric) {
                    budget.cpu = Some(numeric_id(subject?)?);
                } else if needs_interface(metric) {
                    budget.interface = Some(subject?.to_owned());
                }
            }
        }
        // Imported reports can contain unknown measurements or names that
        // cannot be represented by a saved limit.
        Budget::validate_limits(std::slice::from_ref(&budget)).ok()?;
        Some(budget)
    }
}

impl Budget {
    pub fn same_target(&self, other: &Self) -> bool {
        self.metric == other.metric
            && self.device == other.device
            && self.cpu == other.cpu
            && self.interface == other.interface
            && self.process == other.process
    }

    pub fn maximum_text(&self) -> String {
        format!(
            "{}.{:02}",
            self.maximum_hundredths / 100,
            self.maximum_hundredths % 100
        )
    }

    pub fn with_maximum(&self, text: &str) -> Result<Self> {
        let (_, percentage) = limit_spec(self.metric)?;
        let updated = Self {
            maximum_hundredths: parse_limit(text, "Maximum", percentage)?,
            ..self.clone()
        };
        ensure!(
            Self::validate_limits(std::slice::from_ref(&updated)).is_ok(),
            "Choose a valid target for this measurement"
        );
        Ok(updated)
    }

    pub fn from_flag(flag: &str, value: &str) -> Result<Self> {
        let (_, metric, percentage) = LIMITS
            .into_iter()
            .find(|(name, _, _)| *name == flag)
            .with_context(|| format!("Unknown Linux triage budget option {flag}"))?;
        let split = if metric == BudgetMetric::ProcessCpu {
            value.rsplit_once('=')
        } else {
            value.split_once('=')
        };
        let (target, value) = split.map_or((None, value), |(name, limit)| (Some(name), limit));
        let (device, cpu, interface, process) = if metric == BudgetMetric::ProcessCpu {
            let process = target
                .and_then(|target| target.split_once(':'))
                .and_then(|(uid, command)| {
                    numeric_id(uid).map(|uid| ProcessTarget {
                        uid,
                        command: command.to_owned(),
                    })
                })
                .with_context(|| format!("{flag} requires UID:COMMAND=N with a nonnegative UID"))?;
            (None, None, None, Some(process))
        } else if needs_cpu(metric) {
            let cpu = target.and_then(numeric_id).with_context(|| {
                format!("{flag} requires CPU=N with a nonnegative logical CPU number")
            })?;
            (None, Some(cpu), None, None)
        } else if needs_interface(metric) {
            ensure!(target.is_some(), "{flag} requires INTERFACE=N");
            (None, None, target.map(str::to_owned), None)
        } else {
            (target.map(str::to_owned), None, None, None)
        };
        Ok(Self {
            metric,
            maximum_hundredths: parse_limit(value, flag, percentage)?,
            device,
            cpu,
            interface,
            process,
        })
    }

    pub fn load_settings(path: &Path) -> Result<Vec<Self>> {
        Self::from_options(capture_settings::load(
            path,
            "Linux triage budget",
            SETTINGS_MAX_KIB,
        )?)
    }

    pub(super) fn parse_settings(bytes: &[u8]) -> Result<Vec<Self>> {
        Self::from_options(capture_settings::parse(
            bytes,
            "Linux triage budget",
            SETTINGS_MAX_KIB,
        )?)
    }

    fn from_options(options: Options) -> Result<Vec<Self>> {
        let budgets = options
            .limits
            .into_iter()
            .map(|limit| {
                let (flag, percentage) = limit_spec(limit.metric)?;
                Ok(Self {
                    metric: limit.metric,
                    maximum_hundredths: parse_limit(&limit.maximum, flag, percentage)?,
                    device: limit.device,
                    cpu: limit.cpu,
                    interface: limit.interface,
                    process: limit.process,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Self::validate_limits(&budgets)?;
        Ok(budgets)
    }

    pub fn settings_json(budgets: &[Self]) -> Result<String> {
        Self::validate_limits(budgets)?;
        let json = capture_settings::json(Options {
            limits: budgets
                .iter()
                .map(|budget| SavedLimit {
                    metric: budget.metric,
                    device: budget.device.clone(),
                    cpu: budget.cpu,
                    interface: budget.interface.clone(),
                    process: budget.process.clone(),
                    maximum: budget.maximum_text(),
                })
                .collect(),
        })?;
        ensure!(
            json.len() as u64 <= SETTINGS_MAX_KIB * 1024,
            "The Linux triage budget settings exceed {SETTINGS_MAX_KIB} KiB"
        );
        Ok(json)
    }

    pub fn validate_limits(budgets: &[Self]) -> Result<()> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one triage comparison limit"
        );
        let mut seen = HashSet::new();
        for budget in budgets {
            let (flag, percentage) = limit_spec(budget.metric)?;
            if let Some(device) = budget.device.as_deref() {
                ensure!(
                    budget.metric.probe() == "iostat",
                    "Only disk limits support a device"
                );
                ensure!(
                    valid_name(device),
                    "Use an iostat device name without whitespace, control characters, or '='"
                );
            }
            if needs_cpu(budget.metric) {
                ensure!(budget.cpu.is_some(), "{flag} requires a logical CPU number");
            } else {
                ensure!(
                    budget.cpu.is_none(),
                    "Only logical CPU limits support a CPU number"
                );
            }
            let interface = budget.interface.as_deref();
            if needs_interface(budget.metric) {
                let interface = interface
                    .with_context(|| format!("{flag} requires a network interface name"))?;
                ensure!(
                    valid_name(interface),
                    "Use a sar interface name without whitespace, control characters, or '='"
                );
            } else {
                ensure!(
                    interface.is_none(),
                    "Only interface limits support a network interface name"
                );
            }
            let process = budget.process.as_ref();
            if budget.metric == BudgetMetric::ProcessCpu {
                let process = process
                    .with_context(|| format!("{flag} requires a process UID and command"))?;
                let command = process.command.as_str();
                ensure!(
                    !command.is_empty()
                        && command.trim_ascii() == command
                        && !command.contains(['\r', '\n', '\0']),
                    "Use a nonempty pidstat command name on one line without surrounding whitespace"
                );
            } else {
                ensure!(
                    process.is_none(),
                    "Only process CPU limits support a process target"
                );
            }
            ensure!(
                seen.insert((
                    budget.metric,
                    budget.device.as_deref(),
                    budget.cpu,
                    interface,
                    process,
                )),
                "Specify {flag} only once for the same target"
            );
            ensure!(
                budget.maximum_hundredths <= max_for(percentage),
                "{}",
                invalid_limit(flag, percentage)
            );
        }
        Ok(())
    }
}

fn numeric_id(id: &str) -> Option<u32> {
    if id.bytes().all(|byte| byte.is_ascii_digit()) {
        id.parse().ok()
    } else {
        None
    }
}

fn needs_cpu(metric: BudgetMetric) -> bool {
    matches!(
        metric,
        BudgetMetric::LogicalCpuBusy
            | BudgetMetric::LogicalCpuIoWait
            | BudgetMetric::LogicalCpuSteal
    )
}

fn needs_interface(metric: BudgetMetric) -> bool {
    matches!(
        metric,
        BudgetMetric::InterfaceReceive
            | BudgetMetric::InterfaceTransmit
            | BudgetMetric::InterfaceTraffic
    )
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|char| char.is_whitespace() || char.is_control() || char == '=')
}

fn limit_spec(metric: BudgetMetric) -> Result<(&'static str, bool)> {
    LIMITS
        .into_iter()
        .find_map(|(flag, candidate, percentage)| {
            (candidate == metric).then_some((flag, percentage))
        })
        .context("Unsupported Linux triage budget metric")
}

fn max_for(percentage: bool) -> u64 {
    if percentage { 10_000 } else { MAX_HUNDREDTHS }
}

fn invalid_limit(flag: &str, percentage: bool) -> String {
    if percentage {
        format!("{flag} requires a number from 0 to 100 with up to two decimal places")
    } else {
        format!(
            "{flag} requires a nonnegative decimal with up to two decimal places in the supported range"
        )
    }
}

fn parse_limit(value: &str, flag: &str, percentage: bool) -> Result<u64> {
    parse_hundredths(value)
        .filter(|&value| value <= max_for(percentage))
        .with_context(|| invalid_limit(flag, percentage))
}

fn parse_hundredths(text: &str) -> Option<u64> {
    let (whole, fraction) = text
        .split_once('.')
        .map_or((text, None), |(whole, fraction)| (whole, Some(fraction)));
    if !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let amount = whole.parse::<u64>().ok()?.checked_mul(100)?;
    match fraction {
        None => Some(amount),
        Some(fraction)
            if (1..=2).contains(&fraction.len())
                && fraction.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            let places = if fraction.len() == 1 { 10 } else { 1 };
            amount.checked_add(fraction.parse::<u64>().ok()? * places)
        }
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_maxima_use_cli_precision_and_range_without_changing_the_target() {
        let flag = "--max-logical-cpu-busy-increase-pp";
        let cpu = Budget::from_flag(flag, "3=0").unwrap();
        assert_eq!(cpu.maximum_text(), "0.00");
        for (text, expected) in [("0.01", "0.01"), ("4.5", "4.50"), ("100", "100.00")] {
            let edited = cpu.with_maximum(text).unwrap();
            assert_eq!(edited.maximum_text(), expected);
            assert!(edited == Budget::from_flag(flag, &format!("3={text}")).unwrap());
            assert!(cpu.same_target(&edited));
        }
        assert!(!cpu.same_target(&Budget::from_flag(flag, "4=0").unwrap()));
        for text in [
            "", "-1", ".5", "1.", "0.001", "1e2", " 1", "1,5", "100.01", "0=3",
        ] {
            let Err(error) = cpu.with_maximum(text) else {
                panic!("Accepted invalid maximum {text}");
            };
            let error = error.to_string();
            assert!(
                error.contains("0 to 100") && !error.contains("--"),
                "{error}"
            );
            assert!(Budget::from_flag(flag, &format!("3={text}")).is_err());
        }
        let process = Budget::from_flag("--max-process-cpu-increase-pp", "7:job=a=0").unwrap();
        let peak = process.with_maximum("150.05").unwrap();
        assert_eq!(peak.maximum_text(), "150.05");
        assert_eq!(peak.process.as_ref().unwrap().command, "job=a");
        assert_eq!(
            process
                .with_maximum("90071992547409.91")
                .unwrap()
                .maximum_text(),
            "90071992547409.91"
        );
        assert!(process.with_maximum("90071992547409.92").is_err());
        assert!(process.with_maximum("18446744073709551616").is_err());
        let invalid = Budget::from_flag("--max-io-latency-increase-ms", "bad name=1").unwrap();
        assert!(invalid.with_maximum("1").is_err());
    }
}
