//! Structural matching in logical terminal order. This is a text motion, not
//! a language parser. Quotation marks and escape characters have no special meaning.
use super::WordTarget;
use crate::{interaction::Point, terminal::visible_cell_text};
use std::ops::ControlFlow;
use wezterm_term::{Line, TerminalState};

// These queries run on the terminal worker. Bound even scans of blank rows
// and deliberately unbalanced text, irrespective of the scrollback setting.
const MAX_ROWS: usize = 4096;
const MAX_CELLS: usize = 256 * 1024;
const MAX_DEPTH: usize = 256;

#[derive(Clone, Copy)]
struct Bracket {
    opening: bool,
    kind: u8,
}

fn bracket(text: &str) -> Option<Bracket> {
    let (opening, kind) = match text {
        "(" => (true, b'('),
        ")" => (false, b'('),
        "[" => (true, b'['),
        "]" => (false, b'['),
        "{" => (true, b'{'),
        "}" => (false, b'{'),
        _ => return None,
    };
    Some(Bracket { opening, kind })
}

fn columns(line: &Line, cols: usize) -> usize {
    (cols / wezterm_term::line_width_scale(line)).max(1)
}

pub(super) fn jump(terminal: &TerminalState, cursor: Point) -> Option<WordTarget> {
    let screen = terminal.screen();
    let origin = screen.stable_row_to_phys(cursor.row)?;
    let line = screen.physical_lines().nth(origin)?;
    if cursor.col >= columns(line, screen.physical_cols) {
        return None;
    }
    let Some(start) = line
        .get_cell(cursor.col)
        .and_then(|cell| bracket(visible_cell_text(&cell)))
    else {
        return Some(WordTarget::Unavailable("Move to a bracket and try again"));
    };
    Some(match mate(terminal, cursor, origin, !start.opening) {
        Some(point) => WordTarget::Bracket(point),
        None => WordTarget::Unavailable("No matching bracket within the scan limits"),
    })
}

pub(super) fn select(
    terminal: &TerminalState,
    cursor: Point,
    count: u16,
    around: bool,
) -> Option<WordTarget> {
    let screen = terminal.screen();
    let origin = screen.stable_row_to_phys(cursor.row)?;
    if cursor.col >= columns(screen.physical_lines().nth(origin)?, screen.physical_cols) {
        return None;
    }
    // Walk past completed siblings, then validate the entire candidate in
    // the forward direction. Starting on either delimiter includes its pair.
    let mut remaining = count.max(1);
    let mut closed = Vec::new();
    let start = scan(terminal, cursor, origin, true, |point, token| {
        if !token.opening {
            if point != cursor {
                if closed.len() == MAX_DEPTH {
                    return ControlFlow::Break(None);
                }
                closed.push(token.kind);
            }
        } else if let Some(kind) = closed.pop() {
            if kind != token.kind {
                return ControlFlow::Break(None);
            }
        } else {
            remaining -= 1;
            if remaining == 0 {
                return ControlFlow::Break(Some(point));
            }
        }
        ControlFlow::Continue(())
    });
    let pair = start.and_then(|start| {
        let row = screen.stable_row_to_phys(start.row)?;
        let end = mate(terminal, start, row, false)?;
        (end >= cursor).then_some((start, end))
    });
    let Some((start, end)) = pair else {
        return Some(WordTarget::NoSelection(
            "No enclosing pair at that depth within the scan limits",
        ));
    };
    Some(selection(terminal, start, end, around))
}

/// Quotes are paired left to right within one retained logical line.
/// A backslash escapes the next grapheme. Ignore apostrophes following
/// letters and digits when looking for the start of a quoted value.
pub(super) fn select_quote(
    terminal: &TerminalState,
    cursor: Point,
    around: bool,
) -> Option<WordTarget> {
    let screen = terminal.screen();
    let origin = screen.stable_row_to_phys(cursor.row)?;
    if cursor.col >= columns(screen.physical_lines().nth(origin)?, screen.physical_cols) {
        return None;
    }
    let Some((start, end)) = quoted_pair(terminal, cursor, origin) else {
        return Some(WordTarget::NoSelection(
            "No matching quotes here within the line scan limits",
        ));
    };
    Some(selection(terminal, start, end, around))
}

fn quoted_pair(terminal: &TerminalState, cursor: Point, origin: usize) -> Option<(Point, Point)> {
    let screen = terminal.screen();
    let prefix = screen
        .physical_lines()
        .take(origin)
        .rev()
        .take(MAX_ROWS)
        .take_while(|line| line.last_cell_was_wrapped())
        .count();
    if prefix == MAX_ROWS {
        return None;
    }
    let mut remaining = MAX_CELLS;
    let mut active = None;
    let mut escaped = false;
    let mut after_word = false;
    for (physical, line) in screen
        .physical_lines()
        .enumerate()
        .skip(origin - prefix)
        .take(MAX_ROWS)
    {
        let row = screen.phys_to_stable_row_index(physical);
        let limit = columns(line, screen.physical_cols);
        remaining = remaining.checked_sub(line.len().min(limit))?;
        for cell in line.visible_cells().take_while(|c| c.cell_index() < limit) {
            let point = Point {
                row,
                col: cell.cell_index(),
            };
            let text = visible_cell_text(&cell);
            if escaped {
                escaped = false;
            } else if text == "\\" {
                escaped = true;
            } else if let [quote @ (b'"' | b'\'' | b'`')] = *text.as_bytes() {
                match active {
                    None if quote != b'\'' || !after_word => active = Some((quote, point)),
                    Some((kind, start)) if kind == quote => {
                        if start <= cursor && cursor <= point {
                            return Some((start, point));
                        }
                        active = None;
                    }
                    _ => {}
                }
            }
            after_word = text.chars().next().is_some_and(char::is_alphanumeric);
            if point >= cursor && active.is_none() {
                return None;
            }
        }
        if !line.last_cell_was_wrapped() {
            break;
        }
    }
    None
}

fn selection(terminal: &TerminalState, start: Point, end: Point, around: bool) -> WordTarget {
    if around {
        return WordTarget::Select { start, end };
    }
    contents(terminal, start, end)
        .unwrap_or(WordTarget::NoSelection("No visible text inside the pair"))
}

// Both endpoints come from a bounded, validated pair. Use grapheme spans
// instead of shifting delimiter columns by one, especially across wraps.
fn contents(terminal: &TerminalState, start: Point, end: Point) -> Option<WordTarget> {
    let screen = terminal.screen();
    let first = screen.stable_row_to_phys(start.row)?;
    let last = screen.stable_row_to_phys(end.row)?;
    let mut left = None;
    let mut right = None;
    for (physical, line) in screen
        .physical_lines()
        .enumerate()
        .take(last + 1)
        .skip(first)
    {
        let row = screen.phys_to_stable_row_index(physical);
        let limit = columns(line, screen.physical_cols);
        for cell in line.visible_cells().take_while(|c| c.cell_index() < limit) {
            let point = Point {
                row,
                col: cell.cell_index(),
            };
            if point <= start || point >= end || visible_cell_text(&cell).trim().is_empty() {
                continue;
            }
            left.get_or_insert(point);
            right = Some(Point {
                row,
                col: (point.col + cell.width().max(1)).min(limit) - 1,
            });
        }
    }
    Some(WordTarget::Select {
        start: left?,
        end: right?,
    })
}

fn mate(terminal: &TerminalState, cursor: Point, origin: usize, backwards: bool) -> Option<Point> {
    let mut stack = Vec::new();
    scan(terminal, cursor, origin, backwards, |point, token| {
        if token.opening != backwards {
            if stack.len() == MAX_DEPTH {
                return ControlFlow::Break(None);
            }
            stack.push(token.kind);
        } else if stack.pop() != Some(token.kind) {
            return ControlFlow::Break(None);
        } else if stack.is_empty() {
            return ControlFlow::Break(Some(point));
        }
        ControlFlow::Continue(())
    })
}

fn scan(
    terminal: &TerminalState,
    cursor: Point,
    origin: usize,
    backwards: bool,
    mut visit: impl FnMut(Point, Bracket) -> ControlFlow<Option<Point>>,
) -> Option<Point> {
    let screen = terminal.screen();
    let mut remaining = MAX_CELLS;
    // The screen exposes forward grapheme iterators. Keep at most one
    // row of bracket positions so the same matcher works in both directions.
    let mut row_brackets = Vec::new();
    let rows = screen.physical_lines().enumerate();
    let rows: Box<dyn Iterator<Item = _> + '_> = if backwards {
        Box::new(rows.take(origin + 1).rev())
    } else {
        Box::new(rows.skip(origin))
    };
    for (physical, line) in rows.take(MAX_ROWS) {
        let row = screen.phys_to_stable_row_index(physical);
        let limit = columns(line, screen.physical_cols);
        remaining = remaining.checked_sub(line.len().min(limit))?;
        row_brackets.clear();
        for cell in line.visible_cells().take_while(|c| c.cell_index() < limit) {
            let point = Point {
                row,
                col: cell.cell_index(),
            };
            if point != cursor && (point < cursor) != backwards {
                continue;
            }
            if let Some(token) = bracket(visible_cell_text(&cell)) {
                row_brackets.push((point, token));
            }
        }
        if backwards {
            row_brackets.reverse();
        }
        for &(point, token) in &row_brackets {
            if let ControlFlow::Break(result) = visit(point, token) {
                return result;
            }
        }
    }
    None
}
