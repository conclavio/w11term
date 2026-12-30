use super::{BlockIoTiming, FilesystemScan, Inodes, Report};
use crate::diagnostic_history::Kind;
use crate::diagnostic_text::{bytes, safe_text, ssh_endpoint};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path, sync::Arc};

mod archive;
pub use archive::Archive;
mod check;
pub use check::{Budget, Metric, Outcome, Report as CheckReport};
mod compare;
pub mod docker_usage;
pub mod history;
mod markdown;
mod process_faults;
mod process_storage;
pub use super::process_io::StorageDirection;

const KIND: &str = "w11term-ssh-health";
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const ARCHIVE_BYTES: u64 = 17 * 1024 * 1024;
const HISTORY_BYTES: u64 = 17 * 1024 * 1024;

#[derive(Deserialize)]
struct Marker {
    kind: Option<String>,
    schema_version: Option<u32>,
}

#[derive(Deserialize)]
struct Snapshot {
    endpoint: Endpoint,
    sampled_at: String,
    previous_sampled_at: Option<String>,
    stale: bool,
    uptime_seconds: u64,
    load_average: Load,
    cpu: Cpu,
    memory: Memory,
    pressure: Pressure,
    mounts: Vec<Mount>,
    mount_coverage: Option<FilesystemScan>,
    capacity_coverage: Option<FilesystemScan>,
    block_io: Option<Collection<Disk>>,
    network: Option<Network>,
    processes: Processes,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Endpoint {
    user: String,
    host: String,
    port: u16,
}

#[derive(Deserialize)]
struct Load {
    one_minute: f64,
    five_minutes: f64,
    fifteen_minutes: f64,
}

#[derive(Deserialize)]
struct Cpu {
    total_percent: Option<u8>,
    logical_cpus: Vec<Core>,
}

#[derive(Deserialize)]
struct Core {
    id: u32,
    percent: Option<u8>,
}

#[derive(Deserialize)]
struct Memory {
    total_bytes: u64,
    used_bytes: u64,
    available_bytes: u64,
    free_bytes: u64,
    cache_bytes: u64,
    buffers_bytes: u64,
    in_use_excluding_cache_bytes: u64,
    swap_total_bytes: u64,
    swap_free_bytes: u64,
    oom_kills_since_boot: Option<u64>,
    oom_kills_since_previous_sample: Option<u64>,
    #[serde(default)]
    activity: super::memory_activity::Rates,
}

#[derive(Deserialize)]
struct Pressure {
    windows_seconds: [u32; 3],
    cpu_some_percent: Option<[f64; 3]>,
    memory_some_percent: Option<[f64; 3]>,
    memory_full_percent: Option<[f64; 3]>,
    io_some_percent: Option<[f64; 3]>,
    io_full_percent: Option<[f64; 3]>,
}

#[derive(Deserialize)]
struct Mount {
    path: String,
    path_bytes_base64: Option<String>,
    filesystem: String,
    device_number: Option<String>,
    space: Option<Space>,
    #[serde(default, deserialize_with = "inode_counts")]
    inodes: Option<Inodes>,
}

fn inode_counts<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Inodes>, D::Error> {
    #[derive(Deserialize)]
    struct Counts {
        total: u64,
        free: u64,
    }
    Ok(Option::<Counts>::deserialize(deserializer)?.and_then(|v| Inodes::new(v.total, v.free)))
}

#[derive(Deserialize)]
struct Space {
    total_bytes: u64,
    available_bytes: u64,
}

#[derive(Deserialize)]
struct Collection<T> {
    partial: bool,
    devices: Vec<T>,
}

#[derive(Deserialize)]
struct Disk {
    name: String,
    name_bytes_base64: Option<String>,
    device_number: String,
    in_flight: u32,
    interval: Option<DiskInterval>,
}

#[derive(Deserialize)]
struct DiskInterval {
    read_bytes_per_second: u64,
    write_bytes_per_second: u64,
    busy_percent: u8,
    timing: Option<BlockIoTiming>,
}

#[derive(Deserialize)]
struct Network {
    partial: bool,
    interfaces: Vec<Interface>,
}

#[derive(Deserialize)]
struct Interface {
    name: String,
    name_bytes_base64: Option<String>,
    receive_bytes_per_second: Option<u64>,
    transmit_bytes_per_second: Option<u64>,
    packet_problems: Packets,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Packets {
    Unavailable,
    Measuring,
    Counted {
        receive_errors: u64,
        receive_drops: u64,
        transmit_errors: u64,
        transmit_drops: u64,
    },
}

#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Processes {
    NotRequested,
    Unavailable,
    Complete(ProcessRows),
    Partial(ProcessRows),
}

#[derive(Deserialize)]
struct ProcessRows {
    entries: Vec<Process>,
    // The existing field describes the same baseline scan used for major faults.
    #[serde(rename = "cpu_baseline_partial")]
    baseline_partial: Option<bool>,
    storage_io: Option<ProcessStorage>,
}

#[derive(Deserialize)]
struct ProcessStorage {
    readable_processes: usize,
    interval_seconds: Option<f64>,
    baseline_partial: Option<bool>,
}

#[derive(Clone, Copy, Deserialize)]
struct ProcessStorageRates {
    read_bytes_per_second: u64,
    write_bytes_per_second: u64,
}

impl Processes {
    fn sample(&self) -> Option<(&ProcessRows, bool)> {
        match self {
            Self::Complete(sample) => Some((sample, false)),
            Self::Partial(sample) => Some((sample, true)),
            Self::NotRequested | Self::Unavailable => None,
        }
    }
}

#[derive(Deserialize)]
struct Process {
    pid: u32,
    name: String,
    resident_bytes: u64,
    cpu_tenths_percent: Option<u64>,
    major_millifaults_per_second: Option<u64>,
    storage_io: Option<ProcessStorageRates>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MeasuredValue {
    value: u64,
    lower_bound: bool,
}

pub struct Document {
    pub header: Header,
    pub after: Option<ComparisonHeader>,
    pub sections: Vec<Section>,
    pub archive: Option<Arc<Archive>>,
}

pub struct Header {
    pub endpoint: String,
    pub sampled_at: String,
    pub previous_sampled_at: Option<String>,
    pub stale: bool,
    pub host_summary: String,
}

pub struct ComparisonHeader {
    pub header: Header,
    pub same_endpoint: bool,
}

pub struct Section {
    pub title: &'static str,
    pub summary: String,
    pub rows: Arc<[(String, String)]>,
    pub changes: Option<Changes>,
}

pub struct Changes {
    pub summary: bool,
    pub rows: Arc<[usize]>,
}

impl Changes {
    pub fn any(&self) -> bool {
        self.summary || !self.rows.is_empty()
    }
}

impl Section {
    fn new(
        title: &'static str,
        summary: impl Into<String>,
        rows: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        Self {
            title,
            summary: summary.into(),
            rows: rows.into_iter().collect(),
            changes: None,
        }
    }
}

pub const HISTORY_KIND: &str = "w11term-ssh-health-history";

pub fn artifact_kind(path: &Path) -> Option<Kind> {
    use super::group::comparison::{CHECK_KIND, CHECK_MAX_BYTES};
    use super::group::rollout_setup;
    use super::group::watch::evidence;
    let data = read_bounded(
        path,
        evidence::comparison::ARCHIVE_MAX_BYTES.max(docker_usage::MAX_RECORDING_ARCHIVE_BYTES),
        "Saved SSH Health diagnostic is too large",
    )
    .ok()?;
    let size = data.len() as u64;
    let marker = serde_json::from_slice::<Marker>(&data).ok()?;
    if marker.kind.as_deref() == Some(evidence::comparison::ARCHIVE_KIND) {
        return (size <= evidence::comparison::ARCHIVE_MAX_BYTES)
            .then_some(Kind::GroupHealthWatchComparison);
    }
    if marker.kind.as_deref() == Some(CHECK_KIND) {
        return (size <= CHECK_MAX_BYTES).then_some(Kind::GroupHealthCheck);
    }
    if marker.kind.as_deref() == Some(evidence::KIND) {
        return (size <= evidence::MAX_BYTES).then_some(Kind::GroupHealthWatch);
    }
    if marker.kind.as_deref() == Some(docker_usage::RECORDING_KIND) {
        return (size <= docker_usage::MAX_RECORDING_BYTES).then_some(Kind::DockerUsageRecording);
    }
    if marker.kind.as_deref() == Some(docker_usage::RECORDING_ARCHIVE_KIND) {
        return (size <= docker_usage::MAX_RECORDING_ARCHIVE_BYTES)
            .then_some(Kind::DockerUsageRecordingArchive);
    }
    if size > history::ARCHIVE_FILE_LIMIT {
        return None;
    }
    match marker.kind.as_deref() {
        Some(KIND) if size <= ARCHIVE_BYTES => Some(Kind::HealthSnapshot),
        Some(docker_usage::KIND) => Some(Kind::DockerUsageSnapshot),
        Some(docker_usage::ARCHIVE_KIND) => Some(Kind::DockerUsageArchive),
        Some(super::group::report::KIND) if size <= super::group::report::MAX_BYTES => {
            Some(Kind::GroupHealthReport)
        }
        Some(rollout_setup::KIND) if size <= rollout_setup::MAX_BYTES => {
            Some(Kind::GroupHealthRolloutSetup)
        }
        Some(archive::KIND) if size <= ARCHIVE_BYTES => Some(Kind::HealthComparison),
        Some(HISTORY_KIND) if size <= HISTORY_BYTES => Some(Kind::HealthHistory),
        Some(history::ARCHIVE_KIND) => Some(Kind::HealthHistoryComparison),
        Some(super::process_handles::saved::KIND) => Some(Kind::HealthProcessHandles),
        Some(super::process_memory::report::KIND)
            if size <= super::process_memory::report::MAX_BYTES =>
        {
            Some(Kind::HealthProcessMemory)
        }
        Some(super::process_memory::history::KIND)
            if size <= super::process_memory::history::MAX_BYTES =>
        {
            Some(Kind::HealthProcessMemoryHistory)
        }
        Some(super::process_memory::history::comparison::ARCHIVE_KIND)
            if size <= super::process_memory::history::comparison::ARCHIVE_MAX_BYTES =>
        {
            Some(Kind::HealthProcessMemoryHistoryComparison)
        }
        Some(super::process_memory::comparison::ARCHIVE_KIND)
            if size <= super::process_memory::comparison::ARCHIVE_MAX_BYTES =>
        {
            Some(Kind::HealthProcessMemoryComparison)
        }
        Some(super::process_io::history::KIND) if size <= super::process_io::history::MAX_BYTES => {
            Some(Kind::HealthProcessStorageHistory)
        }
        Some(super::process_io::history::ARCHIVE_KIND)
            if size <= super::process_io::history::ARCHIVE_MAX_BYTES =>
        {
            Some(Kind::HealthProcessStorageComparison)
        }
        _ => None,
    }
}

pub fn read_history(path: &Path) -> Result<Vec<u8>> {
    read_bounded(path, HISTORY_BYTES, "SSH Health history exceeds 17 MiB")
}

pub(super) fn read_bounded(path: &Path, max: u64, too_large: &str) -> Result<Vec<u8>> {
    let metadata = path
        .metadata()
        .context("Reading the SSH Health file information")?;
    ensure!(metadata.is_file(), "Choose a local SSH Health file");
    ensure!(metadata.len() <= max, "{too_large}");
    let mut data = Vec::new();
    File::open(path)
        .context("Opening the SSH Health file")?
        .take(max + 1)
        .read_to_end(&mut data)
        .context("Reading the SSH Health file")?;
    ensure!(data.len() as u64 <= max, "{too_large}");
    Ok(data)
}

impl Document {
    pub fn open(path: &Path) -> Result<Self> {
        Self::parse(&read_snapshot(path)?)
    }

    fn parse(data: &[u8]) -> Result<Self> {
        Snapshot::parse(data)?.document()
    }

    pub fn compare(before: &Path, after: &Path) -> Result<Self> {
        Archive::from_files(before, after)?.document()
    }

    pub fn compare_with_live(before: &Path, report: &Report) -> Result<Self> {
        Archive::from_live(before, &report.document())?.document()
    }

    pub fn open_archive(path: &Path) -> Result<Self> {
        Archive::open(path)?.document()
    }
}

fn read_snapshot(path: &Path) -> Result<Vec<u8>> {
    read_bounded(path, MAX_BYTES, "SSH Health snapshot exceeds 8 MiB")
}

impl Snapshot {
    fn parse(data: &[u8]) -> Result<Self> {
        let marker: Marker = serde_json::from_slice(data).context("Invalid SSH Health snapshot")?;
        ensure!(
            marker.kind.as_deref() == Some(KIND),
            "Choose an exported SSH Health snapshot"
        );
        let version = marker
            .schema_version
            .context("Missing SSH Health snapshot version")?;
        ensure!(
            version == 1,
            "Unsupported SSH Health snapshot version {version}"
        );
        let snapshot: Snapshot =
            serde_json::from_slice(data).context("Invalid SSH Health snapshot")?;
        ensure!(
            snapshot.cpu.logical_cpus.len() <= 4096
                && snapshot.mounts.len() <= 2048
                && snapshot
                    .block_io
                    .as_ref()
                    .is_none_or(|disk| disk.devices.len() <= 512)
                && snapshot
                    .network
                    .as_ref()
                    .is_none_or(|network| network.interfaces.len() <= 512)
                && snapshot
                    .processes
                    .sample()
                    .is_none_or(|(sample, _)| sample.entries.len() <= 4096),
            "SSH Health snapshot contains too many readings"
        );
        if let Some((sample, _)) = snapshot.processes.sample() {
            process_storage::validate(sample)?;
        }
        Ok(snapshot)
    }
}

impl Snapshot {
    fn document(&self) -> Result<Document> {
        let mut sections = vec![
            self.cpu(),
            self.memory(),
            self.pressure(),
            self.mounts(),
            self.disks(),
            self.network(),
            self.processes(),
        ];
        sections.extend(process_faults::section(&self.processes));
        sections.extend(process_storage::section(&self.processes));
        Ok(Document {
            header: self.header()?,
            after: None,
            archive: None,
            sections,
        })
    }

    fn header(&self) -> Result<Header> {
        let stamp = |text: &str| {
            DateTime::parse_from_rfc3339(text)
                .map(|time| {
                    time.with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M:%S %:z")
                        .to_string()
                })
                .context("Invalid SSH Health sample timestamp")
        };
        let seconds = self.uptime_seconds;
        let host_summary = format!(
            "Uptime {}d {:02}h {:02}m · Load {:.2} / {:.2} / {:.2}",
            seconds / 86_400,
            seconds / 3600 % 24,
            seconds / 60 % 60,
            self.load_average.one_minute,
            self.load_average.five_minutes,
            self.load_average.fifteen_minutes
        );
        Ok(Header {
            endpoint: ssh_endpoint(
                &display(&self.endpoint.user),
                &display(&self.endpoint.host),
                self.endpoint.port,
            ),
            sampled_at: stamp(&self.sampled_at)?,
            previous_sampled_at: self.previous_sampled_at.as_deref().map(stamp).transpose()?,
            stale: self.stale,
            host_summary,
        })
    }

    fn cpu(&self) -> Section {
        Section::new(
            "CPU",
            percent(self.cpu.total_percent),
            self.cpu
                .logical_cpus
                .iter()
                .map(|core| (format!("CPU {}", core.id), percent(core.percent))),
        )
    }

    fn memory(&self) -> Section {
        let memory = &self.memory;
        let rows = [
            ("Used (from available)", bytes(memory.used_bytes)),
            ("Free", bytes(memory.free_bytes)),
            ("Cache and reclaimable memory", bytes(memory.cache_bytes)),
            ("Buffers", bytes(memory.buffers_bytes)),
            (
                "In use excluding cache and buffers",
                bytes(memory.in_use_excluding_cache_bytes),
            ),
            (
                "Swap free",
                format!(
                    "{} of {}",
                    bytes(memory.swap_free_bytes),
                    bytes(memory.swap_total_bytes)
                ),
            ),
        ];
        Section::new(
            "Memory",
            format!(
                "{} available of {}",
                bytes(memory.available_bytes),
                bytes(memory.total_bytes)
            ),
            rows.into_iter()
                .map(|(label, reading)| (label.into(), reading))
                .chain(
                    [
                        ("Kernel OOM kills since boot", memory.oom_kills_since_boot),
                        (
                            "Kernel OOM kills since previous sample",
                            memory.oom_kills_since_previous_sample,
                        ),
                    ]
                    .into_iter()
                    .filter_map(|(label, count)| Some((label.into(), count?.to_string()))),
                )
                .chain(
                    super::memory_activity::Metric::ALL
                        .into_iter()
                        .filter_map(|metric| {
                            let value = memory.activity.get(metric)?;
                            Some((metric.label().into(), metric.format(value)))
                        }),
                ),
        )
    }

    fn pressure(&self) -> Section {
        let pressure = &self.pressure;
        let readings = [
            ("CPU some", pressure.cpu_some_percent),
            ("Memory some", pressure.memory_some_percent),
            ("Memory full", pressure.memory_full_percent),
            ("I/O some", pressure.io_some_percent),
            ("I/O full", pressure.io_full_percent),
        ];
        let available = readings
            .iter()
            .any(|(_, measurement)| measurement.is_some());
        let [short, medium, long] = pressure.windows_seconds;
        let summary = if available {
            format!("{short} s / {medium} s / {long} s")
        } else {
            "Unavailable".into()
        };
        Section::new(
            "Pressure stalls",
            summary,
            readings.into_iter().map(|(label, reading)| {
                let text = reading.map_or_else(
                    || "Unavailable".into(),
                    |[a, b, c]| format!("{a:.2}% / {b:.2}% / {c:.2}%"),
                );
                (label.into(), text)
            }),
        )
    }

    fn mount_summary(&self) -> String {
        let mount_warning = filesystem_warning(self.mount_coverage);
        let mut summary = Vec::new();
        if !self.mounts.is_empty() || mount_warning.is_none() {
            let label = match (mount_warning.is_some(), self.mounts.len()) {
                (true, 1) => "mountpoint reported",
                (true, _) => "mountpoints reported",
                (false, _) => "mountpoints",
            };
            summary.push(format!("{} {label}", self.mounts.len()));
        }
        if let Some(warning) = mount_warning {
            summary.push(format!("Mount scan {warning}"));
        }
        if let Some(warning) = filesystem_warning(self.capacity_coverage) {
            summary.push(format!("Capacity scan {warning}"));
        }
        summary.join(" · ")
    }

    fn mounts(&self) -> Section {
        Section::new(
            "Mounts",
            self.mount_summary(),
            self.mounts.iter().map(|mount| {
                let mut reading = display(&mount.filesystem);
                if let Some(number) = &mount.device_number {
                    reading.push_str(&format!(" · Device {}", display(number)));
                }
                if let Some(space) = &mount.space {
                    reading.push_str(&format!(
                        " · {} free of {}",
                        bytes(space.available_bytes),
                        bytes(space.total_bytes)
                    ));
                }
                if let Some(inodes) = mount.inodes {
                    reading.push_str(" · ");
                    reading.push_str(&inodes.label());
                }
                (display(&mount.path), reading)
            }),
        )
    }

    fn disks(&self) -> Section {
        let Some(disks) = &self.block_io else {
            return Section::new("Disk I/O", "Unavailable", []);
        };
        Section::new(
            "Disk I/O",
            coverage(disks.devices.len(), "device", "devices", disks.partial),
            disks.devices.iter().map(|disk| {
                let io = disk.interval.as_ref().map_or_else(
                    || "Interval unavailable".into(),
                    |interval| {
                        let mut text = format!(
                            "{}% busy · Read {}/s · Write {}/s",
                            interval.busy_percent,
                            bytes(interval.read_bytes_per_second),
                            bytes(interval.write_bytes_per_second)
                        );
                        if let Some(timing) = interval.timing {
                            text.push('\n');
                            text.push_str(&timing.summary());
                        }
                        text
                    },
                );
                (
                    display(&disk.name),
                    format!(
                        "Device {} · {} in flight\n{io}",
                        display(&disk.device_number),
                        disk.in_flight
                    ),
                )
            }),
        )
    }

    fn network(&self) -> Section {
        let Some(network) = &self.network else {
            return Section::new("Network", "Unavailable", []);
        };
        Section::new("Network", coverage(network.interfaces.len(), "interface", "interfaces", network.partial), network.interfaces.iter().map(|link| {
            let rate = |reading: Option<u64>| reading.map_or_else(|| "—".into(), |value| format!("{}/s", bytes(value)));
            let packets = match link.packet_problems {
                Packets::Unavailable => "Packet counters unavailable".into(),
                Packets::Measuring => "Comparable packet sample unavailable".into(),
                Packets::Counted {receive_errors, receive_drops, transmit_errors, transmit_drops} =>
                    format!("RX errors {receive_errors}, drops {receive_drops} · TX errors {transmit_errors}, drops {transmit_drops}")
            };
            (display(&link.name), format!("RX {} · TX {}\n{packets}", rate(link.receive_bytes_per_second), rate(link.transmit_bytes_per_second)))
        }))
    }

    fn processes(&self) -> Section {
        let (entries, partial) = match &self.processes {
            Processes::NotRequested => return Section::new("Processes", "Not collected", []),
            Processes::Unavailable => return Section::new("Processes", "Unavailable", []),
            Processes::Complete(sample) => (&sample.entries, false),
            Processes::Partial(sample) => (&sample.entries, true),
        };
        Section::new(
            "Processes",
            coverage(entries.len(), "process", "processes", partial),
            entries.iter().map(|process| {
                let cpu = process.cpu_tenths_percent.map_or_else(
                    || "CPU unavailable".into(),
                    |usage| format!("{}.{}% CPU", usage / 10, usage % 10),
                );
                (
                    format!("{} (PID {})", display(&process.name), process.pid),
                    format!("{cpu} · {} resident", bytes(process.resident_bytes)),
                )
            }),
        )
    }
}

pub fn display(value: &str) -> String {
    let mut chars = value.chars();
    let mut short: String = chars.by_ref().take(384).collect();
    if chars.next().is_some() {
        short.push('…');
    }
    safe_text(&short)
}

fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "Unavailable".into(), |value| format!("{value}%"))
}

fn coverage(count: usize, singular: &str, plural: &str, partial: bool) -> String {
    let subject = if count == 1 { singular } else { plural };
    let suffix = if partial { " · Partial" } else { "" };
    format!("{count} {subject}{suffix}")
}

fn filesystem_warning(scan: Option<FilesystemScan>) -> Option<&'static str> {
    match scan {
        None | Some(FilesystemScan::Complete) => None,
        Some(FilesystemScan::Partial) => Some("partial"),
        Some(FilesystemScan::TimedOut) => Some("timed out"),
        Some(FilesystemScan::Unavailable) => Some("unavailable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::ReportSample;

    fn filesystem_snapshot() -> crate::ssh::health::Snapshot {
        super::super::parse(
            b"w11term-health-v1\nuptime\t10\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t1\t2\n\
              memory\tMemTotal\t8192\nmemory\tMemFree\t4096\n\
              mount\t17\t/\text4\t8:1\nmount\t29\t/data\txfs\nmount\t31\t/net\tnfs4\n\
              space\t1024\t512\t512\t/\nspace\t2048\t1024\t1024\t/data\nend\n",
        )
        .unwrap()
    }

    fn report(snapshot: crate::ssh::health::Snapshot) -> Report {
        let cpu = snapshot.cpu_usage(None);
        Report::new(
            ("fixture.test", "user", 22),
            ReportSample {
                snapshot: Arc::new(snapshot),
                timestamp: DateTime::parse_from_rfc3339("2026-01-20T12:00:00-08:00").unwrap(),
            },
            None,
            cpu,
            false,
        )
    }

    fn mount_section(document: &Document) -> &Section {
        document
            .sections
            .iter()
            .find(|section| section.title == "Mounts")
            .unwrap()
    }

    #[test]
    fn saved_mounts_keep_scan_coverage_and_legacy_snapshots_keep_their_counts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("snapshot.json");
        let legacy = report(filesystem_snapshot());
        let value = legacy.document();
        assert!(value.get("mount_coverage").is_none());
        assert!(value.get("capacity_coverage").is_none());
        legacy.write(File::create(&path).unwrap()).unwrap();
        let saved = Document::open(&path).unwrap();
        let section = mount_section(&saved);
        assert_eq!(section.summary, "3 mountpoints");
        assert_eq!(section.rows.len(), 3);

        let mut snapshot = filesystem_snapshot();
        snapshot.mounts.truncate(1);
        snapshot.mount_coverage = Some(FilesystemScan::Partial);
        snapshot.capacity_coverage = Some(FilesystemScan::TimedOut);
        let partial = report(snapshot);
        let value = partial.document();
        assert_eq!(value["mount_coverage"], "partial");
        assert_eq!(value["capacity_coverage"], "timed_out");
        partial.write(File::create(&path).unwrap()).unwrap();
        let saved = Document::open(&path).unwrap();
        let section = mount_section(&saved);
        assert_eq!(
            section.summary,
            "1 mountpoint reported · Mount scan partial · Capacity scan timed out"
        );
        assert_eq!(section.rows.len(), 1);
        assert_eq!(section.rows[0].0, "/");
        assert!(section.rows[0].1.contains("512 B free of 1.0 KiB"));

        let mut snapshot = filesystem_snapshot();
        snapshot.mounts.clear();
        snapshot.mount_coverage = Some(FilesystemScan::TimedOut);
        snapshot.capacity_coverage = Some(FilesystemScan::Unavailable);
        report(snapshot)
            .write(File::create(&path).unwrap())
            .unwrap();
        let saved = Document::open(&path).unwrap();
        let section = mount_section(&saved);
        assert_eq!(
            section.summary,
            "Mount scan timed out · Capacity scan unavailable"
        );
        assert!(section.rows.is_empty());
    }

    #[test]
    fn saved_inode_changes_require_two_valid_observations() {
        let mut before = filesystem_snapshot();
        before.mounts[0].inodes = Inodes::new(1000, 37);
        let mut value = report(before).document();
        assert_eq!(value["mounts"][0]["inodes"]["free"], 37);
        let read = |value: &serde_json::Value| {
            Snapshot::parse(&serde_json::to_vec(value).unwrap()).unwrap()
        };
        let before = read(&value);
        assert!(
            mount_section(&before.document().unwrap()).rows[0]
                .1
                .contains("Inodes 96% used · 37 of 1000 free")
        );
        value["mounts"][0]["inodes"]["free"] = 0.into();
        let comparison = compare::build(&before, &read(&value)).unwrap();
        let mounts = mount_section(&comparison);
        assert_eq!(&*mounts.changes.as_ref().unwrap().rows, [0]);
        assert!(
            mounts.rows[0]
                .1
                .contains("Free inodes · Before 37 · After 0 · Change −37")
        );
        let mut legacy = value.clone();
        legacy["mounts"][0]
            .as_object_mut()
            .unwrap()
            .remove("inodes");
        value["mounts"][0]["inodes"]["free"] = 1001.into();
        for missing in [value, legacy] {
            let comparison = compare::build(&before, &read(&missing)).unwrap();
            let mounts = mount_section(&comparison);
            assert!(mounts.changes.as_ref().unwrap().rows.is_empty());
            assert!(
                mounts.rows[0]
                    .1
                    .contains("Free inodes · Before 37 · After Unavailable")
            );
        }
    }

    #[test]
    fn mount_comparisons_distinguish_missing_measurements_from_confirmed_changes() {
        let mut before = filesystem_snapshot();
        before.mount_coverage = Some(FilesystemScan::Complete);
        before.capacity_coverage = Some(FilesystemScan::Complete);
        let before =
            Snapshot::parse(&serde_json::to_vec(&report(before).document()).unwrap()).unwrap();
        let mut after = filesystem_snapshot();
        after.mounts.truncate(2);
        after.mounts[0].space.as_mut().unwrap().available = 384;
        after.mounts[1].space = None;
        after.mount_coverage = Some(FilesystemScan::Partial);
        after.capacity_coverage = Some(FilesystemScan::TimedOut);
        let after =
            Snapshot::parse(&serde_json::to_vec(&report(after).document()).unwrap()).unwrap();
        let comparison = compare::build(&before, &after).unwrap();
        let mounts = mount_section(&comparison);
        let changes = mounts.changes.as_ref().unwrap();
        assert!(changes.summary);
        assert_eq!(&*changes.rows, [0]);
        assert!(mounts.rows[0].1.contains("Change −128 B"));
        assert!(mounts.rows[1].1.contains("After Unavailable"));
        assert!(
            mounts.rows[2]
                .1
                .contains("Not observed in After (mount scan incomplete)")
        );
    }

    #[test]
    fn recognizes_other_versions_before_interpreting_the_readings() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            file.path(),
            br#"{"kind":"w11term-ssh-health","schema_version":8}"#,
        )
        .unwrap();
        assert_eq!(artifact_kind(file.path()), Some(Kind::HealthSnapshot));
        let error = Document::open(file.path()).err().unwrap();
        assert_eq!(
            error.to_string(),
            "Unsupported SSH Health snapshot version 8"
        );
    }

    #[test]
    fn bounds_file_reads_and_rejects_a_different_report_kind() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            file.path(),
            br#"{"kind":"another-report","schema_version":1}"#,
        )
        .unwrap();
        assert_eq!(artifact_kind(file.path()), None);
        assert!(Document::open(file.path()).is_err());
        file.as_file().set_len(MAX_BYTES + 1).unwrap();
        let error = Document::open(file.path()).err().unwrap();
        assert_eq!(error.to_string(), "SSH Health snapshot exceeds 8 MiB");
    }
}
