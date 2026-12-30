//! Local highlights scan only committed viewport rows. Never scan the history on each paint.
use super::{Cell, LIMIT, literal, regex_cells, saved::Query, scan_regex_rows};
use crate::terminal::Snapshot;
use std::{
    ops::Range,
    sync::{Arc, OnceLock, Weak},
};
use wezterm_term::Line;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Coral,
    Mint,
    Sky,
    Violet,
}

impl Ink {
    pub const ALL: [Self; 4] = [Self::Coral, Self::Mint, Self::Sky, Self::Violet];

    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Coral => [255, 104, 100],
            Self::Mint => [78, 219, 150],
            Self::Sky => [76, 181, 255],
            Self::Violet => [193, 132, 255],
        }
    }
}

struct Rule {
    ink: Ink,
    search: Query,
    compiled: OnceLock<Result<Option<regex::Regex>, String>>,
}

#[derive(Default, Clone)]
pub struct Rules(Vec<Arc<Rule>>);

impl Rules {
    pub fn query(&self, ink: Ink) -> Option<&Query> {
        self.0.iter().find(|r| r.ink == ink).map(|r| &r.search)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn remove(&mut self, ink: Ink) {
        self.0.retain(|r| r.ink != ink);
    }

    /// Assigning a new color moves the query. The newest assignment wins overlaps.
    pub fn assign(&mut self, ink: Ink, search: Query) {
        self.0.retain(|r| r.ink != ink && r.search != search);
        self.0.push(Arc::new(Rule {
            ink,
            search,
            compiled: OnceLock::new(),
        }));
    }

    pub fn scan(&self, frame: &Snapshot, cancelled: impl Fn() -> bool) -> Overlay {
        let mut range = 0..frame.rows.len();
        // Clipped prefixes/suffixes can manufacture regex anchors and word boundaries.
        if frame.starts_inside_line {
            for i in range.by_ref() {
                if !frame.row_is_wrapped(i) {
                    break;
                }
            }
        }
        if frame.scroll_offset > 0 {
            while !range.is_empty() && frame.row_is_wrapped(range.end - 1) {
                range.end -= 1;
            }
        }
        let lines = || range.clone().map(|i| (i as isize, frame.rows[i].as_ref()));
        let mut painted = vec![Vec::<(Range<usize>, Ink)>::new(); frame.rows.len()];
        for rule in &self.0 {
            let q = &rule.search;
            if cancelled() || q.check_text().is_err() {
                continue;
            }
            let Ok(pattern) = rule.compiled.get_or_init(|| q.options.compile(&q.query)) else {
                continue;
            };
            let mut remaining = LIMIT;
            let mut add = |cell: &Cell| {
                let row = &mut painted[cell.point.row as usize];
                let start = cell.point.col;
                let end = start.saturating_add(cell.width).min(frame.cols);
                if start >= end {
                    return;
                }
                if let Some((span, ink)) = row.last_mut()
                    && *ink == rule.ink
                    && span.end >= start
                {
                    span.end = span.end.max(end);
                } else {
                    row.push((start..end, rule.ink));
                }
            };
            if let Some(pattern) = pattern {
                scan_regex_rows(
                    lines().map(|(i, line)| (i, line, i as usize + 1 < range.end)),
                    &cancelled,
                    |text, cells| {
                        for found in pattern.find_iter(text) {
                            if cancelled() {
                                return false;
                            }
                            if !found.is_empty() {
                                regex_cells(cells, found).iter().for_each(&mut add);
                                remaining -= 1;
                                if remaining == 0 {
                                    return false;
                                }
                            }
                        }
                        true
                    },
                );
            } else {
                literal::scan_rows(
                    lines(),
                    &q.query,
                    q.options.sensitive,
                    q.options.whole_word,
                    &cancelled,
                    |cells| {
                        cells.for_each(&mut add);
                        remaining -= 1;
                        remaining != 0
                    },
                );
            }
        }
        // Resolve overlaps once on the worker. Never layer tints over the same glyph.
        let mut pixels = Vec::new();
        for row in &mut painted {
            if row.len() < 2 {
                continue;
            }
            pixels.clear();
            for (span, ink) in row.drain(..) {
                if pixels.len() < span.end {
                    pixels.resize(span.end, None);
                }
                pixels[span].fill(Some(ink));
            }
            let mut start = 0;
            for group in pixels.chunk_by(|a, b| a == b) {
                let end = start + group.len();
                if let Some(ink) = group[0] {
                    row.push((start..end, ink));
                }
                start = end;
            }
        }
        let mut groups = Vec::new();
        let mut first = range.start;
        for i in range.clone() {
            if !frame.row_is_wrapped(i) || i + 1 == range.end {
                if painted[first..=i].iter().any(|r| !r.is_empty()) {
                    groups.push(Group {
                        first: frame.first_stable_row + first as isize,
                        rows: frame.rows[first..=i].iter().map(Arc::downgrade).collect(),
                        spans: painted[first..=i].iter_mut().map(std::mem::take).collect(),
                    });
                }
                first = i + 1;
            }
        }
        Overlay {
            generation: frame.generation,
            connection: frame.connection_generation,
            epoch: frame.row_epoch,
            cols: frame.cols,
            alternate: frame.alternate,
            groups,
        }
    }
}

struct Group {
    first: isize,
    rows: Vec<Weak<Line>>,
    spans: Vec<Vec<(Range<usize>, Ink)>>,
}

pub struct Overlay {
    pub generation: u64,
    connection: u64,
    epoch: u64,
    cols: usize,
    alternate: bool,
    groups: Vec<Group>,
}

impl Overlay {
    /// While the worker catches up, unchanged lines can still be drawn after a scroll.
    /// Reject a whole soft-wrapped group if any of its source rows changed.
    pub fn paint(&self, frame: &Snapshot, mut draw: impl FnMut(usize, Range<usize>, Ink)) {
        if self.connection != frame.connection_generation
            || self.epoch != frame.row_epoch
            || self.cols != frame.cols
            || self.alternate != frame.alternate
        {
            return;
        }
        for group in &self.groups {
            let Ok(first) = usize::try_from(group.first - frame.first_stable_row) else {
                continue;
            };
            let Some(rows) = frame.rows.get(first..first + group.rows.len()) else {
                continue;
            };
            let continued = if first == 0 {
                frame.starts_inside_line
            } else {
                frame.row_is_wrapped(first - 1)
            };
            let end = first + rows.len();
            if continued
                || (frame.row_is_wrapped(end - 1)
                    && (end < frame.rows.len() || frame.scroll_offset > 0))
                || rows
                    .iter()
                    .zip(&group.rows)
                    .any(|(row, old)| Arc::as_ptr(row) != old.as_ptr())
            {
                continue;
            }
            for (i, spans) in group.spans.iter().enumerate() {
                for (span, ink) in spans {
                    draw(first + i, span.clone(), *ink);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{SearchOptions, tests::screen};
    fn query(text: &str, regex: bool) -> Query {
        Query {
            query: text.into(),
            options: SearchOptions {
                regex,
                ..Default::default()
            },
        }
    }
    fn hits(overlay: &Overlay, frame: &Snapshot) -> Vec<(usize, Range<usize>, Ink)> {
        let mut hits = vec![];
        overlay.paint(frame, |y, span, ink| hits.push((y, span, ink)));
        hits
    }
    #[test]
    fn highlights_share_find_case_word_wrap_and_wide_cell_semantics() {
        let term = screen(4, 7, "ab界e\u{301}42\r\nok\r\nxok\r\nOk");
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let mut rules = Rules::default();
        let mut word = query("ok", false);
        word.options.whole_word = true;
        rules.assign(Ink::Mint, word);
        rules.assign(Ink::Coral, query(r"^AB界e\p{M}\d{2}$", true));
        let overlay = rules.scan(&frame, || false);
        assert_eq!(
            hits(&overlay, &frame),
            vec![
                (0, 0..4, Ink::Coral),
                (1, 0..3, Ink::Coral),
                (2, 0..2, Ink::Mint),
                (4, 0..2, Ink::Mint)
            ]
        );
        assert!(hits(&rules.scan(&frame, || true), &frame).is_empty());
    }
    #[test]
    fn highlights_move_or_clear_and_use_one_tint_per_cell() {
        let term = screen(20, 3, "abcde");
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let mut rules = Rules::default();
        rules.assign(Ink::Coral, query("abcde", false));
        rules.assign(Ink::Sky, query("bcd", true));
        rules.assign(Ink::Violet, query("bcd", true));
        assert!(rules.query(Ink::Sky).is_none());
        assert_eq!(
            hits(&rules.scan(&frame, || false), &frame),
            vec![
                (0, 0..1, Ink::Coral),
                (0, 1..4, Ink::Violet),
                (0, 4..5, Ink::Coral)
            ]
        );
        rules.remove(Ink::Coral);
        assert_eq!(
            hits(&rules.scan(&frame, || false), &frame),
            vec![(0, 1..4, Ink::Violet)]
        );
    }
    #[test]
    fn highlights_follow_unchanged_rows_but_never_a_different_login_or_screen() {
        let mut term = screen(14, 3, "top\r\nalert\r\n\x1b[8malert\x1b[0m");
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let mut rules = Rules::default();
        rules.assign(Ink::Violet, query("alert", false));
        let overlay = rules.scan(&frame, || false);
        assert_eq!(hits(&overlay, &frame), vec![(1, 0..5, Ink::Violet)]);
        term.advance_bytes("\r\nalert");
        let mut next = Snapshot::capture(&term, Some(&frame), 2, 0, String::new(), 0);
        assert_eq!(hits(&overlay, &next), vec![(0, 0..5, Ink::Violet)]);
        let updated = rules.scan(&next, || false);
        assert_eq!(
            hits(&updated, &next),
            vec![(0, 0..5, Ink::Violet), (2, 0..5, Ink::Violet)]
        );
        next.alternate = true;
        assert!(hits(&updated, &next).is_empty());
        next.alternate = false;
        next.connection_generation += 1;
        assert!(hits(&updated, &next).is_empty());
    }

    #[test]
    fn highlights_ignore_clipped_anchors_and_rewritten_continuations() {
        let mut term = screen(4, 3, "1234abcd\r\nzz");
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let mut rules = Rules::default();
        rules.assign(Ink::Coral, query("1234abcd", false));
        rules.assign(Ink::Mint, query("^abcd$|^1234$", true));
        let overlay = rules.scan(&frame, || false);
        assert_eq!(hits(&overlay, &frame).len(), 2);
        term.advance_bytes("\x1b[2;3HX");
        let changed = Snapshot::capture(&term, Some(&frame), 2, 0, String::new(), 0);
        assert!(hits(&overlay, &changed).is_empty());
        let term = screen(4, 2, "x\r\n1234abcd\r\nz");
        for offset in [0, 2] {
            let clipped = Snapshot::capture(&term, None, 3, offset, String::new(), 0);
            assert!(hits(&rules.scan(&clipped, || false), &clipped).is_empty());
        }
    }
}
