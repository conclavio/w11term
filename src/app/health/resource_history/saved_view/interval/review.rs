//! Only structured readings from the selected buckets go into a draft.
//! Host and artifact metadata, timestamps, names and log bodies stay local.
use super::*;
use std::cmp::Reverse;

pub(in super::super) fn review_evidence(
    window: &Window,
    inspection: Inspection,
    stale: bool,
) -> Option<String> {
    let read = |index| {
        let (age, slot) = window.intervals().nth(index)?;
        Some((age, slot?.as_ref()))
    };
    let (age, selected) = read(inspection.selected)?;
    let baseline = match inspection.baseline {
        Some(index) => Some(read(index)?),
        None => None,
    };
    let changes = baseline.is_some() && inspection.changes_only;
    let mut lines = vec![
        "SSH Health interval readings".to_owned(),
        format!(
            "Each reading is an independent peak within a {} s interval. Offsets count back from the last interval.",
            POLL.as_secs()
        ),
    ];
    if stale {
        lines.push("Coverage warning · History was stale or the final sample was missed.".into());
    }
    let offset = |age| match age {
        0 => "Latest interval".to_owned(),
        _ => format!("{age} s before latest"),
    };
    if let Some((age, _)) = baseline {
        lines.push(format!("Before · Pinned baseline · {}", offset(age)));
        lines.push(
            if changes {
                "Changes only"
            } else {
                "All readings"
            }
            .into(),
        );
    }
    let target = if baseline.is_some() {
        "After · Selected"
    } else {
        "Selected"
    };
    lines.push(format!("{target} · {}", offset(age)));
    let start = lines.len();
    let before = baseline.map(|(_, slot)| slot);
    let data = Readings::new([before, Some(selected)], changes);
    let mode = data.mode;
    for (name, pair) in data.totals {
        lines.push(format!("{name} · {}", mode.percent(pair)));
    }
    for (metric, pair) in data.activity {
        lines.push(format!(
            "{} · {}",
            metric.label(),
            mode.activity(metric, pair)
        ));
    }
    for (name, pair) in data.pressure {
        lines.push(format!(
            "Pressure {name} (10 s average) · {}",
            mode.pressure(pair)
        ));
    }
    let kills =
        [before, Some(selected)].map(|slot| slot.and_then(|s| s.oom_increase).map(|v| v.kills));
    if kills.iter().any(Option::is_some) && (!changes || kills[0] != kills[1]) {
        lines.push("Observed OOM kill increases can span a gap in sampling.".into());
        for (side, count) in ["Before", target].into_iter().zip(kills) {
            if let Some(count) = count {
                lines.push(format!("{side} · {count} observed OOM kills"));
            }
        }
    }

    // Match devices by the same identities as the viewer before assigning
    // aliases. A replacement with the same Linux name must stay a separate row.
    let mut cores: Vec<_> = data.cores.iter().collect();
    cores.sort_by_key(|(_, pair)| Reverse(pair.iter().max()));
    if !cores.is_empty() {
        lines.push(format!(
            "Logical CPUs by highest usage · {} of {} shown",
            cores.len().min(8),
            cores.len()
        ));
        for (id, pair) in cores.into_iter().take(8) {
            lines.push(format!("CPU {id} · {}", mode.percent(*pair)));
        }
    }
    let mut devices: Vec<_> = data.devices.iter().collect();
    devices.sort_by_key(|(_, pair)| Reverse(pair.iter().flatten().map(|d| d.busy_percent).max()));
    if !devices.is_empty() {
        lines.push(format!(
            "Disks by highest busy percentage · {} of {} shown",
            devices.len().min(4),
            devices.len()
        ));
        for (i, (_, pair)) in devices.into_iter().take(4).enumerate() {
            lines.push(format!("Disk {} · {}", i + 1, mode.device(*pair)));
        }
    }
    let mut links: Vec<_> = data.links.iter().collect();
    links.sort_by_key(|(_, pair)| Reverse(pair.iter().flatten().map(|(rx, tx)| rx.max(tx)).max()));
    if !links.is_empty() {
        lines.push(format!(
            "Interfaces by highest RX or TX rate · {} of {} shown",
            links.len().min(4),
            links.len()
        ));
        for (i, (_, pair)) in links.into_iter().take(4).enumerate() {
            lines.push(format!("Interface {} · {}", i + 1, mode.link(*pair)));
        }
    }
    if lines.len() == start {
        lines.push("No differences in the readings.".into());
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Window, Inspection) {
        let mut history = History::default();
        let start = Instant::now();
        for (i, cpu) in [(0, 0), (2, 82)] {
            history.advance(start + POLL * i, 120 + u64::from(i) * POLL.as_secs());
            history.add(
                Some(cpu),
                (0..32).map(|id| (id, id as u8)),
                MemoryUsage {
                    ram: Some(70),
                    swap: None,
                },
            );
            let slot = history.current_slot().unwrap();
            slot.last_sampled_at =
                Some(DateTime::parse_from_rfc3339("2026-07-01T00:00:02-07:00").unwrap());
            slot.pressure[0] = Some(125);
            for n in 0..8 {
                slot.network.insert(
                    network::InterfaceId {
                        name: format!("private-net{n}").into_bytes().into(),
                        index: n + 1,
                    },
                    (0, u64::MAX - u64::from(n)),
                );
            }
            slot.block.insert(
                disk::Device {
                    number: (8, 1),
                    sequence: u64::from(i) + 1,
                    name: b"private-disk".to_vec(),
                },
                BlockIoUsage {
                    read_bytes_per_second: 0,
                    write_bytes_per_second: 1,
                    busy_percent: 40,
                    timing: BlockIoTiming::default(),
                },
            );
        }
        (
            history.window(),
            Inspection {
                selected: SLOTS - 1,
                baseline: None,
                changes_only: false,
            },
        )
    }

    #[test]
    fn selection_keeps_peaks_and_gaps_distinct_and_excludes_identity() {
        let (window, mut selection) = sample();
        let text = review_evidence(&window, selection, true).unwrap();
        for expected in [
            "Coverage warning",
            "Total CPU · 82%",
            "Pressure CPU some (10 s average) · 1.25%",
            "8 of 32 shown",
            "CPU 31 · 31%",
            "4 of 8 shown",
            "Disk 1 · 40% busy",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        for excluded in [
            "2026",
            "private",
            "CPU 23 ·",
            "Interface 5 ·",
            "Before · Pinned",
        ] {
            assert!(!text.contains(excluded), "{text}");
        }
        selection.selected -= 1;
        assert!(review_evidence(&window, selection, false).is_none());
        selection.selected = SLOTS - 1;
        selection.baseline = Some(SLOTS - 2);
        assert!(review_evidence(&window, selection, false).is_none());
    }

    #[test]
    fn comparison_uses_ui_deltas_and_never_pairs_replaced_devices() {
        let (window, mut selection) = sample();
        selection.baseline = Some(SLOTS - 3);
        selection.changes_only = true;
        let text = review_evidence(&window, selection, false).unwrap();
        assert!(text.contains("Before 0% · After 82% · Change +82 pp"));
        assert!(text.contains("Before 40% · After Unavailable"));
        assert!(text.contains("Before Unavailable · After 40%"));
        assert!(!text.contains("RAM used") && !text.contains("Interface"));
        selection.baseline = Some(selection.selected);
        assert!(
            review_evidence(&window, selection, false)
                .unwrap()
                .contains("No differences")
        );
    }
}
