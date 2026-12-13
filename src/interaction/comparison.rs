use super::{Selection, TextVisibility};
use crate::{
    copy_mode::{ScreenId, selected_rows},
    sftp::TEXT_PREVIEW_MAX_BYTES,
    terminal::Snapshot,
};
use wezterm_term::TerminalState;

/// Bind a selection to the committed screen at invocation. The worker can read
/// retained rows that were skipped entirely by Page Up or Select All.
#[derive(Debug)]
pub struct ComparisonSelection {
    selection: Selection,
    screen: ScreenId,
    seqno: usize,
    trim_block: bool,
    limit: (usize, &'static str),
}

impl Selection {
    pub fn comparison_target(
        self,
        frame: &Snapshot,
        trim_block: bool,
    ) -> Option<ComparisonSelection> {
        let screen = frame.into();
        if !self.can_copy(frame) || self.observed_screen.is_some_and(|seen| seen != screen) {
            return None;
        }
        Some(ComparisonSelection {
            selection: self,
            screen,
            seqno: frame.seqno,
            trim_block,
            limit: (
                TEXT_PREVIEW_MAX_BYTES,
                "Selection exceeds the 256 KiB comparison limit",
            ),
        })
    }
}

impl ComparisonSelection {
    /// Reuse the same screen and row checks for an export larger than a comparison.
    pub fn for_text_file(mut self) -> Self {
        self.limit = (
            crate::terminal::TEXT_EXPORT_LIMIT,
            "Selection exceeds the 32 MiB text export limit",
        );
        self
    }

    pub(crate) fn read(
        &self,
        terminal: &TerminalState,
        generation: u64,
    ) -> Result<String, &'static str> {
        let selection = &self.selection;
        let rows = selected_rows(
            terminal,
            generation,
            self.screen,
            selection.anchor.row,
            selection.end.row,
        )?;
        let mut changed = false;
        let rows = rows.take_while(|(row, line)| {
            let seqno = line.current_seqno();
            changed = seqno > self.seqno
                || selection
                    .lines
                    .get(row)
                    .is_some_and(|seen| seen.current_seqno() != seqno);
            !changed
        });
        let text = selection.format_rows(
            rows,
            self.trim_block,
            TextVisibility::Visible,
            self.limit.0,
            self.limit.1,
        )?;
        if changed {
            return Err("Selected text changed. Select the text again.");
        }
        if text.trim().is_empty() {
            return Err("The selection contains no visible text.");
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interaction::Point;
    use wezterm_term::{Terminal, TerminalSize};

    fn terminal(text: &str) -> Terminal {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut t = crate::terminal::create(
            TerminalSize {
                cols: 8,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        t.advance_bytes(text.as_bytes());
        t
    }

    fn frame(t: &TerminalState) -> Snapshot {
        Snapshot::capture(t, None, 1, 0, String::new(), 0)
    }

    #[test]
    fn offscreen_comparisons_join_soft_wraps_mask_hidden_cells_and_check_the_screen() {
        let mut t = terminal("beginwrap\r\nskip\r\na\x1b[8mhide\x1b[28mb\r\nend");
        let view = frame(&t);
        let mut selection = Selection::new(
            Point {
                row: view.oldest_stable_row,
                col: 0,
            },
            false,
            false,
        );
        selection.observe(&view);
        selection.update(Point {
            row: view.first_stable_row + 2,
            col: 2,
        });
        let target = selection.comparison_target(&view, true).unwrap();
        assert_eq!(
            target.read(&t, 0).unwrap(),
            "beginwrap\r\nskip\r\na    b\r\nend"
        );
        assert!(target.read(&t, 1).is_err());
        t.advance_bytes("\rnew");
        assert!(target.read(&t, 0).unwrap_err().contains("changed"));
        t.advance_bytes("\x1b[?1049h");
        assert!(target.read(&t, 0).is_err());
    }

    #[test]
    fn a_file_can_hold_more_than_a_comparison_without_exporting_hidden_cells() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = crate::terminal::create(
            TerminalSize {
                cols: 1024,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        let payload = "x".repeat(TEXT_PREVIEW_MAX_BYTES + 16);
        term.advance_bytes(&payload);
        term.advance_bytes("\x1b[8msecret\x1b[28m!");
        let view = frame(&term);
        let mut selection = Selection::new(
            Point {
                row: view.oldest_stable_row,
                col: 0,
            },
            false,
            false,
        );
        selection.observe(&view);
        selection.update(Point {
            row: view.first_stable_row + 2,
            col: 22,
        });
        let target = selection.comparison_target(&view, true).unwrap();
        assert!(target.read(&term, 0).unwrap_err().contains("256 KiB"));
        let file = target.for_text_file();
        assert_eq!(file.read(&term, 0).unwrap(), format!("{payload}      !"));
        assert!(file.read(&term, 1).is_err());
    }

    #[test]
    fn reverse_rectangles_keep_the_users_padding_choice_and_reject_stale_observations() {
        let mut t = terminal("x1   a\r\nx2345b");
        let view = frame(&t);
        let mut selection = Selection::new(Point { row: 1, col: 4 }, true, false);
        selection.observe(&view);
        selection.update(Point { row: 0, col: 1 });
        for (trim, expected) in [(false, "1   \r\n2345"), (true, "1\r\n2345")] {
            let target = selection.clone().comparison_target(&view, trim).unwrap();
            assert_eq!(target.read(&t, 0).unwrap(), expected);
        }
        t.advance_bytes("\rXXXXX");
        let target = selection.comparison_target(&frame(&t), true).unwrap();
        assert!(target.read(&t, 0).is_err());
    }
}
