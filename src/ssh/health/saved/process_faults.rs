use super::{MeasuredValue, Process, ProcessRows, Processes, Section, display};
use crate::ssh::health::memory_activity::Metric::MajorFaults;
use std::cmp::Reverse;

pub(super) const TITLE: &str = "Process major page faults";

#[derive(Default)]
pub(super) struct Group {
    processes: usize,
    measured: usize,
    total: u128,
}

impl Group {
    pub(super) fn add(&mut self, process: &Process) {
        self.processes += 1;
        if let Some(rate) = process.major_millifaults_per_second {
            self.measured += 1;
            self.total += u128::from(rate);
        }
    }

    pub(super) fn counts(&self) -> Option<(usize, usize)> {
        (self.processes != 0).then_some((self.measured, self.processes))
    }

    pub(super) fn has_rates(&self) -> bool {
        self.measured != 0
    }

    pub(super) fn evidence(&self, complete: bool) -> Option<MeasuredValue> {
        if !self.has_rates() {
            return None;
        }
        Some(MeasuredValue {
            value: self.total.try_into().ok()?,
            lower_bound: !complete || self.measured != self.processes,
        })
    }
}

pub(super) fn scan_complete(rows: &ProcessRows, partial: bool) -> bool {
    !partial && rows.baseline_partial == Some(false)
}

pub(super) fn rate_evidence(processes: &Processes, name: &str) -> Option<MeasuredValue> {
    let (rows, partial) = processes.sample()?;
    let mut group = Group::default();
    for row in rows.entries.iter().filter(|row| row.name == name) {
        group.add(row);
    }
    group.evidence(scan_complete(rows, partial))
}

pub(super) fn coverage(rows: &ProcessRows, partial: bool, measured: usize) -> String {
    let mut status = format!("{measured} of {} processes measured", rows.entries.len());
    if partial {
        status.push_str(" · Partial sample");
    }
    match rows.baseline_partial {
        Some(false) => {}
        Some(true) => status.push_str(" · Partial baseline"),
        None => status.push_str(" · Baseline coverage unavailable"),
    }
    status
}

pub(super) fn section(processes: &Processes) -> Option<Section> {
    let (rows, partial) = processes.sample()?;
    let mut measured: Vec<_> = rows
        .entries
        .iter()
        .filter_map(|process| Some((process, process.major_millifaults_per_second?)))
        .collect();
    if measured.is_empty() {
        return None;
    }
    measured.sort_unstable_by_key(|(process, rate)| (Reverse(*rate), process.pid));
    Some(Section::new(
        TITLE,
        coverage(rows, partial, measured.len()),
        measured.into_iter().map(|(process, rate)| {
            (
                format!("{} (PID {})", display(&process.name), process.pid),
                MajorFaults.format(rate),
            )
        }),
    ))
}
