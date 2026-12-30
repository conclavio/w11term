//! Interval evidence for a selected comparison row, derived from saved output.
use super::{
    Arc, Change, Comparison, Kind, LineIndex, ProcessIntervals, TriageReport, check_complete,
    display_output, probe_comparison_issue,
};
use crate::ssh::{
    TriageDelta, TriageSampleStatus,
    triage::{IntervalIndex, Metric},
};
use serde::Serialize;

mod resource_table;
pub use resource_table::ResourceTable;

#[derive(Serialize)]
#[serde(untagged)]
pub enum Intervals<'a> {
    Process(ProcessIntervals<'a>),
    Metric(MetricIntervals<'a>),
}

pub struct IntervalPair<'a> {
    pub sides: [Intervals<'a>; 2],
    metric: Metric,
    unavailable: Option<&'static str>,
}

/// Earliest interval and signed change for each direction, using only
/// observations that can be compared at the same ordinal.
#[derive(Default)]
pub struct IntervalExtremes {
    pub increase: Option<(usize, TriageDelta)>,
    pub decrease: Option<(usize, TriageDelta)>,
}

impl IntervalPair<'_> {
    pub fn largest_changes(&self) -> IntervalExtremes {
        let mut changes = IntervalExtremes::default();
        if self.unavailable.is_some() {
            return changes;
        }

        // Merge the two sparse sequences by ordinal. A zip would compare
        // different intervals as soon as either report omitted a reading.
        let [before, after] = &self.sides;
        let mut right = after.points().peekable();
        let (mut high, mut low) = (0.0, 0.0);
        for (n, a) in before.points() {
            while right.next_if(|&(index, _)| index < n).is_some() {}
            let Some((_, b)) = right.next_if(|&(index, _)| index == n) else {
                continue;
            };
            let difference = b - a;
            if difference <= high && difference >= low {
                continue;
            }
            let Some(delta) = TriageDelta::from_measurements(a, b, self.metric) else {
                continue;
            };
            if difference > high {
                high = difference;
                changes.increase = Some((n, delta));
            } else {
                low = difference;
                changes.decrease = Some((n, delta));
            }
        }
        changes
    }

    /// Compare this sample number, even when the two overall peaks occurred elsewhere.
    pub fn change_label(&self, n: usize) -> String {
        let [before, after] = &self.sides;
        if let Some(reason) = self.unavailable {
            return format!("Interval {n} · {reason}");
        }
        let (Some((a, _)), Some((b, _))) = (before.value_at(n), after.value_at(n)) else {
            return format!("Interval {n} · No paired reading");
        };
        let difference = if a == b {
            "Unchanged".to_owned()
        } else if let Some(delta) = TriageDelta::from_measurements(a, b, self.metric) {
            delta.to_string()
        } else {
            "Below display precision".to_owned()
        };
        format!(
            "Interval {n} · {} → {} · {difference}",
            before.value_label(a),
            after.value_label(b)
        )
    }
}

#[derive(Serialize)]
pub struct MetricIntervals<'a> {
    pub metric: Metric,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub unit: &'static str,
    pub reported: usize,
    pub complete: bool,
    pub mean: Option<f64>,
    pub observations: Vec<MetricInterval<'a>>,
}

#[derive(Serialize)]
pub struct MetricInterval<'a> {
    pub interval: usize,
    pub value: f64,
    pub stdout_line: usize,
    pub text: &'a str,
    pub peak: bool,
}

pub struct Reading<'a> {
    pub interval: usize,
    pub label: String,
    pub stdout_line: usize,
    pub text: &'a str,
}

impl Comparison {
    pub fn interval_metric(&self, change: &Change) -> Option<Metric> {
        let metric = self
            .observation_metric(change, 0)
            .or_else(|| self.observation_metric(change, 1))?;
        (!matches!(
            metric,
            Metric::AvailableMemory | Metric::Load1m | Metric::Load5m | Metric::Load15m
        ))
        .then_some(metric)
    }

    pub fn interval_pair(&self, change: &Change) -> Option<IntervalPair<'_>> {
        let metric = self.interval_metric(change)?;
        let sides = [self.intervals(change, 0)?, self.intervals(change, 1)?];
        let reports = self.reports.each_ref().map(|r| r.as_ref());
        let mut unavailable = probe_comparison_issue(reports, change.probe, self.same_endpoint());
        // Summary charts can follow different CPUs, disks or interfaces.
        // A side without the finding has no resource to disagree with.
        if unavailable.is_none()
            && let [Intervals::Metric(a), Intervals::Metric(b)] = &sides
            && let (Some(x), Some(y)) = (&a.subject, &b.subject)
            && x != y
        {
            unavailable = Some("Different resources");
        }
        Some(IntervalPair {
            sides,
            metric,
            unavailable,
        })
    }

    pub fn intervals<'a>(&'a self, change: &Change, side: usize) -> Option<Intervals<'a>> {
        let metric = self.interval_metric(change)?;
        if metric == Metric::ProcessCpu {
            return self.process_intervals(change, side).map(Intervals::Process);
        }
        let report = &self.reports[side];
        let peak = self.observation_line(change, side).map(|(line, _)| line);
        // A summary peak can move between subjects. Keep each side on
        // its own contributor. Named views always use the selected identity.
        let subject = match &change.kind {
            Kind::Named(named) => Some(named.name.as_str()),
            Kind::Finding(indices) => indices[side]
                .and_then(|i| report.findings[i].measurement(metric)?.subject.as_deref()),
            _ => None,
        };
        self.stdout_lines[change.probe][side].metric_series(
            report,
            change.probe,
            metric,
            subject,
            peak,
            matches!(change.kind, Kind::Finding(_)),
        )
    }
}

/// Peak of this metric for one observed logical CPU, device or interface.
/// The line and interval are one-based positions in the original capture.
pub struct ResourcePeak {
    pub name: String,
    pub value: f64,
    pub interval: usize,
    pub stdout_line: usize,
    pub observed: usize,
}

/// One observation in the same probe interval as the inspected resource.
/// The index points into FindingTimeline::resource_peaks, so labels need
/// not be cloned for every change of interval.
pub struct ResourceReading {
    pub resource: usize,
    pub stdout_line: usize,
    pub value: f64,
    pub baseline: Option<f64>,
    pub baseline_line: Option<usize>,
    pub change: Option<TriageDelta>,
}

/// A single finding's source is fixed for the lifetime of its chart. Index
/// the immutable output once even if the user resizes the report repeatedly.
pub struct FindingTimeline {
    report: Arc<TriageReport>,
    probe: usize,
    finding: usize,
    lines: LineIndex,
    resources: std::sync::OnceLock<Vec<ResourcePeak>>,
}

impl FindingTimeline {
    pub fn new(report: &Arc<TriageReport>, probe: usize, finding: usize) -> Option<Self> {
        let sample = report.collection.samples.get(probe)?;
        let row = report.findings.get(finding)?;
        if row.sample_id != sample.id || row.metric()?.probe() != sample.id {
            return None;
        }
        let timeline = Self {
            report: report.clone(),
            probe,
            finding,
            lines: LineIndex::default(),
            resources: Default::default(),
        };
        let Intervals::Metric(series) = timeline.series()? else {
            return None;
        };
        ((series.reported > 1 || timeline.resource_peaks().len() > 1)
            && series.observations.iter().any(|r| r.peak))
        .then_some(timeline)
    }

    /// Reuse the interval index used for the main finding. A tie within a
    /// resource goes to its last maximum, just like the report summary.
    pub fn resource_peaks(&self) -> &[ResourcePeak] {
        self.resources.get_or_init(|| {
            let Some(index) = self.lines.intervals.get() else {
                return Vec::new();
            };
            let finding = &self.report.findings[self.finding];
            let Some(metric) = finding.metric() else {
                return Vec::new();
            };
            let mut peaks: Vec<_> = index
                .named_readings(metric)
                .filter_map(|(name, rows)| {
                    let row = rows.iter().max_by(|a, b| a.value.total_cmp(&b.value))?;
                    Some(ResourcePeak {
                        name: name.to_owned(),
                        value: row.value,
                        interval: row.interval,
                        stdout_line: row.line,
                        observed: rows.len(),
                    })
                })
                .collect();
            peaks.sort_unstable_by(|a, b| {
                b.value.total_cmp(&a.value).then_with(|| {
                    if finding.sample_id == "mpstat" {
                        super::named::cpu_id(&a.name).cmp(&super::named::cpu_id(&b.name))
                    } else {
                        a.name.cmp(&b.name)
                    }
                })
            });
            peaks
        })
    }

    /// Rank only resources observed at this exact ordinal. A baseline is
    /// resolved separately for each name. Missing samples never become zero.
    pub fn resources_at(&self, interval: usize, pinned: Option<usize>) -> Vec<ResourceReading> {
        let Some(index) = self.lines.intervals.get() else {
            return Vec::new();
        };
        let Some(metric) = self.report.findings[self.finding].metric() else {
            return Vec::new();
        };
        let mut readings: Vec<_> = self
            .resource_peaks()
            .iter()
            .enumerate()
            .filter_map(|(resource, peak)| {
                let rows = index.readings(&peak.name, metric);
                let at = |n| {
                    rows.binary_search_by_key(&n, |r| r.interval)
                        .ok()
                        .map(|i| &rows[i])
                };
                let current = at(interval)?;
                let before = pinned.and_then(at);
                let baseline = before.map(|r| r.value);
                Some(ResourceReading {
                    resource,
                    stdout_line: current.line,
                    value: current.value,
                    baseline,
                    baseline_line: before.map(|r| r.line),
                    change: baseline
                        .and_then(|v| TriageDelta::from_measurements(v, current.value, metric)),
                })
            })
            .collect();
        // Stable ties retain the order of the independent peak ranking.
        readings.sort_by(|a, b| b.value.total_cmp(&a.value));
        readings
    }

    /// Reopen the series containing a particular reading. A physical line
    /// must belong to the requested metric, even on an interleaved device table.
    pub fn series_for_line(&self, line: usize) -> Option<Intervals<'_>> {
        let finding = &self.report.findings[self.finding];
        let metric = finding.metric()?;
        let index = self.lines.intervals.get()?;
        if finding.measurement(metric)?.subject.is_none() {
            return index
                .readings("", metric)
                .iter()
                .any(|r| r.line == line)
                .then(|| self.series())?;
        }
        let (name, readings) = index
            .named_readings(metric)
            .find(|(_, rows)| rows.binary_search_by_key(&line, |r| r.line).is_ok())?;
        let peak = readings.iter().max_by(|a, b| a.value.total_cmp(&b.value))?;
        self.lines.metric_series(
            &self.report,
            self.probe,
            metric,
            Some(name),
            Some(peak.line),
            true,
        )
    }

    pub fn series(&self) -> Option<Intervals<'_>> {
        let row = &self.report.findings[self.finding];
        let metric = row.metric()?;
        let subject = row.measurement(metric)?.subject.as_deref();
        self.lines.metric_series(
            &self.report,
            self.probe,
            metric,
            subject,
            row.stdout_line,
            true,
        )
    }
}

impl LineIndex {
    fn metric_series<'a>(
        &self,
        report: &'a TriageReport,
        probe: usize,
        metric: Metric,
        subject: Option<&str>,
        peak: Option<usize>,
        finding: bool,
    ) -> Option<Intervals<'a>> {
        let sample = &report.collection.samples[probe];
        let unit = match metric {
            Metric::CpuBusy
            | Metric::SystemIoWait
            | Metric::SystemSteal
            | Metric::LogicalCpuBusy
            | Metric::LogicalCpuIoWait
            | Metric::LogicalCpuSteal
            | Metric::DeviceBusy => "%",
            Metric::RunnableTasks | Metric::BlockedTasks => "tasks",
            Metric::SwapIn
            | Metric::SwapOut
            | Metric::DiskRead
            | Metric::DiskWrite
            | Metric::DiskThroughput
            | Metric::InterfaceReceive
            | Metric::InterfaceTransmit
            | Metric::InterfaceTraffic => "KiB/s",
            Metric::DiskQueue => "requests",
            Metric::DiskReadIops | Metric::DiskWriteIops | Metric::DiskIops => "IOPS",
            Metric::IoLatency => "ms",
            Metric::TcpRetransmits | Metric::TcpInputErrors => "/s",
            Metric::ProcessCpu
            | Metric::AvailableMemory
            | Metric::Load1m
            | Metric::Load5m
            | Metric::Load15m => {
                return None;
            }
        };
        let index = self.intervals.get_or_init(|| {
            if finding
                && !matches!(
                    sample.status,
                    TriageSampleStatus::Ok | TriageSampleStatus::OutputLimit
                )
            {
                IntervalIndex::default()
            } else {
                IntervalIndex::new(sample)
            }
        });
        let readings = index.readings(subject.unwrap_or_default(), metric);
        let mut observations = Vec::with_capacity(readings.len());
        let mut mean = 0.0;
        for row in readings {
            observations.push(MetricInterval {
                interval: row.interval,
                value: row.value,
                stdout_line: row.line,
                text: self.get(&sample.stdout.text, row.line)?,
                peak: Some(row.line) == peak,
            });
            mean += (row.value - mean) / observations.len() as f64;
        }
        Some(Intervals::Metric(MetricIntervals {
            metric,
            subject: subject.map(str::to_owned),
            unit,
            reported: index.reported,
            complete: check_complete(report, probe) && sample.exit_status == Some(0),
            mean: (!observations.is_empty()).then_some(mean),
            observations,
        }))
    }
}

#[derive(Clone, Copy)]
pub struct MetricFormat {
    metric: Metric,
    unit: &'static str,
}

impl MetricIntervals<'_> {
    pub fn format(&self) -> MetricFormat {
        MetricFormat {
            metric: self.metric,
            unit: self.unit,
        }
    }

    pub fn value_label(&self, value: f64) -> String {
        self.format().value_label(value)
    }
}

impl MetricFormat {
    pub fn measurement_label(self) -> String {
        let label = self.metric.label();
        let measurement = label.strip_prefix("Peak ").unwrap_or(label);
        format!("{} · {measurement}", self.metric.probe())
    }

    pub fn value_label(self, value: f64) -> String {
        match self.metric {
            Metric::CpuBusy
            | Metric::SystemIoWait
            | Metric::SystemSteal
            | Metric::LogicalCpuBusy
            | Metric::LogicalCpuIoWait
            | Metric::LogicalCpuSteal
            | Metric::DeviceBusy => format!("{value:.1}%"),
            Metric::RunnableTasks | Metric::BlockedTasks if value == 1.0 => "1 task".into(),
            Metric::RunnableTasks | Metric::BlockedTasks if value.fract() == 0.0 => {
                format!("{value:.0} tasks")
            }
            Metric::RunnableTasks | Metric::BlockedTasks | Metric::SwapIn | Metric::SwapOut => {
                format!("{value:.1} {}", self.unit)
            }
            Metric::TcpRetransmits | Metric::TcpInputErrors => format!("{value:.2}/s"),
            _ => format!("{value:.2} {}", self.unit),
        }
    }
}

impl<'a> Intervals<'a> {
    pub fn reported(&self) -> usize {
        match self {
            Self::Process(series) => series.reported,
            Self::Metric(series) => series.reported,
        }
    }

    pub fn coverage_label(&self, side: &str) -> String {
        match self {
            Self::Process(series) => series.coverage_label(side),
            Self::Metric(series) => {
                let count = series.observations.len();
                let total = series.reported;
                let subject = series.subject.as_deref().map_or_else(String::new, |name| {
                    let prefix = if series.metric.probe() == "mpstat" {
                        "CPU "
                    } else {
                        ""
                    };
                    format!(" · {prefix}{}", display_output(name))
                });
                let mut text = format!("{side}{subject} · {count} of {total} intervals");
                if let Some(mean) = series.mean {
                    text.push_str(&format!(" · Mean {}", series.value_label(mean)));
                }
                if !series.complete {
                    text.push_str(" · Incomplete probe");
                }
                text
            }
        }
    }

    fn count(&self) -> usize {
        match self {
            Self::Process(series) => series.observations.len(),
            Self::Metric(series) => series.observations.len(),
        }
    }

    pub fn points(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        (0..self.count()).map(|index| match self {
            Self::Process(series) => {
                let row = &series.observations[index];
                (row.interval, row.cpu_percent)
            }
            Self::Metric(series) => {
                let row = &series.observations[index];
                (row.interval, row.value)
            }
        })
    }

    fn index_of(&self, interval: usize) -> Option<usize> {
        match self {
            Self::Process(series) => series
                .observations
                .binary_search_by_key(&interval, |row| row.interval),
            Self::Metric(series) => series
                .observations
                .binary_search_by_key(&interval, |row| row.interval),
        }
        .ok()
    }

    /// The actual measurement and its one-based stdout line. Gaps have no value.
    pub fn value_at(&self, interval: usize) -> Option<(f64, usize)> {
        let index = self.index_of(interval)?;
        Some(match self {
            Self::Process(series) => {
                let row = &series.observations[index];
                (row.cpu_percent, row.stdout_line)
            }
            Self::Metric(series) => {
                let row = &series.observations[index];
                (row.value, row.stdout_line)
            }
        })
    }

    pub fn value_label(&self, value: f64) -> String {
        match self {
            Self::Process(_) => format!("{value:.1}%"),
            Self::Metric(series) => series.value_label(value),
        }
    }

    pub fn readings(&self, local: bool) -> impl Iterator<Item = Reading<'a>> + '_ {
        self.readings_for(local, None)
    }

    /// A selected ordinal can be absent on one side of a comparison.
    /// Search by interval before allocating labels or formatting clocks.
    pub fn readings_for(
        &self,
        local: bool,
        selected: Option<usize>,
    ) -> impl Iterator<Item = Reading<'a>> + '_ {
        let range = if let Some(interval) = selected {
            self.index_of(interval).map_or(0..0, |i| i..i + 1)
        } else {
            0..self.count()
        };
        range.map(move |index| match self {
            Self::Process(series) => {
                let row = &series.observations[index];
                Reading {
                    interval: row.interval,
                    stdout_line: row.stdout_line,
                    text: row.text,
                    label: row.label(local),
                }
            }
            Self::Metric(series) => {
                let row = &series.observations[index];
                let peak = if row.peak { " · Peak" } else { "" };
                Reading {
                    interval: row.interval,
                    stdout_line: row.stdout_line,
                    text: row.text,
                    label: format!(
                        "Interval {} · {}{peak} · {} output line {}",
                        row.interval,
                        series.value_label(row.value),
                        series.metric.probe(),
                        row.stdout_line
                    ),
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(points: &[(usize, f64)]) -> Intervals<'static> {
        Intervals::Metric(MetricIntervals {
            metric: Metric::CpuBusy,
            subject: None,
            unit: "%",
            reported: 300,
            complete: true,
            mean: None,
            observations: points
                .iter()
                .map(|&(interval, value)| MetricInterval {
                    interval,
                    value,
                    stdout_line: interval + 2,
                    text: "",
                    peak: false,
                })
                .collect(),
        })
    }

    #[test]
    fn paired_changes_skip_gaps_and_choose_the_first_equal_shift() {
        let mut pair = IntervalPair {
            metric: Metric::CpuBusy,
            unavailable: None,
            sides: [
                series(&[(1, 100.0), (3, 0.0), (4, 30.0), (7, 30.0), (299, 15.0)]),
                series(&[
                    (2, 99.0),
                    (3, 10.0),
                    (4, 20.0),
                    (6, 100.0),
                    (7, 20.0),
                    (299, 42.0),
                ]),
            ],
        };
        let changes = pair.largest_changes();
        let (rise, up) = changes.increase.unwrap();
        let (fall, down) = changes.decrease.unwrap();
        assert_eq!((rise, fall), (299, 4));
        assert_eq!(up.to_string(), "+27.0 pp");
        assert_eq!(down.to_string(), "-10.0 pp");

        pair.sides.swap(0, 1);
        let reversed = pair.largest_changes();
        assert_eq!(reversed.increase.unwrap().0, 4);
        assert_eq!(reversed.decrease.unwrap().0, 299);
        pair.unavailable = Some("Different resources");
        let hidden = pair.largest_changes();
        assert!(hidden.increase.is_none() && hidden.decrease.is_none());
    }

    #[test]
    fn only_visible_changes_offer_a_jump() {
        let pair = IntervalPair {
            metric: Metric::CpuBusy,
            unavailable: None,
            sides: [
                series(&[(1, 25.0), (2, 0.0), (3, 10.0)]),
                series(&[(1, 25.0), (2, 0.04), (3, 0.0)]),
            ],
        };
        let changes = pair.largest_changes();
        assert!(changes.increase.is_none());
        assert_eq!(changes.decrease.unwrap().0, 3);
    }
}
