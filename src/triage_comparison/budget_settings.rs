use super::{Budget, BudgetMetric};
use crate::ssh::triage::capture_settings;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

const LIMITS: [(&str, BudgetMetric, bool); 8] = [
    ("--max-cpu-busy-increase-pp", BudgetMetric::CpuBusy, true),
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
    (
        "--max-tcp-retransmits-increase-per-second",
        BudgetMetric::TcpRetransmits,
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
    maximum: String,
}

impl Budget {
    pub fn from_flag(flag: &str, value: &str) -> Result<Self> {
        let (_, metric, percentage) = LIMITS
            .into_iter()
            .find(|(name, _, _)| *name == flag)
            .with_context(|| format!("Unknown Linux triage budget option {flag}"))?;
        let (target, value) = value
            .split_once('=')
            .map_or((None, value), |(name, limit)| (Some(name), limit));
        let (device, cpu) = if needs_cpu(metric) {
            let cpu = target
                .filter(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|id| id.parse::<u32>().ok())
                .with_context(|| {
                    format!("{flag} requires CPU=N with a nonnegative logical CPU number")
                })?;
            (None, Some(cpu))
        } else {
            (target.map(str::to_owned), None)
        };
        parse(metric, flag, percentage, device, cpu, value)
    }

    pub fn load_settings(path: &Path) -> Result<Vec<Self>> {
        let options: Options =
            capture_settings::load(path, "Linux triage budget", SETTINGS_MAX_KIB)?;
        let budgets = options
            .limits
            .into_iter()
            .map(|limit| {
                let (flag, percentage) = limit_spec(limit.metric)?;
                parse(
                    limit.metric,
                    flag,
                    percentage,
                    limit.device,
                    limit.cpu,
                    &limit.maximum,
                )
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
                    matches!(
                        budget.metric,
                        BudgetMetric::DeviceBusy | BudgetMetric::IoLatency
                    ),
                    "Only device busy time and I/O latency limits support a device"
                );
                ensure!(
                    !device.is_empty()
                        && !device.chars().any(|char| {
                            char.is_whitespace() || char.is_control() || char == '='
                        }),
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
            ensure!(
                seen.insert((budget.metric, budget.device.as_deref(), budget.cpu)),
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

fn needs_cpu(metric: BudgetMetric) -> bool {
    matches!(
        metric,
        BudgetMetric::LogicalCpuBusy
            | BudgetMetric::LogicalCpuIoWait
            | BudgetMetric::LogicalCpuSteal
    )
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

fn parse(
    metric: BudgetMetric,
    flag: &str,
    percentage: bool,
    device: Option<String>,
    cpu: Option<u32>,
    value: &str,
) -> Result<Budget> {
    let maximum_hundredths = parse_hundredths(value)
        .filter(|&value| value <= max_for(percentage))
        .with_context(|| invalid_limit(flag, percentage))?;
    Ok(Budget {
        metric,
        maximum_hundredths,
        device,
        cpu,
    })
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
