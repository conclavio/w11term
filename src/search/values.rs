//! Export the selected portions of matching lines, preserving cell boundaries.
use super::copy_lines::{PARTIAL, STALE};
use super::{Point, Search, Terminal, visible_text};
use std::cmp::Reverse;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueSet {
    /// Group zero is the complete match.
    All(usize),
    Unique(usize),
    Counts(usize),
    /// One row per non-empty regex match, with all advertised capture columns.
    Table,
}

const HEADER: &str = "Count\tValue";
const DISTINCT_LIMIT: usize = 100_000;
const TOO_MANY: &str = "More than 100,000 unique matches. Narrow the search.";

/// One distinct spelling in a snapshot of complete Find results.
#[derive(Debug, PartialEq, Eq)]
pub struct ValueCount {
    pub value: Box<str>,
    pub count: usize,
}

impl ValueSet {
    pub fn group(self) -> usize {
        match self {
            Self::All(group) | Self::Unique(group) | Self::Counts(group) => group,
            Self::Table => 0,
        }
    }

    pub(super) fn extract(
        self,
        search: &Search,
        term: &Terminal,
        cancelled: &impl Fn() -> bool,
        limit: usize,
        overflow: &'static str,
    ) -> Result<String, &'static str> {
        if self == Self::Table {
            return search.capture_table(term, cancelled, limit, overflow);
        }
        if let Self::Counts(group) = self {
            let rows = search.rank_values(term, group, cancelled, limit, overflow)?;
            let mut output = String::from(HEADER);
            for row in rows {
                if cancelled() {
                    return Err(STALE);
                }
                output.push_str("\r\n");
                output.push_str(&row.count.to_string());
                output.push('\t');
                output.push_str(&row.value);
            }
            return Ok(output);
        }
        let mut seen = std::collections::HashSet::<Box<str>>::new();
        let mut output = String::new();
        search.collect_values(term, self.group(), cancelled, limit, overflow, |value| {
            if matches!(self, Self::Unique(_)) {
                if seen.contains(value) {
                    return Ok(());
                }
                if seen.len() >= DISTINCT_LIMIT {
                    return Err(TOO_MANY);
                }
                seen.insert(value.into());
            }
            let separator = if output.is_empty() { "" } else { "\r\n" };
            if value.len() + separator.len() > limit - output.len() {
                return Err(overflow);
            }
            output.push_str(separator);
            output.push_str(value);
            Ok(())
        })?;
        Ok(output)
    }
}

impl Search {
    pub(crate) fn inspect_values(
        &self,
        term: &Terminal,
        target: super::LineTarget,
        group: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<ValueCount>, &'static str> {
        if self.line_target(term) != Some(target) || cancelled() {
            return Err(STALE);
        }
        self.rank_values(
            term,
            group,
            &cancelled,
            crate::terminal::TEXT_EXPORT_LIMIT,
            "Counts exceed 32 MiB. Narrow the search.",
        )
    }

    // The picker and plain text export share the exact same budget and order.
    fn rank_values(
        &self,
        term: &Terminal,
        group: usize,
        cancelled: &impl Fn() -> bool,
        limit: usize,
        overflow: &'static str,
    ) -> Result<Vec<ValueCount>, &'static str> {
        let mut remaining = limit.saturating_sub(HEADER.len());
        let mut seen = HashMap::<Box<str>, (usize, usize)>::new();
        self.collect_values(term, group, cancelled, limit, overflow, |value| {
            if let Some((count, _)) = seen.get_mut(value) {
                *count += 1;
                return Ok(());
            }
            if seen.len() >= DISTINCT_LIMIT {
                return Err(TOO_MANY);
            }
            // Charge CRLF, first digit and tab before storing a new key.
            remaining = remaining.checked_sub(value.len() + 4).ok_or(overflow)?;
            seen.insert(value.into(), (1, seen.len()));
            Ok(())
        })?;
        let mut rows: Vec<_> = seen.into_iter().collect();
        rows.sort_unstable_by_key(|(_, (count, order))| (Reverse(*count), *order));
        rows.into_iter()
            .map(|(value, (count, _))| {
                if cancelled() {
                    return Err(STALE);
                }
                remaining = remaining
                    .checked_sub(count.ilog10() as usize)
                    .ok_or(overflow)?;
                Ok(ValueCount { value, count })
            })
            .collect()
    }

    fn collect_values(
        &self,
        term: &Terminal,
        group: usize,
        cancelled: &impl Fn() -> bool,
        limit: usize,
        overflow: &'static str,
        mut add: impl FnMut(&str) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let mut any = false;
        let mut visit = |value: &str| {
            any = true;
            add(value)
        };
        if group == 0 {
            self.visit_values(term, cancelled, limit, overflow, &mut visit)?;
        } else {
            self.visit_group(term, group, cancelled, &mut visit)?;
        }
        if cancelled() {
            return Err(STALE);
        }
        if !any {
            return Err(if group == 0 {
                "No visible matches"
            } else {
                "No non-empty captures in this group"
            });
        }
        Ok(())
    }

    fn capture_table(
        &self,
        term: &Terminal,
        cancelled: &impl Fn() -> bool,
        limit: usize,
        overflow: &'static str,
    ) -> Result<String, &'static str> {
        if self.capture_names.is_empty() {
            return Err("Capture group unavailable");
        }
        let mut output = String::new();
        let mut append = |separator: &str, value: &str| {
            let cell = crate::diagnostic_text::spreadsheet_cell(value);
            if separator.len() + cell.len() > limit - output.len() {
                return Err(overflow);
            }
            output.push_str(separator);
            output.push_str(&cell);
            Ok(())
        };
        for (i, name) in self.capture_names.iter().enumerate() {
            let separator = if i == 0 { "" } else { "\t" };
            match name {
                Some(name) => append(separator, name)?,
                None => append(separator, &format!("Group {}", i + 1))?,
            }
        }
        let mut any = false;
        self.visit_captures(term, cancelled, |text, cells, groups| {
            any = true;
            for i in 0..self.capture_names.len() {
                let value = capture_text(text, cells, groups.get(i + 1));
                append(if i == 0 { "\r\n" } else { "\t" }, value)?;
            }
            Ok(())
        })?;
        if !any {
            return Err("No visible matches");
        }
        Ok(output)
    }

    fn visit_group(
        &self,
        term: &Terminal,
        group: usize,
        cancelled: &impl Fn() -> bool,
        add: &mut impl FnMut(&str) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if group > self.capture_names.len() {
            return Err("Capture group unavailable");
        }
        self.visit_captures(term, cancelled, |text, cells, groups| {
            let value = capture_text(text, cells, groups.get(group));
            if value.is_empty() { Ok(()) } else { add(value) }
        })
    }

    fn visit_captures(
        &self,
        term: &Terminal,
        cancelled: &impl Fn() -> bool,
        mut add: impl FnMut(&str, &[super::Cell], &regex::Captures<'_>) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if self.incomplete {
            return Err(PARTIAL);
        }
        let pattern = self.compiled.as_ref().ok_or("Capture group unavailable")?;
        let mut result = Ok(());
        // Scan full logical lines. Re-matching the highlighted substring alone
        // changes anchors, word boundaries and which alternative participates.
        let rows = 0..term.screen().scrollback_rows();
        let (_, skipped) = super::scan_regex_lines(term, rows, cancelled, |text, cells| {
            for groups in pattern.captures_iter(text) {
                if cancelled() {
                    result = Err(STALE);
                    return false;
                }
                if groups.get(0).is_none_or(|found| found.is_empty()) {
                    continue;
                }
                result = add(text, cells, &groups);
                if result.is_err() {
                    return false;
                }
            }
            true
        });
        if cancelled() {
            return Err(STALE);
        }
        if skipped {
            return Err(PARTIAL);
        }
        result
    }

    fn visit_values(
        &self,
        term: &Terminal,
        cancelled: &impl Fn() -> bool,
        limit: usize,
        overflow: &'static str,
        add: &mut impl FnMut(&str) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        // A monotonic cursor avoids searching a compressed line from column
        // zero for each hit. Leave the final cell available: two regex hits
        // may select distinct scalars of the same grapheme.
        let screen = term.screen();
        let first = if self.truncated {
            0
        } else {
            self.matches
                .first()
                .and_then(|hit| screen.stable_row_to_phys(hit.start().row))
                .unwrap_or(0)
        };
        let mut cells = screen
            .physical_lines()
            .enumerate()
            .skip(first)
            .take_while(|_| !cancelled())
            .flat_map(|(row, line)| {
                let row = screen.phys_to_stable_row_index(row);
                line.visible_cells().map(move |cell| {
                    (
                        Point {
                            row,
                            col: cell.cell_index(),
                        },
                        cell,
                    )
                })
            })
            .peekable();
        let mut value = String::new();
        self.visit_hits(term, cancelled, |start, end| {
            value.clear();
            loop {
                let Some((point, cell)) = cells.peek().filter(|(point, _)| *point < end) else {
                    return Err(STALE);
                };
                if *point >= start {
                    let text = visible_text(cell);
                    if text.len() > limit - value.len() {
                        return Err(overflow);
                    }
                    value.push_str(text);
                    if point.row == end.row && point.col + cell.width() >= end.col {
                        break;
                    }
                }
                cells.next();
            }
            add(&value)
        })
    }
}

fn capture_text<'a>(
    text: &'a str,
    cells: &[super::Cell],
    found: Option<regex::Match<'_>>,
) -> &'a str {
    let Some(found) = found.filter(|m| !m.is_empty()) else {
        return "";
    };
    let span = super::regex_cells(cells, found);
    &text[span[0].start..span[span.len() - 1].end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{LIMIT, LineRequest, MAX_REGEX_LINE_BYTES, SearchOptions, tests::screen};

    #[test]
    fn find_counts_snapshot_is_typed_ordered_and_rejects_stale_requests() {
        let mut term = screen(8, 4, "id-3 id-4 id-4");
        let mut search = Search::default();
        search.configure_with_mode(r"id-(\d+)".into(), true, true, &term, 0);
        let target = search.line_target(&term).unwrap();
        assert_eq!(
            search.inspect_values(&term, target, 1, || false).unwrap(),
            [
                ValueCount {
                    value: "4".into(),
                    count: 2
                },
                ValueCount {
                    value: "3".into(),
                    count: 1
                }
            ]
        );
        assert_eq!(search.line_target(&term), Some(target));
        assert_eq!(search.inspect_values(&term, target, 0, || true), Err(STALE));
        term.advance_bytes(" id-5");
        assert_eq!(
            search.inspect_values(&term, target, 0, || false),
            Err(STALE)
        );
    }

    #[test]
    fn counts_use_exact_spelling_and_ties_keep_the_first_seen_order() {
        let term = screen(7, 6, "r-9 R-1 r-3\r\nr-1 r-9 R-1\r\nr-1 r-1 r-3");
        let mut search = Search::default();
        search.configure_with_mode(r"r-(?<id>[0-9])".into(), false, true, &term, 0);
        let target = search.line_target(&term).unwrap();
        for (set, expected) in [
            (
                ValueSet::Counts(0),
                "Count\tValue\r\n3\tr-1\r\n2\tr-9\r\n2\tR-1\r\n2\tr-3",
            ),
            (ValueSet::Counts(1), "Count\tValue\r\n5\t1\r\n2\t9\r\n2\t3"),
        ] {
            for request in [LineRequest::CopyValues(set), LineRequest::SaveValues(set)] {
                assert_eq!(
                    search
                        .matching_lines(&term, target, request, false, || false)
                        .unwrap(),
                    expected
                );
                assert_eq!(search.line_target(&term), Some(target));
            }
        }
    }

    #[test]
    fn counts_include_every_occurrence_and_budget_for_all_digits() {
        let total = LIMIT + 123;
        let term = screen(120, 5, &"x".repeat(total));
        let mut search = Search::default();
        search.configure("x".into(), false, &term, 0);
        let set = ValueSet::Counts(0);
        let expected = format!("Count\tValue\r\n{total}\tx");
        for newest in [false, true] {
            search.jump_to_edge(newest, &term, 0);
            assert!(search.truncated);
            assert_eq!(
                set.extract(&search, &term, &|| false, expected.len(), "size")
                    .unwrap(),
                expected
            );
            for limit in [0, expected.len() - 1] {
                assert_eq!(
                    set.extract(&search, &term, &|| false, limit, "size"),
                    Err("size")
                );
            }
        }
    }

    #[test]
    fn counts_do_not_overwrite_the_clipboard_with_an_empty_header() {
        let term = screen(20, 3, "a a");
        let mut search = Search::default();
        search.configure_with_mode(r"a(b)?".into(), true, true, &term, 0);
        let result = ValueSet::Counts(1).extract(&search, &term, &|| false, 50, "size");
        assert_eq!(result, Err("No non-empty captures in this group"));
    }

    #[test]
    fn captures_use_the_full_line_preserve_case_and_skip_absent_or_empty_groups() {
        let term = screen(6, 6, "job-71 JOB-71\r\njob-3 job-3 job-\r\nnotjob-9");
        let mut search = Search::default();
        search.configure_with_mode(
            r"^(job)-([0-9]+)|\bjob-(?<id>[0-9]*)".into(),
            false,
            true,
            &term,
            0,
        );
        let snapshot = search.snapshot(0, 5, false).unwrap();
        assert_eq!(&*snapshot.capture_names, &[None, None, Some("id".into())]);
        let target = search.line_target(&term).unwrap();
        for (mode, expected) in [
            (
                ValueSet::Table,
                "Group 1\tGroup 2\tid\r\njob\t71\t\r\n\t\t71\r\njob\t3\t\r\n\t\t3\r\n\t\t",
            ),
            (ValueSet::All(1), "job\r\njob"),
            (ValueSet::All(2), "71\r\n3"),
            (ValueSet::All(3), "71\r\n3"),
        ] {
            for request in [LineRequest::CopyValues(mode), LineRequest::SaveValues(mode)] {
                assert_eq!(
                    search
                        .matching_lines(&term, target, request, false, || false)
                        .unwrap(),
                    expected
                );
                assert_eq!(search.line_target(&term), Some(target));
            }
        }
        search.configure_with_options(
            r"(job)-([0-9]+)".into(),
            SearchOptions {
                whole_word: true,
                regex: true,
                sensitive: false,
            },
            &term,
            0,
        );
        assert_eq!(
            ValueSet::All(1)
                .extract(&search, &term, &|| false, 100, "limit")
                .unwrap(),
            "job\r\nJOB\r\njob\r\njob"
        );
        assert_eq!(
            ValueSet::Unique(2)
                .extract(&search, &term, &|| false, 5, "limit")
                .unwrap(),
            "71\r\n3"
        );
        assert_eq!(
            ValueSet::All(2).extract(&search, &term, &|| false, 5, "limit"),
            Err("limit")
        );
        assert!(
            ValueSet::All(3)
                .extract(&search, &term, &|| false, 100, "limit")
                .is_err()
        );
    }

    #[test]
    fn capture_table_keeps_whole_cells_and_escapes_formulas_before_checking_the_budget() {
        let term = screen(8, 5, "e\u{301} =sum\r\nx +1");
        let mut search = Search::default();
        search.configure_with_mode(r"(?:e(\p{M})|x) (?<value>\S+)".into(), true, true, &term, 0);
        let text = "Group 1\tvalue\r\ne\u{301}\t'=sum\r\n\t'+1";
        let table = |max| ValueSet::Table.extract(&search, &term, &|| false, max, "limit");
        assert_eq!(table(text.len()).unwrap(), text);
        assert_eq!(table(text.len() - 1), Err("limit"));
        assert_eq!(table(1), Err("limit"));
        assert_eq!(
            ValueSet::Table.extract(&search, &term, &|| true, 100, "limit"),
            Err(STALE)
        );
    }

    #[test]
    fn capture_table_uses_only_the_eight_advertised_groups_and_ignores_empty_matches() {
        let term = screen(16, 4, "x123456789");
        let mut search = Search::default();
        search.configure_with_mode(
            r"(?:(1)(2)(3)(4)(5)(6)(7)(8)(9))?".into(),
            true,
            true,
            &term,
            0,
        );
        let output = ValueSet::Table
            .extract(&search, &term, &|| false, 200, "limit")
            .unwrap();
        assert_eq!(
            output,
            "Group 1\tGroup 2\tGroup 3\tGroup 4\tGroup 5\tGroup 6\tGroup 7\tGroup 8\r\n1\t2\t3\t4\t5\t6\t7\t8"
        );
        for pattern in ["123", "(missing)"] {
            search.configure_with_mode(pattern.into(), true, true, &term, 0);
            assert!(
                ValueSet::Table
                    .extract(&search, &term, &|| false, 200, "limit")
                    .is_err()
            );
        }
    }

    #[test]
    fn captures_respect_visible_graphemes_and_never_export_an_empty_group() {
        let term = screen(5, 5, "a界e\u{301}\r\nx\x1b[8mhide\x1b[28my");
        let mut search = Search::default();
        search.configure_with_mode(r"e(\p{M})|x( +)y|(other)".into(), true, true, &term, 0);
        let get = |group| ValueSet::All(group).extract(&search, &term, &|| false, 50, "limit");
        assert_eq!(get(1), Ok("e\u{301}".to_owned()));
        assert_eq!(get(2), Ok("    ".to_owned()));
        assert_eq!(get(3), Err("No non-empty captures in this group"));
        search.configure_with_mode("a".into(), true, false, &term, 0);
        assert!(
            search
                .snapshot(0, 5, false)
                .unwrap()
                .capture_names
                .is_empty()
        );
        assert!(
            ValueSet::All(1)
                .extract(&search, &term, &|| false, 50, "limit")
                .is_err()
        );
    }

    #[test]
    fn captures_cover_the_entire_buffer_and_fail_closed_on_a_skipped_line() {
        let term = screen(120, 5, &format!("{}X", "x".repeat(LIMIT + 1)));
        let mut search = Search::default();
        search.configure_with_mode("(x)".into(), false, true, &term, 0);
        search.jump_to_edge(true, &term, 0);
        assert!(search.truncated);
        let set = ValueSet::All(1);
        let values = set
            .extract(&search, &term, &|| false, 100_000, "limit")
            .unwrap();
        assert_eq!(values, format!("{}X", "x\r\n".repeat(LIMIT + 1)));
        assert_eq!(
            ValueSet::Table
                .extract(&search, &term, &|| false, 100_000, "limit")
                .unwrap(),
            format!("Group 1\r\n{values}")
        );
        assert_eq!(
            set.extract(&search, &term, &|| true, 100_000, "limit"),
            Err(STALE)
        );
        let term = screen(
            120,
            5,
            &format!("{}\r\nx", "x".repeat(MAX_REGEX_LINE_BYTES + 1)),
        );
        search.refresh(&term, 0);
        assert_eq!(
            ValueSet::Table.extract(&search, &term, &|| false, 100_000, "limit"),
            Err(PARTIAL)
        );
        assert_eq!(
            set.extract(&search, &term, &|| false, 100_000, "limit"),
            Err(PARTIAL)
        );
    }

    #[test]
    fn values_preserve_case_order_wraps_and_repeated_hits_in_one_line() {
        let term = screen(6, 8, "a FoO Foo foobar\r\nfoo FoO");
        for regex in [false, true] {
            let mut search = Search::default();
            search.configure_with_options(
                "foo".into(),
                SearchOptions {
                    regex,
                    sensitive: false,
                    whole_word: true,
                },
                &term,
                0,
            );
            search.navigate(1, &term, 0);
            let target = search.line_target(&term).unwrap();
            for (set, expected) in [
                (ValueSet::All(0), "FoO\r\nFoo\r\nfoo\r\nFoO"),
                (ValueSet::Unique(0), "FoO\r\nFoo\r\nfoo"),
            ] {
                for request in [LineRequest::CopyValues(set), LineRequest::SaveValues(set)] {
                    assert_eq!(
                        search
                            .matching_lines(&term, target, request, false, || false)
                            .unwrap(),
                        expected
                    );
                    assert_eq!(search.line_target(&term), Some(target));
                }
            }
        }
    }

    #[test]
    fn only_visible_whole_cells_are_exported_even_for_a_partial_grapheme() {
        let term = screen(4, 6, "ab界e\u{301}42\r\nx\x1b[8mhide\x1b[28my");
        let mut search = Search::default();
        search.configure_with_mode(r"界e|\p{M}|42|x +y".into(), true, true, &term, 0);
        let target = search.line_target(&term).unwrap();
        let values = search
            .matching_lines(
                &term,
                target,
                LineRequest::CopyValues(ValueSet::All(0)),
                false,
                || false,
            )
            .unwrap();
        assert_eq!(values, "界e\u{301}\r\ne\u{301}\r\n42\r\nx    y");
    }

    #[test]
    fn both_navigation_windows_export_every_value_including_offscreen_duplicates() {
        let text = format!("X{}X", "x".repeat(LIMIT + 3));
        let term = screen(120, 5, &text);
        for regex in [false, true] {
            let mut search = Search::default();
            search.configure_with_mode("x".into(), false, regex, &term, 0);
            for newest in [false, true] {
                search.jump_to_edge(newest, &term, 0);
                let target = search.line_target(&term).unwrap();
                assert!(target.truncated);
                let get = |mode| {
                    search
                        .matching_lines(&term, target, LineRequest::SaveValues(mode), false, || {
                            false
                        })
                        .unwrap()
                };
                assert_eq!(
                    get(ValueSet::All(0)),
                    format!("X\r\n{}X", "x\r\n".repeat(LIMIT + 3))
                );
                assert_eq!(get(ValueSet::Unique(0)), "X\r\nx");
            }
        }
    }

    #[test]
    fn values_are_all_or_nothing_and_budget_includes_separators() {
        let mut term = screen(20, 3, "a a b");
        let mut search = Search::default();
        search.configure_with_mode("[ab]".into(), true, true, &term, 0);
        let target = search.line_target(&term).unwrap();
        assert_eq!(
            ValueSet::Unique(0)
                .extract(&search, &term, &|| false, 4, "too big")
                .unwrap(),
            "a\r\nb"
        );
        assert_eq!(
            ValueSet::All(0).extract(&search, &term, &|| false, 6, "too big"),
            Err("too big")
        );
        let request = LineRequest::SaveValues(ValueSet::All(0));
        let checks = std::cell::Cell::new(0);
        assert!(
            search
                .matching_lines(&term, target, request, false, || {
                    checks.set(checks.get() + 1);
                    checks.get() > 2
                })
                .is_err()
        );
        term.advance_bytes("c");
        assert!(
            search
                .matching_lines(&term, target, request, false, || false)
                .is_err()
        );
        let term = screen(
            120,
            4,
            &format!("{}\r\na", "b".repeat(MAX_REGEX_LINE_BYTES + 1)),
        );
        search.configure_with_mode("a".into(), true, true, &term, 0);
        assert!(
            search
                .matching_lines(
                    &term,
                    search.line_target(&term).unwrap(),
                    request,
                    false,
                    || false
                )
                .unwrap_err()
                .contains("skipped")
        );
    }
}
