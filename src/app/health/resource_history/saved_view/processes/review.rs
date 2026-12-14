use super::*;

// Assign aliases in capture order across the frozen window, even when a
// later follow-up changes the markers or the changes-only filter.
#[derive(Default)]
pub(super) struct Aliases(BTreeMap<(u32, u64), usize>);

impl Aliases {
    pub(super) fn new(window: &Window) -> Self {
        let mut ids = BTreeMap::new();
        for slot in &*window.measured {
            for sample in [&slot.processes.cpu, &slot.processes.memory]
                .into_iter()
                .flatten()
            {
                for row in &*sample.rows {
                    let next = ids.len() + 1;
                    ids.entry((row.pid, row.started)).or_insert(next);
                }
            }
        }
        Self(ids)
    }

    pub(super) fn id(&self, pid: u32, started: u64) -> String {
        format!("P{}", self.0[&(pid, started)])
    }

    pub(super) fn resolve(&self, number: usize) -> Option<(u32, u64)> {
        self.0
            .iter()
            .find_map(|(&identity, &id)| (id == number).then_some(identity))
    }

    pub(super) fn local(&self, pid: u32, started: u64, label: &str) -> String {
        if self.0.is_empty() {
            label.to_owned()
        } else {
            format!("{} · {label}", self.id(pid, started))
        }
    }
}

pub(in super::super) fn available(loaded: &Loaded, inspection: Inspection) -> bool {
    if loaded.source.kind() != SourceKind::Recent {
        return false;
    }
    let peaks = endpoints(&loaded.doc.window, inspection);
    peaks[1].is_some()
        && peaks
            .into_iter()
            .flatten()
            .any(|p| p.cpu.is_some() || p.memory.is_some())
}

pub(in super::super) fn review_option(
    loaded: &Loaded,
    review: IntervalReview,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    if !available(loaded, review.inspection) {
        return View::empty();
    }
    let visit = visit.clone();
    let label = "Include process rankings in analysis";
    CheckBox::new()
        .automation_name(label)
        .is_checked(review.processes)
        .on_is_checked_changed(ctx.callback(move |enabled| {
            Message::Health(Action::SavedHistoryProcessReview(visit.clone(), review, enabled))
        }))
        .content(TextBlock::new().text(label).tooltip_with(title_tools::below(
            "Include CPU and RSS at the selected and pinned peaks. P1, P2 and similar labels replace names and PIDs. Find them in Processes at interval peaks."
        )))
}

pub(in super::super) fn append_review(text: &mut String, window: &Window, inspection: Inspection) {
    let peaks = endpoints(window, inspection);
    let aliases = Aliases::new(window);
    let mut lines = vec![
        "Process rankings at host peaks · Selected and pinned intervals only".to_owned(),
        "P labels identify processes within this history. CPU and RAM peaks can occur at different times. 100% CPU means one logical CPU. RSS can include shared pages.".into(),
        "Each sample lists at most ten processes. Not listed means absent from the ranking. No sample means unavailable. Neither implies zero usage or exit.".into(),
    ];
    for (cpu, label) in [(true, "CPU"), (false, "RAM (RSS)")] {
        let pair = samples(peaks, cpu);
        lines.push(label.into());
        let coverage = |side: &str, sample: Option<&Ranking>| match sample {
            Some(sample) => format!(
                "{side} · Host peak {}%{}",
                sample.percent,
                if sample.partial {
                    " · Partial sample"
                } else {
                    ""
                }
            ),
            None => format!("{side} · No sample"),
        };
        if inspection.baseline.is_some() {
            lines.push(coverage("Before", pair[0]));
            lines.push(coverage("After", pair[1]));
            if pair.iter().any(Option::is_some) {
                compare::append_review(&mut lines, pair, cpu, inspection.changes_only, &aliases);
            }
        } else {
            lines.push(coverage("Selected", pair[1]));
            if let Some(sample) = pair[1] {
                if sample.rows.is_empty() {
                    lines.push("No ranked processes".into());
                }
                for row in &*sample.rows {
                    lines.push(format!(
                        "{} · {}",
                        aliases.id(row.pid, row.started),
                        row.value(cpu)
                    ));
                }
            }
        }
    }
    text.push('\n');
    text.push_str(&lines.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Window, Inspection) {
        let mut history = History::default();
        let start = Instant::now();
        for (i, started, amount) in [(0, 876543, 1520), (1, 998877, 630), (2, 876543, 220)] {
            history.advance(start + POLL * i, 120 + u64::from(i) * POLL.as_secs());
            history.add(Some(90), std::iter::empty(), MemoryUsage::default());
            let peaks = &mut history.current_slot().unwrap().processes;
            let ranking = Ranking {
                at: "2026-02-05T11:29:18Z".parse().unwrap(),
                percent: 90,
                rows: Arc::from([RankedProcess {
                    pid: 98765,
                    started,
                    name: format!("private-{i}"),
                    amount,
                }]),
                partial: i == 0,
            };
            if i == 0 {
                peaks.memory = Some(ranking.clone());
            }
            peaks.cpu = Some(ranking);
        }
        (history.window(), IntervalReview::for_core(1).inspection)
    }

    #[test]
    fn single_interval_aliases_are_stable_across_follow_ups_and_pid_reuse() {
        let (window, mut selection) = fixture();
        for (age, expected) in [(1, "P2 · 63.0%"), (2, "P1 · 152.0%"), (0, "P1 · 22.0%")] {
            selection.selected = SLOTS - 1 - age;
            let mut text = String::new();
            append_review(&mut text, &window, selection);
            assert!(text.contains(expected));
            assert!(!text.contains("private-"));
            assert!(!text.contains("2026-02-05"));
            for secret in ["98765", "876543", "998877"] {
                assert!(!text.contains(secret));
            }
        }
    }

    #[test]
    fn full_range_only_adds_processes_from_markers_and_preserves_missing_data() {
        let (window, mut selection) = fixture();
        selection.baseline = Some(SLOTS - 3);
        selection.full_range = true;
        selection.changes_only = true;
        let mut text = String::new();
        append_review(&mut text, &window, selection);
        assert!(text.contains("P1 · Before 152.0% · After 22.0% · Change −130.0 pp"));
        assert!(text.contains("Partial sample"));
        assert!(text.contains("After No sample · Change —"));
        assert!(!text.contains("P2"));
        assert!(!text.contains("63.0%"));
        assert!(!text.contains("private-"));
        assert!(!text.contains("98765"));
    }
}
