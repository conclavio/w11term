//! Process identities and RSS differences for a single visit to the live list.
use super::*;
use w11term::diagnostic_text::signed_delta;

#[derive(Default)]
pub(super) struct Memory {
    current: Option<Arc<Snapshot>>,
    previous: Option<Arc<Snapshot>>,
    pinned: Option<Arc<Snapshot>>,
    interval: Option<Duration>,
    before: Vec<ProcessBaseline>,
    pub(super) departed: departed::List,
    partial: bool,
}

impl Memory {
    pub(super) fn pinned(&self) -> bool {
        self.pinned.is_some()
    }

    fn invalidate(&mut self) {
        self.before.clear();
        self.departed.clear_sample();
        self.interval = None;
    }

    pub(super) fn observe(&mut self, reading: Option<&Reading>) {
        self.invalidate();
        self.current = reading.map(|r| r.snapshot.clone());
        self.previous = reading.and_then(|r| r.previous_snapshot.clone());
        if let (Some(current), Some(pin)) = (&self.current, &self.pinned)
            && !current.can_compare_counters(pin)
        {
            self.pinned = None;
        }
    }

    pub(super) fn set_baseline(&mut self, anchor: Option<Arc<Snapshot>>) {
        if let Some(anchor) = &anchor
            && !self
                .current
                .as_ref()
                .is_some_and(|now| now.can_compare_counters(anchor))
        {
            return;
        }
        self.invalidate();
        self.pinned = anchor;
    }

    pub(super) fn measure(&mut self, rows: &[Row], metrics: Metrics) {
        if !metrics.uses_baseline() {
            self.invalidate();
            self.pinned = None;
            return;
        }
        // Edits and tree changes share the same sample and baseline.
        if self.interval.is_some() && (!metrics.identities || self.departed.ready()) {
            return;
        }
        let (Some(now), Some(base)) = (
            &self.current,
            self.pinned.as_ref().or(self.previous.as_ref()),
        ) else {
            return;
        };
        if !now.can_compare_counters(base) {
            return;
        }
        let (Processes::Sample(current), Processes::Sample(previous)) =
            (&now.processes, &base.processes)
        else {
            return;
        };
        let Some(elapsed) = current.resident_interval(previous, self.pinned.is_some()) else {
            return;
        };
        self.interval = Some(elapsed);
        self.partial = previous.partial;
        if metrics.identities {
            self.departed.compare(previous, current);
        }
        self.before.clear();
        self.before.extend(
            rows.iter()
                .map(|row| previous.baseline_for(row.pid, row.started)),
        );
    }

    pub(super) fn baseline(&self) -> (&'static str, Option<Duration>) {
        let kind = match (
            self.pinned.is_some(),
            self.partial && self.interval.is_some(),
        ) {
            (true, true) => "Pinned (partial)",
            (true, false) => "Pinned",
            (false, true) => "Previous (partial)",
            (false, false) => "Previous",
        };
        (kind, self.interval)
    }

    pub(super) fn earlier(&self, index: usize) -> ProcessBaseline {
        self.before.get(index).copied().unwrap_or_default()
    }

    pub(super) fn change(&self, index: usize, row: &Row) -> Option<i128> {
        Some(i128::from(row.resident) - i128::from(self.earlier(index).resident_bytes()?))
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        identities: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let pinned = self.pinned.is_some();
        let summary = match self.interval {
            Some(elapsed) => {
                let matched = self
                    .before
                    .iter()
                    .filter(|old| old.resident_bytes().is_some())
                    .count();
                let source = if pinned {
                    "Pinned baseline"
                } else {
                    "Previous sample"
                };
                let note = if self.partial {
                    " · Partial baseline"
                } else {
                    ""
                };
                if identities {
                    let mut counts = [0; 4];
                    for &old in &self.before {
                        counts[rank(old)] += 1;
                    }
                    let [reused, new, same, unknown] = counts;
                    format!(
                        "{source} · {:.2} s{note}\n{new} new · {reused} reused · {same} continuing · {unknown} unknown",
                        elapsed.as_secs_f64()
                    )
                } else {
                    format!(
                        "{source} · {:.2} s · {matched} of {} matched{note}",
                        elapsed.as_secs_f64(),
                        self.before.len()
                    )
                }
            }
            None if pinned => "Baseline pinned · Waiting for the next sample…".into(),
            None if identities => "Waiting for two recent process samples…".into(),
            None => "Waiting for two recent RSS samples…".into(),
        };
        let (label, glyph, anchor) = if pinned {
            (
                if identities {
                    "Clear process baseline"
                } else {
                    "Clear RSS baseline"
                },
                "\u{e77a}",
                None,
            )
        } else {
            (
                if identities {
                    "Pin current process baseline"
                } else {
                    "Pin current RSS baseline"
                },
                "\u{e718}",
                self.current.clone(),
            )
        };
        let visit = visit.clone();
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .column_spacing(6.0)
            .children((
                caption(&summary).vertical_alignment(VerticalAlignment::Center),
                title_tools::button(label)
                    .grid_column(1)
                    .width(32.0)
                    .height(32.0)
                    .is_enabled(pinned || anchor.is_some())
                    .on_click(ctx.callback(move |_| {
                        message(Action::MemoryBaseline(visit.clone(), anchor.clone()))
                    }))
                    .content(
                        FontIcon::new()
                            .glyph(glyph)
                            .tooltip_with(title_tools::below(label)),
                    ),
            ))
    }
}

pub(super) fn rank(old: ProcessBaseline) -> usize {
    match old {
        ProcessBaseline::Reused => 0,
        ProcessBaseline::NewlyListed => 1,
        ProcessBaseline::Continuing(_) => 2,
        ProcessBaseline::Unknown => 3,
    }
}

pub(super) fn identity(old: ProcessBaseline) -> &'static str {
    match old {
        ProcessBaseline::Reused => "PID reused",
        ProcessBaseline::NewlyListed => "Newly listed",
        ProcessBaseline::Continuing(_) => "Continuing",
        ProcessBaseline::Unknown => "Unknown",
    }
}

pub(super) fn label(before: Option<u64>, current: u64) -> String {
    before.map_or_else(
        || "RSS change unavailable".into(),
        |before| format!("RSS {}", signed_delta(before, current, bytes)),
    )
}

#[cfg(test)]
mod tests {
    use super::super::tests::row;
    use super::*;

    #[test]
    fn changes_sort_and_filter_distinguish_pid_reuse_from_rss_growth() {
        use ProcessBaseline::{Continuing, NewlyListed, Reused, Unknown};
        let mut list = Browser {
            rows: [
                row(1, "init", 100, None),
                row(2, "worker", 0, None),
                row(3, "worker", 8192, None),
                row(4, "worker", 2048, None),
                row(5, "worker", 4096, None),
            ]
            .into(),
            ..Browser::default()
        };
        list.memory.before = vec![
            Continuing(1024),
            Unknown,
            NewlyListed,
            Continuing(1024),
            Reused,
        ];
        list.memory.interval = Some(Duration::from_secs(5));
        list.order(Order::Changes);
        assert_eq!(list.matches, [4, 2, 0, 3, 1]);
        list.filter("worker CHANGE:New".into());
        assert_eq!(list.matches, [4, 2]);
        let table = list.table_text("now").unwrap();
        assert!(table.contains("\tProcess change\tBaseline\tInterval s"));
        assert!(table.contains("\tPID reused\tPrevious\t5"));
        let (draft, _) = list.review_page(&list.revision, 0).unwrap();
        assert!(draft.contains(" | Process change"));
        assert!(draft.contains(" | PID reused"));
        assert!(draft.contains(" | Newly listed"));
        assert!(!draft.contains("worker"));
        list.filter("change:reused".into());
        list.order(Order::Memory);
        assert_eq!(list.matches, [4]);
        list.filter("worker change:same rss-change:>=1KiB".into());
        assert_eq!(list.matches, [3]);
        list.filter("change:new rss-change:>=0".into());
        assert!(list.matches.is_empty());
        list.filter("change:reused".into());
        list.watch_match("change:reused", true);
        list.edit(
            Action::MemoryBaseline(list.visit.clone(), None),
            &mut Preferences::default(),
        );
        assert_eq!(list.hold_match(), None);
        assert!(list.watch.note().is_none());
    }

    #[test]
    fn missing_comparisons_and_malformed_identity_filters_do_not_trigger() {
        let mut list = Browser {
            rows: [row(42, "change:bad", 1, None)].into(),
            ..Browser::default()
        };
        for query in ["change:", "change:bad", "change:same change:new"] {
            list.filter(query.into());
            assert!(!list.can_watch());
            assert!(list.filter_note.is_some());
            assert!(list.matches.is_empty());
        }
        for query in ["change:new", "change:same", "change:reused"] {
            list.filter(query.into());
            list.watch_match(query, true);
            assert!(list.matches.is_empty());
            assert_eq!(list.hold_match(), None);
        }
    }

    #[test]
    fn signed_change_filters_use_the_same_baseline_for_matching_and_copying() {
        let mut browser = Browser {
            rows: [
                row(1, "worker", u64::MAX, None),
                row(2, "worker", 0, None),
                row(3, "steady", 90, None),
                row(4, "new", 0, None),
                row(5, "worker", 1024, None),
            ]
            .into(),
            ..Browser::default()
        };
        use ProcessBaseline::{Continuing, Unknown};
        browser.memory.before = vec![
            Continuing(0),
            Continuing(u64::MAX),
            Continuing(90),
            Unknown,
            Continuing(0),
        ];
        browser.memory.interval = Some(Duration::from_secs(5));
        browser.filter("worker rss-change:>=+1KiB".into());
        assert_eq!(browser.matches, [0, 4]);
        assert!(browser.metrics.rss_change);
        browser.order(Order::Storage);
        let table = browser.table_text("now").unwrap();
        let header = table.lines().next().unwrap();
        assert!(header.contains(
            "RSS change bytes\tBaseline\tInterval s\tRead B/s\tWrite B/s\tI/O interval s"
        ));
        assert!(table.contains("\t1024\tPrevious\t5\t"));
        browser.filter("RSS-CHANGE:<=−1KB".into());
        assert_eq!(browser.matches, [1]);
        browser.filter(format!("rss-change:-{}", u64::MAX));
        assert_eq!(browser.matches, [1]);
        browser.filter("rss-change:0".into());
        assert_eq!(browser.matches, [2]);
        browser.filter("pid:4 rss-change:<=0".into());
        assert!(browser.matches.is_empty());
        browser.filter("rss-change:<0".into());
        browser.watch_match("rss-change:<0", true);
        browser.edit(
            Action::MemoryBaseline(browser.visit.clone(), None),
            &mut Preferences::default(),
        );
        assert_eq!(browser.hold_match(), None);
        assert!(browser.watch.note().is_none());
    }

    #[test]
    fn invalid_change_terms_cannot_arm_a_watch_or_turn_into_name_searches() {
        let mut browser = Browser::default();
        for query in [
            "rss-change:",
            "rss-change:>-",
            "rss-change:--1",
            "rss-change:+-1",
            "rss-change:>=1.5MiB",
            "rss-change:<=1MiB/s",
            "rss-change:18446744073709551616",
            "rss-change:-18446744073709551615KB",
            "rss-change:0 rss-change:1",
        ] {
            browser.filter(query.into());
            assert!(
                browser
                    .filter_note
                    .as_deref()
                    .is_some_and(|note| note.contains("rss-change:")),
                "{query}"
            );
            assert!(!browser.can_watch());
        }
    }

    #[test]
    fn rss_sort_ranks_positive_zero_negative_then_unavailable_after_filtering() {
        let mut browser = Browser {
            rows: [
                row(10, "worker old", 0, None),
                row(20, "worker big", u64::MAX, None),
                row(30, "worker steady", 100, None),
                row(40, "worker small", 5, None),
                row(50, "other", 20, None),
                row(60, "worker new", u64::MAX, None),
            ]
            .into(),
            order: Order::RssChange,
            ..Browser::default()
        };
        use ProcessBaseline::{Continuing, Unknown};
        browser.memory.before = vec![
            Continuing(u64::MAX),
            Continuing(0),
            Continuing(100),
            Continuing(2),
            Continuing(0),
            Unknown,
        ];
        browser.update_matches();
        assert_eq!(browser.matches, [1, 4, 3, 2, 0, 5]);
        browser.filter("worker".into());
        assert_eq!(browser.matches, [1, 3, 2, 0, 5]);
        assert_eq!(label(Some(1024), 0), "RSS −1.0 KiB");
        assert_eq!(label(Some(10), 10), "RSS 0 B");
        assert_eq!(label(Some(0), 1024), "RSS +1.0 KiB");
        assert_eq!(label(None, 10), "RSS change unavailable");
        browser.order(Order::Memory);
        assert!(browser.memory.before.is_empty());
    }
}
