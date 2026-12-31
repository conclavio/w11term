use super::ScreenId;
use crate::interaction::{Point, WordClass, cell_word_class};
use wezterm_term::{Line, TerminalState};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordMotion {
    NextStart,
    PreviousStart,
    NextEnd,
}

#[derive(Clone, Copy, Debug)]
pub enum WordAction {
    Move(WordMotion),
    Select,
    MatchBracket,
    SelectPair { around: bool },
    SelectQuote { around: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordTarget {
    Move(Point),
    Bracket(Point),
    Select { start: Point, end: Point },
    NoSelection(&'static str),
    Unavailable(&'static str),
}

impl WordAction {
    pub(crate) fn resolve(
        self,
        terminal: &TerminalState,
        generation: u64,
        id: ScreenId,
        cursor: Point,
        count: u16,
        delimiters: &str,
    ) -> Option<WordTarget> {
        if terminal.synchronized_output()
            || !id.matches(terminal, generation)
            || cursor.col >= id.cols
        {
            return None;
        }
        match self {
            Self::Move(motion) => {
                counted_word_target(terminal, generation, id, cursor, motion, count, delimiters)
                    .map(WordTarget::Move)
            }
            Self::Select => select_run(terminal, id.cols, cursor, count, delimiters),
            Self::MatchBracket => super::brackets::jump(terminal, cursor),
            Self::SelectPair { around } => super::brackets::select(terminal, cursor, count, around),
            Self::SelectQuote { around } => super::brackets::select_quote(terminal, cursor, around),
        }
    }
}

impl super::CopyMode {
    pub fn apply_word_target(&mut self, target: WordTarget, frame: &super::Snapshot) {
        match target {
            WordTarget::Move(point) => self.move_to(point, frame),
            WordTarget::Bracket(point) => {
                let from = self.jump_source(frame);
                self.move_to(point, frame);
                self.remember(from);
            }
            WordTarget::Select { start, end } => {
                self.anchor = Some((start, super::Shape::Character));
                self.cursor = end;
                self.reveal_cursor(frame);
            }
            WordTarget::NoSelection(_) => self.anchor = None,
            WordTarget::Unavailable(_) => {}
        }
    }
}

/// Select the run containing either column of the cursor's grapheme. A count
/// extends through further runs, retaining the separators in the selection.
/// Walk only the wrapped prefix and the requested runs, without joining rows.
fn select_run(
    terminal: &TerminalState,
    cols: usize,
    cursor: Point,
    count: u16,
    delimiters: &str,
) -> Option<WordTarget> {
    const BLANK: WordTarget = WordTarget::NoSelection("No word here · Move to text and try again");
    let screen = terminal.screen();
    let origin = screen.stable_row_to_phys(cursor.row)?;
    let prefix = screen
        .physical_lines()
        .take(origin)
        .rev()
        .take_while(|line| line.last_cell_was_wrapped())
        .count();
    let mut previous = WordClass::Whitespace;
    let mut start = cursor;
    let mut end = None;
    let mut remaining = count.max(1);
    for (physical, line) in screen.physical_lines().enumerate().skip(origin - prefix) {
        let row = screen.phys_to_stable_row_index(physical);
        let limit = (cols / wezterm_term::line_width_scale(line)).max(1);
        for cell in line
            .visible_cells()
            .take_while(|cell| cell.cell_index() < limit)
        {
            let point = Point {
                row,
                col: cell.cell_index(),
            };
            let last = Point {
                row,
                col: (point.col + cell.width().max(1)).min(limit) - 1,
            };
            let class = cell_word_class(&cell, delimiters);
            if class != previous {
                if let Some(end) = end {
                    if remaining == 1 {
                        return Some(WordTarget::Select { start, end });
                    }
                    if class != WordClass::Whitespace {
                        remaining -= 1;
                    }
                } else {
                    start = point;
                }
                previous = class;
            }
            if last >= cursor {
                if end.is_none() && (point > cursor || class == WordClass::Whitespace) {
                    return Some(BLANK);
                }
                if class != WordClass::Whitespace {
                    end = Some(last);
                }
            }
        }
        if physical == origin && end.is_none() {
            return Some(BLANK);
        }
        if !line.last_cell_was_wrapped() {
            if remaining == 1 {
                break;
            }
            previous = WordClass::Whitespace;
        }
    }
    end.map(|end| WordTarget::Select { start, end })
}

struct Scan {
    motion: WordMotion,
    previous: WordClass,
    // When looking for the far edge of a run, keep the last grapheme until
    // its neighbor tells us whether the run continues (possibly on another row).
    edge: Option<Point>,
    remaining: u16,
    last: Option<Point>,
}

impl Scan {
    fn stop(&mut self, point: Point) -> Option<Point> {
        self.last = Some(point);
        self.remaining -= 1;
        (self.remaining == 0).then_some(point)
    }

    fn hard_break(&mut self) -> Option<Point> {
        self.previous = WordClass::Whitespace;
        let edge = self.edge.take()?;
        self.stop(edge)
    }

    fn visit(&mut self, point: Point, class: WordClass) -> Option<Point> {
        if class != self.previous {
            self.previous = class;
            if let Some(edge) = self.edge.take()
                && let Some(target) = self.stop(edge)
            {
                return Some(target);
            }
            if self.motion == WordMotion::NextStart && class != WordClass::Whitespace {
                return self.stop(point);
            }
        }
        if self.motion != WordMotion::NextStart && class != WordClass::Whitespace {
            self.edge = Some(point);
        }
        None
    }
}

pub fn word_target(
    terminal: &TerminalState,
    generation: u64,
    id: ScreenId,
    cursor: Point,
    motion: WordMotion,
    delimiters: &str,
) -> Option<Point> {
    counted_word_target(terminal, generation, id, cursor, motion, 1, delimiters)
}

/// Walk retained graphemes in logical copy order, keeping at most one physical
/// row of column indices and word classes, even for an arbitrarily long wrap.
/// If the count exceeds available words, keep the final reachable stop.
pub(crate) fn counted_word_target(
    terminal: &TerminalState,
    generation: u64,
    id: ScreenId,
    cursor: Point,
    motion: WordMotion,
    count: u16,
    delimiters: &str,
) -> Option<Point> {
    let screen = terminal.screen();
    if !id.same_coordinates(terminal, generation)
        || id.history_clear_count != screen.history_clear_count()
        || cursor.col >= id.cols
    {
        return None;
    }
    let start = screen.stable_row_to_phys(cursor.row)?;
    let backwards = motion == WordMotion::PreviousStart;
    let mut scan = Scan {
        motion,
        previous: WordClass::Whitespace,
        edge: None,
        remaining: count.max(1),
        last: None,
    };
    let mut origin = cursor;
    let mut visit_row = |(physical, line): (usize, &Line)| {
        let row = screen.phys_to_stable_row_index(physical);
        // A hard break separates runs even when both rows contain the same class.
        // Walking backward crosses this row's right edge before its cells.
        if backwards
            && physical != start
            && !line.last_cell_was_wrapped()
            && let Some(edge) = scan.hard_break()
        {
            return Some(edge);
        }
        let cells = line
            .visible_cells()
            .take_while(|c| c.cell_index() < id.cols);
        if backwards {
            // The terminal exposes a forward grapheme iterator. Only b needs
            // a row buffer. Skip everything at or to the right of the origin.
            let mut prefix = Vec::new();
            for cell in cells {
                let col = cell.cell_index();
                if physical == start && col + cell.width() > cursor.col {
                    if col <= cursor.col {
                        origin.col = col;
                    }
                    break;
                }
                prefix.push(cell);
            }
            for cell in prefix.into_iter().rev() {
                let point = Point {
                    row,
                    col: cell.cell_index(),
                };
                if let Some(target) = scan.visit(point, cell_word_class(&cell, delimiters)) {
                    return Some(target);
                }
            }
            return None;
        }
        for cell in cells {
            let col = cell.cell_index();
            if physical == start && col <= cursor.col {
                if cursor.col < col + cell.width() {
                    origin.col = col;
                    scan.previous = cell_word_class(&cell, delimiters);
                }
                continue;
            }
            if let Some(target) = scan.visit(Point { row, col }, cell_word_class(&cell, delimiters))
            {
                return Some(target);
            }
        }
        if !line.last_cell_was_wrapped() {
            return scan.hard_break();
        }
        None
    };
    let rows = screen.physical_lines().enumerate();
    let target = if backwards {
        rows.take(start + 1).rev().find_map(&mut visit_row)
    } else {
        rows.skip(start).find_map(&mut visit_row)
    };
    Some(target.or(scan.edge).or(scan.last).unwrap_or(origin))
}
