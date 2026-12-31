//! An occurrence search belongs to the copy cursor. It never changes the
//! pane's Find query, regex options, history, highlights or selected hit.
use super::{LineTarget, Point, Search, Terminal};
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
    // None uses the original Find scan on the worker.
    scan: Option<Arc<Search>>,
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
            checked: None,
        }
    }
}

impl CopyMatch {
    /// Pane Find entries have no private index. Independent searches retain
    /// their selection but release their match index when superseded.
    pub(crate) fn compatible_with(&self, active: &Self) -> bool {
        self.scan.as_ref().is_none_or(|old| {
            active
                .scan
                .as_ref()
                .is_some_and(|scan| Arc::ptr_eq(scan, old))
        })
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
        if !screen.matches(term, generation) || term.synchronized_output() || find.open {
            return Err(STALE);
        }
        let selection = match self {
            Self::Step(mut current) => {
                current.hit = current
                    .scan
                    .as_deref()
                    .unwrap_or(find)
                    .step_copy_match(term, current.hit, direction)
                    .ok_or(if current.scan.is_some() {
                        "Match unavailable · Press * to search again"
                    } else {
                        "Match unavailable · Reopen Find to refresh"
                    })?;
                return Ok(current.checked(term));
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
        // Retain only coordinates. The text is never used again.
        scan.query = String::new();
        if cancelled() {
            return Err(STALE);
        }
        let hits = &scan.matches;
        // The literal scanner retains non-overlapping hits. An arbitrary
        // selection need not itself be one of them.
        let before = hits.partition_point(|m| m.start() < start);
        if scan.truncated && before == hits.len() {
            return Err("Outside the first 10,000 matches · Use Find");
        }
        let at_source = hits.get(before).is_some_and(|m| m.start() == start);
        if hits.len() <= usize::from(at_source) {
            return Err("No other occurrence");
        }
        let base = before as isize - isize::from(direction > 0 && !at_source);
        let index = (base + direction).rem_euclid(hits.len() as isize) as usize;
        Ok(CopyMatch {
            hit: scan.target_at(index).ok_or(STALE)?,
            checked: None,
            scan: Some(Arc::new(scan)),
        }
        .checked(term))
    }
}
