use super::{DeviceId, Endpoint, InterfaceId, Reading, SavedHistory};
use crate::ssh::health::{HISTORY_INTERVAL, HISTORY_SLOTS};
use anyhow::{Context, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufWriter, Write},
    path::Path,
};

mod check;
pub use check::{CheckReport, DEFAULT_MIN_SAMPLES, PeakBudget, PeakMetric};

pub struct Comparison {
    before: SavedHistory,
    after: SavedHistory,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum Metric {
    TotalCpu,
    CpuCore,
    RamUsed,
    SwapUsed,
    CpuSomeStall,
    MemorySomeStall,
    MemoryFullStall,
    IoSomeStall,
    IoFullStall,
    NetworkReceive,
    NetworkTransmit,
    DiskBusy,
    DiskRead,
    DiskWrite,
}

const HOST_METRICS: [Metric; 8] = [
    Metric::TotalCpu,
    Metric::RamUsed,
    Metric::SwapUsed,
    Metric::CpuSomeStall,
    Metric::MemorySomeStall,
    Metric::MemoryFullStall,
    Metric::IoSomeStall,
    Metric::IoFullStall,
];

fn host_readings(sample: &Reading) -> impl Iterator<Item = (Metric, u64)> {
    let totals = [sample.total_cpu, sample.ram, sample.swap].map(|reading| reading.map(u64::from));
    let pressure = sample.pressure.map(|reading| reading.map(u64::from));
    HOST_METRICS
        .into_iter()
        .zip(totals.into_iter().chain(pressure))
        .filter_map(|(metric, value)| value.map(|value| (metric, value)))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Identity<'a> {
    Core(u32),
    Interface(&'a InterfaceId),
    Device(&'a DeviceId),
}

impl Identity<'_> {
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
enum Side {
    Before,
    After,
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
struct PeakReport<T> {
    value: u64,
    seconds_before_latest_interval: u64,
    sampled_at: T,
    measured_intervals: usize,
}

#[derive(Serialize)]
struct Row<'a> {
    metric: Metric,
    unit: &'static str,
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
struct Document<'a> {
    kind: &'static str,
    schema_version: u8,
    interval_seconds: u64,
    same_endpoint: bool,
    before: Coverage<'a>,
    after: Coverage<'a>,
    measurements: Vec<Row<'a>>,
}

impl Comparison {
    pub fn open(before: &Path, after: &Path) -> Result<Self> {
        Ok(Self {
            before: SavedHistory::open(before).context("Reading the before history")?,
            after: SavedHistory::open(after).context("Reading the after history")?,
        })
    }

    pub fn write(&self, output: impl Write, changes_only: bool) -> std::io::Result<()> {
        let same_endpoint = self.before.endpoint == self.after.endpoint;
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
            history.collect_peaks(&mut peaks, index, (!same_endpoint).then_some(side));
        }
        let before_times = self.before.local_sample_times();
        let after_times = self.after.local_sample_times();
        let measurements = peaks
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
            same_endpoint,
            before: self.before.coverage(),
            after: self.after.coverage(),
            measurements,
        };
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, &doc).map_err(std::io::Error::other)?;
        output.write_all(b"\n")?;
        output.flush()
    }
}

impl SavedHistory {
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
            missing_intervals_within_span: HISTORY_SLOTS
                - first.number as usize
                - self.measured.len(),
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
            for (id, usage) in &sample.block {
                let identity = Some(Identity::Device(id));
                observe(Metric::DiskBusy, identity, u64::from(usage.busy_percent));
                observe(Metric::DiskRead, identity, usage.read_bytes_per_second);
                observe(Metric::DiskWrite, identity, usage.write_bytes_per_second);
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
    fn unit(self) -> &'static str {
        match self {
            Self::TotalCpu | Self::CpuCore | Self::RamUsed | Self::SwapUsed | Self::DiskBusy => {
                "percent"
            }
            Self::CpuSomeStall
            | Self::MemorySomeStall
            | Self::MemoryFullStall
            | Self::IoSomeStall
            | Self::IoFullStall => "basis_points",
            Self::NetworkReceive | Self::NetworkTransmit | Self::DiskRead | Self::DiskWrite => {
                "bytes_per_second"
            }
        }
    }
}

fn local_timestamp(time: DateTime<FixedOffset>) -> String {
    time.with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::AutoSi, false)
}
