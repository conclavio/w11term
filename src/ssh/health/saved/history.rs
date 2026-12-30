use super::{Endpoint, HISTORY_KIND, display, read_history};
use crate::{
    diagnostic_text::ssh_endpoint,
    ssh::health::{
        BlockIoTiming, BlockIoUsage, HISTORY_INTERVAL, HISTORY_SLOTS, MAX_BLOCK_DEVICES, MAX_CPUS,
        MAX_INTERFACES, OomIncrease, PacketProblems, Snapshot, memory_activity,
    },
};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, num::NonZeroU64, path::Path, sync::Arc};

mod archive;
mod compare;
pub mod oom;
pub mod oom_bundle;
pub(super) use archive::{ARCHIVE_FILE_LIMIT, ARCHIVE_KIND};
pub use archive::{ComparisonArchive, RECENT_HISTORY_NAME, TIMED_RECORDING_NAME};
pub use compare::{
    Budgets, CheckReport, Comparison, DEFAULT_MIN_SAMPLES, DiskBudgets, DiskCheck, DiskPeakBudget,
    DiskPeakMetric, HistoryHeader, Measurement, MeasurementCheck, MemoryCheck, MemoryPeakBudget,
    Metric, PeakBudget, PeakMetric, PeakReport, RESOURCE_GROUPS, Resource, Side, Unit,
    format_sample_time, parse_disk_limit, parse_thousandths,
};

pub const HISTORY_VERSION: u8 = 1;
pub const HISTORY_FILE_LIMIT: u64 = super::HISTORY_BYTES;

pub struct SavedHistory {
    endpoint: Endpoint,
    pub sampled_at: DateTime<FixedOffset>,
    pub stale: bool,
    pub boot_id: Option<Arc<str>>,
    pub measured: Vec<Reading>,
}

pub struct Reading {
    pub number: u64,
    pub sampled_at: DateTime<FixedOffset>,
    pub total_cpu: Option<u8>,
    pub cores: BTreeMap<u32, u8>,
    pub ram: Option<u8>,
    pub swap: Option<u8>,
    pub memory_activity: memory_activity::Rates,
    pub oom_kills_since_boot: Option<u64>,
    pub oom_increase: Option<OomIncrease>,
    pub pressure: [Option<u16>; 5],
    pub network: BTreeMap<InterfaceId, (u64, u64)>,
    /// Largest individual increase for each counter in the interval.
    /// Missing keys have no comparable samples. Measured zeros are retained.
    pub packet_problem_peaks: BTreeMap<InterfaceId, PacketProblems>,
    pub block: BTreeMap<DeviceId, BlockIoUsage>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct InterfaceId {
    pub name: Arc<[u8]>,
    pub index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeviceId {
    pub number: (u32, u32),
    pub sequence: u64,
    pub name: Vec<u8>,
}

impl DeviceId {
    pub fn exists(&self, snapshot: &Snapshot) -> bool {
        snapshot.block_io.as_ref().is_some_and(|sample| {
            sample.readings(None).any(|reading| {
                reading.identifier == self.number
                    && reading.sequence == self.sequence
                    && reading.name == self.name.as_slice()
            })
        })
    }
}

#[derive(Deserialize)]
struct Document {
    kind: String,
    schema_version: u8,
    endpoint: Endpoint,
    sampled_at: String,
    stale: bool,
    boot_id: Option<String>,
    bucket_seconds: u64,
    buckets: Vec<Bucket>,
}

#[derive(Deserialize)]
struct Bucket {
    seconds_before_latest_interval: u64,
    last_sampled_at: Option<String>,
    peaks: Option<Peaks>,
    oom_kills_since_boot: Option<u64>,
    oom_increase: Option<SavedOomIncrease>,
}

#[derive(Deserialize, Serialize)]
pub struct SavedOomIncrease {
    pub kills: NonZeroU64,
    pub from: String,
    pub observed_at: String,
}

impl From<OomIncrease> for SavedOomIncrease {
    fn from(increase: OomIncrease) -> Self {
        let format =
            |time: DateTime<FixedOffset>| time.to_rfc3339_opts(SecondsFormat::Millis, false);
        Self {
            kills: increase.kills,
            from: format(increase.from),
            observed_at: format(increase.observed_at),
        }
    }
}

#[derive(Deserialize)]
struct Peaks {
    cpu: Cpu,
    memory: MemoryPeaks,
    pressure: Pressure,
    network: Network,
    block_io: BlockIo,
}

#[derive(Deserialize)]
struct Cpu {
    total_percent: Option<u8>,
    logical_cpus: Vec<Core>,
}

#[derive(Deserialize)]
struct Core {
    id: u32,
    percent: u8,
}

#[derive(Deserialize)]
struct MemoryPeaks {
    ram_used_percent: Option<u8>,
    swap_used_percent: Option<u8>,
    #[serde(default)]
    activity: memory_activity::Rates,
}

#[derive(Deserialize)]
struct Pressure {
    window_seconds: u64,
    cpu_some_percent: Option<f64>,
    memory_some_percent: Option<f64>,
    memory_full_percent: Option<f64>,
    io_some_percent: Option<f64>,
    io_full_percent: Option<f64>,
}

#[derive(Deserialize)]
struct Network {
    interfaces: Vec<Interface>,
}

#[derive(Deserialize)]
struct Interface {
    name: String,
    name_bytes_base64: Option<String>,
    ifindex: u32,
    receive_bytes_per_second: u64,
    transmit_bytes_per_second: u64,
    packet_problem_peaks: Option<PacketProblems>,
}

#[derive(Deserialize)]
struct BlockIo {
    devices: Vec<Device>,
}

#[derive(Deserialize)]
struct Device {
    name: String,
    name_bytes_base64: Option<String>,
    device_number: String,
    device_sequence: u64,
    busy_percent: u8,
    read_bytes_per_second: u64,
    write_bytes_per_second: u64,
    timing: Option<BlockIoTiming>,
}

impl SavedHistory {
    pub fn open(path: &Path) -> Result<Self> {
        Self::parse(&read_history(path)?)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() as u64 <= HISTORY_FILE_LIMIT,
            "SSH Health history exceeds 17 MiB"
        );
        let doc: Document =
            serde_json::from_slice(bytes).context("Reading SSH Health history JSON")?;
        ensure!(
            doc.kind == HISTORY_KIND,
            "Choose an exported SSH Health history"
        );
        ensure!(
            doc.schema_version == HISTORY_VERSION,
            "Unsupported SSH Health history version"
        );
        ensure!(
            doc.bucket_seconds == HISTORY_INTERVAL.as_secs() && doc.buckets.len() == HISTORY_SLOTS,
            "Invalid SSH Health history intervals"
        );
        ensure!(
            doc.boot_id
                .as_deref()
                .is_none_or(crate::linux_boot::valid_boot_id),
            "Invalid Linux boot ID in SSH Health history"
        );
        let sampled_at = timestamp(&doc.sampled_at)?;
        let mut measured = Vec::with_capacity(HISTORY_SLOTS);
        let latest = HISTORY_SLOTS as u64 - 1;
        for (number, bucket) in doc.buckets.into_iter().enumerate() {
            let number = number as u64;
            ensure!(
                bucket.seconds_before_latest_interval == (latest - number) * doc.bucket_seconds,
                "Unexpected SSH Health interval order"
            );
            match (bucket.last_sampled_at, bucket.peaks) {
                (Some(sample), Some(peaks)) => {
                    let sampled_at = timestamp(&sample)?;
                    let mut reading = peaks.reading(number, sampled_at)?;
                    reading.oom_kills_since_boot = bucket.oom_kills_since_boot;
                    if let Some(saved) = bucket.oom_increase {
                        let increase = OomIncrease {
                            kills: saved.kills,
                            from: timestamp(&saved.from)?,
                            observed_at: timestamp(&saved.observed_at)?,
                        };
                        ensure!(
                            doc.boot_id.is_some() && increase.range().is_some(),
                            "Invalid OOM increase in SSH Health history"
                        );
                        reading.oom_increase = Some(increase);
                    }
                    measured.push(reading);
                }
                (None, None)
                    if bucket.oom_increase.is_none() && bucket.oom_kills_since_boot.is_none() => {}
                _ => anyhow::bail!("A recorded SSH Health interval requires a timestamp and peaks"),
            }
        }
        ensure!(
            measured
                .last()
                .is_some_and(|slot| slot.number == latest && slot.sampled_at == sampled_at),
            "Latest SSH Health interval does not match the sample time"
        );
        Ok(Self {
            endpoint: doc.endpoint,
            sampled_at,
            stale: doc.stale,
            boot_id: doc.boot_id.map(Arc::from),
            measured,
        })
    }

    pub fn endpoint_label(&self) -> String {
        ssh_endpoint(
            &display(&self.endpoint.user),
            &display(&self.endpoint.host),
            self.endpoint.port,
        )
    }

    pub fn endpoint_parts(&self) -> (&str, &str, u16) {
        (&self.endpoint.host, &self.endpoint.user, self.endpoint.port)
    }

    fn same_boot(&self, other: &Self) -> Option<bool> {
        self.boot_id
            .as_ref()
            .zip(other.boot_id.as_ref())
            .map(|(before, after)| before == after)
    }
}

impl Peaks {
    fn reading(self, number: u64, sampled_at: DateTime<FixedOffset>) -> Result<Reading> {
        ensure!(
            self.network.interfaces.len() <= MAX_INTERFACES
                && self.block_io.devices.len() <= MAX_BLOCK_DEVICES
                && self.cpu.logical_cpus.len() <= MAX_CPUS,
            "SSH Health interval contains too many measurements"
        );
        ensure!(
            self.pressure.window_seconds == 10,
            "Invalid pressure average interval"
        );
        let mut pressure = [None; 5];
        for (peak, value) in pressure.iter_mut().zip([
            self.pressure.cpu_some_percent,
            self.pressure.memory_some_percent,
            self.pressure.memory_full_percent,
            self.pressure.io_some_percent,
            self.pressure.io_full_percent,
        ]) {
            if let Some(value) = value {
                ensure!(
                    (0.0..=100.0).contains(&value),
                    "Pressure percentage outside 0–100%"
                );
                *peak = Some((value * 100.0).round() as u16);
            }
        }
        let cores = unique(
            self.cpu
                .logical_cpus
                .into_iter()
                .map(|core| Ok((core.id, percent(core.percent)?))),
        )?;
        let mut packet_problem_peaks = BTreeMap::new();
        let network = unique(self.network.interfaces.into_iter().map(|link| {
            let name = name_bytes(link.name, link.name_bytes_base64, 15)?;
            let id = InterfaceId {
                name: name.into(),
                index: link.ifindex,
            };
            if let Some(peaks) = link.packet_problem_peaks {
                packet_problem_peaks.insert(id.clone(), peaks);
            }
            Ok((
                id,
                (
                    link.receive_bytes_per_second,
                    link.transmit_bytes_per_second,
                ),
            ))
        }))?;
        let block = unique(self.block_io.devices.into_iter().map(|device| {
            let (major, minor) = device
                .device_number
                .split_once(':')
                .context("Missing block device major or minor number")?;
            let id = DeviceId {
                number: (
                    major.parse().context("Invalid block device major number")?,
                    minor.parse().context("Invalid block device minor number")?,
                ),
                sequence: device.device_sequence,
                name: name_bytes(device.name, device.name_bytes_base64, 63)?,
            };
            Ok((
                id,
                BlockIoUsage {
                    busy_percent: percent(device.busy_percent)?,
                    read_bytes_per_second: device.read_bytes_per_second,
                    write_bytes_per_second: device.write_bytes_per_second,
                    timing: device.timing.unwrap_or_default(),
                },
            ))
        }))?;
        Ok(Reading {
            number,
            sampled_at,
            total_cpu: self.cpu.total_percent.map(percent).transpose()?,
            cores,
            ram: self.memory.ram_used_percent.map(percent).transpose()?,
            swap: self.memory.swap_used_percent.map(percent).transpose()?,
            memory_activity: self.memory.activity,
            oom_kills_since_boot: None,
            oom_increase: None,
            pressure,
            network,
            packet_problem_peaks,
            block,
        })
    }
}

fn unique<K: Ord, V>(rows: impl IntoIterator<Item = Result<(K, V)>>) -> Result<BTreeMap<K, V>> {
    let mut map = BTreeMap::new();
    for entry in rows {
        let (id, value) = entry?;
        ensure!(
            map.insert(id, value).is_none(),
            "Duplicate SSH Health measurement identity"
        );
    }
    Ok(map)
}

fn percent(value: u8) -> Result<u8> {
    ensure!(value <= 100, "SSH Health percentage outside 0–100%");
    Ok(value)
}

fn name_bytes(name: String, encoded: Option<String>, limit: usize) -> Result<Vec<u8>> {
    let name = if let Some(encoded) = encoded {
        ensure!(
            encoded.len() <= limit.div_ceil(3) * 4,
            "Encoded device name is too long"
        );
        STANDARD
            .decode(encoded)
            .context("Invalid encoded device name")?
    } else {
        name.into_bytes()
    };
    ensure!(
        (1..=limit).contains(&name.len()),
        "Invalid device name length"
    );
    Ok(name)
}

fn timestamp(text: &str) -> Result<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(text).context("Invalid SSH Health history timestamp")
}
