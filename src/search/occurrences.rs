//! An occurrence search belongs to the copy cursor. It never changes the
//! pane's Find query, regex options, history, highlights or selected hit.
use super::{LineTarget, Point, Position, Search, Terminal};
use crate::{
    copy_mode::{ScreenId, WordAction, WordTarget},
    interaction::FindSelection,
};
use std::sync::Arc;

#[derive(Clone)]
pub struct CopyMatch {
    pub(crate) hit: LineTarget,
    // A step rechecks the destination on the worker. Use that revision,
    // not the time of the initial search, when the UI receives the result.
    checked: Option<(isize, usize)>,
    // None borrows the pane's closed Find scan. Crossing its edge creates a
    // private window so the pane's query and selected result never change.
    scan: Option<Arc<Search>>,
    // One identity per independent * or # search, shared across its pages.
    // None denotes the pane's original Find session.
    private: Option<Arc<()>>,
    resume: Option<Position>,
}

impl std::fmt::Debug for CopyMatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.hit.fmt(f)
    }
}

impl From<LineTarget> for CopyMatch {
    fn from(hit: LineTarget) -> Self {
        Self {
            hit,
            scan: None,
            private: None,
            resume: None,
            checked: None,
        }
    }
}

impl CopyMatch {
    fn step(
        mut self,
        find: &Search,
        term: &Terminal,
        direction: isize,
        cancelled: &impl Fn() -> bool,
    ) -> Option<Self> {
        let source = self.scan.as_deref().unwrap_or(find);
        let hit = self.hit;
        if self.resume.is_none()
            && (!hit.truncated
                || hit
                    .index
                    .checked_add_signed(direction)
                    .is_some_and(|i| i < hit.total))
        {
            self.hit = source.step_copy_match(term, hit, direction)?;
            return Some(self);
        }
        // A new window needs a fresh scan. Never silently join a selection
        // from a frozen Find result to later output or another screen.
        if (self.resume.is_none() && source.target_at(hit.index)? != hit)
            || !source.same_scan(hit)
            || source.open
            || source.query.is_empty()
            || source.match_seqno != term.current_seqno()
            || source.match_row_epoch != term.screen().row_epoch()
            || source.alternate != term.is_alt_screen_active()
            || cancelled()
        {
            return None;
        }
        let forward = direction > 0;
        let (cut, to_next) = if let Some(position) = self.resume.take() {
            // The jump points into a retired page. Seek from the recorded
            // cell rather than using its index in the currently cached page.
            (Some(position), 1)
        } else {
            (
                source.next_boundary(forward),
                if forward {
                    hit.total - hit.index
                } else {
                    hit.index + 1
                },
            )
        };
        let remaining = direction - direction.signum() * to_next as isize;
        let mut page = Search {
            query: source.query.clone(),
            sensitive: source.sensitive,
            regex: source.regex,
            whole_word: source.whole_word,
            compiled: source.compiled.clone(),
            alternate: source.alternate,
            ..Search::default()
        };
        let first = page.load_page(term, forward, cut, cancelled)?;
        let index = page.step_index(first, remaining, term, cancelled)?;
        self.hit = page.target_at(index)?;
        self.scan = Some(Arc::new(page));
        Some(self)
    }

    /// Keep one match index for the trail. Different literal searches lose
    /// their query and matches. Stops on older pages of this same search
    /// keep just their coordinates and a reference to the shared query.
    pub(crate) fn retain_for(&mut self, active: &Self) -> bool {
        if let Some(id) = &self.private
            && !active
                .private
                .as_ref()
                .is_some_and(|next| Arc::ptr_eq(id, next))
        {
            return false;
        }
        let Some(old) = &self.scan else {
            return true;
        };
        if active
            .scan
            .as_ref()
            .is_some_and(|next| Arc::ptr_eq(old, next))
        {
            return true;
        }
        if self.resume.is_none() {
            let Some(hit) = old.matches.get(self.hit.index) else {
                return false;
            };
            self.resume = Some(hit.position());
        }
        self.scan = if self.private.is_some() {
            active.scan.clone()
        } else {
            None
        };
        true
    }

    fn checked(mut self, term: &Terminal) -> Self {
        self.checked = Some((
            term.screen().visible_row_to_stable_row(0),
            term.current_seqno(),
        ));
        self
    }

    pub(crate) fn current(&self, frame: &crate::terminal::Snapshot) -> bool {
        let (top, seqno) = self.checked.unwrap_or((
            frame.first_stable_row + frame.scroll_offset as isize,
            frame.seqno,
        ));
        frame.rows_current(self.hit.start.row, self.hit.end.row, top, seqno)
    }
}

#[derive(Debug)]
pub enum CopyLookup {
    Step(CopyMatch),
    Selection(FindSelection),
    Word {
        cursor: Point,
        seqno: usize,
        delimiters: String,
    },
}

impl CopyLookup {
    pub(crate) fn resolve(
        self,
        find: &Search,
        term: &Terminal,
        generation: u64,
        screen: ScreenId,
        direction: isize,
        cancelled: impl Fn() -> bool,
    ) -> Result<CopyMatch, &'static str> {
        const STALE: &str = "Terminal changed · Try again";
        if !screen.matches(term, generation)
            || term.synchronized_output()
            || find.open
            || cancelled()
        {
            return Err(STALE);
        }
        let selection = match self {
            Self::Step(current) => {
                let message = if current.private.is_none() {
                    "Match unavailable · Reopen Find to refresh"
                } else {
                    "Match unavailable · Press * to search again"
                };
                return current
                    .step(find, term, direction, &cancelled)
                    .map(|hit| hit.checked(term))
                    .ok_or(message);
            }
            Self::Selection(selection) => selection,
            Self::Word {
                cursor,
                seqno,
                delimiters,
            } => {
                let Some(WordTarget::Select { start, end }) =
                    WordAction::Select.resolve(term, generation, screen, cursor, 1, &delimiters)
                else {
                    return Err("Move to a word or select text first");
                };
                FindSelection::word(screen, seqno, term.screen().physical_cols, start, end)
                    .ok_or("Select a shorter word")?
            }
        };
        let query = selection
            .read(term, generation)
            .filter(|s| !s.trim().is_empty())
            .ok_or("Select visible text on one logical line, up to 4 KiB")?;
        let start = selection.first_cell(term).ok_or(STALE)?;
        let mut scan = Search {
            query,
            sensitive: true,
            alternate: term.is_alt_screen_active(),
            match_row_epoch: term.screen().row_epoch(),
            ..Search::default()
        };
        scan.collect_matches(term, &cancelled);
        // Only a paged private search needs the bounded needle again.
        if !scan.truncated {
            scan.query = String::new();
        }
        if cancelled() {
            return Err(STALE);
        }
        let hits = &scan.matches;
        // The literal scanner retains non-overlapping hits. An arbitrary
        // selection need not itself be one of them.
        let before = hits.partition_point(|m| m.start() < start);
        let at_source = hits.get(before).is_some_and(|m| m.start() == start);
        if hits.len() <= usize::from(at_source) {
            return Err("No other occurrence");
        }
        let index = if scan.truncated && before == hits.len() {
            // Seek straight to the cursor, even for an arbitrary selection
            // outside both retained ends of a very long log.
            let first = scan
                .load_page(
                    term,
                    direction > 0,
                    Some(Position {
                        point: start,
                        ordinal: 0,
                    }),
                    &cancelled,
                )
                .ok_or(STALE)?;
            scan.step_index(first, direction - direction.signum(), term, &cancelled)
                .ok_or(STALE)?
        } else {
            let step = direction - isize::from(direction > 0 && !at_source);
            scan.step_index(before % hits.len(), step, term, &cancelled)
                .ok_or(STALE)?
        };
        Ok(CopyMatch {
            hit: scan.target_at(index).ok_or(STALE)?,
            checked: None,
            scan: Some(Arc::new(scan)),
            private: Some(Arc::new(())),
            resume: None,
        }
        .checked(term))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{LIMIT, tests::screen};
    use crate::terminal::Snapshot;

    fn at(index: usize) -> Point {
        Point {
            row: (index / 100) as isize,
            col: index % 100,
        }
    }

    #[test]
    fn copy_selection_steps_over_both_edges_and_leaves_find_untouched() {
        let term = screen(100, 4, &"x".repeat(2 * LIMIT + 1));
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        for regex in [false, true] {
            let mut find = Search::default();
            find.configure_with_mode("x".into(), true, regex, &term, 0);
            let source = find.line_target(&term).unwrap();
            assert_eq!(source.start, at(LIMIT - 1));
            find.open = false;
            let mut current = CopyMatch::from(source);
            for (step, index) in [
                (1, LIMIT),
                (-1, LIMIT - 1),
                (2, LIMIT + 1),
                (LIMIT as isize, 0),
                (-1, 2 * LIMIT),
                (1, 0),
            ] {
                current = CopyLookup::Step(current)
                    .resolve(&find, &term, 0, (&frame).into(), step, || false)
                    .unwrap();
                assert_eq!(current.hit.start, at(index));
                assert_eq!(current.hit.start, current.hit.end);
                assert!(current.scan.as_ref().unwrap().matches.len() <= LIMIT);
            }
            assert_eq!(find.selected, Some(source.index));
            assert_eq!(find.target_at(source.index), Some(source));
            assert!(!find.open);
        }
    }

    #[test]
    fn private_literal_search_can_start_in_the_middle_or_at_either_end() {
        let term = screen(100, 4, &"x".repeat(2 * LIMIT + 1));
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let screen = ScreenId::from(&frame);
        let mut find = Search::default();
        find.configure("unrelated".into(), true, &term, 0);
        find.open = false;
        for (index, step, expected) in [
            (LIMIT, 1, LIMIT + 1),
            (LIMIT, -1, LIMIT - 1),
            (LIMIT, 3, LIMIT + 3),
            (2 * LIMIT, 1, 0),
            (0, -1, 2 * LIMIT),
        ] {
            let point = at(index);
            let source =
                FindSelection::word(screen, frame.seqno, frame.cols, point, point).unwrap();
            let hit = CopyLookup::Selection(source)
                .resolve(&find, &term, 0, screen, step, || false)
                .unwrap();
            assert_eq!(hit.hit.start, at(expected));
            let back = CopyLookup::Step(hit)
                .resolve(&find, &term, 0, screen, -step, || false)
                .unwrap();
            assert_eq!(back.hit.start, point);
        }
        assert_eq!(find.query, "unrelated");
        assert!(find.matches.is_empty());
    }

    #[test]
    fn jumps_keep_the_same_search_but_release_pages_and_reject_a_different_search() {
        let mut term = screen(100, 4, &"x".repeat(2 * LIMIT + 1));
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let id = ScreenId::from(&frame);
        let find = Search::default();
        let start = at(LIMIT - 2);
        let first = || {
            CopyLookup::Selection(
                FindSelection::word(id, frame.seqno, frame.cols, start, start).unwrap(),
            )
            .resolve(&find, &term, 0, id, 1, || false)
            .unwrap()
        };
        let mut retired = first();
        assert_eq!(retired.hit.start, at(LIMIT - 1));
        let weak = Arc::downgrade(retired.scan.as_ref().unwrap());
        let active = CopyLookup::Step(retired.clone())
            .resolve(&find, &term, 0, id, 1, || false)
            .unwrap();
        assert_eq!(active.hit.start, at(LIMIT));
        assert!(retired.retain_for(&active));
        assert!(weak.upgrade().is_none());
        assert!(Arc::ptr_eq(
            retired.scan.as_ref().unwrap(),
            active.scan.as_ref().unwrap()
        ));
        assert!(active.scan.as_ref().unwrap().match_rows.is_empty());
        let resumed = CopyLookup::Step(retired.clone())
            .resolve(&find, &term, 0, id, 2, || false)
            .unwrap();
        assert_eq!(resumed.hit.start, at(LIMIT + 1));
        assert!(retired.retain_for(&resumed));
        let back = CopyLookup::Step(retired.clone())
            .resolve(&find, &term, 0, id, -1, || false)
            .unwrap();
        assert_eq!(back.hit.start, at(LIMIT - 2));
        assert!(!retired.retain_for(&first()));
        term.advance_bytes("\r\nadded");
        assert!(
            CopyLookup::Step(retired)
                .resolve(&find, &term, 0, id, 1, || false)
                .is_err()
        );
    }

    #[test]
    fn a_retired_find_jump_seeks_from_the_exact_cell_in_the_original_regex() {
        let term = screen(
            100,
            4,
            &format!("{}Y{}", "x".repeat(LIMIT), "x".repeat(LIMIT)),
        );
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let id = ScreenId::from(&frame);
        let mut find = Search::default();
        find.configure_with_mode("[xy]".into(), false, true, &term, 0);
        let first = CopyMatch::from(find.line_target(&term).unwrap());
        find.open = false;
        let mut middle = CopyLookup::Step(first.clone())
            .resolve(&find, &term, 0, id, 1, || false)
            .unwrap();
        assert_eq!(middle.hit.start, at(LIMIT));
        assert!(middle.retain_for(&first));
        assert!(middle.scan.is_none());
        let back = CopyLookup::Step(middle)
            .resolve(&find, &term, 0, id, -1, || false)
            .unwrap();
        assert_eq!(back.hit.start, first.hit.start);
        assert_eq!(find.selected, Some(first.hit.index));
    }

    #[test]
    fn a_canceled_or_outdated_scan_never_moves_to_another_page() {
        let mut term = screen(100, 4, &"x".repeat(2 * LIMIT + 1));
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let screen = ScreenId::from(&frame);
        let mut find = Search::default();
        find.configure("x".into(), true, &term, 0);
        let source = find.line_target(&term).unwrap();
        find.open = false;
        let step = || CopyLookup::Step(source.into());
        let calls = std::cell::Cell::new(0);
        assert!(
            step()
                .resolve(&find, &term, 0, screen, 1, || {
                    calls.set(calls.get() + 1);
                    calls.get() > 4
                })
                .is_err()
        );
        assert!(calls.get() > 4);
        term.advance_bytes("\r\nnew output");
        assert!(
            step()
                .resolve(&find, &term, 0, screen, 1, || false)
                .is_err()
        );
        assert!(
            step()
                .resolve(&find, &term, 0, screen, -1, || false)
                .is_ok()
        );
        assert_eq!(find.selected, Some(source.index));
    }
}
