//! Focused Find keeps one bounded window. Cross a window boundary by
//! scanning from the logical line containing its last (or first) hit.
use super::{LineTarget, Match, Point, Search, Terminal, logical_line};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Position {
    pub point: Point,
    pub ordinal: usize,
}

impl Position {
    // Both scan directions run the matcher forwards inside each hard
    // line. Disambiguate occurrences that share a displayed cell.
    pub(super) fn next(point: Point, previous: &mut Option<Self>) -> Self {
        let ordinal = previous
            .filter(|last| last.point == point)
            .map_or(0, |last| last.ordinal + 1);
        let position = Self { point, ordinal };
        *previous = Some(position);
        position
    }

    pub(super) fn logical_line(self, term: &Terminal) -> Option<std::ops::Range<usize>> {
        let at = term.screen().stable_row_to_phys(self.point.row)?;
        Some(logical_line(term, at))
    }
}

impl Match {
    pub(super) fn position(&self) -> Position {
        Position {
            point: self.start(),
            ordinal: self.ordinal,
        }
    }

    // A wrapped line may span the whole buffer. Avoid allocating spans
    // for every hit between its beginning and the desired window.
    pub(super) fn in_page<'a>(
        cells: impl Iterator<Item = &'a super::Cell>,
        previous: &mut Option<Position>,
        cut: Option<Position>,
        backwards: bool,
    ) -> Option<Self> {
        let mut cells = cells.peekable();
        let here = Position::next(cells.peek()?.point, previous);
        if cut.is_some_and(|bound| {
            if backwards {
                here >= bound
            } else {
                here <= bound
            }
        }) {
            return None;
        }
        Self::from_cells(cells, here.ordinal)
    }
}

/// The pane-only result list can reopen the same part of a long search.
/// The ordinal within that slice alone would refer to a different match.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FindPage {
    pub(super) boundary: Option<Position>,
    pub(super) newest_window: bool,
    pub newest_first: bool,
    pub(super) selected: LineTarget,
}

impl FindPage {
    pub fn is_middle(self) -> bool {
        self.boundary.is_some()
    }
}

impl Search {
    pub(super) fn find_page(&self) -> Option<FindPage> {
        // Even at a natural end, a new match during the picker debounce
        // could silently move the selected ordinal to a different row.
        if !self.truncated {
            return None;
        }
        Some(FindPage {
            boundary: self.boundary,
            newest_window: self.newest_window,
            newest_first: self.list_newest_first.unwrap_or(self.newest_window),
            selected: self.target_at(self.selected?)?,
        })
    }

    // Slide a short final page up against the actual end. This preserves
    // the original count, edge shortcuts and whole-search export semantics.
    pub(super) fn normalize_page(&mut self, term: &Terminal, cancelled: &impl Fn() -> bool) {
        if self.boundary.is_some() && !self.truncated && !cancelled() {
            self.boundary = None;
            self.newest_window = !self.newest_window;
            self.matches.clear();
            self.collect_matches(term, cancelled);
        }
    }

    pub(super) fn next_boundary(&self, forward: bool) -> Option<Position> {
        if self.boundary.is_none() && self.newest_window == forward {
            // Reached the true edge. Start at the other end.
            return None;
        }
        (if forward {
            self.matches.last()
        } else {
            self.matches.first()
        })
        .map(Match::position)
    }

    pub(super) fn load_page(
        &mut self,
        term: &Terminal,
        forward: bool,
        cut: Option<Position>,
        cancelled: &impl Fn() -> bool,
    ) -> Option<usize> {
        let edge = |hits: &[Match], last: bool| {
            (if last { hits.last() } else { hits.first() }).map(Match::position)
        };
        self.boundary = cut;
        self.newest_window = !forward;
        self.matches.clear();
        self.incomplete = false;
        self.collect_matches(term, cancelled);
        // A copy cursor can start after the last or before the first hit.
        if self.matches.is_empty() && self.boundary.take().is_some() && !cancelled() {
            self.collect_matches(term, cancelled);
        }
        let next = edge(&self.matches, !forward);
        self.normalize_page(term, cancelled);
        if cancelled() {
            return None;
        }
        // Two pages can occupy the same row. Retire outstanding scrollbar
        // clicks even if the set of physical row numbers did not change.
        if self.open {
            self.match_rows = Default::default();
            self.update_match_rows(term.screen().row_epoch());
        } else {
            self.match_row_epoch = term.screen().row_epoch();
        }
        let next = next?;
        self.matches
            .binary_search_by_key(&next, Match::position)
            .ok()
    }

    pub fn navigate(&mut self, direction: isize, terminal: &Terminal, offset: usize) -> usize {
        if self.matches.is_empty() {
            return offset;
        }
        let Some(index) =
            self.step_index(self.selected.unwrap_or(0), direction, terminal, &|| false)
        else {
            self.refresh(terminal, offset);
            return self.reveal(terminal, offset);
        };
        self.selected = Some(index);
        self.capture_match_text(terminal);
        self.reveal(terminal, offset)
    }

    pub(super) fn step_index(
        &mut self,
        mut index: usize,
        direction: isize,
        terminal: &Terminal,
        cancelled: &impl Fn() -> bool,
    ) -> Option<usize> {
        let forward = direction > 0;
        let mut steps = direction.unsigned_abs();
        let mut last_wrap = None;
        while steps != 0 {
            let count = self.matches.len();
            if !self.truncated {
                steps %= count;
            }
            let available = if forward { count - 1 - index } else { index };
            if steps <= available {
                index = if forward {
                    index + steps
                } else {
                    index - steps
                };
                break;
            }
            steps -= available + 1;
            index = if self.truncated {
                if self.boundary.is_none() && self.newest_window == forward {
                    // A counted step can span many complete traversals.
                    if let Some(remaining) = last_wrap {
                        steps %= remaining - steps;
                    }
                    last_wrap = Some(steps);
                }
                self.load_page(terminal, forward, self.next_boundary(forward), cancelled)?
            } else if forward {
                0
            } else {
                count - 1
            };
        }
        Some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{
        LIMIT, LineRequest, MatchText, PaneSearchPreview, PaneSearchQuery, tests::screen,
    };
    use std::sync::Arc;

    fn selected(search: &Search, text: &str) {
        assert_eq!(search.matched_text, Some(MatchText::Complete(text.into())));
        assert!(search.matches.len() <= LIMIT);
        assert!(
            search
                .matches
                .windows(2)
                .all(|w| w[0].position() < w[1].position())
        );
    }

    #[test]
    fn next_and_previous_reach_the_middle_and_wrap_only_at_real_edges() {
        let term = screen(
            73,
            4,
            &format!(
                "HiT{}hIt\r\n{}\r\nHit\r\n{}HIT",
                "hit".repeat(LIMIT - 2),
                "hit".repeat(3),
                "hit".repeat(LIMIT - 1)
            ),
        );
        for regex in [false, true] {
            let mut search = Search::default();
            search.configure_with_mode("hit".into(), false, regex, &term, 0);
            selected(&search, "hIt");
            let marks = search.match_rows.clone();
            search.navigate(4, &term, 0);
            selected(&search, "Hit");
            assert!(search.find_page().is_some());
            assert!(!Arc::ptr_eq(&marks, &search.match_rows));
            let target = search.line_target(&term).unwrap();
            let all = search
                .matching_lines(&term, target, LineRequest::CopyAll, false, || false)
                .unwrap();
            assert!(all.starts_with("HiT") && all.ends_with("HIT"));
            assert_eq!(all.to_lowercase().matches("hit").count(), LIMIT * 2 + 4);
            search.navigate(-4, &term, 0);
            selected(&search, "hIt");
            search.jump_to_edge(true, &term, 0);
            selected(&search, "HIT");
            search.navigate(1, &term, 0);
            selected(&search, "HiT");
            search.navigate(-1, &term, 0);
            selected(&search, "HIT");
            search.navigate(-(LIMIT as isize), &term, 0);
            selected(&search, "Hit");
            search.jump_to_edge(false, &term, 0);
            selected(&search, "HiT");
            search.navigate(isize::MIN, &term, 0);
            let point = search.matches[search.selected.unwrap()].position();
            search.jump_to_edge(false, &term, 0);
            search.navigate(isize::MIN.rem_euclid((LIMIT * 2 + 4) as isize), &term, 0);
            assert_eq!(point, search.matches[search.selected.unwrap()].position());
        }
    }

    #[test]
    fn a_short_tail_keeps_the_first_unseen_hit_and_refreshes_the_same_location() {
        let mut term = screen(83, 3, &format!("{}Yyy\r\nend\r\n", "y".repeat(LIMIT)));
        let mut search = Search::default();
        search.configure("y".into(), false, &term, 0);
        search.jump_to_edge(false, &term, 0);
        search.navigate(LIMIT as isize, &term, 0);
        selected(&search, "Y");
        assert!(search.truncated && search.newest_window && search.boundary.is_none());
        assert_eq!(search.selected, Some(LIMIT - 3));
        term.advance_bytes("y\r\n");
        search.refresh(&term, 0);
        selected(&search, "Y");
        search.navigate(-1, &term, 0);
        selected(&search, "y");
        search.navigate(1, &term, 0);
        selected(&search, "Y");
    }

    #[test]
    fn split_grapheme_does_not_lose_an_occurrence_at_a_page_break() {
        let term = screen(
            77,
            5,
            &format!("{}a\u{301}{}", "x".repeat(LIMIT - 1), "x".repeat(LIMIT)),
        );
        let mut search = Search::default();
        search.configure_with_mode(".".into(), true, true, &term, 0);
        search.jump_to_edge(false, &term, 0);
        search.navigate(LIMIT as isize - 1, &term, 0);
        let first = search.matches[search.selected.unwrap()].position();
        search.navigate(1, &term, 0);
        let second = search.matches[search.selected.unwrap()].position();
        assert_eq!(second.point, first.point);
        assert_eq!(second.ordinal, 1);
        search.navigate(-1, &term, 0);
        assert_eq!(search.matches[search.selected.unwrap()].position(), first);
    }

    #[test]
    fn newest_list_verifies_the_original_selection_while_opening() {
        let mut term = screen(88, 4, &format!("{}\r\nX original\r\n", "x".repeat(LIMIT)));
        let mut search = Search::default();
        search.configure("x".into(), false, &term, 0);
        search.jump_to_edge(true, &term, 0);
        let page = search.find_page().unwrap();
        assert!(!page.is_middle());
        let origin = Arc::new(());
        let query = PaneSearchQuery::from("x")
            .with_newest_first(page.newest_first)
            .with_find_page(Some(page));
        term.advance_bytes("unrelated\r\n");
        let current = PaneSearchPreview::scan(&term, &origin, query.clone(), || false);
        assert_eq!(current.first.unwrap().0, "X original");
        term.advance_bytes("X arrived while opening\r\n");
        let shifted = PaneSearchPreview::scan(&term, &origin, query, || false);
        assert!(shifted.updating && shifted.first.is_none());
    }

    #[test]
    fn middle_list_context_and_reveal_keep_the_match_in_both_directions() {
        let side = "hit ".repeat(40) + "\r\n";
        let lines = side.repeat(LIMIT / 40);
        let origin = Arc::new(());
        for regex in [false, true] {
            for newest in [false, true] {
                let mut term = screen(88, 4, &format!("{lines}HIT middle\r\n{lines}"));
                let mut search = Search::default();
                search.configure_with_mode("hit".into(), false, regex, &term, 0);
                search.jump_to_edge(newest, &term, 0);
                search.navigate(
                    if newest {
                        -(LIMIT as isize)
                    } else {
                        LIMIT as isize
                    },
                    &term,
                    0,
                );
                selected(&search, "HIT");
                let page = search.find_page().unwrap();
                let query = PaneSearchQuery::new("hit".into(), false, regex)
                    .unwrap()
                    .with_newest_first(newest)
                    .with_find_page(Some(page));
                let scan = PaneSearchPreview::scan(&term, &origin, query.clone(), || false);
                assert!(scan.truncated && !scan.updating);
                let (_, anchor) = scan.first.unwrap();
                let (_, middle) = anchor
                    .clone()
                    .preview_page(&term, &origin, 0, 3, || false)
                    .unwrap()
                    .remove(0);
                assert_eq!(
                    middle.context_lines(&term, &origin, 0, || false).unwrap()[0].text,
                    "HIT middle"
                );
                let (mut restored, _) = middle
                    .prepare_reveal(&term, &origin, "hit".into(), 0, || false)
                    .unwrap();
                selected(&restored, "HIT");
                assert_eq!(restored.find_page(), Some(page));
                assert!(
                    anchor
                        .clone()
                        .preview_page(&term, &origin, 1, 3, || true)
                        .is_none()
                );
                term.advance_bytes("update\r\n");
                let updated = PaneSearchPreview::scan(&term, &origin, query.clone(), || false);
                assert!(updated.first.is_some() && !updated.updating);
                assert!(
                    anchor
                        .prepare_reveal(&term, &origin, "hit".into(), 0, || false)
                        .is_some()
                );
                restored.refresh(&term, 0);
                selected(&restored, "HIT");
                restored.configure("middle".into(), true, &term, 0);
                assert!(restored.boundary.is_none());
                term.advance_bytes("\x1b[3J");
                let stale = PaneSearchPreview::scan(&term, &origin, query, || false);
                assert!(stale.updating && stale.first.is_none());
            }
        }
    }
}
