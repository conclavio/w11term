use super::{
    Change, Comparison, Kind, check_complete, comparable_probe, time::local_observation_time,
};
use crate::ssh::{TriageDelta, TriagePidstatRow, TriageReport, triage::Metric};
use chrono::NaiveTime;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) struct Peak {
    pub pid: u32,
    pub line: usize,
    pub cpu: f64,
}

impl From<&TriagePidstatRow<'_>> for Peak {
    fn from(row: &TriagePidstatRow<'_>) -> Self {
        Self {
            pid: row.pid.get(),
            line: row.line,
            cpu: row.cpu,
        }
    }
}

pub(super) type Peaks<'a> = BTreeMap<(&'a str, u32), Peak>;

pub(super) fn peaks(report: &TriageReport) -> Peaks<'_> {
    let mut peaks = Peaks::new();
    for row in report.pidstat_rows() {
        let key = (row.command, row.uid);
        if peaks.get(&key).is_none_or(|peak| row.cpu > peak.cpu) {
            peaks.insert(key, Peak::from(&row));
        }
    }
    peaks
}

#[derive(Clone, Copy)]
struct IntervalPeak {
    number: usize,
    clock: NaiveTime,
    peak: Peak,
}

type IntervalGroups<'a> = BTreeMap<(&'a str, u32), Vec<IntervalPeak>>;

fn intervals(report: &TriageReport) -> (usize, IntervalGroups<'_>) {
    let mut reported = 0;
    let mut clock = None;
    let mut groups = IntervalGroups::new();
    for row in report.pidstat_rows() {
        if clock != Some(row.clock) {
            reported += 1;
            clock = Some(row.clock);
        }
        let slots = groups.entry((row.command, row.uid)).or_default();
        if let Some(slot) = slots.last_mut().filter(|slot| slot.number == reported) {
            if row.cpu > slot.peak.cpu {
                slot.peak = Peak::from(&row);
            }
        } else {
            slots.push(IntervalPeak {
                number: reported,
                clock: row.clock,
                peak: Peak::from(&row),
            });
        }
    }
    (reported, groups)
}

fn highest_peak(rows: &[IntervalPeak]) -> Option<Peak> {
    rows.iter()
        .map(|row| row.peak)
        .reduce(|best, peak| if peak.cpu > best.cpu { peak } else { best })
}

#[derive(Serialize)]
pub struct ProcessIntervals<'a> {
    pub reported: usize,
    pub complete: bool,
    pub observations: Vec<ProcessInterval<'a>>,
}

#[derive(Serialize)]
pub struct ProcessInterval<'a> {
    pub interval: usize,
    pub recorded_clock: String,
    pub local_time: Option<String>,
    pub pid: u32,
    pub cpu_percent: f64,
    pub stdout_line: usize,
    pub text: &'a str,
}

impl ProcessIntervals<'_> {
    pub fn coverage_label(&self, side: &str) -> String {
        let qualifier = if self.complete {
            ""
        } else {
            " · Incomplete probe"
        };
        format!(
            "{side} · Process observed in {} of {} reported intervals{qualifier}",
            self.observations.len(),
            self.reported
        )
    }
}

impl ProcessInterval<'_> {
    pub fn label(&self, local_timestamps: bool) -> String {
        let time = if local_timestamps {
            self.local_time.as_deref().unwrap_or(&self.recorded_clock)
        } else {
            &self.recorded_clock
        };
        format!(
            "Interval {} · {time} · {:.1}% · PID {} · pidstat output line {}",
            self.interval, self.cpu_percent, self.pid, self.stdout_line
        )
    }
}

pub(super) struct ProcessChange {
    pub uid: u32,
    pub command: String,
    pub comparable: bool,
    pub peaks: [Option<Peak>; 2],
    intervals: [Vec<IntervalPeak>; 2],
    reported: [usize; 2],
}

impl Comparison {
    pub fn process_intervals<'a>(
        &'a self,
        change: &Change,
        side: usize,
    ) -> Option<ProcessIntervals<'a>> {
        let Kind::Process(reading) = &change.kind else {
            return None;
        };
        let report = &self.reports[side];
        let sample = &report.collection.samples[change.probe];
        let mut lines = sample.stdout.text.lines();
        let mut previous = 0;
        let observations = reading.intervals[side]
            .iter()
            .filter_map(|interval| {
                let peak = interval.peak;
                let text = lines.nth(peak.line.checked_sub(previous + 1)?)?.trim();
                previous = peak.line;
                Some(ProcessInterval {
                    interval: interval.number,
                    recorded_clock: interval.clock.format("%H:%M:%S").to_string(),
                    local_time: local_observation_time(sample, text),
                    pid: peak.pid,
                    cpu_percent: peak.cpu,
                    stdout_line: peak.line,
                    text,
                })
            })
            .collect();
        Some(ProcessIntervals {
            reported: reading.reported[side],
            complete: check_complete(report, change.probe) && sample.exit_status == Some(0),
            observations,
        })
    }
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
    let mut groups = BTreeMap::<_, [Vec<IntervalPeak>; 2]>::new();
    let mut reported = [0; 2];
    for (side, report) in reports.into_iter().enumerate() {
        let (count, side_groups) = intervals(report);
        reported[side] = count;
        for (key, values) in side_groups {
            groups.entry(key).or_default()[side] = values;
        }
    }
    let highest = |peaks: &[Option<Peak>; 2]| {
        peaks
            .iter()
            .flatten()
            .map(|peak| peak.cpu)
            .fold(0.0, f64::max)
    };
    let mut groups: Vec<_> = groups
        .into_iter()
        .map(|(key, values)| {
            let peaks = values.each_ref().map(|side| highest_peak(side));
            (key, values, peaks)
        })
        .collect();
    groups.sort_by(|(_, _, left), (_, _, right)| highest(right).total_cmp(&highest(left)));
    groups
        .into_iter()
        .map(|((command, uid), intervals, peaks)| {
            let matched = peaks[0].zip(peaks[1]).filter(|_| qualified);
            Change {
                probe,
                kind: Kind::Process(ProcessChange {
                    uid,
                    command: command.into(),
                    comparable: matched.is_some(),
                    peaks,
                    intervals,
                    reported,
                }),
                delta: matched.and_then(|(before, after)| {
                    TriageDelta::from_measurements(before.cpu, after.cpu, Metric::ProcessCpu)
                }),
            }
        })
        .collect()
}
