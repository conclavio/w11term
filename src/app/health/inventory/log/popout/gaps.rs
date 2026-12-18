//! Jump between the edges already ranked by the active snapshot search.
use super::*;

impl Reader {
    pub(super) fn gap_destination(&self, rank: usize, revision: u64) -> Option<Read> {
        let filter = self.page.filter.as_ref()?;
        if !self.ready() || self.revision != revision || self.query != filter.query {
            return None;
        }
        filter.gaps().cursor(rank)?;
        Some(self.match_destination(filter, rank))
    }

    pub(super) fn gap_menu(&self, ctx: &ViewContext<Self>) -> View {
        let Some(filter) = self.page.filter.as_ref() else {
            return View::empty();
        };
        let gaps = filter.gaps();
        let dropped = self.source.snapshot.first;
        let mut choices = Vec::new();
        let mut items = Vec::new();
        for (index, (duration, start, end)) in gaps.intervals().enumerate() {
            if index == 0 {
                items.push(MenuItem::disabled("summary", gaps.summary()));
            } else {
                items.push(MenuItem::separator(format!("divider-{index}")));
            }
            for (edge, cursor) in [("Start", start), ("End", end)] {
                let line = dropped + cursor.line + 1;
                let label = format!("{duration} · {edge} at line {line}");
                items.push(MenuItem::item(format!("gap-{index}-{edge}"), label.clone()));
                choices.push((label, cursor.index));
            }
        }
        if items.is_empty() {
            return View::empty();
        }
        let revision = self.revision;
        Button::new()
            .automation_name("Longest gaps between matches")
            .is_enabled(self.ready() && self.query == filter.query)
            .content(
                TextBlock::new()
                    .text("Gaps ▾")
                    .tooltip_with(title_tools::below(
                        "Jump to either side of the longest gaps between consecutive matches",
                    )),
            )
            .menu(Menu::new(
                items,
                ctx.callback(move |name| {
                    let rank = choices
                        .iter()
                        .find(|(label, _)| *label == name)
                        .map(|(_, rank)| *rank);
                    Edit::Gap(rank, revision)
                }),
            ))
    }
}
