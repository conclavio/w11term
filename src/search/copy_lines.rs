use super::{Point, Search, Terminal};
use crate::interaction::{TextShape, TextVisibility, plain_text};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CopyLines {
    Current,
    All,
}

// The app verifies pane, connection and Find edit epoch. The worker verifies
// the highlighted cell and the exact terminal state from the displayed scan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LineTarget {
    seqno: usize,
    row_epoch: u64,
    alternate: bool,
    index: usize,
    start: Point,
}

const STALE: &str = "Results changed. Try copying again.";
const PARTIAL: &str = "Some matches were omitted. Narrow the search to copy all lines.";

impl Search {
    pub(super) fn line_target(&self, term: &Terminal) -> Option<LineTarget> {
        if !self.open
            || term.synchronized_output()
            || self.match_seqno != term.current_seqno()
            || self.match_row_epoch != term.screen().row_epoch()
            || self.alternate != term.is_alt_screen_active()
        {
            return None;
        }
        let index = self.selected?;
        Some(LineTarget {
            seqno: self.match_seqno,
            row_epoch: self.match_row_epoch,
            alternate: self.alternate,
            index,
            start: self.matches.get(index)?.start(),
        })
    }

    pub(crate) fn copy_lines(
        &self,
        term: &Terminal,
        target: LineTarget,
        scope: CopyLines,
    ) -> Result<String, &'static str> {
        if self.line_target(term) != Some(target) {
            return Err(STALE);
        }
        let hits = match scope {
            CopyLines::Current => &self.matches[target.index..=target.index],
            CopyLines::All if self.incomplete || self.truncated => return Err(PARTIAL),
            CopyLines::All => &self.matches[..],
        };
        let screen = term.screen();
        let cols = screen.physical_cols;
        // Find keeps hits in screen order even when it retained the newest
        // window. Walk the wraps just once per matching logical line.
        let mut ranges = Vec::new();
        let mut next = 0;
        for hit in hits {
            let at = screen.stable_row_to_phys(hit.start().row).ok_or(STALE)?;
            if at < next {
                continue;
            }
            let before = screen
                .physical_lines()
                .take(at)
                .rev()
                .take_while(|line| line.last_cell_was_wrapped())
                .count();
            let after = screen
                .physical_lines()
                .skip(at)
                .take_while(|line| line.last_cell_was_wrapped())
                .count();
            next = (at + after + 1).min(screen.scrollback_rows());
            ranges.push(at - before..next);
        }
        let rows = ranges
            .into_iter()
            .flat_map(|range| screen.physical_lines().skip(range.start).take(range.len()));
        let text = plain_text(
            rows.map(|line| (line, 0..cols)),
            cols,
            TextShape::Linear,
            TextVisibility::Visible,
            crate::clipboard::MAX_TEXT,
            "Matching lines exceed the 1 MiB clipboard limit",
        )?;
        if text.is_empty() {
            return Err("No visible text to copy");
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{LIMIT, MAX_REGEX_LINE_BYTES, tests::screen};

    #[test]
    fn matching_lines_join_soft_wraps_and_keep_separate_identical_records() {
        let term = screen(
            8,
            4,
            "skip\r\n  A雪 error error here\r\nomit\r\nERRor!\r\nERRor!\r\nend",
        );
        let mut search = Search::default();
        search.configure("error".into(), false, &term, 0);
        search.jump_to_edge(false, &term, 0);
        let target = search.line_target(&term).unwrap();
        assert_eq!(
            search.copy_lines(&term, target, CopyLines::All).unwrap(),
            "  A雪 error error here\r\nERRor!\r\nERRor!"
        );
        search.navigate(1, &term, 0);
        assert_eq!(
            search.copy_lines(&term, target, CopyLines::Current),
            Err(STALE)
        );
        let next = search.line_target(&term).unwrap();
        assert_eq!(
            search.copy_lines(&term, next, CopyLines::Current).unwrap(),
            "  A雪 error error here"
        );
    }

    #[test]
    fn matching_lines_mask_concealed_cells_and_refuse_changed_screen_or_closed_find() {
        let mut term = screen(32, 3, "id:\x1b[8msecret\x1b[28m 404  \r\n");
        let mut search = Search::default();
        search.configure_with_mode("[0-9]+".into(), true, true, &term, 0);
        let target = search.line_target(&term).unwrap();
        assert_eq!(
            search.copy_lines(&term, target, CopyLines::All).unwrap(),
            "id:       404"
        );
        search.open = false;
        assert_eq!(
            search.copy_lines(&term, target, CopyLines::Current),
            Err(STALE)
        );
        search.open = true;
        term.advance_bytes("\x1b[Hnew text");
        assert_eq!(search.copy_lines(&term, target, CopyLines::All), Err(STALE));
    }

    #[test]
    fn copy_all_refuses_truncated_and_skipped_results_but_current_line_still_works() {
        for (regex, data) in [
            (false, "x".repeat(LIMIT + 1)),
            (true, "x".repeat(MAX_REGEX_LINE_BYTES + 1)),
        ] {
            let term = screen(100, 3, &format!("first x\r\n{data}"));
            let mut search = Search::default();
            search.configure_with_mode("x".into(), true, regex, &term, 0);
            search.jump_to_edge(false, &term, 0);
            let target = search.line_target(&term).unwrap();
            assert_eq!(
                search.copy_lines(&term, target, CopyLines::All),
                Err(PARTIAL)
            );
            assert_eq!(
                search
                    .copy_lines(&term, target, CopyLines::Current)
                    .unwrap(),
                "first x"
            );
        }
    }
}
