use super::*;
use std::collections::{BTreeMap, BTreeSet};

const MISSING: &str = "Unavailable";

pub(super) fn build(before: &Snapshot, after: &Snapshot) -> Result<Document> {
    Ok(Document {
        header: before.header()?,
        after: Some(ComparisonHeader {
            header: after.header()?,
            same_endpoint: before.endpoint == after.endpoint,
        }),
        sections: vec![
            load(before, after),
            cpu(&before.cpu, &after.cpu),
            memory(&before.memory, &after.memory),
            pressure(&before.pressure, &after.pressure),
            mounts(&before.mounts, &after.mounts),
            disks(before.block_io.as_ref(), after.block_io.as_ref()),
            network(before.network.as_ref(), after.network.as_ref()),
            processes(&before.processes, &after.processes),
        ],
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
        }
    }

    fn compare(self, before: Option<u64>, after: Option<u64>) -> String {
        self.compare_covered(before, after, true)
    }

    fn compare_covered(self, before: Option<u64>, after: Option<u64>, comparable: bool) -> String {
        let mut reading = sides(
            before.map(|value| self.format(value, false)),
            after.map(|value| self.format(value, false)),
        );
        if comparable && let (Some(before), Some(after)) = (before, after) {
            let sign = if after < before {
                "−"
            } else if after > before {
                "+"
            } else {
                ""
            };
            reading.push_str(&format!(
                " · Change {sign}{}",
                self.format(after.abs_diff(before), true)
            ));
        }
        reading
    }
}

fn sides(before: Option<String>, after: Option<String>) -> String {
    format!(
        "Before {} · After {}",
        before.as_deref().unwrap_or(MISSING),
        after.as_deref().unwrap_or(MISSING)
    )
}

fn float_compare(before: Option<f64>, after: Option<f64>, percent: bool) -> String {
    let suffix = if percent { "%" } else { "" };
    let mut reading = sides(
        before.map(|v| format!("{v:.2}{suffix}")),
        after.map(|v| format!("{v:.2}{suffix}")),
    );
    if let Some(delta) = before
        .zip(after)
        .map(|(before, after)| after - before)
        .filter(|delta| delta.is_finite())
    {
        let suffix = if percent { " pp" } else { "" };
        reading.push_str(&format!(" · Change {delta:+.2}{suffix}"));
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
    Section::new(
        "Load and uptime",
        "",
        rows.map(|(label, reading)| (label.into(), reading)),
    )
}

fn cpu(before: &Cpu, after: &Cpu) -> Section {
    let percent = |core: Option<&Core>| core.and_then(|core| core.percent).map(u64::from);
    Section::new(
        "CPU",
        Unit::Percent.compare(
            before.total_percent.map(u64::from),
            after.total_percent.map(u64::from),
        ),
        pairs(&before.logical_cpus, &after.logical_cpus, |core| core.id).map(|[before, after]| {
            let id = before.or(after).unwrap().id;
            (
                format!("CPU {id}"),
                Unit::Percent.compare(percent(before), percent(after)),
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
    Section::new(
        "Memory",
        format!(
            "Available · {}",
            Unit::Bytes.compare(Some(before.available_bytes), Some(after.available_bytes))
        ),
        rows.map(|(label, before, after)| {
            (label.into(), Unit::Bytes.compare(Some(before), Some(after)))
        }),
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
    let summary = if rows.is_empty() { MISSING } else { "" };
    Section::new("Pressure stalls", summary, rows)
}

fn name_key<'a>(text: &'a str, bytes: &'a Option<String>) -> (bool, &'a str) {
    bytes.as_deref().map_or((false, text), |raw| (true, raw))
}

fn mounts(before: &[Mount], after: &[Mount]) -> Section {
    Section::new(
        "Mounts",
        sides(
            Some(format!("{} mountpoints", before.len())),
            Some(format!("{} mountpoints", after.len())),
        ),
        pairs(before, after, |mount| {
            (
                name_key(&mount.path, &mount.path_bytes_base64),
                mount.filesystem.as_str(),
                mount.device_number.as_deref(),
            )
        })
        .map(|[before, after]| {
            let mount = before.or(after).unwrap();
            let before = before.and_then(|mount| mount.space.as_ref());
            let after = after.and_then(|mount| mount.space.as_ref());
            let free = Unit::Bytes.compare(
                before.map(|space| space.available_bytes),
                after.map(|space| space.available_bytes),
            );
            let total = Unit::Bytes.compare(
                before.map(|space| space.total_bytes),
                after.map(|space| space.total_bytes),
            );
            (
                format!("{} ({})", display(&mount.path), display(&mount.filesystem)),
                format!("Free · {free}\nCapacity · {total}"),
            )
        }),
    )
}

fn disks(before: Option<&Collection<Disk>>, after: Option<&Collection<Disk>>) -> Section {
    let summary = |state: Option<&Collection<Disk>>| {
        state.map(|rows| coverage(rows.devices.len(), "device", "devices", rows.partial))
    };
    Section::new(
        "Disk I/O",
        sides(summary(before), summary(after)),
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
            (
                format!("{} ({})", display(&disk.name), display(&disk.device_number)),
                format!("Read · {read}\nWrite · {write}\nBusy time · {busy}\nIn flight · {queue}"),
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
    Section::new("Network", sides(summary(before), summary(after)), pairs(
        before.into_iter().flat_map(|sample| &sample.interfaces),
        after.into_iter().flat_map(|sample| &sample.interfaces),
        |link| name_key(&link.name, &link.name_bytes_base64),
    ).map(|[before, after]| {
        let link = before.or(after).unwrap();
        let rx = Unit::Throughput.compare(before.and_then(|d| d.receive_bytes_per_second), after.and_then(|d| d.receive_bytes_per_second));
        let tx = Unit::Throughput.compare(before.and_then(|d| d.transmit_bytes_per_second), after.and_then(|d| d.transmit_bytes_per_second));
        let packet_incidents = |link: Option<&Interface>| match link.map(|link| &link.packet_problems) {
            Some(Packets::Counted {receive_errors, receive_drops, transmit_errors, transmit_drops}) =>
                format!("RX {receive_errors} errors / {receive_drops} drops, TX {transmit_errors} errors / {transmit_drops} drops"),
            _ => MISSING.into(),
        };
        let packets = format!("Packet errors and drops per sample · Before {}\nPacket errors and drops per sample · After {}", packet_incidents(before), packet_incidents(after));
        (display(&link.name), format!("RX · {rx}\nTX · {tx}\n{packets}"))
    }))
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
    Section::new(
        "Processes",
        sides(Some(before_status), Some(after_status)),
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
                format!("Processes · {count}\nTotal resident memory · {rss}\nCombined CPU · {cpu}"),
            )
        }),
    )
}

fn process_state(sample: &Processes) -> (String, &[Process], bool) {
    match sample {
        Processes::NotRequested => ("Not collected".into(), &[], false),
        Processes::Unavailable => (MISSING.into(), &[], false),
        Processes::Complete { entries } => (
            coverage(entries.len(), "process", "processes", false),
            entries,
            true,
        ),
        Processes::Partial { entries } => (
            coverage(entries.len(), "process", "processes", true),
            entries,
            false,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_missing_readings_from_zero_and_preserves_large_deltas() {
        assert_eq!(
            Unit::Throughput.compare(Some(0), None),
            "Before 0 B/s · After Unavailable"
        );
        assert_eq!(
            Unit::Bytes.compare(Some(0), Some(2048)),
            "Before 0 B · After 2.0 KiB · Change +2.0 KiB"
        );
        assert_eq!(
            Unit::Count.compare(Some(u64::MAX), Some(0)),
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
        };
        let before = Processes::Complete {
            entries: vec![
                entry("worker", 42, Some(250)),
                entry("worker", 75, Some(750)),
            ],
        };
        let after = Processes::Partial {
            entries: vec![entry("worker", 30, Some(500)), entry("new", 42, None)],
        };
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
}
