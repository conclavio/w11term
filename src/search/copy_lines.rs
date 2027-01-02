use super::{Cell, Point, Search, Terminal, ValueSet};
use crate::interaction::{TextShape, TextVisibility, plain_text};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineRequest {
    CopyCurrent,
    CopyAll,
    SaveAll,
    CopyValues(ValueSet),
    SaveValues(ValueSet),
    PinAll,
    CompareAll,
    ReviewCurrent,
    ReviewAll,
}

// The app verifies pane, connection and Find edit epoch. The worker verifies
// the highlighted cell and the exact terminal state from the displayed scan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LineTarget {
    seqno: usize,
    row_epoch: u64,
    alternate: bool,
    pub(crate) truncated: bool,
    pub(crate) index: usize,
    pub(crate) total: usize,
    pub(crate) start: Point,
    pub(crate) end: Point,
}

pub(super) const STALE: &str = "Results changed. Try again.";
pub(super) const PARTIAL: &str = "Regex skipped long lines. Use a literal search to include them.";

impl Search {
    pub(super) fn same_scan(&self, hit: LineTarget) -> bool {
        hit.seqno == self.match_seqno
            && hit.row_epoch == self.match_row_epoch
            && hit.alternate == self.alternate
    }

    // An unrelated append is fine while a pane-list request is debounced.
    // Reject a shifted occurrence or a rewrite, even of identical text.
    pub(super) fn retains_selection(&self, term: &Terminal, expected: LineTarget) -> bool {
        let Some(mut actual) = self.target_at(expected.index) else {
            return false;
        };
        actual.seqno = expected.seqno;
        actual == expected
            // A middle window can retain the very same first hit after
            // its predecessor rolls off. Its previous page is now gone.
            && self.boundary.is_none_or(|cut| {
                cut.logical_line(term).is_some_and(|rows| {
                    term.screen().physical_lines().skip(rows.start).take(rows.len())
                        .all(|line| line.current_seqno() <= expected.seqno)
                })
            })
            && super::panes::hit_rows(term, &self.matches[expected.index])
                .is_some_and(|mut rows| rows.all(|line| line.current_seqno() <= expected.seqno))
    }

    /// Recheck the selected occurrence against the same screen the worker
    /// searched before mapping it to the immutable command output.
    pub(crate) fn command_output_range(
        &self,
        term: &Terminal,
        target: LineTarget,
        id: u64,
    ) -> Option<std::ops::Range<usize>> {
        if target.alternate || self.line_target(term) != Some(target) {
            return None;
        }
        let original = term
            .command_history()
            .iter()
            .find(|entry| entry.id == id)?
            .output
            .as_ref()
            .ok()?;
        term.screen().command_output_range(
            id,
            original,
            (target.start.row, target.start.col),
            (target.end.row, target.end.col),
        )
    }

    pub(super) fn line_target(&self, term: &Terminal) -> Option<LineTarget> {
        if !self.open
            || term.synchronized_output()
            || self.match_seqno != term.current_seqno()
            || self.match_row_epoch != term.screen().row_epoch()
            || self.alternate != term.is_alt_screen_active()
        {
            return None;
        }
        self.target_at(self.selected?)
    }

    pub(super) fn target_at(&self, index: usize) -> Option<LineTarget> {
        let hit = self.matches.get(index)?;
        // The highlight stores exclusive right edges. Copy mode uses an
        // inclusive endpoint, even when the match ends on a different row.
        let &(last, right) = hit.spans.last()?;
        Some(LineTarget {
            seqno: self.match_seqno,
            row_epoch: self.match_row_epoch,
            alternate: self.alternate,
            index,
            total: self.matches.len(),
            truncated: self.truncated,
            start: hit.start(),
            end: Point {
                row: last.row,
                col: right.checked_sub(1)?,
            },
        })
    }

    /// SearchClose hides Find but keeps its bounded, ordered scan on this
    /// worker. Only read that scan. Never change Find's own selected index.
    pub(crate) fn step_copy_match(
        &self,
        term: &Terminal,
        from: LineTarget,
        direction: isize,
    ) -> Option<LineTarget> {
        if self.open
            || term.synchronized_output()
            || self.alternate != term.is_alt_screen_active()
            || self.match_row_epoch != term.screen().row_epoch()
            || self.target_at(from.index)? != from
            || (from.truncated
                && from
                    .index
                    .checked_add_signed(direction)
                    .is_none_or(|i| i >= from.total))
        {
            return None;
        }
        let count = self.matches.len() as isize;
        let index = (from.index as isize + direction.rem_euclid(count)).rem_euclid(count) as usize;
        let hit = &self.matches[index];
        // Later output elsewhere on the screen is fine. Never reuse a
        // destination that scrolled out of retention or has been rewritten.
        if super::panes::hit_rows(term, hit)?.any(|line| line.current_seqno() > from.seqno) {
            return None;
        }
        self.target_at(index)
    }

    // Visit hits in screen order, with exclusive right edges. Navigation's
    // 10,000-hit window must never truncate a clipboard or file export.
    pub(super) fn visit_hits(
        &self,
        term: &Terminal,
        cancelled: &impl Fn() -> bool,
        mut visit: impl FnMut(Point, Point) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if self.incomplete {
            return Err(PARTIAL);
        }
        if !self.truncated {
            for hit in &self.matches {
                if cancelled() {
                    return Err(STALE);
                }
                let &(last, right) = hit.spans.last().ok_or(STALE)?;
                visit(
                    hit.start(),
                    Point {
                        row: last.row,
                        col: right,
                    },
                )?;
            }
            return Ok(());
        }
        let rows = 0..term.screen().scrollback_rows();
        let mut result = Ok(());
        let mut emit = |first: &Cell, last: &Cell| {
            result = visit(
                first.point,
                Point {
                    row: last.point.row,
                    col: last.point.col + last.width,
                },
            );
            result.is_ok()
        };
        let stopped = if let Some(pattern) = &self.compiled {
            let (stopped, skipped) = super::scan_regex(term, rows, pattern, cancelled, |cells| {
                cells
                    .first()
                    .zip(cells.last())
                    .is_some_and(|(a, b)| emit(a, b))
            });
            if skipped {
                return Err(PARTIAL);
            }
            stopped
        } else {
            super::literal::scan(
                term,
                rows,
                &self.query,
                self.sensitive,
                self.whole_word,
                cancelled,
                |mut cells| {
                    cells
                        .next()
                        .is_some_and(|first| emit(first, cells.next_back().unwrap_or(first)))
                },
            )
        };
        result?;
        if stopped || cancelled() {
            return Err(STALE);
        }
        Ok(())
    }

    pub(crate) fn matching_lines(
        &self,
        term: &Terminal,
        target: LineTarget,
        request: LineRequest,
        with_context: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<String, &'static str> {
        if self.line_target(term) != Some(target) || cancelled() {
            return Err(STALE);
        }
        let (limit, error) = match request {
            LineRequest::CopyValues(set) => {
                return set.extract(
                    self,
                    term,
                    &cancelled,
                    crate::clipboard::MAX_TEXT,
                    "Matches exceed 1 MiB. Save them to a file instead.",
                );
            }
            LineRequest::SaveValues(set) => {
                return set.extract(
                    self,
                    term,
                    &cancelled,
                    crate::terminal::TEXT_EXPORT_LIMIT,
                    "Matches exceed the 32 MiB file limit",
                );
            }
            LineRequest::SaveAll => (
                crate::terminal::TEXT_EXPORT_LIMIT,
                "Matching lines exceed the 32 MiB file limit",
            ),
            LineRequest::PinAll | LineRequest::CompareAll => (
                crate::sftp::TEXT_PREVIEW_MAX_BYTES,
                "Matching lines exceed the 256 KiB comparison limit. Narrow the search.",
            ),
            LineRequest::ReviewCurrent | LineRequest::ReviewAll => (
                crate::openrouter::HARD_INPUT,
                "Matching lines exceed 1 MiB. Narrow the search before reviewing.",
            ),
            LineRequest::CopyCurrent | LineRequest::CopyAll => (
                crate::clipboard::MAX_TEXT,
                "Matching lines exceed 1 MiB. Save them to a file instead.",
            ),
        };
        let screen = term.screen();
        let cols = screen.physical_cols;
        let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
        let mut collect = |point: Point| {
            let Some(at) = screen.stable_row_to_phys(point.row) else {
                return false;
            };
            // The scanners and the retained matches both follow screen order.
            if ranges.last().is_some_and(|last| at < last.end) {
                return true;
            }
            let range = super::context::logical_line(term, at);
            if let Some(last) = ranges.last_mut().filter(|last| last.end == range.start) {
                last.end = range.end;
            } else {
                ranges.push(range);
            }
            true
        };
        if matches!(
            request,
            LineRequest::CopyCurrent | LineRequest::ReviewCurrent
        ) {
            if !collect(target.start) {
                return Err(STALE);
            }
        } else {
            self.visit_hits(term, &cancelled, |start, _| {
                collect(start).then_some(()).ok_or(STALE)
            })?;
        }
        if cancelled() {
            return Err(STALE);
        }
        // Resolve full logical lines before adding neighbors. A match that falls
        // inside another match's context must still extend its own window.
        if with_context {
            for range in &mut ranges {
                if cancelled() {
                    return Err(STALE);
                }
                for _ in 0..2 {
                    if range.start > 0 {
                        range.start = super::context::logical_line(term, range.start - 1).start;
                    }
                    if range.end < screen.scrollback_rows() {
                        range.end = super::context::logical_line(term, range.end).end;
                    }
                }
            }
            // In screen order these ranges can overlap or touch. Keep each
            // source line once, even when several hits share a neighborhood.
            ranges.dedup_by(|next, previous| {
                if next.start > previous.end {
                    return false;
                }
                previous.end = previous.end.max(next.end);
                true
            });
        }
        let read = |ranges: &[std::ops::Range<usize>], remaining| {
            let rows = ranges
                .iter()
                .flat_map(|range| screen.physical_lines().skip(range.start).take(range.len()));
            plain_text(
                rows.take_while(|_| !cancelled())
                    .map(|line| (line, 0..cols)),
                cols,
                TextShape::Linear,
                TextVisibility::Visible,
                remaining,
                error,
            )
        };
        let text = if with_context && ranges.len() > 1 {
            const GAP: &str = "\r\n--\r\n";
            let mut output = read(&ranges[..1], limit)?;
            for range in &ranges[1..] {
                if cancelled() {
                    return Err(STALE);
                }
                let remaining = (limit - output.len()).checked_sub(GAP.len()).ok_or(error)?;
                let block = read(std::slice::from_ref(range), remaining)?;
                output.push_str(GAP);
                output.push_str(&block);
            }
            output
        } else {
            read(&ranges, limit)?
        };
        if cancelled() {
            return Err(STALE);
        }
        if text.is_empty() {
            return Err("No visible text on matching lines");
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{LIMIT, MAX_REGEX_LINE_BYTES, tests::screen};

    #[test]
    fn command_output_range_tracks_the_selected_occurrence_and_rejects_overwrites() {
        let mut term = screen(24, 3, "$ \x1b]133;C\x07hit old hit\x1b]133;D;0\x07> ");
        let mut search = Search::default();
        search.configure("hit".into(), true, &term, 0);
        let first = search.line_target(&term).unwrap();
        assert_eq!(search.command_output_range(&term, first, 1), Some(0..3));
        search.navigate(1, &term, 0);
        let second = search.line_target(&term).unwrap();
        assert_eq!(search.command_output_range(&term, first, 1), None);
        assert_eq!(search.command_output_range(&term, second, 1), Some(8..11));
        assert_eq!(search.command_output_range(&term, second, 2), None);

        // Replace "old" without erasing the OSC markers. A substring search
        // would incorrectly link this new middle hit to the frozen output.
        term.advance_bytes("\x1b[1;7Hhit");
        assert_eq!(search.command_output_range(&term, second, 1), None);
        search.refresh(&term, 0);
        search.jump_to_edge(false, &term, 0);
        search.navigate(1, &term, 0);
        let rewritten = search.line_target(&term).unwrap();
        assert_eq!(rewritten.start, Point { row: 0, col: 6 });
        assert_eq!(search.command_output_range(&term, rewritten, 1), None);
    }

    #[test]
    fn command_output_range_counts_masked_bytes_and_crlf_but_not_padding_or_soft_wraps() {
        let term = screen(
            8,
            4,
            concat!(
                "$ \x1b]133;C\x07a   \r\n",
                "x\x1b[8myz\x1b[28m12345abc雪\x1b]133;D;0\x07"
            ),
        );
        let output = term.last_command().unwrap().output.as_ref().unwrap();
        assert_eq!(output, "a\r\nx  12345abc雪");
        let mut search = Search::default();
        search.configure("x  1".into(), true, &term, 0);
        let masked = search.line_target(&term).unwrap();
        assert_eq!(search.command_output_range(&term, masked, 1), Some(3..7));

        search.configure("5abc雪".into(), true, &term, 0);
        let wrapped = search.line_target(&term).unwrap();
        assert_eq!(wrapped.start, Point { row: 1, col: 7 });
        assert_eq!(wrapped.end, Point { row: 2, col: 4 });
        assert_eq!(search.command_output_range(&term, wrapped, 1), Some(10..17));
    }

    #[test]
    fn copy_navigation_checks_destination_rows_without_rescanning_new_output() {
        let mut term = screen(20, 5, "hit1 hit2\r\nhit3\r\nunrelated");
        let mut search = Search::default();
        search.configure_with_mode("hit[0-9]".into(), true, true, &term, 0);
        let first = search.line_target(&term).unwrap();
        assert!(search.step_copy_match(&term, first, 1).is_none());
        search.open = false;
        let second = search.step_copy_match(&term, first, 4).unwrap();
        assert_eq!(second.start, Point { row: 0, col: 5 });
        assert_eq!(search.step_copy_match(&term, second, -4), Some(first));
        let third = search.step_copy_match(&term, first, -1).unwrap();
        assert_eq!(third.index, 2);
        term.advance_bytes("\r\nhit4");
        assert_eq!(search.step_copy_match(&term, third, 1), Some(first));
        assert_eq!(search.selected, Some(first.index));
        term.advance_bytes("\x1b[2;1Hgone");
        assert_eq!(search.step_copy_match(&term, first, 1), Some(second));
        assert!(search.step_copy_match(&term, first, 2).is_none());
        term.advance_bytes("\x1b[?1049h");
        assert!(search.step_copy_match(&term, first, 1).is_none());
    }

    #[test]
    fn crossing_a_capped_window_requires_a_new_scan() {
        let term = screen(100, 4, &"x".repeat(LIMIT + 7));
        let mut search = Search::default();
        for newest in [false, true] {
            search.configure("x".into(), true, &term, 0);
            search.jump_to_edge(newest, &term, 0);
            let hit = search.line_target(&term).unwrap();
            assert!(hit.truncated);
            search.open = false;
            let step = if newest { 1 } else { -1 };
            assert!(search.step_copy_match(&term, hit, step).is_none());
        }
    }

    #[test]
    fn context_counts_logical_lines_and_merges_windows_without_leaking_distant_rows() {
        let text = [
            "omit before",
            "long wrapped neighbor",
            "",
            "hit hit",
            "middle",
            "second hit",
            "after",
            "last",
            "omit this",
            "omit too",
            "before",
            "a\x1b[8mhide\x1b[28mb",
            "end hit",
            "雪",
        ]
        .join("\r\n");
        let term = screen(10, 4, &text);
        let mut search = Search::default();
        search.configure("hit".into(), false, &term, 0);
        search.jump_to_edge(false, &term, 0);
        let target = search.line_target(&term).unwrap();
        let read = |request| {
            search
                .matching_lines(&term, target, request, true, || false)
                .unwrap()
        };
        assert_eq!(
            read(LineRequest::CopyCurrent),
            "long wrapped neighbor\r\n\r\nhit hit\r\nmiddle\r\nsecond hit"
        );
        for request in [LineRequest::CopyAll, LineRequest::SaveAll] {
            assert_eq!(
                read(request),
                "long wrapped neighbor\r\n\r\nhit hit\r\nmiddle\r\nsecond hit\r\nafter\r\nlast\r\n--\r\nbefore\r\na    b\r\nend hit\r\n雪"
            );
        }
        assert_eq!(search.line_target(&term), Some(target));
        assert_eq!(
            search
                .matching_lines(&term, target, LineRequest::CopyAll, false, || false)
                .unwrap(),
            "hit hit\r\nsecond hit\r\nend hit"
        );
    }

    #[test]
    fn context_joins_touching_windows_and_keeps_stale_and_cancel_guards() {
        let mut term = screen(12, 3, "hit\r\n1\r\n2\r\n3\r\n4\r\nhit");
        let mut search = Search::default();
        search.configure_with_mode("^hit".into(), true, true, &term, 0);
        let target = search.line_target(&term).unwrap();
        assert_eq!(
            search
                .matching_lines(&term, target, LineRequest::SaveAll, true, || false)
                .unwrap(),
            "hit\r\n1\r\n2\r\n3\r\n4\r\nhit"
        );
        let count = std::cell::Cell::new(0);
        assert_eq!(
            search.matching_lines(&term, target, LineRequest::CopyAll, true, || {
                count.set(count.get() + 1);
                count.get() >= 5
            }),
            Err(STALE)
        );
        term.advance_bytes("more");
        assert_eq!(
            search.matching_lines(&term, target, LineRequest::CopyCurrent, true, || false),
            Err(STALE)
        );
    }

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
            search
                .matching_lines(&term, target, LineRequest::CopyAll, false, || false)
                .unwrap(),
            "  A雪 error error here\r\nERRor!\r\nERRor!"
        );
        search.navigate(1, &term, 0);
        assert_eq!(
            search.matching_lines(&term, target, LineRequest::CopyCurrent, false, || false),
            Err(STALE)
        );
        let next = search.line_target(&term).unwrap();
        assert_eq!(
            search
                .matching_lines(&term, next, LineRequest::CopyCurrent, false, || false)
                .unwrap(),
            "  A雪 error error here"
        );
    }
    #[test]
    fn analysis_and_comparison_use_only_visible_logical_matches_from_the_offered_scan() {
        let mut term = screen(
            12,
            4,
            "not shared\r\nWARN one WARN\r\nprivate\r\nwarn \x1b[8msecret\x1b[28m 雪\r\n",
        );
        let mut search = Search::default();
        search.configure("warn".into(), false, &term, 0);
        search.jump_to_edge(true, &term, 0);
        let target = search.line_target(&term).unwrap();
        assert_eq!(
            search
                .matching_lines(&term, target, LineRequest::ReviewCurrent, false, || false)
                .unwrap(),
            "warn        雪"
        );
        for request in [
            LineRequest::ReviewAll,
            LineRequest::PinAll,
            LineRequest::CompareAll,
        ] {
            assert_eq!(
                search
                    .matching_lines(&term, target, request, false, || false)
                    .unwrap(),
                "WARN one WARN\r\nwarn        雪"
            );
        }
        term.advance_bytes("more");
        for request in [
            LineRequest::ReviewCurrent,
            LineRequest::ReviewAll,
            LineRequest::PinAll,
            LineRequest::CompareAll,
        ] {
            assert_eq!(
                search.matching_lines(&term, target, request, false, || false),
                Err(STALE)
            );
        }
    }

    #[test]
    fn matching_lines_mask_concealed_cells_and_refuse_changed_screen_or_closed_find() {
        let mut term = screen(32, 3, "id:\x1b[8msecret\x1b[28m 404  \r\n");
        let mut search = Search::default();
        search.configure_with_mode("[0-9]+".into(), true, true, &term, 0);
        let target = search.line_target(&term).unwrap();
        assert_eq!(
            search
                .matching_lines(&term, target, LineRequest::CopyAll, false, || false)
                .unwrap(),
            "id:       404"
        );
        search.open = false;
        assert_eq!(
            search.matching_lines(&term, target, LineRequest::CopyCurrent, false, || false),
            Err(STALE)
        );
        search.open = true;
        term.advance_bytes("\x1b[Hnew text");
        assert_eq!(
            search.matching_lines(&term, target, LineRequest::CopyAll, false, || false),
            Err(STALE)
        );
    }

    #[test]
    fn all_lines_go_beyond_both_navigation_windows_without_moving_find() {
        let text = format!("first x\r\n{}\r\nomit\r\nlast X", "x".repeat(LIMIT + 1));
        let expected = text.replace("omit\r\n", "");
        let term = screen(100, 3, &text);
        for regex in [false, true] {
            let mut search = Search::default();
            search.configure_with_mode("x".into(), false, regex, &term, 0);
            assert!(search.truncated);
            for newest in [false, true] {
                search.jump_to_edge(newest, &term, 0);
                let target = search.line_target(&term).unwrap();
                for request in [
                    LineRequest::CopyAll,
                    LineRequest::SaveAll,
                    LineRequest::ReviewAll,
                    LineRequest::PinAll,
                    LineRequest::CompareAll,
                ] {
                    assert_eq!(
                        search
                            .matching_lines(&term, target, request, false, || false)
                            .unwrap(),
                        expected
                    );
                    assert_eq!(
                        search
                            .matching_lines(&term, target, request, true, || false)
                            .unwrap(),
                        text
                    );
                    assert_eq!(search.line_target(&term), Some(target));
                }
            }
        }
    }

    #[test]
    fn full_rescan_detects_skipped_regex_lines_outside_the_navigation_range() {
        let text = format!(
            "first x\r\n{}\r\n{}",
            "x".repeat(LIMIT + 1),
            "x".repeat(MAX_REGEX_LINE_BYTES + 1)
        );
        let term = screen(100, 3, &text);
        let mut search = Search::default();
        search.configure_with_mode("x".into(), true, true, &term, 0);
        search.jump_to_edge(false, &term, 0);
        assert!(search.truncated && !search.incomplete);
        let target = search.line_target(&term).unwrap();
        for request in [
            LineRequest::SaveAll,
            LineRequest::ReviewAll,
            LineRequest::PinAll,
            LineRequest::CompareAll,
        ] {
            assert_eq!(
                search.matching_lines(&term, target, request, false, || false),
                Err(PARTIAL)
            );
        }
        assert_eq!(
            search
                .matching_lines(&term, target, LineRequest::CopyCurrent, false, || false)
                .unwrap(),
            "first x"
        );
    }

    #[test]
    fn context_and_gap_marker_count_toward_the_comparison_limit() {
        // 256 rows of 1022 bytes plus CRLFs fit with two bytes to spare.
        // A single omitted row between the two groups adds four more bytes.
        let mut term = screen(1024, 257, "");
        let row = |prefix: &str| {
            let text = format!("{prefix} {}", "a".repeat(1018));
            wezterm_term::Line::from_text(&text, &Default::default(), 1, None)
        };
        let hit = row("hit");
        let gap = row("gap");
        for index in 0..257 {
            *term.screen_mut().line_mut(index) = if (126..=130).contains(&index) {
                gap.clone()
            } else {
                hit.clone()
            };
        }
        let mut search = Search::default();
        search.configure("hit".into(), true, &term, 0);
        let target = search.line_target(&term).unwrap();
        let read =
            |request, context| search.matching_lines(&term, target, request, context, || false);
        let text = read(LineRequest::CopyAll, true).unwrap();
        assert_eq!(text.len(), crate::sftp::TEXT_PREVIEW_MAX_BYTES + 2);
        assert_eq!(text.matches("\r\n--\r\n").count(), 1);
        for request in [LineRequest::PinAll, LineRequest::CompareAll] {
            assert!(read(request, false).is_ok());
            assert!(read(request, true).unwrap_err().contains("256 KiB"));
        }
    }

    #[test]
    fn file_export_has_its_own_budget_and_never_returns_a_cancelled_prefix() {
        let row = format!("hit {}", "a".repeat(1020));
        let text = vec![row.as_str(); 1024].join("\r\n");
        // Build the large fixture directly. VT parsing is unrelated to the
        // byte budget and would dominate this test in debug builds.
        let mut term = screen(1024, 1024, "");
        let line = wezterm_term::Line::from_text(&row, &Default::default(), 1, None);
        for index in 0..1024 {
            *term.screen_mut().line_mut(index) = line.clone();
        }
        let mut search = Search::default();
        search.configure("hit".into(), true, &term, 0);
        let target = search.line_target(&term).unwrap();
        for request in [LineRequest::PinAll, LineRequest::CompareAll] {
            assert!(
                search
                    .matching_lines(&term, target, request, false, || false)
                    .unwrap_err()
                    .contains("256 KiB")
            );
        }
        for request in [LineRequest::CopyAll, LineRequest::ReviewAll] {
            assert!(
                search
                    .matching_lines(&term, target, request, false, || false)
                    .unwrap_err()
                    .contains("1 MiB")
            );
        }
        assert_eq!(
            search
                .matching_lines(&term, target, LineRequest::SaveAll, false, || false)
                .unwrap(),
            text
        );
        let count = std::cell::Cell::new(0);
        assert!(
            search
                .matching_lines(&term, target, LineRequest::SaveAll, false, || {
                    count.set(count.get() + 1);
                    count.get() > 100
                })
                .is_err()
        );
    }
}
