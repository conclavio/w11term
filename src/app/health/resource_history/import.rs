use super::*;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::path::Path;
use w11term::{
    diagnostic_text::ssh_endpoint,
    ssh::health::saved::{HISTORY_KIND, display, read_history},
};

pub(super) struct Opened {
    pub(super) endpoint: String,
    pub(super) sampled_at: DateTime<FixedOffset>,
    pub(super) stale: bool,
    pub(super) window: Window,
}

#[derive(Deserialize)]
struct Document {
    kind: String,
    schema_version: u8,
    endpoint: Endpoint,
    sampled_at: String,
    stale: bool,
    bucket_seconds: u64,
    buckets: Vec<Bucket>,
}

#[derive(Deserialize)]
struct Endpoint {
    host: String,
    user: String,
    port: u16,
}

#[derive(Deserialize)]
struct Bucket {
    seconds_before_latest_interval: u64,
    last_sampled_at: Option<String>,
    peaks: Option<Peaks>,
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
}

impl Opened {
    pub(super) fn open(path: &Path) -> Result<Self> {
        Self::parse(&read_history(path)?)
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        let doc: Document =
            serde_json::from_slice(bytes).context("Reading SSH Health history JSON")?;
        ensure!(
            doc.kind == HISTORY_KIND,
            "Choose an exported SSH Health history"
        );
        ensure!(
            doc.schema_version == REPORT_VERSION,
            "Unsupported SSH Health history version"
        );
        ensure!(
            doc.bucket_seconds == POLL.as_secs() && doc.buckets.len() == SLOTS,
            "Invalid SSH Health history intervals"
        );
        let sampled_at = timestamp(&doc.sampled_at)?;
        let mut measured = Vec::with_capacity(SLOTS);
        let latest = SLOTS as u64 - 1;
        for (number, bucket) in doc.buckets.into_iter().enumerate() {
            let number = number as u64;
            ensure!(
                bucket.seconds_before_latest_interval == (latest - number) * doc.bucket_seconds,
                "Unexpected SSH Health interval order"
            );
            match (bucket.last_sampled_at, bucket.peaks) {
                (Some(sample), Some(peaks)) => {
                    measured.push(Arc::new(peaks.slot(number, timestamp(&sample)?)?))
                }
                (None, None) => (),
                _ => anyhow::bail!("A recorded SSH Health interval requires a timestamp and peaks"),
            }
        }
        ensure!(
            measured.last().is_some_and(
                |slot| slot.number == latest && slot.last_sampled_at == Some(sampled_at)
            ),
            "Latest SSH Health interval does not match the sample time"
        );
        let endpoint = ssh_endpoint(
            &display(&doc.endpoint.user),
            &display(&doc.endpoint.host),
            doc.endpoint.port,
        );
        Ok(Self {
            endpoint,
            sampled_at,
            stale: doc.stale,
            window: Window {
                latest,
                measured: measured.into(),
            },
        })
    }
}

impl Peaks {
    fn slot(self, number: u64, sampled_at: DateTime<FixedOffset>) -> Result<Slot> {
        ensure!(
            self.network.interfaces.len() <= MAX_INTERFACES
                && self.block_io.devices.len() <= MAX_BLOCK_DEVICES,
            "SSH Health interval contains too many measurements"
        );
        ensure!(
            self.pressure.window_seconds == 10,
            "Invalid pressure average interval"
        );
        let mut pressure = [None; pressure::METRICS.len()];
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
        let network = unique(self.network.interfaces.into_iter().map(|link| {
            let name = name_bytes(link.name, link.name_bytes_base64, 15)?;
            let id = network::InterfaceId {
                name: name.into(),
                index: link.ifindex,
            };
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
            let id = disk::Device {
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
                },
            ))
        }))?;
        Ok(Slot {
            number,
            last_sampled_at: Some(sampled_at),
            total: self.cpu.total_percent.map(percent).transpose()?,
            cores,
            memory: MemoryUsage {
                ram: self.memory.ram_used_percent.map(percent).transpose()?,
                swap: self.memory.swap_used_percent.map(percent).transpose()?,
            },
            pressure,
            network,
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
