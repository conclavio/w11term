use super::{Budget, BudgetMetric};
use crate::ssh::triage::capture_settings;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;

const LIMITS: [(&str, BudgetMetric, bool); 5] = [
    ("--max-cpu-busy-increase-pp", BudgetMetric::CpuBusy, true),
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

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Options {
    limits: Vec<SavedLimit>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedLimit {
    metric: BudgetMetric,
    maximum: String,
}

impl Budget {
    pub fn from_flag(flag: &str, value: &str) -> Result<Self> {
        let (_, metric, percentage) = LIMITS
            .into_iter()
            .find(|(name, _, _)| *name == flag)
            .with_context(|| format!("Unknown Linux triage budget option {flag}"))?;
        parse(metric, flag, percentage, value)
    }

    pub fn load_settings(path: &Path) -> Result<Vec<Self>> {
        let options: Options = capture_settings::load(path, "Linux triage budget", 16)?;
        let budgets = options
            .limits
            .into_iter()
            .map(|limit| {
                let (flag, percentage) = limit_spec(limit.metric)?;
                parse(limit.metric, flag, percentage, &limit.maximum)
            })
            .collect::<Result<Vec<_>>>()?;
        Self::validate_limits(&budgets)?;
        Ok(budgets)
    }

    pub fn settings_json(budgets: &[Self]) -> Result<String> {
        Self::validate_limits(budgets)?;
        capture_settings::json(Options {
            limits: budgets
                .iter()
                .map(|budget| SavedLimit {
                    metric: budget.metric,
                    maximum: format!(
                        "{}.{:02}",
                        budget.maximum_hundredths / 100,
                        budget.maximum_hundredths % 100
                    ),
                })
                .collect(),
        })
    }

    pub fn validate_limits(budgets: &[Self]) -> Result<()> {
        ensure!(
            !budgets.is_empty(),
            "Specify at least one triage comparison limit"
        );
        for (index, budget) in budgets.iter().enumerate() {
            let (flag, percentage) = limit_spec(budget.metric)?;
            ensure!(
                budgets[..index]
                    .iter()
                    .all(|prior| prior.metric != budget.metric),
                "Specify {flag} only once"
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

fn parse(metric: BudgetMetric, flag: &str, percentage: bool, value: &str) -> Result<Budget> {
    let maximum_hundredths = parse_hundredths(value)
        .filter(|&value| value <= max_for(percentage))
        .with_context(|| invalid_limit(flag, percentage))?;
    Ok(Budget {
        metric,
        maximum_hundredths,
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
