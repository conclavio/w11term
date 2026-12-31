//! Linux host tools over session channels separate from the terminal.
use super::{ConnectionShare, ShareSlot, triage};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{
    sync::{MutexGuard, oneshot, watch},
    time,
};

mod block_io;
mod change;
mod diagnostic_scratch;
mod disk;
mod docker;
mod follow;
pub mod group;
mod interval;
pub use interval::{ActivityCounters, ActivityInterval, DiskActivity, InterfaceActivity};
mod journal_boots;
mod log_range;
pub mod log_snapshot;
mod login_shell;
pub mod memory_activity;
mod network;
mod oom;
pub use block_io::{
    BlockDeviceReading, BlockIoSample, BlockIoTiming, BlockIoUsage,
    MAX_DEVICES as MAX_BLOCK_DEVICES, NamedBlockDevice,
};
pub use change::{ChangeOutcome, ControlAction, ControlAction as ServiceAction};
pub use disk::{DiskBudget, DiskUnit, FileUsage as DiskFiles, RemotePath, Usage as DiskUsage};
pub use docker::{
    COMPOSE_LOG_CONTAINERS, COMPOSE_LOG_LINES, CONTAINER_LOG_LINES, CONTAINER_USAGE_LIMIT,
    ComposeActivityScope, ComposeConfiguration, ComposeConfigurationSource, ComposeDependencies,
    ComposeDependency, ComposeDependencyReplica, ComposeLogFailure, ComposeLogSnapshot,
    ComposeLogSource, ComposeReplicaSummary, ComposeResourceUse, ComposeResources, Container,
    ContainerDetails, ContainerDiskRow, ContainerEvent, ContainerEventsWindow, ContainerFilter,
    ContainerFilterState, ContainerHealthCheck, ContainerHealthChecks, ContainerId,
    ContainerProcess, ContainerProcesses, ContainerRestartChange, ContainerRestartPolicy,
    ContainerUsage, ContainerUsageSnapshot, DockerActivityFilter, DockerBuildCacheDiskUsage,
    DockerContainerDiskUsage, DockerDiskUsage, DockerEvent, DockerEventResource,
    DockerImageConsumers, DockerImageDetails, DockerImageDiskUsage, DockerImageId, DockerImageRow,
    DockerNetworkDetails, DockerNetworkEndpoint, DockerNetworkId, DockerNetworkRow,
    DockerVolumeDetails, DockerVolumeDiskUsage, DockerVolumeName, DockerVolumeRow,
    DockerVolumeTarget, ImageDiskRow,
};
pub use docker::{ContainerFilesystemChange, FilesystemChangeKind};
pub use follow::{LogFollow, LogFollowSnapshot, LogFollowState, LogFollowUpdate};
pub use journal_boots::{JournalBoot, JournalBootId};
pub use log_range::{LOG_RANGE_MAX_BYTES, LogRange, parse_time as parse_log_time};
pub use network::{
    MAX_INTERFACES, NamedInterface, NetworkSample, PacketProblemReading, PacketProblems,
};
pub use oom::OomIncrease;
mod pressure;
mod process_details;
pub mod process_handles;
pub mod process_io;
pub mod process_memory;
mod process_recording;
pub mod process_threads;
mod processes;
mod record;
mod report;
pub mod saved;
mod services;
mod snapshot_tail;
pub mod spike;
pub(super) use pressure::stall_delta;
pub use pressure::{PressureSeries, PressureStalls, ResourceStalls, StallTimes};
pub use process_details::{ProcessDetails, ServiceMainProcess, process_scratchpad_checks};
pub use process_handles::{HandleChange, HandleRow, ProcessHandle, ProcessHandles, SocketDetails};
pub use process_recording::{ProcessRecordingEnd, ProcessRecordingEndReason};
pub use processes::{
    Process, ProcessBaseline, ProcessSample, ProcessScope, Processes, StorageRates,
};
pub use record::{
    HISTORY_INTERVAL, HISTORY_SLOTS, RECORD_MAX_SECONDS, Recording, validate_record_duration,
};
pub use report::{Report, ReportSample};
pub use services::{
    HostJournal, InvocationId, JOURNAL_LINES, Journal, JournalFilter, JournalServices,
    JournalSeverity, MainExit, Service, ServiceDependency, ServiceDetails, ServiceEnablement,
    ServiceRunList, ServiceUnit, SystemdTimer, SystemdTimerDetails, SystemdTimerList, TimerAction,
    TimerControlTarget, TimerUnit, UnitFileAction,
};
pub use snapshot_tail::RecentLogSnapshot;
pub type JournalSnapshot = RecentLogSnapshot;

const PROBE: &str = concat!(
    "# w11term-health-v1\n",
    include_str!("health-scan-frames.sh"),
    include_str!("health-probe.sh"),
);
const DEADLINE: Duration = Duration::from_secs(4);
pub(crate) const QUEUE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_OUTPUT: usize = 256 * 1024;
const PROCESS_DEADLINE: Duration = Duration::from_secs(7);
const PROCESS_MAX_OUTPUT: usize = 768 * 1024;
const STORAGE_MAX_OUTPUT: usize = 1024 * 1024;
const MAX_CPUS: usize = 4096;
const MAX_FILESYSTEM_ROWS: usize = 2048;
const MAX_FILESYSTEM_BYTES: usize = 48 * 1024;

#[derive(Debug)]
enum HealthTimeout {
    Queue,
    Probe(&'static str),
}

impl std::fmt::Display for HealthTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Queue => f.write_str("Waiting for the SSH Health channel timed out"),
            Self::Probe(operation) => write!(f, "{operation} timed out"),
        }
    }
}

fn is_health_timeout(error: &anyhow::Error) -> bool {
    error.is::<HealthTimeout>()
}

async fn run_queued<'a, T>(
    mut lease: watch::Receiver<()>,
    lock: impl Future<Output = MutexGuard<'a, ()>>,
    request: impl Future<Output = Result<T>>,
) -> Result<T> {
    let run = async {
        let _permit = time::timeout(QUEUE_TIMEOUT, lock)
            .await
            .context(HealthTimeout::Queue)?;
        request.await
    };
    tokio::select! {
        biased;
        _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
        response = run => response,
    }
}

pub(super) fn comparable_interval(now: Duration, previous: Duration) -> Option<Duration> {
    let elapsed = now.checked_sub(previous)?;
    (!elapsed.is_zero() && elapsed <= Duration::from_secs(30)).then_some(elapsed)
}

pub(super) fn units_per_second(delta: u128, elapsed: Duration) -> Option<u64> {
    u64::try_from(delta * 1_000_000_000 / elapsed.as_nanos()).ok()
}

// RustMUSH accepts one inspection every 200 ms per connection. Include
// one-shot reads and stamp the end even if the pipe client goes away.
struct TuiProbe<'a>(MutexGuard<'a, Option<time::Instant>>);

impl<'a> TuiProbe<'a> {
    async fn begin(slot: &'a tokio::sync::Mutex<Option<time::Instant>>) -> Self {
        let last = slot.lock().await;
        if let Some(at) = *last {
            time::sleep_until(at + Duration::from_millis(200)).await;
        }
        Self(last)
    }
}

impl Drop for TuiProbe<'_> {
    fn drop(&mut self) {
        *self.0 = Some(time::Instant::now());
    }
}

fn tui_probe_delay(samples: u32, timeout: Duration) -> Duration {
    // Direct SSH and the doorway both cap lifetime channel opens at 256.
    // Probe quickly for the first two seconds, then spread the remaining
    // allowance over the wait. No single wait needs more than 32 opens.
    let fast = Duration::from_millis(500);
    if samples <= 4 {
        fast
    } else {
        fast.max(timeout / 28)
    }
}

fn tui_probe_error(error: anyhow::Error) -> anyhow::Error {
    if matches!(
        error.downcast_ref::<russh::Error>(),
        Some(russh::Error::ChannelOpenFailure(
            russh::ChannelOpenFailure::AdministrativelyProhibited
        ))
    ) {
        error.context("The server refused the RustMUSH snapshot channel. Connect a character first. If already in game, check server support and the connection's channel limit")
    } else {
        error
    }
}

pub struct Target {
    link: ConnectionShare,
    lease: watch::Receiver<()>,
    generation: u64,
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshHealthTarget")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl Target {
    pub(crate) fn new(slot: &ShareSlot, generation: u64) -> Result<Self> {
        let (link, lease) = slot
            .forward_lease(generation)
            .context("The pane no longer has that authenticated SSH connection")?;
        Ok(Self {
            link,
            lease,
            generation,
        })
    }

    pub fn connection_generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn endpoint(&self) -> (&str, &str, u16) {
        let (host, user, port, _) = self.link.verified_endpoint();
        (host, user, port)
    }

    /// Cancel if the pane retires this session or the sidebar drops its sender.
    pub fn sample_blocking(
        self,
        processes: impl Into<ProcessScope>,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Snapshot> {
        let processes = processes.into();
        super::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH Health was canceled"),
                result = self.sample(processes) => result,
            }
        })
    }

    async fn sample(&self, processes: ProcessScope) -> Result<Snapshot> {
        let (deadline, limit, args) = match processes {
            ProcessScope::None => (DEADLINE, MAX_OUTPUT, ""),
            ProcessScope::Basic => (
                PROCESS_DEADLINE,
                PROCESS_MAX_OUTPUT,
                " w11term-health processes",
            ),
            ProcessScope::Storage => (
                PROCESS_DEADLINE,
                STORAGE_MAX_OUTPUT,
                " w11term-health processes-io",
            ),
        };
        let command = format!("/bin/sh -c {}{args}", triage::quote(PROBE));
        parse(
            &self
                .read_on_connection("SSH Health", command, deadline, limit, false)
                .await?,
        )
    }

    /// Fetches a read-only RustMUSH TUI panel snapshot over a dedicated secondary SSH channel
    /// (`exec "tui snapshot"`) without disrupting the primary terminal VT stream.
    pub(crate) async fn collect_rustmush_tui_snapshot(&self) -> Result<serde_json::Value> {
        const TUI_SNAPSHOT_LIMIT: usize = 512 * 1024;
        let mut lease = self.lease.clone();
        let _probe = tokio::select! {
            biased;
            _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
            slot = time::timeout(QUEUE_TIMEOUT, TuiProbe::begin(self.link.tui_probe())) =>
                slot.context(HealthTimeout::Queue)?,
        };
        let bytes = self
            .read_on_connection(
                "RustMUSH TUI snapshot",
                "tui snapshot".to_owned(),
                DEADLINE,
                TUI_SNAPSHOT_LIMIT,
                false,
            )
            .await
            .map_err(tui_probe_error)?;
        serde_json::from_slice(&bytes)
            .context("Parsing RustMUSH TUI snapshot JSON from side-channel")
    }

    pub(crate) async fn wait_for_tui(
        &self,
        timeout: Duration,
        matches: impl Fn(&serde_json::Value) -> bool,
    ) -> Result<(u32, serde_json::Value)> {
        let mut lease = self.lease.clone();
        let observe = async {
            let mut samples = 0;
            loop {
                let snapshot = self.collect_rustmush_tui_snapshot().await?;
                ensure!(
                    snapshot.is_object(),
                    "Expected a RustMUSH TUI snapshot object"
                );
                samples += 1;
                if matches(&snapshot) {
                    return Ok((samples, snapshot));
                }
                // The read released the SSH tools queue. No catch-up burst
                // after a slow sample, and no previous snapshots to retain.
                drop(snapshot);
                time::sleep(tui_probe_delay(samples, timeout)).await;
            }
        };
        tokio::select! {
            biased;
            _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
            result = observe => result,
        }
    }

    fn read_blocking(
        self,
        operation: &'static str,
        command: impl Into<triage::DiagnosticCommand>,
        deadline: Duration,
        limit: usize,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<u8>> {
        self.read_output(operation, command, deadline, limit, cancel, false)
    }

    fn read_output(
        self,
        operation: &'static str,
        command: impl Into<triage::DiagnosticCommand>,
        deadline: Duration,
        limit: usize,
        mut cancel: oneshot::Receiver<()>,
        combined: bool,
    ) -> Result<Vec<u8>> {
        super::NETWORK.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("{operation} was canceled"),
                result = self.read_on_connection(operation, command, deadline, limit, combined) => result,
            }
        })
    }

    async fn read_on_connection(
        &self,
        operation: &'static str,
        command: impl Into<triage::DiagnosticCommand>,
        deadline: Duration,
        limit: usize,
        combined: bool,
    ) -> Result<Vec<u8>> {
        let mut stdout = Vec::new();
        self.read_on_connection_into(operation, command, deadline, limit, combined, &mut stdout)
            .await?;
        Ok(stdout)
    }

    async fn read_on_connection_into(
        &self,
        operation: &'static str,
        command: impl Into<triage::DiagnosticCommand>,
        deadline: Duration,
        limit: usize,
        combined: bool,
        stdout: &mut impl triage::DiagnosticStdout,
    ) -> Result<()> {
        let link = &self.link;
        run_queued(self.lease.clone(), link.lock_health(), async {
            time::timeout(
                deadline,
                triage::read_diagnostic_streams(
                    link, operation, command, limit, stdout, None, combined,
                ),
            )
            .await
            .context(HealthTimeout::Probe(operation))??;
            Ok(())
        })
        .await
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuTicks([u64; 8]);

impl CpuTicks {
    pub fn utilization(self, previous: Self) -> Option<u8> {
        let mut total = 0u128;
        let mut idle = 0u128;
        for (index, (now, before)) in self.0.into_iter().zip(previous.0).enumerate() {
            // Linux iowait can decrease as tasks move between CPUs.
            let delta = if index == 4 {
                now.saturating_sub(before)
            } else {
                now.checked_sub(before)?
            };
            total += u128::from(delta);
            if matches!(index, 3 | 4) {
                idle += u128::from(delta);
            }
        }
        (total > 0).then(|| ((100 * (total - idle) + total / 2) / total) as u8)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub free: u64,
    pub cache: u64,
    pub buffers: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl Memory {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn in_use_excluding_cache(&self) -> u64 {
        self.total
            .saturating_sub(self.free)
            .saturating_sub(self.cache)
            .saturating_sub(self.buffers)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Space {
    #[serde(rename = "total_bytes")]
    pub total: u64,
    #[serde(rename = "used_bytes")]
    pub used: u64,
    #[serde(rename = "available_bytes")]
    pub available: u64,
}

impl Space {
    fn is_consistent(&self) -> bool {
        // Reserved blocks can make used + available smaller than total.
        u128::from(self.used) + u128::from(self.available) <= u128::from(self.total)
    }

    /// Match the usable-space basis of df, which excludes reserved blocks.
    pub fn used_percent(&self) -> Option<u8> {
        let (used, available) = (u128::from(self.used), u128::from(self.available));
        let total = used + available;
        (total > 0).then(|| (100 * used).div_ceil(total) as u8)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Inodes {
    total: u64,
    free: u64,
}

impl<'de> serde::Deserialize<'de> for Inodes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Counts {
            total: u64,
            free: u64,
        }
        let counts: Counts = serde::Deserialize::deserialize(deserializer)?;
        Self::new(counts.total, counts.free)
            .ok_or_else(|| serde::de::Error::custom("Invalid filesystem inode counts"))
    }
}

impl Inodes {
    pub fn new(total: u64, free: u64) -> Option<Self> {
        (total != 0 && total != u64::MAX && free <= total).then_some(Self { total, free })
    }

    pub fn free(&self) -> u64 {
        self.free
    }

    /// Reserve 100% for an actual zero-free reading, even on very large mounts.
    pub fn used_percent(&self) -> u8 {
        ((u128::from(self.total - self.free) * 100) / u128::from(self.total)) as u8
    }

    pub fn label(&self) -> String {
        let state = if self.free == 0 {
            "Inodes exhausted".to_owned()
        } else {
            format!("Inodes {}% used", self.used_percent())
        };
        format!("{state} · {} of {} free", self.free, self.total)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Mount {
    pub id: u32,
    pub path: RemotePath,
    pub filesystem: String,
    pub device_number: Option<(u32, u32)>,
    pub space: Option<Space>,
    pub inodes: Option<Inodes>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesystemScan {
    Complete,
    Partial,
    TimedOut,
    Unavailable,
}

#[derive(Debug)]
pub struct Snapshot {
    pub uptime_seconds: u64,
    pub boot_id: Option<Arc<str>>,
    pub load: [f64; 3],
    pub cpu: CpuTicks,
    pub cores: BTreeMap<u32, CpuTicks>,
    pub memory: Memory,
    pub oom_kills: Option<u64>,
    memory_activity: memory_activity::Counters,
    uptime: Duration,
    pub pressure: PressureStalls,
    pressure_totals: StallTimes,
    pub network: Option<NetworkSample>,
    pub block_io: Option<BlockIoSample>,
    pub mounts: Vec<Mount>,
    pub mount_coverage: Option<FilesystemScan>,
    pub capacity_coverage: Option<FilesystemScan>,
    pub processes: Processes,
}

pub struct CpuUsage {
    pub total: Option<u8>,
    pub cores: std::sync::Arc<[(u32, Option<u8>)]>,
}

impl Snapshot {
    // Only the uppermost mount at / is visible to a new df or du request.
    fn visible_root(&self) -> Option<&Mount> {
        self.mounts.iter().rev().find(|mount| mount.path.is_root())
    }

    pub fn root_inodes(&self) -> Option<Inodes> {
        self.visible_root()?.inodes
    }

    fn root_space(&self) -> Option<Space> {
        self.visible_root()?.space.filter(Space::is_consistent)
    }

    pub fn can_compare_counters(&self, before: &Self) -> bool {
        self.boot_id == before.boot_id && self.uptime_seconds >= before.uptime_seconds
    }

    pub fn oom_kill_delta(&self, previous: &Self) -> Option<u64> {
        if self.boot_id.is_none() || !self.can_compare_counters(previous) {
            return None;
        }
        self.oom_kills?.checked_sub(previous.oom_kills?)
    }

    pub fn memory_activity(&self, previous: Option<&Self>) -> memory_activity::Rates {
        let rates = || {
            let previous = previous?;
            if self.boot_id.is_none() || self.boot_id != previous.boot_id {
                return None;
            }
            let elapsed = comparable_interval(self.uptime, previous.uptime)?;
            Some(
                self.memory_activity
                    .rates_since(&previous.memory_activity, elapsed),
            )
        };
        rates().unwrap_or_default()
    }

    pub fn cpu_usage(&self, previous: Option<&Self>) -> CpuUsage {
        let previous = previous.filter(|before| self.can_compare_counters(before));
        let total = previous.and_then(|before| self.cpu.utilization(before.cpu));
        let cores = self
            .cores
            .iter()
            .map(|(&id, &ticks)| {
                let utilization = previous
                    .and_then(|before| before.cores.get(&id))
                    .and_then(|before| ticks.utilization(*before));
                (id, utilization)
            })
            .collect();
        CpuUsage { total, cores }
    }
}

fn cpu_ticks(fields: &mut std::str::Split<'_, char>) -> Result<CpuTicks> {
    let mut ticks = [0; 8];
    for (index, value) in ticks.iter_mut().enumerate() {
        match fields.next() {
            Some(field) => *value = field.parse().context("Invalid CPU counter")?,
            None if index >= 4 => break,
            None => bail!("CPU counters are incomplete"),
        }
    }
    Ok(CpuTicks(ticks))
}

fn memory(fields: BTreeMap<String, u64>) -> Result<Memory> {
    let total = *fields.get("MemTotal").context("Missing memory total")?;
    ensure!(total != 0, "Invalid memory total");
    let free = *fields.get("MemFree").context("Missing free memory")?;
    let buffers = fields.get("Buffers").copied().unwrap_or_default();
    let cache = fields
        .get("Cached")
        .copied()
        .unwrap_or_default()
        .saturating_add(fields.get("SReclaimable").copied().unwrap_or_default())
        .saturating_sub(fields.get("Shmem").copied().unwrap_or_default());
    let available = fields
        .get("MemAvailable")
        .copied()
        .unwrap_or_else(|| free.saturating_add(buffers).saturating_add(cache));
    let swap_total = fields.get("SwapTotal").copied().unwrap_or_default();
    Ok(Memory {
        total,
        available: available.min(total),
        free,
        cache,
        buffers,
        swap_total,
        swap_free: fields
            .get("SwapFree")
            .copied()
            .unwrap_or_default()
            .min(swap_total),
    })
}

#[derive(Default)]
struct FilesystemSection {
    rows: usize,
    bytes: usize,
    end: Option<FilesystemScan>,
    partial: bool,
}

impl FilesystemSection {
    fn accept(&mut self, line: &[u8]) -> bool {
        // The frame splitter leaves out the terminating LF.
        let bytes = line.len() + 1;
        if self.partial
            || self.end.is_some()
            || self.rows == MAX_FILESYSTEM_ROWS
            || bytes > MAX_FILESYSTEM_BYTES - self.bytes
        {
            self.partial = true;
            return false;
        }
        self.rows += 1;
        self.bytes += bytes;
        true
    }

    fn record_end(&mut self, mut fields: std::str::Split<'_, char>, can_time_out: bool) {
        let status = match (fields.next(), fields.next()) {
            (Some("complete"), None) => FilesystemScan::Complete,
            (Some("unavailable"), None) if self.rows == 0 => FilesystemScan::Unavailable,
            (Some("timed-out"), None) if can_time_out => FilesystemScan::TimedOut,
            _ => FilesystemScan::Partial,
        };
        if self.end.replace(status).is_some() {
            self.partial = true;
        }
    }

    fn coverage(self) -> Option<FilesystemScan> {
        if self.partial {
            Some(FilesystemScan::Partial)
        } else {
            self.end
        }
    }
}

fn parse(raw: &[u8]) -> Result<Snapshot> {
    let body = raw
        .strip_prefix(b"w11term-health-v1\n")
        .and_then(|raw| raw.strip_suffix(b"\nend\n"))
        .context("Incomplete or unsupported Linux Health reply")?;
    let mut uptime = None;
    let mut boot_id = None;
    let mut load = None;
    let mut cpu = None;
    let mut cores = BTreeMap::new();
    let mut meminfo = BTreeMap::new();
    let mut oom_kills = None;
    let mut memory_activity = memory_activity::Counters::default();
    let mut mounts = BTreeMap::new();
    let mut spaces = BTreeMap::new();
    let mut mount_section = FilesystemSection::default();
    let mut capacity_section = FilesystemSection::default();
    let mut processes = processes::Decoder::default();
    let mut pressure = PressureStalls::default();
    let mut pressure_totals = StallTimes::default();
    let mut network = network::Decoder::default();
    let mut block_io = block_io::Decoder::default();
    for raw_line in body.split(|&byte| byte == b'\n') {
        // Bound the raw records before decoding any non-UTF-8 bytes.
        let accepted = match raw_line.split(|&byte| byte == b'\t').next() {
            Some(b"mount") => mount_section.accept(raw_line),
            Some(b"space" | b"space-inodes") => capacity_section.accept(raw_line),
            _ => true,
        };
        if !accepted {
            continue;
        }
        let line = String::from_utf8_lossy(raw_line);
        let mut fields = line.split('\t');
        match fields.next().context("Missing Health record type")? {
            "boot-id" => {
                let id = fields.next().context("Missing Linux boot ID")?;
                ensure!(
                    boot_id.is_none()
                        && fields.next().is_none()
                        && crate::linux_boot::valid_boot_id(id),
                    "Invalid Linux boot ID in Health reply"
                );
                boot_id = Some(Arc::from(id));
            }
            "uptime" => {
                let value = fields.next().context("Missing uptime")?;
                uptime =
                    Some(Duration::try_from_secs_f64(value.parse()?).context("Invalid uptime")?);
            }
            "load" => {
                let values = fields
                    .map(|field| field.parse().context("Invalid load average"))
                    .collect::<Result<Vec<f64>>>()?;
                ensure!(
                    values.len() == 3
                        && values
                            .iter()
                            .all(|value| value.is_finite() && *value >= 0.0),
                    "Invalid load averages"
                );
                load = Some([values[0], values[1], values[2]]);
            }
            "cpu" => {
                let label = fields.next().context("Missing CPU label")?;
                let ticks = cpu_ticks(&mut fields)?;
                if label == "cpu" {
                    cpu = Some(ticks);
                } else {
                    let index = label
                        .strip_prefix("cpu")
                        .context("Invalid CPU label")?
                        .parse()?;
                    ensure!(
                        cores.len() < MAX_CPUS,
                        "Too many logical CPUs in Health reply"
                    );
                    ensure!(
                        cores.insert(index, ticks).is_none(),
                        "Duplicate logical CPU"
                    );
                }
            }
            "memory" => {
                let field = fields.next().context("Missing memory field")?;
                let kib: u64 = fields.next().context("Missing memory amount")?.parse()?;
                meminfo.insert(
                    field.to_owned(),
                    kib.checked_mul(1024).context("Invalid memory amount")?,
                );
            }
            "oom-kill" => {
                let count: u64 = fields.next().context("Missing OOM kill counter")?.parse()?;
                ensure!(
                    oom_kills.replace(count).is_none() && fields.next().is_none(),
                    "Invalid OOM kill counter record"
                );
            }
            "memory-activity" => memory_activity.record(fields)?,
            "mount" => {
                let id = fields.next().context("Missing mount ID")?.parse()?;
                let path = raw_line
                    .split(|&byte| byte == b'\t')
                    .nth(2)
                    .context("Missing mount path")?;
                let _ = fields.next();
                let filesystem = fields.next().context("Missing filesystem type")?.to_owned();
                let device_number = fields
                    .next()
                    .and_then(|value| value.split_once(':'))
                    .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)));
                ensure!(
                    mounts
                        .insert(
                            id,
                            Mount {
                                id,
                                path: RemotePath::mount(path)?,
                                filesystem,
                                device_number,
                                space: None,
                                inodes: None,
                            }
                        )
                        .is_none(),
                    "Duplicate mount ID"
                );
            }
            "mount-end" => mount_section.record_end(fields, false),
            kind @ ("space" | "space-inodes") => {
                let total = fields.next().context("Missing filesystem size")?.parse()?;
                let used = fields.next().context("Missing used space")?.parse()?;
                let available = fields.next().context("Missing available space")?.parse()?;
                let with_inodes = kind == "space-inodes";
                let inodes = if with_inodes {
                    let total = fields.next().and_then(|value| value.parse().ok());
                    let free = fields.next().and_then(|value| value.parse().ok());
                    total
                        .zip(free)
                        .and_then(|(total, free)| Inodes::new(total, free))
                } else {
                    None
                };
                let columns = if with_inodes { 6 } else { 4 };
                let path = raw_line
                    .splitn(columns + 1, |&byte| byte == b'\t')
                    .nth(columns)
                    .context("Missing filesystem path")?;
                spaces.insert(
                    path,
                    (
                        Space {
                            total,
                            used,
                            available,
                        },
                        inodes,
                    ),
                );
            }
            "space-end" => capacity_section.record_end(fields, true),
            "pressure" => pressure.record(&mut pressure_totals, fields),
            "network" | "network-end" => network.record(raw_line),
            "block-io" | "block-io-end" => block_io.record(raw_line),
            kind @ ("process-units" | "process-io-units" | "process" | "process-linked"
            | "process-io-linked" | "process-end") => processes.record(kind, fields)?,
            _ => bail!("Unknown record in Linux Health reply"),
        }
    }
    let mut mounts: Vec<_> = mounts.into_values().collect();
    // A path may refer to multiple mounts. df reports the visible mount only.
    for item in mounts.iter_mut().rev() {
        if let Some((space, inodes)) = spaces.remove(item.path.as_bytes()) {
            item.space = Some(space);
            item.inodes = inodes;
        }
    }
    mounts.sort_by(|a, b| a.path.cmp(&b.path).then(a.id.cmp(&b.id)));
    let uptime = uptime.context("Missing uptime")?;
    Ok(Snapshot {
        uptime_seconds: uptime.as_secs(),
        uptime,
        boot_id,
        load: load.context("Missing load averages")?,
        cpu: cpu.context("Missing aggregate CPU counters")?,
        cores,
        memory: memory(meminfo)?,
        oom_kills,
        memory_activity,
        pressure,
        pressure_totals,
        network: network.finish(),
        block_io: block_io.finish(),
        mounts,
        mount_coverage: mount_section.coverage(),
        capacity_coverage: capacity_section.coverage(),
        processes: processes.finish()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rustmush_tui_refused_channel_explains_the_character_requirement() {
        let denied = anyhow::Error::new(russh::Error::ChannelOpenFailure(
            russh::ChannelOpenFailure::AdministrativelyProhibited,
        ))
        .context("Opening SSH channel for RustMUSH TUI snapshot");
        let error = tui_probe_error(denied);
        assert!(error.to_string().contains("Connect a character first"));
        assert!(error.downcast_ref::<russh::Error>().is_some());
        assert_eq!(
            tui_probe_error(anyhow::anyhow!("other")).to_string(),
            "other"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn rustmush_tui_probes_share_spacing_even_after_cancellation() {
        let slot = Default::default();
        let first = TuiProbe::begin(&slot).await;
        let mut second = Box::pin(TuiProbe::begin(&slot));

        assert!(
            time::timeout(Duration::from_secs(1), &mut second)
                .await
                .is_err()
        );
        drop(first);
        let started = time::Instant::now();
        assert!(
            time::timeout(Duration::from_millis(100), second)
                .await
                .is_err()
        );
        let _next = TuiProbe::begin(&slot).await;
        assert_eq!(started.elapsed(), Duration::from_millis(200));
    }

    #[test]
    fn rustmush_tui_wait_caps_channel_use_even_at_the_longest_timeout() {
        for seconds in 1..=3600 {
            let timeout = Duration::from_secs(seconds);
            let mut elapsed = Duration::ZERO;
            for samples in 1..=32 {
                let delay = tui_probe_delay(samples, timeout);
                assert!(delay >= Duration::from_millis(500));
                elapsed += delay;
            }
            assert!(elapsed > timeout);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn health_queue_timeout_does_not_start_the_request() {
        let lock = tokio::sync::Mutex::new(());
        let _held = lock.lock().await;
        let (_connection, lease) = watch::channel(());
        let started = time::Instant::now();
        let result: Result<()> = run_queued(lease, lock.lock(), async {
            panic!("a request timed out in the queue must never start")
        })
        .await;
        let error = result.unwrap_err();
        assert_eq!(started.elapsed(), QUEUE_TIMEOUT);
        assert!(matches!(error.downcast_ref(), Some(HealthTimeout::Queue)));
        assert!(is_health_timeout(&error));
    }

    #[tokio::test(start_paused = true)]
    async fn retiring_the_lease_cancels_a_queued_health_request() {
        let lock = tokio::sync::Mutex::new(());
        let held = lock.lock().await;
        let (connection, lease) = watch::channel(());
        let retire = async {
            time::sleep(DEADLINE).await;
            drop(connection);
        };
        let query = run_queued(lease, lock.lock(), async {
            panic!("the retired request must never run")
        });
        let ((), result): ((), Result<()>) = tokio::join!(retire, query);
        let error = result.unwrap_err();
        assert!(error.to_string().contains("connection closed or changed"));
        assert!(!is_health_timeout(&error));
        drop(held);
        assert!(lock.try_lock().is_ok());
    }

    fn filesystem_reply(records: &str) -> Result<Snapshot> {
        parse(
            format!(
                "w11term-health-v1\nuptime\t105.5\nload\t1\t2\t3\ncpu\tcpu\t10\t0\t20\t50\n\
                 memory\tMemTotal\t8192\nmemory\tMemFree\t2048\n{records}\
                 process-units\t105.5\t100\t4096\nprocess-linked\t42\t1\t100\t5\t2\t8\tworker\t0\n\
                 process-end\tcomplete\nend\n"
            )
            .as_bytes(),
        )
    }

    #[test]
    fn filesystem_markers_preserve_mount_visibility_and_capacity() {
        let snapshot = filesystem_reply(
            "mount\t4\t/stacked\text4\t8:1\nmount\t5\t/stacked\txfs\t8:2\nmount-end\tcomplete\n\
             space\t100\t30\t60\t/stacked\nspace-end\tcomplete\n",
        )
        .unwrap();
        assert_eq!(snapshot.mount_coverage, Some(FilesystemScan::Complete));
        assert_eq!(snapshot.capacity_coverage, Some(FilesystemScan::Complete));
        assert_eq!(snapshot.mounts.len(), 2);
        assert!(snapshot.mounts[0].space.is_none());
        assert_eq!(snapshot.mounts[1].space.as_ref().unwrap().used, 30);
    }

    #[test]
    fn mount_inodes_track_the_visible_mount_without_losing_byte_readings() {
        let snap = filesystem_reply(
            "mount\t1\t/\text4\nmount\t2\t/\txfs\nmount\t3\t/new\\040files\text4\n\
             space-inodes\t123\t23\t100\t400\t0\t/\n\
             space-inodes\t100\t5\t95\t18446744073709551614\t1\t/new files\nspace-end\ttimed-out\n",
        )
        .unwrap();
        assert_eq!(snap.capacity_coverage, Some(FilesystemScan::TimedOut));
        assert!(snap.mounts[0].inodes.is_none());
        assert_eq!(snap.root_space().unwrap().available, 100);
        assert_eq!(snap.root_inodes().unwrap().used_percent(), 100);
        assert_eq!(
            snap.root_inodes().unwrap().label(),
            "Inodes exhausted · 0 of 400 free"
        );
        assert_eq!(snap.mounts[2].inodes.unwrap().used_percent(), 99);
        for pair in [
            "0\t0",
            "12\t13",
            "18446744073709551615\t0",
            "-\t-",
            "100\tbad",
        ] {
            let sample = filesystem_reply(&format!(
                "mount\t7\t/\txfs\nspace-inodes\t10\t3\t6\t{pair}\t/\n"
            ))
            .unwrap();
            assert!(sample.root_inodes().is_none());
            assert_eq!(sample.root_space().unwrap().available, 6);
        }
    }

    #[test]
    fn root_space_uses_only_the_visible_root_even_with_partial_coverage() {
        let snapshot = filesystem_reply(
            "mount\t4\t/\text4\t8:1\nmount\t6\t/\txfs\t8:2\nmount\t7\t/data\txfs\t8:3\n\
             mount-end\tpartial\nspace\t100\t30\t60\t/\nspace\t300\t1\t299\t/data\n\
             space-end\ttimed-out\n",
        )
        .unwrap();
        let root = snapshot.root_space().unwrap();
        assert_eq!(root.available, 60);
        assert_eq!(root.used_percent(), Some(34));
        for records in [
            "mount\t4\t/data\txfs\nspace\t100\t30\t60\t/data\n",
            "mount\t4\t/\txfs\nspace-end\ttimed-out\n",
            "mount\t4\t/\txfs\nspace\t100\t30\t71\t/\n",
        ] {
            assert!(filesystem_reply(records).unwrap().root_space().is_none());
        }
    }

    #[test]
    fn filesystem_partial_and_timed_out_status_leave_other_resources_usable() {
        let snapshot = filesystem_reply(
            "mount\t4\t/\text4\t8:1\nmount-end\tpartial\n\
             space\t100\t30\t60\t/\nspace-end\ttimed-out\n",
        )
        .unwrap();
        assert_eq!(snapshot.mount_coverage, Some(FilesystemScan::Partial));
        assert_eq!(snapshot.capacity_coverage, Some(FilesystemScan::TimedOut));
        assert_eq!(snapshot.mounts[0].space.as_ref().unwrap().available, 60);
        assert_eq!(snapshot.load, [1.0, 2.0, 3.0]);
        assert_eq!(snapshot.cpu, CpuTicks([10, 0, 20, 50, 0, 0, 0, 0]));
        assert_eq!(snapshot.memory.total, 8192 * 1024);
        let Processes::Sample(processes) = snapshot.processes else {
            panic!("expected a process sample");
        };
        assert_eq!(processes.readings(None).iter().next().unwrap().0.pid, 42);

        let unavailable =
            filesystem_reply("mount-end\tunavailable\nspace-end\tunavailable\n").unwrap();
        assert_eq!(
            unavailable.mount_coverage,
            Some(FilesystemScan::Unavailable)
        );
        assert_eq!(
            unavailable.capacity_coverage,
            Some(FilesystemScan::Unavailable)
        );
        assert!(unavailable.mounts.is_empty());
    }

    #[test]
    fn filesystem_row_caps_drop_whole_excess_records() {
        let mounts: String = (1..=MAX_FILESYSTEM_ROWS)
            .map(|id| format!("mount\t{id}\t/\tx\n"))
            .collect();
        let spaces = "space\t2\t1\t1\t/\n".repeat(MAX_FILESYSTEM_ROWS);
        let snapshot = filesystem_reply(&format!(
            "{mounts}mount\tnot-a-mount\nmount-end\tcomplete\n\
             {spaces}space\t99\t1\t98\t/\n"
        ))
        .unwrap();
        assert!(mounts.len() < MAX_FILESYSTEM_BYTES && spaces.len() < MAX_FILESYSTEM_BYTES);
        assert_eq!(snapshot.mounts.len(), MAX_FILESYSTEM_ROWS);
        assert_eq!(snapshot.mount_coverage, Some(FilesystemScan::Partial));
        assert_eq!(snapshot.capacity_coverage, Some(FilesystemScan::Partial));
        assert_eq!(
            snapshot
                .mounts
                .last()
                .unwrap()
                .space
                .as_ref()
                .unwrap()
                .total,
            2
        );
    }

    #[test]
    fn filesystem_byte_budgets_include_line_breaks_and_are_independent() {
        let mount = "mount\t1\t/\tx\n";
        let prefix = "mount\t2\t/overflow\t";
        let one_byte_too_many = "x".repeat(MAX_FILESYSTEM_BYTES - mount.len() - prefix.len());
        let space = "space\t2\t1\t1\t/\n";
        let snapshot = filesystem_reply(&format!(
            "{mount}{prefix}{one_byte_too_many}\nmount-end\tcomplete\n\
             {space}space-end\tcomplete\n"
        ))
        .unwrap();
        assert_eq!(snapshot.mounts.len(), 1);
        assert_eq!(snapshot.mount_coverage, Some(FilesystemScan::Partial));
        assert_eq!(snapshot.capacity_coverage, Some(FilesystemScan::Complete));
        assert_eq!(snapshot.mounts[0].space.as_ref().unwrap().total, 2);

        let prefix = "space\t3\t1\t2\t/";
        let exact_fit = "x".repeat(MAX_FILESYSTEM_BYTES - space.len() - prefix.len() - 1);
        let snapshot = filesystem_reply(&format!(
            "{mount}mount-end\tcomplete\n\
             {space}{prefix}{exact_fit}\nspace-end\tcomplete\n"
        ))
        .unwrap();
        assert_eq!(snapshot.capacity_coverage, Some(FilesystemScan::Complete));
        let overflowed = filesystem_reply(&format!(
            "{mount}mount-end\tcomplete\n\
             {space}{prefix}{exact_fit}\nspace\t99\t1\t98\t/\nspace-end\tcomplete\n"
        ))
        .unwrap();
        assert_eq!(overflowed.mount_coverage, Some(FilesystemScan::Complete));
        assert_eq!(overflowed.capacity_coverage, Some(FilesystemScan::Partial));
        assert_eq!(overflowed.mounts[0].space.as_ref().unwrap().total, 2);
    }

    #[test]
    fn filesystem_markers_degrade_contradictory_sections_without_promoting_them() {
        let snapshot = filesystem_reply(
            "mount\t4\t/\tx\nmount-end\tunavailable\nmount-end\tcomplete\n\
             mount\t5\t/late\tx\nspace-end\tcomplete\textra\n",
        )
        .unwrap();
        assert_eq!(snapshot.mounts.len(), 1);
        assert_eq!(snapshot.mount_coverage, Some(FilesystemScan::Partial));
        assert_eq!(snapshot.capacity_coverage, Some(FilesystemScan::Partial));
        assert!(filesystem_reply("mount\tinvalid\t/\tx\n").is_err());
        assert!(filesystem_reply("space\tinvalid\t1\t1\t/\n").is_err());
    }

    #[test]
    fn a_framed_partial_process_scan_keeps_complete_rows_and_resource_metrics() {
        let snapshot = parse(
            b"w11term-health-v1\n\
            uptime\t105.50\nload\t1\t2\t3\ncpu\tcpu\t10\t0\t20\t50\n\
            memory\tMemTotal\t8192\nmemory\tMemAvailable\t4096\nmemory\tMemFree\t2048\n\
            process-units\t105.50\t100\t4096\n\
            process-linked\t42\t1\t100\t5\t2\t8\tworker\t0\n\
            process-end\tpartial\nend\n",
        )
        .unwrap();
        let Processes::Sample(processes) = &snapshot.processes else {
            panic!("expected a partial process sample");
        };
        assert!(processes.partial);
        let readings = processes.readings(None);
        assert_eq!(
            readings
                .iter()
                .map(|(process, _)| (process.pid, process.name.as_str()))
                .collect::<Vec<_>>(),
            [(42, "worker")]
        );
        assert_eq!(snapshot.load, [1.0, 2.0, 3.0]);
        assert_eq!(snapshot.cpu, CpuTicks([10, 0, 20, 50, 0, 0, 0, 0]));
        assert_eq!(snapshot.memory.used(), 4096 * 1024);
    }

    #[test]
    fn memory_activity_preserves_fractional_rates_and_ignores_unusable_counters() {
        let boot = "9bad41f7-3825-4cc5-b7e9-28eba53a1615";
        let another = "9bad41f7-3825-4cc5-b7e9-28eba53a1616";
        let sample = |boot: Option<&str>, uptime: &str, counters: &str| {
            let boot = boot.map_or_else(String::new, |id| format!("boot-id\t{id}\n"));
            parse(format!(
                "w11term-health-v1\n{boot}uptime\t{uptime}\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t0\t100\nmemory\tMemTotal\t8\nmemory\tMemFree\t4\n{counters}end\n"
            ).as_bytes()).unwrap()
        };
        let counters = "memory-activity\tpswpin\t101\nmemory-activity\tpswpout\t220\nmemory-activity\tpgmajfault\t300\n";
        let before = sample(Some(boot), "100.10", counters);
        let after = sample(
            Some(boot),
            "105.35",
            "memory-activity\tpswpin\t102\nmemory-activity\tpswpout\t10\nmemory-activity\tpgmajfault\t300\n",
        );
        let activity = after.memory_activity(Some(&before));
        assert_eq!(activity.swap_in_millipages_per_second, Some(190));
        assert_eq!(activity.swap_out_millipages_per_second, None);
        assert_eq!(activity.major_millifaults_per_second, Some(0));
        for skipped in [
            sample(Some(boot), "100.10", counters),
            sample(Some(boot), "131.10", counters),
            sample(Some(boot), "90", counters),
            sample(Some(boot), "105.35", ""),
            sample(Some(another), "105.35", counters),
            sample(None, "105.35", counters),
        ] {
            assert!(!skipped.memory_activity(Some(&before)).available());
        }
        assert!(!after.memory_activity(None).available());
    }

    #[test]
    fn oom_kills_require_two_counters_on_the_same_known_boot() {
        let boot = "9bad41f7-3825-4cc5-b7e9-28eba53a1615";
        let another = "9bad41f7-3825-4cc5-b7e9-28eba53a1616";
        let sample = |boot: Option<&str>, uptime, kills: Option<u64>| {
            let boot = boot.map_or_else(String::new, |id| format!("boot-id\t{id}\n"));
            let kills = kills.map_or_else(String::new, |count| format!("oom-kill\t{count}\n"));
            parse(format!(
                "w11term-health-v1\n{boot}uptime\t{uptime}\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t0\t100\nmemory\tMemTotal\t8\nmemory\tMemFree\t4\n{kills}end\n"
            ).as_bytes()).unwrap()
        };
        let before = sample(Some(boot), 100, Some(u64::MAX - 3));
        let after = sample(Some(boot), 105, Some(u64::MAX));
        assert_eq!(after.oom_kill_delta(&before), Some(3));
        assert_eq!(after.oom_kill_delta(&after), Some(0));
        assert_eq!(before.oom_kills, Some(u64::MAX - 3));
        for noncomparable in [
            sample(Some(boot), 110, Some(0)),
            sample(Some(boot), 110, None),
            sample(Some(boot), 5, Some(u64::MAX)),
            sample(Some(another), 110, Some(u64::MAX)),
            sample(None, 110, Some(u64::MAX)),
        ] {
            assert_eq!(noncomparable.oom_kill_delta(&before), None);
        }
        let no_id = sample(None, 105, Some(2));
        assert_eq!(no_id.oom_kill_delta(&no_id), None);
    }

    #[test]
    fn health_counters_require_compatible_boots_even_when_uptime_increases() {
        let read = |boot_id: &str, uptime, work| {
            parse(
                format!(
                    "w11term-health-v1\nboot-id\t{boot_id}\nuptime\t{uptime}\nload\t0\t0\t0\ncpu\tcpu\t{work}\t0\t0\t100\nmemory\tMemTotal\t8\nmemory\tMemFree\t4\nend\n"
                ).as_bytes()
            )
        };
        let boot = "0b95c6a7-b869-42c8-9a3c-061d23ac6001";
        let previous = read(boot, 100, 100).unwrap();
        let next = read(boot, 105, 110).unwrap();
        let rebooted = read("0b95c6a7-b869-42c8-9a3c-061d23ac6002", 110, 120).unwrap();
        assert_eq!(previous.boot_id.as_deref(), Some(boot));
        assert_eq!(next.cpu_usage(Some(&previous)).total, Some(100));
        assert_eq!(rebooted.cpu_usage(Some(&next)).total, None);
        assert!(read("00000000-0000-0000-0000-000000000000", 110, 120).is_err());
    }

    #[test]
    fn two_busy_cores_are_visible_beneath_a_quiet_aggregate() {
        let aggregate_before = CpuTicks([1000, 0, 0, 2400, 0, 0, 0, 0]);
        let aggregate_after = CpuTicks([1200, 0, 0, 3000, 0, 0, 0, 0]);
        assert_eq!(aggregate_after.utilization(aggregate_before), Some(25));
        let core = CpuTicks([50, 0, 0, 150, 0, 0, 0, 0]);
        assert_eq!(
            CpuTicks([150, 0, 0, 150, 0, 0, 0, 0]).utilization(core),
            Some(100)
        );
        assert_eq!(
            CpuTicks([50, 0, 0, 250, 0, 0, 0, 0]).utilization(core),
            Some(0)
        );
        assert_eq!(core.utilization(core), None);
        assert_eq!(CpuTicks([4; 8]).utilization(core), None);
    }

    #[test]
    fn memory_and_mounts_keep_the_reported_measurement_basis() {
        let snapshot = parse(b"w11term-health-v1\n\
            uptime\t124.51\nload\t0.52\t1.64\t2.33\ncpu\tcpu\t50\t0\t15\t108\n\
            cpu\tcpu4\t50\t0\t15\t108\nmemory\tMemTotal\t8192\nmemory\tMemAvailable\t4096\n\
            memory\tMemFree\t2048\nmemory\tCached\t1024\nmemory\tSReclaimable\t512\n\
            memory\tShmem\t256\nmemory\tBuffers\t128\nmemory\tSwapTotal\t1024\nmemory\tSwapFree\t768\n\
            mount\t17\t/\text4\t8:1\nmount\t21\t/media/New\\040Drive\txfs\t259:2\nmount\t28\t/net\tnfs4\n\
            space\t100\t50\t40\t/\nspace\t500\t123\t377\t/media/New Drive\nend\n").unwrap();
        assert_eq!(snapshot.uptime_seconds, 124);
        assert!(!snapshot.pressure.available());
        assert_eq!(snapshot.cores.keys().copied().collect::<Vec<_>>(), [4]);
        assert_eq!(snapshot.memory.used(), 4096 * 1024);
        assert_eq!(snapshot.memory.cache, 1280 * 1024);
        assert_eq!(
            snapshot.memory.swap_total - snapshot.memory.swap_free,
            256 * 1024
        );
        assert_eq!(
            snapshot.mounts[0].space.as_ref().unwrap().used_percent(),
            Some(56)
        );
        assert_eq!(snapshot.mounts[1].path.display(), "/media/New Drive");
        assert_eq!(snapshot.mounts[0].device_number, Some((8, 1)));
        assert_eq!(snapshot.mounts[1].device_number, Some((259, 2)));
        assert_eq!(snapshot.mounts[2].device_number, None);
        assert_eq!(snapshot.mounts[1].space.as_ref().unwrap().total, 500);
        assert!(snapshot.mounts[2].space.is_none());
        assert_eq!(snapshot.mount_coverage, None);
        assert_eq!(snapshot.capacity_coverage, None);
    }

    #[test]
    fn optional_stall_records_keep_zero_and_distinguish_missing_windows() {
        let snapshot = parse(
            b"w11term-health-v1\n\
            uptime\t42\nload\t1\t2\t3\ncpu\tcpu\t10\t0\t20\t50\nmemory\tMemTotal\t8096\nmemory\tMemFree\t4096\n\
            pressure\tcpu\tfull avg10=99.99 avg60=20.00 avg300=10.00 total=1\n\
            pressure\tcpu\tsome avg10=15.25 avg60=3.00 avg300=0.00 total=6000\n\
            pressure\tmemory\tsome avg60=4.50 avg10=6.25 avg300=1.00 total=7000\n\
            pressure\tmemory\tfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n\
            pressure\tio\tsome avg10=NaN avg60=0 avg300=0 total=0\n\
            pressure\tio\tsome avg10=-1 avg60=0 avg300=0 total=0\n\
            pressure\tio\tsome avg10=10 avg60=0 avg300=100.01 total=0\n\
            pressure\tio\tsome avg10=0 avg10=1 avg60=0 avg300=0 total=0\n\
            pressure\tio\tfull avg10=0 avg60=0 total=0\n\
            pressure\tirq\tfull avg10=10 avg60=0 avg300=0 total=0\nend\n",
        )
        .unwrap();

        assert_eq!(snapshot.pressure.cpu_some, Some([15.25, 3.0, 0.0]));
        assert_eq!(snapshot.pressure.memory.some, Some([6.25, 4.5, 1.0]));
        assert_eq!(snapshot.pressure.memory.full, Some([0.0; 3]));
        assert_eq!(snapshot.pressure.io, ResourceStalls::default());
        assert!(snapshot.pressure.available());
    }

    #[test]
    fn truncated_frames_and_nonfinite_loads_are_rejected() {
        assert!(parse(b"w11term-health-v1\nuptime\t12\n").is_err());
        assert!(parse(b"w11term-health-v1\nload\tNaN\t0\t0\nend\n").is_err());
    }

    #[test]
    fn mount_inventory_keeps_non_utf8_path_bytes_for_navigation() {
        let snapshot = parse(b"w11term-health-v1\nuptime\t1.0\nload\t0\t0\t0\ncpu\tcpu\t1\t2\t3\t4\nmemory\tMemTotal\t8\nmemory\tMemFree\t4\nmount\t8\t/a\\040b\xff\tfuse\nend\n").unwrap();
        assert_eq!(snapshot.mounts[0].path.as_bytes(), b"/a b\xff");
    }
}
