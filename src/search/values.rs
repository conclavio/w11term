//! Export the selected portions of matching lines, preserving cell boundaries.
use super::copy_lines::{PARTIAL, STALE};
use super::{Point, Search, Terminal, visible_text};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueSet {
    /// Group zero is the complete match.
    All(usize),
    Unique(usize),
}

impl ValueSet {
    pub fn group(self) -> usize {
        match self {
            Self::All(group) | Self::Unique(group) => group,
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
        let mut seen = HashSet::<Box<str>>::new();
        let mut output = String::new();
        let mut add = |value: &str| {
            if matches!(self, Self::Unique(_)) {
                if seen.contains(value) {
                    return Ok(());
                }
                // The output byte limit alone does not bound hash table overhead
                // tightly enough for millions of short distinct values.
                if seen.len() >= 100_000 {
                    return Err("More than 100,000 unique matches. Narrow the search.");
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
        };
        if self.group() == 0 {
            search.visit_values(term, cancelled, limit, overflow, &mut add)?;
        } else {
            search.visit_group(term, self.group(), cancelled, &mut add)?;
        }
        if cancelled() {
            return Err(STALE);
        }
        if output.is_empty() {
            return Err(if self.group() == 0 {
                "No visible matches"
            } else {
                "No non-empty captures in this group"
            });
        }
        Ok(output)
    }
}

impl Search {
    fn visit_group(
        &self,
        term: &Terminal,
        group: usize,
        cancelled: &impl Fn() -> bool,
        add: &mut impl FnMut(&str) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if self.incomplete {
            return Err(PARTIAL);
        }
        let pattern = self
            .compiled
            .as_ref()
            .filter(|_| group <= self.capture_names.len())
            .ok_or("Capture group unavailable")?;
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
                let Some(found) = groups.get(group).filter(|m| !m.is_empty()) else {
                    continue;
                };
                let span = super::regex_cells(cells, found);
                result = add(&text[span[0].start..span[span.len() - 1].end]);
                if result.is_err() {
                    return false;
                }
            }
            true
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{LIMIT, LineRequest, MAX_REGEX_LINE_BYTES, SearchOptions, tests::screen};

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
