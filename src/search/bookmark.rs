use super::{Point, Search, SearchOptions};
use crate::terminal::BookmarkScreen;
use wezterm_term::Terminal;

/// What Find actually highlighted, including its cell within a soft wrap.
/// A delayed click must never toggle the viewport top or a replacement mark.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MatchBookmark {
    screen: BookmarkScreen,
    start: Point,
    line_revision: usize,
    existing: Option<u64>,
}

impl Search {
    pub(super) fn match_bookmark(
        &self,
        term: &Terminal,
        screen: BookmarkScreen,
        generation: u64,
    ) -> Option<MatchBookmark> {
        if !self.open
            || self.alternate
            || !screen.matches(term, generation)
            || self.match_row_epoch != term.screen().row_epoch()
        {
            return None;
        }
        let start = self.matches.get(self.selected?)?.start();
        let lines = term.screen();
        let row = lines.stable_row_to_phys(start.row)?;
        let line_revision = lines.physical_lines().nth(row)?.current_seqno();
        // Find is debounced when output is arriving. Don't mark overwritten text.
        if line_revision > self.match_seqno {
            return None;
        }
        let mut marks = lines
            .scrollback_bookmarks()
            .filter(|(row, _, _)| *row == start.row);
        let existing = marks.next().map(|(_, id, _)| id);
        // Two named marks can land on the same row after reflow. Let the
        // bookmark picker handle that case without discarding either name.
        if marks.next().is_some() {
            return None;
        }
        Some(MatchBookmark {
            screen,
            start,
            line_revision,
            existing,
        })
    }
}

impl MatchBookmark {
    pub fn marked(self) -> bool {
        self.existing.is_some()
    }

    pub(crate) fn toggle(
        self,
        search: &Search,
        term: &mut Terminal,
        generation: u64,
        query: &str,
        options: SearchOptions,
    ) -> bool {
        if search.query != query
            || search.sensitive != options.sensitive
            || search.regex != options.regex
            || search.whole_word != options.whole_word
            || search.match_bookmark(term, self.screen, generation) != Some(self)
        {
            return false;
        }
        match self.existing {
            Some(id) => term.screen_mut().remove_scrollback_bookmark(id),
            None => term
                .screen_mut()
                .toggle_scrollback_bookmark(self.start.row, self.start.col),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{Snapshot, create};
    use tokio::sync::mpsc;
    use wezterm_term::TerminalSize;

    fn fixture() -> (Terminal, Search) {
        let (writer, _) = mpsc::unbounded_channel();
        let mut term = create(
            TerminalSize {
                cols: 20,
                rows: 4,
                ..Default::default()
            },
            writer,
        );
        term.advance_bytes("top\r\nabcdefghijhit\r\nbottom\r\nhit");
        let mut search = Search::default();
        search.configure("hit".into(), false, &term, 0);
        (term, search)
    }

    fn current(term: &Terminal, search: &Search) -> Option<MatchBookmark> {
        let frame = Snapshot::capture(term, None, 1, 0, String::new(), 0);
        search.snapshot_for_frame(&frame, term)?.bookmark
    }

    #[test]
    fn find_marks_the_start_cell_between_the_viewport_top_and_the_cursor() {
        let (mut term, search) = fixture();
        let target = current(&term, &search).unwrap();
        assert_eq!(target.start, Point { row: 1, col: 10 });
        let toggle =
            |term: &mut Terminal| target.toggle(&search, term, 0, "hit", SearchOptions::default());
        assert!(toggle(&mut term));
        assert!(!toggle(&mut term));
        assert!(current(&term, &search).unwrap().marked());
        term.resize(TerminalSize {
            cols: 8,
            rows: 4,
            ..Default::default()
        });
        assert_eq!(
            term.screen().scrollback_bookmark_rows().collect::<Vec<_>>(),
            [2]
        );
        assert!(current(&term, &search).is_none());
        assert!(!toggle(&mut term));
    }

    #[test]
    fn navigation_new_queries_and_overwrites_invalidate_a_find_click() {
        let (mut term, mut search) = fixture();
        let target = current(&term, &search).unwrap();
        let toggle = |term: &mut Terminal, search: &Search| {
            target.toggle(search, term, 0, "hit", SearchOptions::default())
        };
        assert!(!target.toggle(&search, &mut term, 1, "hit", SearchOptions::default()));
        assert!(!target.toggle(&search, &mut term, 0, "hi", SearchOptions::default()));
        search.navigate(1, &term, 0);
        assert!(!toggle(&mut term, &search));
        search.navigate(-1, &term, 0);
        term.advance_bytes("\x1b[2;1HABCDEFGHIJhit");
        assert!(current(&term, &search).is_none());
        search.refresh(&term, 0);
        assert!(!toggle(&mut term, &search));
        assert_eq!(term.screen().scrollback_bookmark_rows().count(), 0);
        let fresh = current(&term, &search).unwrap();
        term.advance_bytes("\x1b[?2026h");
        assert!(!fresh.toggle(&search, &mut term, 0, "hit", SearchOptions::default()));
        term.advance_bytes("\x1b[?2026l\x1b[?1049h");
        assert!(current(&term, &search).is_none());
    }
}
