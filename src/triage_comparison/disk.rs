use super::{Change, Kind, check_complete, same_recipe};
use crate::ssh::{
    TriageDelta, TriageReport,
    triage::{DISK_METRICS, DiskPeak, DiskRows, Metric},
};
use std::collections::BTreeSet;

pub(super) struct DiskChange {
    pub device: String,
    pub metric: Metric,
    pub comparable: bool,
    readings: [Option<Reading>; 2],
}

#[derive(Clone, Copy)]
struct Reading {
    value: f64,
    line: usize,
}

impl From<DiskPeak<'_>> for Reading {
    fn from(peak: DiskPeak<'_>) -> Self {
        Self {
            value: peak.value,
            line: peak.line,
        }
    }
}

impl DiskChange {
    pub fn value(&self, side: usize) -> Option<String> {
        let value = self.readings[side]?.value;
        Some(match self.metric {
            Metric::DeviceBusy => format!("{value:.1}%"),
            Metric::IoLatency => format!("{value:.2} ms"),
            _ => format!("{value:.2}"),
        })
    }

    pub fn line(&self, side: usize) -> Option<usize> {
        self.readings[side].map(|reading| reading.line)
    }
}

pub(super) fn changes(reports: [&TriageReport; 2], same_target: bool) -> Vec<Change> {
    let probe = reports[0]
        .target
        .probes
        .iter()
        .position(|probe| probe.id == "iostat")
        .expect("validated triage report contains iostat");
    let qualified = same_target
        && same_recipe(reports, probe)
        && reports.iter().all(|report| {
            check_complete(report, probe) && report.collection.samples[probe].exit_status == Some(0)
        });
    let tables =
        reports.map(|report| DiskRows::new(&report.collection.samples[probe]).peaks_by_device());
    let names: BTreeSet<_> = tables
        .iter()
        .flat_map(|table| table.keys().copied())
        .collect();
    let mut changes = Vec::new();
    for device in names {
        for (index, metric) in DISK_METRICS.into_iter().enumerate() {
            let [before, after] = tables.each_ref().map(|table| {
                table
                    .get(device)
                    .and_then(|peaks| peaks[index])
                    .map(Reading::from)
            });
            if before.is_none() && after.is_none() {
                continue;
            }
            let comparable = qualified && before.is_some() && after.is_some();
            let delta = before
                .zip(after)
                .filter(|_| comparable)
                .and_then(|(before, after)| {
                    TriageDelta::from_measurements(before.value, after.value, metric)
                });
            changes.push(Change {
                probe,
                kind: Kind::Disk(DiskChange {
                    device: device.into(),
                    metric,
                    comparable,
                    readings: [before, after],
                }),
                delta,
            });
        }
    }
    changes
}
