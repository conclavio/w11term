use super::Selection;
use crate::{copy_mode::ScreenId, search::MAX_QUERY_BYTES, terminal::Snapshot};
use std::ops::Range;
use wezterm_term::TerminalState;

/// The exact stable screen spans selected when Find opened. Retain only row
/// revisions and column ranges, independently of the copy-mode viewport.
#[derive(Debug)]
pub struct FindSelection {
    screen: ScreenId,
    seqno: usize,
    first: isize,
    last: isize,
    live_top: isize,
    rows: Vec<(Range<usize>, Option<usize>)>,
}

impl Selection {
    /// Read a single selected row for a contextual action, with the same cell
    /// visibility rules as Find. Never fall back to stale scrollback copies.
    pub fn visible_row_text(&self, frame: &Snapshot, limit: usize) -> Option<String> {
        if self.anchor.row != self.end.row {
            return None;
        }
        self.visible_logical_line(frame, limit)
    }

    /// Paths and SSH addresses may wrap, but no part of a destination can
    /// come from a hidden cell, a second logical line or an old viewport.
    pub fn visible_logical_line(&self, frame: &Snapshot, limit: usize) -> Option<String> {
        let target = self.find_target(frame)?;
        let index = usize::try_from(target.first.checked_sub(frame.first_stable_row)?).ok()?;
        let mut text = String::new();
        for (offset, (span, observed)) in target.rows.iter().enumerate() {
            let line = frame.rows.get(index + offset)?;
            if observed.is_some_and(|rev| rev != line.current_seqno())
                || (offset + 1 < target.rows.len() && !line.last_cell_was_wrapped())
            {
                return None;
            }
            append_visible_span(&mut text, line, span, limit)?;
        }
        (!text.is_empty()).then_some(text)
    }

    pub fn find_target(&self, frame: &Snapshot) -> Option<FindSelection> {
        let first = self.anchor.row.min(self.end.row);
        let last = self.anchor.row.max(self.end.row);
        let screen = frame.into();
        if !self.can_copy(frame)
            || self.observed_screen.is_some_and(|id| id != screen)
            || (self.block && first != last)
            || last.abs_diff(first) > MAX_QUERY_BYTES
            || first < frame.oldest_stable_row
            || last >= frame.first_stable_row + (frame.scroll_offset + frame.rows.len()) as isize
        {
            return None;
        }
        let rows = (first..=last)
            .map(|row| {
                let observed = self.lines.get(&row).map(|line| line.current_seqno());
                Some((self.span(row, frame.cols)?, observed))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(FindSelection {
            screen,
            seqno: frame.seqno,
            first,
            last,
            live_top: frame.first_stable_row + frame.scroll_offset as isize,
            rows,
        })
    }
}

impl FindSelection {
    // Word boundaries are resolved on the worker, including soft wraps
    // outside the viewport. Apply the same visibility and revision checks
    // as a UI selection from the original frame.
    pub(crate) fn word(
        screen: ScreenId,
        seqno: usize,
        cols: usize,
        start: super::Point,
        end: super::Point,
    ) -> Option<Self> {
        if end.row.abs_diff(start.row) > MAX_QUERY_BYTES {
            return None;
        }
        let rows = (start.row..=end.row)
            .map(|row| {
                let left = if row == start.row { start.col } else { 0 };
                let right = if row == end.row { end.col + 1 } else { cols };
                (left..right, None)
            })
            .collect();
        Some(Self {
            screen,
            seqno,
            first: start.row,
            last: end.row,
            live_top: start.row,
            rows,
        })
    }

    // If the left edge is on the trailing half of a wide cell, the literal
    // scanner records its leading column.
    pub(crate) fn first_cell(&self, terminal: &TerminalState) -> Option<super::Point> {
        let screen = terminal.screen();
        let line = screen
            .physical_lines()
            .nth(screen.stable_row_to_phys(self.first)?)?;
        let left = self.rows.first()?.0.start;
        let cell = line
            .visible_cells()
            .find(|cell| cell.cell_index() + cell.width() > left)?;
        Some(super::Point {
            row: self.first,
            col: cell.cell_index(),
        })
    }

    pub fn current(&self, frame: &Snapshot) -> bool {
        self.screen == frame.into()
            && frame.rows_current(self.first, self.last, self.live_top, self.seqno)
    }

    pub(crate) fn read(&self, terminal: &TerminalState, generation: u64) -> Option<String> {
        if terminal.synchronized_output() || !self.screen.matches(terminal, generation) {
            return None;
        }
        let screen = terminal.screen();
        let start = screen.stable_row_to_phys(self.first)?;
        let end = screen.stable_row_to_phys(self.last)?;
        if end.checked_sub(start)?.checked_add(1)? != self.rows.len() {
            return None;
        }
        let mut query = String::new();
        for (index, ((span, observed), line)) in self
            .rows
            .iter()
            .zip(screen.physical_lines().skip(start))
            .enumerate()
        {
            if line.current_seqno() > self.seqno
                || observed.is_some_and(|rev| rev != line.current_seqno())
                || (index + 1 < self.rows.len() && !line.last_cell_was_wrapped())
            {
                return None;
            }
            append_visible_span(&mut query, line, span, MAX_QUERY_BYTES)?;
        }
        (!query.is_empty()).then_some(query)
    }
}

impl Snapshot {
    // A hidden row from the mutable part of the old screen cannot be
    // revalidated after output arrives. Retained history stays usable.
    pub(crate) fn rows_current(
        &self,
        first: isize,
        last: isize,
        live_top: isize,
        seqno: usize,
    ) -> bool {
        let visible = self.first_stable_row..self.first_stable_row + self.rows.len() as isize;
        let mutable_start = first.max(live_top);
        let hidden_mutable =
            mutable_start <= last && !(visible.contains(&mutable_start) && visible.contains(&last));
        (!hidden_mutable || self.seqno <= seqno)
            && first >= self.oldest_stable_row
            && last < visible.end + self.scroll_offset as isize
            && self.rows.iter().enumerate().all(|(index, line)| {
                let row = self.first_stable_row + index as isize;
                !(first..=last).contains(&row) || line.current_seqno() <= seqno
            })
    }
}

fn append_visible_span(
    query: &mut String,
    line: &wezterm_term::Line,
    span: &Range<usize>,
    limit: usize,
) -> Option<()> {
    // A wide cell contributes its text once, including from its trailing half.
    for cell in line
        .visible_cells()
        .take_while(|c| c.cell_index() < span.end)
    {
        if cell.cell_index() + cell.width() <= span.start {
            continue;
        }
        let text = cell.str();
        if cell.attrs().invisible()
            || text.len() > limit - query.len()
            || text.contains(['\r', '\n'])
        {
            return None;
        }
        query.push_str(text);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interaction::Point;
    use wezterm_term::{Terminal, TerminalSize};

    fn terminal(cols: usize, text: &str) -> Terminal {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = crate::terminal::create(
            TerminalSize {
                cols,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        term.advance_bytes(text);
        term
    }

    fn frame(term: &Terminal, offset: usize) -> Snapshot {
        Snapshot::capture(term, None, 1, offset, String::new(), 0)
    }

    fn selection(view: &Snapshot, start: (isize, usize), end: (isize, usize)) -> Selection {
        let mut selected = Selection::new(
            Point {
                row: start.0,
                col: start.1,
            },
            false,
            view.alternate,
        );
        selected.update(Point {
            row: end.0,
            col: end.1,
        });
        selected.active = true;
        selected
    }

    #[test]
    fn find_selection_rejects_a_concealed_cell_only_when_it_is_in_the_selection() {
        let term = terminal(24, "abc\x1b[8mhidden\x1b[28mxyz");
        let view = frame(&term, 0);
        for (end, expected) in [(2, Some("abc")), (3, None), (11, None)] {
            let mut selected = selection(&view, (0, 0), (0, end));
            selected.observe(&view);
            let target = selected.find_target(&view).unwrap();
            assert_eq!(target.read(&term, 0).as_deref(), expected);
            assert_eq!(selected.visible_row_text(&view, 32).as_deref(), expected);
        }
    }

    #[test]
    fn destination_requires_the_whole_visible_logical_line_selection() {
        for (text, expected) in [
            ("bob@host.dev", Some("bob@host.dev")),
            ("bob@host\r\n.dev", None),
            ("bob@host\x1b[8m.dev", None),
        ] {
            let term = terminal(8, text);
            let view = frame(&term, 0);
            let mut selected = selection(&view, (0, 0), (1, 3));
            selected.observe(&view);
            assert_eq!(
                selected.visible_logical_line(&view, 12).as_deref(),
                expected
            );
            assert_eq!(selected.visible_logical_line(&view, 11), None);
            assert_eq!(selected.visible_row_text(&view, 12), None);
        }
    }

    #[test]
    fn visible_row_text_never_uses_partial_or_stale_selections() {
        let mut term = terminal(24, "worker.service");
        let view = frame(&term, 0);
        let mut selected = selection(&view, (0, 0), (0, 13));
        selected.observe(&view);
        assert_eq!(
            selected.visible_row_text(&view, 14).as_deref(),
            Some("worker.service")
        );
        assert_eq!(selected.visible_row_text(&view, 13), None);
        selected.end.row = 1;
        assert_eq!(selected.visible_row_text(&view, 32), None);
        selected.end.row = 0;
        term.advance_bytes("\rserver.service");
        assert_eq!(selected.visible_row_text(&frame(&term, 0), 32), None);
        let mut reconnected = frame(&term, 0);
        selected.observe(&reconnected);
        reconnected.connection_generation += 1;
        assert_eq!(selected.visible_row_text(&reconnected, 32), None);
    }

    #[test]
    fn find_selected_text_reads_exact_graphemes_spaces_and_wraps_from_retained_history() {
        let text = "ab [雪e\u{301}]+  z";
        let term = terminal(8, &format!("{text}\r\nlater\r\nlines\r\nend"));
        let old = frame(&term, usize::MAX);
        let first = old.first_stable_row;
        // End on the second row and start inside the two-column wide glyph.
        let mut pointer = selection(&old, (first + 1, 2), (first, 5));
        pointer.observe(&old);
        let target = pointer.find_target(&old).unwrap();
        assert_eq!(target.read(&term, 0).as_deref(), Some("雪e\u{301}]+  "));
        assert!(target.current(&frame(&term, 0)));
        // Keyboard copy mode retains just endpoints when paging over output.
        let mut keyboard = selection(&old, (first, 3), (first + 1, 3));
        keyboard.cols = old.cols;
        let target = keyboard.find_target(&frame(&term, 0)).unwrap();
        assert_eq!(target.read(&term, 0).as_deref(), Some("[雪e\u{301}]+  z"));
        keyboard.block = true;
        assert!(keyboard.find_target(&old).is_none());
        keyboard.end.row = first;
        keyboard.end.col = 5;
        assert_eq!(
            keyboard
                .find_target(&old)
                .unwrap()
                .read(&term, 0)
                .as_deref(),
            Some("[雪")
        );
    }

    #[test]
    fn find_selected_text_rejects_hard_breaks_empty_and_over_budget_without_partial_results() {
        let term = terminal(8, "one\r\ntwo");
        let view = frame(&term, 0);
        let mut selected = selection(&view, (0, 1), (1, 0));
        selected.observe(&view);
        assert!(
            selected
                .find_target(&view)
                .unwrap()
                .read(&term, 0)
                .is_none()
        );
        selected.end = selected.anchor;
        selected.end_exclusive = true;
        assert!(
            selected
                .find_target(&view)
                .unwrap()
                .read(&term, 0)
                .is_none()
        );
        selected.active = false;
        assert!(selected.find_target(&view).is_none());

        let term = terminal(
            MAX_QUERY_BYTES,
            &format!("{}a", "é".repeat(MAX_QUERY_BYTES / 2)),
        );
        let view = frame(&term, 0);
        let mut selected = selection(&view, (0, 0), (0, MAX_QUERY_BYTES / 2 - 1));
        selected.observe(&view);
        assert_eq!(
            selected
                .find_target(&view)
                .unwrap()
                .read(&term, 0)
                .unwrap()
                .len(),
            MAX_QUERY_BYTES
        );
        selected.end.col += 1;
        assert!(
            selected
                .find_target(&view)
                .unwrap()
                .read(&term, 0)
                .is_none()
        );
    }

    #[test]
    fn find_selected_text_rejects_rewritten_rows_buffers_and_uncommitted_output() {
        let mut term = terminal(12, "old");
        let original = frame(&term, 0);
        let mut selected = selection(&original, (0, 0), (0, 2));
        selected.observe(&original);
        let target = selected.find_target(&original).unwrap();
        assert!(target.read(&term, 1).is_none());
        term.advance_bytes(b"\x1b[?2026h");
        assert!(target.read(&term, 0).is_none());
        term.advance_bytes(b"\rnew\x1b[?2026l");
        let changed = frame(&term, 0);
        assert!(!target.current(&changed));
        assert!(
            selected
                .find_target(&changed)
                .unwrap()
                .read(&term, 0)
                .is_none()
        );
        term.advance_bytes(b"\x1b[?1049h");
        assert!(selected.find_target(&frame(&term, 0)).is_none());
        assert!(target.read(&term, 0).is_none());
        term.resize(TerminalSize {
            cols: 15,
            rows: 3,
            ..Default::default()
        });
        assert!(target.read(&term, 0).is_none());
    }

    #[test]
    fn find_selected_text_rechecks_live_rows_hidden_before_the_answer_arrives() {
        let mut term = terminal(16, "first\r\nsecond\r\nthird\r\nfourth");
        let live = frame(&term, 0);
        let last = live.first_stable_row + 2;
        let mut selected = selection(&live, (last, 0), (last, 5));
        selected.observe(&live);
        let target = selected.find_target(&live).unwrap();
        assert_eq!(target.read(&term, 0).as_deref(), Some("fourth"));
        assert!(target.current(&frame(&term, usize::MAX)));
        term.advance_bytes(b"\rhidden");
        assert!(!target.current(&frame(&term, usize::MAX)));
    }
}
