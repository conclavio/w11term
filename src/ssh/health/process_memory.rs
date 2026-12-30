use super::{Target, triage};
use anyhow::{Context, Result, bail, ensure};
use std::{num::NonZeroU32, sync::Arc, time::Duration};
use tokio::sync::oneshot;

const PROBE: &str = concat!(
    "# w11term-health-process-memory-v1\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-process-cgroup.sh"),
    include_str!("../health-process-memory.sh"),
);
const MAX_PROBE_BYTES: usize = 32 * 1024;

pub mod analysis;
mod cgroup;
pub mod comparison;
pub mod history;
mod record;
pub mod report;
pub use cgroup::{CgroupMemory, LimitMargin, MemoryValue, ParentCoverage};
type Field = (&'static str, &'static str);
const RESIDENT: [Field; 6] = [
    ("VmRSS", "Resident (RSS)"),
    ("RssAnon", "Anonymous RSS"),
    ("RssFile", "File-backed RSS"),
    ("RssShmem", "Shared-memory RSS"),
    ("VmHWM", "Peak RSS"),
    ("VmSwap", "Private anonymous swap"),
];
const PROPORTIONAL: [Field; 7] = [
    ("Pss", "Proportional resident (PSS)"),
    ("Pss_Anon", "Anonymous PSS"),
    ("Pss_File", "File-backed PSS"),
    ("Pss_Shmem", "Shared-memory PSS"),
    ("Private_Clean", "Private clean resident"),
    ("Private_Dirty", "Private dirty resident"),
    ("SwapPss", "Proportional swap"),
];

pub struct ProcessMemory {
    resident: [Option<u64>; RESIDENT.len()],
    rollup: [Option<u64>; PROPORTIONAL.len()],
    pub cgroup: Option<Box<CgroupMemory>>,
    probe_output: Box<str>,
}

/// Process memory counters shared by live charts and saved recordings.
/// Missing counters stay distinct from measured zeroes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryUsage {
    pub rss_bytes: Option<u64>,
    pub pss_bytes: Option<u64>,
    pub private_swap_bytes: Option<u64>,
}

impl ProcessMemory {
    pub fn usage(&self) -> MemoryUsage {
        let resident = |field| {
            measured(&RESIDENT, &self.resident)
                .find_map(|((name, _), value)| (name == field).then_some(value))
        };
        MemoryUsage {
            rss_bytes: resident("VmRSS"),
            pss_bytes: measured(&PROPORTIONAL, &self.rollup)
                .find_map(|((name, _), value)| (name == "Pss").then_some(value)),
            private_swap_bytes: resident("VmSwap"),
        }
    }

    pub fn resident(&self) -> impl Iterator<Item = (&'static str, u64)> {
        counters(&RESIDENT, &self.resident)
    }

    pub fn rollup(&self) -> impl Iterator<Item = (&'static str, u64)> {
        counters(&PROPORTIONAL, &self.rollup)
    }
}

fn counters<'a>(
    fields: &'a [Field],
    values: &'a [Option<u64>],
) -> impl Iterator<Item = (&'static str, u64)> + 'a {
    measured(fields, values).map(|((_, label), value)| (label, value))
}

fn measured<'a>(
    fields: &'a [Field],
    values: &'a [Option<u64>],
) -> impl Iterator<Item = (Field, u64)> + 'a {
    fields
        .iter()
        .zip(values)
        .filter_map(|(&field, &value)| Some((field, value?)))
}

impl Target {
    pub fn process_memory_blocking(
        self,
        pid: NonZeroU32,
        start_ticks: u64,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ProcessMemory> {
        crate::ssh::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH process memory was canceled"),
                result = self.process_memory(pid, start_ticks) => result,
            }
        })
    }

    /// Waiting for the Health channel and reading memory must fit in this
    /// slot. A timeout leaves a gap in the live history.
    pub fn process_memory_watch_slot_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        deadline: std::time::Instant,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Option<report::Report>> {
        crate::ssh::NETWORK.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH process memory watch was canceled"),
                result = super::record::sample_recording_slot(
                    deadline.into(), self.collect_process_memory_report(pid, started)
                ) => result,
            }
        })
    }

    pub(crate) async fn collect_process_memory_report(
        &self,
        pid: NonZeroU32,
        start_ticks: u64,
    ) -> Result<report::Report> {
        let memory = self.process_memory(pid, start_ticks).await?;
        Ok(report::Report::new(
            self.endpoint(),
            (pid, start_ticks),
            chrono::Local::now().fixed_offset(),
            false,
            Arc::new(memory),
        ))
    }

    async fn process_memory(&self, pid: NonZeroU32, start_ticks: u64) -> Result<ProcessMemory> {
        let command = format!(
            "/bin/sh -c {} w11term-health-process-memory {pid} {start_ticks}",
            triage::quote(PROBE),
        );
        let output = self
            .read_on_connection(
                "SSH process memory",
                command,
                Duration::from_secs(7),
                MAX_PROBE_BYTES,
                false,
            )
            .await?;
        parse(&output)
    }
}

fn parse(raw: &[u8]) -> Result<ProcessMemory> {
    ensure!(
        raw.len() <= MAX_PROBE_BYTES,
        "Process memory reading exceeds 32 KiB"
    );
    let output = std::str::from_utf8(raw)?;
    let body = output
        .strip_prefix("w11term-health-process-memory-v1\n")
        .and_then(|body| body.strip_suffix("\nend\n"))
        .context("Invalid process memory response")?;
    let mut memory = ProcessMemory {
        resident: [None; RESIDENT.len()],
        rollup: [None; PROPORTIONAL.len()],
        cgroup: None,
        probe_output: output.into(),
    };
    for line in body.lines().filter(|line| !line.is_empty()) {
        let (field, value) = line
            .split_once('\t')
            .context("Invalid process memory field")?;
        if let Some(field) = field.strip_prefix("cgroup.") {
            if field == "path" {
                ensure!(memory.cgroup.is_none(), "Duplicate memory cgroup path");
                memory.cgroup = Some(Box::new(CgroupMemory::new(value)?));
            } else {
                memory
                    .cgroup
                    .as_mut()
                    .context("Missing memory cgroup path")?
                    .record(field, value)?;
            }
            continue;
        }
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
    if let Some(group) = &memory.cgroup {
        group.validate()?;
    }
    Ok(memory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_tracks_current_process_bytes_and_preserves_gaps() -> Result<()> {
        let full = parse(
            b"w11term-health-process-memory-v1\nVmHWM\t99\nVmRSS\t42\nPss\t17\nSwapPss\t5\nVmSwap\t8\nend\n",
        )?;
        assert_eq!(
            full.usage(),
            MemoryUsage {
                rss_bytes: Some(42 * 1024),
                pss_bytes: Some(17 * 1024),
                private_swap_bytes: Some(8 * 1024),
            }
        );
        let partial =
            parse(b"w11term-health-process-memory-v1\nVmHWM\t99\nPss_Anon\t12\nVmSwap\t0\nend\n")?;
        assert_eq!(
            partial.usage(),
            MemoryUsage {
                rss_bytes: None,
                pss_bytes: None,
                private_swap_bytes: Some(0),
            }
        );
        Ok(())
    }

    #[test]
    fn separates_complete_rollup_from_missing_fields_and_keeps_explicit_zero() -> Result<()> {
        let result = parse(b"w11term-health-process-memory-v1\nVmRSS\t4096\nRssAnon\t0\nPss\t1024\nPss_File\t256\nend\n")?;
        assert_eq!(
            result.resident().collect::<Vec<_>>(),
            [("Resident (RSS)", 4 << 20), ("Anonymous RSS", 0)]
        );
        assert!(result.cgroup.is_none());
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

    #[test]
    fn reads_optional_group_sizes_and_local_events_without_losing_zero() -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};

        let path = b"/system.slice/worker \\ unit\xff";
        let encoded = STANDARD.encode(path);
        let result = parse(
            format!(
                "w11term-health-process-memory-v1\nVmRSS\t1\ncgroup.path\t{encoded}\n\
             cgroup.memory.current\t1073741824\ncgroup.memory.max\tmax\n\
             cgroup.memory.swap.current\t0\ncgroup.event.oom_kill\t0\ncgroup.event.high\t5\nend\n"
            )
            .as_bytes(),
        )?;
        let group = result.cgroup.unwrap();
        assert_eq!(group.path, path);
        assert_eq!(
            group.sizes().collect::<Vec<_>>(),
            [
                ("Group memory used", MemoryValue::Bytes(1 << 30)),
                ("Group memory hard limit", MemoryValue::Unlimited),
                ("Group swap used", MemoryValue::Bytes(0)),
            ]
        );
        assert_eq!(
            group.events().collect::<Vec<_>>(),
            [("High threshold events", 5), ("Processes killed by OOM", 0),]
        );
        for invalid in [
            "cgroup.memory.current\t1",
            "cgroup.path\tLy4uL291dHNpZGU=",
            "cgroup.path\tLw==\ncgroup.path\tLw==",
            "cgroup.path\tLw==\ncgroup.memory.current\tmax",
            "cgroup.path\tLw==\ncgroup.event.oom\t0\ncgroup.event.oom\t1",
        ] {
            assert!(
                parse(format!("w11term-health-process-memory-v1\n{invalid}\nend\n").as_bytes())
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn reads_parent_limits_in_path_order_and_reports_partial_coverage() -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};

        let path = STANDARD.encode(b"/system.slice/parent scope/worker");
        let header = format!("w11term-health-process-memory-v1\ncgroup.path\t{path}\n");
        let result = parse(
            format!(
                "{header}cgroup.parent\t1\ncgroup.parent.memory.max\tmax\n\
            cgroup.parent.memory.current\t1234\ncgroup.parent\t2\n\
            cgroup.parent.memory.max\t0\ncgroup.parents\tpartial\nend\n"
            )
            .as_bytes(),
        )?;
        let group = result.cgroup.unwrap();
        assert_eq!(group.parent_coverage(), Some(ParentCoverage::Partial));
        assert_eq!(
            group.tightest_parent_hard_limit(),
            Some((b"/system.slice".as_slice(), 0))
        );
        let parents: Vec<_> = group.parents().collect();
        assert_eq!(
            parents.iter().map(|(path, _)| *path).collect::<Vec<_>>(),
            [
                b"/system.slice/parent scope".as_slice(),
                b"/system.slice".as_slice()
            ]
        );
        assert_eq!(
            parents[0].1.sizes().collect::<Vec<_>>(),
            [
                ("Group memory used", MemoryValue::Bytes(1234)),
                ("Group memory hard limit", MemoryValue::Unlimited),
            ]
        );

        for invalid in [
            "cgroup.parent\t2\ncgroup.parents\tpartial",
            "cgroup.parent\t1",
            "cgroup.parent.memory.current\t1\ncgroup.parents\tmount-root",
            "cgroup.parents\tmount-root\ncgroup.parent\t1",
            "cgroup.parent\t1\ncgroup.parent\t2\ncgroup.parent\t3\ncgroup.parent\t4\ncgroup.parents\tmount-root",
        ] {
            assert!(parse(format!("{header}{invalid}\nend\n").as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn compares_signed_limit_margins_at_each_group_and_preserves_pressure_zeros() -> Result<()> {
        let body = concat!(
            "w11term-health-process-memory-v1\ncgroup.path\tL3RvcC9wYXJlbnQvbGVhZg==\n",
            "cgroup.memory.current\t10\ncgroup.memory.max\t14\ncgroup.memory.high\t8\n",
            "cgroup.memory.swap.current\t4\ncgroup.memory.swap.max\t4\n",
            "cgroup.pressure.some\tavg60=0.50 avg10=1.25 avg300=0.10 total=5000\n",
            "cgroup.pressure.full\tavg10=NaN avg60=0 avg300=0 total=0\n",
            "cgroup.pressure.full\tavg10=0.00 avg60=0.00 avg300=0.00 total=0\n",
            "cgroup.parent\t1\ncgroup.parent.memory.current\t95\ncgroup.parent.memory.high\t90\n",
            "cgroup.parent.memory.max\t96\ncgroup.parent.memory.swap.max\tmax\n",
            "cgroup.parent\t2\ncgroup.parent.memory.max\t0\ncgroup.parents\tpartial\nend\n",
        );
        let memory = parse(body.as_bytes())?;
        let group = memory.cgroup.unwrap();
        let margins = group.limit_margins().collect::<Vec<_>>();
        assert_eq!(
            margins,
            [
                (
                    "Memory hard limit",
                    LimitMargin {
                        path: b"/top/parent",
                        usage: 95,
                        limit: 96
                    }
                ),
                (
                    "Memory high threshold",
                    LimitMargin {
                        path: b"/top/parent",
                        usage: 95,
                        limit: 90
                    }
                ),
                (
                    "Swap hard limit",
                    LimitMargin {
                        path: b"/top/parent/leaf",
                        usage: 4,
                        limit: 4
                    }
                ),
            ]
        );
        assert_eq!(group.pressure.some, Some([1.25, 0.50, 0.10]));
        assert_eq!(group.pressure.full, Some([0.0; 3]));
        assert_eq!(group.parent_coverage(), Some(ParentCoverage::Partial));
        Ok(())
    }

    #[test]
    fn keeps_cgroup_memory_bytes_and_reclaim_counts_separate() -> Result<()> {
        let memory = parse(
            concat!(
                "w11term-health-process-memory-v1\nVmRSS\t4\ncgroup.path\tL3dvcmtlcg==\n",
                "cgroup.stat.pgmajfault\t0\ncgroup.stat.shmem\t2048\ncgroup.stat.file\t8192\n",
                "cgroup.stat.kernel\t4096\ncgroup.stat.anon\t42\ncgroup.stat.anon\t999\n",
                "cgroup.stat.sock\t18446744073709551616\ncgroup.stat.future_counter\t500\n",
                "cgroup.stat.slab_reclaimable\t1024\ncgroup.stat.pgsteal\t12\nend\n",
            )
            .as_bytes(),
        )?;
        assert_eq!(
            memory.resident().collect::<Vec<_>>(),
            [("Resident (RSS)", 4096)]
        );
        let group = memory.cgroup.unwrap();
        assert_eq!(
            group.memory_breakdown().collect::<Vec<_>>(),
            [
                ("Anonymous memory", 42),
                ("File cache including shared memory", 8192),
                ("Kernel memory", 4096),
                ("Shared memory and tmpfs", 2048),
                ("Reclaimable slab", 1024),
            ]
        );
        assert_eq!(
            group.reclaim_counters().collect::<Vec<_>>(),
            [("Major page faults", 0), ("Pages reclaimed", 12)]
        );
        Ok(())
    }
}
