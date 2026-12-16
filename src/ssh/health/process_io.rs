use super::{Target, comparable_interval, triage, units_per_second};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{num::NonZeroU32, time::Duration};
use tokio::sync::oneshot;

pub mod history;
mod record;

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageDirection {
    Read,
    Write,
}

const PROBE: &str = concat!(
    "# w11term-health-process-io-v1\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-process-io.sh"),
);

#[derive(Clone, Copy)]
pub enum Unit {
    Bytes,
    Calls,
}

const STORAGE: [(&str, &str, Unit); 3] = [
    ("read_bytes", "Storage reads", Unit::Bytes),
    ("write_bytes", "Storage writes accounted", Unit::Bytes),
    ("cancelled_write_bytes", "Cancelled writeback", Unit::Bytes),
];
const CALLS: [(&str, &str, Unit); 4] = [
    ("rchar", "Bytes returned by read calls", Unit::Bytes),
    ("wchar", "Bytes transferred by write calls", Unit::Bytes),
    ("syscr", "Read calls", Unit::Calls),
    ("syscw", "Write calls", Unit::Calls),
];

pub struct IoSnapshot {
    pub interval: Duration,
    before: Sample,
    after: Sample,
}

struct Sample {
    uptime: Duration,
    storage: [Option<u64>; STORAGE.len()],
    calls: [Option<u64>; CALLS.len()],
}

pub struct StorageSample {
    uptime: Duration,
    read: Option<u64>,
    write: Option<u64>,
}

#[derive(Clone, Copy)]
pub struct StorageInterval {
    pub elapsed: Duration,
    pub read: Option<u64>,
    pub write: Option<u64>,
}

impl StorageSample {
    pub fn rates_since(&self, before: &Self) -> Option<StorageInterval> {
        let elapsed = comparable_interval(self.uptime, before.uptime)?;
        Some(StorageInterval {
            elapsed,
            read: self
                .read
                .and_then(|after| rate(before.read, after, 1, elapsed)),
            write: self
                .write
                .and_then(|after| rate(before.write, after, 1, elapsed)),
        })
    }
}

pub struct IoReading {
    pub label: &'static str,
    pub unit: Unit,
    pub total: u64,
    /// Bytes per second or tenths of a call per second.
    pub rate: Option<u64>,
}

impl IoSnapshot {
    pub fn storage(&self) -> impl Iterator<Item = IoReading> {
        readings(
            &STORAGE,
            &self.before.storage,
            &self.after.storage,
            self.interval,
        )
    }

    pub fn calls(&self) -> impl Iterator<Item = IoReading> {
        readings(&CALLS, &self.before.calls, &self.after.calls, self.interval)
    }
}

fn readings<'a>(
    metrics: &'a [(&str, &'static str, Unit)],
    before: &'a [Option<u64>],
    after: &'a [Option<u64>],
    interval: Duration,
) -> impl Iterator<Item = IoReading> + 'a {
    metrics
        .iter()
        .zip(before)
        .zip(after)
        .filter_map(move |(((_, label, unit), before), after)| {
            let total = (*after)?;
            let scale = if matches!(unit, Unit::Calls) { 10 } else { 1 };
            Some(IoReading {
                label,
                unit: *unit,
                total,
                rate: rate(*before, total, scale, interval),
            })
        })
}

fn rate(before: Option<u64>, after: u64, scale: u128, interval: Duration) -> Option<u64> {
    let delta = after.checked_sub(before?)?;
    units_per_second(u128::from(delta) * scale, interval)
}

impl Target {
    pub fn process_io_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        cancel: oneshot::Receiver<()>,
    ) -> Result<IoSnapshot> {
        let command = format!(
            "/bin/sh -c {} w11term-health-process-io {pid} {started}",
            triage::quote(PROBE),
        );
        let response = self.read_blocking(
            "SSH process I/O",
            command,
            Duration::from_secs(7),
            2048,
            cancel,
        )?;
        parse(&response)
    }

    pub fn process_storage_sample_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<StorageSample> {
        super::super::NETWORK.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancel => anyhow::bail!("SSH process storage I/O was canceled"),
                result = self.process_storage_sample(pid, started) => result,
            }
        })
    }

    /// A missed watch deadline leaves a gap, including time spent waiting
    /// behind other probes on this connection.
    pub fn process_storage_watch_slot_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        deadline: std::time::Instant,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Option<StorageSample>> {
        super::super::NETWORK.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancel => anyhow::bail!("SSH process storage I/O was canceled"),
                result = super::record::sample_recording_slot(
                    deadline.into(), self.process_storage_sample(pid, started)
                ) => result,
            }
        })
    }

    async fn process_storage_sample(&self, pid: NonZeroU32, started: u64) -> Result<StorageSample> {
        let command = format!(
            "/bin/sh -c {} w11term-health-process-io {pid} {started} watch",
            triage::quote(PROBE),
        );
        let response = self
            .read_on_connection(
                "SSH process storage I/O",
                command,
                Duration::from_secs(4),
                1024,
                false,
            )
            .await?;
        parse_storage(&response)
    }
}

fn parse(raw: &[u8]) -> Result<IoSnapshot> {
    let mut lines = reply(raw)?;
    let before = sample(&mut lines, "sample\tbefore\t")?;
    let after = sample(&mut lines, "sample\tafter\t")?;
    finish_reply(&mut lines)?;
    let interval = comparable_interval(after.uptime, before.uptime)
        .context("No comparable interval between I/O samples")?;
    Ok(IoSnapshot {
        interval,
        before,
        after,
    })
}

fn parse_storage(raw: &[u8]) -> Result<StorageSample> {
    let mut lines = reply(raw)?;
    let reading = sample(&mut lines, "sample\twatch\t")?;
    finish_reply(&mut lines)?;
    let [read, write, canceled] = reading.storage;
    ensure!(
        (read.is_some() || write.is_some())
            && canceled.is_none()
            && reading.calls.iter().all(Option::is_none),
        "Invalid process storage I/O counters"
    );
    Ok(StorageSample {
        uptime: reading.uptime,
        read,
        write,
    })
}

fn reply(raw: &[u8]) -> Result<std::str::Lines<'_>> {
    ensure!(raw.ends_with(b"end\n"), "Incomplete process I/O response");
    let mut lines = std::str::from_utf8(raw)?.lines();
    ensure!(
        lines.next() == Some("w11term-health-process-io-v1"),
        "Invalid process I/O response"
    );
    Ok(lines)
}

fn finish_reply(lines: &mut std::str::Lines<'_>) -> Result<()> {
    ensure!(
        lines.next() == Some("end") && lines.next().is_none(),
        "Incomplete process I/O response"
    );
    Ok(())
}

fn sample(lines: &mut std::str::Lines<'_>, prefix: &str) -> Result<Sample> {
    let uptime = lines
        .next()
        .and_then(|line| line.strip_prefix(prefix))
        .context("Missing process I/O sample time")?
        .parse()
        .context("Invalid process I/O sample time")?;
    let uptime = Duration::try_from_secs_f64(uptime).context("Invalid process I/O sample time")?;
    let mut sample = Sample {
        uptime,
        storage: [None; STORAGE.len()],
        calls: [None; CALLS.len()],
    };
    for line in lines.by_ref() {
        if line == "sample-end" {
            ensure!(
                sample
                    .storage
                    .iter()
                    .chain(&sample.calls)
                    .any(Option::is_some),
                "Missing process I/O counters"
            );
            return Ok(sample);
        }
        let (name, value) = line
            .split_once('\t')
            .context("Invalid process I/O counter")?;
        let slot = STORAGE
            .iter()
            .position(|(key, _, _)| *key == name)
            .map(|index| &mut sample.storage[index])
            .or_else(|| {
                CALLS
                    .iter()
                    .position(|(key, _, _)| *key == name)
                    .map(|index| &mut sample.calls[index])
            })
            .context("Unknown process I/O counter")?;
        ensure!(
            slot.replace(value.parse().context("Invalid I/O counter value")?)
                .is_none(),
            "Duplicate process I/O counter"
        );
    }
    anyhow::bail!("Incomplete process I/O sample")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_uses_elapsed_linux_time_and_keeps_directions_independent() -> Result<()> {
        let probe = |uptime, counters: &str| {
            parse_storage(
                format!("w11term-health-process-io-v1\nsample\twatch\t{uptime}\n{counters}\nsample-end\nend\n").as_bytes()
            )
        };
        let before = probe("100", "read_bytes\t2000\nwrite_bytes\t8000")?;
        let after = probe("105", "read_bytes\t2000\nwrite_bytes\t18240")?;
        let rates = after.rates_since(&before).unwrap();
        assert_eq!(rates.elapsed, Duration::from_secs(5));
        assert_eq!(rates.read, Some(0));
        assert_eq!(rates.write, Some(2048));
        let unavailable = probe("110", "read_bytes\t100")?;
        let rates = unavailable.rates_since(&after).unwrap();
        assert_eq!(rates.read, None);
        assert_eq!(rates.write, None);
        let write_only = probe("110", "write_bytes\t28480")?;
        assert_eq!(write_only.rates_since(&after).unwrap().write, Some(2048));
        assert!(before.rates_since(&after).is_none());
        assert!(
            probe("140", "write_bytes\t28480")?
                .rates_since(&after)
                .is_none()
        );
        assert!(probe("140", "syscr\t4").is_err());
        Ok(())
    }

    #[test]
    fn preserves_zero_and_unavailable_rates_without_subtracting_cancelled_writes() -> Result<()> {
        let raw = b"w11term-health-process-io-v1\nsample\tbefore\t100.50\n\
            write_bytes\t4096\nread_bytes\t200\ncancelled_write_bytes\t0\nsyscr\t3\nsample-end\n\
            sample\tafter\t102.50\nwrite_bytes\t12288\nread_bytes\t10\ncancelled_write_bytes\t1000000\n\
            syscr\t4\nsyscw\t8\nrchar\t256\nsample-end\nend\n";
        let snapshot = parse(raw)?;
        assert_eq!(snapshot.interval, Duration::from_secs(2));
        assert_eq!(
            snapshot
                .storage()
                .map(|row| (row.total, row.rate))
                .collect::<Vec<_>>(),
            [(10, None), (12288, Some(4096)), (1_000_000, Some(500_000))]
        );
        assert_eq!(
            snapshot
                .calls()
                .map(|row| (row.total, row.rate))
                .collect::<Vec<_>>(),
            [(256, None), (4, Some(5)), (8, None)]
        );
        assert!(parse(&raw[..raw.len() - 4]).is_err());
        let invalid = String::from_utf8(raw.to_vec())?.replace("102.50", "100.50");
        assert!(parse(invalid.as_bytes()).is_err());
        let unchanged = String::from_utf8(raw.to_vec())?.replace("syscr\t4", "syscr\t3");
        assert_eq!(
            parse(unchanged.as_bytes())?.calls().nth(1).unwrap().rate,
            Some(0)
        );
        Ok(())
    }
}
