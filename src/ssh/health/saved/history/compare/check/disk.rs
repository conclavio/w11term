use super::super::{DeviceId, Identity};
use super::{
    InconclusiveReason, MeasurementBudget, MeasurementCheck, Metric, Outcome, SavedHistory,
};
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

pub type DiskPeakBudget = MeasurementBudget<DiskPeakMetric>;
pub type DiskCheck = MeasurementCheck<DiskPeakMetric>;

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
                DiskCheck::new(*budget, metric.unit(), readings, min_samples, disqualified)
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
    match before.same_boot(after) {
        Some(true) => {}
        Some(false) => return Some(DifferentBoot),
        None => return Some(MissingBootId),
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
