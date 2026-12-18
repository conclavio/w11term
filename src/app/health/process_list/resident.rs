//! RSS differences for a single visit to the live process list.
use super::*;
use w11term::diagnostic_text::signed_delta;

#[derive(Default)]
pub(super) struct Memory {
    current: Option<Arc<Snapshot>>,
    previous: Option<Arc<Snapshot>>,
    pinned: Option<Arc<Snapshot>>,
    interval: Option<Duration>,
    before: Vec<Option<u64>>,
    partial: bool,
}

impl Memory {
    pub(super) fn observe(&mut self, reading: Option<&Reading>) {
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
        self.pinned = anchor;
    }

    pub(super) fn measure(&mut self, rows: &[Row], order: Order) {
        self.before.clear();
        self.interval = None;
        if order != Order::RssChange {
            self.pinned = None;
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
        self.before.extend(
            rows.iter()
                .map(|row| previous.resident_for(row.pid, row.started)),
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

    pub(super) fn previous_bytes(&self, index: usize) -> Option<u64> {
        self.before.get(index).copied().flatten()
    }

    pub(super) fn change(&self, index: usize, row: &Row) -> Option<i128> {
        Some(i128::from(row.resident) - i128::from(self.previous_bytes(index)?))
    }

    pub(super) fn view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let pinned = self.pinned.is_some();
        let summary = match self.interval {
            Some(elapsed) => {
                let matched = self.before.iter().flatten().count();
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
                format!(
                    "{source} · {:.2} s · {matched} of {} matched{note}",
                    elapsed.as_secs_f64(),
                    self.before.len()
                )
            }
            None if pinned => "Baseline pinned · Waiting for the next sample…".into(),
            None => "Waiting for two recent RSS samples…".into(),
        };
        let (label, glyph, anchor) = if pinned {
            ("Clear RSS baseline", "\u{e77a}", None)
        } else {
            ("Pin current RSS baseline", "\u{e718}", self.current.clone())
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
        browser.memory.before = vec![Some(u64::MAX), Some(0), Some(100), Some(2), Some(0), None];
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
