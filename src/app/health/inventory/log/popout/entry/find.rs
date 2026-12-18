//! A literal search within a single retained entry, independent of the log filter.
use super::*;

const LIMIT: usize = 1024;

#[derive(Default)]
pub(super) struct Find {
    pub(super) query: String,
    pub(super) result: Option<Layout>,
    status: &'static str,
}

impl Find {
    pub(super) fn searchable(&self) -> bool {
        !self.query.is_empty() && self.query.len() <= LIMIT && !self.query.contains(['\r', '\n'])
    }

    pub(super) fn start(&mut self, text: &str, query: String) {
        self.query = query;
        self.result = None;
        self.status = if self.query.is_empty() {
            ""
        } else if self.query.len() > LIMIT {
            "Use up to 1 KiB"
        } else if let Some(offset) = text.find(&self.query) {
            self.select(text, offset);
            ""
        } else {
            "No matches"
        };
    }

    pub(super) fn step(&mut self, text: &str, previous: bool) {
        let Some(hit) = self.result.as_ref().and_then(|layout| layout.hit.as_ref()) else {
            return;
        };
        // Move by one character so overlapping occurrences can be visited in
        // both directions. A result always belongs to this exact text and query.
        let next = if previous {
            text[..text.floor_char_boundary(hit.end - 1)].rfind(&self.query)
        } else {
            let start = text.ceil_char_boundary(hit.start + 1);
            text[start..].find(&self.query).map(|offset| start + offset)
        };
        let (offset, status) = match next {
            Some(offset) => (offset, ""),
            None if previous => (
                text.rfind(&self.query).unwrap_or(hit.start),
                "Wrapped to end",
            ),
            None => (
                text.find(&self.query).unwrap_or(hit.start),
                "Wrapped to start",
            ),
        };
        self.status = if offset == hit.start {
            "Only match"
        } else {
            status
        };
        self.select(text, offset);
    }

    pub(super) fn select(&mut self, text: &str, offset: usize) {
        let hit = offset..offset + self.query.len();
        // Put the hit near the top of the freshly reset viewport, even in a
        // very long single line or across two original parts.
        let before = &text[text.ceil_char_boundary(offset.saturating_sub(64))..offset];
        let anchor = before
            .rfind('\n')
            .map_or(offset - before.len(), |i| offset - before.len() + i + 1);
        self.result = Some(Layout::new(text, Some(hit), anchor));
    }

    pub(super) fn controls(&self, keys: &keys::Bindings, ctx: &ViewContext<Reader>) -> View {
        let step = |label: &'static str, glyph, action| {
            title_tools::button(label)
                .is_enabled(self.result.is_some())
                .on_click(ctx.callback(move |_| Edit::Shortcut(action)))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                )
        };
        Grid::new()
            .grid_row(1)
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(10.0)
            .children((
                TextBox::new()
                    .element_ref(&keys.entry_filter)
                    .automation_name("Find in entry")
                    .placeholder_text("Find in entry (case sensitive)")
                    .text(&self.query)
                    .on_text_changed(ctx.callback(|query| Edit::Detail(Action::Find(query))))
                    .tooltip_with(title_tools::below("Literal, case sensitive · F3 for next · Shift+F3 for previous · Esc to clear")),
                caption(self.status).grid_column(1).vertical_alignment(VerticalAlignment::Center),
                StackPanel::new()
                    .grid_column(2)
                    .orientation(Orientation::Horizontal)
                    .children((
                        step("Previous occurrence", "\u{e70e}", keys::Action::Previous),
                        step("Next occurrence", "\u{e70d}", keys::Action::Next),
                        Button::new()
                            .is_enabled(self.searchable())
                            .on_click(ctx.callback(|_| Edit::FindInLog))
                            .content(TextBlock::new().text("Find in log")
                                .tooltip_with(title_tools::below("Find this exact text across the captured log"))),
                    )),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_across_parts_and_wraps_both_ways_with_overlapping_unicode() {
        let text = format!("{}界界界", " ".repeat(PART - 1));
        let mut find = Find::default();
        find.start(&text, "界界".into());
        for (offset, previous) in [
            (PART - 1, true),
            (PART + 2, false),
            (PART - 1, false),
            (PART + 2, false),
        ] {
            let layout = find.result.as_ref().unwrap();
            assert_eq!(layout.hit.as_ref().unwrap().start, offset);
            let (visible, range) = layout.visible(&text);
            let range = range.unwrap();
            assert!(range.start <= 64);
            assert_eq!(&visible[range], "界界");
            find.step(&text, previous);
        }
        assert_eq!(find.status, "Wrapped to start");
    }

    #[test]
    fn literal_search_is_bounded_and_clears_previous_highlights() {
        let text = "Warning [id=4]";
        let mut find = Find::default();
        find.start(text, "[id=".into());
        find.step(text, true);
        assert_eq!(find.status, "Only match");
        for (query, status) in [
            ("warning".into(), "No matches"),
            ("x".repeat(LIMIT + 1), "Use up to 1 KiB"),
            (String::new(), ""),
        ] {
            find.start(text, query);
            assert!(find.result.is_none());
            assert_eq!(find.status, status);
        }
    }
}
