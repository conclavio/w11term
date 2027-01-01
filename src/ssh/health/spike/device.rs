//! Interval-based Disk I/O watches. The same counters and rounding drive
//! the sidebar, held history and control replies.
use super::{Hit, Limit, Metric, Rule, Snapshot, adjacent, adjacent_clock};
use crate::ssh::health::{BlockDeviceReading, BlockIoSample};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeviceKey {
    identifier: (u32, u32),
    identity: [u8; 32],
}

impl DeviceKey {
    fn new(boot: &str, row: &BlockDeviceReading<'_>) -> Self {
        let mut hash = Sha256::new();
        hash.update(boot.as_bytes());
        hash.update(row.identifier.0.to_le_bytes());
        hash.update(row.identifier.1.to_le_bytes());
        hash.update(row.sequence.to_le_bytes());
        hash.update(row.name);
        Self {
            identifier: row.identifier,
            identity: hash.finalize().into(),
        }
    }

    pub fn identifier(self) -> (u32, u32) {
        self.identifier
    }

    pub fn resolve(self, snapshot: &Snapshot) -> Option<&[u8]> {
        snapshot
            .watch_devices()
            .find_map(|(key, name)| (key == self).then_some(name))
    }
}

impl Snapshot {
    /// Stable identities in kernel device-number order, preserving the raw names.
    pub fn watch_devices(&self) -> impl Iterator<Item = (DeviceKey, &[u8])> {
        let boot = self
            .boot_id
            .as_deref()
            .filter(|id| crate::linux_boot::valid_boot_id(id));
        self.block_io.iter().flat_map(move |sample| {
            sample.readings(None).filter_map(move |row| {
                if !sample.watchable(row.identifier) {
                    return None;
                }
                Some((DeviceKey::new(boot?, &row), row.name))
            })
        })
    }

    /// Resolve against the frozen interval that fired, never the live device list.
    pub fn spike_device<'a>(
        &'a self,
        hit: Hit,
        previous: Option<&'a Snapshot>,
    ) -> Option<BlockDeviceReading<'a>> {
        let (major, minor) = match hit {
            Hit::DeviceBusy { major, minor, .. }
            | Hit::DeviceReadWait { major, minor, .. }
            | Hit::DeviceWriteWait { major, minor, .. } => (major, minor),
            _ => return None,
        };
        let row = Interval::new(self, previous?)?
            .readings()
            .find(|row| row.identifier == (major, minor))?;
        let usage = row.usage?;
        let matches = match hit {
            Hit::DeviceBusy { percent, .. } => usage.busy_percent == percent,
            Hit::DeviceReadWait { wait_micros, .. } => {
                usage.timing.read_wait_micros == Some(wait_micros)
            }
            Hit::DeviceWriteWait { wait_micros, .. } => {
                usage.timing.write_wait_micros == Some(wait_micros)
            }
            _ => false,
        };
        matches.then_some(row)
    }
}

struct Interval<'a> {
    now: &'a BlockIoSample,
    before: &'a BlockIoSample,
}

impl<'a> Interval<'a> {
    fn new(current: &'a Snapshot, previous: &'a Snapshot) -> Option<Self> {
        if !adjacent(current, previous)
            || !crate::linux_boot::valid_boot_id(current.boot_id.as_deref()?)
        {
            return None;
        }
        let now = current.block_io.as_ref()?;
        let before = previous.block_io.as_ref()?;
        adjacent_clock(now.uptime, before.uptime).then_some(Self { now, before })
    }

    fn readings(&self) -> impl ExactSizeIterator<Item = BlockDeviceReading<'a>> {
        // readings() checks the number, byte-exact name, disk sequence and
        // counter monotonicity. Keep gaps, so they cannot count as recovery.
        self.now.readings(Some(self.before)).map(|mut row| {
            if !self.now.watchable(row.identifier) || !self.before.watchable(row.identifier) {
                row.usage = None;
            }
            row
        })
    }
}

impl Rule {
    pub(super) fn bind_device(&mut self, snapshot: &Snapshot, name: Option<&str>) {
        if let Metric::DeviceBusy(key @ None)
        | Metric::DeviceReadWait(key @ None)
        | Metric::DeviceWriteWait(key @ None) = &mut self.metric
            && let Some(name) = name
        {
            *key = snapshot
                .watch_devices()
                .find_map(|(key, raw)| (raw == name.as_bytes()).then_some(key));
        }
    }

    /// Average wait for completed requests in the selected direction.
    /// No completions is a gap, whereas a measured zero can clear an alert.
    pub fn device_wait(
        self,
        current: &Snapshot,
        previous: Option<&Snapshot>,
    ) -> Option<((u32, u32), u64)> {
        let key = match self.metric {
            Metric::DeviceReadWait(Some(key)) | Metric::DeviceWriteWait(Some(key)) => key,
            _ => return None,
        };
        let interval = Interval::new(current, previous?)?;
        key.resolve(current)?;
        let row = interval
            .readings()
            .find(|row| row.identifier == key.identifier())?;
        let timing = row.usage?.timing;
        let wait = if matches!(self.metric, Metric::DeviceReadWait(_)) {
            timing.read_wait_micros?
        } else {
            timing.write_wait_micros?
        };
        Some((row.identifier, wait))
    }

    pub(super) fn device_wait_hit(
        self,
        current: &Snapshot,
        previous: Option<&Snapshot>,
        limit_micros: u64,
    ) -> Option<Hit> {
        let ((major, minor), wait_micros) = self.device_wait(current, previous)?;
        if limit_micros == 0 || wait_micros < limit_micros {
            return None;
        }
        Some(match self.metric {
            Metric::DeviceReadWait(_) => Hit::DeviceReadWait {
                major,
                minor,
                wait_micros,
                limit_micros,
            },
            Metric::DeviceWriteWait(_) => Hit::DeviceWriteWait {
                major,
                minor,
                wait_micros,
                limit_micros,
            },
            _ => return None,
        })
    }

    /// The selected or busiest measured device, even below the threshold.
    pub fn device_busy(
        self,
        current: &Snapshot,
        previous: Option<&Snapshot>,
    ) -> Option<((u32, u32), u8)> {
        let interval = Interval::new(current, previous?)?;
        let selected = match self.metric {
            Metric::AnyDeviceBusy => None,
            Metric::DeviceBusy(Some(key)) => {
                key.resolve(current)?;
                Some(key.identifier())
            }
            _ => return None,
        };
        interval
            .readings()
            .filter(|row| selected.is_none_or(|id| row.identifier == id))
            .filter_map(|row| Some((row.identifier, row.usage?.busy_percent)))
            .max_by_key(|&(id, percent)| (percent, std::cmp::Reverse(id)))
    }

    fn device_limit(self) -> Option<u8> {
        let Limit::BasisPoints(points) = self.limit else {
            return None;
        };
        ((100..=10_000).contains(&points) && points.is_multiple_of(100))
            .then_some((points / 100) as u8)
    }

    pub(super) fn device_hit(self, current: &Snapshot, previous: Option<&Snapshot>) -> Option<Hit> {
        let limit = self.device_limit()?;
        let ((major, minor), percent) = self.device_busy(current, previous)?;
        (percent >= limit).then_some(Hit::DeviceBusy {
            major,
            minor,
            percent,
            limit,
        })
    }

    pub(super) fn device_recovered(self, current: &Snapshot, previous: Option<&Snapshot>) -> bool {
        let Some(limit) = self.device_limit() else {
            return false;
        };
        if self.metric != Metric::AnyDeviceBusy {
            return self
                .device_busy(current, previous)
                .is_some_and(|(_, percent)| percent < limit);
        }
        let Some(interval) = previous.and_then(|before| Interval::new(current, before)) else {
            return false;
        };
        // Any hot row is evidence of a spike. Even one unmeasured or
        // disappearing device prevents a whole-host all-clear.
        let mut rows = interval.readings();
        !interval.now.partial
            && !interval.before.partial
            && rows.len() > 0
            && rows.len() == interval.before.readings(None).len()
            && rows.all(|row| row.usage.is_some_and(|usage| usage.busy_percent < limit))
    }
}
