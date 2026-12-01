use super::super::{DeviceId, Identity, Unit};
use super::{Decision, InconclusiveReason, Metric, Outcome, PeakReport, SavedHistory};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiskPeakMetric {
    ReadWait,
    WriteWait,
    AverageQueue,
}

impl DiskPeakMetric {
    pub fn label(self) -> &'static str {
        self.measurement().group_and_label().1
    }

    fn measurement(self) -> Metric {
        match self {
            Self::ReadWait => Metric::DiskReadWait,
            Self::WriteWait => Metric::DiskWriteWait,
            Self::AverageQueue => Metric::DiskAverageQueue,
        }
    }
}

#[derive(Clone, Copy)]
pub struct DiskPeakBudget {
    pub metric: DiskPeakMetric,
    pub maximum_increase: u64,
}

pub struct DiskBudgets<'a> {
    pub number: (u32, u32),
    pub budgets: &'a [DiskPeakBudget],
}

#[derive(Serialize)]
pub(super) struct Report {
    device_number: String,
    before_boot_id: Option<String>,
    after_boot_id: Option<String>,
    before_identities: Vec<Value>,
    after_identities: Vec<Value>,
    pub(super) checks: Vec<DiskCheck>,
}

#[derive(Serialize)]
pub struct DiskCheck {
    pub metric: DiskPeakMetric,
    pub unit: Unit,
    pub maximum_increase: u64,
    pub before: Option<PeakReport<String>>,
    pub after: Option<PeakReport<String>>,
    pub observed_increase: Option<u64>,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<InconclusiveReason>,
}

impl DiskCheck {
    pub fn reason(&self) -> Option<&'static str> {
        use InconclusiveReason::*;
        Some(match self.reason? {
            StaleHistory => "One or both captures are stale.",
            DifferentEndpoint => "The captures came from different SSH endpoints.",
            MissingBootId => "One or both captures lack a Linux boot ID.",
            DifferentBoot => "The captures came from different Linux boots.",
            AmbiguousDevice => "A capture contains multiple identities for this device number.",
            MissingDevice => "One or both captures lack this device.",
            UnknownDeviceSequence => {
                "Linux did not report a device sequence in one or both captures."
            }
            DeviceChanged => "The device identity changed between captures.",
            MissingPeak => "One or both captures lack this measurement.",
            InsufficientSamples => "One or both captures have too few measured intervals.",
        })
    }
}

impl Report {
    pub(super) fn new(
        histories: [&SavedHistory; 2],
        limits: DiskBudgets<'_>,
        min_samples: usize,
    ) -> Self {
        let identities = histories.map(|history| {
            history
                .measured
                .iter()
                .flat_map(|sample| sample.block.keys())
                .filter(|id| id.number == limits.number)
                .collect::<BTreeSet<_>>()
        });
        let selected = identities
            .each_ref()
            .map(|ids| ids.first().copied().filter(|_| ids.len() == 1));
        let disqualified = eligibility(histories, &identities, selected);
        let checks = limits
            .budgets
            .iter()
            .map(|budget| {
                let metric = budget.metric.measurement();
                let readings = std::array::from_fn(|side| {
                    let id = selected[side]?;
                    histories[side].peak(|sample| metric.disk_reading(sample.block.get(id)?))
                });
                let decision = Decision::new(
                    &readings,
                    budget.maximum_increase,
                    min_samples,
                    disqualified,
                );
                let [before, after] = readings;
                DiskCheck {
                    metric: budget.metric,
                    unit: metric.unit(),
                    maximum_increase: budget.maximum_increase,
                    before,
                    after,
                    observed_increase: decision.observed,
                    outcome: decision.outcome,
                    reason: decision.reason,
                }
            })
            .collect();
        let [before_identities, after_identities] = identities.map(|ids| {
            ids.into_iter()
                .map(|id| Identity::Device(id).document())
                .collect()
        });
        let (major, minor) = limits.number;
        Self {
            device_number: format!("{major}:{minor}"),
            before_boot_id: histories[0].boot_id.as_deref().map(str::to_owned),
            after_boot_id: histories[1].boot_id.as_deref().map(str::to_owned),
            before_identities,
            after_identities,
            checks,
        }
    }

    pub(super) fn outcomes(&self) -> impl Iterator<Item = Outcome> + '_ {
        self.checks.iter().map(|check| check.outcome)
    }
}

pub fn parse_disk_limit(value: &str) -> Result<u64> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let (whole, fraction) = value
        .split_once('.')
        .map_or((value, None), |(whole, fraction)| (whole, Some(fraction)));
    ensure!(
        digits(whole) && fraction.is_none_or(|part| digits(part) && part.len() <= 3),
        "Use a nonnegative number with up to three decimal places"
    );
    let whole = whole.parse::<u64>().context("Limit is too large")?;
    let fraction = fraction.map_or(Ok(0), |part| {
        part.parse::<u64>()
            .map(|value| value * 10u64.pow((3 - part.len()) as u32))
    })?;
    whole
        .checked_mul(1000)
        .and_then(|value| value.checked_add(fraction))
        .context("Limit is too large")
}

fn eligibility(
    [before, after]: [&SavedHistory; 2],
    identities: &[BTreeSet<&DeviceId>; 2],
    selected: [Option<&DeviceId>; 2],
) -> Option<InconclusiveReason> {
    use InconclusiveReason::*;

    if before.stale || after.stale {
        return Some(StaleHistory);
    }
    if before.endpoint != after.endpoint {
        return Some(DifferentEndpoint);
    }
    let Some((before_boot, after_boot)) = before.boot_id.as_ref().zip(after.boot_id.as_ref())
    else {
        return Some(MissingBootId);
    };
    if before_boot != after_boot {
        return Some(DifferentBoot);
    }
    if identities.iter().any(|ids| ids.len() > 1) {
        return Some(AmbiguousDevice);
    }
    let [Some(before), Some(after)] = selected else {
        return Some(MissingDevice);
    };
    if before.sequence == 0 || after.sequence == 0 {
        return Some(UnknownDeviceSequence);
    }
    (before != after).then_some(DeviceChanged)
}
