use super::{Target, triage};
use anyhow::{Context, Result, ensure};
use std::{num::NonZeroU32, time::Duration};
use tokio::sync::oneshot;

const PROBE: &str = concat!(
    "# w11term-health-process-memory-v1\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-process-memory.sh"),
);
const RESIDENT: [(&str, &str); 6] = [
    ("VmRSS", "Resident (RSS)"),
    ("RssAnon", "Anonymous RSS"),
    ("RssFile", "File-backed RSS"),
    ("RssShmem", "Shared-memory RSS"),
    ("VmHWM", "Peak RSS"),
    ("VmSwap", "Private anonymous swap"),
];
const PROPORTIONAL: [(&str, &str); 7] = [
    ("Pss", "Proportional resident (PSS)"),
    ("Pss_Anon", "Anonymous PSS"),
    ("Pss_File", "File-backed PSS"),
    ("Pss_Shmem", "Shared-memory PSS"),
    ("Private_Clean", "Private clean resident"),
    ("Private_Dirty", "Private dirty resident"),
    ("SwapPss", "Proportional swap"),
];

#[derive(Default)]
pub struct ProcessMemory {
    resident: [Option<u64>; RESIDENT.len()],
    rollup: [Option<u64>; PROPORTIONAL.len()],
}

impl ProcessMemory {
    pub fn resident(&self) -> impl Iterator<Item = (&'static str, u64)> {
        counters(&RESIDENT, &self.resident)
    }

    pub fn rollup(&self) -> impl Iterator<Item = (&'static str, u64)> {
        counters(&PROPORTIONAL, &self.rollup)
    }
}

fn counters<'a>(
    fields: &'a [(&'static str, &'static str)],
    values: &'a [Option<u64>],
) -> impl Iterator<Item = (&'static str, u64)> + 'a {
    fields
        .iter()
        .zip(values)
        .filter_map(|((_, label), value)| Some((*label, (*value)?)))
}

impl Target {
    pub fn process_memory_blocking(
        self,
        pid: NonZeroU32,
        start_ticks: u64,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ProcessMemory> {
        let command = format!(
            "/bin/sh -c {} w11term-health-process-memory {pid} {start_ticks}",
            triage::quote(PROBE),
        );
        let output = self.read_blocking(
            "SSH process memory",
            command,
            Duration::from_secs(7),
            1024,
            cancel,
        )?;
        parse(&output)
    }
}

fn parse(raw: &[u8]) -> Result<ProcessMemory> {
    let body = std::str::from_utf8(raw)?
        .strip_prefix("w11term-health-process-memory-v1\n")
        .and_then(|body| body.strip_suffix("\nend\n"))
        .context("Invalid process memory response")?;
    let mut memory = ProcessMemory::default();
    for line in body.lines().filter(|line| !line.is_empty()) {
        let (field, value) = line
            .split_once('\t')
            .context("Invalid process memory field")?;
        let bytes = value
            .parse::<u64>()
            .ok()
            .and_then(|kib| kib.checked_mul(1024))
            .context("Invalid process memory size")?;
        let slot = RESIDENT
            .iter()
            .position(|(name, _)| *name == field)
            .map(|index| &mut memory.resident[index])
            .or_else(|| {
                PROPORTIONAL
                    .iter()
                    .position(|(name, _)| *name == field)
                    .map(|index| &mut memory.rollup[index])
            })
            .context("Unknown process memory counter")?;
        ensure!(
            slot.replace(bytes).is_none(),
            "Duplicate process memory counter"
        );
    }
    Ok(memory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_complete_rollup_from_missing_fields_and_keeps_explicit_zero() -> Result<()> {
        let result = parse(b"w11term-health-process-memory-v1\nVmRSS\t4096\nRssAnon\t0\nPss\t1024\nPss_File\t256\nend\n")?;
        assert_eq!(
            result.resident().collect::<Vec<_>>(),
            [("Resident (RSS)", 4 << 20), ("Anonymous RSS", 0)]
        );
        assert_eq!(
            result.rollup().collect::<Vec<_>>(),
            [
                ("Proportional resident (PSS)", 1 << 20),
                ("File-backed PSS", 256 << 10)
            ]
        );
        for invalid in [
            b"w11term-health-process-memory-v1\nVmRSS\t1\n" as &[u8],
            b"w11term-health-process-memory-v1\nVmRSS\t1\nVmRSS\t2\nend\n",
            b"w11term-health-process-memory-v1\nPss\t18446744073709551615\nend\n",
        ] {
            assert!(parse(invalid).is_err());
        }
        Ok(())
    }
}
