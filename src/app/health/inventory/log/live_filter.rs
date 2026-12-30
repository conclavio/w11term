//! Incremental view over the current SSH follow buffer. All positions here
//! are absolute within this follow session, even while the buffer rotates.
use super::*;
use std::collections::VecDeque;

pub(super) struct Filter {
    pattern: regex::Regex,
    first: usize,
    next: usize,
    hits: VecDeque<Hit>,
    pub(super) hide_matches: bool,
    pending: Option<Pending>,
}

impl Filter {
    pub(super) fn cancel_pending(&mut self) {
        self.pending = None;
    }

    fn new(query: &Query) -> anyhow::Result<Self> {
        Ok(Self {
            pattern: query.compile()?,
            first: 0,
            next: 0,
            hits: VecDeque::new(),
            hide_matches: false,
            pending: None,
        })
    }

    fn trim(&mut self, first: usize) {
        self.first = first;
        while self.hits.front().is_some_and(|hit| hit.line < first) {
            self.hits.pop_front();
        }
        self.next = self.next.max(first);
    }

    fn append(&mut self, end: usize, hits: Vec<Hit>) -> bool {
        let previous = self.visible_count();
        self.hits
            .extend(hits.into_iter().filter(|hit| hit.line >= self.next));
        self.next = self.next.max(end);
        previous != self.visible_count()
    }

    pub(super) fn visible_count(&self) -> usize {
        if self.hide_matches {
            // Until a scan completes, new rows are neither hits nor misses.
            self.next - self.first - self.hits.len()
        } else {
            self.hits.len()
        }
    }

    pub(super) fn status(&self) -> String {
        if self.hide_matches {
            let count = self.visible_count();
            return match count {
                0 if self.pending.is_some() => "Filtering live lines…".into(),
                0 => "No live lines left after filtering".into(),
                n if n > PAGE_LINES => {
                    format!("Latest {PAGE_LINES} of {n} · {} hidden", self.hits.len())
                }
                n => format!("{n} shown · {} hidden", self.hits.len()),
            };
        }
        match self.hits.len() {
            0 if self.pending.is_some() => "Filtering live lines…".into(),
            0 => "No matching lines in the live log".into(),
            1 => "1 matching live line".into(),
            n if n > PAGE_LINES => format!("Latest {PAGE_LINES} of {n} matching live lines"),
            n => format!("{n} matching live lines"),
        }
    }

    pub(super) fn last_visible(&self) -> Option<usize> {
        if self.hide_matches {
            self.misses().next()
        } else {
            self.hits.back().map(|hit| hit.line)
        }
    }

    // Snapshot-relative offsets for the entire visible set, including
    // older pages. Never infer misses in an unfinished scan.
    pub(super) fn export_lines(&self) -> Vec<usize> {
        if self.hide_matches {
            let mut lines: Vec<_> = self.misses().map(|line| line - self.first).collect();
            lines.reverse();
            lines
        } else {
            self.hits.iter().map(|hit| hit.line - self.first).collect()
        }
    }

    pub(super) fn focus(&self, absolute: usize) -> Option<Hit> {
        let index = self
            .hits
            .binary_search_by_key(&absolute, |hit| hit.line)
            .ok()?;
        self.hits.get(index).copied()
    }

    fn misses(&self) -> impl Iterator<Item = usize> + '_ {
        let mut hits = self.hits.iter().rev().peekable();
        // Walk gaps in the finished part of the scan. Switching modes
        // never schedules another search or stores a second row index.
        (self.first..self.next)
            .rev()
            .filter(move |&line| hits.next_if(|hit| hit.line == line).is_none())
    }

    fn newest(&self) -> Vec<(usize, Option<Hit>)> {
        if !self.hide_matches {
            return self
                .hits
                .iter()
                .rev()
                .take(PAGE_LINES)
                .map(|hit| (hit.line, Some(*hit)))
                .collect();
        }
        self.misses()
            .take(PAGE_LINES)
            .map(|line| (line, None))
            .collect()
    }

    pub(super) fn rows<'a>(
        &'a self,
        doc: &'a Document,
    ) -> impl Iterator<Item = (usize, Cow<'a, str>)> {
        self.newest()
            .into_iter()
            .rev()
            .filter_map(move |(number, focus)| {
                let line = doc.line(number.checked_sub(doc.snapshot.first)?)?;
                Some((number, display_line(doc.timestamps.for_line(line), focus)))
            })
    }
}

impl Document {
    pub(super) fn live_filter(&self) -> Option<&Filter> {
        self.follow.as_ref()?.filter.as_deref()
    }

    pub(super) fn toggle_live_filter(
        &mut self,
        ticket: Arc<()>,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(follow) = &mut self.follow else {
            return;
        };
        if !Arc::ptr_eq(&ticket, &follow.query_ticket) {
            return;
        }
        follow.query_ticket = Arc::new(());
        self.error = None;
        if follow.filter.take().is_none() {
            match Filter::new(&self.query) {
                Ok(filter) => follow.filter = Some(Box::new(filter)),
                Err(error) => {
                    self.error = Some(format!("Invalid log search. {error}"));
                    return;
                }
            }
        }
        self.scroll_to_end = follow.filter.is_none();
        self.page_view.take();
        self.scan_live_tail(ctx);
    }

    pub(super) fn scan_live_tail(&mut self, ctx: &ComponentContext<TerminalApp>) {
        // Before the first publish the viewer can still hold a previous
        // capture (or a previous follow with a different line counter).
        let Some(follow) = &mut self.follow else {
            return;
        };
        let Some(filter) = follow.filter.as_mut().filter(|_| follow.received) else {
            return;
        };
        let first = self.snapshot.first;
        let end = first + self.snapshot.len();
        let before = filter.visible_count();
        filter.trim(first);
        if before != filter.visible_count() {
            self.page_view.take();
        }
        // Coalesce ticks while a scan is in flight. Completion immediately
        // picks up any lines still resident in the newest snapshot.
        if filter.pending.is_some() || filter.next >= end {
            return;
        }
        let Lines::InMemory(lines) = &self.snapshot.lines else {
            return;
        };
        let lines = lines.clone();
        let start = filter.next;
        let pattern = filter.pattern.clone();
        let timestamps = self.timestamps;
        let visit = self.visit.clone();
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        filter.pending = Some(Pending {
            ticket: ticket.clone(),
            cancel: cancel.clone(),
        });
        let rejected = message(super::super::Action::Document(
            visit.clone(),
            Action::Filtered(ticket.clone(), None),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let hits = scan(
                    &lines[start - first..],
                    start,
                    &pattern,
                    timestamps,
                    &cancel,
                );
                message(super::super::Action::Document(
                    visit,
                    Action::Filtered(ticket, Some((end, hits))),
                ))
            },
            rejected,
        );
    }

    pub(super) fn finish_live_filter(
        &mut self,
        ticket: Arc<()>,
        result: Option<(usize, Vec<Hit>)>,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(follow) = &mut self.follow else {
            return;
        };
        let Some(filter) = &mut follow.filter else {
            return;
        };
        if !filter
            .pending
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(&job.ticket, &ticket))
        {
            return;
        }
        filter.pending = None;
        let Some((end, hits)) = result else {
            follow.filter = None;
            self.error = Some("Log filter worker is unavailable".into());
            self.page_view.take();
            self.scroll_to_end = true;
            return;
        };
        if filter.append(end, hits) {
            self.page_view.take();
            self.scroll_to_end = true;
        }
        self.scan_live_tail(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_panes_cancels_only_the_unfinished_part_of_a_live_search() {
        let mut filter = Filter::new(&Query {
            text: "test".into(),
            ..Default::default()
        })
        .unwrap();
        filter.append(10, vec![Hit::at_line(8)]);
        let cancel = TransferCancel::default();
        filter.pending = Some(Pending {
            ticket: Arc::new(()),
            cancel: cancel.clone(),
        });
        filter.cancel_pending();
        assert!(cancel.is_cancelled() && filter.pending.is_none());
        assert_eq!(filter.next, 10);
        assert_eq!(filter.export_lines(), [8]);
    }

    #[test]
    fn drops_expired_and_late_results_and_never_rewinds_the_scan() {
        let mut filter = Filter::new(&Query {
            text: "x".into(),
            ..Default::default()
        })
        .unwrap();
        let hits = |lines: &[usize]| lines.iter().map(|&line| Hit { line, byte: 0 }).collect();
        filter.trim(50);
        assert!(filter.append(55, hits(&[50, 51, 54])));
        filter.trim(54);
        assert_eq!(filter.next, 55);
        assert_eq!(filter.hits.len(), 1);
        filter.trim(57);
        assert!(filter.append(59, hits(&[55, 56, 58])));
        assert_eq!(filter.hits.len(), 1);
        assert_eq!(filter.hits[0].line, 58);
        filter.trim(100);
        assert!(!filter.append(62, hits(&[61])));
        assert_eq!(filter.next, 100);
        assert!(filter.hits.is_empty());
    }

    #[test]
    fn hiding_matches_only_reveals_scanned_gaps_that_are_still_retained() {
        let mut filter = Filter::new(&Query {
            text: "probe".into(),
            ..Default::default()
        })
        .unwrap();
        filter.hide_matches = true;
        filter.trim(50);
        assert!(!filter.append(52, vec![Hit::at_line(50), Hit::at_line(51)]));
        assert_eq!(filter.visible_count(), 0);
        assert!(filter.newest().is_empty());
        assert!(filter.append(56, vec![Hit::at_line(53), Hit::at_line(55)]));
        assert_eq!(filter.newest(), [(54, None), (52, None)]);
        assert_eq!(filter.export_lines(), [2, 4]);
        assert_eq!(filter.last_visible(), Some(54));
        assert_eq!(filter.focus(54), None);
        assert_eq!(filter.focus(53), Some(Hit::at_line(53)));
        filter.trim(53);
        assert_eq!(filter.visible_count(), 1);
        assert_eq!(filter.newest(), [(54, None)]);
        assert_eq!(filter.export_lines(), [1]);
        filter.trim(100);
        assert!(!filter.append(60, vec![Hit::at_line(57)]));
        assert!(filter.newest().is_empty());
        assert_eq!(filter.last_visible(), None);
        assert_eq!(filter.focus(53), None);
        assert!(filter.append(200, vec![]));
        assert_eq!(filter.visible_count(), 100);
        assert_eq!(filter.export_lines(), (0..100).collect::<Vec<_>>());
        assert_eq!(filter.newest().len(), PAGE_LINES);
        assert_eq!(filter.newest()[0], (199, None));
        filter.hide_matches = false;
        assert!(filter.newest().is_empty());
    }

    #[test]
    fn sparse_preview_keeps_source_numbers_and_long_unicode_context() {
        let data = format!(
            "{}{} error 42",
            "ERROR 1\nnoise\n".repeat(PAGE_LINES),
            "雪".repeat(DISPLAY_COLUMNS + 20)
        );
        let mut doc = Document::new(Snapshot::new(&data));
        doc.snapshot.first = 73;
        let mut filter = Filter::new(&Query {
            text: r"error \d+$".into(),
            regex: true,
            match_case: false,
            whole_word: false,
        })
        .unwrap();
        let Lines::InMemory(lines) = &doc.snapshot.lines else {
            unreachable!()
        };
        let hits = scan(
            lines,
            73,
            &filter.pattern,
            doc.timestamps,
            &TransferCancel::default(),
        );
        filter.trim(73);
        filter.append(73 + lines.len(), hits);
        assert_eq!(filter.hits.len(), PAGE_LINES + 1);
        assert_eq!(
            filter.export_lines(),
            (0..=PAGE_LINES * 2).step_by(2).collect::<Vec<_>>()
        );
        let latest = filter.last_visible().unwrap();
        assert_eq!(latest, 73 + 2 * PAGE_LINES);
        assert!(filter.focus(latest).unwrap().byte > DISPLAY_COLUMNS);
        let rows: Vec<_> = filter.rows(&doc).collect();
        assert_eq!(rows.len(), PAGE_LINES);
        assert_eq!(rows.first().unwrap().0, 75);
        let (line, text) = rows.last().unwrap();
        assert_eq!(*line, 73 + 2 * PAGE_LINES);
        assert!(text.starts_with('…') && text.ends_with("error 42"));
        assert_eq!(doc.line(1), Some("noise"));
    }
}
