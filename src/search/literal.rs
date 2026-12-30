use super::Cell;
use crate::interaction::Point;
use std::collections::VecDeque;
use wezterm_term::Terminal;

type Hit<'a> = std::iter::Take<std::collections::vec_deque::Iter<'a, Cell>>;

/// Stream KMP across soft wraps. The coordinate window covers at most the
/// needle's bytes, even for a logical line spanning the entire scrollback.
/// Return true if the caller stopped the scan (hit limit or cancellation).
pub(super) fn scan(
    terminal: &Terminal,
    rows: std::ops::Range<usize>,
    query: &str,
    sensitive: bool,
    whole_word: bool,
    cancelled: impl Fn() -> bool,
    on_match: impl FnMut(Hit<'_>) -> bool,
) -> bool {
    let screen = terminal.screen();
    let lines = screen
        .physical_lines()
        .enumerate()
        .take(rows.end)
        .skip(rows.start)
        .map(|(i, line)| (screen.phys_to_stable_row_index(i), line));
    scan_rows(lines, query, sensitive, whole_word, cancelled, on_match)
}

pub(super) fn scan_rows<'a>(
    lines: impl Iterator<Item = (isize, &'a wezterm_term::Line)>,
    query: &str,
    sensitive: bool,
    whole_word: bool,
    cancelled: impl Fn() -> bool,
    mut on_match: impl FnMut(Hit<'_>) -> bool,
) -> bool {
    let folded;
    let query = if sensitive {
        query.as_bytes()
    } else {
        folded = query
            .chars()
            .flat_map(char::to_lowercase)
            .collect::<String>();
        folded.as_bytes()
    };
    debug_assert!(!query.is_empty());
    let mut prefix = vec![0; query.len()];
    for i in 1..query.len() {
        let mut j = prefix[i - 1];
        while j > 0 && query[i] != query[j] {
            j = prefix[j - 1];
        }
        prefix[i] = j + usize::from(query[i] == query[j]);
    }

    let mut cells = VecDeque::new();
    let mut position = 0usize;
    let mut matched = 0;
    // Retain one word classification per folded byte. A candidate needs
    // just one scalar of lookahead, possibly on the next wrapped row.
    let mut words = whole_word.then(|| VecDeque::with_capacity(query.len()));
    let mut pending = None;
    for (row, line) in lines {
        if cancelled() {
            return true;
        }
        for (i, cell) in line.visible_cells().enumerate() {
            if i % 256 == 255 && cancelled() {
                return true;
            }
            let text = super::visible_text(&cell);
            if text.is_empty() {
                continue;
            }
            cells.push_back(Cell {
                start: position,
                // A case-folded grapheme can expand. Retain it until we've
                // processed all its bytes, then record its actual end.
                end: usize::MAX,
                point: Point {
                    row,
                    col: cell.cell_index(),
                },
                width: cell.width(),
            });
            let mut consume = |byte: u8, word: bool| {
                let mut left_word = false;
                if let Some(words) = &mut words {
                    if let Some(count) = pending.take()
                        && !word
                    {
                        if !on_match(cells.iter().take(count)) {
                            return false;
                        }
                        matched = 0;
                    }
                    if words.len() == query.len() {
                        left_word = words.pop_front().unwrap();
                    }
                    words.push_back(word);
                }
                position += 1;
                while matched > 0 && byte != query[matched] {
                    matched = prefix[matched - 1];
                }
                matched += usize::from(byte == query[matched]);
                let start = position.saturating_sub(query.len());
                while cells.front().is_some_and(|c| c.end <= start) {
                    cells.pop_front();
                }
                if matched == query.len() {
                    if whole_word {
                        if !left_word {
                            pending = Some(cells.len());
                        }
                        // A rejected candidate can overlap a valid one.
                        matched = prefix[matched - 1];
                        return true;
                    }
                    matched = 0;
                    return on_match(cells.iter().take(cells.len()));
                }
                true
            };
            if text.is_ascii() || (sensitive && !whole_word) {
                for chunk in text.as_bytes().chunks(1024) {
                    if text.len() > 1024 && cancelled() {
                        return true;
                    }
                    if !chunk.iter().all(|&b| {
                        consume(
                            if sensitive { b } else { b.to_ascii_lowercase() },
                            whole_word && (b.is_ascii_alphanumeric() || b == b'_'),
                        )
                    }) {
                        return true;
                    }
                }
            } else {
                let mut scalar = |c: char| {
                    let word = whole_word && regex_syntax::is_word_character(c);
                    c.encode_utf8(&mut [0; 4])
                        .bytes()
                        .all(|byte| consume(byte, word))
                };
                for (i, c) in text.chars().enumerate() {
                    if i % 256 == 255 && cancelled() {
                        return true;
                    }
                    if !(if sensitive {
                        scalar(c)
                    } else {
                        c.to_lowercase().all(&mut scalar)
                    }) {
                        return true;
                    }
                }
            }
            cells.back_mut().unwrap().end = position;
        }
        if !line.last_cell_was_wrapped() {
            if let Some(count) = pending.take()
                && !on_match(cells.iter().take(count))
            {
                return true;
            }
            if let Some(words) = &mut words {
                words.clear();
            }
            matched = 0;
            position = 0;
            cells.clear();
        }
    }
    pending.is_some_and(|count| !on_match(cells.iter().take(count)))
}
