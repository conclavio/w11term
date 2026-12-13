use super::{PaneSearchAnchor, Terminal};
use crate::interaction::{TextShape, TextVisibility, plain_text};
use std::{collections::BTreeMap, ops::Range};

const MAX_CONTEXT_BYTES: usize = 256 * 1024;
const TOO_LARGE: &str = "Context exceeds 256 KiB. Reduce --context or --limit.";

#[derive(Clone, Debug, serde::Serialize)]
pub struct ContextLine {
    pub row: isize,
    pub last_row: isize,
    pub text: String,
    pub occurrences: Vec<usize>,
}

/// Physical rows belonging to the retained part of one logical line.
pub(super) fn logical_line(term: &Terminal, at: usize) -> Range<usize> {
    let screen = term.screen();
    let before = screen
        .physical_lines()
        .take(at)
        .rev()
        .take_while(|line| line.last_cell_was_wrapped())
        .count();
    let after = screen
        .physical_lines()
        .skip(at)
        .take_while(|line| line.last_cell_was_wrapped())
        .count();
    at - before..(at + after + 1).min(screen.scrollback_rows())
}

// Start row -> exclusive end and the requested hits starting on this line.
// A page may contain dozens of hits on one large wrapped line. Resolve it once.
type Lines = BTreeMap<usize, (usize, Vec<usize>)>;

fn include(term: &Terminal, lines: &mut Lines, at: usize) -> Range<usize> {
    if let Some((&first, &(end, _))) = lines.range(..=at).next_back()
        && at < end
    {
        return first..end;
    }
    let range = logical_line(term, at);
    lines.insert(range.start, (range.end, Vec::new()));
    range
}

pub(super) fn collect<'a>(
    term: &Terminal,
    entries: impl IntoIterator<Item = &'a PaneSearchAnchor>,
    radius: usize,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<ContextLine>, &'static str> {
    let screen = term.screen();
    let cols = screen.physical_cols;
    let mut lines = Lines::new();
    for hit in entries {
        if cancelled() {
            return Err("Search cancelled");
        }
        let at = screen
            .stable_row_to_phys(hit.start().row)
            .ok_or("Match is no longer retained")?;
        let range = include(term, &mut lines, at);
        let occurrences = &mut lines.get_mut(&range.start).unwrap().1;
        occurrences.push(hit.index() + 1);
        if occurrences.len() > 1 {
            continue;
        }
        let mut before = range.start;
        let mut after = range.end;
        for _ in 0..radius {
            if before > 0 {
                before = include(term, &mut lines, before - 1).start;
            }
            if after < screen.scrollback_rows() {
                after = include(term, &mut lines, after).end;
            }
        }
    }
    let mut remaining = MAX_CONTEXT_BYTES;
    lines
        .into_iter()
        .map(|(first, (end, occurrences))| {
            if cancelled() {
                return Err("Search cancelled");
            }
            let rows = screen.physical_lines().skip(first).take(end - first);
            let text = plain_text(
                rows.map(|line| (line, 0..cols)),
                cols,
                TextShape::Linear,
                TextVisibility::Visible,
                remaining,
                TOO_LARGE,
            )?;
            remaining -= text.len();
            Ok(ContextLine {
                row: screen.phys_to_stable_row_index(first),
                last_row: screen.phys_to_stable_row_index(end - 1),
                text,
                occurrences,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{PaneSearchPreview, PaneSearchQuery, tests::screen};
    use std::sync::Arc;

    #[test]
    fn overlapping_context_keeps_blank_lines_and_joins_wrapped_hits_in_screen_order() {
        let term = screen(8, 3, "before\r\n1234567hit hit\r\n\r\nhit\r\nafter");
        let query = PaneSearchQuery::from("hit")
            .with_newest_first(true)
            .with_page(0, 3)
            .unwrap()
            .with_context(Some(1));
        let report = PaneSearchPreview::scan(&term, &Arc::new(()), query, || false);
        let lines = report.context.unwrap().unwrap();
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["before", "1234567hit hit", "", "hit", "after"]
        );
        assert_eq!(lines[1].last_row, lines[1].row + 1);
        assert_eq!(lines[1].occurrences, [2, 3]);
        assert_eq!(lines[3].occurrences, [1]);
        assert!(lines[2].occurrences.is_empty());
    }

    #[test]
    fn context_follows_the_requested_occurrence_and_masks_concealed_cells() {
        let term = screen(18, 3, "hit\r\nomit\r\nid:\x1b[8msecret\x1b[28m hit");
        for (index, expected) in [(1, Some("hit")), (2, Some("id:       hit")), (3, None)] {
            let query = PaneSearchQuery::from("hit")
                .with_occurrence(index)
                .unwrap()
                .with_context(Some(0));
            let report = PaneSearchPreview::scan(&term, &Arc::new(()), query, || false);
            let lines = report.context.unwrap().unwrap();
            assert_eq!(lines.len(), usize::from(expected.is_some()));
            assert_eq!(lines.first().map(|line| line.text.as_str()), expected);
        }
    }

    #[test]
    fn context_budget_is_shared_by_all_rows_in_the_request() {
        let mut term = screen(1024, 300, "");
        let line = wezterm_term::Line::from_text(&"界".repeat(512), &Default::default(), 1, None);
        for index in 0..300 {
            *term.screen_mut().line_mut(index) = line.clone();
        }
        for index in [50, 151, 252] {
            *term.screen_mut().line_mut(index) =
                wezterm_term::Line::from_text("hit", &Default::default(), 1, None);
        }
        let query = PaneSearchQuery::from("hit")
            .with_page(0, 3)
            .unwrap()
            .with_context(Some(50));
        let report = PaneSearchPreview::scan(&term, &Arc::new(()), query, || false);
        assert_eq!(report.context.unwrap().unwrap_err(), TOO_LARGE);
    }
}
