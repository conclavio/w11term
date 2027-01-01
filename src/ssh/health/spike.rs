//! Thresholds shared by the SSH Health sidebar and control clients.
use super::{
    DiskUnit, HISTORY_INTERVAL, Memory, Mount, NetworkSample, PacketProblemReading, PacketProblems,
    PressureSeries, PressureStalls, ProcessScope, Report, ReportSample, Snapshot, Target,
    memory_activity,
};
use crate::events::HealthSpike as Hit;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, Local};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::time::{self, Instant};

mod device;
pub use device::DeviceKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Cpu,
    Core,
    Ram,
    RamAvailable,
    Swap,
    MemoryActivity(memory_activity::Metric),
    Root,
    RootInodes,
    Mount(DiskUnit, Option<MountKey>),
    AnyDeviceBusy,
    DeviceBusy(Option<DeviceKey>),
    DeviceReadWait(Option<DeviceKey>),
    DeviceWriteWait(Option<DeviceKey>),
    Oom,
    PacketProblems(Option<InterfaceKey>),
    NetworkRx(Option<InterfaceKey>),
    NetworkTx(Option<InterfaceKey>),
    Pressure(PressureSeries),
}

/// Pin a device on this boot without retaining a display name or using a
/// lossy conversion for Linux names that are not UTF-8.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InterfaceKey {
    index: u32,
    identity: [u8; 32],
}

impl InterfaceKey {
    fn binding(snapshot: &Snapshot, index: u32) -> Option<(Self, &[u8])> {
        let boot = snapshot.boot_id.as_deref()?;
        if !crate::linux_boot::valid_boot_id(boot) {
            return None;
        }
        let name = snapshot.network.as_ref()?.unique_name(index)?;
        let mut hash = Sha256::new();
        hash.update(boot.as_bytes());
        hash.update(index.to_le_bytes());
        hash.update(name);
        let key = Self {
            index,
            identity: hash.finalize().into(),
        };
        Some((key, name))
    }

    pub fn new(snapshot: &Snapshot, name: &[u8], index: u32) -> Option<Self> {
        let (key, actual) = Self::binding(snapshot, index)?;
        (actual == name).then_some(key)
    }

    pub fn index(self) -> u32 {
        self.index
    }

    pub fn resolve(self, snapshot: &Snapshot) -> Option<&[u8]> {
        let (key, name) = Self::binding(snapshot, self.index)?;
        (self == key).then_some(name)
    }

    fn samples<'a>(
        self,
        current: &'a Snapshot,
        previous: &'a Snapshot,
    ) -> Option<(&'a NetworkSample, &'a NetworkSample, &'a [u8])> {
        if !adjacent(current, previous) {
            return None;
        }
        let name = self.resolve(current)?;
        self.resolve(previous)?;
        let now = current.network.as_ref()?;
        let before = previous.network.as_ref()?;
        now.adjacent_for_spike(before)
            .then_some((now, before, name))
    }

    fn hit(self, current: &Snapshot, previous: &Snapshot) -> Option<Hit> {
        let (now, before, name) = self.samples(current, previous)?;
        let PacketProblemReading::Counted(delta) = now.packet_problems(Some(before), name) else {
            return None;
        };
        if delta == PacketProblems::default() {
            return None;
        }
        Some(Hit::PacketProblems {
            ifindex: self.index,
            receive_errors: delta.receive_errors,
            receive_drops: delta.receive_drops,
            transmit_errors: delta.transmit_errors,
            transmit_drops: delta.transmit_drops,
        })
    }
}

/// Compact, connection-local identity for a selected mount. A path can be
/// reused, and the kernel can recycle a mount ID. Keep the raw path (including
/// non-UTF-8 bytes), boot and device in the comparison, out of event payloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MountKey {
    id: u32,
    identity: [u8; 32],
}

impl MountKey {
    pub fn new(snapshot: &Snapshot, mount: &Mount) -> Self {
        let mut hash = Sha256::new();
        hash.update(snapshot.boot_id.as_deref().unwrap_or_default().as_bytes());
        hash.update([0]);
        hash.update(mount.filesystem.as_bytes());
        hash.update([0]);
        if let Some((major, minor)) = mount.device_number {
            hash.update([1]);
            hash.update(major.to_le_bytes());
            hash.update(minor.to_le_bytes());
        } else {
            hash.update([0]);
        }
        hash.update(mount.path.as_bytes());
        Self {
            id: mount.id,
            identity: hash.finalize().into(),
        }
    }

    pub fn id(self) -> u32 {
        self.id
    }

    pub fn resolve(self, snapshot: &Snapshot) -> Option<&Mount> {
        let mount = snapshot.mounts.iter().find(|item| item.id == self.id)?;
        (snapshot.visible_at(mount.path.as_bytes())?.id == self.id
            && Self::new(snapshot, mount) == self)
            .then_some(mount)
    }
}

impl Mount {
    /// df's available byte count excludes blocks reserved for privileged
    /// callers. A zero-capacity pseudo-filesystem has no useful space gauge.
    pub fn watch_free(&self, unit: DiskUnit) -> Option<u64> {
        match unit {
            DiskUnit::Space => self
                .space
                .filter(|space| space.total > 0 && space.is_consistent())
                .map(|space| space.available),
            DiskUnit::Inodes => Some(self.inodes?.free()),
        }
    }

    pub fn watch_percent(&self, unit: DiskUnit) -> Option<u8> {
        match unit {
            DiskUnit::Space => self
                .space
                .filter(super::Space::is_consistent)?
                .used_percent(),
            DiskUnit::Inodes => Some(self.inodes?.used_percent()),
        }
    }
}

/// Percentages, rates and waits trigger at or above the chosen value.
/// Free capacity triggers in the opposite direction, in bytes or individual inodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    BasisPoints(u16),
    AtMost(u64),
    BytesPerSecond(u64),
    /// Thousandths of a page or a major fault per second.
    Activity(u64),
    Micros(u64),
}

pub fn parse_activity_limit(text: &str) -> Result<u64> {
    let limit = super::saved::history::parse_thousandths(text.trim())?;
    ensure!(limit > 0, "Enter a rate of at least 0.001 per second");
    Ok(limit)
}

/// Parse decimal milliseconds exactly, down to the chart's microsecond precision.
pub fn parse_wait_limit(text: &str) -> Result<u64> {
    let text = text.trim();
    let amount = text.strip_suffix("ms").unwrap_or(text).trim_end();
    let (whole, fraction) = amount.split_once('.').unwrap_or((amount, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    ensure!(
        digits(whole) && digits(fraction) && fraction.len() <= 3,
        "Enter milliseconds with up to three decimal places, such as 2.5 ms"
    );
    let fraction = fraction.parse::<u64>()? * 10_u64.pow(3 - fraction.len() as u32);
    let micros = whole
        .parse::<u64>()
        .ok()
        .and_then(|ms| ms.checked_mul(1000))
        .and_then(|us| us.checked_add(fraction))
        .context("Disk wait limit is too large")?;
    ensure!(micros > 0, "Enter a wait of at least 0.001 ms");
    Ok(micros)
}

pub fn parse_rate_limit(text: &str) -> Result<u64> {
    let text = text.trim();
    let amount = text
        .strip_suffix("/s")
        .or_else(|| text.strip_suffix("/S"))
        .unwrap_or(text);
    let value = crate::byte_count::parse(amount)?.context("Enter a byte rate such as 10 MiB/s")?;
    ensure!(value > 0, "Enter a rate of at least 1 B/s");
    Ok(value)
}

pub fn format_rate_limit(value: u64) -> String {
    format!("{}/s", crate::byte_count::exact(value))
}

pub fn parse_free_limit(unit: DiskUnit, text: &str) -> Result<u64> {
    let text = text.trim();
    match unit {
        DiskUnit::Space => {
            crate::byte_count::parse(text)?.context("Enter a size in bytes, KiB, MiB or GiB")
        }
        DiskUnit::Inodes => {
            ensure!(
                !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()),
                "Enter a whole, nonnegative inode count"
            );
            text.parse().context("Inode count is too large")
        }
    }
}

pub fn format_free_limit(unit: DiskUnit, value: u64) -> String {
    match unit {
        DiskUnit::Space => crate::byte_count::exact(value),
        DiskUnit::Inodes => value.to_string(),
    }
}

#[derive(Clone, Copy)]
pub struct Rule {
    pub metric: Metric,
    pub limit: Limit,
}

/// Progress toward a run of matching observations. The default keeps the
/// original first-match behavior, including the very first gauge reading.
#[derive(Clone, Copy)]
pub struct Streak {
    required: u16,
    matched: u16,
}

// Use remote uptime so a clock change or a repeated snapshot cannot turn
// one observation into several. Allow ordinary polling jitter.
fn adjacent(current: &Snapshot, before: &Snapshot) -> bool {
    current.boot_id == before.boot_id && adjacent_clock(current.uptime, before.uptime)
}

fn adjacent_clock(now: Duration, before: Duration) -> bool {
    now > before && now - before < HISTORY_INTERVAL * 2
}

impl Default for Streak {
    fn default() -> Self {
        Self {
            required: 1,
            matched: 0,
        }
    }
}

impl Streak {
    pub fn new(required: u16) -> Result<Self> {
        anyhow::ensure!(required > 0, "Provide a positive consecutive sample count");
        Ok(Self {
            required,
            matched: 0,
        })
    }

    pub fn required(self) -> u16 {
        self.required
    }

    pub fn matched(self) -> u16 {
        self.matched
    }

    pub fn reset(&mut self) {
        self.matched = 0;
    }

    pub fn observe(
        &mut self,
        rule: Rule,
        current: &Snapshot,
        previous: Option<&Snapshot>,
        total: Option<u8>,
        cores: &[(u32, Option<u8>)],
    ) -> Option<Hit> {
        let hit = rule.check(current, previous, total, cores);
        if self.required == 1 {
            return hit;
        }
        let adjacent = previous.is_some_and(|before| adjacent(current, before));
        if hit.is_none() || !adjacent {
            self.reset();
        }
        let hit = hit?;
        // A gauge can start a new run after a gap. An interval measurement
        // spanning that gap needs a fresh baseline first.
        if !adjacent && matches!(rule.metric, Metric::Cpu | Metric::Core) {
            return None;
        }
        self.matched = self.matched.saturating_add(1);
        (self.matched >= self.required).then_some(hit)
    }
}

impl Rule {
    // The control client supplies only a literal mount point. Bind it once
    // when observed, even if this sample lacks its capacity measurements.
    fn bind_mount(&mut self, snapshot: &Snapshot, path: Option<&str>) {
        if let Metric::Mount(_, key @ None) = &mut self.metric
            && let Some(path) = path
            && let Some(mount) = snapshot.visible_at(path.as_bytes())
        {
            *key = Some(MountKey::new(snapshot, mount));
        }
    }

    // A control client names a device once. Never follow its name onto a
    // replacement interface, even if the first sample lacked packet counters.
    fn bind_interface(&mut self, snapshot: &Snapshot, interface_name: Option<&str>) {
        if let Metric::PacketProblems(key @ None)
        | Metric::NetworkRx(key @ None)
        | Metric::NetworkTx(key @ None) = &mut self.metric
            && let Some(name) = interface_name
            && let Some(network) = &snapshot.network
            && let Some((raw, index)) = network
                .identities()
                .find(|&(raw, _)| raw == name.as_bytes())
        {
            *key = InterfaceKey::new(snapshot, raw, index);
        }
    }

    /// Require the same verified interface on both sides of the interval.
    /// Byte counters can be measured even if the optional packet counters are absent.
    pub fn interface_rate(self, current: &Snapshot, previous: Option<&Snapshot>) -> Option<u64> {
        let key = match self.metric {
            Metric::NetworkRx(Some(key)) | Metric::NetworkTx(Some(key)) => key,
            _ => return None,
        };
        let (now, before, name) = key.samples(current, previous?)?;
        let (rx, tx) = now.rates(before, name)?;
        Some(if matches!(self.metric, Metric::NetworkRx(_)) {
            rx
        } else {
            tx
        })
    }

    // Saved charts tolerate wider gaps. A live watch must see adjacent probes
    // for both a hit and recovery, even for a single-interval threshold.
    pub fn activity_rate(
        self,
        current: &Snapshot,
        previous: Option<&Snapshot>,
    ) -> Option<(memory_activity::Metric, u64)> {
        let Metric::MemoryActivity(metric) = self.metric else {
            return None;
        };
        let before = previous.filter(|before| adjacent(current, before))?;
        Some((metric, current.memory_activity(Some(before)).get(metric)?))
    }

    pub fn check(
        self,
        current: &Snapshot,
        previous: Option<&Snapshot>,
        total: Option<u8>,
        cores: &[(u32, Option<u8>)],
    ) -> Option<Hit> {
        if let Limit::Activity(limit_thousandths) = self.limit {
            let (metric, rate_thousandths) = self.activity_rate(current, previous)?;
            if limit_thousandths == 0 || rate_thousandths < limit_thousandths {
                return None;
            }
            return Some(match metric {
                memory_activity::Metric::SwapIn => Hit::SwapIn {
                    rate_thousandths,
                    limit_thousandths,
                },
                memory_activity::Metric::SwapOut => Hit::SwapOut {
                    rate_thousandths,
                    limit_thousandths,
                },
                memory_activity::Metric::MajorFaults => Hit::MajorPageFaults {
                    rate_thousandths,
                    limit_thousandths,
                },
            });
        }
        if let Limit::Micros(limit) = self.limit {
            return self.device_wait_hit(current, previous, limit);
        }
        if let Limit::BytesPerSecond(limit_bytes_per_second) = self.limit {
            let bytes_per_second = self.interface_rate(current, previous)?;
            if limit_bytes_per_second == 0 || bytes_per_second < limit_bytes_per_second {
                return None;
            }
            return Some(match self.metric {
                Metric::NetworkRx(Some(key)) => Hit::NetworkRx {
                    ifindex: key.index,
                    bytes_per_second,
                    limit_bytes_per_second,
                },
                Metric::NetworkTx(Some(key)) => Hit::NetworkTx {
                    ifindex: key.index,
                    bytes_per_second,
                    limit_bytes_per_second,
                },
                _ => return None,
            });
        }
        if let Limit::AtMost(limit) = self.limit {
            let available = self.free(current)?;
            if available > limit {
                return None;
            }
            return Some(match self.metric {
                Metric::RamAvailable => Hit::RamAvailable {
                    available_bytes: available,
                    limit_bytes: limit,
                },
                Metric::Mount(DiskUnit::Space, Some(key)) => Hit::MountFree {
                    mount_id: key.id,
                    available_bytes: available,
                    limit_bytes: limit,
                },
                Metric::Mount(DiskUnit::Inodes, Some(key)) => Hit::MountFreeInodes {
                    mount_id: key.id,
                    free_inodes: available,
                    limit_inodes: limit,
                },
                _ => return None,
            });
        }
        let percentage = match self.metric {
            Metric::Core => return self.busiest(cores),
            Metric::AnyDeviceBusy | Metric::DeviceBusy(_) => {
                return self.device_hit(current, previous);
            }
            Metric::Pressure(series) => return self.pressure(series, &current.pressure),
            Metric::PacketProblems(key) => return key?.hit(current, previous?),
            // The history and the journal link retain older incidents. Only a
            // change between these two comparable probes should stop sampling.
            Metric::Oom => {
                let before = previous?;
                let kills = current.oom_kill_delta(before)?;
                return (kills > 0).then_some(Hit::Oom { count: kills });
            }
            _ => self.gauge(current, total),
        };
        self.percentage(percentage, None)
    }

    fn free(self, current: &Snapshot) -> Option<u64> {
        match self.metric {
            Metric::RamAvailable => Some(current.memory.available),
            Metric::Mount(unit, Some(key)) => key.resolve(current)?.watch_free(unit),
            _ => None,
        }
    }

    fn gauge(self, current: &Snapshot, total: Option<u8>) -> Option<u8> {
        match self.metric {
            Metric::Cpu => total,
            Metric::Ram => MemoryUsage::new(&current.memory).ram,
            Metric::Swap => MemoryUsage::new(&current.memory).swap,
            Metric::Root => current.root_used_percent(),
            Metric::RootInodes => current.root_inodes().map(|counts| counts.used_percent()),
            Metric::Mount(unit, Some(key)) => key.resolve(current)?.watch_percent(unit),
            _ => None,
        }
    }

    /// Missing counters are not evidence that an incident is over. A single
    /// hot core triggers a watch, but all cores must be measured to clear it.
    pub fn recovered(
        self,
        current: &Snapshot,
        previous: Option<&Snapshot>,
        total: Option<u8>,
        cores: &[(u32, Option<u8>)],
    ) -> bool {
        let limit_bp = match self.limit {
            Limit::Activity(limit) => {
                return self
                    .activity_rate(current, previous)
                    .is_some_and(|(_, rate)| rate < limit);
            }
            Limit::Micros(limit) => {
                return self
                    .device_wait(current, previous)
                    .is_some_and(|(_, wait)| wait < limit);
            }
            Limit::BytesPerSecond(limit) => {
                return self
                    .interface_rate(current, previous)
                    .is_some_and(|rate| rate < limit);
            }
            Limit::AtMost(limit) => return self.free(current).is_some_and(|n| n > limit),
            Limit::BasisPoints(bp) => bp,
        };
        let below = |value: u8| u16::from(value) * 100 < limit_bp;
        match self.metric {
            Metric::Core => {
                !cores.is_empty() && cores.iter().all(|(_, value)| value.is_some_and(below))
            }
            Metric::AnyDeviceBusy | Metric::DeviceBusy(_) => {
                self.device_recovered(current, previous)
            }
            Metric::Pressure(series) => series
                .ten_second_basis_points(&current.pressure)
                .is_some_and(|value| value < limit_bp),
            _ => self.gauge(current, total).is_some_and(below),
        }
    }

    fn pressure(self, series: PressureSeries, data: &PressureStalls) -> Option<Hit> {
        let Limit::BasisPoints(limit_bp) = self.limit else {
            return None;
        };
        let basis_points = series.ten_second_basis_points(data)?;
        (basis_points >= limit_bp).then_some(Hit::Pressure {
            series,
            basis_points,
            limit_basis_points: limit_bp,
        })
    }

    fn busiest(self, cores: &[(u32, Option<u8>)]) -> Option<Hit> {
        let (id, usage) = cores
            .iter()
            .filter_map(|&(id, value)| Some((id, value?)))
            .max_by_key(|&(id, usage)| (usage, std::cmp::Reverse(id)))?;
        self.percentage(Some(usage), Some(id))
    }

    fn percentage(self, percentage: Option<u8>, core: Option<u32>) -> Option<Hit> {
        let Limit::BasisPoints(limit_bp) = self.limit else {
            return None;
        };
        let limit = (limit_bp / 100) as u8;
        let percent = percentage.filter(|&value| value >= limit)?;
        Some(match self.metric {
            Metric::Cpu => Hit::Cpu { percent, limit },
            Metric::Core => Hit::Core {
                core: core?,
                percent,
                limit,
            },
            Metric::Ram => Hit::Ram { percent, limit },
            Metric::Swap => Hit::Swap { percent, limit },
            Metric::Root => Hit::Root { percent, limit },
            Metric::RootInodes => Hit::RootInodes { percent, limit },
            Metric::Mount(DiskUnit::Space, Some(key)) => Hit::Mount {
                mount_id: key.id,
                percent,
                limit,
            },
            Metric::Mount(DiskUnit::Inodes, Some(key)) => Hit::MountInodes {
                mount_id: key.id,
                percent,
                limit,
            },
            Metric::Oom
            | Metric::RamAvailable
            | Metric::MemoryActivity(_)
            | Metric::AnyDeviceBusy
            | Metric::DeviceBusy(_)
            | Metric::DeviceReadWait(_)
            | Metric::DeviceWriteWait(_)
            | Metric::Pressure(_)
            | Metric::Mount(_, None)
            | Metric::PacketProblems(_)
            | Metric::NetworkRx(_)
            | Metric::NetworkTx(_) => return None,
        })
    }
}

impl Snapshot {
    fn visible_at(&self, path: &[u8]) -> Option<&Mount> {
        self.mounts
            .iter()
            .rev()
            .find(|mount| mount.path.as_bytes() == path)
    }

    pub fn root_used_percent(&self) -> Option<u8> {
        self.root_space()?.used_percent()
    }

    /// Resolve a storage alert against its frozen snapshot. Directory scans
    /// use the same mount ID and device even when the path is overmounted.
    pub fn spike_mount(&self, hit: Hit) -> Option<(&Mount, DiskUnit)> {
        let visible = |mount_id| {
            let selected = self.mounts.iter().find(|item| item.id == mount_id)?;
            (self.visible_at(selected.path.as_bytes())?.id == mount_id).then_some(selected)
        };
        let (mount, unit, percent) = match hit {
            Hit::MountFree {
                mount_id,
                available_bytes,
                ..
            } => {
                let mount = visible(mount_id)?;
                return (mount.watch_free(DiskUnit::Space)? == available_bytes)
                    .then_some((mount, DiskUnit::Space));
            }
            Hit::MountFreeInodes {
                mount_id,
                free_inodes,
                ..
            } => {
                let mount = visible(mount_id)?;
                return (mount.watch_free(DiskUnit::Inodes)? == free_inodes)
                    .then_some((mount, DiskUnit::Inodes));
            }
            Hit::Root { percent, .. } => (self.visible_root()?, DiskUnit::Space, percent),
            Hit::RootInodes { percent, .. } => (self.visible_root()?, DiskUnit::Inodes, percent),
            Hit::Mount {
                mount_id, percent, ..
            }
            | Hit::MountInodes {
                mount_id, percent, ..
            } => {
                let selected = visible(mount_id)?;
                let unit = if matches!(hit, Hit::Mount { .. }) {
                    DiskUnit::Space
                } else {
                    DiskUnit::Inodes
                };
                (selected, unit, percent)
            }
            _ => return None,
        };
        (mount.watch_percent(unit)? == percent).then_some((mount, unit))
    }
}

#[derive(Clone, Copy, Default)]
pub struct MemoryUsage {
    pub ram: Option<u8>,
    pub swap: Option<u8>,
}

impl MemoryUsage {
    pub fn new(memory: &Memory) -> Self {
        Self {
            ram: used_percentage(memory.used(), memory.total),
            swap: used_percentage(
                memory.swap_total.saturating_sub(memory.swap_free),
                memory.swap_total,
            ),
        }
    }
}

fn used_percentage(used: u64, total: u64) -> Option<u8> {
    let used = u128::from(used.min(total));
    let total = u128::from(total);
    (total != 0).then(|| ((used * 100 + total / 2) / total) as u8)
}

pub(crate) struct Match {
    pub hit: Hit,
    pub samples: u32,
    pub sampled_at: DateTime<FixedOffset>,
    pub report: Report,
}

#[derive(Default)]
pub(crate) struct Selectors<'a> {
    pub mount_path: Option<&'a str>,
    pub interface_name: Option<&'a str>,
    pub device_name: Option<&'a str>,
}

impl Target {
    pub(crate) async fn wait_for_spike(
        &self,
        mut rule: Rule,
        mut streak: Streak,
        timeout: Duration,
        processes: ProcessScope,
        selectors: Selectors<'_>,
    ) -> Result<Match> {
        let mut lease = self.lease.clone();
        let observe = async {
            let mut previous: Option<ReportSample> = None;
            let mut samples = 0;
            loop {
                let next = Instant::now() + HISTORY_INTERVAL;
                let current = ReportSample {
                    // The sample before a hit is the baseline for process rates.
                    snapshot: self.sample(processes).await?.into(),
                    timestamp: Local::now().fixed_offset(),
                };
                samples += 1;
                let before = previous.as_ref().map(|s| s.snapshot.as_ref());
                rule.bind_mount(&current.snapshot, selectors.mount_path);
                rule.bind_interface(&current.snapshot, selectors.interface_name);
                rule.bind_device(&current.snapshot, selectors.device_name);
                let cpu = current.snapshot.cpu_usage(before);
                if let Some(hit) =
                    streak.observe(rule, &current.snapshot, before, cpu.total, &cpu.cores)
                {
                    return Ok(Match {
                        hit,
                        samples,
                        sampled_at: current.timestamp,
                        report: Report::new(self.endpoint(), current, previous, cpu, false),
                    });
                }
                previous = Some(current);
                // The probe releases the SSH Health queue before we sleep.
                // Start a fresh interval after a slow sample, with no burst of missed ticks.
                time::sleep_until(next).await;
            }
        };
        tokio::select! {
            biased;
            _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
            _ = time::sleep(timeout) => bail!("Timed out waiting for a matching SSH Health reading"),
            result = observe => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_needs_a_measured_value_strictly_below_the_original_limit() {
        let mut sample = sample_at(10);
        let core = Rule {
            metric: Metric::Core,
            limit: Limit::BasisPoints(9000),
        };
        assert!(!core.recovered(&sample, None, Some(1), &[]));
        for second in [None, Some(90), Some(91)] {
            assert!(!core.recovered(&sample, None, Some(1), &[(0, Some(1)), (1, second)]));
        }
        assert!(core.recovered(&sample, None, None, &[(0, Some(1)), (1, Some(89))]));
        let psi = Rule {
            metric: Metric::Pressure(PressureSeries::IoFull),
            limit: Limit::BasisPoints(50),
        };
        assert!(!psi.recovered(&sample, None, None, &[]));
        sample.pressure.io.full = Some([0.50, 0., 0.]);
        assert!(!psi.recovered(&sample, None, None, &[]));
        sample.pressure.io.full = Some([0.49, 0., 0.]);
        assert!(psi.recovered(&sample, None, None, &[]));
        let swap = Rule {
            metric: Metric::Swap,
            limit: Limit::BasisPoints(7500),
        };
        assert!(!swap.recovered(&sample, None, None, &[]));
    }

    #[test]
    fn root_inode_watch_uses_only_the_visible_root_counts_and_requires_measured_recovery() {
        let rule = Rule {
            metric: Metric::RootInodes,
            limit: Limit::BasisPoints(9000),
        };
        let sample = |root: &str| {
            super::super::parse(
                format!(
                    "w11term-health-v1\nuptime\t10\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t0\t5\n\
                     memory\tMemTotal\t8192\nmemory\tMemFree\t4096\n\
                     mount\t1\t/\text4\t8:1\nmount\t2\t/\txfs\t8:2\nmount\t3\t/other\text4\t8:3\n\
                     space-inodes\t100\t100\t0\t100\t0\t/other\n{root}\nend\n"
                )
                .as_bytes(),
            )
            .unwrap()
        };
        for row in [
            "space\t100\t100\t0\t/",
            "space-inodes\t100\t100\t0\t0\t0\t/",
            "space-inodes\t100\t100\t0\t100\t101\t/",
        ] {
            let missing = sample(row);
            assert!(rule.check(&missing, None, None, &[]).is_none());
            assert!(!rule.recovered(&missing, None, None, &[]));
        }
        let below = sample("space-inodes\t100\t100\t0\t1000\t101\t/");
        assert!(rule.check(&below, None, None, &[]).is_none());
        assert!(rule.recovered(&below, None, None, &[]));
        let at_limit = sample("space-inodes\t100\t1\t99\t1000\t100\t/");
        assert_eq!(
            rule.check(&at_limit, None, None, &[]),
            Some(Hit::RootInodes {
                percent: 90,
                limit: 90,
            })
        );
        assert!(!rule.recovered(&at_limit, None, None, &[]));
    }

    #[test]
    fn spike_scan_pins_the_visible_root_and_the_resource_that_triggered() {
        let snapshot = super::super::parse(
            b"w11term-health-v1\nuptime\t10\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t0\t5\n\
              memory\tMemTotal\t8192\nmemory\tMemFree\t4096\n\
              mount\t1\t/\text4\t8:1\nmount\t2\t/\txfs\t8:2\nmount\t3\t/var\text4\t8:3\n\
              space-inodes\t100\t85\t15\t100\t0\t/\nend\n",
        )
        .unwrap();
        for (hit, expected) in [
            (
                Hit::Root {
                    percent: 85,
                    limit: 75,
                },
                DiskUnit::Space,
            ),
            (
                Hit::RootInodes {
                    percent: 100,
                    limit: 95,
                },
                DiskUnit::Inodes,
            ),
        ] {
            let (mount, unit) = snapshot.spike_mount(hit).unwrap();
            assert_eq!((mount.id, mount.device_number), (2, Some((8, 2))));
            assert!(mount.path.is_root());
            assert_eq!(unit, expected);
        }
        assert!(
            snapshot
                .spike_mount(Hit::Root {
                    percent: 100,
                    limit: 95
                })
                .is_none()
        );
        assert!(snapshot.spike_mount(Hit::Oom { count: 1 }).is_none());
        assert!(
            sample_at(10)
                .spike_mount(Hit::RootInodes {
                    percent: 100,
                    limit: 95
                })
                .is_none()
        );
    }

    #[test]
    fn consecutive_gauges_restart_on_miss_missing_boot_change_duplicate_and_gap() {
        let mut streak = Streak::new(2).unwrap();
        let rule = Rule {
            metric: Metric::Pressure(PressureSeries::IoFull),
            limit: Limit::BasisPoints(50),
        };
        let mut previous = None;
        for (tick, boot, value, matched) in [
            (10, "a", Some(0.50), 1),
            (15, "a", Some(0.49), 0),
            (20, "a", Some(0.50), 1),
            (25, "a", None, 0),
            (30, "a", Some(0.50), 1),
            (35, "b", Some(0.50), 1),
            (35, "b", Some(0.50), 1),
            (45, "b", Some(0.50), 1),
            (50, "b", Some(0.75), 2),
        ] {
            let mut sample = sample_at(tick);
            sample.boot_id = Some(boot.into());
            sample.pressure.io.full = value.map(|v| [v, 0., 0.]);
            let hit = streak.observe(rule, &sample, previous.as_ref(), None, &[]);
            assert_eq!(streak.matched(), matched);
            assert_eq!(hit.is_some(), matched == 2);
            if let Some(Hit::Pressure { basis_points, .. }) = hit {
                assert_eq!(basis_points, 75);
            }
            previous = Some(sample);
        }
    }

    fn sample_at(seconds: u64) -> Snapshot {
        super::super::parse(format!(
            "w11term-health-v1\nuptime\t{seconds}\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t0\t5\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\nend\n"
        ).as_bytes()).unwrap()
    }

    fn disks_at(seconds: u64, rows: &[&[u8]]) -> Snapshot {
        let mut sample = sample_at(seconds);
        sample.boot_id = Some("01888225-d35a-4c43-ade9-184f8a99bc8c".into());
        let mut decoder = super::super::block_io::Decoder::default();
        for row in rows {
            decoder.record(row);
        }
        decoder.record(format!("block-io-end\t{seconds}\tcomplete").as_bytes());
        sample.block_io = decoder.finish();
        sample
    }

    const BUSY: Rule = Rule {
        metric: Metric::AnyDeviceBusy,
        limit: Limit::BasisPoints(9000),
    };
    const VDA: &[u8] = b"block-io\t8\t0\tvda\t1\t0\t0\t100\t0";
    const VDB: &[u8] = b"block-io\t8\t16\tvdb\t2\t0\t0\t200\t0";
    const HOT: &[u8] = b"block-io\t8\t0\tvda\t1\t0\t0\t4600\t0";

    #[test]
    fn disk_wait_limit_parses_positive_decimal_milliseconds_exactly() {
        for (input, micros) in [
            ("10", 10000),
            ("0.001", 1),
            ("1.2 ms", 1200),
            (" 1.23ms ", 1230),
            ("2.125ms", 2125),
            ("18446744073709551.615", u64::MAX),
        ] {
            assert_eq!(parse_wait_limit(input).unwrap(), micros, "{input}");
        }
        for input in [
            "",
            "ms",
            "0",
            "0.000ms",
            ".5",
            "5.",
            "+1",
            "-1",
            "1e1",
            "0.0001",
            "1.0.0",
            "15 us",
            "5 s",
            "18446744073709551.616",
            "18446744073709552",
            "18446744073709551616",
        ] {
            assert!(parse_wait_limit(input).is_err(), "{input}");
        }
    }

    fn timed_disk(
        tick: u64,
        seq: u64,
        reads: u64,
        read_ms: u64,
        writes: u64,
        write_ms: u64,
    ) -> Snapshot {
        let row = format!(
            "block-io\t8\t0\tvda\t{seq}\t{reads}\t{writes}\t{}\t0\t{reads}\t{read_ms}\t{writes}\t{write_ms}\t0",
            read_ms + write_ms
        );
        disks_at(tick, &[row.as_bytes()])
    }

    #[test]
    fn disk_wait_watches_separate_directions_and_require_consecutive_measured_intervals() {
        let start = timed_disk(10, 1, 0, 0, 0, 0);
        let first = timed_disk(15, 1, 2, 21, 1, 1);
        let idle = timed_disk(20, 1, 2, 21, 2, 16);
        let next = timed_disk(25, 1, 4, 42, 2, 16);
        let last = timed_disk(30, 1, 6, 63, 2, 16);
        let fast = timed_disk(35, 1, 7, 63, 2, 16);
        let mut read = Rule {
            metric: Metric::DeviceReadWait(None),
            limit: Limit::Micros(10500),
        };
        let mut write = Rule {
            metric: Metric::DeviceWriteWait(None),
            ..read
        };
        assert_eq!(read.device_wait(&first, Some(&start)), None);
        read.bind_device(&start, Some("vda"));
        write.bind_device(&start, Some("vda"));
        assert_eq!(BUSY.device_busy(&first, Some(&start)), Some(((8, 0), 0)));
        assert_eq!(
            write.device_wait(&first, Some(&start)),
            Some(((8, 0), 1000))
        );
        assert_eq!(write.check(&first, Some(&start), None, &[]), None);
        let hit = write.check(&idle, Some(&first), None, &[]).unwrap();
        assert_eq!(
            hit,
            Hit::DeviceWriteWait {
                major: 8,
                minor: 0,
                wait_micros: 15000,
                limit_micros: 10500
            }
        );
        assert_eq!(idle.spike_device(hit, Some(&first)).unwrap().name, b"vda");
        assert!(first.spike_device(hit, Some(&start)).is_none());
        let mut streak = Streak::new(2).unwrap();
        assert_eq!(streak.observe(read, &first, Some(&start), None, &[]), None);
        assert_eq!(streak.matched(), 1);
        assert_eq!(read.device_wait(&idle, Some(&first)), None);
        assert!(!read.recovered(&idle, Some(&first), None, &[]));
        assert_eq!(streak.observe(read, &idle, Some(&first), None, &[]), None);
        assert_eq!(streak.matched(), 0);
        assert_eq!(streak.observe(read, &next, Some(&idle), None, &[]), None);
        let hit = streak.observe(read, &last, Some(&next), None, &[]).unwrap();
        assert_eq!(
            hit,
            Hit::DeviceReadWait {
                major: 8,
                minor: 0,
                wait_micros: 10500,
                limit_micros: 10500
            }
        );
        assert_eq!(last.spike_device(hit, Some(&next)).unwrap().name, b"vda");
        assert!(!read.recovered(&last, Some(&next), None, &[]));
        assert_eq!(read.device_wait(&fast, Some(&last)), Some(((8, 0), 0)));
        assert!(read.recovered(&fast, Some(&last), None, &[]));
    }

    #[test]
    fn disk_wait_watches_never_follow_a_reused_device_or_count_missing_timing_as_recovery() {
        let start = timed_disk(10, 1, 1, 2, 1, 2);
        let replaced = timed_disk(15, 2, 2, 22, 2, 22);
        let later = timed_disk(20, 2, 3, 42, 3, 42);
        for metric in [Metric::DeviceReadWait(None), Metric::DeviceWriteWait(None)] {
            let mut rule = Rule {
                metric,
                limit: Limit::Micros(1000),
            };
            rule.bind_device(&start, Some("vda"));
            for bad in [
                &replaced,
                &disks_at(15, &[b"block-io\t8\t0\tvda\t1\t2\t2\t100\t0"]),
                &disks_at(
                    15,
                    &[b"block-io\t8\t0\tvda\t1\t2\t2\t100\t0\t2\t1\t2\t1\t0"],
                ),
                &timed_disk(15, 1, 0, 0, 0, 0),
                &timed_disk(20, 1, 2, 22, 2, 22),
            ] {
                assert_eq!(rule.device_wait(bad, Some(&start)), None);
                assert!(!rule.recovered(bad, Some(&start), None, &[]));
            }
            rule.bind_device(&replaced, Some("vda"));
            assert_eq!(rule.device_wait(&later, Some(&replaced)), None);
        }
    }

    #[test]
    fn busiest_device_uses_the_io_clock_and_each_intervals_own_winner() {
        let before = disks_at(10, &[VDA, VDB]);
        let mut now = disks_at(15, &[HOT, b"block-io\t8\t16\tvdb\t2\t0\t0\t4700\t0"]);
        now.uptime = Duration::from_secs(16);
        let mut streak = Streak::new(2).unwrap();
        assert_eq!(BUSY.device_busy(&now, Some(&before)), Some(((8, 0), 90)));
        assert_eq!(streak.observe(BUSY, &now, Some(&before), None, &[]), None);
        let next = disks_at(20, &[HOT, b"block-io\t8\t16\tvdb\t2\t0\t0\t9700\t0"]);
        let hit = streak.observe(BUSY, &next, Some(&now), None, &[]).unwrap();
        assert_eq!(
            hit,
            Hit::DeviceBusy {
                major: 8,
                minor: 16,
                percent: 100,
                limit: 90
            }
        );
        assert_eq!(next.spike_device(hit, Some(&now)).unwrap().name, b"vdb");
        assert!(now.spike_device(hit, Some(&before)).is_none());
        assert!(!BUSY.recovered(&now, Some(&before), None, &[]));
        let mut selected = Rule {
            metric: Metric::DeviceBusy(None),
            ..BUSY
        };
        selected.bind_device(&before, Some("vda"));
        assert!(selected.check(&now, Some(&before), None, &[]).is_some());
        assert_eq!(selected.device_busy(&next, Some(&now)), Some(((8, 0), 0)));
        assert!(selected.recovered(&next, Some(&now), None, &[]));
    }

    #[test]
    fn a_hot_device_can_trigger_in_partial_data_but_all_devices_must_recover() {
        let before = disks_at(10, &[VDA, VDB]);
        let mut partial = disks_at(15, &[HOT, VDB]);
        partial.block_io.as_mut().unwrap().partial = true;
        assert!(BUSY.check(&partial, Some(&before), None, &[]).is_some());
        let mut idle = disks_at(20, &[HOT, VDB]);
        assert!(!BUSY.recovered(&idle, Some(&partial), None, &[]));
        partial.block_io.as_mut().unwrap().partial = false;
        assert!(BUSY.recovered(&idle, Some(&partial), None, &[]));
        idle.block_io.as_mut().unwrap().partial = true;
        for missing in [
            idle,
            disks_at(20, &[HOT]),
            disks_at(20, &[HOT, b"block-io\t8\t16\tvdb\t2\t0\t0\t199\t0"]),
            disks_at(20, &[HOT, b"block-io\t8\t16\tvdb\t3\t0\t0\t200\t0"]),
        ] {
            assert!(!BUSY.recovered(&missing, Some(&partial), None, &[]));
        }
        assert!(!BUSY.recovered(&disks_at(15, &[]), Some(&disks_at(10, &[])), None, &[]));
    }

    #[test]
    fn disk_watch_pins_the_first_valid_name_and_never_follows_replacements() {
        let first = disks_at(10, &[VDA]);
        let mut selected = Rule {
            metric: Metric::DeviceBusy(None),
            ..BUSY
        };
        selected.bind_device(&first, Some("VDA"));
        assert_eq!(selected.metric, Metric::DeviceBusy(None));
        selected.bind_device(&first, Some("vda"));
        let key = first.watch_devices().next().unwrap().0;
        assert_eq!(key.identifier(), (8, 0));
        assert_eq!(key.resolve(&first), Some(b"vda".as_slice()));
        let mut reboot = disks_at(15, &[HOT]);
        reboot.boot_id = Some("211ac91b-443b-45e0-a0dc-774dffd51a52".into());
        for replacement in [
            reboot,
            disks_at(15, &[b"block-io\t8\t0\tvda\t9\t0\t0\t4600\t0"]),
            disks_at(15, &[b"block-io\t8\t1\tvda\t1\t0\t0\t4600\t0"]),
            disks_at(15, &[b"block-io\t9\t0\tvda\t1\t0\t0\t4600\t0"]),
            disks_at(15, &[b"block-io\t8\t0\tvdb\t1\t0\t0\t4600\t0"]),
        ] {
            selected.bind_device(&replacement, Some("vda"));
            assert_eq!(selected.metric, Metric::DeviceBusy(Some(key)));
            assert_eq!(key.resolve(&replacement), None);
            assert_eq!(selected.device_busy(&replacement, Some(&first)), None);
        }
        // A second hot interval on the replacement is real, but not on the pinned disk.
        let new = disks_at(15, &[b"block-io\t8\t0\tvda\t9\t0\t0\t100\t0"]);
        let hot = disks_at(20, &[b"block-io\t8\t0\tvda\t9\t0\t0\t4600\t0"]);
        assert!(BUSY.check(&hot, Some(&new), None, &[]).is_some());
        assert_eq!(selected.check(&hot, Some(&new), None, &[]), None);
        assert!(!selected.recovered(&hot, Some(&new), None, &[]));
    }

    #[test]
    fn busy_watches_reject_unknown_or_ambiguous_identity_and_gaps_on_either_clock() {
        let before = disks_at(10, &[VDA]);
        let mut host_gap = disks_at(15, &[HOT]);
        host_gap.uptime = Duration::from_secs(20);
        let mut disk_gap = disks_at(20, &[HOT]);
        disk_gap.uptime = Duration::from_secs(15);
        assert_eq!(BUSY.device_busy(&before, None), None);
        for bad in [
            host_gap,
            disk_gap,
            disks_at(10, &[HOT]),
            disks_at(15, &[b"block-io\t8\t0\tvda\t1\t0\t0\t99\t0"]),
        ] {
            assert_eq!(BUSY.device_busy(&bad, Some(&before)), None);
            assert!(!BUSY.recovered(&bad, Some(&before), None, &[]));
        }
        let mut no_boot = disks_at(15, &[HOT]);
        no_boot.boot_id = None;
        for bad in [
            no_boot,
            disks_at(15, &[b"block-io\t8\t0\tvda\t0\t0\t0\t4600\t0"]),
            disks_at(15, &[HOT, b"block-io\t8\t16\tvda\t2\t0\t0\t4600\t0"]),
            disks_at(15, &[HOT, b"block-io\t8\t0\tvdb\t2\t0\t0\t4600\t0"]),
            disks_at(15, &[b"block-io\t8\t0\tvdb\t2\tinvalid", HOT]),
            disks_at(15, &[HOT, b"block-io\t8\t0\tvdb\t2\tinvalid"]),
        ] {
            assert_eq!(bad.watch_devices().count(), 0);
            assert_eq!(BUSY.device_busy(&bad, Some(&before)), None);
        }
        let raw = disks_at(10, &[b"block-io\t8\t0\tdisk\xff\t1\t0\t0\t100\t0"]);
        let different = disks_at(15, &[b"block-io\t8\t0\tdisk\xfe\t1\t0\t0\t4600\t0"]);
        let key = raw.watch_devices().next().unwrap().0;
        assert_eq!(key.resolve(&raw), Some(b"disk\xff".as_slice()));
        assert_eq!(key.resolve(&different), None);
    }

    fn network_at(seconds: u64, row: &[u8]) -> Snapshot {
        let mut sample = sample_at(seconds);
        sample.boot_id = Some("01888225-d35a-4c43-ade9-184f8a99bc8c".into());
        let mut decoder = super::super::network::Decoder::default();
        decoder.record(row);
        decoder.record(format!("network-end\t{seconds}\tcomplete").as_bytes());
        sample.network = decoder.finish();
        sample
    }

    #[test]
    fn byte_rate_limits_are_positive_and_round_trip_without_rounding() {
        assert_eq!(parse_rate_limit("10MiB").unwrap(), 10 << 20);
        assert_eq!(parse_rate_limit(" 2 kib/s ").unwrap(), 2048);
        assert_eq!(format_rate_limit(1025), "1025 B/s");
        assert_eq!(format_rate_limit(1 << 20), "1 MiB/s");
        for rate in [1, 512, 1024, 1025, 123 << 20, 1 << 63, u64::MAX] {
            assert_eq!(parse_rate_limit(&format_rate_limit(rate)).unwrap(), rate);
        }
        for invalid in [
            "", "0", "0 B/s", "-1", "1.5MiB", "1MB/s", "1%", "1/s/s", "16EiB",
        ] {
            assert!(parse_rate_limit(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn interface_rates_use_the_device_clock_and_recover_only_below_the_limit() {
        let before = network_at(10, b"network\teth0\t7\t100\t200");
        let key = InterfaceKey::new(&before, b"eth0", 7).unwrap();
        let mut rx = Rule {
            metric: Metric::NetworkRx(None),
            limit: Limit::BytesPerSecond(100),
        };
        let mut tx = Rule {
            metric: Metric::NetworkTx(None),
            ..rx
        };
        rx.bind_interface(&before, Some("eth0"));
        tx.bind_interface(&before, Some("eth0"));
        assert_eq!(rx.metric, Metric::NetworkRx(Some(key)));
        assert_eq!(tx.metric, Metric::NetworkTx(Some(key)));

        // Five seconds elapsed between device samples and six between host
        // readings. The device supplies only byte counters.
        let mut now = network_at(15, b"network\teth0\t7\t600\t699");
        now.uptime = Duration::from_secs(16);
        assert_eq!(rx.interface_rate(&now, Some(&before)), Some(100));
        assert_eq!(tx.interface_rate(&now, Some(&before)), Some(99));
        assert_eq!(
            rx.check(&now, Some(&before), None, &[]),
            Some(Hit::NetworkRx {
                ifindex: 7,
                bytes_per_second: 100,
                limit_bytes_per_second: 100
            })
        );
        assert!(!rx.recovered(&now, Some(&before), None, &[]));
        assert_eq!(tx.check(&now, Some(&before), None, &[]), None);
        assert!(tx.recovered(&now, Some(&before), None, &[]));

        let after = network_at(20, b"network\teth0\t7\t600\t1204");
        assert_eq!(
            tx.check(&after, Some(&now), None, &[]),
            Some(Hit::NetworkTx {
                ifindex: 7,
                bytes_per_second: 101,
                limit_bytes_per_second: 100
            })
        );
        assert_eq!(rx.interface_rate(&after, Some(&now)), Some(0));
        assert!(rx.recovered(&after, Some(&now), None, &[]));
    }

    #[test]
    fn missing_or_replaced_interfaces_and_gaps_neither_trigger_nor_recover() {
        let before = network_at(10, b"network\teth0\t7\t100\t200");
        let mut rule = Rule {
            metric: Metric::NetworkRx(None),
            limit: Limit::BytesPerSecond(1),
        };
        rule.bind_interface(&before, Some("eth0"));
        let pinned = rule.metric;
        assert_eq!(rule.interface_rate(&before, None), None);
        assert!(!rule.recovered(&before, None, None, &[]));
        let mut rebooted = network_at(15, b"network\teth0\t7\t200\t200");
        rebooted.boot_id = Some("211ac91b-443b-45e0-a0dc-774dffd51a52".into());
        let mut host_gap = network_at(15, b"network\teth0\t7\t200\t200");
        host_gap.uptime = Duration::from_secs(20);
        let mut network_gap = network_at(20, b"network\teth0\t7\t200\t200");
        network_gap.uptime = Duration::from_secs(15);
        for bad in [
            rebooted,
            host_gap,
            network_gap,
            sample_at(15),
            network_at(15, b"network\teth0\t8\t200\t200"),
            network_at(15, b"network\tother\t7\t200\t200"),
            network_at(15, b"network\teth0\t7\t99\t200"),
            network_at(15, b"network\teth0\t7\t200\t199"),
        ] {
            rule.bind_interface(&bad, Some("eth0"));
            assert_eq!(rule.metric, pinned);
            assert_eq!(rule.interface_rate(&bad, Some(&before)), None);
            assert_eq!(rule.check(&bad, Some(&before), None, &[]), None);
            assert!(!rule.recovered(&bad, Some(&before), None, &[]));
        }
    }

    #[test]
    fn throughput_streak_needs_fresh_complete_intervals_after_a_gap() {
        let mut streak = Streak::new(2).unwrap();
        let mut rule = Rule {
            metric: Metric::NetworkTx(None),
            limit: Limit::BytesPerSecond(10),
        };
        let mut previous = None;
        for (seconds, expected) in [(5, 0), (10, 1), (20, 0), (25, 1), (30, 2)] {
            let row = format!("network\teth0\t7\t0\t{}", seconds * 10);
            let sample = network_at(seconds, row.as_bytes());
            rule.bind_interface(&sample, Some("eth0"));
            let hit = streak.observe(rule, &sample, previous.as_ref(), None, &[]);
            assert_eq!(streak.matched(), expected);
            assert_eq!(hit.is_some(), expected == 2);
            previous = Some(sample);
        }
    }

    #[test]
    fn packet_wait_binds_the_literal_name_once_even_before_counters_arrive() {
        let mut rule = Rule {
            metric: Metric::PacketProblems(None),
            limit: Limit::BasisPoints(0),
        };
        let mut unbound = network_at(5, b"network\teth0\t7\t10\t20");
        for boot in [None, Some("00000000-0000-0000-0000-000000000000".into())] {
            unbound.boot_id = boot;
            rule.bind_interface(&unbound, Some("eth0"));
            assert_eq!(rule.metric, Metric::PacketProblems(None));
        }
        let first = network_at(10, b"network\teth0\t7\t10\t20");
        for name in [None, Some("ETH0"), Some("eth"), Some("eth0 ")] {
            rule.bind_interface(&first, name);
            assert_eq!(rule.metric, Metric::PacketProblems(None));
        }
        rule.bind_interface(&first, Some("eth0"));
        let key = InterfaceKey::new(&first, b"eth0", 7).unwrap();
        assert_eq!(key.index(), 7);
        assert_eq!(rule.metric, Metric::PacketProblems(Some(key)));
        assert!(InterfaceKey::new(&first, b"other", 7).is_none());
        assert!(InterfaceKey::new(&first, b"eth0", 8).is_none());
        let before = network_at(15, b"network\teth0\t7\t20\t30\t5\t7\t9\t11");
        assert_eq!(key.resolve(&before), Some(b"eth0".as_slice()));
        assert_eq!(rule.check(&before, Some(&first), None, &[]), None);

        let mut reboot = network_at(20, b"network\teth0\t7\t30\t40\t6\t7\t9\t11");
        reboot.boot_id = Some("211ac91b-443b-45e0-a0dc-774dffd51a52".into());
        for replaced in [
            reboot,
            network_at(20, b"network\teth0\t8\t30\t40\t6\t7\t9\t11"),
            network_at(20, b"network\tother\t7\t30\t40\t6\t7\t9\t11"),
        ] {
            rule.bind_interface(&replaced, Some("eth0"));
            assert_eq!(rule.metric, Metric::PacketProblems(Some(key)));
            assert_eq!(key.resolve(&replaced), None);
            assert_eq!(rule.check(&replaced, Some(&before), None, &[]), None);
        }
    }

    #[test]
    fn packet_watch_uses_raw_names_and_reports_only_positive_comparable_deltas() {
        let before = network_at(10, b"network\tdev\xff\t3\t50\t60\t5\t7\t9\t11");
        let key = InterfaceKey::new(&before, b"dev\xff", 3).unwrap();
        let rule = Rule {
            metric: Metric::PacketProblems(Some(key)),
            limit: Limit::BasisPoints(0),
        };
        for (seconds, row) in [
            (15, b"network\tdev\xff\t3\t50\t60\t5\t7\t9\t11".as_slice()),
            (15, b"network\tdev\xff\t3\t50\t60"),
            (15, b"network\tdev\xff\t3\t50\t60\t4\t8\t9\t11"),
            (15, b"network\tdev\xff\t3\t49\t60\t6\t8\t9\t11"),
            (15, b"network\tdev\xfe\t3\t50\t60\t6\t8\t9\t11"),
            (10, b"network\tdev\xff\t3\t50\t60\t6\t8\t9\t11"),
            (20, b"network\tdev\xff\t3\t50\t60\t6\t8\t9\t11"),
        ] {
            assert_eq!(
                rule.check(&network_at(seconds, row), Some(&before), None, &[]),
                None
            );
        }
        let first = network_at(15, b"network\tdev\xff\t3\t50\t60\t5\t7\t9\t12");
        let second = network_at(20, b"network\tdev\xff\t3\t60\t70\t7\t11\t10\t15");
        assert_eq!(rule.check(&first, None, None, &[]), None);
        let mut streak = Streak::new(2).unwrap();
        assert_eq!(streak.observe(rule, &first, Some(&before), None, &[]), None);
        assert_eq!(
            streak.observe(rule, &second, Some(&first), None, &[]),
            Some(Hit::PacketProblems {
                ifindex: 3,
                receive_errors: 2,
                receive_drops: 4,
                transmit_errors: 1,
                transmit_drops: 3,
            })
        );
    }

    #[test]
    fn selected_mount_waits_for_the_literal_visible_mount_and_keeps_its_identity() {
        let sample =
            |seconds, id, device: &str| {
                super::super::parse(format!(
                "w11term-health-v1\nuptime\t{seconds}\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t0\t5\n\
                 memory\tMemTotal\t8192\nmemory\tMemFree\t4096\n\
                 mount\t1\t/\text4\t8:1\nmount\t2\t/data\\040archive\text4\t8:2\n\
                 mount\t{id}\t/data\\040archive\txfs\t{device}\n\
                 space-inodes\t100\t100\t0\t100\t0\t/\n\
                 space-inodes\t100\t70\t10\t1000\t149\t/data archive\nend\n"
            ).as_bytes()).unwrap()
            };
        let selected = sample(10, 3, "8:3");
        let mut rule = Rule {
            metric: Metric::Mount(DiskUnit::Space, None),
            limit: Limit::BasisPoints(8800),
        };
        for missing in [
            "/data",
            "/data archive/logs",
            "/Data archive",
            r"/data\040archive",
        ] {
            rule.bind_mount(&selected, Some(missing));
            assert!(rule.check(&selected, None, None, &[]).is_none());
            assert!(!rule.recovered(&selected, None, None, &[]));
        }
        rule.bind_mount(&selected, Some("/data archive"));
        let hit = Hit::Mount {
            mount_id: 3,
            percent: 88,
            limit: 88,
        };
        assert_eq!(rule.check(&selected, None, None, &[]), Some(hit));
        let (mount, unit) = selected.spike_mount(hit).unwrap();
        assert_eq!(mount.path.as_bytes(), b"/data archive");
        assert_eq!(unit, DiskUnit::Space);
        assert!(
            selected
                .spike_mount(Hit::Mount {
                    mount_id: 2,
                    percent: 88,
                    limit: 88
                })
                .is_none()
        );
        assert!(
            selected
                .spike_mount(Hit::Mount {
                    mount_id: 3,
                    percent: 87,
                    limit: 88
                })
                .is_none()
        );
        let mut renamed = sample(15, 3, "8:3");
        renamed.mounts[2].path = super::super::RemotePath::from_utf8("/renamed").unwrap();
        let mut rebooted = sample(15, 3, "8:3");
        rebooted.boot_id = Some("different".into());
        for replacement in [
            sample(15, 4, "8:3"),
            sample(15, 3, "8:4"),
            renamed,
            rebooted,
        ] {
            rule.bind_mount(&replacement, Some("/data archive"));
            assert!(
                rule.check(&replacement, Some(&selected), None, &[])
                    .is_none()
            );
            rule.limit = Limit::BasisPoints(9500);
            assert!(!rule.recovered(&replacement, None, None, &[]));
            rule.limit = Limit::BasisPoints(8800);
        }
        let mut streak = Streak::new(2).unwrap();
        let changed = sample(15, 4, "8:3");
        let restored = sample(20, 3, "8:3");
        assert!(streak.observe(rule, &selected, None, None, &[]).is_none());
        assert!(
            streak
                .observe(rule, &changed, Some(&selected), None, &[])
                .is_none()
        );
        assert_eq!(streak.matched(), 0);
        assert!(
            streak
                .observe(rule, &restored, Some(&changed), None, &[])
                .is_none()
        );
        assert_eq!(
            streak.observe(rule, &sample(25, 3, "8:3"), Some(&restored), None, &[]),
            Some(hit)
        );
    }

    #[test]
    fn selected_inode_watch_binds_before_capacity_arrives_and_needs_measured_recovery() {
        let mut current = sample_at(10);
        current.mounts.push(Mount {
            id: 42,
            path: super::super::RemotePath::from_utf8("/var").unwrap(),
            filesystem: "xfs".to_string(),
            device_number: Some((8, 1)),
            space: None,
            inodes: None,
        });
        let mut rule = Rule {
            metric: Metric::Mount(DiskUnit::Inodes, None),
            limit: Limit::BasisPoints(10000),
        };
        rule.bind_mount(&current, Some("/var"));
        assert!(!rule.recovered(&current, None, None, &[]));
        current.mounts[0].id = 43;
        current.mounts[0].inodes = super::super::Inodes::new(1001, 0);
        rule.bind_mount(&current, Some("/var"));
        assert!(rule.check(&current, None, None, &[]).is_none());
        current.mounts[0].id = 42;
        let (_, unit) = current
            .spike_mount(Hit::MountInodes {
                mount_id: 42,
                percent: 100,
                limit: 100,
            })
            .unwrap();
        assert_eq!(unit, DiskUnit::Inodes);
        assert_eq!(
            rule.check(&current, None, None, &[]),
            Some(Hit::MountInodes {
                mount_id: 42,
                percent: 100,
                limit: 100
            })
        );
        current.mounts[0].inodes = super::super::Inodes::new(1001, 1);
        assert!(rule.recovered(&current, None, None, &[]));
    }

    #[test]
    fn low_capacity_uses_exact_counts_and_recovery_requires_more_than_the_limit() {
        use super::super::{Inodes, RemotePath, Space};
        let mut sample = sample_at(10);
        let limit = (1u64 << 54) + 1;
        sample.mounts.push(Mount {
            id: 5,
            path: RemotePath::from_utf8("/logs").unwrap(),
            filesystem: "xfs".into(),
            device_number: Some((8, 3)),
            space: None,
            inodes: None,
        });
        let key = MountKey::new(&sample, &sample.mounts[0]);
        for unit in [DiskUnit::Space, DiskUnit::Inodes] {
            let rule = Rule {
                metric: Metric::Mount(unit, Some(key)),
                limit: Limit::AtMost(limit),
            };
            for (free, matches, recovered) in [
                (None, false, false),
                (Some(limit), true, false),
                (Some(0), true, false),
                (Some(limit + 1), false, true),
            ] {
                let mount = &mut sample.mounts[0];
                mount.space = free.map(|available| Space {
                    total: limit * 2,
                    used: 1,
                    available,
                });
                mount.inodes = free.and_then(|n| Inodes::new(limit * 2, n));
                let hit = rule.check(&sample, None, None, &[]);
                assert_eq!(hit.is_some(), matches);
                assert_eq!(rule.recovered(&sample, None, None, &[]), recovered);
                if let Some(hit) = hit {
                    let (mount, measured) = sample.spike_mount(hit).unwrap();
                    assert_eq!((mount.id, measured), (5, unit));
                    let json = serde_json::to_value(hit).unwrap();
                    assert_eq!(json.as_object().unwrap().len(), 4);
                    assert_eq!(serde_json::from_value::<Hit>(json).unwrap(), hit);
                    sample.mounts[0].id = 6;
                    assert!(sample.spike_mount(hit).is_none());
                    assert!(rule.check(&sample, None, None, &[]).is_none());
                    assert!(!rule.recovered(&sample, None, None, &[]));
                    sample.mounts[0].id = 5;
                }
            }
        }
        sample.mounts[0].space = Some(Space {
            total: 0,
            used: 0,
            available: 0,
        });
        assert_eq!(sample.mounts[0].watch_free(DiskUnit::Space), None);
        sample.mounts[0].space = Some(Space {
            total: 2,
            used: 3,
            available: 0,
        });
        assert_eq!(sample.mounts[0].watch_free(DiskUnit::Space), None);
    }

    #[test]
    fn zero_free_is_a_valid_limit_and_does_not_mean_missing() {
        let sample = super::super::parse(
            b"w11term-health-v1\nuptime\t10\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t0\t5\n\
              memory\tMemTotal\t8192\nmemory\tMemFree\t4096\n\
              mount\t1\t/\text4\t8:1\nspace-inodes\t100\t85\t0\t100\t0\t/\nend\n",
        )
        .unwrap();
        for (unit, expected) in [
            (
                DiskUnit::Space,
                Hit::MountFree {
                    mount_id: 1,
                    available_bytes: 0,
                    limit_bytes: 0,
                },
            ),
            (
                DiskUnit::Inodes,
                Hit::MountFreeInodes {
                    mount_id: 1,
                    free_inodes: 0,
                    limit_inodes: 0,
                },
            ),
        ] {
            let mut rule = Rule {
                metric: Metric::Mount(unit, None),
                limit: Limit::AtMost(0),
            };
            assert!(rule.check(&sample, None, None, &[]).is_none());
            rule.bind_mount(&sample, Some("/"));
            assert_eq!(rule.check(&sample, None, None, &[]), Some(expected));
        }
    }

    #[test]
    fn cpu_interval_across_a_gap_cannot_start_a_run() {
        let mut streak = Streak::new(2).unwrap();
        let rule = Rule {
            metric: Metric::Core,
            limit: Limit::BasisPoints(9000),
        };
        for (before, now, matched) in [(5, 10, 1), (10, 21, 0), (21, 26, 1), (26, 31, 2)] {
            let hit = streak.observe(
                rule,
                &sample_at(now),
                Some(&sample_at(before)),
                None,
                &[(1, Some(90))],
            );
            assert_eq!(streak.matched(), matched);
            assert_eq!(hit.is_some(), matched == 2);
        }
    }

    #[test]
    fn full_memory_does_not_overflow() {
        assert_eq!(used_percentage(u64::MAX, u64::MAX), Some(100));
    }

    #[test]
    fn pressure_uses_only_the_selected_ten_second_series_at_full_precision() {
        use crate::ssh::health::ResourceStalls;
        let data = PressureStalls {
            cpu_some: Some([0.49, 80., 90.]),
            memory: ResourceStalls {
                some: Some([0.5, 0., 0.]),
                full: None,
            },
            io: ResourceStalls {
                some: Some([9.75, 0., 0.]),
                full: Some([0., 100., 100.]),
            },
        };
        for (series, expected) in
            PressureSeries::ALL
                .into_iter()
                .zip([None, Some(50), None, Some(975), None])
        {
            let rule = Rule {
                metric: Metric::Pressure(series),
                limit: Limit::BasisPoints(50),
            };
            assert_eq!(
                rule.pressure(series, &data),
                expected.map(|basis_points| Hit::Pressure {
                    series,
                    basis_points,
                    limit_basis_points: 50,
                })
            );
        }
    }

    #[test]
    fn available_ram_uses_the_dashboard_reserve_and_an_inclusive_byte_limit() {
        let sample = super::super::parse(b"w11term-health-v1\nuptime\t1\nload\t0\t0\t0\ncpu\tcpu\t1\t0\t0\t5\nmemory\tMemTotal\t8192\nmemory\tMemAvailable\t2048\nmemory\tMemFree\t128\nend\n").unwrap();
        let limit = 2 << 20;
        let rule = Rule {
            metric: Metric::RamAvailable,
            limit: Limit::AtMost(limit),
        };
        let hit = rule.check(&sample, None, None, &[]).unwrap();
        assert_eq!(
            hit,
            Hit::RamAvailable {
                available_bytes: limit,
                limit_bytes: limit
            }
        );
        assert!(!rule.recovered(&sample, None, None, &[]));
        assert!(sample.spike_mount(hit).is_none());
        let lower = Rule {
            limit: Limit::AtMost(limit - 1),
            ..rule
        };
        assert!(lower.check(&sample, None, None, &[]).is_none());
        assert!(lower.recovered(&sample, None, None, &[]));
        let invalid = Rule {
            limit: Limit::BasisPoints(100),
            ..rule
        };
        assert!(invalid.check(&sample, None, None, &[]).is_none());
        let mut fallback = sample_at(5);
        assert_eq!(rule.free(&fallback), Some(4 << 20));
        fallback.memory.available = 0;
        let zero = Rule {
            limit: Limit::AtMost(0),
            ..rule
        };
        assert!(zero.check(&fallback, None, None, &[]).is_some());
        assert!(!zero.recovered(&fallback, None, None, &[]));
    }

    #[test]
    fn activity_limits_accept_only_positive_decimal_rates_to_three_places() {
        for (text, expected) in [(" 0.001 ", 1), ("1.2", 1200), ("17", 17000)] {
            assert_eq!(parse_activity_limit(text).unwrap(), expected);
        }
        for text in ["", "0", "0.000", "-1", "1.0001", "1 pages/s"] {
            assert!(parse_activity_limit(text).is_err(), "{text:?}");
        }
    }

    const SWAP_IN: Rule = Rule {
        metric: Metric::MemoryActivity(memory_activity::Metric::SwapIn),
        limit: Limit::Activity(200),
    };

    fn activity_at(seconds: u64, count: u64) -> Snapshot {
        let mut sample = sample_at(seconds);
        sample.boot_id = Some("01888225-d35a-4c43-ade9-184f8a99bc8c".into());
        for (name, value) in [
            ("pswpin", count),
            ("pswpout", 2 * count),
            ("pgmajfault", 3 * count),
        ] {
            sample
                .memory_activity
                .record([name, &value.to_string()].into_iter())
                .unwrap();
        }
        sample
    }

    #[test]
    fn activity_hits_preserve_the_selected_counter_and_fractional_rate() {
        use memory_activity::Metric::{MajorFaults, SwapIn, SwapOut};
        let before = activity_at(10, 10);
        let after = activity_at(15, 11);
        let quiet = activity_at(20, 11);
        let hit = |metric| {
            let rule = Rule {
                metric: Metric::MemoryActivity(metric),
                ..SWAP_IN
            };
            assert!(!rule.recovered(&after, Some(&before), None, &[]));
            assert!(rule.check(&quiet, Some(&after), None, &[]).is_none());
            assert!(rule.recovered(&quiet, Some(&after), None, &[]));
            rule.check(&after, Some(&before), None, &[]).unwrap()
        };
        assert_eq!(
            hit(SwapIn),
            Hit::SwapIn {
                rate_thousandths: 200,
                limit_thousandths: 200
            }
        );
        assert_eq!(
            hit(SwapOut),
            Hit::SwapOut {
                rate_thousandths: 400,
                limit_thousandths: 200
            }
        );
        assert_eq!(
            hit(MajorFaults),
            Hit::MajorPageFaults {
                rate_thousandths: 600,
                limit_thousandths: 200
            }
        );
    }

    #[test]
    fn invalid_activity_intervals_neither_trigger_nor_recover() {
        let before = activity_at(10, 10);
        let invalid = |now: &Snapshot, previous: Option<&Snapshot>| {
            assert!(SWAP_IN.check(now, previous, None, &[]).is_none());
            assert!(!SWAP_IN.recovered(now, previous, None, &[]));
        };
        invalid(&before, None);
        let mut missing = sample_at(15);
        missing.boot_id = before.boot_id.clone();
        invalid(&missing, Some(&before));
        invalid(&activity_at(20, 15), Some(&missing));
        invalid(&activity_at(15, 9), Some(&before));
        invalid(&activity_at(10, 15), Some(&before));
        let mut unknown = activity_at(10, 10);
        unknown.boot_id = None;
        // Both quiet and busy intervals must be ignored across a gap or a boot change.
        for count in [10, 15] {
            invalid(&activity_at(20, count), Some(&before));
            let mut rebooted = activity_at(15, count);
            rebooted.boot_id = Some("211ac91b-443b-45e0-a0dc-774dffd51a52".into());
            invalid(&rebooted, Some(&before));
            rebooted.boot_id = None;
            invalid(&rebooted, Some(&before));
            invalid(&rebooted, Some(&unknown));
        }
    }

    #[test]
    fn activity_streak_restarts_after_a_counter_reset_or_gap() {
        let mut streak = Streak::new(2).unwrap();
        let mut previous = None;
        for (seconds, count, expected) in [
            (10, 10, 0),
            (15, 11, 1),
            (20, 1, 0),
            (25, 2, 1),
            (35, 7, 0),
            (40, 8, 1),
            (45, 9, 2),
        ] {
            let sample = activity_at(seconds, count);
            let hit = streak.observe(SWAP_IN, &sample, previous.as_ref(), None, &[]);
            assert_eq!(streak.matched(), expected);
            assert_eq!(hit.is_some(), expected == 2);
            previous = Some(sample);
        }
    }

    #[test]
    fn percent_limits_include_equality_but_never_missing_data() {
        let rule = Rule {
            metric: Metric::Ram,
            limit: Limit::BasisPoints(7500),
        };
        assert!(rule.percentage(None, None).is_none());
        assert!(rule.percentage(Some(74), None).is_none());
        assert_eq!(
            rule.percentage(Some(75), None).unwrap().description(),
            "RAM used 75% · Limit 75%"
        );
        assert!(rule.percentage(Some(100), None).is_some());
    }

    #[test]
    fn a_single_hot_core_is_enough_and_ties_use_the_lowest_core_id() {
        let rule = Rule {
            metric: Metric::Core,
            limit: Limit::BasisPoints(9500),
        };
        assert!(rule.busiest(&[]).is_none());
        assert!(rule.busiest(&[(0, None), (2, Some(94))]).is_none());
        let hit = rule
            .busiest(&[(12, Some(99)), (3, Some(99)), (1, None), (0, Some(5))])
            .unwrap();
        assert_eq!(hit.description(), "CPU 3 99% · Limit 95%");
    }
}
