use super::*;
use unicode_segmentation::GraphemeCursor;

const PAGE_BYTES: usize = 8192;
const CONTEXT: usize = 384;

// Page boundaries are a function of the capture and selected occurrence.
// Only the two boundaries around the requested page are needed at render time.
pub(in crate::app) struct Preview<'a> {
    text: &'a str,
    hit: Option<usize>,
    anchor: usize,
    focus: usize,
    current: usize,
    count: usize,
}

#[derive(Clone, Copy)]
pub struct Change {
    link: CommandLink,
    hit: Option<usize>,
    from: usize,
    to: usize,
}

fn align(text: &str, offset: usize) -> usize {
    if offset == 0 || offset >= text.len() {
        return offset;
    }
    let end = text.floor_char_boundary(offset);
    let start = text.ceil_char_boundary(end.saturating_sub(CONTEXT));
    if let Some(line) = text[start..end].rfind('\n') {
        return start + line + 1;
    }
    // Long lines have no nearby newline. Avoid splitting a grapheme unless
    // the cluster itself exceeds the lookback budget.
    let mut cursor = GraphemeCursor::new(end, text.len(), true);
    if cursor.is_boundary(text, 0) == Ok(false)
        && let Ok(Some(previous)) = cursor.prev_boundary(text, 0)
        && previous >= start
    {
        return previous;
    }
    end
}

impl<'a> Preview<'a> {
    pub(in crate::app) fn new(text: &'a str, hit: Option<usize>, page: Option<usize>) -> Self {
        let offset = hit.unwrap_or(0).min(text.len()).saturating_sub(CONTEXT);
        let anchor = if offset < CONTEXT {
            0
        } else {
            align(text, offset)
        };
        let focus = anchor.div_ceil(PAGE_BYTES);
        let count = (focus + (text.len() - anchor).div_ceil(PAGE_BYTES)).max(1);
        Self {
            text,
            hit,
            anchor,
            focus,
            current: page.filter(|&p| p < count).unwrap_or(focus),
            count,
        }
    }

    fn boundary(&self, page: usize) -> usize {
        if page == 0 {
            return 0;
        }
        if page >= self.count {
            return self.text.len();
        }
        if page == self.focus {
            return self.anchor;
        }
        // Balance the pages on either side of the match to avoid tiny tails.
        let offset = if page < self.focus {
            self.anchor * page / self.focus
        } else {
            self.anchor
                + (self.text.len() - self.anchor) * (page - self.focus) / (self.count - self.focus)
        };
        align(self.text, offset)
    }

    pub(in crate::app) fn contents(&self) -> &'a str {
        &self.text[self.boundary(self.current)..self.boundary(self.current + 1)]
    }

    pub(super) fn controls(
        &self,
        pane: u64,
        link: CommandLink,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let hit = self.hit;
        let from = self.current;
        self.controls_for(ctx, move |to| {
            let change = Change {
                link,
                hit,
                from,
                to,
            };
            Message::History(Action::InPane(pane, HistoryAction::OutputPage(change)))
        })
    }

    pub(in crate::app) fn controls_for(
        &self,
        ctx: &ViewContext<TerminalApp>,
        change: impl Fn(usize) -> Message + Clone + 'static,
    ) -> View {
        if self.count == 1 {
            return View::empty();
        }
        let button = |name: &'static str, glyph: &'static str, to: usize| {
            let change = change.clone();
            title_tools::button(name)
                .is_enabled(to != self.current)
                .on_click(ctx.callback(move |_| change(to)))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        let last = self.count - 1;
        StackPanel::new()
            .grid_row(2)
            .orientation(Orientation::Horizontal)
            .horizontal_alignment(HorizontalAlignment::Center)
            .spacing(4.0)
            .children((
                button("First output page", "\u{e892}", 0),
                button(
                    "Previous output page",
                    "\u{e76b}",
                    self.current.saturating_sub(1),
                ),
                TextBlock::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(format!(
                        "Output page {} of {}",
                        self.current + 1,
                        self.count
                    )),
                button("Next output page", "\u{e76c}", (self.current + 1).min(last)),
                button("Last output page", "\u{e893}", last),
                if self.hit.is_some() {
                    button("Return to output match", "\u{e721}", self.focus)
                } else {
                    View::empty()
                },
            ))
    }
}

impl HistoryPage {
    pub(super) fn change_output_page(&mut self, frame: &Snapshot, change: Change) {
        if !self.shows_command(self.pane, change.link) || self.stepping.is_some() {
            return;
        }
        let Some(entry) = frame.command_for_link(change.link) else {
            return;
        };
        let Ok(output) = &entry.output else {
            return;
        };
        let hit = self.preview_match(frame, entry).map(|m| m.start);
        let preview = Preview::new(output, hit, self.output_page);
        if change.hit == hit && change.from == preview.current && change.to < preview.count {
            self.output_page = (change.to != preview.focus).then_some(change.to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str, hit: Option<usize>) {
        let preview = Preview::new(text, hit, None);
        let mut reconstructed = String::new();
        for page in 0..preview.count {
            let view = Preview::new(text, hit, Some(page));
            let chunk = view.contents();
            assert!(!chunk.is_empty() || text.is_empty());
            assert!(chunk.len() <= PAGE_BYTES + CONTEXT + 4);
            assert!(!chunk.starts_with('\n'));
            assert!(!chunk.ends_with('\r'));
            assert!(!chunk.starts_with('\u{301}'));
            if let Some(start) = hit.filter(|_| page == preview.focus) {
                assert!((reconstructed.len()..reconstructed.len() + chunk.len()).contains(&start));
            }
            reconstructed.push_str(chunk);
        }
        assert_eq!(reconstructed, text);
        assert_eq!(
            preview.contents(),
            Preview::new(text, hit, Some(usize::MAX)).contents()
        );
    }

    #[test]
    fn pages_round_trip_even_at_unicode_and_record_boundaries() {
        for text in [
            String::new(),
            "a".repeat(PAGE_BYTES),
            "界e\u{301}b".repeat(5103),
            "row\r\n".repeat(20_000),
            format!(
                "{}\r\n{}",
                "x".repeat(PAGE_BYTES - 1),
                "y".repeat(PAGE_BYTES - 1)
            ),
        ] {
            check(&text, None);
            for point in [0, 384, 768, 8191, 8192, 8193, text.len().saturating_sub(1)] {
                if point < text.len() {
                    check(&text, Some(text.floor_char_boundary(point)));
                }
            }
        }
    }

    #[test]
    fn match_starts_near_the_top_and_every_page_remains_reachable() {
        let text = format!(
            "{}needle\r\n{}",
            "αβ\r\n".repeat(70_000),
            "z".repeat(460_000)
        );
        let hit = text.find("needle").unwrap();
        let preview = Preview::new(&text, Some(hit), None);
        assert!(preview.focus > 0 && preview.focus < preview.count - 1);
        assert!(preview.contents().find("needle").unwrap() <= CONTEXT * 2);
        check(&text, Some(hit));
    }
}
