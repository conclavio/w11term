use super::{Budget, BudgetMetric, ProcessTarget};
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

impl Budget {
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
        let options: Options =
            capture_settings::load(path, "Linux triage budget", SETTINGS_MAX_KIB)?;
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
                    maximum: format!(
                        "{}.{:02}",
                        budget.maximum_hundredths / 100,
                        budget.maximum_hundredths % 100
                    ),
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
