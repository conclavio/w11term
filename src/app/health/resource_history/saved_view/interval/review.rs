//! Only structured readings from the selected buckets go into a draft.
//! Host and artifact metadata, timestamps, names and log bodies stay local.
use super::*;
use std::cmp::Reverse;

pub(in super::super) fn review_evidence(
    window: &Window,
    inspection: Inspection,
    stale: bool,
    charted: Charted<'_>,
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
    ranked(
        &mut lines,
        "Logical CPUs by highest usage",
        &data.cores,
        charted.core.as_ref(),
        8,
        |pair| pair.iter().copied().max(),
        |_, id, pair| format!("CPU {id} · {}", mode.percent(*pair)),
    );
    ranked(
        &mut lines,
        "Disks by highest busy percentage",
        &data.devices,
        charted.disk,
        4,
        |pair| pair.iter().flatten().map(|d| d.busy_percent).max(),
        |alias, _, pair| format!("Disk {alias} · {}", mode.device(*pair)),
    );
    ranked(
        &mut lines,
        "Interfaces by highest RX or TX rate",
        &data.links,
        charted.link,
        4,
        |pair| pair.iter().flatten().map(|&(rx, tx)| rx.max(tx)).max(),
        |alias, _, pair| format!("Interface {alias} · {}", mode.link(*pair)),
    );
    if lines.len() == start {
        lines.push("No differences in the readings.".into());
    }
    Some(lines.join("\n"))
}

// Rank only rows retained by the viewer. Reserve the last place for the
// charted source if it would have been cut, without exposing the source name.
fn ranked<K: Eq, T, Score: Ord>(
    lines: &mut Vec<String>,
    title: &str,
    readings: &[(K, T)],
    charted: Option<&K>,
    limit: usize,
    score: impl Fn(&T) -> Score,
    format_row: impl Fn(usize, &K, &T) -> String,
) {
    let count = readings.len();
    let shown = count.min(limit);
    if shown == 0 {
        return;
    }
    let mut rows: Vec<_> = readings.iter().collect();
    rows.sort_by_key(|(_, pair)| Reverse(score(pair)));
    if let Some(id) = charted
        && let Some(index) = rows.iter().position(|(key, _)| key == id)
        && index >= shown
    {
        rows.swap(index, shown - 1);
    }
    lines.push(format!("{title} · {shown} of {count} shown"));
    for (i, (key, pair)) in rows.into_iter().take(shown).enumerate() {
        let mut line = format_row(i + 1, key, pair);
        if Some(key) == charted {
            line.push_str(" · On chart");
        }
        lines.push(line);
    }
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
        let text = review_evidence(&window, selection, true, Charted::default()).unwrap();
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
        assert!(review_evidence(&window, selection, false, Charted::default()).is_none());
        selection.selected = SLOTS - 1;
        selection.baseline = Some(SLOTS - 2);
        assert!(review_evidence(&window, selection, false, Charted::default()).is_none());
    }

    #[test]
    fn charted_sources_keep_one_place_within_each_limit_without_disclosing_device_names() {
        let mut history = History::default();
        history.advance(Instant::now(), 100);
        history.add(
            Some(25),
            (0..12).map(|id| (id, id as u8)),
            MemoryUsage::default(),
        );
        let slot = history.current_slot().unwrap();
        let link = |index| network::InterfaceId {
            name: (&b"private0"[..]).into(),
            index,
        };
        let disk = |sequence| disk::Device {
            name: b"private-disk".to_vec(),
            number: (8, 0),
            sequence,
        };
        for n in 1..=6 {
            slot.network.insert(link(n), (u64::from(n), 0));
            slot.block.insert(
                disk(u64::from(n)),
                BlockIoUsage {
                    busy_percent: n as u8,
                    read_bytes_per_second: 0,
                    write_bytes_per_second: 0,
                    timing: BlockIoTiming::default(),
                },
            );
        }
        let selection = Inspection {
            selected: SLOTS - 1,
            baseline: None,
            changes_only: false,
        };
        let focus = Charted {
            core: Some(0),
            link: Some(&link(2)),
            disk: Some(&disk(1)),
        };
        let text = review_evidence(&history.window(), selection, false, focus).unwrap();
        for expected in [
            "CPU 11 · 11%",
            "CPU 0 · 0% · On chart",
            "8 of 12 shown",
            "Disk 4 · 1% busy",
            "Interface 4 · RX 2 B/s",
            "Disk 1 · 6% busy",
            "Interface 1 · RX 6 B/s",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        assert_eq!(text.matches(" · On chart").count(), 3);
        assert_eq!(text.matches("4 of 6 shown").count(), 2);
        for hidden in ["CPU 4 ·", "private", "Disk 5 ·", "Interface 5 ·"] {
            assert!(!text.contains(hidden), "{text}");
        }
    }

    #[test]
    fn chart_focus_never_bypasses_the_filter_or_follows_a_reused_name() {
        let (window, mut selection) = sample();
        selection.baseline = Some(SLOTS - 3);
        selection.changes_only = true;
        let latest = window.measured.last().unwrap();
        let focus = Charted {
            core: Some(31),
            link: latest.network.keys().next(),
            disk: latest.block.keys().next(),
        };
        let text = review_evidence(&window, selection, false, focus).unwrap();
        let marked: Vec<_> = text
            .lines()
            .filter(|line| line.ends_with(" · On chart"))
            .collect();
        assert_eq!(marked.len(), 1, "{text}");
        assert!(
            marked[0].contains("Before Unavailable · After 40%"),
            "{text}"
        );
        assert!(!text.contains("CPU 31 ·") && !text.contains("Interface"));
    }

    #[test]
    fn comparison_uses_ui_deltas_and_never_pairs_replaced_devices() {
        let (window, mut selection) = sample();
        selection.baseline = Some(SLOTS - 3);
        selection.changes_only = true;
        let text = review_evidence(&window, selection, false, Charted::default()).unwrap();
        assert!(text.contains("Before 0% · After 82% · Change +82 pp"));
        assert!(text.contains("Before 40% · After Unavailable"));
        assert!(text.contains("Before Unavailable · After 40%"));
        assert!(!text.contains("RAM used") && !text.contains("Interface"));
        selection.baseline = Some(selection.selected);
        assert!(
            review_evidence(&window, selection, false, Charted::default())
                .unwrap()
                .contains("No differences")
        );
    }
}
