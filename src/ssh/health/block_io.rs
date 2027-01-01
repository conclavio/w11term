use super::{comparable_interval, units_per_second};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, str::FromStr, time::Duration};

mod checks;
pub use checks::NamedBlockDevice;

pub const MAX_DEVICES: usize = 512;
const SECTOR_BYTES: u128 = 512;

#[derive(Debug)]
pub struct BlockIoSample {
    pub(super) uptime: Duration,
    devices: BTreeMap<(u32, u32), Device>,
    pub partial: bool,
}

#[derive(Debug)]
struct Device {
    name: Vec<u8>,
    sequence: u64,
    watchable: bool,
    in_flight: u32,
    counters: Counters,
}

#[derive(Debug)]
pub(super) struct Counters {
    read_sectors: u64,
    written_sectors: u64,
    busy_ms: u64,
    timing: Option<TimingCounters>,
}

#[derive(Debug)]
struct TimingCounters {
    reads_completed: u64,
    read_ms: u64,
    writes_completed: u64,
    write_ms: u64,
    weighted_io_ms: u64,
}

pub struct BlockDeviceReading<'a> {
    pub identifier: (u32, u32),
    pub sequence: u64,
    pub name: &'a [u8],
    pub in_flight: u32,
    pub usage: Option<BlockIoUsage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockIoUsage {
    pub read_bytes_per_second: u64,
    pub write_bytes_per_second: u64,
    pub busy_percent: u8,
    pub timing: BlockIoTiming,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct BlockIoTiming {
    pub read_wait_micros: Option<u64>,
    pub write_wait_micros: Option<u64>,
    pub average_queue_thousandths: Option<u64>,
}

impl BlockIoTiming {
    pub fn has_values(self) -> bool {
        self.read_wait_micros.is_some()
            || self.write_wait_micros.is_some()
            || self.average_queue_thousandths.is_some()
    }

    pub fn summary(self) -> String {
        format!(
            "Read wait {} · Write wait {} · Avg queue {}",
            self.read_wait_micros
                .map_or_else(|| "—".into(), Self::format_wait),
            self.write_wait_micros
                .map_or_else(|| "—".into(), Self::format_wait),
            self.average_queue_thousandths
                .map_or_else(|| "—".into(), Self::format_queue),
        )
    }

    pub fn format_wait(micros: u64) -> String {
        format!("{} ms", Self::format_queue(micros))
    }

    pub fn format_queue(thousandths: u64) -> String {
        format!("{}.{:03}", thousandths / 1000, thousandths % 1000)
    }
}

impl BlockIoSample {
    /// Timing counters can be available even on a disk with no completed I/O yet.
    pub fn has_timing(&self, identifier: (u32, u32)) -> bool {
        self.devices
            .get(&identifier)
            .is_some_and(|device| device.counters.timing.is_some())
    }

    pub(super) fn watchable(&self, identifier: (u32, u32)) -> bool {
        self.devices
            .get(&identifier)
            .is_some_and(|device| device.watchable)
    }

    pub(super) fn into_activity(
        self,
        key: &std::hash::RandomState,
    ) -> Option<super::interval::AnonymousSet<Counters>> {
        if self.partial {
            return None;
        }
        super::interval::AnonymousSet::new(
            key,
            self.uptime,
            self.devices
                .into_iter()
                .map(|(id, device)| ((id, device.name, device.sequence), device.counters)),
        )
    }

    pub fn readings<'a>(
        &'a self,
        previous: Option<&'a Self>,
    ) -> impl ExactSizeIterator<Item = BlockDeviceReading<'a>> + 'a {
        let baseline = previous.and_then(|previous| {
            comparable_interval(self.uptime, previous.uptime).map(|elapsed| (previous, elapsed))
        });
        self.devices.iter().map(move |(&identifier, device)| {
            let usage = baseline.and_then(|(previous, elapsed)| {
                device.usage(previous.devices.get(&identifier)?, elapsed)
            });
            BlockDeviceReading {
                identifier,
                sequence: device.sequence,
                name: &device.name,
                in_flight: device.in_flight,
                usage,
            }
        })
    }
}

impl TimingCounters {
    fn decode<'a>(first: &'a [u8], mut rest: impl Iterator<Item = &'a [u8]>) -> Option<Self> {
        let counters = Self {
            reads_completed: number(first)?,
            read_ms: number(rest.next()?)?,
            writes_completed: number(rest.next()?)?,
            write_ms: number(rest.next()?)?,
            weighted_io_ms: number(rest.next()?)?,
        };
        rest.next().is_none().then_some(counters)
    }

    fn measurement(&self, before: &Self, elapsed: Duration) -> BlockIoTiming {
        let wait = |ms: u64, previous_ms, completed: u64, previous_completed| {
            rounded_ratio(
                u128::from(ms.checked_sub(previous_ms)?) * 1_000,
                u128::from(completed.checked_sub(previous_completed)?),
            )
        };
        BlockIoTiming {
            read_wait_micros: wait(
                self.read_ms,
                before.read_ms,
                self.reads_completed,
                before.reads_completed,
            ),
            write_wait_micros: wait(
                self.write_ms,
                before.write_ms,
                self.writes_completed,
                before.writes_completed,
            ),
            average_queue_thousandths: self
                .weighted_io_ms
                .checked_sub(before.weighted_io_ms)
                .and_then(|delta| {
                    rounded_ratio(u128::from(delta) * 1_000_000_000, elapsed.as_nanos())
                }),
        }
    }
}

fn rounded_ratio(numerator: u128, denominator: u128) -> Option<u64> {
    u64::try_from((numerator + denominator / 2).checked_div(denominator)?).ok()
}

impl Device {
    fn usage(&self, before: &Self, elapsed: Duration) -> Option<BlockIoUsage> {
        if self.name != before.name || self.sequence != before.sequence {
            return None;
        }
        self.counters.usage(&before.counters, elapsed)
    }
}

impl BlockIoUsage {
    /// Fields in the order emitted by the block device scratchpad check.
    /// Only requests in flight may fall between consecutive readings.
    pub(in crate::ssh) fn from_sysfs_pair(
        before: [u64; 9],
        after: [u64; 9],
        elapsed: Duration,
    ) -> Option<(Self, u32)> {
        let decode = |[
            reads_completed,
            read_sectors,
            read_ms,
            writes_completed,
            written_sectors,
            write_ms,
            in_flight,
            busy_ms,
            weighted_io_ms,
        ]: [u64; 9]| {
            let counters = Counters {
                read_sectors,
                written_sectors,
                busy_ms,
                timing: Some(TimingCounters {
                    reads_completed,
                    read_ms,
                    writes_completed,
                    write_ms,
                    weighted_io_ms,
                }),
            };
            Some((counters, u32::try_from(in_flight).ok()?))
        };
        const IN_FLIGHT: usize = 6;
        if elapsed.is_zero()
            || after
                .iter()
                .zip(&before)
                .enumerate()
                .any(|(i, (new, old))| i != IN_FLIGHT && new < old)
        {
            return None;
        }
        let (previous, _) = decode(before)?;
        let (current, active) = decode(after)?;
        Some((current.usage(&previous, elapsed)?, active))
    }
}

impl Counters {
    pub(super) fn usage(&self, before: &Self, elapsed: Duration) -> Option<BlockIoUsage> {
        let rate = |after: u64, before| {
            let sectors = u128::from(after.checked_sub(before)?);
            units_per_second(sectors * SECTOR_BYTES, elapsed)
        };
        let busy_nanos = u128::from(self.busy_ms.checked_sub(before.busy_ms)?) * 1_000_000;
        let elapsed_nanos = elapsed.as_nanos();
        let timing = self
            .timing
            .as_ref()
            .zip(before.timing.as_ref())
            .map_or_else(BlockIoTiming::default, |(after, before)| {
                after.measurement(before, elapsed)
            });
        Some(BlockIoUsage {
            read_bytes_per_second: rate(self.read_sectors, before.read_sectors)?,
            write_bytes_per_second: rate(self.written_sectors, before.written_sectors)?,
            busy_percent: ((100 * busy_nanos + elapsed_nanos / 2) / elapsed_nanos).min(100) as u8,
            timing,
        })
    }
}

#[derive(Default)]
pub(super) struct Decoder {
    devices: BTreeMap<(u32, u32), Device>,
    names: BTreeMap<Vec<u8>, (u32, u32)>,
    numbers: std::collections::BTreeSet<(u32, u32)>,
    end: Option<(Duration, bool)>,
    malformed: bool,
}

impl Decoder {
    pub(super) fn record(&mut self, line: &[u8]) {
        let mut fields = line.split(|&byte| byte == b'\t');
        let kind = fields.next();
        if self.end.is_some() {
            self.malformed = true;
        } else if kind == Some(b"block-io-end") {
            self.end = parse_end(fields);
            self.malformed |= self.end.is_none();
        } else if self.device(fields).is_none() {
            self.malformed = true;
        }
    }

    fn device<'a>(&mut self, mut fields: impl Iterator<Item = &'a [u8]>) -> Option<()> {
        let identifier = (number(fields.next()?)?, number(fields.next()?)?);
        // Reserve the number even if this row turns out to have bad counters.
        // A later valid row with the same number cannot prove which device it is.
        let fresh = self.numbers.len() < MAX_DEVICES && self.numbers.insert(identifier);
        if let Some(device) = self.devices.get_mut(&identifier) {
            device.watchable = false;
        }
        let name = fields.next()?;
        if !(1..=63).contains(&name.len()) {
            return None;
        }
        // Preserve the normal readout for a partial sample, but do not pin
        // an ambiguous name or number even if the second row is malformed.
        let duplicate = self.names.get(name).copied();
        if let Some(id) = duplicate {
            self.malformed = true;
            if let Some(device) = self.devices.get_mut(&id) {
                device.watchable = false;
            }
        } else if self.names.len() < MAX_DEVICES {
            self.names.insert(name.to_vec(), identifier);
        } else {
            return None;
        }
        if self.devices.len() == MAX_DEVICES || self.devices.contains_key(&identifier) {
            return None;
        }
        let sequence = number(fields.next()?)?;
        let mut device = Device {
            name: name.to_vec(),
            sequence,
            watchable: fresh && duplicate.is_none() && identifier.0 != 0 && sequence != 0,
            counters: Counters {
                read_sectors: number(fields.next()?)?,
                written_sectors: number(fields.next()?)?,
                busy_ms: number(fields.next()?)?,
                timing: None,
            },
            in_flight: number(fields.next()?)?,
        };
        if let Some(first) = fields.next() {
            device.counters.timing = TimingCounters::decode(first, fields);
            self.malformed |= device.counters.timing.is_none();
        }
        self.devices.insert(identifier, device);
        Some(())
    }

    pub(super) fn finish(self) -> Option<BlockIoSample> {
        let (uptime, partial) = self.end?;
        Some(BlockIoSample {
            uptime,
            devices: self.devices,
            partial: partial || self.malformed,
        })
    }
}

fn parse_end<'a>(mut fields: impl Iterator<Item = &'a [u8]>) -> Option<(Duration, bool)> {
    let uptime = Duration::try_from_secs_f64(number(fields.next()?)?).ok()?;
    let partial = match fields.next()? {
        b"complete" => false,
        b"partial" => true,
        _ => return None,
    };
    fields.next().is_none().then_some((uptime, partial))
}

fn number<N: FromStr>(bytes: &[u8]) -> Option<N> {
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(records: &[u8]) -> Option<BlockIoSample> {
        let mut decoder = Decoder::default();
        for record in records.split(|&byte| byte == b'\n') {
            decoder.record(record);
        }
        decoder.finish()
    }

    #[test]
    fn uses_linux_sector_units_and_fractional_uptime() {
        let before = decode(
            b"block-io\t259\t0\tnvme0n1\t15\t100\t200\t8000\t7\nblock-io-end\t100.25\tcomplete",
        )
        .unwrap();
        let after = decode(
            b"block-io\t259\t0\tnvme0n1\t15\t121\t242\t11150\t2\nblock-io-end\t105.50\tcomplete",
        )
        .unwrap();
        let reading = after.readings(Some(&before)).next().unwrap();
        assert_eq!(reading.identifier, (259, 0));
        assert_eq!(reading.name, b"nvme0n1");
        assert_eq!(reading.in_flight, 2);
        assert_eq!(
            reading.usage,
            Some(BlockIoUsage {
                read_bytes_per_second: 2048,
                write_bytes_per_second: 4096,
                busy_percent: 60,
                timing: BlockIoTiming::default(),
            })
        );
        let idle = decode(
            b"block-io\t259\t0\tnvme0n1\t15\t121\t242\t11150\t0\nblock-io-end\t110.25\tcomplete",
        )
        .unwrap();
        assert_eq!(
            idle.readings(Some(&after)).next().unwrap().usage,
            Some(BlockIoUsage {
                read_bytes_per_second: 0,
                write_bytes_per_second: 0,
                busy_percent: 0,
                timing: BlockIoTiming::default(),
            })
        );
        assert!(after.readings(None).next().unwrap().usage.is_none());
    }

    #[test]
    fn resets_and_reused_device_numbers_wait_for_a_new_baseline() {
        let before = decode(
            b"block-io\t259\t0\tnvme0n1\t15\t100\t200\t8000\t7\nblock-io-end\t100.25\tcomplete",
        )
        .unwrap();
        for records in [
            b"block-io\t259\t0\tnvme0n1\t16\t121\t242\t11150\t2\nblock-io-end\t105.50\tcomplete"
                .as_slice(),
            b"block-io\t259\t0\tother\t15\t121\t242\t11150\t2\nblock-io-end\t105.50\tcomplete",
            b"block-io\t259\t0\tnvme0n1\t15\t121\t242\t7\t2\nblock-io-end\t105.50\tcomplete",
            b"block-io\t259\t0\tnvme0n1\t15\t121\t3\t11150\t2\nblock-io-end\t105.50\tcomplete",
            b"block-io\t259\t0\tnvme0n1\t15\t121\t242\t11150\t2\nblock-io-end\t98.25\tcomplete",
            b"block-io\t259\t0\tnvme0n1\t15\t121\t242\t11150\t2\nblock-io-end\t135.50\tcomplete",
        ] {
            let partial = decode(records).unwrap();
            assert!(
                partial
                    .readings(Some(&before))
                    .next()
                    .unwrap()
                    .usage
                    .is_none()
            );
        }
    }

    #[test]
    fn times_completed_requests_and_weights_queue_depth_by_the_sample_interval() {
        let sample = |data| decode(data).unwrap();
        let timing = |reading: BlockDeviceReading<'_>| {
            reading
                .usage
                .map(|usage| usage.timing)
                .filter(|timing| timing.has_values())
        };
        let before = sample(b"block-io\t259\t0\tnvme0n1\t15\t100\t200\t8000\t7\t10\t100\t20\t200\t10000\nblock-io-end\t100.25\tcomplete");
        let after = sample(b"block-io\t259\t0\tnvme0n1\t15\t121\t242\t11150\t2\t13\t125\t27\t284\t23125\nblock-io-end\t105.50\tcomplete");
        assert_eq!(
            timing(after.readings(Some(&before)).next().unwrap()),
            Some(BlockIoTiming {
                read_wait_micros: Some(8333),
                write_wait_micros: Some(12000),
                average_queue_thousandths: Some(2500),
            })
        );
        assert!(timing(after.readings(None).next().unwrap()).is_none());
        let idle = sample(b"block-io\t259\t0\tnvme0n1\t15\t121\t242\t11150\t0\t13\t125\t27\t284\t23125\nblock-io-end\t110.75\tcomplete");
        assert_eq!(
            timing(idle.readings(Some(&after)).next().unwrap()),
            Some(BlockIoTiming {
                average_queue_thousandths: Some(0),
                ..Default::default()
            })
        );
        let reset = sample(b"block-io\t259\t0\tnvme0n1\t15\t130\t250\t11200\t1\t14\t1\t28\t284\t1\nblock-io-end\t110.75\tcomplete");
        let reading = reset.readings(Some(&after)).next().unwrap();
        assert!(reading.usage.is_some());
        assert_eq!(
            timing(reading),
            Some(BlockIoTiming {
                write_wait_micros: Some(0),
                ..Default::default()
            })
        );
        let replaced = sample(b"block-io\t259\t0\tnvme0n1\t16\t130\t250\t11200\t1\t14\t150\t28\t290\t26000\nblock-io-end\t110.75\tcomplete");
        let reading = replaced.readings(Some(&after)).next().unwrap();
        assert!(timing(reading).is_none());
        let incomplete = sample(b"block-io\t259\t0\tnvme0n1\t15\t130\t250\t11200\t1\t14\tbad\nblock-io-end\t110.75\tcomplete");
        assert!(incomplete.partial);
        let reading = incomplete.readings(Some(&after)).next().unwrap();
        assert!(reading.usage.is_some());
        assert!(timing(reading).is_none());
    }

    #[test]
    fn preserves_valid_rows_on_duplicate_malformed_or_oversized_samples() {
        assert!(decode(b"block-io-end\tInf\tcomplete").is_none());
        let parsed = decode(
            concat!(
                "block-io\t8\t0\tsda\t1\t50\t60\t200\t0\n",
                "block-io\t8\t0\tanother\t1\t60\t70\t100\t0\n",
                "block-io\t8\t16\tsdb\t1\tbad\t30\t20\t0\n",
                "block-io-end\t100.00\tcomplete"
            )
            .as_bytes(),
        )
        .unwrap();
        assert!(parsed.partial);
        assert_eq!(parsed.readings(None).len(), 1);
        assert_eq!(parsed.readings(None).next().unwrap().name, b"sda");
        let records: String = (0..=MAX_DEVICES)
            .map(|minor| format!("block-io\t8\t{minor}\tdisk{minor}\t0\t10\t10\t1\t0\n"))
            .collect();
        let bounded =
            decode(format!("{records}block-io-end\t100.00\tcomplete").as_bytes()).unwrap();
        assert!(bounded.partial);
        assert_eq!(bounded.readings(None).len(), MAX_DEVICES);
    }
}
