use super::{
    Collection, Sample, SampleStatus,
    intervals::{Observation, Subject},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, rc::Rc};

mod columns;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Resource {
    #[default]
    Cpu,
    Memory,
    Disk,
    Network,
    Kernel,
}

impl Resource {
    pub const ALL: [Self; 5] = [
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Network,
        Self::Kernel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Disk => "Disk",
            Self::Network => "Network",
            Self::Kernel => "Kernel",
        }
    }
}

#[derive(Serialize)]
pub struct Finding {
    pub resource: Resource,
    pub label: String,
    pub value: String,
    pub sample_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout_line: Option<usize>,
    #[serde(skip)]
    measurement: Option<Measurement>,
    // A procfs observation is separate from the missing utility's metrics.
    #[serde(skip)]
    subject: Option<Subject>,
    /// Matched before/after stdout lines, derived again when opening a report.
    #[serde(skip)]
    pairs: Vec<[usize; 2]>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    #[serde(rename = "load_1m")]
    Load1m,
    #[serde(rename = "load_5m")]
    Load5m,
    #[serde(rename = "load_15m")]
    Load15m,
    CpuBusy,
    RunnableTasks,
    BlockedTasks,
    SystemIoWait,
    SystemSteal,
    SwapIn,
    SwapOut,
    AvailableMemory,
    DeviceBusy,
    DiskQueue,
    IoLatency,
    DiskRead,
    DiskWrite,
    DiskThroughput,
    DiskReadIops,
    DiskWriteIops,
    DiskIops,
    InterfaceReceive,
    InterfaceTransmit,
    InterfaceTraffic,
    TcpRetransmits,
    TcpInputErrors,
    LogicalCpuBusy,
    LogicalCpuIoWait,
    LogicalCpuSteal,
    ProcessCpu,
}

impl Metric {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Load1m => "Load average (1 min)",
            Self::Load5m => "Load average (5 min)",
            Self::Load15m => "Load average (15 min)",
            Self::CpuBusy => "Peak CPU busy",
            Self::RunnableTasks => "Peak runnable tasks",
            Self::BlockedTasks => "Peak blocked tasks",
            Self::SystemIoWait => "Peak system I/O wait",
            Self::SystemSteal => "Peak system steal time",
            Self::SwapIn => "Peak swap in",
            Self::SwapOut => "Peak swap out",
            Self::AvailableMemory => "Available memory",
            Self::DeviceBusy => "Peak device busy time",
            Self::DiskQueue => "Peak average disk queue",
            Self::IoLatency => "Peak average I/O latency",
            Self::DiskRead => "Peak disk read rate",
            Self::DiskWrite => "Peak disk write rate",
            Self::DiskThroughput => "Peak disk throughput",
            Self::DiskReadIops => "Peak read IOPS",
            Self::DiskWriteIops => "Peak write IOPS",
            Self::DiskIops => "Peak disk IOPS",
            Self::InterfaceReceive => "Peak receive rate",
            Self::InterfaceTransmit => "Peak transmit rate",
            Self::InterfaceTraffic => "Peak interface traffic",
            Self::TcpRetransmits => "Peak TCP retransmits",
            Self::TcpInputErrors => "Peak TCP input errors",
            Self::LogicalCpuBusy => "Peak busy time",
            Self::LogicalCpuIoWait => "Peak I/O wait",
            Self::LogicalCpuSteal => "Peak steal time",
            Self::ProcessCpu => "Peak process CPU",
        }
    }

    pub(crate) fn probe(self) -> &'static str {
        match self {
            Self::Load1m | Self::Load5m | Self::Load15m => "uptime",
            Self::CpuBusy
            | Self::RunnableTasks
            | Self::BlockedTasks
            | Self::SystemIoWait
            | Self::SystemSteal
            | Self::SwapIn
            | Self::SwapOut => "vmstat",
            Self::AvailableMemory => "free",
            Self::DeviceBusy
            | Self::DiskQueue
            | Self::IoLatency
            | Self::DiskRead
            | Self::DiskWrite
            | Self::DiskThroughput
            | Self::DiskReadIops
            | Self::DiskWriteIops
            | Self::DiskIops => "iostat",
            Self::InterfaceReceive | Self::InterfaceTransmit | Self::InterfaceTraffic => "sar-dev",
            Self::TcpRetransmits | Self::TcpInputErrors => "sar-tcp",
            Self::LogicalCpuBusy | Self::LogicalCpuIoWait | Self::LogicalCpuSteal => "mpstat",
            Self::ProcessCpu => "pidstat",
        }
    }

    pub(crate) fn named_value(self, value: f64) -> String {
        match self.unit() {
            Unit::Percent => format!("{value:.1}%"),
            Unit::Milliseconds => format!("{value:.2} ms"),
            Unit::KibibytesPerSecond => format!("{value:.2} KiB/s"),
            Unit::OperationsPerSecond => format!("{value:.2} IOPS"),
            _ => format!("{value:.2}"),
        }
    }

    pub(crate) fn unit(self) -> Unit {
        match self {
            Self::Load1m | Self::Load5m | Self::Load15m => Unit::LoadAverage,
            Self::CpuBusy
            | Self::SystemIoWait
            | Self::SystemSteal
            | Self::DeviceBusy
            | Self::LogicalCpuBusy
            | Self::LogicalCpuIoWait
            | Self::LogicalCpuSteal
            | Self::ProcessCpu => Unit::Percent,
            Self::RunnableTasks | Self::BlockedTasks => Unit::Tasks,
            Self::SwapIn
            | Self::SwapOut
            | Self::DiskRead
            | Self::DiskWrite
            | Self::DiskThroughput
            | Self::InterfaceReceive
            | Self::InterfaceTransmit
            | Self::InterfaceTraffic => Unit::KibibytesPerSecond,
            Self::AvailableMemory => Unit::Mebibytes,
            Self::DiskQueue => Unit::Queue,
            Self::DiskReadIops | Self::DiskWriteIops | Self::DiskIops => Unit::OperationsPerSecond,
            Self::IoLatency => Unit::Milliseconds,
            Self::TcpRetransmits | Self::TcpInputErrors => Unit::EventsPerSecond,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Unit {
    LoadAverage,
    #[serde(rename = "percentage_points")]
    Percent,
    Tasks,
    Mebibytes,
    KibibytesPerSecond,
    OperationsPerSecond,
    Queue,
    Milliseconds,
    EventsPerSecond,
}

impl Unit {
    fn delta_format(self) -> (&'static str, usize) {
        match self {
            Self::LoadAverage => ("", 2),
            Self::Percent => (" pp", 1),
            Self::Tasks => (" tasks", 0),
            Self::Mebibytes => (" MiB", 0),
            Self::KibibytesPerSecond => (" KiB/s", 2),
            Self::OperationsPerSecond => (" IOPS", 2),
            Self::Queue => ("", 2),
            Self::Milliseconds => (" ms", 2),
            Self::EventsPerSecond => ("/s", 2),
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Delta {
    amount: f64,
    unit: Unit,
}

impl Delta {
    pub(crate) fn from_measurements(before: f64, after: f64, metric: Metric) -> Option<Self> {
        let amount = after - before;
        let unit = metric.unit();
        let (_, precision) = unit.delta_format();
        let threshold = 0.5 * 10_f64.powi(-(precision as i32));
        (amount.is_finite() && amount.abs() >= threshold).then_some(Self { amount, unit })
    }
}

impl fmt::Display for Delta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (suffix, precision) = self.unit.delta_format();
        let suffix = if matches!(self.unit, Unit::Tasks) && self.amount.abs() == 1.0 {
            " task"
        } else {
            suffix
        };
        write!(f, "{:+.precision$}{suffix}", self.amount)
    }
}

pub(crate) struct Measurement {
    pub amount: f64,
    metric: Metric,
    pub subject: Option<String>,
}

impl Measurement {
    fn new(amount: f64, metric: Metric) -> Self {
        Self {
            amount,
            metric,
            subject: None,
        }
    }

    fn on(mut self, subject: &str) -> Self {
        self.subject = Some(subject.to_owned());
        self
    }
}

impl Finding {
    /// The measured interface, independent of the human-readable summary.
    pub fn peak_traffic_interface(&self) -> Option<&str> {
        if let Some(Subject::Interface(pair)) = &self.subject {
            // Don't suggest an arbitrary device when all counters were idle.
            return pair.has_traffic().then_some(&pair.name);
        }
        self.measurement(Metric::InterfaceTraffic)?
            .subject
            .as_deref()
    }

    pub fn evidence_pairs(&self) -> &[[usize; 2]] {
        &self.pairs
    }

    pub fn metric(&self) -> Option<Metric> {
        self.measurement.as_ref().map(|m| m.metric)
    }

    /// Keep the sample view's single focus line stable across navigation.
    pub fn evidence_anchor(&self) -> Option<usize> {
        self.stdout_line
            .or_else(|| self.pairs.last().map(|pair| pair[1]))
    }

    /// Include both readings when selecting evidence for a limited excerpt.
    pub fn evidence_lines(&self) -> impl Iterator<Item = usize> {
        self.pairs
            .iter()
            .flatten()
            .copied()
            .chain(self.stdout_line.filter(|_| self.pairs.is_empty()))
    }

    pub(crate) fn anonymous_value(&self) -> String {
        match &self.subject {
            Some(Subject::Interface(pair)) => return pair.counts(),
            Some(Subject::Withheld { measurement }) => return measurement.clone(),
            None => {}
        }
        let Some(m) = self.measurement.as_ref().filter(|m| m.subject.is_some()) else {
            return self.value.clone();
        };
        match m.metric {
            metric if DISK_METRICS.contains(&metric) || CPU_METRICS.contains(&metric) => {
                metric.named_value(m.amount)
            }
            Metric::InterfaceTraffic => format!("{:.1} KiB/s RX + TX", m.amount),
            _ => "Subject withheld".to_owned(),
        }
    }

    pub(crate) fn measurement(&self, metric: Metric) -> Option<&Measurement> {
        self.measurement
            .as_ref()
            .filter(|value| value.metric == metric)
    }

    /// Compare quantities extracted by the same probe and recipe.
    pub fn change_from(&self, before: &Self, same_target: bool) -> Option<String> {
        self.delta_from(before, same_target)
            .map(|delta| delta.to_string())
    }

    pub(crate) fn delta_from(&self, before: &Self, same_target: bool) -> Option<Delta> {
        if self.label != before.label || self.sample_id != before.sample_id {
            return None;
        }
        let after = self.measurement.as_ref()?;
        let before = before.measurement.as_ref()?;
        if after.metric != before.metric
            || after.subject != before.subject
            || (after.subject.is_some() && !same_target)
        {
            return None;
        }
        Delta::from_measurements(before.amount, after.amount, after.metric)
    }
}

pub(super) fn summarize(collection: &Collection) -> Vec<Finding> {
    let mut summary = Vec::new();
    for sample in &collection.samples {
        if !matches!(sample.status, SampleStatus::Ok | SampleStatus::OutputLimit) {
            let resource = match sample.id.as_str() {
                "dmesg" => Resource::Kernel,
                "free" => Resource::Memory,
                "iostat" => Resource::Disk,
                "sar-dev" | "sar-tcp" => Resource::Network,
                _ => Resource::Cpu,
            };
            let status = match sample.status {
                SampleStatus::Missing => "Utility missing",
                SampleStatus::PermissionDenied => "Permission denied",
                SampleStatus::TimedOut => "Timed out",
                SampleStatus::Incomplete => "Incomplete sample",
                _ => "Sample failed",
            };
            add(
                &mut summary,
                resource,
                sample,
                None,
                format!("{} coverage", sample.id),
                status,
            );
            if sample.id == "vmstat" {
                add(
                    &mut summary,
                    Resource::Memory,
                    sample,
                    None,
                    "Swap sampling",
                    status,
                );
            }
            if let Some(source) = sample.fallback_source() {
                let unavailable = || Observation::plain(None, "No comparable counter pair");
                let observation = match source {
                    "/proc/meminfo" | "/proc/loadavg" => sample
                        .complete_fallback()
                        .and_then(|text| super::snapshots::observation(source, text))
                        .map(|(line, value)| Observation::plain(Some(line), value))
                        .unwrap_or_else(|| Observation::plain(None, "No usable snapshot")),
                    "/proc/PID/stat" => process_observation(sample).unwrap_or_else(unavailable),
                    _ => sample
                        .complete_fallback()
                        .and_then(|text| super::intervals::observation(source, text))
                        .unwrap_or_else(unavailable),
                };
                add(
                    &mut summary,
                    if sample.id == "vmstat" {
                        Resource::Memory
                    } else {
                        resource
                    },
                    sample,
                    observation.line,
                    format!("{source} fallback"),
                    observation.value,
                );
                let finding = summary.last_mut().expect("just added finding");
                finding.subject = observation.subject;
                finding.pairs = observation.pairs;
            }
            continue;
        }
        match sample.id.as_str() {
            "uptime" => uptime(sample, &mut summary),
            "vmstat" => vmstat(sample, &mut summary),
            "mpstat" => logical_cpus(sample, &mut summary),
            "free" => memory(sample, &mut summary),
            "iostat" => disk(sample, &mut summary),
            "sar-dev" => interfaces(sample, &mut summary),
            "sar-tcp" => tcp(sample, &mut summary),
            "dmesg" => kernel(sample, &mut summary),
            _ => (),
        }
    }
    summary
}

fn process_observation(sample: &Sample) -> Option<Observation> {
    let interval = sample.process_interval()?;
    let window = format!(
        "{} matched over {:.2} s",
        interval.matched, interval.elapsed_seconds
    );
    Some(match interval.processes.first() {
        Some(process) => {
            let measurement = format!("{:.1}% CPU · {window}", process.cpu);
            Observation::named(
                Some(process.line),
                format!(
                    "Busiest process · {} (PID {}) · {measurement}",
                    process.command, process.pid,
                ),
                format!("Busiest process · {measurement}"),
            )
        }
        None => Observation::plain(Some(1), format!("No CPU ticks recorded · {window}")),
    })
}

fn add(
    summary: &mut Vec<Finding>,
    resource: Resource,
    sample: &Sample,
    stdout_line: Option<usize>,
    label: impl Into<String>,
    value: impl Into<String>,
) {
    summary.push(Finding {
        resource,
        label: label.into(),
        value: value.into(),
        sample_id: sample.id.clone(),
        stdout_line,
        measurement: None,
        subject: None,
        pairs: Vec::new(),
    });
}

fn add_measurement(
    summary: &mut Vec<Finding>,
    resource: Resource,
    sample: &Sample,
    line: usize,
    display: String,
    measurement: Measurement,
) {
    add(
        summary,
        resource,
        sample,
        Some(line),
        measurement.metric.label(),
        display,
    );
    summary.last_mut().expect("just added finding").measurement = Some(measurement);
}

fn lines(sample: &Sample) -> impl Iterator<Item = (usize, &str)> {
    // A row cut inside its last column still has the right number of cells.
    sample
        .complete_stdout()
        .split_inclusive('\n')
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim_end_matches(['\n', '\r'])))
}

fn numeric(value: &str) -> Option<f64> {
    let value: f64 = value.parse().ok()?;
    (value.is_finite() && value >= 0.0).then_some(value)
}

// The collector runs uptime in the C locale. Recognize its one observation
// without guessing at the variable day, hour and logged-in-user text.
struct Uptime<'a> {
    line: usize,
    clock: &'a str,
    up: &'a str,
    averages: [(&'a str, f64); 3],
}

fn uptime_reading(sample: &Sample) -> Option<Uptime<'_>> {
    let mut output = lines(sample).filter(|(_, row)| !row.trim_ascii().is_empty());
    let (line, row) = output.next()?;
    if row.len() > 2048 || output.next().is_some() || sample.fallback_source().is_some() {
        return None;
    }
    let (clock, body) = row.trim_ascii().split_once(' ')?;
    chrono::NaiveTime::parse_from_str(clock, "%H:%M:%S").ok()?;
    let body = body.trim_ascii_start().strip_prefix("up ")?;
    let (prefix, values) = body
        .split_once("load average:")
        .or_else(|| body.split_once("load averages:"))?;
    let up = prefix.trim_ascii_end().strip_suffix(',')?.trim_ascii();
    let mut values = values.split(',').map(str::trim_ascii);
    let mut next = || {
        let text = values.next()?;
        Some((text, super::snapshots::load_average(text)?))
    };
    let averages = [next()?, next()?, next()?];
    (!up.is_empty() && values.next().is_none()).then_some(Uptime {
        line,
        clock,
        up,
        averages,
    })
}

fn uptime(sample: &Sample, summary: &mut Vec<Finding>) {
    let Some(reading) = uptime_reading(sample) else {
        return;
    };
    for (metric, (text, value)) in [Metric::Load1m, Metric::Load5m, Metric::Load15m]
        .into_iter()
        .zip(reading.averages)
    {
        add_measurement(
            summary,
            Resource::Cpu,
            sample,
            reading.line,
            text.to_owned(),
            Measurement::new(value, metric),
        );
    }
}

enum Table {
    Vmstat,
    Device,
    Interface,
    Tcp,
    LogicalCpu,
}

// Use the actual ETCP header for each interval. sysstat may label TCP
// retransmissions retrseg/s, while older saved reports use retrans/s.
const TCP_FIELDS: [(&[&str], Metric); 2] = [
    (&["retrseg/s", "retrans/s"], Metric::TcpRetransmits),
    (&["isegerr/s"], Metric::TcpInputErrors),
];

impl Table {
    fn is_header(&self, cells: &[&str]) -> bool {
        let Some(&first) = cells.first() else {
            return false;
        };
        match self {
            Self::Vmstat => first == "r" && cells.contains(&"id"),
            Self::Device => matches!(first, "Device" | "Device:"),
            Self::Interface => first == "IFACE",
            Self::Tcp => TCP_FIELDS
                .iter()
                .any(|(names, _)| names.iter().any(|name| cells.contains(name))),
            Self::LogicalCpu => first == "CPU",
        }
    }
}

struct Row<'a> {
    line: usize,
    interval: usize,
    columns: Rc<[&'a str]>,
    cells: Vec<&'a str>,
}

impl Row<'_> {
    fn value(&self, column: &str) -> Option<f64> {
        self.columns
            .iter()
            .position(|name| *name == column)
            .and_then(|index| numeric(self.cells[index]))
    }
}

pub(super) fn clock_prefix<'a, 'text>(words: &'a [&'text str]) -> Option<&'a [&'text str]> {
    let (clock, rest) = words.split_first()?;
    if clock.len() != 8
        || !clock.as_bytes().iter().enumerate().all(|(index, c)| {
            if matches!(index, 2 | 5) {
                *c == b':'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return None;
    }
    Some(match rest {
        ["AM" | "PM", rest @ ..] => rest,
        _ => rest,
    })
}

fn rows(sample: &Sample, table: Table) -> Vec<Row<'_>> {
    indexed_rows(sample, table).1
}

fn indexed_rows(sample: &Sample, table: Table) -> (usize, Vec<Row<'_>>) {
    // Comparison and budget views can query a named table directly even
    // when the original utility is missing. Counter pairs use other units.
    if sample.fallback_source().is_some() {
        return (0, Vec::new());
    }
    let mut header = None::<Rc<[&str]>>;
    let mut result = Vec::new();
    let mut reported = 0;
    let mut boot = true;
    let mut clock = None;
    for (line, text) in lines(sample) {
        let words: Vec<_> = text.split_ascii_whitespace().collect();
        let cells = if matches!(table, Table::Interface | Table::Tcp | Table::LogicalCpu) {
            let Some(cells) = clock_prefix(&words) else {
                continue;
            };
            cells
        } else {
            &words
        };
        let Some((first, rest)) = cells.split_first() else {
            continue;
        };
        if table.is_header(cells) {
            // iostat -z may emit only a header for an idle interval.
            if matches!(table, Table::Device) {
                reported += 1;
            }
            header = Some(Rc::from(cells));
            continue;
        }
        // A repeated vmstat banner has no sample. A replacement header
        // without the expected fields must not reuse the preceding layout.
        if matches!(table, Table::Vmstat) {
            if *first == "procs" {
                continue;
            }
            if *first == "r" {
                header = None;
                continue;
            }
            if header.is_some() && cells.iter().any(|cell| numeric(cell).is_some()) {
                // Reserve the position before validating the fields. The
                // first sample is since boot, even if a column is damaged.
                if boot {
                    boot = false;
                    continue;
                }
                reported += 1;
            }
        }
        // sar interleaves TCP and ETCP tables with independent headers.
        if matches!(table, Table::Tcp) && numeric(first).is_none() {
            header = None;
        }
        let Some(columns) = header.as_ref() else {
            continue;
        };
        if matches!(table, Table::LogicalCpu | Table::Interface | Table::Tcp) {
            // Count consecutive observation clocks, including AM/PM. Header
            // times and Average rows are not samples. "all" still establishes
            // a slot if a CPU disappears or the capture ends mid-table.
            let stamp = (words[0], (words.len() - cells.len() == 2).then(|| words[1]));
            if clock != Some(stamp) {
                reported += 1;
                clock = Some(stamp);
            }
        }
        let numeric_cells = match table {
            Table::Device | Table::Interface if numeric(first).is_none() => rest,
            Table::LogicalCpu
                if first.bytes().all(|byte| byte.is_ascii_digit())
                    && first.parse::<u32>().is_ok() =>
            {
                rest
            }
            Table::Vmstat | Table::Tcp => cells,
            _ => continue,
        };
        if columns.len() == cells.len() && numeric_cells.iter().all(|cell| numeric(cell).is_some())
        {
            result.push(Row {
                line,
                interval: reported,
                columns: columns.clone(),
                cells: cells.to_vec(),
            });
        }
    }
    if matches!(table, Table::LogicalCpu) {
        for row in &mut result {
            let id = row.cells[0].trim_start_matches('0');
            row.cells[0] = if id.is_empty() { "0" } else { id };
        }
    }
    (reported, result)
}

fn peak<'a, 'text>(
    rows: &'a [Row<'text>],
    mut metric: impl FnMut(&Row<'text>) -> Option<f64>,
) -> Option<(&'a Row<'text>, f64)> {
    rows.iter()
        .filter_map(|row| Some((row, metric(row)?)))
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
}

// Keep peaks and per-interval observations on the same set of columns.
const VMSTAT_METRICS: [(Metric, Resource, &str); 7] = [
    (Metric::CpuBusy, Resource::Cpu, "% user + system"),
    (Metric::RunnableTasks, Resource::Cpu, ""),
    (Metric::BlockedTasks, Resource::Cpu, ""),
    (Metric::SystemIoWait, Resource::Cpu, "%"),
    (Metric::SystemSteal, Resource::Cpu, "%"),
    (Metric::SwapIn, Resource::Memory, " KiB/s"),
    (Metric::SwapOut, Resource::Memory, " KiB/s"),
];

fn vmstat_value(row: &Row<'_>, metric: Metric) -> Option<f64> {
    match metric {
        Metric::CpuBusy => {
            // vmstat rounds each column, so a saturated sample can add up to 101.
            let value = row.value("us")? + row.value("sy")?;
            (value <= 101.0).then_some(value.min(100.0))
        }
        Metric::RunnableTasks => row.value("r").filter(|n| n.fract() == 0.0),
        Metric::BlockedTasks => row.value("b").filter(|n| n.fract() == 0.0),
        Metric::SystemIoWait => row.value("wa").filter(|n| *n <= 100.0),
        Metric::SystemSteal => row.value("st").filter(|n| *n <= 100.0),
        Metric::SwapIn => row.value("si"),
        Metric::SwapOut => row.value("so"),
        _ => None,
    }
}

pub(crate) struct IntervalReading {
    pub interval: usize,
    pub line: usize,
    pub value: f64,
}

/// One index per captured stdout, shared across all exported resources.
/// Key by the exact same subject and metric used for peaks. Store line
/// numbers so no captured text is duplicated in the index.
#[derive(Default)]
pub(crate) struct IntervalIndex {
    pub reported: usize,
    groups: BTreeMap<String, BTreeMap<Metric, Vec<IntervalReading>>>,
}

impl IntervalIndex {
    pub fn named_readings(
        &self,
        metric: Metric,
    ) -> impl Iterator<Item = (&str, &[IntervalReading])> {
        self.groups.iter().filter_map(move |(name, group)| {
            if name.is_empty() {
                return None;
            }
            Some((name.as_str(), group.get(&metric)?.as_slice()))
        })
    }

    pub fn readings(&self, subject: &str, metric: Metric) -> &[IntervalReading] {
        self.groups
            .get(subject)
            .and_then(|group| group.get(&metric))
            .map_or(&[], Vec::as_slice)
    }

    pub fn new(sample: &Sample) -> Self {
        match sample.id.as_str() {
            "vmstat" => Self::build(
                sample,
                Table::Vmstat,
                &VMSTAT_METRICS.map(|(metric, _, _)| metric),
                vmstat_value,
            ),
            "mpstat" => Self::build(sample, Table::LogicalCpu, &CPU_METRICS, cpu_value),
            "iostat" => Self::build(sample, Table::Device, &DISK_METRICS, disk_value),
            "sar-dev" => Self::build(
                sample,
                Table::Interface,
                &INTERFACE_METRICS,
                interface_value,
            ),
            "sar-tcp" => Self::build(
                sample,
                Table::Tcp,
                &[Metric::TcpRetransmits, Metric::TcpInputErrors],
                tcp_value,
            ),
            _ => Self::default(),
        }
    }

    fn build(
        sample: &Sample,
        table: Table,
        metrics: &[Metric],
        value: impl Fn(&Row<'_>, Metric) -> Option<f64>,
    ) -> Self {
        let named = matches!(table, Table::LogicalCpu | Table::Device | Table::Interface);
        let (reported, rows) = indexed_rows(sample, table);
        let mut index = Self {
            reported,
            ..Self::default()
        };
        for row in rows {
            let subject = if named { row.cells[0] } else { "" };
            let group = index.groups.entry(subject.to_owned()).or_default();
            for &metric in metrics {
                let Some(value) = value(&row, metric) else {
                    continue;
                };
                let list = group.entry(metric).or_default();
                let reading = IntervalReading {
                    interval: row.interval,
                    line: row.line,
                    value,
                };
                // A duplicate subject within one clock contributes one
                // observation, with the same last-on-tie rule as peak().
                if let Some(last) = list.last_mut().filter(|p| p.interval == row.interval) {
                    if value >= last.value {
                        *last = reading;
                    }
                } else {
                    list.push(reading);
                }
            }
        }
        index
    }
}

fn vmstat(sample: &Sample, summary: &mut Vec<Finding>) {
    let live = rows(sample, Table::Vmstat);
    for (metric, resource, suffix) in VMSTAT_METRICS {
        if let Some((row, value)) = peak(&live, |row| vmstat_value(row, metric)) {
            add_measurement(
                summary,
                resource,
                sample,
                row.line,
                format!("{value:.0}{suffix}"),
                Measurement::new(value, metric),
            );
        }
    }
    if live.is_empty() {
        add(
            summary,
            Resource::Cpu,
            sample,
            None,
            "vmstat coverage",
            "No recognized interval rows",
        );
    }
}

fn memory(sample: &Sample, summary: &mut Vec<Finding>) {
    let mut lines = lines(sample).filter(|(_, line)| !line.trim().is_empty());
    let evidence = (|| {
        let (_, header) = lines.next()?;
        let header: Vec<_> = header.split_ascii_whitespace().collect();
        let total = header.iter().position(|name| *name == "total")?;
        let available = header.iter().position(|name| *name == "available")?;
        let (line, data) = lines.find(|(_, line)| line.trim_start().starts_with("Mem:"))?;
        let data: Vec<_> = data.split_ascii_whitespace().skip(1).collect();
        let total: u64 = data.get(total)?.parse().ok()?;
        let available: u64 = data.get(available)?.parse().ok()?;
        (total != 0 && available <= total).then_some((line, total, available))
    })();
    if let Some((line, total, available)) = evidence {
        add_measurement(
            summary,
            Resource::Memory,
            sample,
            line,
            format!("{available} of {total} MiB"),
            Measurement::new(available as f64, Metric::AvailableMemory),
        );
    } else {
        add(
            summary,
            Resource::Memory,
            sample,
            None,
            "free coverage",
            "Available memory column unavailable",
        );
    }
}

pub(crate) struct DiskRows<'a>(Vec<Row<'a>>);

const DISK_METRICS: [Metric; 9] = [
    Metric::DeviceBusy,
    Metric::DiskQueue,
    Metric::IoLatency,
    Metric::DiskRead,
    Metric::DiskWrite,
    Metric::DiskThroughput,
    Metric::DiskReadIops,
    Metric::DiskWriteIops,
    Metric::DiskIops,
];
const INTERFACE_METRICS: [Metric; 3] = [
    Metric::InterfaceReceive,
    Metric::InterfaceTransmit,
    Metric::InterfaceTraffic,
];

#[derive(Clone, Copy)]
pub(crate) struct PeakReading {
    pub value: f64,
    pub line: usize,
}

pub(crate) type NamedPeaks<'a> = BTreeMap<(&'a str, Metric), PeakReading>;

#[derive(Clone, Copy)]
pub(crate) struct DiskPeak<'a> {
    pub line: usize,
    pub value: f64,
    pub device: &'a str,
}

impl<'a> DiskRows<'a> {
    pub fn new(sample: &'a Sample) -> Self {
        Self(rows(sample, Table::Device))
    }

    pub fn has_device(&self, device: &str) -> bool {
        self.0.iter().any(|row| row.cells[0] == device)
    }

    pub fn peak(&self, metric: Metric, device: Option<&str>) -> Option<DiskPeak<'a>> {
        let (row, value) = peak(&self.0, |row| {
            if device.is_some_and(|device| device != row.cells[0]) {
                return None;
            }
            disk_value(row, metric)
        })?;
        Some(DiskPeak {
            line: row.line,
            value,
            device: row.cells[0],
        })
    }

    pub fn peaks_by_device(&self) -> NamedPeaks<'a> {
        named_peaks(&self.0, &DISK_METRICS, disk_value)
    }
}

fn named_peaks<'a>(
    rows: &[Row<'a>],
    metrics: &[Metric],
    value: impl Fn(&Row<'a>, Metric) -> Option<f64>,
) -> NamedPeaks<'a> {
    let mut peaks = NamedPeaks::new();
    for row in rows {
        for &metric in metrics {
            let Some(value) = value(row, metric) else {
                continue;
            };
            let key = (row.cells[0], metric);
            if peaks.get(&key).is_none_or(|peak| value >= peak.value) {
                peaks.insert(
                    key,
                    PeakReading {
                        value,
                        line: row.line,
                    },
                );
            }
        }
    }
    peaks
}

fn disk_value(row: &Row<'_>, metric: Metric) -> Option<f64> {
    // Each header describes its own interval. Do not guess between competing
    // units or carry a missing direction over from a different device row.
    let rate = |units: &[(&str, f64)]| {
        let mut columns = row.columns.iter().enumerate().filter_map(|(index, name)| {
            let (_, scale) = units.iter().find(|(column, _)| column == name)?;
            Some((index, *scale))
        });
        let (index, scale) = columns.next()?;
        let value = numeric(row.cells[index])? * scale;
        (columns.next().is_none() && value.is_finite()).then_some(value)
    };
    let read = || rate(&[("rkB/s", 1.), ("rMB/s", 1024.)]);
    let write = || rate(&[("wkB/s", 1.), ("wMB/s", 1024.)]);
    let reads = || rate(&[("r/s", 1.)]);
    let writes = || rate(&[("w/s", 1.)]);
    let value = match metric {
        Metric::DiskRead => read(),
        Metric::DiskWrite => write(),
        Metric::DiskThroughput => Some(read()? + write()?),
        Metric::DiskReadIops => reads(),
        Metric::DiskWriteIops => writes(),
        Metric::DiskIops => Some(reads()? + writes()?),
        Metric::DeviceBusy => row.value("%util"),
        Metric::DiskQueue => row.value("aqu-sz").or_else(|| row.value("avgqu-sz")),
        Metric::IoLatency => ["await", "r_await", "w_await"]
            .into_iter()
            .filter_map(|name| row.value(name))
            .reduce(f64::max),
        _ => None,
    }?;
    value.is_finite().then_some(value)
}

fn disk(sample: &Sample, summary: &mut Vec<Finding>) {
    let start = summary.len();
    let rows = DiskRows::new(sample);
    for metric in DISK_METRICS {
        if let Some(DiskPeak {
            line,
            value,
            device,
        }) = rows.peak(metric, None)
        {
            add_measurement(
                summary,
                Resource::Disk,
                sample,
                line,
                format!("{} on {device}", metric.named_value(value)),
                Measurement::new(value, metric).on(device),
            );
        }
    }
    if summary.len() == start {
        let (line, reason) =
            if sample.stdout.at_byte_limit || sample.status == SampleStatus::OutputLimit {
                (None, "Capture limit reached without usable device readings")
            } else if let Some(line) = empty_device_table(sample) {
                (
                    Some(line),
                    "Only device headers were captured. The -z option can omit inactive devices.",
                )
            } else {
                (None, "No recognized device readings")
            };
        add(
            summary,
            Resource::Disk,
            sample,
            line,
            "iostat coverage",
            reason,
        );
    }
}

// With -z, iostat can print a series of empty device tables interleaved
// with avg-cpu blocks. Do not mistake a malformed device row for inactivity.
fn empty_device_table(sample: &Sample) -> Option<usize> {
    let mut first = None;
    let mut cpu_columns: Option<usize> = None;
    for (line, text) in lines(sample) {
        let mut fields = text.split_ascii_whitespace();
        let Some(name) = fields.next() else { continue };
        if let Some(count) = cpu_columns.take() {
            let mut values = std::iter::once(name).chain(fields);
            if values.clone().count() != count || !values.all(|s| numeric(s).is_some()) {
                return None;
            }
        } else if matches!(name, "Device" | "Device:") {
            if !fields.any(|s| {
                matches!(
                    s,
                    "%util" | "aqu-sz" | "avgqu-sz" | "await" | "r_await" | "w_await"
                )
            }) {
                return None;
            }
            first.get_or_insert(line);
        } else if name == "avg-cpu:" && fields.clone().any(|s| s == "%idle") {
            cpu_columns = Some(fields.count());
        } else if first.is_some() || name != "Linux" {
            return None;
        }
    }
    if cpu_columns.is_some() { None } else { first }
}

fn interfaces(sample: &Sample, summary: &mut Vec<Finding>) {
    let rows = rows(sample, Table::Interface);
    if let Some((row, value)) = peak(&rows, |row| interface_value(row, Metric::InterfaceTraffic)) {
        add_measurement(
            summary,
            Resource::Network,
            sample,
            row.line,
            format!("{value:.1} KiB/s RX + TX on {}", row.cells[0]),
            Measurement::new(value, Metric::InterfaceTraffic).on(row.cells[0]),
        );
    } else {
        add(
            summary,
            Resource::Network,
            sample,
            None,
            "sar device coverage",
            "No recognized interface rows",
        );
    }
}

pub(crate) struct InterfaceRows<'a>(Vec<Row<'a>>);

impl<'a> InterfaceRows<'a> {
    pub fn new(sample: &'a Sample) -> Self {
        Self(rows(sample, Table::Interface))
    }

    pub fn has_interface(&self, name: &str) -> bool {
        self.0.iter().any(|row| row.cells[0] == name)
    }

    pub fn peak(&self, metric: Metric, name: &str) -> Option<PeakReading> {
        let (row, value) = peak(&self.0, |row| {
            if row.cells[0] != name {
                return None;
            }
            interface_value(row, metric)
        })?;
        Some(PeakReading {
            line: row.line,
            value,
        })
    }

    pub fn peaks_by_interface(&self) -> NamedPeaks<'a> {
        named_peaks(&self.0, &INTERFACE_METRICS, interface_value)
    }
}

const CPU_METRICS: [Metric; 3] = [
    Metric::LogicalCpuBusy,
    Metric::LogicalCpuIoWait,
    Metric::LogicalCpuSteal,
];

pub(crate) struct CpuRows<'a>(Vec<Row<'a>>);

impl<'a> CpuRows<'a> {
    pub fn new(sample: &'a Sample) -> Self {
        Self(rows(sample, Table::LogicalCpu))
    }

    pub fn has_cpu(&self, id: &str) -> bool {
        self.0.iter().any(|row| row.cells[0] == id)
    }

    pub fn peak(&self, metric: Metric, id: &str) -> Option<PeakReading> {
        let (row, value) = peak(&self.0, |row| {
            if row.cells[0] != id {
                return None;
            }
            cpu_value(row, metric)
        })?;
        Some(PeakReading {
            line: row.line,
            value,
        })
    }

    pub fn peaks_by_cpu(&self) -> NamedPeaks<'a> {
        named_peaks(&self.0, &CPU_METRICS, cpu_value)
    }
}

fn logical_cpus(sample: &Sample, summary: &mut Vec<Finding>) {
    let rows = CpuRows::new(sample);
    // Keep the summary independent of core count. Each peak may come from
    // a different CPU and interval, so keep its own identity and evidence.
    let mut incomplete = false;
    for metric in CPU_METRICS {
        let reading = peak(&rows.0, |row| {
            let value = cpu_value(row, metric);
            incomplete |= value.is_none();
            value
        });
        if let Some((row, value)) = reading {
            let cpu = row.cells[0];
            add_measurement(
                summary,
                Resource::Cpu,
                sample,
                row.line,
                format!("{value:.1}% on CPU {cpu}"),
                Measurement::new(value, metric).on(cpu),
            );
        }
    }
    let mut coverage = Vec::new();
    if sample.stdout.at_byte_limit || sample.status == SampleStatus::OutputLimit {
        coverage.push("Output limit reached");
    }
    if rows.0.is_empty() {
        coverage.push("No recognized logical CPU interval rows");
    } else if incomplete {
        coverage.push("Some logical CPU readings unavailable");
    }
    if !coverage.is_empty() {
        add(
            summary,
            Resource::Cpu,
            sample,
            None,
            "mpstat coverage",
            coverage.join(" · "),
        );
    }
}

fn cpu_value(row: &Row<'_>, metric: Metric) -> Option<f64> {
    let percent = |column| row.value(column).filter(|&value| value <= 100.0);
    match metric {
        Metric::LogicalCpuBusy => {
            let non_busy = percent("%idle")? + percent("%iowait")? + percent("%steal")?;
            // Each term is independently rounded to hundredths by mpstat.
            (non_busy <= 100.015).then_some((100.0 - non_busy).max(0.0))
        }
        Metric::LogicalCpuIoWait => percent("%iowait"),
        Metric::LogicalCpuSteal => percent("%steal"),
        _ => None,
    }
}

fn interface_value(row: &Row<'_>, metric: Metric) -> Option<f64> {
    match metric {
        Metric::InterfaceReceive => row.value("rxkB/s"),
        Metric::InterfaceTransmit => row.value("txkB/s"),
        Metric::InterfaceTraffic => {
            let value = row.value("rxkB/s")? + row.value("txkB/s")?;
            value.is_finite().then_some(value)
        }
        _ => None,
    }
}

fn tcp_value(row: &Row<'_>, metric: Metric) -> Option<f64> {
    let (names, _) = TCP_FIELDS.iter().find(|(_, field)| *field == metric)?;
    names.iter().find_map(|name| row.value(name))
}

fn tcp(sample: &Sample, summary: &mut Vec<Finding>) {
    let rows = rows(sample, Table::Tcp);
    for (_, metric) in TCP_FIELDS {
        if let Some((row, value)) = peak(&rows, |row| tcp_value(row, metric)) {
            add_measurement(
                summary,
                Resource::Network,
                sample,
                row.line,
                format!("{value:.2}/s"),
                Measurement::new(value, metric),
            );
        }
    }
    if rows.is_empty() {
        add(
            summary,
            Resource::Network,
            sample,
            None,
            "sar TCP coverage",
            "No recognized TCP error rows",
        );
    }
}

fn kernel(sample: &Sample, summary: &mut Vec<Finding>) {
    let mut count = 0;
    let mut first = None;
    let mut messages = 0;
    for (line, message) in lines(sample).filter(|(_, message)| !message.is_empty()) {
        messages += 1;
        let lower = message.to_ascii_lowercase();
        if lower.contains("out of memory")
            || lower.contains("oom-kill")
            || lower.contains("i/o error")
        {
            first.get_or_insert(line);
            count += 1;
        }
    }
    if count > 0 {
        add(
            summary,
            Resource::Kernel,
            sample,
            first,
            "OOM or I/O error mentions",
            format!("{count} in {messages} captured lines"),
        );
    } else {
        add(
            summary,
            Resource::Kernel,
            sample,
            None,
            "Kernel log",
            format!("{messages} lines captured"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::triage::Output;

    fn sample(id: &str, text: &str) -> Sample {
        Sample {
            id: id.into(),
            started_unix_ms: None,
            finished_unix_ms: None,
            exit_status: Some(0),
            status: SampleStatus::Ok,
            fallback_source: None,
            stdout: Output {
                text: text.into(),
                at_byte_limit: false,
                base64: None,
            },
            stderr: Output {
                text: String::new(),
                at_byte_limit: false,
                base64: None,
            },
        }
    }

    #[test]
    fn top_ranking_and_columns_share_the_recorded_layout() {
        let mut probe = sample(
            "top",
            concat!(
                "top - 04:05:00 uptime\n\n",
                " USER COMMAND %CPU PID %MEM TIME+\r\n",
                " root two  words 125.5 42 0.4 01:23.00\r\n",
                " daemon idle 0.0 81 1.2 00:00.00\r\n",
                " root partial 67.0 99 1.2 00:05.00",
            ),
        );
        probe.status = SampleStatus::OutputLimit;
        let rows: Vec<_> = probe.top_rows().collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].pid.get(), 42);
        assert_eq!(rows[0].command, "two  words");
        assert_eq!(rows[0].cpu, 125.5);
        assert_eq!(
            probe.reading_columns(rows[0].line).unwrap(),
            [
                ("USER", "root"),
                ("COMMAND", "two  words"),
                ("%CPU", "125.5"),
                ("PID", "42"),
                ("%MEM", "0.4"),
                ("TIME+", "01:23.00"),
            ]
        );
        assert_eq!(probe.reading_columns(5).unwrap()[2], ("%CPU", "0.0"));
        for line in [0, 1, 3, 6] {
            assert!(probe.reading_columns(line).is_none());
        }
    }

    #[test]
    fn top_tables_skip_unrecognized_or_invalid_rows() {
        for output in [
            "PID %CPU COMMAND\n0 20 root",
            "PID %CPU COMMAND\n42 -10 root",
            "PID %CPU COMMAND\n42 NaN root",
            "PID %CPU COMMAND\n42 10",
            "PID %CPU %CPU COMMAND\n42 10 20 root",
            "PID %CPU NAME\n42 10 root",
            "PID %CPU COMMAND\n\n42 10 root",
        ] {
            let probe = sample("top", output);
            assert_eq!(probe.top_rows().count(), 0, "{output}");
            assert!(probe.reading_columns(2).is_none());
        }
        assert_eq!(
            sample("dmesg", "PID %CPU COMMAND\n42 10 root")
                .top_rows()
                .count(),
            0
        );
    }

    #[test]
    fn uptime_windows_keep_the_recorded_row_and_reject_ambiguous_snapshots() {
        let row = " 09:08:07 up 12 days,  2:15,  3 users,  load average: 1.25, 0.50, 0.03";
        let probe = sample("uptime", &format!("\n{row}\r\n"));
        let cols = probe.reading_columns(2).unwrap();
        assert_eq!(
            cols,
            [
                ("Time", "09:08:07"),
                ("Up", "12 days,  2:15,  3 users"),
                ("1m", "1.25"),
                ("5m", "0.50"),
                ("15m", "0.03")
            ]
        );
        assert!(probe.reading_columns(1).is_none());
        let findings = collect(vec![probe]);
        assert_eq!(findings.len(), 3);
        assert_eq!(finding(&findings, "Load average (5 min)").value, "0.50");
        assert!(
            findings
                .iter()
                .all(|reading| reading.stdout_line == Some(2))
        );
        for invalid in [
            row.replace("09:08:07", "99:08:07"),
            row.replace("1.25", "NaN"),
            row.replace("0.50", "-0.50"),
            row.replace("0.03", "3e-2"),
            row.replace("0.03", "0.0"),
            row.replace("0.03", "0.03, 0.04"),
            row.replace(" up ", " unexpected "),
            format!("{row}\n{row}"),
        ] {
            let sample = sample("uptime", &invalid);
            assert!(sample.reading_columns(1).is_none());
            assert!(collect(vec![sample]).is_empty());
        }
        let mut capped = sample("uptime", row);
        capped.stdout.at_byte_limit = true;
        assert!(collect(vec![capped]).is_empty());
        let busybox = sample(
            "uptime",
            " 01:02:03 up 1 min, load average: 0.00, 0.00, 0.00",
        );
        assert_eq!(collect(vec![busybox]).len(), 3);
    }

    #[test]
    fn vmstat_wait_and_steal_are_independent_of_task_counts_and_per_cpu_peaks() {
        let probe = sample(
            "vmstat",
            concat!(
                "r b us sy id wa st\n",
                "8 99 0 0 0 85 15\n", // boot average
                "3 2 20 4 60 12 4\n",
                "r b us sy id st wa\n",
                "0 3 10 4 72 9 5\n",
                "4.5 1.5 2 8 80 123 150\n", // invalid fields
                "r b us sy id\n",
                "1 0 1 0 99\n",
            ),
        );
        let series = IntervalIndex::new(&probe);
        assert_eq!(series.reported, 4);
        let report = collect(vec![probe]);
        for (metric, value, line, count) in [
            (Metric::RunnableTasks, "3", 3, 3),
            (Metric::BlockedTasks, "3", 5, 3),
            (Metric::SystemIoWait, "12%", 3, 2),
            (Metric::SystemSteal, "9%", 5, 2),
        ] {
            let peak = finding(&report, metric.label());
            assert_eq!(peak.value, value);
            assert_eq!(peak.stdout_line, Some(line));
            assert_eq!(series.readings("", metric).len(), count);
        }
        let no_wait = collect(vec![sample(
            "vmstat",
            "r b us sy id\n0 0 2 1 97\n1 0 1 0 99\n",
        )]);
        assert_eq!(finding(&no_wait, "Peak blocked tasks").value, "0");
        assert!(
            !no_wait
                .iter()
                .any(|f| matches!(f.metric(), Some(Metric::SystemIoWait | Metric::SystemSteal)))
        );
    }

    #[test]
    fn stepping_over_headers_never_presents_them_as_measurements() {
        let cpu = sample(
            "mpstat",
            "09:00:00 CPU %usr %idle\n09:00:01 all 20 80\n09:00:01 CPU %idle %usr\n09:00:02 1 63 37",
        );
        assert_eq!(cpu.reading_columns(2).unwrap()[2], ("%usr", "20"));
        assert!(cpu.reading_columns(3).is_none());
        assert_eq!(cpu.reading_columns(4).unwrap()[2], ("%idle", "63"));
        let vm = sample(
            "vmstat",
            "r b us sy id\n1 0 4 5 91\nr b us sy other\n2 0 3 6 91",
        );
        assert!(vm.reading_columns(3).is_none());
        assert!(vm.reading_columns(4).is_none());
        let disk = sample(
            "iostat",
            "Device r/s await\nDevice: await r/s\nno data available",
        );
        assert!(disk.reading_columns(2).is_none());
        assert!(disk.reading_columns(3).is_none());
        let idle = sample(
            "iostat",
            "Device r/s await\navg-cpu: %user %system %idle\n1 3 96\nDevice r/s await\nsda 6 2",
        );
        assert!(idle.reading_columns(3).is_none());
        assert_eq!(idle.reading_columns(5).unwrap()[2], ("await", "2"));
    }

    #[test]
    fn evidence_uses_each_rows_own_table_and_preserves_process_names() {
        let disk = sample(
            "iostat",
            "Device r/s await\nsda 1 7\nDevice: await r/s\nsdb 5 9\n",
        );
        assert_eq!(
            disk.reading_columns(2).unwrap(),
            [("Device", "sda"), ("r/s", "1"), ("await", "7")]
        );
        assert_eq!(
            disk.reading_columns(4).unwrap(),
            [("Device:", "sdb"), ("await", "5"), ("r/s", "9")]
        );
        let process = sample(
            "pidstat",
            "10:59:59 PM UID PID %CPU Command\n11:00:00 PM 9 35 42.0 render  worker\n",
        );
        assert_eq!(
            process.reading_columns(2).unwrap(),
            [
                ("Time", "11:00:00 PM"),
                ("UID", "9"),
                ("PID", "35"),
                ("%CPU", "42.0"),
                ("Command", "render  worker")
            ]
        );
    }

    #[test]
    fn evidence_keeps_sar_tables_separate_and_rejects_missing_or_truncated_fields() {
        let tcp = sample(
            "sar-tcp",
            "11:00:00 retrans/s isegerr/s\n11:00:02 1 2\n11:00:03 active/s passive/s\n11:00:04 3 4",
        );
        assert_eq!(tcp.reading_columns(2).unwrap()[1], ("retrans/s", "1"));
        assert!(tcp.reading_columns(4).is_none());
        let mut vm = sample(
            "vmstat",
            "procs --cpu--\nr b us sy id\n1 2 3 4 93\n1 2\n3 4 5 6 89",
        );
        assert_eq!(vm.reading_columns(3).unwrap()[3], ("sy", "4"));
        assert!(vm.reading_columns(4).is_none());
        vm.stdout.at_byte_limit = true;
        assert!(vm.reading_columns(5).is_none());
        assert!(sample("vmstat", "1 2 3 4 5").reading_columns(1).is_none());
        let ram = sample("free", " total used available\nMem: 10 5 4\n");
        assert_eq!(
            ram.reading_columns(2).unwrap().last(),
            Some(&("available", "4"))
        );
    }

    #[test]
    fn a_batch_of_rows_reads_the_same_columns_as_single_lookups() {
        for (id, text) in [
            (
                "iostat",
                "Device r/s await\nsda 1 7\navg-cpu: %user %idle\n1 99\nDevice: await r/s\nsdb 5 9\nsdc 1\n",
            ),
            (
                "vmstat",
                "procs --cpu--\nr b us sy id\n1 2 3 4 93\nr b us\n1 2 3 4 5\nr b us sy id\n3 4 5 6 89",
            ),
            (
                "sar-tcp",
                "11:00:00 retrans/s isegerr/s\n11:00:02 1 2\n11:00:03 active/s passive/s\n11:00:04 3 4\n",
            ),
            (
                "pidstat",
                "10:00:00 UID PID %CPU Command\n10:00:01 9 35 42.0 two  words\n\nAverage: 9 35 42.0 two\n",
            ),
            ("top", "PID %CPU COMMAND\n42 10 one\n43 20 two\n"),
            ("dmesg", "one\ntwo\n"),
        ] {
            let probe = sample(id, text);
            let rows = 0..=text.lines().count() + 1;
            let single: Vec<_> = rows.clone().map(|n| probe.reading_columns(n)).collect();
            assert_eq!(probe.reading_columns_at(rows.clone()), single, "{id}");
            let odd = rows.filter(|n| n % 2 == 1);
            let expected: Vec<_> = odd.clone().map(|n| single[n].clone()).collect();
            assert_eq!(probe.reading_columns_at(odd), expected, "{id}");
        }
    }

    #[test]
    fn rounded_vmstat_columns_keep_a_saturated_sample() {
        let peak = |row: &str| {
            let text = format!("r b us sy id\n0 0 1 1 98\n2 0 60 10 30\n{row}\n");
            let findings = collect(vec![sample("vmstat", &text)]);
            let busy = finding(&findings, "Peak CPU busy");
            (busy.value.clone(), busy.stdout_line)
        };
        assert_eq!(
            peak("3 0 94 7 0"),
            ("100% user + system".to_owned(), Some(4))
        );
        assert_eq!(
            peak("3 0 94 8 0"),
            ("70% user + system".to_owned(), Some(3))
        );
    }

    #[test]
    fn an_interrupted_check_never_reads_its_cut_final_row() {
        let text = concat!(
            "10:00:03 CPU %usr %sys %iowait %steal %idle\n",
            "10:00:04 5 10.00 0.00 0.00 0.00 90.00\n",
            "10:00:05 5 0.00 0.00 0.00 0.00 9",
        );
        // Resource comparisons read rows even when the check has no summary.
        let last = |status| {
            let mut cpu = sample("mpstat", text);
            cpu.status = status;
            let last = rows(&cpu, Table::LogicalCpu).last().unwrap().line;
            (last, cpu.reading_columns(3).is_some())
        };
        // A finished check can omit its last newline.
        assert_eq!(last(SampleStatus::Ok), (3, true));
        for status in [
            SampleStatus::Incomplete,
            SampleStatus::TimedOut,
            SampleStatus::OutputLimit,
            SampleStatus::Failed,
        ] {
            assert_eq!(last(status), (2, false));
        }
    }

    fn collect(samples: Vec<Sample>) -> Vec<Finding> {
        summarize(&Collection {
            started_unix_ms: 0,
            finished_unix_ms: 0,
            supervisor_status: 0,
            stopped_by_user: false,
            samples,
        })
    }

    fn finding<'a>(findings: &'a [Finding], label: &str) -> &'a Finding {
        findings
            .iter()
            .find(|finding| finding.label == label)
            .unwrap_or_else(|| panic!("Missing {label}"))
    }

    #[test]
    fn idle_invalid_or_incomplete_proc_snapshots_never_offer_capture() {
        let raw = concat!(
            "Inter-| Receive | Transmit\n",
            " face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n",
            " eth0: 50 1 0 0 0 0 0 0 10 1 0 0 0 0 0 0\n"
        );
        let observe = |after: &str, clipped| {
            let mut pair = sample("sar-dev", &format!("{raw}{after}"));
            pair.started_unix_ms = Some(1000);
            pair.finished_unix_ms = Some(3000);
            pair.status = SampleStatus::Missing;
            pair.exit_status = Some(127);
            pair.fallback_source = Some("/proc/net/dev".into());
            pair.stdout.at_byte_limit = clipped;
            collect(vec![pair])
        };
        let observations = observe(raw, false);
        let idle = finding(&observations, "/proc/net/dev fallback");
        assert_eq!(idle.stdout_line, Some(6));
        assert!(idle.peak_traffic_interface().is_none());
        for (after, clipped) in [
            (raw.replace("50", "9"), false),
            (raw.replace("50", "90"), true),
        ] {
            let observations = observe(&after, clipped);
            let invalid = finding(&observations, "/proc/net/dev fallback");
            assert_eq!(invalid.stdout_line, None);
            assert!(invalid.peak_traffic_interface().is_none());
        }
    }

    #[test]
    fn anonymous_follow_up_measurements_preserve_units_but_drop_device_and_interface_names() {
        let findings = collect(vec![
            sample(
                "iostat",
                "Device r/s await aqu-sz %util\nprivate-volume 8 13.42 0.50 20.0\n",
            ),
            sample(
                "sar-dev",
                "11:11:11 IFACE rxkB/s txkB/s %ifutil\n11:11:12 private-nic 33.00 1.25 0.1\n",
            ),
        ]);
        let values: Vec<_> = findings.iter().map(Finding::anonymous_value).collect();
        assert_eq!(
            values,
            [
                "20.0%",
                "0.50",
                "13.42 ms",
                "8.00 IOPS",
                "34.2 KiB/s RX + TX"
            ]
        );
        assert!(
            findings
                .iter()
                .all(|finding| finding.value.contains("private-"))
        );
    }

    #[test]
    fn mpstat_reports_independent_interval_peaks_with_exact_evidence() {
        let findings = collect(vec![sample(
            "mpstat",
            concat!(
                "11:11:12 AM CPU %usr %iowait %steal %idle\n",
                "11:11:13 AM all 100 0 0 0\n",
                "11:11:13 AM 002 90 2 1 7\n",
                "11:11:13 AM 3 15 65 0 20\n",
                "11:11:14 AM CPU %idle %steal %iowait\n",
                "11:11:15 AM 2 40 20 1\n",
                "Average: 3 0 95 0\n",
            ),
        )]);
        assert_eq!(findings.len(), 3);
        for (label, value, line, anonymous) in [
            ("Peak busy time", "90.0% on CPU 2", 3, "90.0%"),
            ("Peak I/O wait", "65.0% on CPU 3", 4, "65.0%"),
            ("Peak steal time", "20.0% on CPU 2", 6, "20.0%"),
        ] {
            let result = finding(&findings, label);
            assert!(result.resource == Resource::Cpu);
            assert_eq!(result.sample_id, "mpstat");
            assert_eq!(result.value, value);
            assert_eq!(result.stdout_line, Some(line));
            assert_eq!(result.anonymous_value(), anonymous);
        }
    }

    #[test]
    fn mpstat_distinguishes_missing_rows_partial_metrics_and_capped_output() {
        let empty = collect(vec![sample(
            "mpstat",
            "12:00:00 CPU %idle %iowait %steal\n12:00:01 all 10 80 0\n",
        )]);
        assert_eq!(empty.len(), 1);
        assert_eq!(
            finding(&empty, "mpstat coverage").value,
            "No recognized logical CPU interval rows"
        );
        let mut partial = sample(
            "mpstat",
            "12:00:00 CPU %idle %iowait\n12:00:01 0 80 5\n12:00:02 1 0 99",
        );
        partial.stdout.at_byte_limit = true;
        partial.status = SampleStatus::OutputLimit;
        let findings = collect(vec![partial]);
        assert_eq!(findings.len(), 2);
        assert_eq!(finding(&findings, "Peak I/O wait").value, "5.0% on CPU 0");
        assert_eq!(
            finding(&findings, "mpstat coverage").value,
            "Output limit reached · Some logical CPU readings unavailable"
        );
    }

    #[test]
    fn mpstat_summary_deltas_require_the_same_cpu_and_host() {
        let peaks = |id, idle| {
            collect(vec![sample(
                "mpstat",
                &format!("12:00:00 CPU %idle %iowait %steal\n12:00:01 {id} {idle} 0 0\n"),
            )])
        };
        let first = peaks("02", 60);
        let after = peaks("2", 30);
        let other = peaks("3", 20);
        let first = finding(&first, "Peak busy time");
        let after = finding(&after, "Peak busy time");
        let other = finding(&other, "Peak busy time");
        assert_eq!(after.change_from(first, true).as_deref(), Some("+30.0 pp"));
        assert_eq!(after.change_from(first, false), None);
        assert_eq!(other.change_from(first, true), None);
    }

    #[test]
    fn sar_etcp_tracks_the_recorded_retransmit_name_and_resets_between_tables() {
        let sample = sample(
            "sar-tcp",
            concat!(
                "22:31:46 active/s passive/s iseg/s oseg/s\n",
                "22:31:47 8 9 700 800\n",
                "22:31:46 atmptf/s estres/s retrseg/s isegerr/s orsts/s\n",
                "22:31:47 0 0 3.50 0.25 0\n",
                "22:31:47 active/s passive/s iseg/s oseg/s other/s\n",
                "22:31:48 0 0 999 999 0\n",
                "22:31:47 isegerr/s retrans/s\n",
                "22:31:48 1.75 0.50\n",
                "Average: 101 501\n",
            ),
        );
        assert_eq!(sample.reading_columns(4).unwrap()[3], ("retrseg/s", "3.50"));
        assert!(sample.reading_columns(6).is_none());
        assert_eq!(sample.reading_columns(8).unwrap()[2], ("retrans/s", "0.50"));
        let findings = collect(vec![sample]);
        let retransmits = finding(&findings, "Peak TCP retransmits");
        let errors = finding(&findings, "Peak TCP input errors");
        assert_eq!(retransmits.value, "3.50/s");
        assert_eq!(retransmits.stdout_line, Some(4));
        assert_eq!(errors.value, "1.75/s");
        assert_eq!(errors.stdout_line, Some(8));
    }

    #[test]
    fn sar_input_errors_do_not_depend_on_retransmit_availability() {
        let findings = collect(vec![sample(
            "sar-tcp",
            "11:00:00 AM atmptf/s isegerr/s\n11:00:01 AM 1 0.25\n11:00:02 AM 8\n",
        )]);
        assert_eq!(findings.len(), 1);
        assert_eq!(finding(&findings, "Peak TCP input errors").value, "0.25/s");
    }

    #[test]
    fn findings_use_live_rows_and_keep_the_exact_source_location() {
        let findings = collect(vec![
            sample(
                "vmstat",
                concat!(
                    "procs -----memory---- --swap-- -----cpu-----\n",
                    " r b si so us sy id wa st\n",
                    "99 1 42 42 95 4 1 0 0\n",
                    " 8 1  0  3 59 5 30 5 1\n",
                    " 3 0  2  0 40 2 50 8 0\n",
                ),
            ),
            sample(
                "free",
                " total used free shared buff/cache available\nMem: 2048 1400 40 0 608 320\nSwap: 0 0 0\n",
            ),
            sample(
                "iostat",
                concat!(
                    "Device r/s r_await w_await aqu-sz %util\n",
                    "sda 8 2 4 0.50 20.0\n",
                    "\nDevice: r/s await avgqu-sz %util\n",
                    "sdb 9 13.42 2.34 98\n",
                ),
            ),
            sample(
                "sar-dev",
                concat!(
                    "11:11:11 AM IFACE rxkB/s txkB/s %ifutil\n",
                    "11:11:12 AM eth0 33.00 1.25 0.1\n",
                    "11:11:12 AM lo 0.05 0.05 0.0\n",
                    "Average: eth0 100.00 200.00 10\n",
                ),
            ),
            sample(
                "sar-tcp",
                concat!(
                    "11:11:12 atmptf/s estres/s retrans/s isegerr/s orsts/s\n",
                    "11:11:13 0 0 4.50 1.00 0\n",
                    "11:11:13 active/s passive/s iseg/s oseg/s extra/s\n",
                    "11:11:14 15 0 800 900 0\n",
                    "Average: 0 0 1.0 0.2 0\n",
                ),
            ),
            sample(
                "dmesg",
                "[Mon] system started\n[Mon] Out of memory: Killed process\n[Mon] Buffer I/O error\n",
            ),
        ]);
        for (label, value, id, line) in [
            ("Peak CPU busy", "64% user + system", "vmstat", 4),
            ("Peak runnable tasks", "8", "vmstat", 4),
            ("Peak swap in", "2 KiB/s", "vmstat", 5),
            ("Available memory", "320 of 2048 MiB", "free", 2),
            ("Peak device busy time", "98.0% on sdb", "iostat", 5),
            ("Peak average I/O latency", "13.42 ms on sdb", "iostat", 5),
            (
                "Peak interface traffic",
                "34.2 KiB/s RX + TX on eth0",
                "sar-dev",
                2,
            ),
            ("Peak TCP retransmits", "4.50/s", "sar-tcp", 2),
            (
                "OOM or I/O error mentions",
                "2 in 3 captured lines",
                "dmesg",
                2,
            ),
        ] {
            let result = finding(&findings, label);
            assert_eq!(result.value, value, "{label}");
            assert_eq!(result.sample_id, id);
            assert_eq!(result.stdout_line, Some(line));
            assert_eq!(
                result.peak_traffic_interface(),
                (label == "Peak interface traffic").then_some("eth0")
            );
        }
    }

    #[test]
    fn disk_iops_excludes_flushes_discards_and_unpaired_reads() {
        let s = sample(
            "iostat",
            concat!(
                "Device r/s w/s d/s f/s\nsda 5.25 0.5 80 90\n",
                "Device w/s r/s\nsda 5 2.5\n",
                "Device r/s\nsda 90\n",
                "Device r/s r/s w/s\nsda 999 999 1\n",
                "Device tps\nsda 999\n",
            ),
        );
        let rows = DiskRows::new(&s);
        for (metric, value, line) in [
            (Metric::DiskReadIops, 90., 6),
            (Metric::DiskWriteIops, 5., 4),
            (Metric::DiskIops, 7.5, 4),
        ] {
            let peak = rows.peak(metric, Some("sda")).unwrap();
            assert_eq!((peak.value, peak.line), (value, line));
        }
    }

    #[test]
    fn disk_rates_normalize_units_and_share_one_device_and_interval_for_the_total() {
        let findings = collect(vec![sample(
            "iostat",
            concat!(
                "Device wkB/s dkB/s rkB/s\nprivate-volume 1 9000 800\n",
                "Device: rMB/s wMB/s\nprivate-volume 0.25 0.75\n",
                "Device rkB/s wkB/s\nother 500 500\n",
            ),
        )]);
        for (label, value, line) in [
            ("Peak disk read rate", "800.00 KiB/s", 2),
            ("Peak disk write rate", "768.00 KiB/s", 4),
            ("Peak disk throughput", "1024.00 KiB/s", 4),
        ] {
            let f = finding(&findings, label);
            assert_eq!(f.stdout_line, Some(line));
            assert_eq!(f.value, format!("{value} on private-volume"));
            assert_eq!(f.anonymous_value(), value);
        }
    }

    #[test]
    fn disk_throughput_requires_both_finite_unambiguous_rates_in_the_same_row() {
        let s = sample(
            "iostat",
            concat!(
                "Device rkB/s\nsda 2\nDevice wkB/s\nsda 4\n",
                "Device rkB/s rMB/s wkB/s\nsda 4 4 8\n",
                "Device rkB/s rkB/s wkB/s\nsda 4 4 8\n",
                "Device rMB/s wMB/s\nsda 1e308 1\n",
                "Device rkB/s wkB/s\nsda 1e308 1e308\n",
                "Device rkB/s wkB/s\nidle 0 0\n",
            ),
        );
        let rows = DiskRows::new(&s);
        assert!(rows.peak(Metric::DiskThroughput, Some("sda")).is_none());
        let idle = rows.peak(Metric::DiskThroughput, Some("idle")).unwrap();
        assert_eq!(idle.value, 0.);
        assert_eq!(idle.line, 14);
    }

    #[test]
    fn iostat_header_only_intervals_are_explained_without_inventing_zero_usage() {
        let empty = concat!(
            "Linux 6.8 (fixture) 12/16/26 x86_64 (8 CPU)\n\n",
            "avg-cpu: %user %system %idle\n1.0 0.0 99.0\n\n",
            "Device r/s aqu-sz %util\n\n",
            "avg-cpu: %user %system %idle\n0 0 100\n\n",
            "Device: r/s aqu-sz %util\n",
        );
        let findings = collect(vec![sample("iostat", empty)]);
        assert_eq!(findings.len(), 1);
        let coverage = finding(&findings, "iostat coverage");
        assert_eq!(coverage.stdout_line, Some(6));
        assert!(coverage.value.contains("-z"));
        assert!(coverage.measurement.is_none());
        let active = collect(vec![sample("iostat", &format!("{empty}sda 1 0.25 7\n"))]);
        assert_eq!(
            finding(&active, "Peak device busy time").stdout_line,
            Some(12)
        );
        assert!(!active.iter().any(|f| f.label == "iostat coverage"));
    }

    #[test]
    fn incomplete_or_unsupported_iostat_tables_never_imply_inactivity() {
        for output in [
            "",
            "Device d/s\nsda 2\n",
            "Device r/s %util\nsda 2 ??\n",
            "Device r/s %util\navg-cpu: %idle\nbad\n",
            "Device unknown\n",
        ] {
            let findings = collect(vec![sample("iostat", output)]);
            assert_eq!(
                finding(&findings, "iostat coverage").value,
                "No recognized device readings"
            );
        }
        let mut capped = sample("iostat", "Device r/s %util\nsda 2 1");
        capped.stdout.at_byte_limit = true;
        let findings = collect(vec![capped]);
        assert!(
            finding(&findings, "iostat coverage")
                .value
                .contains("Capture limit")
        );
    }

    #[test]
    fn findings_disclose_unavailable_checks_and_skip_a_truncated_final_row() {
        let mut vmstat = sample(
            "vmstat",
            "r b us sy id\n99 0 99 1 0\n3 0 40 10 50\n8 0 80 10 1",
        );
        vmstat.stdout.at_byte_limit = true;
        let mut log = sample("dmesg", "");
        log.status = SampleStatus::PermissionDenied;
        let findings = collect(vec![
            vmstat,
            log,
            sample("free", "total used free\nMem: 100 80 20\n"),
        ]);
        assert_eq!(
            finding(&findings, "Peak CPU busy").value,
            "50% user + system"
        );
        assert_eq!(
            finding(&findings, "dmesg coverage").value,
            "Permission denied"
        );
        assert_eq!(finding(&findings, "dmesg coverage").stdout_line, None);
        assert_eq!(
            finding(&findings, "free coverage").value,
            "Available memory column unavailable"
        );
    }

    #[test]
    fn numeric_changes_keep_units_and_restrict_device_metrics_to_the_same_subject() {
        let device = |name, busy| {
            collect(vec![sample(
                "iostat",
                &format!("Device r/s %util\n{name} 3 {busy}\n"),
            )])
        };
        let first = device("sda", 20);
        let second = device("sda", 75);
        let other = device("sdb", 75);
        let first = finding(&first, "Peak device busy time");
        let second = finding(&second, "Peak device busy time");
        let other = finding(&other, "Peak device busy time");
        assert_eq!(second.change_from(first, true).as_deref(), Some("+55.0 pp"));
        assert_eq!(first.change_from(second, true).as_deref(), Some("-55.0 pp"));
        assert_eq!(first.change_from(first, true), None);
        assert_eq!(second.change_from(first, false), None);
        assert_eq!(other.change_from(first, true), None);
        assert!(
            serde_json::to_value(first)
                .unwrap()
                .get("measurement")
                .is_none()
        );
    }
}
