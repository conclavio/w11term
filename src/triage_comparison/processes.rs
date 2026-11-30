use super::{Change, Kind, comparable_probe};
use crate::ssh::{TriageDelta, TriageReport, triage::Metric};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) struct Peak {
    pub pid: u32,
    pub line: usize,
    cpu: f64,
}

pub(super) struct ProcessChange {
    pub uid: u32,
    pub command: String,
    pub comparable: bool,
    pub peaks: [Option<Peak>; 2],
}

impl ProcessChange {
    pub fn value(&self, side: usize) -> Option<String> {
        let peak = self.peaks[side]?;
        Some(format!("{:.1}% · PID {}", peak.cpu, peak.pid))
    }
}

pub(super) fn changes(reports: [&TriageReport; 2], same_endpoint: bool) -> Vec<Change> {
    let probe = reports[0]
        .target
        .probes
        .iter()
        .position(|probe| probe.id == "pidstat")
        .expect("validated triage report contains pidstat");
    let qualified = comparable_probe(reports, probe, same_endpoint);
    let mut groups = BTreeMap::<_, [Option<Peak>; 2]>::new();
    for (side, report) in reports.into_iter().enumerate() {
        for row in report.pidstat_rows() {
            let peak = &mut groups.entry((row.command, row.uid)).or_default()[side];
            if peak.is_none_or(|peak| row.cpu > peak.cpu) {
                *peak = Some(Peak {
                    pid: row.pid.get(),
                    line: row.line,
                    cpu: row.cpu,
                });
            }
        }
    }
    let highest = |peaks: &[Option<Peak>; 2]| {
        peaks
            .iter()
            .flatten()
            .map(|peak| peak.cpu)
            .fold(0.0, f64::max)
    };
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by(|(_, left), (_, right)| highest(right).total_cmp(&highest(left)));
    groups
        .into_iter()
        .map(|((command, uid), peaks)| {
            let matched = peaks[0].zip(peaks[1]).filter(|_| qualified);
            Change {
                probe,
                kind: Kind::Process(ProcessChange {
                    uid,
                    command: command.into(),
                    comparable: matched.is_some(),
                    peaks,
                }),
                delta: matched.and_then(|(before, after)| {
                    TriageDelta::from_measurements(before.cpu, after.cpu, Metric::ProcessCpu)
                }),
            }
        })
        .collect()
}
