//! Cache the five largest intervals with the worker result that produced them.
//! Cursor lines are one-based report positions during ranking. This keeps
//! timestamps, log contents and source-local line numbers independent.
use super::*;
use crate::app::log_results::Gaps;
use std::sync::Weak;

pub(super) fn rank(report: &Report, rows: impl IntoIterator<Item = usize>) -> Arc<Gaps> {
    let mut tracker = Gaps::tracker();
    for index in rows {
        tracker.record_time(index + 1, entry_instant(&report.timeline[index]));
    }
    Gaps::finish(tracker, |_| 0)
}

pub struct Target {
    visit: Weak<()>,
    gaps: Weak<Gaps>,
    index: usize,
}

impl Target {
    pub(super) fn destination(&self, browser: &Browser) -> Option<usize> {
        let gaps = browser.active_gaps();
        if !browser.can_review()
            || !self.visit.ptr_eq(&Arc::downgrade(&browser.visit))
            || !self.gaps.ptr_eq(&Arc::downgrade(gaps))
        {
            return None;
        }
        let row = gaps.cursor(self.index)?.line;
        browser.report.entry_offset.checked_add(row + 1)
    }
}

impl Browser {
    fn active_gaps(&self) -> &Arc<Gaps> {
        self.filter.gaps().unwrap_or(&self.gaps)
    }

    pub(super) fn gap_menu(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let gaps = self.active_gaps();
        if gaps.intervals().next().is_none() {
            return View::empty();
        }
        View::component::<GapMenu>(Input {
            visit: self.visit.clone(),
            gaps: gaps.clone(),
            offset: self.report.entry_offset,
            enabled: self.can_review(),
            sender: ctx.sender(),
        })
    }
}

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    gaps: Arc<Gaps>,
    offset: usize,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && Arc::ptr_eq(&self.gaps, &other.gaps)
            && self.offset == other.offset
            && self.enabled == other.enabled
    }
}

struct GapMenu;

impl Component for GapMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let visit = Arc::downgrade(&input.visit);
        let gaps = Arc::downgrade(&input.gaps);
        let mut choices = Vec::new();
        let mut items = vec![MenuItem::disabled("summary", input.gaps.summary())];
        for (index, (duration, start, end)) in input.gaps.intervals().enumerate() {
            if index > 0 {
                items.push(MenuItem::separator(format!("divider-{index}")));
            }
            for (edge, cursor) in [("Start", start), ("End", end)] {
                let number = input.offset.saturating_add(cursor.line + 1);
                let label = format!("{duration} · {edge} at event {number}");
                items.push(MenuItem::item(format!("gap-{index}-{edge}"), label.clone()));
                choices.push((label, cursor.index));
            }
        }
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name("Longest gaps between timeline events")
            .is_enabled(input.enabled)
            .content(TextBlock::new().text("Gaps ▾").tooltip_with(title_tools::below(
                "Jump to either end of the longest gaps between matching events in this report",
            )))
            .menu(Menu::new(items, input.sender.callback(move |label: String| {
                let Some((_, index)) = choices.iter().find(|(name, _)| *name == label) else {
                    return Message::ControlIdle;
                };
                message(Action::Gap(Target {
                    visit: visit.clone(), gaps: gaps.clone(), index: *index,
                }))
            })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn browser() -> Browser {
        let rows: Vec<_> = [
            Some(0),
            Some(5),
            Some(6),
            Some(11),
            None,
            Some(40),
            Some(39),
            Some(42),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, second)| {
            json!({
                "file_index": i % 2, "line": 91 + i / 2,
                "timestamp": second.map(|s| format!("2026-11-01T09:00:{s:02}Z")),
                "text": format!("2026-11-01T00:00:00Z signal {i}"),
            })
        })
        .collect();
        let report: Report = serde_json::from_value(json!({
            "format": "w11term-ssh-log-bookmark-timeline-v1", "query":"signal",
            "files": [{"path":"first.txt"}, {"path":"second.txt"}],
            "entry_offset": 200, "match_count": rows.len(), "failed_files": 0,
            "timeline": rows, "next_after_entry": null,
        }))
        .unwrap();
        Browser {
            gaps: rank(&report, 0..report.timeline.len()),
            visit: Arc::new(()),
            report: Arc::new(report),
            origin: Origin::Saved("test".into()),
            first: 0,
            selected: None,
            reference: None,
            filter: Default::default(),
            sources: Default::default(),
        }
    }

    fn target(b: &Browser, index: usize) -> Target {
        Target {
            visit: Arc::downgrade(&b.visit),
            gaps: Arc::downgrade(b.active_gaps()),
            index,
        }
    }

    #[test]
    fn rank_across_sources_uses_entry_times_and_skips_missing_and_backward_pairs() {
        let b = browser();
        let rows: Vec<_> = b
            .active_gaps()
            .intervals()
            .map(|(duration, a, z)| (duration, a.line, z.line))
            .collect();
        assert_eq!(
            rows,
            [
                ("5 s".into(), 0, 1),
                ("5 s".into(), 2, 3),
                ("3 s".into(), 6, 7),
                ("1 s".into(), 1, 2),
            ]
        );
        assert_eq!(target(&b, 3).destination(&b), Some(204));
        assert_eq!(target(&b, 4).destination(&b), None);
    }

    #[test]
    fn menu_targets_follow_the_selected_rows_and_retire_on_filter_and_visit_changes() {
        let mut b = browser();
        let old = target(&b, 0);
        b.filter.set_query("^second.txt".into());
        let scan = b.filter.advance(&b.report).1.unwrap();
        assert_eq!(old.destination(&b), None);
        scan.compute(&b.report);
        b.filter.advance(&b.report);
        assert_eq!(old.destination(&b), None);
        let (duration, a, z) = b.active_gaps().intervals().next().unwrap();
        assert_eq!(duration, "29 s");
        assert_eq!(target(&b, a.index).destination(&b), Some(204));
        let end = target(&b, z.index);
        assert_eq!(end.destination(&b), Some(206));
        b.visit = Arc::new(());
        assert_eq!(end.destination(&b), None);
    }
}
