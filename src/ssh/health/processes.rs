use super::{comparable_interval, units_per_second};
use anyhow::{Context, Result, bail, ensure};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    num::{NonZeroU64, NonZeroU128},
    time::Duration,
};

const PROCESS_LIMIT: usize = 4096;
const RANKING_LIMIT: usize = 10;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum ProcessScope {
    None,
    Basic,
    Storage,
}

impl From<bool> for ProcessScope {
    fn from(include: bool) -> Self {
        if include { Self::Basic } else { Self::None }
    }
}

#[derive(Debug)]
pub enum Processes {
    NotRequested,
    Unavailable,
    Sample(ProcessSample),
}

#[derive(Debug)]
pub struct Process {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub state: Option<char>,
    pub threads: Option<u32>,
    /// Whole seconds at the start of the scan. A process can start during the scan.
    pub age_seconds: Option<u64>,
    pub name: String,
    pub resident_bytes: u64,
    started: u64,
    total_ticks: u64,
    storage: Option<StorageCounters>,
    major_faults: Option<u64>,
}

#[derive(Debug)]
pub struct ProcessSample {
    units: Units,
    pub partial: bool,
    processes: BTreeMap<u32, Process>,
}

#[derive(Debug)]
struct Units {
    uptime: Duration,
    clock_hz: NonZeroU64,
    page_size: NonZeroU64,
    storage: bool,
}

impl Units {
    fn age_seconds(&self, started: u64) -> Option<u64> {
        // Compare the fractional parts before flooring elapsed time. Scaling
        // only the remainders also works for a large tick count or clock rate.
        let hz = self.clock_hz.get();
        let seconds = self.uptime.as_secs().checked_sub(started / hz)?;
        let borrow = u128::from(self.uptime.subsec_nanos()) * u128::from(hz)
            < u128::from(started % hz) * 1_000_000_000;
        seconds.checked_sub(u64::from(borrow))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StorageRates {
    pub read: u64,
    pub write: u64,
}

#[derive(Clone, Copy, Debug)]
struct StorageCounters {
    read: u64,
    write: u64,
}

impl Process {
    pub fn start_ticks(&self) -> u64 {
        self.started
    }
}

pub struct ProcessReadings<'a, 'b> {
    entries: Vec<(&'a Process, Option<u64>)>,
    comparable: bool,
    counter_interval: Option<(&'b ProcessSample, Duration)>,
    storage_interval: Option<(&'b ProcessSample, Duration)>,
}

impl<'a> ProcessReadings<'a, '_> {
    /// CPU usage in tenths of a percent. A missing value needs a comparable sample.
    pub fn iter(&self) -> impl Iterator<Item = (&'a Process, Option<u64>)> + '_ {
        self.entries.iter().copied()
    }

    pub fn storage_rates(&self, process: &Process) -> Option<StorageRates> {
        let (before, elapsed) = self.storage_interval?;
        let old = before.processes.get(&process.pid)?;
        if old.started != process.started {
            return None;
        }
        let before = old.storage?;
        let now = process.storage?;
        let rate =
            |now: u64, before| units_per_second(u128::from(now.checked_sub(before)?), elapsed);
        Some(StorageRates {
            read: rate(now.read, before.read)?,
            write: rate(now.write, before.write)?,
        })
    }

    pub fn storage_elapsed(&self) -> Option<Duration> {
        self.storage_interval.map(|(_, elapsed)| elapsed)
    }

    /// Major page faults per second, in thousandths of a fault.
    pub fn major_millifaults_per_second(&self, process: &Process) -> Option<u64> {
        let (before, elapsed) = self.counter_interval?;
        let old = before.processes.get(&process.pid)?;
        if old.started != process.started {
            return None;
        }
        let delta = process.major_faults?.checked_sub(old.major_faults?)?;
        units_per_second(u128::from(delta) * 1000, elapsed)
    }

    pub fn top_cpu(&self) -> Option<Vec<(&'a Process, u64)>> {
        if !self.comparable {
            return None;
        }
        let mut ranked: Vec<_> = self
            .iter()
            .filter_map(|(process, usage)| {
                usage
                    .filter(|usage| *usage != 0)
                    .map(|usage| (process, usage))
            })
            .collect();
        ranked.sort_unstable_by_key(|(process, usage)| (Reverse(*usage), process.pid));
        ranked.truncate(RANKING_LIMIT);
        Some(ranked)
    }
}

/// What a comparable earlier scan establishes about a process visible now.
/// Absence from a partial scan cannot establish that a process is new.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProcessBaseline {
    Continuing(u64),
    Reused,
    NewlyListed,
    #[default]
    Unknown,
}

impl ProcessBaseline {
    pub fn resident_bytes(self) -> Option<u64> {
        match self {
            Self::Continuing(bytes) => Some(bytes),
            _ => None,
        }
    }
}

impl ProcessSample {
    /// A rolling comparison skips gaps. A deliberately pinned sample can
    /// span a longer period, provided both snapshots use the same units.
    pub fn resident_interval(&self, earlier: &Self, pinned: bool) -> Option<Duration> {
        if self.units.clock_hz != earlier.units.clock_hz
            || self.units.page_size != earlier.units.page_size
        {
            return None;
        }
        if pinned {
            self.units
                .uptime
                .checked_sub(earlier.units.uptime)
                .filter(|elapsed| !elapsed.is_zero())
        } else {
            comparable_interval(self.units.uptime, earlier.units.uptime)
        }
    }

    pub fn resident_for(&self, pid: u32, start_ticks: u64) -> Option<u64> {
        self.baseline_for(pid, start_ticks).resident_bytes()
    }

    pub fn baseline_for(&self, pid: u32, start_ticks: u64) -> ProcessBaseline {
        match self.processes.get(&pid) {
            Some(old) if old.started == start_ticks => {
                ProcessBaseline::Continuing(old.resident_bytes)
            }
            Some(_) => ProcessBaseline::Reused,
            None if self.partial => ProcessBaseline::Unknown,
            None => ProcessBaseline::NewlyListed,
        }
    }

    /// Match a historical observation only if this PID was already alive before it.
    /// Measure elapsed from before starting the observation through receipt of
    /// this sample, so neither SSH latency nor wall-clock differences weaken the check.
    pub fn matching_process_before(
        &self,
        pid: u32,
        name: &str,
        elapsed: Duration,
    ) -> Option<&Process> {
        let process = self.processes.get(&pid)?;
        if name.trim().is_empty() || process.name != name || process.started == 0 {
            return None;
        }
        // Allow a whole second for uptime precision and round the start to
        // the next kernel tick. Compare in scaled integers to avoid truncation.
        let cutoff = self
            .units
            .uptime
            .checked_sub(elapsed)?
            .checked_sub(Duration::from_secs(1))?;
        let scaled_cutoff = cutoff
            .as_nanos()
            .checked_mul(u128::from(self.units.clock_hz.get()))?;
        let scaled_start = u128::from(process.started.checked_add(1)?) * 1_000_000_000;
        (scaled_start < scaled_cutoff).then_some(process)
    }

    pub fn readable_storage(&self) -> Option<usize> {
        self.units.storage.then(|| {
            self.processes
                .values()
                .filter(|row| row.storage.is_some())
                .count()
        })
    }

    pub fn readings<'a, 'b>(&'a self, previous: Option<&'b Self>) -> ProcessReadings<'a, 'b> {
        let interval = previous.and_then(|before| {
            if self.units.clock_hz != before.units.clock_hz {
                return None;
            }
            let elapsed = self.units.uptime.checked_sub(before.units.uptime)?;
            cpu_denominator(elapsed, self.units.clock_hz).map(|denominator| (before, denominator))
        });
        let counter_interval = previous
            .filter(|before| self.units.clock_hz == before.units.clock_hz)
            .and_then(|before| {
                comparable_interval(self.units.uptime, before.units.uptime)
                    .map(|elapsed| (before, elapsed))
            });
        let storage_interval =
            counter_interval.filter(|(before, _)| self.units.storage && before.units.storage);
        let entries: Vec<_> = self
            .processes
            .values()
            .map(|process| {
                let usage = interval.and_then(|(before, denominator)| {
                    let old = before.processes.get(&process.pid)?;
                    if process.started != old.started {
                        return None;
                    }
                    let ticks = process.total_ticks.checked_sub(old.total_ticks)?;
                    cpu_tenths(ticks, denominator)
                });
                (process, usage)
            })
            .collect();
        let comparable = interval.is_some()
            && (entries.is_empty() || entries.iter().any(|(_, usage)| usage.is_some()));
        ProcessReadings {
            entries,
            comparable,
            counter_interval,
            storage_interval,
        }
    }

    /// CPU usage in tenths of a percent, where 100% is one logical CPU.
    pub fn top_cpu(&self, previous: &Self) -> Option<Vec<(&Process, u64)>> {
        self.readings(Some(previous)).top_cpu()
    }

    pub fn top_memory(&self) -> Vec<&Process> {
        let mut ranked: Vec<_> = self
            .processes
            .values()
            .filter(|process| process.resident_bytes > 0)
            .collect();
        ranked.sort_unstable_by_key(|process| (Reverse(process.resident_bytes), process.pid));
        ranked.truncate(RANKING_LIMIT);
        ranked
    }
}

pub(super) fn cpu_denominator(elapsed: Duration, clock_hz: NonZeroU64) -> Option<NonZeroU128> {
    NonZeroU128::new(elapsed.as_nanos().checked_mul(u128::from(clock_hz.get()))?)
}

pub(super) fn cpu_tenths(ticks: u64, denominator: NonZeroU128) -> Option<u64> {
    let scaled = u128::from(ticks) * 1_000_000_000_000;
    let denominator = denominator.get();
    let quotient = scaled / denominator;
    let round_up = u128::from(scaled % denominator >= denominator.div_ceil(2));
    u64::try_from(quotient + round_up).ok()
}

#[derive(Default)]
pub(super) struct Decoder {
    units: Option<Units>,
    end: Option<bool>,
    unavailable: bool,
    processes: BTreeMap<u32, Process>,
}

impl Decoder {
    pub(super) fn record(
        &mut self,
        kind: &str,
        mut fields: std::str::Split<'_, char>,
    ) -> Result<()> {
        ensure!(
            self.end.is_none() && !self.unavailable,
            "Records follow the Health process status"
        );
        match kind {
            "process-units" | "process-io-units" => {
                ensure!(self.units.is_none(), "Duplicate Health process units");
                let uptime = next(&mut fields)?.parse()?;
                self.units = Some(Units {
                    uptime: Duration::try_from_secs_f64(uptime)
                        .context("Invalid Health process time")?,
                    clock_hz: next(&mut fields)?
                        .parse()
                        .context("Invalid Health process clock")?,
                    page_size: next(&mut fields)?
                        .parse()
                        .context("Invalid Health process page size")?,
                    storage: kind == "process-io-units",
                });
            }
            "process" | "process-linked" | "process-io-linked" => {
                let units = self
                    .units
                    .as_ref()
                    .context("Missing Health process units")?;
                ensure!(
                    units.storage == (kind == "process-io-linked"),
                    "Unexpected Health storage I/O row"
                );
                let pid = next(&mut fields)?.parse()?;
                let parent_pid = (kind != "process")
                    .then(|| {
                        next(&mut fields)?
                            .parse()
                            .context("Invalid Health process parent PID")
                    })
                    .transpose()?;
                let started = next(&mut fields)?.parse()?;
                let user: u64 = next(&mut fields)?.parse()?;
                let system = next(&mut fields)?.parse()?;
                let resident_pages: u64 = next(&mut fields)?.parse()?;
                let name = next(&mut fields)?.to_owned();
                let storage = if units.storage {
                    match (next(&mut fields)?, next(&mut fields)?) {
                        ("-", "-") => None,
                        (read, write) => Some(StorageCounters {
                            read: read
                                .parse()
                                .context("Invalid Health storage read counter")?,
                            write: write
                                .parse()
                                .context("Invalid Health storage write counter")?,
                        }),
                    }
                } else {
                    None
                };
                let major_faults = if kind == "process" {
                    None
                } else {
                    match fields.next() {
                        None | Some("-") => None,
                        Some(value) => Some(
                            value
                                .parse()
                                .context("Invalid Health major fault counter")?,
                        ),
                    }
                };
                let state = if kind == "process" {
                    None
                } else {
                    match fields.next() {
                        None | Some("-") => None,
                        Some(value) => match value.as_bytes() {
                            [code] if code.is_ascii_alphabetic() => Some(char::from(*code)),
                            _ => bail!("Invalid Health process state"),
                        },
                    }
                };
                let threads = if kind == "process" {
                    None
                } else {
                    match fields.next() {
                        None | Some("-") => None,
                        Some(value) => Some(
                            value
                                .parse::<std::num::NonZeroU32>()
                                .context("Invalid Health process thread count")?
                                .get(),
                        ),
                    }
                };
                ensure!(
                    self.processes.len() < PROCESS_LIMIT && pid != 0,
                    "Health process limit or invalid PID"
                );
                let process = Process {
                    pid,
                    parent_pid,
                    state,
                    threads,
                    age_seconds: units.age_seconds(started),
                    name,
                    resident_bytes: resident_pages
                        .checked_mul(units.page_size.get())
                        .context("Invalid Health process RSS")?,
                    started,
                    total_ticks: user
                        .checked_add(system)
                        .context("Invalid Health process CPU time")?,
                    storage,
                    major_faults,
                };
                ensure!(
                    self.processes.insert(pid, process).is_none(),
                    "Duplicate Health process PID"
                );
            }
            "process-end" => match next(&mut fields)? {
                "complete" if self.units.is_some() => self.end = Some(false),
                "partial" if self.units.is_some() => self.end = Some(true),
                "unavailable" if self.units.is_none() => self.unavailable = true,
                _ => bail!("Invalid Health process status"),
            },
            _ => bail!("Unexpected Health process record"),
        }
        ensure!(
            fields.next().is_none(),
            "Extra fields in Health process record"
        );
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Processes> {
        match (self.units, self.end, self.unavailable) {
            (Some(units), Some(partial), false) => Ok(Processes::Sample(ProcessSample {
                units,
                partial,
                processes: self.processes,
            })),
            (None, None, true) => Ok(Processes::Unavailable),
            (None, None, false) => Ok(Processes::NotRequested),
            _ => bail!("Incomplete Health process reply"),
        }
    }
}

fn next<'a>(fields: &mut std::str::Split<'a, char>) -> Result<&'a str> {
    fields.next().context("Missing Health process field")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(rows: &str) -> ProcessSample {
        let mut decoder = Decoder::default();
        for row in rows.lines() {
            let mut fields = row.split('\t');
            decoder.record(fields.next().unwrap(), fields).unwrap();
        }
        let Processes::Sample(sample) = decoder.finish().unwrap() else {
            panic!("expected a complete or partial sample");
        };
        sample
    }

    #[test]
    fn historical_match_requires_the_exact_process_before_the_observation() {
        let readings = sample(concat!(
            "process-units\t100\t100\t4096\n",
            "process\t42\t800\t1\t0\t10\ttwo words\n",
            "process\t43\t800\t1\t0\t10\t\n",
            "process-end\tpartial"
        ));
        let elapsed = Duration::from_secs(60);
        let found = readings
            .matching_process_before(42, "two words", elapsed)
            .unwrap();
        assert_eq!(found.start_ticks(), 800);
        assert!(
            readings
                .matching_process_before(41, "two words", elapsed)
                .is_none()
        );
        for wrong in ["two", "Two words", "two words ", ""] {
            assert!(
                readings
                    .matching_process_before(42, wrong, elapsed)
                    .is_none()
            );
        }
        assert!(readings.matching_process_before(43, "", elapsed).is_none());
        // A replacement can reuse both a PID and a name during triage.
        let reused = sample(concat!(
            "process-units\t101\t100\t4096\n",
            "process\t42\t7900\t1\t0\t10\ttwo words\n",
            "process-end\tcomplete"
        ));
        assert!(
            reused
                .matching_process_before(42, "two words", elapsed)
                .is_none()
        );
    }

    #[test]
    fn historical_match_rejects_uncertain_tick_boundaries_and_overflow() {
        let readings = sample(concat!(
            "process-units\t100\t100\t4096\n",
            "process\t1\t899\t1\t0\t10\tworker\n",
            "process\t2\t0\t1\t0\t10\tworker\n",
            "process\t3\t10001\t1\t0\t10\tworker\n",
            "process\t4\t18446744073709551615\t1\t0\t10\tworker\n",
            "process-end\tcomplete"
        ));
        let matches = |pid, elapsed| {
            readings
                .matching_process_before(pid, "worker", elapsed)
                .is_some()
        };
        // 899 ticks rounds up to 9 s. With the 1 s margin, exactly 90 s is too close.
        assert!(matches(1, Duration::from_nanos(89_999_999_999)));
        assert!(!matches(1, Duration::from_secs(90)));
        assert!(!matches(1, Duration::MAX));
        for pid in [2, 3, 4] {
            assert!(!matches(pid, Duration::ZERO));
        }
        let extreme = sample(concat!(
            "process-units\t1000000000000\t18446744073709551615\t4096\n",
            "process\t1\t1\t1\t0\t10\tworker\n",
            "process-end\tcomplete"
        ));
        assert!(
            extreme
                .matching_process_before(1, "worker", Duration::ZERO)
                .is_none()
        );
    }

    #[test]
    fn major_fault_rates_preserve_fractional_values_and_require_same_process() {
        let before = sample(concat!(
            "process-units\t100\t100\t4096\n",
            "process-linked\t1\t0\t10\t1\t1\t100\tidle\t0\n",
            "process-linked\t2\t1\t20\t1\t1\t100\tworker\t20\n",
            "process-linked\t3\t1\t30\t1\t1\t100\told\t10\n",
            "process-linked\t4\t1\t40\t1\t1\t100\treset\t10\n",
            "process-linked\t5\t1\t50\t1\t1\t100\tunknown\n",
            "process-end\tcomplete\n",
        ));
        let after = concat!(
            "process-linked\t1\t0\t10\t1\t1\t100\tidle\t0\n",
            "process-linked\t2\t1\t20\t1\t1\t100\tworker\t21\n",
            "process-linked\t3\t1\t31\t1\t1\t100\treused\t20\n",
            "process-linked\t4\t1\t40\t1\t1\t100\treset\t9\n",
            "process-linked\t5\t1\t50\t1\t1\t100\tunknown\t20\n",
            "process-linked\t6\t1\t60\t1\t1\t100\tnew\t20\n",
            "process-end\tpartial\n",
        );
        let rates = |uptime| {
            let after = sample(&format!("process-units\t{uptime}\t100\t4096\n{after}"));
            let readings = after.readings(Some(&before));
            readings
                .iter()
                .map(|(process, _)| readings.major_millifaults_per_second(process))
                .collect::<Vec<_>>()
        };
        assert_eq!(rates(102), [Some(0), Some(500), None, None, None, None]);
        assert_eq!(rates(100), [None; 6]);
        assert_eq!(rates(131), [None; 6]);
    }

    #[test]
    fn storage_rates_need_the_same_process_and_two_readable_monotonic_counters() {
        let before = sample(concat!(
            "process-io-units\t100.00\t100\t4096\n",
            "process-io-linked\t2\t1\t10\t1\t1\t100\tworker\t10\t100\n",
            "process-io-linked\t3\t1\t20\t1\t1\t100\told\t10\t100\n",
            "process-io-linked\t4\t1\t30\t1\t1\t100\treset\t10\t100\n",
            "process-io-linked\t5\t1\t40\t1\t1\t100\thidden\t-\t-\n",
            "process-io-linked\t6\t1\t50\t1\t1\t100\tidle\t20\t100\n",
            "process-end\tcomplete"
        ));
        let after = sample(concat!(
            "process-io-units\t105.50\t100\t4096\n",
            "process-io-linked\t2\t1\t10\t1\t1\t100\tworker\t45\t650\t-\tD\t12\n",
            "process-io-linked\t3\t1\t21\t1\t1\t100\treused\t45\t650\n",
            "process-io-linked\t4\t1\t30\t1\t1\t100\treset\t9\t650\n",
            "process-io-linked\t5\t1\t40\t1\t1\t100\thidden\t-\t-\n",
            "process-io-linked\t6\t1\t50\t1\t1\t100\tidle\t20\t100\n",
            "process-io-linked\t7\t1\t60\t1\t1\t100\tnew\t20\t100\n",
            "process-end\tpartial"
        ));
        let interval = after.readings(Some(&before));
        assert_eq!(after.readable_storage(), Some(5));
        assert_eq!(after.processes[&2].state, Some('D'));
        assert_eq!(after.processes[&2].threads, Some(12));
        assert_eq!(after.processes[&3].threads, None);
        assert_eq!(
            interval.storage_elapsed(),
            Some(Duration::from_millis(5500))
        );
        let rates: Vec<_> = interval
            .iter()
            .map(|(process, _)| interval.storage_rates(process))
            .collect();
        assert_eq!(
            rates,
            [
                Some(StorageRates {
                    read: 6,
                    write: 100
                }),
                None,
                None,
                None,
                Some(StorageRates { read: 0, write: 0 }),
                None,
            ]
        );
        let basic = sample("process-units\t100.00\t100\t4096\nprocess-end\tcomplete");
        let late = sample("process-io-units\t200.00\t100\t4096\nprocess-end\tcomplete");
        assert_eq!(basic.readable_storage(), None);
        assert_eq!(after.readings(Some(&basic)).storage_elapsed(), None);
        assert_eq!(late.readings(Some(&after)).storage_elapsed(), None);
        assert_eq!(before.readings(Some(&after)).storage_elapsed(), None);
    }

    #[test]
    fn only_a_complete_baseline_can_show_a_newly_listed_pid() {
        for coverage in ["partial", "complete"] {
            let old = sample(&format!(
                "process-units\t100\t100\t4096\nprocess\t7\t12\t1\t1\t0\tworker\nprocess-end\t{coverage}"
            ));
            assert_eq!(old.baseline_for(7, 12), ProcessBaseline::Continuing(0));
            assert_eq!(old.baseline_for(7, 13), ProcessBaseline::Reused);
            assert_eq!(
                old.baseline_for(17, 12),
                if coverage == "partial" {
                    ProcessBaseline::Unknown
                } else {
                    ProcessBaseline::NewlyListed
                }
            );
        }
    }

    #[test]
    fn resident_comparisons_require_identity_and_compatible_forward_samples() {
        let sample_at = |time, hz, size| {
            sample(&format!(
                "process-units\t{time}\t{hz}\t{size}\nprocess\t7\t12\t1\t1\t10\tworker\nprocess-end\tpartial"
            ))
        };
        let old = sample_at(100, 100, 4096);
        let next = sample_at(105, 100, 4096);
        let late = sample_at(200, 100, 4096);
        assert_eq!(old.resident_for(7, 12), Some(40960));
        assert_eq!(old.resident_for(7, 15), None);
        assert_eq!(old.resident_for(9, 12), None);
        assert_eq!(
            next.resident_interval(&old, false),
            Some(Duration::from_secs(5))
        );
        assert_eq!(late.resident_interval(&old, false), None);
        assert_eq!(
            late.resident_interval(&old, true),
            Some(Duration::from_secs(100))
        );
        for pinned in [false, true] {
            assert_eq!(old.resident_interval(&next, pinned), None);
            assert_eq!(next.resident_interval(&next, pinned), None);
            assert_eq!(
                sample_at(105, 250, 4096).resident_interval(&old, pinned),
                None
            );
            assert_eq!(
                sample_at(105, 100, 8192).resident_interval(&old, pinned),
                None
            );
        }
    }

    #[test]
    fn process_age_uses_the_remote_clock_and_floors_only_after_subtraction() {
        let reading = sample(concat!(
            "process-units\t120.25\t250\t4096\n",
            "process\t1\t0\t0\t0\t0\tboot\n",
            "process-linked\t2\t1\t15062\t0\t0\t0\tolder\n",
            "process-linked\t3\t1\t15063\t0\t0\t0\tnewer\n",
            "process-linked\t4\t1\t30062\t0\t0\t0\tjust started\n",
            "process-linked\t5\t1\t30063\t0\t0\t0\tduring scan\n",
            "process-end\tpartial"
        ));
        assert_eq!(
            reading
                .processes
                .values()
                .map(|p| p.age_seconds)
                .collect::<Vec<_>>(),
            [Some(120), Some(60), Some(59), Some(0), None]
        );
    }

    #[test]
    fn rejects_malformed_states_and_invalid_or_extra_thread_counts() {
        for suffix in [
            "",
            "DD",
            "8",
            "é",
            "D\tS",
            "Z\t0",
            "D\t4294967296",
            "D\t1\t2",
        ] {
            let mut decoder = Decoder::default();
            decoder
                .record("process-units", "100.25\t100\t4096".split('\t'))
                .unwrap();
            let record = format!("2\t1\t32\t10\t5\t100\tlauncher\t8\t{suffix}");
            assert!(
                decoder
                    .record("process-linked", record.split('\t'))
                    .is_err()
            );
        }
    }

    #[test]
    fn reads_parent_ids_and_states_without_guessing_them_for_legacy_process_rows() {
        let sample = sample(concat!(
            "process-units\t100.25\t100\t4096\n",
            "process-linked\t2\t0\t32\t10\t5\t100\tlauncher\t8\tS\n",
            "process-linked\t3\t2\t35\t20\t2\t9000\tworker\n",
            "process\t5\t40\t8\t1\t0\tlegacy\n",
            "process-end\tcomplete"
        ));
        let readings = sample.readings(None);
        assert_eq!(
            readings
                .iter()
                .map(|(process, _)| (process.pid, process.parent_pid, process.state))
                .collect::<Vec<_>>(),
            [(2, Some(0), Some('S')), (3, Some(2), None), (5, None, None)]
        );
    }

    #[test]
    fn ranks_by_interval_cpu_and_rss_without_counting_reused_pids() {
        let before = sample(concat!(
            "process-units\t100.25\t100\t4096\n",
            "process\t9\t30\t50\t5\t1000\ta (worker)\n",
            "process\t2\t32\t10\t5\t100\told\n",
            "process\t3\t35\t20\t2\t9000\tdatabase\n",
            "process\t5\t40\t8\t1\t0\tidle\n",
            "process-end\tcomplete"
        ));
        let after = sample(concat!(
            "process-units\t101.25\t100\t4096\n",
            "process\t9\t30\t190\t15\t2000\ta (worker)\n",
            "process\t2\t36\t900\t15\t100\treused\n",
            "process\t3\t35\t23\t4\t9000\tdatabase\n",
            "process\t4\t50\t1500\t1\t1\tnew\n",
            "process\t5\t40\t8\t1\t0\tidle\n",
            "process-end\tpartial"
        ));
        assert!(after.partial);
        let cpu = after.top_cpu(&before).unwrap();
        assert_eq!(
            cpu.iter()
                .map(|(process, usage)| (process.pid, *usage))
                .collect::<Vec<_>>(),
            [(9, 1500), (3, 50)]
        );
        let rows = after.readings(Some(&before));
        assert_eq!(
            rows.iter()
                .map(|(process, usage)| (process.pid, usage))
                .collect::<Vec<_>>(),
            [
                (2, None),
                (3, Some(50)),
                (4, None),
                (5, Some(0)),
                (9, Some(1500))
            ]
        );
        let memory = after.top_memory();
        assert_eq!(memory[0].pid, 3);
        assert_eq!(memory[0].resident_bytes, 9000 * 4096);
        assert!(after.top_cpu(&after).is_none());
        let reused_only = sample(concat!(
            "process-units\t102.25\t100\t4096\n",
            "process\t9\t60\t300\t0\t100\tnew\n",
            "process-end\tcomplete"
        ));
        assert!(reused_only.top_cpu(&after).is_none());
    }

    #[test]
    fn reports_unavailable_and_rejects_truncated_or_unbounded_values() {
        let mut missing = Decoder::default();
        missing
            .record("process-end", "unavailable".split('\t'))
            .unwrap();
        assert!(matches!(missing.finish().unwrap(), Processes::Unavailable));
        let mut short = Decoder::default();
        short
            .record("process-units", "1.0\t100\t4096".split('\t'))
            .unwrap();
        assert!(short.finish().is_err());
        let mut invalid = Decoder::default();
        invalid
            .record("process-units", "1.0\t100\t4096".split('\t'))
            .unwrap();
        assert!(
            invalid
                .record(
                    "process",
                    "7\t1\t0\t0\t18446744073709551615\tbad RSS".split('\t')
                )
                .is_err()
        );
    }
}
