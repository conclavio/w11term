use super::{ComparisonArchive, DeviceId, Endpoint, InterfaceId, Reading, SavedHistory, oom};
use crate::diagnostic_text::bytes;
use crate::ssh::health::{
    BlockIoTiming, BlockIoUsage, HISTORY_INTERVAL, HISTORY_SLOTS, PacketProblems, memory_activity,
};
use anyhow::Result;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufWriter, Write},
    path::Path,
    sync::Arc,
};

mod check;
mod markdown;
pub use check::{
    Budgets, CheckReport, DEFAULT_MIN_SAMPLES, DiskBudgets, DiskCheck, DiskPeakBudget,
    DiskPeakMetric, MeasurementCheck, MemoryCheck, MemoryPeakBudget, PeakBudget, PeakMetric,
    parse_disk_limit, parse_thousandths,
};

pub const RESOURCE_GROUPS: [&str; 5] = ["CPU", "Memory", "Pressure stalls", "Network", "Disk I/O"];

pub struct Comparison {
    before: SavedHistory,
    after: SavedHistory,
    oom: [oom::Summary; 2],
    archive: Arc<ComparisonArchive>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    TotalCpu,
    CpuCore,
    RamUsed,
    SwapUsed,
    SwapIn,
    SwapOut,
    MajorPageFaults,
    CpuSomeStall,
    MemorySomeStall,
    MemoryFullStall,
    IoSomeStall,
    IoFullStall,
    NetworkReceive,
    NetworkTransmit,
    NetworkReceiveErrors,
    NetworkReceiveDrops,
    NetworkTransmitErrors,
    NetworkTransmitDrops,
    DiskBusy,
    DiskRead,
    DiskWrite,
    DiskReadWait,
    DiskWriteWait,
    DiskAverageQueue,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Percent,
    BasisPoints,
    BytesPerSecond,
    Count,
    MillipagesPerSecond,
    MillifaultsPerSecond,
    Microseconds,
    ThousandthsOfRequest,
}

const HOST_METRICS: [Metric; 11] = [
    Metric::TotalCpu,
    Metric::RamUsed,
    Metric::SwapUsed,
    Metric::SwapIn,
    Metric::SwapOut,
    Metric::MajorPageFaults,
    Metric::CpuSomeStall,
    Metric::MemorySomeStall,
    Metric::MemoryFullStall,
    Metric::IoSomeStall,
    Metric::IoFullStall,
];

const DISK_METRICS: [Metric; 6] = [
    Metric::DiskBusy,
    Metric::DiskRead,
    Metric::DiskWrite,
    Metric::DiskReadWait,
    Metric::DiskWriteWait,
    Metric::DiskAverageQueue,
];

fn host_readings(sample: &Reading) -> impl Iterator<Item = (Metric, u64)> {
    let totals = [sample.total_cpu, sample.ram, sample.swap].map(|reading| reading.map(u64::from));
    let activity = memory_activity::Metric::ALL.map(|metric| sample.memory_activity.get(metric));
    let pressure = sample.pressure.map(|reading| reading.map(u64::from));
    HOST_METRICS
        .into_iter()
        .zip(totals.into_iter().chain(activity).chain(pressure))
        .filter_map(|(metric, value)| value.map(|value| (metric, value)))
}

fn packet_readings(peaks: &PacketProblems) -> [(Metric, u64); 4] {
    [
        (Metric::NetworkReceiveErrors, peaks.receive_errors),
        (Metric::NetworkReceiveDrops, peaks.receive_drops),
        (Metric::NetworkTransmitErrors, peaks.transmit_errors),
        (Metric::NetworkTransmitDrops, peaks.transmit_drops),
    ]
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Identity<'a> {
    Core(u32),
    Interface(&'a InterfaceId),
    Device(&'a DeviceId),
}

impl Identity<'_> {
    fn resource(self) -> Resource {
        match self {
            Self::Core(id) => Resource::Core(id),
            Self::Interface(id) => Resource::Interface(id.clone()),
            Self::Device(id) => Resource::Device(id.clone()),
        }
    }

    fn document(self) -> Value {
        let raw_name = |name: &[u8]| {
            std::str::from_utf8(name)
                .is_err()
                .then(|| STANDARD.encode(name))
        };
        match self {
            Self::Core(id) => json!({ "cpu_id": id }),
            Self::Interface(link) => json!({
                "ifindex": link.index,
                "name": String::from_utf8_lossy(&link.name),
                "name_bytes_base64": raw_name(&link.name),
            }),
            Self::Device(disk) => json!({
                "major": disk.number.0,
                "minor": disk.number.1,
                "device_sequence": disk.sequence,
                "name": String::from_utf8_lossy(&disk.name),
                "name_bytes_base64": raw_name(&disk.name),
            }),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Before,
    After,
}

#[derive(Clone)]
pub enum Resource {
    Core(u32),
    Interface(InterfaceId),
    Device(DeviceId),
}

pub struct Measurement {
    pub metric: Metric,
    pub resource: Option<Resource>,
    pub source: Option<Side>,
    split_by_boot: bool,
    pub peaks: [Option<PeakReport<DateTime<FixedOffset>>>; 2],
}

impl Measurement {
    pub fn changed(&self) -> bool {
        let [before, after] = self.peaks.each_ref().map(|peak| {
            peak.as_ref()
                .map(|peak| (peak.value, peak.measured_intervals))
        });
        before != after
    }

    pub fn label(&self) -> String {
        let (_, metric) = self.metric.group_and_label();
        match &self.resource {
            None => metric.into(),
            Some(Resource::Core(id)) => format!("{metric} {id}"),
            Some(Resource::Interface(id)) => {
                let name = super::display(&String::from_utf8_lossy(&id.name));
                format!("{name} · {metric} · Interface {}", id.index)
            }
            Some(Resource::Device(id)) => {
                let (major, minor) = id.number;
                let name = super::display(&String::from_utf8_lossy(&id.name));
                format!(
                    "{name} · {metric} · Device {major}:{minor} · Seq {}",
                    id.sequence
                )
            }
        }
    }

    pub fn name(&self, swapped: bool) -> String {
        let mut label = self.label();
        if let Some(source) = self.source {
            label.push_str(
                match (self.split_by_boot, (source == Side::After) != swapped) {
                    (true, true) => " · After boot",
                    (true, false) => " · Before boot",
                    (false, true) => " · After endpoint",
                    (false, false) => " · Before endpoint",
                },
            );
        }
        label
    }
}

pub struct HistoryHeader {
    pub endpoint: String,
    pub sampled_at: DateTime<FixedOffset>,
    pub stale: bool,
    pub measured_intervals: usize,
    pub missing_intervals_within_span: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key<'a> {
    metric: Metric,
    identity: Option<Identity<'a>>,
    source: Option<Side>,
}

#[derive(Clone, Copy)]
struct Peak {
    value: u64,
    number: u64,
    measured_intervals: usize,
}

#[derive(Serialize)]
pub struct PeakReport<T> {
    pub value: u64,
    pub seconds_before_latest_interval: u64,
    pub sampled_at: T,
    pub measured_intervals: usize,
}

#[derive(Serialize)]
struct Row<'a> {
    metric: Metric,
    unit: Unit,
    #[serde(skip_serializing_if = "Option::is_none")]
    identity: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<Side>,
    before: Option<PeakReport<&'a str>>,
    after: Option<PeakReport<&'a str>>,
    delta: Option<String>,
}

#[derive(Serialize)]
struct Coverage<'a> {
    endpoint: &'a Endpoint,
    first_sampled_at: String,
    sampled_at: String,
    stale: bool,
    measured_intervals: usize,
    missing_intervals_within_span: usize,
}

#[derive(Serialize)]
struct ComparedCoverage<'a> {
    #[serde(flatten)]
    sample: Coverage<'a>,
    oom: &'a oom::Summary,
}

#[derive(Serialize)]
struct Document<'a> {
    kind: &'static str,
    schema_version: u8,
    interval_seconds: u64,
    same_endpoint: bool,
    same_boot: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    before_boot_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after_boot_id: Option<&'a str>,
    before: ComparedCoverage<'a>,
    after: ComparedCoverage<'a>,
    measurements: Vec<Row<'a>>,
}

impl Comparison {
    pub fn open(before: &Path, after: &Path) -> Result<Self> {
        Self::from_archive(ComparisonArchive::from_files(before, after)?)
    }

    pub fn open_archive(path: &Path) -> Result<Self> {
        Self::from_archive(ComparisonArchive::open(path)?)
    }

    pub fn open_recording(baseline: &Path, recording: Vec<u8>) -> Result<Self> {
        Self::from_archive(ComparisonArchive::from_recording(
            baseline,
            super::TIMED_RECORDING_NAME,
            recording,
        )?)
    }

    pub fn open_recent(baseline: &Path, history: Vec<u8>) -> Result<Self> {
        Self::from_archive(ComparisonArchive::from_recording(
            baseline,
            super::RECENT_HISTORY_NAME,
            history,
        )?)
    }

    fn from_archive(archive: ComparisonArchive) -> Result<Self> {
        let [before, after] = archive.histories()?;
        let oom = [&before, &after].map(oom::Summary::from_history);
        Ok(Self {
            before,
            after,
            oom,
            archive: Arc::new(archive),
        })
    }

    pub fn archive(&self) -> &Arc<ComparisonArchive> {
        &self.archive
    }

    pub fn history(&self, side: Side) -> &SavedHistory {
        match side {
            Side::Before => &self.before,
            Side::After => &self.after,
        }
    }

    pub fn oom(&self, side: Side) -> &oom::Summary {
        match side {
            Side::Before => &self.oom[0],
            Side::After => &self.oom[1],
        }
    }

    pub fn same_endpoint(&self) -> bool {
        self.before.endpoint == self.after.endpoint
    }

    pub fn same_boot(&self) -> Option<bool> {
        self.before.same_boot(&self.after)
    }

    pub fn resource_scope_notice(&self) -> Option<&'static str> {
        if !self.same_endpoint() {
            return Some(
                "Different SSH endpoints · Core, interface, and disk readings are shown separately.",
            );
        }
        match self.same_boot() {
            Some(true) => None,
            Some(false) => Some(
                "Different Linux boots · Core, interface, and disk readings are shown separately.",
            ),
            None => Some(
                "Linux boot identity unavailable · Resource matches use the recorded identifiers.",
            ),
        }
    }

    fn peak_pairs(&self) -> BTreeMap<Key<'_>, [Option<Peak>; 2]> {
        let split_resources = !self.same_endpoint() || self.same_boot() == Some(false);
        let mut peaks = BTreeMap::<Key<'_>, [Option<Peak>; 2]>::new();
        for metric in HOST_METRICS {
            peaks.insert(
                Key {
                    metric,
                    identity: None,
                    source: None,
                },
                [None, None],
            );
        }
        for (index, (history, side)) in [(&self.before, Side::Before), (&self.after, Side::After)]
            .into_iter()
            .enumerate()
        {
            history.collect_peaks(&mut peaks, index, split_resources.then_some(side));
        }
        peaks
    }

    pub fn measurements(&self) -> Vec<Measurement> {
        let split_by_boot = self.same_endpoint() && self.same_boot() == Some(false);
        let histories = [&self.before, &self.after];
        let timestamps = histories.map(|history| {
            let mut slots = [history.sampled_at; HISTORY_SLOTS];
            for sample in &history.measured {
                slots[sample.number as usize] = sample.sampled_at;
            }
            slots
        });
        self.peak_pairs()
            .into_iter()
            .filter(|(_, peaks)| peaks.iter().any(Option::is_some))
            .map(|(key, [before, after])| Measurement {
                metric: key.metric,
                resource: key.identity.map(Identity::resource),
                source: key.source,
                split_by_boot,
                peaks: [
                    before.map(|peak| peak.report(timestamps[0][peak.number as usize])),
                    after.map(|peak| peak.report(timestamps[1][peak.number as usize])),
                ],
            })
            .collect()
    }

    pub fn headers(&self) -> [HistoryHeader; 2] {
        [&self.before, &self.after].map(|history| HistoryHeader {
            endpoint: history.endpoint_label(),
            sampled_at: history.sampled_at,
            stale: history.stale,
            measured_intervals: history.measured.len(),
            missing_intervals_within_span: history.missing_intervals(),
        })
    }

    pub fn series(&self, measurement: &Measurement) -> [[Option<u64>; HISTORY_SLOTS]; 2] {
        let mut result = [[None; HISTORY_SLOTS]; 2];
        for ((side, history), output) in [(Side::Before, &self.before), (Side::After, &self.after)]
            .into_iter()
            .zip(&mut result)
        {
            if measurement.source.is_none_or(|source| source == side) {
                for sample in &history.measured {
                    output[sample.number as usize] = measurement.reading(sample);
                }
            }
        }
        result
    }

    pub fn write(&self, output: impl Write, changes_only: bool) -> std::io::Result<()> {
        let before_times = self.before.local_sample_times();
        let after_times = self.after.local_sample_times();
        let measurements = self
            .peak_pairs()
            .into_iter()
            .filter_map(|(key, [before, after])| {
                let comparable =
                    |peak: Option<Peak>| peak.map(|peak| (peak.value, peak.measured_intervals));
                if changes_only && comparable(before) == comparable(after) {
                    return None;
                }
                Some(Row {
                    metric: key.metric,
                    unit: key.metric.unit(),
                    identity: key.identity.map(Identity::document),
                    source: key.source,
                    before: before
                        .map(|peak| peak.report(before_times[peak.number as usize].as_str())),
                    after: after
                        .map(|peak| peak.report(after_times[peak.number as usize].as_str())),
                    delta: before.zip(after).map(|(before, after)| {
                        (i128::from(after.value) - i128::from(before.value)).to_string()
                    }),
                })
            })
            .collect();
        let doc = Document {
            kind: "w11term-ssh-health-history-comparison",
            schema_version: 1,
            interval_seconds: HISTORY_INTERVAL.as_secs(),
            same_endpoint: self.same_endpoint(),
            same_boot: self.same_boot(),
            before_boot_id: self.before.boot_id.as_deref(),
            after_boot_id: self.after.boot_id.as_deref(),
            before: ComparedCoverage {
                sample: self.before.coverage(),
                oom: self.oom(Side::Before),
            },
            after: ComparedCoverage {
                sample: self.after.coverage(),
                oom: self.oom(Side::After),
            },
            measurements,
        };
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, &doc).map_err(std::io::Error::other)?;
        output.write_all(b"\n")?;
        output.flush()
    }
}

impl SavedHistory {
    fn missing_intervals(&self) -> usize {
        HISTORY_SLOTS - self.measured[0].number as usize - self.measured.len()
    }

    fn local_sample_times(&self) -> [String; HISTORY_SLOTS] {
        let mut times = std::array::from_fn(|_| String::new());
        for sample in &self.measured {
            times[sample.number as usize] = local_timestamp(sample.sampled_at);
        }
        times
    }

    fn coverage(&self) -> Coverage<'_> {
        let first = &self.measured[0];
        Coverage {
            endpoint: &self.endpoint,
            first_sampled_at: local_timestamp(first.sampled_at),
            sampled_at: local_timestamp(self.sampled_at),
            stale: self.stale,
            measured_intervals: self.measured.len(),
            missing_intervals_within_span: self.missing_intervals(),
        }
    }

    fn collect_peaks<'a>(
        &'a self,
        peaks: &mut BTreeMap<Key<'a>, [Option<Peak>; 2]>,
        index: usize,
        source: Option<Side>,
    ) {
        for sample in &self.measured {
            let mut observe = |metric, identity: Option<Identity<'a>>, value| {
                let key = Key {
                    metric,
                    identity,
                    source: identity.and(source),
                };
                let slot = &mut peaks.entry(key).or_default()[index];
                Peak::observe(slot, value, sample.number);
            };
            for (metric, value) in host_readings(sample) {
                observe(metric, None, value);
            }
            for (&id, &value) in &sample.cores {
                observe(Metric::CpuCore, Some(Identity::Core(id)), u64::from(value));
            }
            for (id, &(receive, transmit)) in &sample.network {
                let identity = Some(Identity::Interface(id));
                observe(Metric::NetworkReceive, identity, receive);
                observe(Metric::NetworkTransmit, identity, transmit);
            }
            // Byte rates can exist without comparable error and drop counters.
            for (id, counters) in &sample.packet_problem_peaks {
                for (metric, value) in packet_readings(counters) {
                    observe(metric, Some(Identity::Interface(id)), value);
                }
            }
            for (id, usage) in &sample.block {
                let identity = Some(Identity::Device(id));
                for metric in DISK_METRICS {
                    if let Some(value) = metric.disk_reading(usage) {
                        observe(metric, identity, value);
                    }
                }
            }
        }
    }
}

impl Peak {
    fn observe(peak: &mut Option<Self>, value: u64, number: u64) {
        let peak = peak.get_or_insert(Self {
            value,
            number,
            measured_intervals: 0,
        });
        peak.measured_intervals += 1;
        if value >= peak.value {
            peak.value = value;
            peak.number = number;
        }
    }

    fn report<T>(self, sampled_at: T) -> PeakReport<T> {
        PeakReport {
            value: self.value,
            seconds_before_latest_interval: (HISTORY_SLOTS as u64 - 1 - self.number)
                * HISTORY_INTERVAL.as_secs(),
            sampled_at,
            measured_intervals: self.measured_intervals,
        }
    }
}

impl Metric {
    pub fn group_and_label(self) -> (usize, &'static str) {
        match self {
            Self::TotalCpu => (0, "Total CPU"),
            Self::CpuCore => (0, "CPU"),
            Self::RamUsed => (1, "RAM used"),
            Self::SwapUsed => (1, "Swap used"),
            Self::SwapIn => (1, memory_activity::Metric::SwapIn.label()),
            Self::SwapOut => (1, memory_activity::Metric::SwapOut.label()),
            Self::MajorPageFaults => (1, memory_activity::Metric::MajorFaults.label()),
            Self::CpuSomeStall => (2, "CPU some"),
            Self::MemorySomeStall => (2, "Memory some"),
            Self::MemoryFullStall => (2, "Memory full"),
            Self::IoSomeStall => (2, "I/O some"),
            Self::IoFullStall => (2, "I/O full"),
            Self::NetworkReceive => (3, "RX"),
            Self::NetworkTransmit => (3, "TX"),
            Self::NetworkReceiveErrors => (3, "RX errors"),
            Self::NetworkReceiveDrops => (3, "RX drops"),
            Self::NetworkTransmitErrors => (3, "TX errors"),
            Self::NetworkTransmitDrops => (3, "TX drops"),
            Self::DiskBusy => (4, "Busy"),
            Self::DiskRead => (4, "Read"),
            Self::DiskWrite => (4, "Write"),
            Self::DiskReadWait => (4, "Read wait"),
            Self::DiskWriteWait => (4, "Write wait"),
            Self::DiskAverageQueue => (4, "Avg queue"),
        }
    }

    pub fn unit(self) -> Unit {
        match self {
            Self::TotalCpu | Self::CpuCore | Self::RamUsed | Self::SwapUsed | Self::DiskBusy => {
                Unit::Percent
            }
            Self::CpuSomeStall
            | Self::MemorySomeStall
            | Self::MemoryFullStall
            | Self::IoSomeStall
            | Self::IoFullStall => Unit::BasisPoints,
            Self::NetworkReceive | Self::NetworkTransmit | Self::DiskRead | Self::DiskWrite => {
                Unit::BytesPerSecond
            }
            Self::NetworkReceiveErrors
            | Self::NetworkReceiveDrops
            | Self::NetworkTransmitErrors
            | Self::NetworkTransmitDrops => Unit::Count,
            Self::DiskReadWait | Self::DiskWriteWait => Unit::Microseconds,
            Self::DiskAverageQueue => Unit::ThousandthsOfRequest,
            Self::SwapIn | Self::SwapOut => Unit::MillipagesPerSecond,
            Self::MajorPageFaults => Unit::MillifaultsPerSecond,
        }
    }

    fn disk_reading(self, usage: &BlockIoUsage) -> Option<u64> {
        match self {
            Self::DiskBusy => Some(u64::from(usage.busy_percent)),
            Self::DiskRead => Some(usage.read_bytes_per_second),
            Self::DiskWrite => Some(usage.write_bytes_per_second),
            Self::DiskReadWait => usage.timing.read_wait_micros,
            Self::DiskWriteWait => usage.timing.write_wait_micros,
            Self::DiskAverageQueue => usage.timing.average_queue_thousandths,
            _ => None,
        }
    }
}

impl Unit {
    pub fn format_value(self, value: u64, delta: bool) -> String {
        let suffix = if delta { " pp" } else { "%" };
        match self {
            Self::Percent => format!("{value}{suffix}"),
            Self::BasisPoints => format!("{}.{:02}{suffix}", value / 100, value % 100),
            Self::BytesPerSecond => format!("{}/s", bytes(value)),
            Self::Count => value.to_string(),
            Self::Microseconds => BlockIoTiming::format_wait(value),
            Self::ThousandthsOfRequest => BlockIoTiming::format_queue(value),
            Self::MillipagesPerSecond => memory_activity::Metric::SwapIn.format(value),
            Self::MillifaultsPerSecond => memory_activity::Metric::MajorFaults.format(value),
        }
    }
}

impl Measurement {
    fn reading(&self, sample: &Reading) -> Option<u64> {
        match (self.metric, &self.resource) {
            (Metric::CpuCore, Some(Resource::Core(id))) => {
                sample.cores.get(id).copied().map(u64::from)
            }
            (Metric::NetworkReceive, Some(Resource::Interface(id))) => {
                sample.network.get(id).map(|rates| rates.0)
            }
            (Metric::NetworkTransmit, Some(Resource::Interface(id))) => {
                sample.network.get(id).map(|rates| rates.1)
            }
            (metric, Some(Resource::Interface(id))) => {
                packet_readings(sample.packet_problem_peaks.get(id)?)
                    .into_iter()
                    .find_map(|(reading, value)| (reading == metric).then_some(value))
            }
            (metric, Some(Resource::Device(id))) => metric.disk_reading(sample.block.get(id)?),
            (metric, None) => host_readings(sample)
                .find_map(|(reading, value)| (reading == metric).then_some(value)),
            _ => None,
        }
    }
}

fn local_timestamp(time: DateTime<FixedOffset>) -> String {
    time.with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::AutoSi, false)
}

pub fn format_sample_time(time: DateTime<FixedOffset>) -> String {
    time.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_drilldowns_preserve_measured_zero_and_skip_reused_names() {
        let link = |index| InterfaceId {
            name: (&b"eth0"[..]).into(),
            index,
        };
        let sample = Reading {
            number: 23,
            sampled_at: DateTime::UNIX_EPOCH.fixed_offset(),
            total_cpu: None,
            cores: BTreeMap::new(),
            ram: None,
            swap: None,
            memory_activity: Default::default(),
            oom_kills_since_boot: None,
            oom_increase: None,
            pressure: [None; 5],
            network: BTreeMap::from([(link(1), (80, 0)), (link(2), (80, 0))]),
            packet_problem_peaks: BTreeMap::from([(
                link(2),
                PacketProblems {
                    receive_errors: 0,
                    receive_drops: 1,
                    transmit_errors: 2,
                    transmit_drops: 3,
                },
            )]),
            block: BTreeMap::new(),
        };
        for (metric, expected) in [
            (Metric::NetworkReceiveErrors, 0),
            (Metric::NetworkReceiveDrops, 1),
            (Metric::NetworkTransmitErrors, 2),
            (Metric::NetworkTransmitDrops, 3),
        ] {
            let row = |index| Measurement {
                metric,
                resource: Some(Resource::Interface(link(index))),
                source: None,
                split_by_boot: false,
                peaks: [None, None],
            };
            assert_eq!(row(1).reading(&sample), None);
            assert_eq!(row(2).reading(&sample), Some(expected));
            assert_eq!(json!(metric.unit()), "count");
            assert_eq!(
                metric.unit().format_value(expected, true),
                expected.to_string()
            );
        }
    }
}
