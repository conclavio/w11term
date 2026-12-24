//! Bound the selected sample's WinUI text layout without changing the report.
use super::*;

const BYTES: usize = 16 * 1024;
const LINES: usize = 150;

#[derive(Default)]
pub(super) struct Pages {
    // Index once on selection. Each stream gets a fresh identity even if
    // a different sample or report happens to have identical page offsets.
    starts: Arc<[usize]>,
    current: usize,
}

#[derive(Clone)]
pub struct Turn {
    starts: Arc<[usize]>,
    from: usize,
    to: usize,
}

fn page_len(text: &str) -> usize {
    let end = text.floor_char_boundary(BYTES);
    let mut last = 0;
    for (i, (newline, _)) in text[..end].match_indices('\n').enumerate() {
        last = newline + 1;
        if i + 1 == LINES {
            return last;
        }
    }
    if end == text.len() {
        return end;
    }
    if last > 0 {
        return last;
    }
    // A single row exceeds the byte budget. Keep CRLF on the same page.
    end - usize::from(text[..end].ends_with('\r') && text[end..].starts_with('\n'))
}

impl Pages {
    pub(super) fn new(text: &str) -> Self {
        let mut starts = Vec::new();
        let mut start = 0;
        while start < text.len() {
            starts.push(start);
            start += page_len(&text[start..]);
        }
        Self {
            starts: starts.into(),
            current: 0,
        }
    }

    pub(super) fn offset(&self) -> usize {
        self.starts.get(self.current).copied().unwrap_or(0)
    }

    pub(super) fn render(&self, text: &str, format: impl FnOnce(&str) -> String) -> String {
        let start = self.offset();
        let end = self
            .starts
            .get(self.current + 1)
            .copied()
            .unwrap_or(text.len());
        let page = &text[start..end];
        if start > 0 && text.as_bytes()[start - 1] != b'\n' {
            // A clock-like value mid-row is not a timestamp prefix.
            let Some(newline) = page.find('\n') else {
                return display_output(page);
            };
            return display_output(&page[..=newline]) + &format(&page[newline + 1..]);
        }
        format(page)
    }

    fn turn(&self, to: usize) -> Turn {
        Turn {
            starts: self.starts.clone(),
            from: self.current,
            to,
        }
    }

    pub(super) fn reveal(&mut self, offset: usize) {
        self.current = self
            .starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1);
    }

    pub(super) fn apply(&mut self, turn: &Turn) -> bool {
        if Arc::ptr_eq(&self.starts, &turn.starts)
            && self.current == turn.from
            && turn.to < self.starts.len()
        {
            self.current = turn.to;
            return true;
        }
        false
    }

    pub(super) fn controls(
        &self,
        stream: &str,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let count = self.starts.len();
        if count < 2 {
            return None;
        }
        let button = |direction: &str, glyph: &'static str, to: usize| {
            let name = format!("{direction} {stream} page");
            let turn = self.turn(to);
            title_tools::button(&name)
                .is_enabled(idle && to != self.current && to < count)
                .on_click(ctx.callback(move |_| message(Action::OutputPage(turn.clone()))))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        Some(KeyedView::new(
            format!("{stream}-pages"),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    button("Previous", "\u{e76b}", self.current.saturating_sub(1)),
                    TextBlock::new()
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(format!("{stream} page {} of {count}", self.current + 1)),
                    button("Next", "\u{e76c}", self.current + 1),
                )),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_chooses_the_page_containing_the_original_utf8_offset() {
        let text = format!("{}{}\r\nneedle", "α\n".repeat(LINES), "β".repeat(BYTES));
        let mut pages = Pages::new(&text);
        for offset in [
            text.find("needle").unwrap(),
            LINES * 3 + BYTES,
            LINES * 3,
            0,
        ] {
            pages.reveal(offset);
            let start = pages.starts[pages.current];
            let end = pages
                .starts
                .get(pages.current + 1)
                .copied()
                .unwrap_or(text.len());
            assert!((start..end).contains(&offset));
        }
    }

    fn round_trip(text: &str) -> usize {
        let mut pages = Pages::new(text);
        let mut restored = String::new();
        for index in 0..pages.starts.len() {
            pages.apply(&pages.turn(index));
            let part = pages.render(text, str::to_owned);
            assert!(!part.is_empty() && part.len() <= BYTES);
            assert!(part.split_inclusive('\n').count() <= LINES);
            assert!(!(restored.ends_with('\r') && part.starts_with('\n')));
            restored.push_str(&part);
        }
        assert_eq!(restored, text);
        pages.starts.len()
    }

    #[test]
    fn small_outputs_and_exact_limits_have_no_extra_pages() {
        assert_eq!(round_trip(""), 0);
        assert_eq!(round_trip("permission denied"), 1);
        assert_eq!(round_trip(&"a".repeat(BYTES)), 1);
        assert_eq!(round_trip(&"row\n".repeat(LINES)), 1);
        assert_eq!(round_trip(&("row\n".repeat(LINES) + "last")), 2);
        assert_eq!(round_trip(&"\n".repeat(LINES * 3)), 3);
    }

    #[test]
    fn long_rows_preserve_utf8_crlf_and_every_byte() {
        assert_eq!(round_trip(&("a".repeat(BYTES - 1) + "\r\nlast")), 2);
        assert_eq!(round_trip(&("a".repeat(BYTES - 1) + "雪last")), 2);
        assert!(round_trip(&"界🦀".repeat(100_000)) > 40);
        assert_eq!(round_trip(&"\u{fffd}".repeat(256 * 1024)), 49);
        let text = "header\n".to_owned() + &"x".repeat(BYTES - 1);
        assert_eq!(round_trip(&text), 2);
        assert_eq!(Pages::new(&text).render(&text, str::to_owned), "header\n");
    }

    #[test]
    fn continuing_a_long_row_does_not_localize_an_embedded_clock() {
        let text = "x".repeat(BYTES) + "09:00:01 data\x1b\n09:00:01 next\n";
        let mut pages = Pages::new(&text);
        pages.apply(&pages.turn(1));
        let rendered = pages.render(&text, |rows| rows.replace("09:00:01", "local"));
        assert_eq!(rendered, "09:00:01 data\\u{1b}\nlocal next\n");
    }

    #[test]
    fn navigation_requires_the_same_sample_stream_and_current_page() {
        let text = "row\n".repeat(3 * LINES);
        let mut stdout = Pages::new(&text);
        let mut stderr = Pages::new(&text);
        let first = stdout.turn(1);
        stdout.apply(&first);
        stderr.apply(&first);
        assert_eq!((stdout.current, stderr.current), (1, 0));
        stdout.apply(&stdout.turn(2));
        stdout.apply(&stdout.turn(3));
        assert_eq!(stdout.current, 2);
        stdout.apply(&first);
        assert_eq!(stdout.current, 2);
        stdout.apply(&stdout.turn(1));
        stdout.apply(&stdout.turn(0));
        let mut other_sample = Pages::new(&text);
        other_sample.apply(&first);
        assert_eq!((stdout.current, other_sample.current), (0, 0));
    }
}
