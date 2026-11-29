use super::{bytes_per_second, comparable_interval};
use std::{collections::BTreeMap, str::FromStr, time::Duration};

pub const MAX_DEVICES: usize = 512;
const SECTOR_BYTES: u128 = 512;

#[derive(Debug)]
pub struct BlockIoSample {
    uptime: Duration,
    devices: BTreeMap<(u32, u32), Device>,
    pub partial: bool,
}

#[derive(Debug)]
struct Device {
    name: Vec<u8>,
    sequence: u64,
    read_sectors: u64,
    written_sectors: u64,
    busy_ms: u64,
    in_flight: u32,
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
}

impl BlockIoSample {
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

impl Device {
    fn usage(&self, before: &Self, elapsed: Duration) -> Option<BlockIoUsage> {
        if self.name != before.name || self.sequence != before.sequence {
            return None;
        }
        let rate = |after: u64, before| {
            let sectors = u128::from(after.checked_sub(before)?);
            bytes_per_second(sectors * SECTOR_BYTES, elapsed)
        };
        let busy_nanos = u128::from(self.busy_ms.checked_sub(before.busy_ms)?) * 1_000_000;
        let elapsed_nanos = elapsed.as_nanos();
        Some(BlockIoUsage {
            read_bytes_per_second: rate(self.read_sectors, before.read_sectors)?,
            write_bytes_per_second: rate(self.written_sectors, before.written_sectors)?,
            busy_percent: ((100 * busy_nanos + elapsed_nanos / 2) / elapsed_nanos).min(100) as u8,
        })
    }
}

#[derive(Default)]
pub(super) struct Decoder {
    devices: BTreeMap<(u32, u32), Device>,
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
        } else if self.devices.len() == MAX_DEVICES || self.device(fields).is_none() {
            self.malformed = true;
        }
    }

    fn device<'a>(&mut self, mut fields: impl Iterator<Item = &'a [u8]>) -> Option<()> {
        let identifier = (number(fields.next()?)?, number(fields.next()?)?);
        let name = fields.next()?;
        if !(1..=63).contains(&name.len()) || self.devices.contains_key(&identifier) {
            return None;
        }
        let device = Device {
            name: name.to_vec(),
            sequence: number(fields.next()?)?,
            read_sectors: number(fields.next()?)?,
            written_sectors: number(fields.next()?)?,
            busy_ms: number(fields.next()?)?,
            in_flight: number(fields.next()?)?,
        };
        if fields.next().is_some() {
            return None;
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
