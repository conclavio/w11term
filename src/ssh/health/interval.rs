//! Minimal numeric baseline for a pair of user-requested readings. A scratchpad
//! should never have to retain the full snapshot or an identifiable boot ID.
use super::{CpuTicks, ProcessScope, Snapshot, Target, comparable_interval, memory_activity};
use anyhow::{Context, Result, bail};
use std::{
    collections::BTreeMap,
    hash::{BuildHasher, RandomState},
    sync::LazyLock,
    time::Duration,
};
use tokio::sync::oneshot;

pub struct ActivityCounters {
    boot_tag: u64,
    uptime: Duration,
    cpu: CpuTicks,
    cores: BTreeMap<u32, CpuTicks>,
    memory: memory_activity::Counters,
    oom_kills: Option<u64>,
}

pub struct ActivityInterval {
    pub elapsed: Duration,
    pub cpu: Option<u8>,
    pub busiest: Option<(u32, u8)>,
    pub memory: memory_activity::Rates,
    pub oom_kills: Option<u64>,
}

impl Target {
    /// Release the shared Health queue between the two independent probes.
    /// Cancellation covers both reads and the local timer. Never follow a
    /// new transport for the second measurement.
    pub fn measure_activity_blocking(
        self,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<(Snapshot, ActivityCounters)> {
        super::super::NETWORK.block_on(async {
            let mut lease = self.lease.clone();
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH Health was canceled"),
                _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
                measured = async {
                    let before = self.sample(ProcessScope::None).await?
                        .into_activity_counters()
                        .context("This host did not report a Linux boot ID. Collect a single snapshot instead.")?;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let last = self.sample(ProcessScope::None).await?;
                    Ok((last, before))
                } => measured,
            }
        })
    }
}

impl Snapshot {
    pub fn into_activity_counters(self) -> Option<ActivityCounters> {
        static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
        Some(ActivityCounters {
            boot_tag: KEY.hash_one(self.boot_id.as_deref()?),
            uptime: self.uptime,
            cpu: self.cpu,
            cores: self.cores,
            memory: self.memory_activity,
            oom_kills: self.oom_kills,
        })
    }
}

impl ActivityCounters {
    fn busiest_since(&self, before: &Self) -> Option<(u32, u8)> {
        if self.cores.len() != before.cores.len() {
            return None;
        }
        // A missing, newly online or reset CPU prevents ranking the entire set.
        let mut peak = None;
        for (&id, ticks) in &self.cores {
            let busy = ticks.utilization(*before.cores.get(&id)?)?;
            if peak.is_none_or(|(_, max)| busy > max) {
                peak = Some((id, busy));
            }
        }
        peak
    }

    pub fn since(&self, before: &Self) -> Option<ActivityInterval> {
        if self.boot_tag != before.boot_tag {
            return None;
        }
        let elapsed = comparable_interval(self.uptime, before.uptime)?;
        let cpu = self.cpu.utilization(before.cpu);
        let busiest = cpu.and_then(|_| self.busiest_since(before));
        let memory = self.memory.rates_since(&before.memory, elapsed);
        let oom_kills = self
            .oom_kills
            .zip(before.oom_kills)
            .and_then(|(n, old)| n.checked_sub(old));
        (cpu.is_some() || memory.available() || oom_kills.is_some()).then_some(ActivityInterval {
            elapsed,
            cpu,
            busiest,
            memory,
            oom_kills,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::parse;

    fn reading(after: bool) -> Snapshot {
        let (uptime, busy, idle, swapped, kills) = if after {
            ("105.75", 200, 500, 12, 3)
        } else {
            ("100.75", 100, 400, 10, 2)
        };
        let sample = format!(
            "w11term-health-v1\nboot-id\t0b95c6a7-b869-42c8-9a3c-061d23ac6001\nuptime\t{uptime}\nload\t0\t0\t0\ncpu\tcpu\t{busy}\t0\t0\t{idle}\ncpu\tcpu0\t100\t0\t0\t{idle}\ncpu\tcpu1\t{busy}\t0\t0\t400\nmemory\tMemTotal\t8\nmemory\tMemFree\t4\nmemory-activity\tpswpin\t{swapped}\nmemory-activity\tpgmajfault\t10\noom-kill\t{kills}\nend\n"
        );
        parse(sample.as_bytes()).unwrap()
    }

    #[test]
    fn paired_counts_distinguish_hot_core_missing_counter_and_measured_zero() {
        let first = reading(false).into_activity_counters().unwrap();
        let next = reading(true).into_activity_counters().unwrap();
        let interval = next.since(&first).unwrap();
        assert_eq!(interval.elapsed, Duration::from_secs(5));
        assert_eq!(interval.cpu, Some(50));
        assert_eq!(interval.busiest, Some((1, 100)));
        assert_eq!(interval.oom_kills, Some(1));
        assert_eq!(interval.memory.swap_in_millipages_per_second, Some(400));
        assert_eq!(interval.memory.swap_out_millipages_per_second, None);
        assert_eq!(interval.memory.major_millifaults_per_second, Some(0));
    }

    #[test]
    fn no_activity_for_unknown_or_changed_boot_or_bad_interval() {
        let mut sample = reading(false);
        sample.boot_id = None;
        assert!(sample.into_activity_counters().is_none());
        let first = reading(false).into_activity_counters().unwrap();
        let mut next = reading(true).into_activity_counters().unwrap();
        assert!(first.since(&first).is_none());
        assert!(first.since(&next).is_none());
        next.uptime = first.uptime + Duration::from_millis(30_001);
        assert!(next.since(&first).is_none());
        next.uptime = first.uptime + Duration::from_secs(30);
        assert!(next.since(&first).is_some());
        next.boot_tag ^= 1;
        assert!(next.since(&first).is_none());
    }

    #[test]
    fn resets_and_topology_changes_do_not_invent_a_peak_or_hide_valid_metrics() {
        let first = reading(false).into_activity_counters().unwrap();
        let mut next = reading(true).into_activity_counters().unwrap();
        next.cores.remove(&1);
        next.oom_kills = Some(1);
        let interval = next.since(&first).unwrap();
        assert_eq!(interval.cpu, Some(50));
        assert_eq!(interval.busiest, None);
        assert_eq!(interval.oom_kills, None);
        next.cpu = CpuTicks([0; 8]);
        next.oom_kills = None;
        let interval = next.since(&first).unwrap();
        assert_eq!(interval.cpu, None);
        assert_eq!(interval.memory.swap_in_millipages_per_second, Some(400));
    }
}
