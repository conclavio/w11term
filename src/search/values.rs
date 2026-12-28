//! Export the selected portions of matching lines, preserving cell boundaries.
use super::{Point, Search, Terminal, visible_text};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueSet {
    All,
    Unique,
}

impl ValueSet {
    pub(super) fn extract(
        self,
        search: &Search,
        term: &Terminal,
        cancelled: &impl Fn() -> bool,
        limit: usize,
        overflow: &'static str,
    ) -> Result<String, &'static str> {
        // A monotonic cursor avoids searching a compressed line from column
        // zero for each hit. Leave the final cell available: two regex hits
        // may select distinct scalars of the same grapheme.
        let screen = term.screen();
        let first = if search.truncated {
            0
        } else {
            search
                .matches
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
        let mut seen = HashSet::<Box<str>>::new();
        let mut output = String::new();
        let mut value = String::new();
        search.visit_hits(term, cancelled, |start, end| {
            value.clear();
            loop {
                let Some((point, cell)) = cells.peek().filter(|(point, _)| *point < end) else {
                    return Err("Results changed. Try again.");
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
            if self == Self::Unique {
                if seen.contains(value.as_str()) {
                    return Ok(());
                }
                // The output byte limit alone does not bound hash table overhead
                // tightly enough for millions of short distinct values.
                if seen.len() >= 100_000 {
                    return Err("More than 100,000 unique matches. Narrow the search.");
                }
                seen.insert(value.as_str().into());
            }
            let separator = if output.is_empty() { "" } else { "\r\n" };
            if value.len() + separator.len() > limit - output.len() {
                return Err(overflow);
            }
            output.push_str(separator);
            output.push_str(&value);
            Ok(())
        })?;
        if cancelled() {
            return Err("Results changed. Try again.");
        }
        if output.is_empty() {
            return Err("No visible matches");
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{LIMIT, LineRequest, MAX_REGEX_LINE_BYTES, SearchOptions, tests::screen};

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
                (ValueSet::All, "FoO\r\nFoo\r\nfoo\r\nFoO"),
                (ValueSet::Unique, "FoO\r\nFoo\r\nfoo"),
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
                LineRequest::CopyValues(ValueSet::All),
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
                    get(ValueSet::All),
                    format!("X\r\n{}X", "x\r\n".repeat(LIMIT + 3))
                );
                assert_eq!(get(ValueSet::Unique), "X\r\nx");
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
            ValueSet::Unique
                .extract(&search, &term, &|| false, 4, "too big")
                .unwrap(),
            "a\r\nb"
        );
        assert_eq!(
            ValueSet::All.extract(&search, &term, &|| false, 6, "too big"),
            Err("too big")
        );
        let request = LineRequest::SaveValues(ValueSet::All);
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
