use super::{Change, Kind, Scope, check_complete, same_recipe};
use crate::ssh::{
    TriageDelta, TriageReport,
    triage::{CpuRows, DiskRows, InterfaceRows, Metric, NamedPeaks, PeakReading, Sample},
};
use std::collections::BTreeSet;

pub(super) struct NamedChange {
    pub name: String,
    pub metric: Metric,
    pub comparable: bool,
    readings: [Option<PeakReading>; 2],
}

impl NamedChange {
    pub fn value(&self, side: usize) -> Option<String> {
        let value = self.readings[side]?.value;
        Some(match self.metric {
            Metric::DeviceBusy
            | Metric::LogicalCpuBusy
            | Metric::LogicalCpuIoWait
            | Metric::LogicalCpuSteal => format!("{value:.1}%"),
            Metric::IoLatency => format!("{value:.2} ms"),
            Metric::InterfaceReceive | Metric::InterfaceTransmit | Metric::InterfaceTraffic => {
                format!("{value:.2} KiB/s")
            }
            _ => format!("{value:.2}"),
        })
    }

    pub fn line(&self, side: usize) -> Option<usize> {
        self.readings[side].map(|reading| reading.line)
    }
}

pub(super) fn changes(reports: [&TriageReport; 2], same_target: bool, scope: Scope) -> Vec<Change> {
    type ReadPeaks = for<'a> fn(&'a Sample) -> NamedPeaks<'a>;
    let (probe_id, read): (&str, ReadPeaks) = match scope {
        Scope::Disks => ("iostat", |sample| DiskRows::new(sample).peaks_by_device()),
        Scope::Interfaces => ("sar-dev", |sample| {
            InterfaceRows::new(sample).peaks_by_interface()
        }),
        Scope::Cpus => ("mpstat", |sample| CpuRows::new(sample).peaks_by_cpu()),
        Scope::Summary => return Vec::new(),
    };
    let probe = reports[0]
        .target
        .probes
        .iter()
        .position(|probe| probe.id == probe_id)
        .expect("validated triage report contains the selected probe");
    let qualified = same_target
        && same_recipe(reports, probe)
        && reports.iter().all(|report| {
            check_complete(report, probe) && report.collection.samples[probe].exit_status == Some(0)
        });
    let tables = reports.map(|report| read(&report.collection.samples[probe]));
    let keys: BTreeSet<_> = tables
        .iter()
        .flat_map(|table| table.keys().copied())
        .collect();
    let mut keys: Vec<_> = keys.into_iter().collect();
    if scope == Scope::Cpus {
        keys.sort_by_key(|&(name, metric)| (cpu_id(name), name, metric));
    }
    keys.into_iter()
        .map(|key @ (name, metric)| {
            let [before, after] = tables.each_ref().map(|table| table.get(&key).copied());
            let comparable = qualified && before.is_some() && after.is_some();
            let delta = before
                .zip(after)
                .filter(|_| comparable)
                .and_then(|(before, after)| {
                    TriageDelta::from_measurements(before.value, after.value, metric)
                });
            Change {
                probe,
                kind: Kind::Named(NamedChange {
                    name: name.into(),
                    metric,
                    comparable,
                    readings: [before, after],
                }),
                delta,
            }
        })
        .collect()
}

pub(super) fn cpu_id(name: &str) -> u32 {
    name.parse().expect("mpstat rows contain numeric CPU IDs")
}
