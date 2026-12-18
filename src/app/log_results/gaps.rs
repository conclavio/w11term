use super::{Cursor, Message, TerminalApp};
use std::sync::Arc;
use w11term::ssh::health::log_snapshot::search::gaps::GapTracker;
use windows_reactor::*;

const TITLE: &str = "Longest gaps between matches";
const LIMIT: usize = 5;

#[derive(Default)]
pub struct Gaps {
    rows: Vec<Interval>,
    measured: usize,
    excluded: usize,
}

struct Interval {
    start: Cursor,
    end: Cursor,
    elapsed_ms: i64,
}

impl Gaps {
    pub(in crate::app) fn tracker() -> GapTracker {
        GapTracker::new(LIMIT)
    }

    // Track one-based retained lines during the scan. Apply the displayed
    // dropped prefix only to the labels, as with ordinary search results.
    pub(in crate::app) fn finish(tracker: GapTracker, byte: impl Fn(usize) -> usize) -> Arc<Self> {
        let report = tracker.finish();
        let cursor = |index, line: usize| Cursor {
            index,
            line: line - 1,
            byte: byte(index),
        };
        Arc::new(Self {
            measured: report.measured,
            excluded: report.interrupted + report.missing_timestamps + report.reversed_timestamps,
            rows: report
                .longest
                .into_iter()
                .filter(|gap| gap.elapsed_ms > 0)
                .map(|gap| Interval {
                    start: cursor(gap.from_match - 1, gap.from_line),
                    end: cursor(gap.from_match, gap.to_line),
                    elapsed_ms: gap.elapsed_ms,
                })
                .collect(),
        })
    }

    pub(in crate::app) fn cursor(&self, index: usize) -> Option<Cursor> {
        self.rows
            .iter()
            .flat_map(|row| [row.start, row.end])
            .find(|cursor| cursor.index == index)
    }

    pub(in crate::app) fn summary(&self) -> String {
        format!(
            "Timed intervals · {} measured · {} excluded",
            self.measured, self.excluded
        )
    }

    pub(in crate::app) fn intervals(&self) -> impl Iterator<Item = (String, Cursor, Cursor)> + '_ {
        self.rows
            .iter()
            .map(|row| (duration(row.elapsed_ms), row.start, row.end))
    }

    pub(super) fn view(
        &self,
        dropped: usize,
        idle: bool,
        expanded: bool,
        on_gaps: Callback<bool>,
        open: impl Fn(usize) -> Message + Clone + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if self.rows.is_empty() {
            return View::empty();
        }
        let rows = self
            .rows
            .iter()
            .enumerate()
            .map(|(rank, interval)| {
                let link = |edge: &str, cursor: Cursor| {
                    let line = cursor.line + dropped + 1;
                    let open = open.clone();
                    HyperlinkButton::new()
                        .automation_name(format!("Open {edge} of gap {} at line {line}", rank + 1))
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| open(cursor.index)))
                        .content(format!("L{line}").as_str())
                };
                KeyedView::new(
                    format!("gap-{}", interval.start.index),
                    Grid::new()
                        .columns([GridLength::Star(1.0), GridLength::Auto])
                        .children((
                            TextBlock::new()
                                .vertical_alignment(VerticalAlignment::Center)
                                .text_wrapping(TextWrapping::Wrap)
                                .text(duration(interval.elapsed_ms)),
                            StackPanel::new()
                                .grid_column(1)
                                .orientation(Orientation::Horizontal)
                                .children((
                                    link("start", interval.start),
                                    TextBlock::new()
                                        .vertical_alignment(VerticalAlignment::Center)
                                        .text("→"),
                                    link("end", interval.end),
                                )),
                        )),
                )
            })
            .collect::<Vec<_>>();
        Expander::new()
            .automation_name(TITLE)
            .is_expanded(expanded)
            .on_is_expanded_changed(on_gaps)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .slots([
                SlotView::new(
                    ExpanderSlot::Header,
                    TextBlock::new()
                        .text(TITLE)
                        .text_wrapping(TextWrapping::Wrap),
                ),
                SlotView::new(
                    ExpanderSlot::Content,
                    if expanded {
                        StackPanel::new().spacing(3.0).children((
                            TextBlock::new()
                                .text_wrapping(TextWrapping::Wrap)
                                .font_size(12.0)
                                .text(self.summary()),
                            StackPanel::new().keyed_children(rows),
                        ))
                    } else {
                        View::empty()
                    },
                ),
            ])
    }
}

fn duration(ms: i64) -> String {
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let seconds = ms / 1000;
    let fraction = if ms % 1000 == 0 {
        String::new()
    } else {
        format!(".{:03}", ms % 1000)
    };
    match seconds {
        0..60 => format!("{seconds}{fraction} s"),
        60..3600 => format!("{} min {}{fraction} s", seconds / 60, seconds % 60),
        _ => {
            let days = if seconds >= 86400 {
                format!("{} d ", seconds / 86400)
            } else {
                String::new()
            };
            format!(
                "{days}{:02}:{:02}:{:02}{fraction}",
                seconds / 3600 % 24,
                seconds / 60 % 60,
                seconds % 60
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_preserve_short_pauses_and_long_intervals() {
        assert_eq!(duration(2), "2 ms");
        assert_eq!(duration(1004), "1.004 s");
        assert_eq!(duration(299_000), "4 min 59 s");
        assert_eq!(duration(90_001_234), "1 d 01:00:01.234");
    }
}
