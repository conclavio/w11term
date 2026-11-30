use super::{Target, comparable_interval, triage, units_per_second};
use anyhow::{Context, Result, ensure};
use std::{num::NonZeroU32, time::Duration};
use tokio::sync::oneshot;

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
            let rate = before
                .and_then(|before| total.checked_sub(before))
                .and_then(|delta| {
                    let scale = if matches!(unit, Unit::Calls) { 10 } else { 1 };
                    units_per_second(u128::from(delta) * scale, interval)
                });
            Some(IoReading {
                label,
                unit: *unit,
                total,
                rate,
            })
        })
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
}

fn parse(raw: &[u8]) -> Result<IoSnapshot> {
    ensure!(raw.ends_with(b"end\n"), "Incomplete process I/O response");
    let mut lines = std::str::from_utf8(raw)?.lines();
    ensure!(
        lines.next() == Some("w11term-health-process-io-v1"),
        "Invalid process I/O response"
    );
    let before = sample(&mut lines, "sample\tbefore\t")?;
    let after = sample(&mut lines, "sample\tafter\t")?;
    ensure!(
        lines.next() == Some("end") && lines.next().is_none(),
        "Incomplete process I/O response"
    );
    let interval = comparable_interval(after.uptime, before.uptime)
        .context("No comparable interval between I/O samples")?;
    Ok(IoSnapshot {
        interval,
        before,
        after,
    })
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
