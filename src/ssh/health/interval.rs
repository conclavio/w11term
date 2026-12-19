//! Minimal numeric baseline for a pair of user-requested readings. A scratchpad
//! should never have to retain the full snapshot or an identifiable boot ID.
use super::{
    BlockIoUsage, CpuTicks, PacketProblems, ProcessScope, Snapshot, Target, block_io,
    comparable_interval, memory_activity, network,
};
use anyhow::{Context, Result, bail};
use std::{
    collections::BTreeMap,
    hash::{BuildHasher, Hash, RandomState},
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
    pressure: super::StallTimes,
    oom_kills: Option<u64>,
    disks: Option<AnonymousSet<block_io::Counters>>,
    interfaces: Option<AnonymousSet<network::Interface>>,
}

pub struct ActivityInterval {
    pub elapsed: Duration,
    pub cpu: Option<u8>,
    pub busiest: Option<(u32, u8)>,
    pub memory: memory_activity::Rates,
    pub pressure: super::StallTimes,
    pub oom_kills: Option<u64>,
    pub disk: Option<DiskActivity>,
    pub network: Option<InterfaceActivity>,
}

pub struct DiskActivity {
    pub elapsed: Duration,
    pub usage: BlockIoUsage,
}

pub struct InterfaceActivity {
    pub elapsed: Duration,
    pub rx_bytes_per_second: u64,
    pub tx_bytes_per_second: u64,
    pub problems: Option<PacketProblems>,
}

// The two probes can have different sample times. Keep each subsystem's
// clock and comparable numeric counters, never the names of its devices.
pub(super) struct AnonymousSet<T> {
    uptime: Duration,
    members: BTreeMap<u64, T>,
}

impl<T> AnonymousSet<T> {
    pub(super) fn new<K: Hash>(
        key: &RandomState,
        uptime: Duration,
        items: impl IntoIterator<Item = (K, T)>,
    ) -> Option<Self> {
        let mut members = BTreeMap::new();
        for (identity, counters) in items {
            if members.insert(key.hash_one(identity), counters).is_some() {
                return None;
            }
        }
        Some(Self { uptime, members })
    }

    // A partial set, changed identity or counter reset prevents a reliable
    // ranking. Keep the rest of the Health interval independently usable.
    fn peak<K: Ord, V>(
        &self,
        previous: &Self,
        measure: impl Fn(&T, &T, Duration) -> Option<(K, V)>,
    ) -> Option<V> {
        if self.members.len() != previous.members.len() {
            return None;
        }
        let elapsed = comparable_interval(self.uptime, previous.uptime)?;
        let mut best = None;
        for (tag, current) in &self.members {
            let (score, sample) = measure(current, previous.members.get(tag)?, elapsed)?;
            if best.as_ref().is_none_or(|(prior, _)| score > *prior) {
                best = Some((score, sample));
            }
        }
        best.map(|(_, sample)| sample)
    }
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
            pressure: self.pressure_totals,
            oom_kills: self.oom_kills,
            disks: self.block_io.and_then(|sample| sample.into_activity(&KEY)),
            interfaces: self.network.and_then(|sample| sample.into_activity(&KEY)),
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
        let pressure = self.pressure.since(&before.pressure, elapsed);
        let oom_kills = self
            .oom_kills
            .zip(before.oom_kills)
            .and_then(|(n, old)| n.checked_sub(old));
        let disk = self
            .disks
            .as_ref()
            .zip(before.disks.as_ref())
            .and_then(|(now, old)| {
                now.peak(old, |current, previous, elapsed| {
                    let usage = current.usage(previous, elapsed)?;
                    let bytes = u128::from(usage.read_bytes_per_second)
                        + u128::from(usage.write_bytes_per_second);
                    Some(((usage.busy_percent, bytes), DiskActivity { elapsed, usage }))
                })
            });
        let network = self
            .interfaces
            .as_ref()
            .zip(before.interfaces.as_ref())
            .and_then(|(now, old)| {
                now.peak(old, |current, previous, elapsed| {
                    let reading = current.activity(previous, elapsed)?;
                    let bytes = u128::from(reading.rx_bytes_per_second)
                        + u128::from(reading.tx_bytes_per_second);
                    Some((bytes, reading))
                })
            });
        (cpu.is_some()
            || memory.available()
            || pressure.available()
            || oom_kills.is_some()
            || disk.is_some()
            || network.is_some())
        .then_some(ActivityInterval {
            elapsed,
            cpu,
            busiest,
            memory,
            pressure,
            oom_kills,
            disk,
            network,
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
    fn paired_devices_rank_by_busy_time_and_combined_traffic_on_independent_clocks() {
        let interval = probe(AFTER).since(&probe(BEFORE)).unwrap();
        let disk = interval.disk.unwrap();
        assert_eq!(disk.elapsed, Duration::from_secs(4));
        assert_eq!(disk.usage.busy_percent, 75);
        assert_eq!(disk.usage.read_bytes_per_second, 512);
        assert_eq!(disk.usage.write_bytes_per_second, 0);
        assert_eq!(disk.usage.timing.read_wait_micros, Some(1000));
        assert_eq!(disk.usage.timing.write_wait_micros, None);
        assert_eq!(disk.usage.timing.average_queue_thousandths, Some(500));
        let link = interval.network.unwrap();
        assert_eq!(link.elapsed, Duration::from_secs(6));
        assert_eq!(link.rx_bytes_per_second, 150);
        assert_eq!(link.tx_bytes_per_second, 120);
        let problems = link.problems.unwrap();
        assert_eq!(problems.receive_drops, 3);
        assert_eq!(problems.transmit_errors, 0);
    }

    const BEFORE: &str = concat!(
        "block-io\t8\t0\tdiskA\t9\t10\t10\t100\t0\t2\t5\t0\t0\t70\n",
        "block-io\t8\t1\tdiskB\t7\t1\t1\t1\t0\nblock-io-end\t100\tcomplete\n",
        "network\tlanA\t1\t40\t50\t1\t8\t9\t5\nnetwork\tlanB\t2\t9\t10\nnetwork-end\t100\tcomplete"
    );
    const AFTER: &str = concat!(
        "block-io\t8\t0\tdiskA\t9\t14\t10\t3100\t0\t6\t9\t0\t0\t2070\n",
        "block-io\t8\t1\tdiskB\t7\t9000\t1\t1000\t0\nblock-io-end\t104\tcomplete\n",
        "network\tlanA\t1\t940\t770\t1\t11\t9\t5\nnetwork\tlanB\t2\t1209\t10\nnetwork-end\t106\tcomplete"
    );

    fn probe(data: &str) -> ActivityCounters {
        let mut disks = block_io::Decoder::default();
        let mut links = network::Decoder::default();
        for line in data.lines() {
            if line.starts_with("network") {
                links.record(line.as_bytes());
            } else {
                disks.record(line.as_bytes());
            }
        }
        let mut sample = reading(data != BEFORE);
        sample.block_io = disks.finish();
        sample.network = links.finish();
        sample.into_activity_counters().unwrap()
    }

    #[test]
    fn incomplete_changed_and_reset_devices_only_hide_the_affected_ranking() {
        let before = probe(BEFORE);
        for data in [
            AFTER.replace("104\tcomplete", "104\tpartial"),
            AFTER.replace("diskB\t7", "diskB\t8"),
            AFTER.replace("diskB", "other"),
            AFTER.replace("9000", "0"),
            AFTER.replace("104\tcomplete", "100\tcomplete"),
        ] {
            let interval = probe(&data).since(&before).unwrap();
            assert!(interval.disk.is_none());
            assert!(interval.network.is_some());
        }
        for data in [
            AFTER.replace("106\tcomplete", "106\tpartial"),
            AFTER.replace("lanB\t2", "lanB\t3"),
            AFTER.replace("lanB", "other"),
            AFTER.replace("1209", "0"),
            AFTER.replace("106\tcomplete", "140\tcomplete"),
        ] {
            let interval = probe(&data).since(&before).unwrap();
            assert!(interval.disk.is_some());
            assert!(interval.network.is_none());
        }
        let reset = probe(&AFTER.replace("\t11\t9", "\t7\t9"));
        let link = reset.since(&before).unwrap().network.unwrap();
        assert_eq!(link.rx_bytes_per_second, 150);
        assert_eq!(link.problems, None);
    }

    fn pressure_reading(clock: &str, rows: &[(&str, &str, &str)]) -> Snapshot {
        let mut text = format!(
            "w11term-health-v1\nboot-id\t0b95c6a7-b869-42c8-9a3c-061d23ac6001\nuptime\t{clock}\nload\t0\t0\t0\ncpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8\nmemory\tMemFree\t4\n"
        );
        for (resource, scope, total) in rows {
            text.push_str(&format!(
                "pressure\t{resource}\t{scope} avg10=0.01 avg60=0.00 avg300=0.00 {total}\n"
            ));
        }
        text.push_str("end\n");
        parse(text.as_bytes()).unwrap()
    }

    #[test]
    fn pressure_alone_can_measure_an_interval_without_adding_full_to_some() {
        let reading = |clock: &str, cpu: &str, memory: &str, full: &str| {
            pressure_reading(
                clock,
                &[
                    ("cpu", "some", cpu),
                    ("cpu", "full", cpu),
                    ("memory", "some", memory),
                    ("memory", "full", full),
                    ("io", "some", "total=9"),
                    ("io", "full", "total=0"),
                ],
            )
            .into_activity_counters()
            .unwrap()
        };
        let first = reading("100.00", "total=7654321", "total=123", "total=100");
        let second = reading("105.00", "total=7666666", "total=900", "total=105");
        let interval = second.since(&first).unwrap();
        assert_eq!(interval.cpu, None);
        assert_eq!(
            interval.pressure.measurements().collect::<Vec<_>>(),
            [
                ("CPU some", Duration::from_micros(12_345)),
                ("Memory some", Duration::from_micros(777)),
                ("Memory full", Duration::from_micros(5)),
                ("I/O some", Duration::ZERO),
                ("I/O full", Duration::ZERO),
            ]
        );
    }

    #[test]
    fn ambiguous_or_reset_pressure_omits_only_that_counter_and_preserves_averages() {
        let first = pressure_reading(
            "10.25",
            &[
                ("cpu", "some", "total=1"),
                ("memory", "some", "total=10"),
                ("io", "some", "total=20"),
            ],
        )
        .into_activity_counters()
        .unwrap();
        for total in [
            "",
            "total=4",
            "total=+30",
            "total=30 total=31",
            "total=bad",
            "total=9990000",
            "total=18446744073709551616",
        ] {
            let next = pressure_reading(
                "11.25",
                &[
                    ("cpu", "some", "total=2"),
                    ("cpu", "some", "total=3"),
                    ("memory", "some", total),
                    ("memory", "full", "total=3"),
                    ("io", "some", "total=21"),
                ],
            );
            assert_eq!(next.pressure.memory.some, Some([0.01, 0.0, 0.0]));
            let interval = next
                .into_activity_counters()
                .unwrap()
                .since(&first)
                .unwrap();
            assert_eq!(
                interval.pressure.measurements().collect::<Vec<_>>(),
                [("I/O some", Duration::from_micros(1)),]
            );
        }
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
