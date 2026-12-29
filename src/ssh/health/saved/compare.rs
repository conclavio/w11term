use super::*;
use crate::ssh::health::memory_activity;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

const MISSING: &str = "Unavailable";

#[derive(Default)]
struct Reading {
    text: String,
    changed: bool,
}

impl Reading {
    fn labeled(self, label: &str) -> Self {
        Self {
            text: format!("{label} · {}", self.text),
            changed: self.changed,
        }
    }

    fn entry_presence(mut self, before: bool, after: bool) -> Self {
        if before != after {
            self.changed = true;
            let side = if before { "Before" } else { "After" };
            self.text.push_str(&format!("\nReported only in {side}"));
        }
        self
    }
}

fn joined(readings: impl IntoIterator<Item = Reading>) -> Reading {
    let mut result = Reading::default();
    for reading in readings {
        if !result.text.is_empty() {
            result.text.push('\n');
        }
        result.text.push_str(&reading.text);
        result.changed |= reading.changed;
    }
    result
}

fn section(
    title: &'static str,
    summary: Reading,
    readings: impl IntoIterator<Item = (String, Reading)>,
) -> Section {
    let mut changed_rows = Vec::new();
    let rows = readings
        .into_iter()
        .enumerate()
        .map(|(index, (label, reading))| {
            if reading.changed {
                changed_rows.push(index);
            }
            (label, reading.text)
        })
        .collect();
    Section {
        title,
        summary: summary.text,
        rows,
        changes: Some(Changes {
            summary: summary.changed,
            rows: changed_rows.into(),
        }),
    }
}

pub(super) fn build(before: &Snapshot, after: &Snapshot) -> Result<Document> {
    let mut sections = vec![
        load(before, after),
        cpu(&before.cpu, &after.cpu),
        memory(&before.memory, &after.memory),
        pressure(&before.pressure, &after.pressure),
        mounts(before, after),
        disks(before.block_io.as_ref(), after.block_io.as_ref()),
        network(before.network.as_ref(), after.network.as_ref()),
        processes(&before.processes, &after.processes),
    ];
    sections.extend(compare_process_faults(&before.processes, &after.processes));
    sections.extend(compare_process_storage(&before.processes, &after.processes));
    Ok(Document {
        archive: None,
        header: before.header()?,
        after: Some(ComparisonHeader {
            header: after.header()?,
            same_endpoint: before.endpoint == after.endpoint,
        }),
        sections,
    })
}

#[derive(Copy, Clone)]
enum Unit {
    Count,
    Seconds,
    Bytes,
    Throughput,
    Percent,
    TenthsPercent,
    DiskWait,
    AverageQueue,
    MemoryActivity(memory_activity::Metric),
}

impl Unit {
    fn format(self, value: u64, delta: bool) -> String {
        match self {
            Unit::Count => value.to_string(),
            Unit::Seconds => format!("{value} s"),
            Unit::Bytes => bytes(value),
            Unit::Throughput => format!("{}/s", bytes(value)),
            Unit::Percent => format!("{value}{}", if delta { " pp" } else { "%" }),
            Unit::TenthsPercent => format!(
                "{}.{}{}",
                value / 10,
                value % 10,
                if delta { " pp" } else { "%" }
            ),
            Unit::DiskWait => BlockIoTiming::format_wait(value),
            Unit::AverageQueue => BlockIoTiming::format_queue(value),
            Unit::MemoryActivity(metric) => metric.format(value),
        }
    }

    fn compare(self, before: Option<u64>, after: Option<u64>) -> Reading {
        self.compare_covered(before, after, true)
    }

    fn compare_covered(self, before: Option<u64>, after: Option<u64>, comparable: bool) -> Reading {
        let mut reading = sides(before, after, |value| self.format(value, false));
        if comparable && let (Some(before), Some(after)) = (before, after) {
            let delta = crate::diagnostic_text::signed_delta(before, after, |value| {
                self.format(value, true)
            });
            reading.text.push_str(&format!(" · Change {delta}"));
        }
        reading
    }
}

fn sides<T: PartialEq>(
    before: Option<T>,
    after: Option<T>,
    format: impl Fn(T) -> String,
) -> Reading {
    let changed = before != after;
    let formatted = |value: Option<T>| value.map_or_else(|| MISSING.into(), &format);
    Reading {
        text: format!("Before {} · After {}", formatted(before), formatted(after)),
        changed,
    }
}

fn float_compare(before: Option<f64>, after: Option<f64>, percent: bool) -> Reading {
    let suffix = if percent { "%" } else { "" };
    let mut reading = sides(before, after, |value| format!("{value:.2}{suffix}"));
    if let Some(delta) = before
        .zip(after)
        .map(|(before, after)| after - before)
        .filter(|delta| delta.is_finite())
    {
        let suffix = if percent { " pp" } else { "" };
        reading
            .text
            .push_str(&format!(" · Change {delta:+.2}{suffix}"));
    }
    reading
}

fn pairs<'a, T: 'a, K: Ord>(
    before: impl IntoIterator<Item = &'a T>,
    after: impl IntoIterator<Item = &'a T>,
    key: impl Fn(&'a T) -> K,
) -> impl Iterator<Item = [Option<&'a T>; 2]> {
    let mut paired = BTreeMap::<K, [Option<&'a T>; 2]>::new();
    for row in before {
        paired.entry(key(row)).or_default()[0] = Some(row);
    }
    for row in after {
        paired.entry(key(row)).or_default()[1] = Some(row);
    }
    paired.into_values()
}

fn load(before: &Snapshot, after: &Snapshot) -> Section {
    let rows = [
        (
            "Uptime",
            Unit::Seconds.compare(Some(before.uptime_seconds), Some(after.uptime_seconds)),
        ),
        (
            "1-minute load",
            float_compare(
                Some(before.load_average.one_minute),
                Some(after.load_average.one_minute),
                false,
            ),
        ),
        (
            "5-minute load",
            float_compare(
                Some(before.load_average.five_minutes),
                Some(after.load_average.five_minutes),
                false,
            ),
        ),
        (
            "15-minute load",
            float_compare(
                Some(before.load_average.fifteen_minutes),
                Some(after.load_average.fifteen_minutes),
                false,
            ),
        ),
    ];
    section(
        "Load and uptime",
        Reading::default(),
        rows.map(|(label, reading)| (label.into(), reading)),
    )
}

fn cpu(before: &Cpu, after: &Cpu) -> Section {
    let percent = |core: Option<&Core>| core.and_then(|core| core.percent).map(u64::from);
    section(
        "CPU",
        Unit::Percent.compare(
            before.total_percent.map(u64::from),
            after.total_percent.map(u64::from),
        ),
        pairs(&before.logical_cpus, &after.logical_cpus, |core| core.id).map(|[before, after]| {
            let id = before.or(after).unwrap().id;
            (
                format!("CPU {id}"),
                Unit::Percent
                    .compare(percent(before), percent(after))
                    .entry_presence(before.is_some(), after.is_some()),
            )
        }),
    )
}

fn memory(before: &Memory, after: &Memory) -> Section {
    let rows = [
        ("Total memory", before.total_bytes, after.total_bytes),
        ("Used memory", before.used_bytes, after.used_bytes),
        ("Free memory", before.free_bytes, after.free_bytes),
        (
            "Cache and reclaimable memory",
            before.cache_bytes,
            after.cache_bytes,
        ),
        ("Buffers", before.buffers_bytes, after.buffers_bytes),
        (
            "In use excluding cache and buffers",
            before.in_use_excluding_cache_bytes,
            after.in_use_excluding_cache_bytes,
        ),
        (
            "Swap total",
            before.swap_total_bytes,
            after.swap_total_bytes,
        ),
        ("Swap free", before.swap_free_bytes, after.swap_free_bytes),
    ];
    section(
        "Memory",
        Unit::Bytes
            .compare(Some(before.available_bytes), Some(after.available_bytes))
            .labeled("Available"),
        rows.into_iter()
            .map(|(label, before, after)| {
                (label.into(), Unit::Bytes.compare(Some(before), Some(after)))
            })
            .chain(
                memory_activity::Metric::ALL
                    .into_iter()
                    .filter_map(|metric| {
                        let readings = [before, after].map(|sample| sample.activity.get(metric));
                        let [old, new] = readings;
                        readings.iter().any(Option::is_some).then(|| {
                            (
                                metric.label().into(),
                                Unit::MemoryActivity(metric).compare(old, new),
                            )
                        })
                    }),
            ),
    )
}

fn pressure(before: &Pressure, after: &Pressure) -> Section {
    let rows = [
        ("CPU some", before.cpu_some_percent, after.cpu_some_percent),
        (
            "Memory some",
            before.memory_some_percent,
            after.memory_some_percent,
        ),
        (
            "Memory full",
            before.memory_full_percent,
            after.memory_full_percent,
        ),
        ("I/O some", before.io_some_percent, after.io_some_percent),
        ("I/O full", before.io_full_percent, after.io_full_percent),
    ];
    let windows: BTreeSet<_> = before
        .windows_seconds
        .into_iter()
        .chain(after.windows_seconds)
        .collect();
    let value = |pressure: &Pressure, reading: Option<[f64; 3]>, window| {
        pressure
            .windows_seconds
            .iter()
            .position(|&duration| duration == window)
            .and_then(|index| reading.map(|values| values[index]))
    };
    let rows: Vec<_> = rows
        .into_iter()
        .flat_map(|(label, old, new)| {
            windows.iter().filter_map(move |&window| {
                let old = value(before, old, window);
                let new = value(after, new, window);
                (old.is_some() || new.is_some()).then(|| {
                    (
                        format!("{label} · {window} s"),
                        float_compare(old, new, true),
                    )
                })
            })
        })
        .collect();
    let summary = Reading {
        text: if rows.is_empty() {
            MISSING.into()
        } else {
            String::new()
        },
        changed: false,
    };
    section("Pressure stalls", summary, rows)
}

fn name_key<'a>(text: &'a str, bytes: &'a Option<String>) -> (bool, &'a str) {
    bytes.as_deref().map_or((false, text), |raw| (true, raw))
}

fn mounts(before_sample: &Snapshot, after_sample: &Snapshot) -> Section {
    let samples = [before_sample, after_sample];
    let mount_warnings = samples.map(|sample| filesystem_warning(sample.mount_coverage));
    let capacity_warnings = samples.map(|sample| filesystem_warning(sample.capacity_coverage));
    let mut summary = sides(
        Some(before_sample.mount_summary()),
        Some(after_sample.mount_summary()),
        |text| text,
    );
    summary.changed = mount_warnings[0] != mount_warnings[1]
        || capacity_warnings[0] != capacity_warnings[1]
        || (mount_warnings == [None, None]
            && before_sample.mounts.len() != after_sample.mounts.len());
    section(
        "Mounts",
        summary,
        pairs(&before_sample.mounts, &after_sample.mounts, |mount| {
            (
                name_key(&mount.path, &mount.path_bytes_base64),
                mount.filesystem.as_str(),
                mount.device_number.as_deref(),
            )
        })
        .map(|[before, after]| {
            let mount = before.or(after).unwrap();
            let [old, new] =
                [before, after].map(|mount| mount.and_then(|mount| mount.space.as_ref()));
            let free = Unit::Bytes.compare(
                old.map(|space| space.available_bytes),
                new.map(|space| space.available_bytes),
            );
            let total = Unit::Bytes.compare(
                old.map(|space| space.total_bytes),
                new.map(|space| space.total_bytes),
            );
            let mut reading = joined([free.labeled("Free"), total.labeled("Capacity")]);
            let [old_counts, new_counts] =
                [before, after].map(|mount| mount.and_then(|m| m.inodes));
            if old_counts.is_some() || new_counts.is_some() {
                let counts = joined([
                    Unit::Count
                        .compare(old_counts.map(|n| n.free), new_counts.map(|n| n.free))
                        .labeled("Free inodes"),
                    Unit::Count
                        .compare(old_counts.map(|n| n.total), new_counts.map(|n| n.total))
                        .labeled("Total inodes"),
                ]);
                // An older snapshot lacking the optional counters is not evidence of a change.
                reading.changed |= old_counts.is_some() && new_counts.is_some() && counts.changed;
                reading.text.push('\n');
                reading.text.push_str(&counts.text);
            }
            if (old.is_none() && capacity_warnings[0].is_some())
                || (new.is_none() && capacity_warnings[1].is_some())
            {
                reading.changed = false;
            }
            if before.is_none() && mount_warnings[0].is_some() {
                reading.changed = false;
                reading
                    .text
                    .push_str("\nNot observed in Before (mount scan incomplete)");
            } else if after.is_none() && mount_warnings[1].is_some() {
                reading.changed = false;
                reading
                    .text
                    .push_str("\nNot observed in After (mount scan incomplete)");
            } else {
                reading = reading.entry_presence(before.is_some(), after.is_some());
            }
            (
                format!("{} ({})", display(&mount.path), display(&mount.filesystem)),
                reading,
            )
        }),
    )
}

fn disks(before: Option<&Collection<Disk>>, after: Option<&Collection<Disk>>) -> Section {
    let summary = |state: Option<&Collection<Disk>>| {
        state.map(|rows| coverage(rows.devices.len(), "device", "devices", rows.partial))
    };
    section(
        "Disk I/O",
        sides(summary(before), summary(after), |text| text),
        pairs(
            before.into_iter().flat_map(|sample| &sample.devices),
            after.into_iter().flat_map(|sample| &sample.devices),
            |disk| {
                (
                    disk.device_number.as_str(),
                    name_key(&disk.name, &disk.name_bytes_base64),
                )
            },
        )
        .map(|[before, after]| {
            let disk = before.or(after).unwrap();
            let [old, new] =
                [before, after].map(|disk| disk.and_then(|disk| disk.interval.as_ref()));
            let read = Unit::Throughput.compare(
                old.map(|d| d.read_bytes_per_second),
                new.map(|d| d.read_bytes_per_second),
            );
            let write = Unit::Throughput.compare(
                old.map(|d| d.write_bytes_per_second),
                new.map(|d| d.write_bytes_per_second),
            );
            let busy = Unit::Percent.compare(
                old.map(|d| u64::from(d.busy_percent)),
                new.map(|d| u64::from(d.busy_percent)),
            );
            let queue = Unit::Count.compare(
                before.map(|d| u64::from(d.in_flight)),
                after.map(|d| u64::from(d.in_flight)),
            );
            let [old_timing, new_timing] = [old, new].map(|d| d.and_then(|d| d.timing));
            let old_timing = old_timing.unwrap_or_default();
            let new_timing = new_timing.unwrap_or_default();
            let timing = [
                (
                    "Read wait",
                    Unit::DiskWait,
                    old_timing.read_wait_micros,
                    new_timing.read_wait_micros,
                ),
                (
                    "Write wait",
                    Unit::DiskWait,
                    old_timing.write_wait_micros,
                    new_timing.write_wait_micros,
                ),
                (
                    "Avg queue",
                    Unit::AverageQueue,
                    old_timing.average_queue_thousandths,
                    new_timing.average_queue_thousandths,
                ),
            ]
            .into_iter()
            .filter(|(_, _, before, after)| before.is_some() || after.is_some())
            .map(|(label, unit, before, after)| unit.compare(before, after).labeled(label));
            (
                format!("{} ({})", display(&disk.name), display(&disk.device_number)),
                joined(
                    [
                        read.labeled("Read"),
                        write.labeled("Write"),
                        busy.labeled("Busy time"),
                        queue.labeled("In flight"),
                    ]
                    .into_iter()
                    .chain(timing),
                )
                .entry_presence(before.is_some(), after.is_some()),
            )
        }),
    )
}

fn network(before: Option<&Network>, after: Option<&Network>) -> Section {
    let summary = |state: Option<&Network>| {
        state.map(|rows| {
            coverage(
                rows.interfaces.len(),
                "interface",
                "interfaces",
                rows.partial,
            )
        })
    };
    section(
        "Network",
        sides(summary(before), summary(after), |text| text),
        pairs(
            before.into_iter().flat_map(|sample| &sample.interfaces),
            after.into_iter().flat_map(|sample| &sample.interfaces),
            |link| name_key(&link.name, &link.name_bytes_base64),
        )
        .map(|[before, after]| {
            let link = before.or(after).unwrap();
            let rx = Unit::Throughput.compare(
                before.and_then(|d| d.receive_bytes_per_second),
                after.and_then(|d| d.receive_bytes_per_second),
            );
            let tx = Unit::Throughput.compare(
                before.and_then(|d| d.transmit_bytes_per_second),
                after.and_then(|d| d.transmit_bytes_per_second),
            );
            let packets = sides(
                before.map(|link| &link.packet_problems),
                after.map(|link| &link.packet_problems),
                packet_incidents,
            );
            let reading = joined([
                rx.labeled("RX"),
                tx.labeled("TX"),
                packets.labeled("Packet errors and drops per sample"),
            ]);
            (
                display(&link.name),
                reading.entry_presence(before.is_some(), after.is_some()),
            )
        }),
    )
}

fn packet_incidents(packets: &Packets) -> String {
    match packets {
        Packets::Counted {
            receive_errors,
            receive_drops,
            transmit_errors,
            transmit_drops,
        } => format!(
            "RX {receive_errors} errors / {receive_drops} drops, TX {transmit_errors} errors / {transmit_drops} drops"
        ),
        Packets::Measuring => "Measuring".into(),
        Packets::Unavailable => MISSING.into(),
    }
}

struct ProcessGroup {
    count: u64,
    resident: Option<u64>,
    cpu: Option<u64>,
}

fn processes(before: &Processes, after: &Processes) -> Section {
    let (before_status, before_entries, before_complete) = process_state(before);
    let (after_status, after_entries, after_complete) = process_state(after);
    let compare = before_complete && after_complete;
    let mut grouped = BTreeMap::<&str, [Option<ProcessGroup>; 2]>::new();
    for (side, entries) in [before_entries, after_entries].into_iter().enumerate() {
        for process in entries {
            let group =
                grouped.entry(&process.name).or_default()[side].get_or_insert(ProcessGroup {
                    count: 0,
                    resident: Some(0),
                    cpu: Some(0),
                });
            group.count += 1;
            group.resident = group
                .resident
                .and_then(|reading| reading.checked_add(process.resident_bytes));
            group.cpu = group
                .cpu
                .and_then(|reading| reading.checked_add(process.cpu_tenths_percent?));
        }
    }
    section(
        "Processes",
        sides(Some(before_status), Some(after_status), |text| text),
        grouped.into_iter().map(|(name, [before, after])| {
            let [before, after] = [before.as_ref(), after.as_ref()];
            let count = Unit::Count.compare_covered(
                before.map(|d| d.count),
                after.map(|d| d.count),
                compare,
            );
            let rss = Unit::Bytes.compare_covered(
                before.and_then(|d| d.resident),
                after.and_then(|d| d.resident),
                compare,
            );
            let cpu = Unit::TenthsPercent.compare_covered(
                before.and_then(|d| d.cpu),
                after.and_then(|d| d.cpu),
                compare,
            );
            (
                display(name),
                joined([
                    count.labeled("Processes"),
                    rss.labeled("Total resident memory"),
                    cpu.labeled("Combined CPU"),
                ])
                .entry_presence(before.is_some(), after.is_some()),
            )
        }),
    )
}

fn process_state(sample: &Processes) -> (String, &[Process], bool) {
    match sample {
        Processes::NotRequested => ("Not collected".into(), &[], false),
        Processes::Unavailable => (MISSING.into(), &[], false),
        Processes::Complete(sample) => (
            coverage(sample.entries.len(), "process", "processes", false),
            &sample.entries,
            true,
        ),
        Processes::Partial(sample) => (
            coverage(sample.entries.len(), "process", "processes", true),
            &sample.entries,
            false,
        ),
    }
}

fn compare_process_faults(before: &Processes, after: &Processes) -> Option<Section> {
    use process_faults::Group;
    let inputs = [before, after];
    let samples = inputs.map(Processes::sample);
    let mut groups = BTreeMap::<&str, [Group; 2]>::new();
    let mut measured = [0; 2];
    for (side, sample) in samples.into_iter().enumerate() {
        if let Some((rows, _)) = sample {
            for process in &rows.entries {
                groups.entry(&process.name).or_default()[side].add(process);
                measured[side] += usize::from(process.major_millifaults_per_second.is_some());
            }
        }
    }
    if measured == [0; 2] {
        return None;
    }
    let complete = samples.map(|sample| {
        sample.is_some_and(|(rows, partial)| process_faults::scan_complete(rows, partial))
    });
    let [before_status, after_status] = [0, 1].map(|side| {
        samples[side].map_or_else(
            || process_state(inputs[side]).0,
            |(rows, partial)| process_faults::coverage(rows, partial, measured[side]),
        )
    });
    let mut rows: Vec<_> = groups
        .into_iter()
        .filter_map(|(name, groups)| {
            if !groups.iter().any(Group::has_rates) {
                return None;
            }
            let counts = groups.each_ref().map(Group::counts);
            let [before, after] = std::array::from_fn(|side| groups[side].evidence(complete[side]));
            let metric = memory_activity::Metric::MajorFaults;
            let exact = before
                .zip(after)
                .filter(|(before, after)| !before.lower_bound && !after.lower_bound);
            let rate = if let Some((before, after)) = exact {
                Unit::MemoryActivity(metric).compare(Some(before.value), Some(after.value))
            } else {
                sides(before, after, |reading| {
                    let formatted = metric.format(reading.value);
                    if reading.lower_bound {
                        format!("At least {formatted}")
                    } else {
                        formatted
                    }
                })
            };
            let peak = before
                .into_iter()
                .chain(after)
                .map(|reading| reading.value)
                .max();
            let coverage = sides(counts[0], counts[1], |(n, total)| {
                format!("{n} of {total} measured")
            });
            let reading = joined([
                coverage.labeled("Coverage"),
                rate.labeled("Major page faults"),
            ])
            .entry_presence(counts[0].is_some(), counts[1].is_some());
            Some((name, peak, reading))
        })
        .collect();
    rows.sort_unstable_by_key(|(name, peak, _)| (Reverse(*peak), *name));
    Some(section(
        process_faults::TITLE,
        sides(Some(before_status), Some(after_status), |text| text),
        rows.into_iter()
            .map(|(name, _, reading)| (display(name), reading)),
    ))
}

fn compare_process_storage(before: &Processes, after: &Processes) -> Option<Section> {
    use StorageDirection::{Read, Write};
    use process_storage::Group;

    let before = process_storage::sample(before);
    let after = process_storage::sample(after);
    before.or(after)?;
    let complete = [before, after].into_iter().all(|sample| {
        sample.is_some_and(|(_, data, partial)| process_storage::scan_complete(data, partial))
    });
    let status = |sample: Option<(&ProcessRows, &ProcessStorage, bool)>| {
        sample.map_or_else(
            || "Not collected".into(),
            |(rows, data, partial)| process_storage::coverage(rows, data, partial),
        )
    };
    let mut groups = BTreeMap::<&str, [Group; 2]>::new();
    for (side, sample) in [before, after].into_iter().enumerate() {
        if let Some((rows, _, _)) = sample {
            for process in &rows.entries {
                groups.entry(&process.name).or_default()[side].add(process);
            }
        }
    }
    let mut measured: Vec<_> = groups
        .into_iter()
        .filter(|(_, pair)| pair.iter().any(Group::has_rates))
        .collect();
    let activity = |pair: &[Group; 2]| pair.iter().map(Group::activity).max().unwrap_or_default();
    measured.sort_unstable_by(|(left_name, left), (right_name, right)| {
        activity(right)
            .cmp(&activity(left))
            .then_with(|| left_name.cmp(right_name))
    });
    Some(section(
        process_storage::TITLE,
        sides(Some(status(before)), Some(status(after)), |text| text),
        measured.into_iter().map(|(name, [before, after])| {
            let comparable = complete && before.fully_measured() && after.fully_measured();
            (
                display(name),
                joined([
                    sides(before.counts(), after.counts(), |(n, total)| {
                        format!("{n} of {total} measured")
                    })
                    .labeled("Coverage"),
                    Unit::Throughput
                        .compare_covered(before.rate(Read), after.rate(Read), comparable)
                        .labeled("Measured reads"),
                    Unit::Throughput
                        .compare_covered(before.rate(Write), after.rate(Write), comparable)
                        .labeled("Measured writes"),
                ]),
            )
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_missing_readings_from_zero_and_preserves_large_deltas() {
        assert_eq!(
            Unit::Throughput.compare(Some(0), None).text,
            "Before 0 B/s · After Unavailable"
        );
        assert_eq!(
            Unit::Bytes.compare(Some(0), Some(2048)).text,
            "Before 0 B · After 2.0 KiB · Change +2.0 KiB"
        );
        assert_eq!(
            Unit::Count.compare(Some(u64::MAX), Some(0)).text,
            format!("Before {} · After 0 · Change −{}", u64::MAX, u64::MAX)
        );
    }

    #[test]
    fn keeps_processes_grouped_by_name_and_omits_deltas_for_partial_coverage() {
        let entry = |name: &str, pid, cpu| Process {
            pid,
            name: name.into(),
            resident_bytes: 2048,
            cpu_tenths_percent: cpu,
            major_millifaults_per_second: None,
            storage_io: None,
        };
        let before = Processes::Complete(ProcessRows {
            entries: vec![
                entry("worker", 42, Some(250)),
                entry("worker", 75, Some(750)),
            ],
            baseline_partial: None,
            storage_io: None,
        });
        let after = Processes::Partial(ProcessRows {
            entries: vec![entry("worker", 30, Some(500)), entry("new", 42, None)],
            baseline_partial: None,
            storage_io: None,
        });
        let result = processes(&before, &after);
        let worker = result
            .rows
            .iter()
            .find(|(name, _)| name == "worker")
            .unwrap();
        assert!(
            worker
                .1
                .contains("Combined CPU · Before 100.0% · After 50.0%")
        );
        assert!(!worker.1.contains("Change"));
        let new = &result.rows[0].1;
        assert!(new.contains("Processes · Before Unavailable · After 1"));
    }

    #[test]
    fn keeps_availability_and_coverage_changes_and_omits_equal_measurements() {
        let before = Cpu {
            total_percent: Some(0),
            logical_cpus: vec![
                Core {
                    id: 0,
                    percent: Some(0),
                },
                Core {
                    id: 1,
                    percent: Some(0),
                },
                Core {
                    id: 2,
                    percent: None,
                },
            ],
        };
        let after = Cpu {
            total_percent: None,
            logical_cpus: vec![
                Core {
                    id: 0,
                    percent: Some(0),
                },
                Core {
                    id: 1,
                    percent: None,
                },
            ],
        };
        let section = cpu(&before, &after);
        let changes = section.changes.as_ref().unwrap();
        assert!(changes.summary);
        assert_eq!(&*changes.rows, [1, 2]);
        assert!(section.rows[2].1.contains("Reported only in Before"));
        assert!(!cpu(&before, &before).changes.unwrap().any());

        let coverage = disks(
            None,
            Some(&Collection {
                partial: true,
                devices: vec![],
            }),
        );
        let changes = coverage.changes.unwrap();
        assert!(changes.any());
        assert!(changes.rows.is_empty());

        let empty = || ProcessRows {
            entries: vec![],
            baseline_partial: None,
            storage_io: None,
        };
        let before = Processes::Complete(empty());
        let after = Processes::Partial(empty());
        assert!(processes(&before, &after).changes.unwrap().summary);
    }

    #[test]
    fn compares_process_storage_by_name_and_requires_full_group_coverage_for_deltas() {
        let entry = |pid, name: &str, storage_io| Process {
            pid,
            name: name.into(),
            resident_bytes: 0,
            cpu_tenths_percent: None,
            major_millifaults_per_second: None,
            storage_io,
        };
        let rate = |read, write| {
            Some(ProcessStorageRates {
                read_bytes_per_second: read,
                write_bytes_per_second: write,
            })
        };
        let report = |entries, baseline_partial| {
            Processes::Complete(ProcessRows {
                entries,
                baseline_partial: None,
                storage_io: Some(ProcessStorage {
                    readable_processes: 4,
                    interval_seconds: Some(5.0),
                    baseline_partial: Some(baseline_partial),
                }),
            })
        };
        let before = report(
            vec![
                entry(2, "writer", rate(0, 1024)),
                entry(3, "writer", rate(0, 1024)),
                entry(4, "reader", rate(1024, 0)),
                entry(5, "idle", rate(0, 0)),
            ],
            false,
        );
        let after = |partial| {
            report(
                vec![
                    entry(14, "writer", rate(0, 4096)),
                    entry(15, "reader", rate(512, 0)),
                    entry(16, "reader", None),
                    entry(17, "idle", rate(0, 0)),
                ],
                partial,
            )
        };
        let comparison = compare_process_storage(&before, &after(false)).unwrap();
        assert_eq!(comparison.rows[0].0, "writer");
        assert!(
            comparison.rows[0]
                .1
                .contains("Before 2.0 KiB/s · After 4.0 KiB/s · Change +2.0 KiB/s")
        );
        assert!(
            comparison.rows[1]
                .1
                .contains("Before 1 of 1 measured · After 1 of 2 measured")
        );
        assert!(
            comparison.rows[1]
                .1
                .contains("Before 1.0 KiB/s · After 512 B/s")
        );
        assert!(!comparison.rows[1].1.contains("Change"));
        assert_eq!(&*comparison.changes.unwrap().rows, [0, 1]);

        let partial = compare_process_storage(&before, &after(true)).unwrap();
        assert!(partial.summary.contains("Partial baseline"));
        assert!(!partial.rows[0].1.contains("Change"));
        let legacy = compare_process_storage(&Processes::NotRequested, &after(false)).unwrap();
        assert!(legacy.summary.starts_with("Before Not collected"));
        assert!(
            legacy.rows[0]
                .1
                .contains("Before Unavailable · After 4.0 KiB/s")
        );
        assert!(
            compare_process_storage(&Processes::NotRequested, &Processes::Unavailable).is_none()
        );
    }
}
