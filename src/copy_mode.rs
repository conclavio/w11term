//! Keyboard selection in retained terminal rows. Coordinates stay logical for copying
//! even when the renderer reorders a row for bidirectional display.
use crate::{
    interaction::{Point, Selection},
    search::{CopyLookup, CopyMatch, LineTarget},
    terminal::Snapshot,
};
use wezterm_term::{KeyModifiers as Mods, TerminalState};

mod brackets;
mod jumps;
mod words;
#[cfg(test)]
use words::counted_word_target;
pub use words::{WordAction, WordMotion, WordTarget, word_target};

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Mark {
    Output,
    Failure,
    Bookmark,
}

impl Mark {
    fn target(self, frame: &Snapshot, row: isize, previous: bool, count: usize) -> Option<isize> {
        if frame.alternate || frame.prompt.is_some() {
            return None;
        }
        let mut rows: Vec<_> = match self {
            Self::Output => frame.command_output_rows().collect(),
            Self::Failure => frame.failed_command_rows.to_vec(),
            Self::Bookmark => frame.scrollback_bookmarks.to_vec(),
        };
        // A later command may have moved the cursor up, or reused a row.
        // Count distinct stops in screen order, relative to the copy cursor.
        rows.sort_unstable();
        rows.dedup();
        if previous {
            let end = rows.partition_point(|&r| r < row);
            rows[..end].get(end.saturating_sub(count)).copied()
        } else {
            let start = rows.partition_point(|&r| r <= row);
            let next = &rows[start..];
            next.get(count - 1).or_else(|| next.last()).copied()
        }
    }

    pub fn unavailable(self, previous: bool) -> &'static str {
        match (self, previous) {
            (Self::Output, true) => "No earlier command output · Requires OSC 133",
            (Self::Output, false) => "No later command output · Requires OSC 133",
            (Self::Failure, true) => "No earlier failed command · Requires OSC 133 exit codes",
            (Self::Failure, false) => "No later failed command · Requires OSC 133 exit codes",
            (Self::Bookmark, true) => "No earlier bookmark",
            (Self::Bookmark, false) => "No later bookmark",
        }
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum CopyKey {
    Digit(u8),
    Backspace,
    Left,
    Down,
    Up,
    Right,
    Home,
    End,
    FirstText,
    LastText,
    PageUp,
    PageDown,
    First,
    Last,
    Word(WordMotion),
    Field(WordMotion),
    SelectWord { field: bool },
    MatchBracket,
    SelectPair { around: bool },
    SelectQuote { around: bool },
    FindMatch { previous: bool },
    Occurrence { previous: bool },
    History { forward: bool },
    Jump { mark: Mark, previous: bool },
    Character,
    Line,
    Block,
    SwapEnds,
    SelectOutput,
    Compose,
    ToggleBookmark,
    Analyze,
    FollowUp,
    Copy,
    CopyOneLine,
    CopyMarkdown,
    PinText,
    CompareText,
    SaveText,
    Help,
    Cancel,
}

impl CopyKey {
    pub fn from_vk(vk: u32, mods: Mods) -> Option<Self> {
        use CopyKey::*;
        if mods.intersects(Mods::ALT | Mods::SUPER) {
            return None;
        }
        if mods.contains(Mods::CTRL) {
            return match vk {
                0x25 if !mods.contains(Mods::SHIFT) => Some(Word(WordMotion::PreviousStart)),
                0x27 if !mods.contains(Mods::SHIFT) => Some(Word(WordMotion::NextStart)),
                0x24 => Some(First),
                0x23 => Some(Last),
                0x43 => Some(Copy),
                0x2d if !mods.contains(Mods::SHIFT) => Some(Copy),
                0x56 if !mods.contains(Mods::SHIFT) => Some(Block),
                0x4f | 0x49 if !mods.contains(Mods::SHIFT) => Some(History {
                    forward: vk == 0x49,
                }),
                _ => None,
            };
        }
        let shift = mods.contains(Mods::SHIFT);
        Some(match vk {
            0x25 | 0x48 => Left,
            0x28 | 0x4a => Down,
            0x26 | 0x4b => Up,
            0x27 | 0x4c => Right,
            0x30..=0x39 if !shift => Digit((vk - 0x30) as u8),
            0x60..=0x69 if !shift => Digit((vk - 0x60) as u8),
            0x08 if !shift => Backspace,
            0x24 | 0x36 if shift => FirstText,
            0x23 if shift => LastText,
            0x24 | 0x30 => Home,
            0x34 if shift => End,
            0x23 => End,
            0x21 => PageUp,
            0x22 => PageDown,
            0x47 if shift => Last,
            0x47 => First,
            0x57 | 0x42 | 0x45 => {
                let motion = match vk {
                    0x57 => WordMotion::NextStart,
                    0x42 => WordMotion::PreviousStart,
                    _ => WordMotion::NextEnd,
                };
                if shift { Field(motion) } else { Word(motion) }
            }
            0x49 => SelectWord { field: shift },
            0x35 if shift => MatchBracket,
            0x54 if !shift => MatchBracket,
            0x55 => SelectPair { around: shift },
            0x51 => SelectQuote { around: shift },
            0x4e => FindMatch { previous: shift },
            0x38 if shift => Occurrence { previous: false },
            0x6a => Occurrence { previous: false },
            0xbd | 0xbb if !shift => History {
                forward: vk == 0xbb,
            },
            0x33 if shift => Occurrence { previous: true },
            0xdb | 0xdd => Jump {
                mark: if shift { Mark::Failure } else { Mark::Output },
                previous: vk == 0xdb,
            },
            0xbc | 0xbe if !shift => Jump {
                mark: Mark::Bookmark,
                previous: vk == 0xbc,
            },
            0x56 if shift => Line,
            0x56 => Character,
            0x52 if !shift => Block,
            0x58 if !shift => SwapEnds,
            0x43 if !shift => SelectOutput,
            0x4d if shift => CopyMarkdown,
            0x4d => ToggleBookmark,
            0x41 if !shift => Analyze,
            0x46 if !shift => FollowUp,
            0x50 if !shift => PinText,
            0x44 if !shift => CompareText,
            0x53 if !shift => SaveText,
            0x4f if !shift => CopyOneLine,
            0x0d | 0x59 => Copy,
            0x70 if !shift => Help,
            0x71 if !shift => Compose,
            0xbf if shift => Help,
            0x1b => Cancel,
            _ => return None,
        })
    }
    pub fn repeats(self) -> bool {
        !matches!(
            self,
            Self::Digit(_)
                | Self::Character
                | Self::Line
                | Self::Block
                | Self::SwapEnds
                | Self::SelectOutput
                | Self::Compose
                | Self::SelectWord { .. }
                | Self::Occurrence { .. }
                | Self::History { .. }
                | Self::MatchBracket
                | Self::SelectPair { .. }
                | Self::SelectQuote { .. }
                | Self::ToggleBookmark
                | Self::Analyze
                | Self::FollowUp
                | Self::Copy
                | Self::CopyOneLine
                | Self::CopyMarkdown
                | Self::PinText
                | Self::CompareText
                | Self::SaveText
                | Self::Help
                | Self::Cancel
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScreenId {
    cols: usize,
    height: usize,
    alternate: bool,
    generation: u64,
    row_epoch: u64,
    history_clear_count: u64,
}

impl From<&Snapshot> for ScreenId {
    fn from(frame: &Snapshot) -> Self {
        Self {
            cols: frame.cols,
            height: frame.rows.len(),
            alternate: frame.alternate,
            generation: frame.connection_generation,
            row_epoch: frame.row_epoch,
            history_clear_count: frame.history_clear_count,
        }
    }
}

impl ScreenId {
    pub(crate) fn matches(self, terminal: &TerminalState, generation: u64) -> bool {
        self.same_coordinates(terminal, generation)
            && self.history_clear_count == terminal.screen().history_clear_count()
    }

    fn same_coordinates(self, terminal: &TerminalState, generation: u64) -> bool {
        let screen = terminal.screen();
        self.generation == generation
            && self.cols == screen.physical_cols
            && self.height == screen.physical_rows
            && self.alternate == terminal.is_alt_screen_active()
            && self.row_epoch == screen.row_epoch()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Shape {
    All { empty_last_row: bool },
    Character,
    Line,
    Block,
}

#[derive(Debug)]
pub struct CopyMode {
    pub screen: ScreenId,
    pub cursor: Point,
    /// Keep the viewport pinned as shell output arrives, including when starting at offset zero.
    pub top: isize,
    pub original_top: Option<isize>,
    anchor: Option<(Point, Shape)>,
    find_hit: Option<CopyMatch>,
    jumps: Box<jumps::History>,
}

impl CopyMode {
    pub fn new(frame: &Snapshot) -> Self {
        let top = frame.first_stable_row;
        let cursor = Point {
            row: if frame.scroll_offset == 0 {
                top + (frame.cursor.y as isize)
                    .clamp(0, frame.rows.len().saturating_sub(1) as isize)
            } else {
                top
            },
            col: if frame.scroll_offset == 0 {
                frame.cursor.x.min(frame.cols.saturating_sub(1))
            } else {
                0
            },
        };
        Self {
            screen: frame.into(),
            cursor,
            top,
            original_top: (frame.scroll_offset != 0).then_some(top),
            anchor: None,
            find_hit: None,
            jumps: Box::default(),
        }
    }

    /// Hand a finished pointer or accessibility selection to the keyboard.
    /// Keep the orientation, including the active corner of a rectangle.
    pub fn from_selection(frame: &Snapshot, selection: &Selection) -> Option<Self> {
        if frame.prompt.is_some() || !selection.can_adjust(frame) {
            return None;
        }
        let mut mode = Self::new(frame);
        let shape = if selection.block {
            Shape::Block
        } else {
            Shape::Character
        };
        mode.anchor = Some((selection.anchor, shape));
        mode.cursor = selection.end;
        if !mode.valid(frame) {
            return None;
        }
        mode.reveal_cursor(frame);
        Some(mode)
    }

    /// Use the exact occurrence from the displayed scan, even if the user has
    /// scrolled it offscreen. A pending rescan has no current line target.
    pub fn from_find_match(frame: &Snapshot) -> Option<Self> {
        let hit = frame.search.as_ref()?.line_target?;
        let mut mode = Self::new(frame);
        mode.set_match(hit.into(), frame).then_some(mode)
    }

    pub fn find_hit(&self) -> Option<LineTarget> {
        self.find_hit.as_ref().map(|current| current.hit)
    }

    pub fn match_lookup(
        &self,
        fresh: bool,
        frame: &Snapshot,
        delimiters: impl FnOnce() -> String,
    ) -> Result<CopyLookup, &'static str> {
        if !fresh {
            return self
                .find_hit
                .clone()
                .map(CopyLookup::Step)
                .ok_or("Start with * or #, or select a match from Find");
        }
        if let Some(selection) = self.selection() {
            return selection
                .find_target(frame)
                .map(CopyLookup::Selection)
                .ok_or("Select text on one logical line");
        }
        Ok(CopyLookup::Word {
            cursor: self.cursor,
            seqno: frame.seqno,
            delimiters: delimiters(),
        })
    }

    pub fn select_match(&mut self, result: impl Into<CopyMatch>, frame: &Snapshot) -> bool {
        let from = self.jump_source(frame);
        let result = result.into();
        if !self.set_match(result.clone(), frame) {
            return false;
        }
        self.remember(from);
        self.keep_scan(&result);
        true
    }

    fn set_match(&mut self, result: CopyMatch, frame: &Snapshot) -> bool {
        let hit = result.hit;
        if frame.prompt.is_some() || !self.valid(frame) || !result.current(frame) {
            return false;
        }
        self.find_hit = Some(result);
        self.anchor = Some((hit.start, Shape::Character));
        self.cursor = hit.end;
        self.reveal_cursor(frame);
        true
    }

    pub fn select_output(&mut self, frame: &Snapshot) -> bool {
        let Some((start, end)) = frame.command_output_at(self.cursor) else {
            return false;
        };
        let live_bottom =
            frame.first_stable_row + frame.scroll_offset as isize + frame.rows.len() as isize;
        if !self.valid(frame) || start.row < frame.oldest_stable_row || end.row >= live_bottom {
            return false;
        }
        self.anchor = Some((start, Shape::Character));
        self.cursor = end;
        self.reveal_cursor(frame);
        true
    }

    /// Retain only stable endpoints. A large history costs no memory until Copy,
    /// when the same bounded plain-text formatter as any keyboard selection runs.
    pub(crate) fn select_all(
        terminal: &TerminalState,
        generation: u64,
        id: ScreenId,
        frame: &Snapshot,
    ) -> Result<Self, &'static str> {
        let screen = terminal.screen();
        if id != frame.into()
            || !id.same_coordinates(terminal, generation)
            || id.history_clear_count != screen.history_clear_count()
        {
            return Err("The terminal changed while selecting");
        }
        let rows = crate::terminal::retained_text_rows(terminal)?;
        let last = rows.end - 1;
        let line = screen
            .physical_lines()
            .nth(last)
            .expect("a screen has at least one row");
        let last_col = line
            .visible_cells()
            .take_while(|cell| cell.cell_index() < screen.physical_cols)
            .filter(|cell| !cell.str().trim_end().is_empty())
            .map(|cell| cell.cell_index() + cell.width().saturating_sub(1))
            .last();
        let mut mode = Self::new(frame);
        mode.anchor = Some((
            Point {
                row: screen.phys_to_stable_row_index(rows.start),
                col: 0,
            },
            Shape::All {
                empty_last_row: last_col.is_none(),
            },
        ));
        mode.cursor = Point {
            row: screen.phys_to_stable_row_index(last),
            col: last_col
                .unwrap_or(0)
                .min(screen.physical_cols.saturating_sub(1)),
        };
        Ok(mode)
    }

    pub fn valid(&self, frame: &Snapshot) -> bool {
        let live_top = frame.first_stable_row + frame.scroll_offset as isize;
        let retained = frame.oldest_stable_row..live_top + frame.rows.len() as isize;
        self.screen == frame.into()
            && retained.contains(&self.cursor.row)
            && self.anchor.is_none_or(|(p, _)| retained.contains(&p.row))
    }

    /// Use the pinned viewport, even when a scroll request is still in flight.
    pub fn cursor_in_lower_half(&self) -> bool {
        self.cursor.row.saturating_sub(self.top) >= self.screen.height.div_ceil(2) as isize
    }

    pub fn instructions(&self) -> String {
        if let Some(hit) = self.find_hit()
            && self.anchor == Some((hit.start, Shape::Character))
            && self.cursor == hit.end
        {
            let scope = if hit.truncated { " in window" } else { "" };
            return format!(
                "Copy mode · Match {} / {}{scope} · n next · N previous · y copy · F1 help",
                hit.index + 1,
                hit.total
            );
        }
        let Some((anchor, shape)) = self.anchor else {
            return "Copy mode · v select · c output · F1 help · Esc exit".into();
        };
        let rows = anchor.row.abs_diff(self.cursor.row).saturating_add(1);
        let kind = match shape {
            Shape::All { .. } if self.screen.alternate => "Alternate screen text selected",
            Shape::All { .. } => "All retained text selected",
            Shape::Character => "Character selection",
            Shape::Line => "Line selection",
            Shape::Block => "Rectangular selection",
        };
        let size = if shape == Shape::Block {
            let cols = anchor.col.abs_diff(self.cursor.col).saturating_add(1);
            format!("{cols} × {rows}")
        } else if rows == 1 {
            "1 row".into()
        } else {
            format!("{rows} rows")
        };
        format!("Copy mode · {kind} · {size} · y copy · F1 help")
    }

    fn toggle_shape(&mut self, shape: Shape) {
        self.anchor = match self.anchor {
            Some((_, active)) if active == shape => None,
            Some((anchor, _)) => Some((anchor, shape)),
            None => Some((self.cursor, shape)),
        };
    }

    pub fn navigate(&mut self, key: CopyKey, frame: &Snapshot) {
        self.navigate_by(key, 1, frame);
    }

    pub fn navigate_by(&mut self, key: CopyKey, count: u16, frame: &Snapshot) {
        use CopyKey::*;
        let count = count.max(1) as isize;
        let height = frame.rows.len().max(1) as isize;
        let last_top = frame.first_stable_row + frame.scroll_offset as isize;
        let last_row = last_top + height - 1;
        let row = usize::try_from(self.cursor.row - frame.first_stable_row).ok();
        let last_col = row
            .and_then(|i| frame.cell_map(i))
            .map_or(frame.cols, |map| map.logical_cols())
            .saturating_sub(1);
        let line = row.and_then(|i| frame.rows.get(i));
        let from =
            matches!(key, First | Last | PageUp | PageDown | Jump { .. }).then(|| self.stop(frame));
        match key {
            Left | Right => {
                self.cursor.col = horizontal(
                    line.map(AsRef::as_ref),
                    self.cursor.col,
                    last_col,
                    key == Right,
                    count as usize,
                );
            }
            Up => self.cursor.row = self.cursor.row.saturating_sub(count),
            Down => self.cursor.row = self.cursor.row.saturating_add(count),
            PageUp => {
                self.cursor.row = self.cursor.row.saturating_sub(height.saturating_mul(count))
            }
            PageDown => {
                self.cursor.row = self.cursor.row.saturating_add(height.saturating_mul(count))
            }
            First => self.cursor.row = frame.oldest_stable_row,
            Last => self.cursor.row = last_row,
            Jump { mark, previous } => {
                let Some(target) = mark.target(frame, self.cursor.row, previous, count as usize)
                else {
                    return;
                };
                self.cursor.row = target;
                if !matches!(self.anchor, Some((_, Shape::Block))) {
                    self.cursor.col = 0;
                }
            }
            Home => self.cursor.col = 0,
            End => self.cursor.col = last_col,
            FirstText | LastText => {
                let Some(line) = line else { return };
                let mut text = line
                    .visible_cells()
                    .take_while(|cell| cell.cell_index() <= last_col)
                    .filter(|cell| {
                        !crate::terminal::visible_cell_text(cell)
                            .chars()
                            .all(char::is_whitespace)
                    });
                // Land on a leading column even if the last grapheme is wide.
                let edge = if key == FirstText {
                    text.next()
                } else {
                    text.last()
                };
                let Some(cell) = edge else { return };
                self.cursor.col = cell.cell_index();
            }
            Character => self.toggle_shape(Shape::Character),
            Line => self.toggle_shape(Shape::Line),
            Block => self.toggle_shape(Shape::Block),
            SwapEnds => {
                if let Some((anchor, _)) = &mut self.anchor {
                    std::mem::swap(anchor, &mut self.cursor);
                    // Exchanging existing endpoints must not convert Select All
                    // into an inclusive character selection at an empty last row.
                    self.reveal_cursor(frame);
                }
                return;
            }
            Digit(_)
            | Backspace
            | Word(_)
            | Field(_)
            | SelectWord { .. }
            | MatchBracket
            | SelectPair { .. }
            | SelectQuote { .. }
            | FindMatch { .. }
            | Occurrence { .. }
            | History { .. }
            | SelectOutput
            | Compose
            | ToggleBookmark
            | Analyze
            | FollowUp
            | Copy
            | CopyOneLine
            | CopyMarkdown
            | PinText
            | CompareText
            | SaveText
            | Help
            | Cancel => return,
        }
        self.move_to(self.cursor, frame);
        if let Some(from) = from {
            self.remember(from);
        }
    }

    pub fn move_to(&mut self, point: Point, frame: &Snapshot) {
        if let Some((_, shape @ Shape::All { .. })) = &mut self.anchor {
            *shape = Shape::Character;
        }
        let height = frame.rows.len().max(1) as isize;
        let last_top = frame.first_stable_row + frame.scroll_offset as isize;
        let row = point
            .row
            .clamp(frame.oldest_stable_row, last_top + height - 1);
        let cols = usize::try_from(row - frame.first_stable_row)
            .ok()
            .and_then(|i| frame.cell_map(i))
            .map_or(frame.cols, |map| map.logical_cols());
        self.cursor = Point {
            row,
            col: point.col.min(cols.saturating_sub(1)),
        };
        self.reveal_cursor(frame);
    }

    pub fn reveal_cursor(&mut self, frame: &Snapshot) {
        let height = frame.rows.len().max(1) as isize;
        let last_top = frame.first_stable_row + frame.scroll_offset as isize;
        self.top = self
            .top
            .clamp(self.cursor.row - height + 1, self.cursor.row)
            .clamp(frame.oldest_stable_row, last_top);
    }

    pub fn selection(&self) -> Option<Selection> {
        let (mut anchor, shape) = self.anchor?;
        let mut end = self.cursor;
        if shape == Shape::Line {
            if anchor.row > end.row {
                std::mem::swap(&mut anchor, &mut end);
            }
            anchor.col = 0;
            end.col = self.screen.cols.saturating_sub(1);
        }
        let mut selection = Selection::new(anchor, shape == Shape::Block, self.screen.alternate);
        selection.end = end;
        selection.end_exclusive = matches!(
            shape,
            Shape::All {
                empty_last_row: true
            }
        );
        selection.active = true;
        selection.dragging = false;
        selection.cols = self.screen.cols;
        Some(selection)
    }
}

// A wide grapheme costs one movement. Walk the row once, accounting for
// skipped columns in travel order, including when starting on a trailing cell.
fn horizontal(
    line: Option<&wezterm_term::Line>,
    from: usize,
    last: usize,
    right: bool,
    count: usize,
) -> usize {
    let mut target = if right {
        from.saturating_add(count).min(last)
    } else {
        from.saturating_sub(count)
    };
    let Some(line) = line else { return target };
    let wide = line
        .visible_cells()
        .filter(|c| c.width() > 1)
        .map(|c| c.cell_index()..c.cell_index() + c.width());
    if right {
        for cell in wide.take_while(|cell| cell.start < last) {
            if cell.start >= target {
                break;
            }
            if cell.end > last {
                return cell.start;
            }
            let skipped = cell.end.saturating_sub(cell.start.max(from) + 1);
            target = (target + skipped).min(last);
        }
    } else {
        // The line exposes only a forward iterator. ASCII rows need no buffer.
        let before: Vec<_> = wide.take_while(|cell| cell.start < from).collect();
        for cell in before.into_iter().rev() {
            if cell.end <= target {
                break;
            }
            target = target.saturating_sub(cell.end.min(from) - cell.start - 1);
        }
    }
    target
}

/// Read the entire selected range from the worker, even if a page jump skipped rows.
pub fn selected_text(
    terminal: &TerminalState,
    generation: u64,
    id: ScreenId,
    selection: Selection,
    trim_block: bool,
) -> Result<String, &'static str> {
    let lines = selected_rows(
        terminal,
        generation,
        id,
        selection.anchor.row,
        selection.end.row,
    )?;
    selection.text_from_rows(lines, trim_block, crate::clipboard::MAX_TEXT)
}

pub(crate) fn selected_rows(
    terminal: &TerminalState,
    generation: u64,
    id: ScreenId,
    anchor: isize,
    end: isize,
) -> Result<impl Iterator<Item = (isize, &wezterm_term::Line)>, &'static str> {
    let screen = terminal.screen();
    if terminal.synchronized_output() {
        return Err("Terminal output is updating; try again after the frame finishes");
    }
    if !id.same_coordinates(terminal, generation) {
        return Err("The terminal changed while selecting");
    }
    let first = anchor.min(end);
    let last = anchor.max(end);
    let (Some(start), Some(end)) = (
        screen.stable_row_to_phys(first),
        screen.stable_row_to_phys(last),
    ) else {
        return Err("Selected text left scrollback");
    };
    if id.history_clear_count != screen.history_clear_count() {
        return Err("The terminal changed while selecting");
    }
    Ok(screen
        .physical_lines()
        .skip(start)
        .take(end - start + 1)
        .enumerate()
        .map(move |(offset, line)| (first + offset as isize, line)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use CopyKey::*;

    fn terminal(input: &str) -> wezterm_term::Terminal {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut t = crate::terminal::create(
            wezterm_term::TerminalSize {
                cols: 8,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        t.advance_bytes(input.as_bytes());
        t
    }
    fn view(t: &TerminalState, offset: usize) -> Snapshot {
        Snapshot::capture(t, None, 1, offset, String::new(), 0)
    }

    #[test]
    fn copy_mode_keeps_reversed_wrapped_selection_and_reveals_the_active_end() {
        let term = terminal("12foobarXYZ!\r\nrow3\r\nrow4\r\nrow5");
        let earlier = view(&term, usize::MAX);
        let mut selection = Selection::new(Point { row: 1, col: 2 }, false, false);
        selection.update(Point { row: 0, col: 2 });
        selection.observe(&earlier);
        selection.finish_drag();
        let frame = view(&term, 0);
        assert!(frame.first_stable_row > selection.end.row);
        let mut mode = CopyMode::from_selection(&frame, &selection).unwrap();
        assert_eq!(mode.top, 0);
        assert_eq!(mode.original_top, None);
        assert_eq!(mode.cursor, selection.end);
        let read = |mode: &CopyMode| {
            selected_text(&term, 0, mode.screen, mode.selection().unwrap(), true).unwrap()
        };
        assert_eq!(read(&mode), "foobarXYZ");
        mode.navigate(Right, &earlier);
        assert_eq!(read(&mode), "oobarXYZ");
        mode.navigate(SwapEnds, &earlier);
        mode.navigate(Left, &earlier);
        assert_eq!(read(&mode), "oobarXY");
    }

    #[test]
    fn copy_mode_keeps_block_corners_and_the_original_scroll_position() {
        let term = terminal("ABCDE\r\nFGHIJ\r\nKLMNO\r\nPQRST");
        let frame = view(&term, 1);
        let mut selection = Selection::new(Point { row: 0, col: 3 }, true, false);
        selection.update(Point { row: 1, col: 1 });
        selection.finish_drag();
        selection.observe(&frame);
        let mut mode = CopyMode::from_selection(&frame, &selection).unwrap();
        assert_eq!(mode.original_top, Some(0));
        assert_eq!(mode.cursor, selection.end);
        assert!(mode.instructions().contains("Rectangular selection"));
        mode.navigate(SwapEnds, &frame);
        assert_eq!(mode.cursor, selection.anchor);
        mode.navigate(Right, &frame);
        let adjusted = mode.selection().unwrap();
        assert!(adjusted.block);
        assert_eq!(
            selected_text(&term, 0, mode.screen, adjusted, true).unwrap(),
            "BCDE\r\nGHIJ"
        );
    }

    #[test]
    fn copy_mode_rejects_unfinished_outdated_or_unavailable_selections() {
        let term = terminal("one\r\ntwo\r\nthree");
        let frame = view(&term, 0);
        let mut selection = Selection::new(Point { row: 0, col: 0 }, false, false);
        selection.update(Point { row: 1, col: 2 });
        selection.observe(&frame);
        let accepts =
            |frame: &Snapshot, s: &Selection| CopyMode::from_selection(frame, s).is_some();
        assert!(!accepts(&frame, &selection));
        selection.finish_drag();
        assert!(accepts(&frame, &selection));
        let mut changed = frame.clone();
        changed.connection_generation += 1;
        assert!(!accepts(&changed, &selection));
        let mut changed = frame.clone();
        changed.row_epoch += 1;
        assert!(!accepts(&changed, &selection));
        let mut changed = frame.clone();
        changed.oldest_stable_row = 1;
        assert!(!accepts(&changed, &selection));
        selection.end.col = frame.cols;
        assert!(!accepts(&frame, &selection));
        selection.end.col = 1;
        selection.end_exclusive = true;
        assert!(!accepts(&frame, &selection));
        selection.end_exclusive = false;
        selection.active = false;
        assert!(!accepts(&frame, &selection));
    }

    #[test]
    fn find_match_selects_the_requested_wrapped_occurrence_and_can_extend_either_end() {
        let term = terminal("aID-雪\r\n12345ID-雪!\r\nb\r\nc\r\nd");
        let mut search = crate::search::Search::default();
        search.configure_with_mode("id-.".into(), false, true, &term, 3);
        search.navigate(1, &term, 0);
        let mut frame = view(&term, 0);
        frame.search = search.snapshot_for_frame(&frame, &term);
        let mut mode = CopyMode::from_find_match(&frame).unwrap();
        let read = |mode: &CopyMode| {
            selected_text(&term, 0, mode.screen, mode.selection().unwrap(), true).unwrap()
        };
        assert_eq!(mode.cursor.row, 2);
        assert_eq!(mode.top, 2);
        assert_eq!(read(&mode), "ID-雪");
        mode.navigate(SwapEnds, &frame);
        mode.navigate(Left, &frame);
        assert_eq!(read(&mode), "5ID-雪");
        mode.navigate(SwapEnds, &frame);
        mode.navigate(Right, &frame);
        assert_eq!(read(&mode), "5ID-雪!");
        search.open = false;
        let next = search
            .step_copy_match(&term, mode.find_hit().unwrap(), 1)
            .unwrap();
        assert!(mode.select_match(next, &frame));
        assert_eq!(mode.top, 0);
        assert_eq!(read(&mode), "ID-雪");
        assert!(mode.instructions().contains("Match 1 / 2"));
        let wrapped = search.step_copy_match(&term, next, -1).unwrap();
        assert!(mode.select_match(wrapped, &frame));
        assert_eq!(mode.cursor.row, 2);
        assert_eq!(read(&mode), "ID-雪");
        assert_eq!(mode.original_top, None);
    }

    #[test]
    fn occurrence_keys_keep_counts_and_do_not_repeat_the_scan_while_held() {
        for (vk, mods, previous) in [
            (0x38, Mods::SHIFT, false),
            (0x33, Mods::SHIFT, true),
            (0x6a, Mods::NONE, false),
        ] {
            let key = Occurrence { previous };
            assert_eq!(CopyKey::from_vk(vk, mods), Some(key));
            assert!(!key.repeats());
            assert_eq!(CopyKey::from_vk(vk, mods | Mods::CTRL), None);
            assert_eq!(CopyKey::from_vk(vk, mods | Mods::ALT), None);
        }
        assert_eq!(CopyKey::from_vk(0x33, Mods::NONE), Some(Digit(3)));
        assert_eq!(CopyKey::from_vk(0x38, Mods::NONE), Some(Digit(8)));
    }

    #[test]
    fn jump_history_checks_the_origin_at_dispatch_even_if_the_destination_is_current() {
        let mut t = terminal("ID\r\nID");
        let frame = view(&t, 0);
        let mut mode = CopyMode::new(&frame);
        mode.move_to(Point { row: 1, col: 0 }, &frame);
        mode.begin_jump(&frame);
        let hit = mode
            .match_lookup(true, &frame, String::new)
            .unwrap()
            .resolve(
                &crate::search::Search::default(),
                &t,
                0,
                mode.screen,
                -1,
                || false,
            )
            .unwrap();
        t.advance_bytes("\rXX");
        let later = view(&t, 0);
        assert!(mode.select_match(hit, &later));
        assert_eq!(mode.cursor.row, 0);
        assert!(!mode.retrace(false, 1, &later));
        assert_eq!(mode.cursor.row, 0);
    }

    #[test]
    fn jump_history_releases_old_private_scans_without_losing_the_selection() {
        let term = terminal("ID\r\nID\r\nID");
        let frame = view(&term, 0);
        let find = crate::search::Search::default();
        let mut mode = CopyMode::new(&frame);
        mode.move_to(Point { row: 0, col: 0 }, &frame);
        for _ in 0..2 {
            let lookup = mode.match_lookup(true, &frame, String::new).unwrap();
            let hit = lookup
                .resolve(&find, &term, 0, mode.screen, 1, || false)
                .unwrap();
            assert!(mode.select_match(hit, &frame));
        }
        assert!(mode.retrace(false, 1, &frame));
        assert_eq!(mode.cursor, Point { row: 1, col: 1 });
        assert_eq!(mode.selection().unwrap().anchor, Point { row: 1, col: 0 });
        assert!(mode.match_lookup(false, &frame, String::new).is_err());
        assert!(mode.retrace(true, 1, &frame));
        assert!(mode.match_lookup(false, &frame, String::new).is_ok());
    }

    #[test]
    fn jump_history_shortcuts_do_not_replace_plain_copy_or_word_selection() {
        for (vk, alias, forward) in [(0x4f, 0xbd, false), (0x49, 0xbb, true)] {
            let key = History { forward };
            assert_eq!(CopyKey::from_vk(vk, Mods::CTRL), Some(key));
            assert_eq!(CopyKey::from_vk(alias, Mods::NONE), Some(key));
            assert!(!key.repeats());
            for modifier in [Mods::SHIFT, Mods::ALT, Mods::SUPER] {
                assert_eq!(CopyKey::from_vk(vk, Mods::CTRL | modifier), None);
                assert_eq!(CopyKey::from_vk(alias, modifier), None);
            }
        }
        assert_eq!(CopyKey::from_vk(0x4f, Mods::NONE), Some(CopyOneLine));
        assert!(!CopyOneLine.repeats());
        for modifier in [Mods::SHIFT, Mods::ALT, Mods::SUPER] {
            assert_eq!(CopyKey::from_vk(0x4f, modifier), None);
        }
        assert_eq!(
            CopyKey::from_vk(0x49, Mods::NONE),
            Some(SelectWord { field: false })
        );
    }

    #[test]
    fn jump_history_restores_the_active_block_corner_and_tracks_a_new_branch() {
        let t = terminal("a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh\r\ni");
        let f = view(&t, 1);
        let mut mode = CopyMode::new(&f);
        mode.navigate(Block, &f);
        mode.navigate(Down, &f);
        mode.navigate_by(Right, 3, &f);
        mode.navigate(SwapEnds, &f);
        let old = (mode.cursor, mode.anchor, mode.top);
        let original = mode.original_top;
        mode.navigate(First, &f);
        mode.navigate(PageDown, &f);
        let middle = mode.cursor;
        mode.navigate(Last, &f);
        let end = (mode.cursor, mode.anchor, mode.top);
        assert!(mode.retrace(false, 3, &f));
        assert_eq!((mode.cursor, mode.anchor, mode.top), old);
        assert!(mode.selection().unwrap().block);
        assert!(!mode.retrace(false, 1, &f));
        assert!(mode.retrace(true, 2, &f));
        assert_eq!(mode.cursor, middle);
        assert!(mode.retrace(true, 9999, &f));
        assert_eq!((mode.cursor, mode.anchor, mode.top), end);
        assert!(mode.retrace(false, 1, &f));
        mode.navigate(
            Jump {
                mark: Mark::Bookmark,
                previous: false,
            },
            &f,
        );
        assert!(mode.retrace(true, 1, &f)); // failed jumps leave Forward alone
        assert!(mode.retrace(false, 1, &f));
        mode.navigate(First, &f);
        assert!(!mode.retrace(true, 1, &f));
        assert_eq!(mode.original_top, original);
    }

    #[test]
    fn jump_history_skips_evicted_and_rewritten_rows_and_cannot_cross_screens() {
        let mut t = terminal("a\r\nb\r\nc\r\nd\r\ne");
        let mut f = view(&t, 0);
        let mut mode = CopyMode::new(&f);
        let initial = mode.cursor;
        mode.navigate(First, &f);
        mode.navigate(Last, &f);
        mode.navigate(Up, &f);
        f.oldest_stable_row = 1;
        assert!(mode.retrace(false, 1, &f));
        assert_eq!(mode.cursor, initial);
        assert!(!mode.retrace(false, 1, &f));

        let mut mode = CopyMode::new(&f);
        mode.navigate(Character, &f);
        mode.navigate(First, &f);
        t.advance_bytes("\rX");
        assert!(!mode.retrace(false, 1, &view(&t, 0)));
        t.advance_bytes("\x1b[?1049h");
        assert!(!mode.retrace(false, 1, &view(&t, 0)));
    }

    #[test]
    fn jump_history_limit_and_select_all_preserve_the_initial_escape_destination() {
        let t = terminal("a\r\nb\r\nc\r\nd\r\ne");
        let f = view(&t, 1);
        let mut mode = CopyMode::new(&f);
        for _ in 0..40 {
            mode.navigate(First, &f);
            mode.navigate(Last, &f);
        }
        let old = mode.cursor;
        let all = CopyMode::select_all(&t, 0, mode.screen, &f).unwrap();
        mode.replace_with_all(all, &f);
        assert!(mode.retrace(false, 1, &f));
        assert_eq!(mode.cursor, old);
        assert!(mode.anchor.is_none());
        for _ in 1..64 {
            assert!(mode.retrace(false, 1, &f));
        }
        assert!(!mode.retrace(false, 1, &f));
        assert_eq!(mode.original_top, Some(f.first_stable_row));
    }

    #[test]
    fn occurrence_search_uses_the_word_then_steps_without_changing_find() {
        let mut term = terminal("ID/1\r\nid/2\r\nID/3\r\nID/4");
        let frame = view(&term, usize::MAX);
        let mut find = crate::search::Search::default();
        find.configure_with_mode("id/[13]".into(), false, true, &term, 1);
        find.open = false;
        let mut mode = CopyMode::new(&frame);
        mode.move_to(Point { row: 0, col: 1 }, &frame);
        let source = mode.match_lookup(true, &frame, || "/".into()).unwrap();
        let hit = source
            .resolve(&find, &term, 0, mode.screen, -1, || false)
            .unwrap();
        assert!(mode.select_match(hit, &frame));
        assert_eq!(mode.cursor, Point { row: 3, col: 1 });
        assert!(mode.instructions().contains("Match 3 / 3"));
        let again = mode.match_lookup(false, &frame, String::new).unwrap();
        let hit = again
            .resolve(&find, &term, 0, mode.screen, 2, || false)
            .unwrap();
        assert!(mode.select_match(hit, &frame));
        assert_eq!(mode.cursor, Point { row: 2, col: 1 });
        assert!(mode.retrace(false, 1, &frame));
        assert!(mode.instructions().contains("Match 3 / 3"));
        assert!(mode.retrace(true, 1, &frame));
        assert!(mode.instructions().contains("Match 2 / 3"));
        assert_eq!(find.query, "id/[13]");
        assert!(!find.open);
        let again = mode.match_lookup(false, &frame, String::new).unwrap();
        term.advance_bytes("\rXX");
        assert!(
            again
                .resolve(&find, &term, 0, mode.screen, 1, || false)
                .is_err()
        );
    }

    #[test]
    fn occurrence_result_rejects_a_rewritten_destination_before_queued_copy() {
        let mut term = terminal("ID\r\nID");
        let frame = view(&term, 0);
        let mut mode = CopyMode::new(&frame);
        mode.move_to(Point { row: 0, col: 0 }, &frame);
        let from = mode.match_lookup(true, &frame, String::new).unwrap();
        let hit = from
            .resolve(
                &crate::search::Search::default(),
                &term,
                0,
                mode.screen,
                1,
                || false,
            )
            .unwrap();
        term.advance_bytes("\rXX");
        assert!(!mode.select_match(hit, &view(&term, 0)));
        assert!(mode.selection().is_none());
    }

    #[test]
    fn occurrence_search_handles_reversed_wraps_and_rejects_invalid_seeds() {
        let mut term = terminal("12345ID-雪!\r\nID-雪!\r\nID-雪!");
        let frame = view(&term, usize::MAX);
        let find = crate::search::Search::default();
        let mut mode = CopyMode::new(&frame);
        mode.anchor = Some((Point { row: 1, col: 2 }, Shape::Character));
        mode.cursor = Point { row: 0, col: 5 };
        let lookup = || mode.match_lookup(true, &frame, String::new).unwrap();
        let hit = lookup()
            .resolve(&find, &term, 0, mode.screen, 1, || false)
            .unwrap();
        assert_eq!(hit.hit.start, Point { row: 2, col: 0 });
        assert_eq!(hit.hit.total, 3);
        assert!(
            lookup()
                .resolve(&find, &term, 1, mode.screen, 1, || false)
                .is_err()
        );
        assert!(
            lookup()
                .resolve(&find, &term, 0, mode.screen, 1, || true)
                .is_err()
        );
        for (text, last) in [
            ("x\x1b[8my\x1b[28m\r\nxy\r\nxy", Point { row: 0, col: 1 }),
            ("x\r\ny\r\nxy", Point { row: 1, col: 0 }),
            ("once", Point { row: 0, col: 3 }),
        ] {
            term = terminal(text);
            let frame = view(&term, 0);
            let mut mode = CopyMode::new(&frame);
            mode.anchor = Some((Point { row: 0, col: 0 }, Shape::Character));
            mode.cursor = last;
            let from = mode.match_lookup(true, &frame, String::new).unwrap();
            assert!(
                from.resolve(&find, &term, 0, mode.screen, 1, || false)
                    .is_err()
            );
        }
    }

    #[test]
    fn next_match_keys_are_local_motions() {
        for (mods, previous) in [(Mods::NONE, false), (Mods::SHIFT, true)] {
            let key = FindMatch { previous };
            assert_eq!(CopyKey::from_vk(0x4e, mods), Some(key));
            assert!(key.repeats());
        }
        assert_eq!(CopyKey::from_vk(0x4e, Mods::CTRL), None);
    }

    #[test]
    fn find_match_masks_concealed_cells_and_rejects_stale_coordinates() {
        let mut term = terminal("a\x1b[8mhidden\x1b[28mz");
        let mut search = crate::search::Search::default();
        search.configure_with_mode("a +z".into(), true, true, &term, 0);
        let mut frame = view(&term, 0);
        frame.search = search.snapshot_for_frame(&frame, &term);
        let mode = CopyMode::from_find_match(&frame).unwrap();
        let selected = selected_text(&term, 0, mode.screen, mode.selection().unwrap(), true);
        assert_eq!(selected.unwrap(), "a      z");
        term.advance_bytes("\rX");
        let mut changed = view(&term, 0);
        changed.search = search.snapshot_for_frame(&changed, &term);
        assert!(CopyMode::from_find_match(&changed).is_none());
    }

    #[test]
    fn select_output_uses_cell_boundaries_across_wraps_and_excludes_both_prompts() {
        let term = terminal(concat!(
            "$ \x1b]133;C\x07abcdefghijk\r\n",
            "second\r\nthird\r\n\x1b]133;D;3\x07$ "
        ));
        let frame = view(&term, 0);
        let mut mode = CopyMode::new(&frame);
        assert!(!mode.select_output(&frame));
        mode.navigate(CopyKey::from_vk(0xdb, Mods::NONE).unwrap(), &frame);
        assert!(mode.select_output(&frame));
        let read = |mode: &CopyMode| {
            selected_text(&term, 0, mode.screen, mode.selection().unwrap(), true).unwrap()
        };
        assert_eq!(read(&mode), "abcdefghijk\r\nsecond\r\nthird");
        mode.navigate(SwapEnds, &frame);
        assert_eq!(mode.cursor, Point { row: 0, col: 2 });
        mode.navigate(Right, &frame);
        assert_eq!(read(&mode), "bcdefghijk\r\nsecond\r\nthird");
        mode.navigate(Down, &frame);
        assert!(mode.select_output(&frame));
        assert_eq!(read(&mode), "abcdefghijk\r\nsecond\r\nthird");
    }

    #[test]
    fn output_selection_follows_the_cell_on_shared_rows_and_rejects_erased_or_empty_output() {
        let mut term = terminal(concat!(
            "\x1b]133;C\x07old\x1b]133;D;0\x07 ",
            "\x1b]133;C\x07new\x1b]133;D;0\x07!\r\n",
            "\x1b]133;C\x07\x1b]133;D;0\x07$"
        ));
        let frame = view(&term, 0);
        let mut mode = CopyMode::new(&frame);
        mode.navigate(Home, &frame);
        assert!(!mode.select_output(&frame));
        for (col, text) in [(2, "old"), (4, "new")] {
            mode.move_to(Point { row: 0, col }, &frame);
            assert!(mode.select_output(&frame));
            let s = mode.selection().unwrap();
            assert_eq!(selected_text(&term, 0, mode.screen, s, true).unwrap(), text);
        }
        let before = mode.cursor;
        term.advance_bytes("\x1b[1;6H\x1b[X");
        assert!(!mode.select_output(&view(&term, 0)));
        assert_eq!(mode.cursor, before);
        mode.navigate(Home, &frame);
        assert!(mode.select_output(&view(&term, 0)));
        term.advance_bytes("\x1b[?1049h");
        assert!(!mode.select_output(&view(&term, 0)));
    }

    #[test]
    fn character_edits_invalidate_only_the_affected_output() {
        for edit in ["\x1b[X", "\x1b[P", "\x1b[@"] {
            let mut term = terminal(concat!(
                "\x1b]133;C\x07old\x1b]133;D;0\x07 ",
                "\x1b]133;C\x07new\x1b]133;D;0\x07",
            ));
            term.advance_bytes("\x1b[1;6H");
            term.advance_bytes(edit);
            let frame = view(&term, 0);
            let mut mode = CopyMode::new(&frame);
            assert!(!mode.select_output(&frame), "{edit:?}");
            mode.navigate(Home, &frame);
            assert!(mode.select_output(&frame));
            let s = mode.selection().unwrap();
            assert_eq!(
                selected_text(&term, 0, mode.screen, s, true).unwrap(),
                "old"
            );
        }
    }

    #[test]
    fn marked_jumps_follow_screen_order_and_retain_the_selection() {
        let mut term = terminal(concat!(
            "head\r\n",
            "\x1b]133;C\x07bad1\x1b]133;D;1\x07\r\n",
            "\x1b]133;C\x07good\x1b]133;D;0\x07\r\n",
            "\x1b]133;C\x07unknown\x1b]133;D\x07\r\n",
            "\x1b]133;C\x07bad2\x1b]133;D;7\x07\r\n",
            "tail"
        ));
        assert!(term.screen_mut().toggle_scrollback_bookmark(0, 1));
        assert!(term.screen_mut().toggle_scrollback_bookmark(3, 2));
        let frame = view(&term, 0);
        let mut mode = CopyMode::new(&frame);
        let key = |vk, mods| CopyKey::from_vk(vk, mods).unwrap();
        mode.navigate(key(0xdb, Mods::SHIFT), &frame);
        assert_eq!(mode.cursor, Point { row: 4, col: 0 });
        mode.navigate(Line, &frame);
        mode.navigate_by(key(0xdb, Mods::NONE), 2, &frame);
        assert_eq!(mode.cursor.row, 2);
        mode.navigate(key(0xdb, Mods::SHIFT), &frame);
        assert_eq!(mode.cursor.row, 1);
        assert_eq!(mode.top, 1);
        let copied = selected_text(&term, 0, mode.screen, mode.selection().unwrap(), true);
        assert_eq!(copied.unwrap(), "bad1\r\ngood\r\nunknown\r\nbad2");
        mode.navigate(key(0xdd, Mods::SHIFT), &frame);
        assert_eq!(mode.cursor.row, 4);
        mode.navigate(Line, &frame);
        mode.navigate(Right, &frame);
        mode.navigate(Block, &frame);
        mode.navigate_by(key(0xbc, Mods::NONE), 7, &frame);
        assert_eq!(mode.cursor, Point { row: 0, col: 1 });
        mode.navigate(key(0xbe, Mods::NONE), &frame);
        assert_eq!(mode.cursor, Point { row: 3, col: 1 });
        assert!(mode.selection().unwrap().block);
        mode.navigate(key(0xdd, Mods::NONE), &frame);
        assert_eq!(mode.cursor, Point { row: 4, col: 1 });
        mode.navigate(key(0xdd, Mods::NONE), &frame);
        assert_eq!(mode.cursor, Point { row: 4, col: 1 });
    }

    #[test]
    fn jumps_count_shared_rows_once_and_stay_on_the_primary_screen() {
        let mut frame = view(&terminal("1\r\n2\r\n3\r\n4\r\n5"), 0);
        frame.failed_command_rows = vec![3, 1, 1, 2].into();
        assert_eq!(Mark::Failure.target(&frame, 4, true, 2), Some(2));
        assert_eq!(Mark::Failure.target(&frame, 0, false, 2), Some(2));
        assert_eq!(Mark::Failure.target(&frame, 1, true, 1), None);
        frame.alternate = true;
        assert_eq!(Mark::Failure.target(&frame, 0, false, 1), None);
        for vk in [0xdb, 0xdd, 0xbc, 0xbe] {
            for mods in [Mods::CTRL, Mods::ALT, Mods::SUPER] {
                assert_eq!(CopyKey::from_vk(vk, mods), None);
            }
        }
    }

    #[test]
    fn select_all_keeps_the_viewport_and_selects_wrapped_unicode_history_through_the_last_cell() {
        let mut t = terminal("123456789\r\n\r\n\x1b[35me\u{301}\x1b[0m\r\nlast界");
        let frame = view(&t, 1);
        let mode = CopyMode::select_all(&t, 0, (&frame).into(), &frame).unwrap();
        let selection = mode.selection().unwrap();
        assert!(mode.valid(&frame));
        assert!(frame.first_stable_row > frame.oldest_stable_row);
        assert_eq!(mode.top, frame.first_stable_row);
        assert_eq!(mode.original_top, Some(mode.top));
        assert_eq!(
            selection.anchor,
            Point {
                row: frame.oldest_stable_row,
                col: 0
            }
        );
        assert_eq!(selection.end.col, 5); // Includes the trailing column of 界.
        let expected = "123456789\r\n\r\ne\u{301}\r\nlast界";
        assert_eq!(crate::terminal::export_text(&t).as_deref(), Ok(expected));
        t.advance_bytes("xy\r\nlater");
        assert!(mode.valid(&view(&t, 0)));
        assert_eq!(
            selected_text(&t, 0, mode.screen, selection, true).as_deref(),
            Ok(expected)
        );
    }

    #[test]
    fn select_all_preserves_intentional_blank_lines_and_only_visits_the_active_screen() {
        let mut t = terminal("");
        let copy = |t: &TerminalState| {
            let frame = view(t, 0);
            let mode = CopyMode::select_all(t, 0, (&frame).into(), &frame).unwrap();
            selected_text(t, 0, mode.screen, mode.selection().unwrap(), true).unwrap()
        };
        assert_eq!(copy(&t), "");
        t.advance_bytes("primary\r\n\r\n");
        assert_eq!(copy(&t), "primary\r\n\r\n");
        let primary = view(&t, 0);
        t.advance_bytes("\x1b[?1049h\x1b[Halt\x1b[3;2H界\x1b[H");
        assert!(CopyMode::select_all(&t, 0, (&primary).into(), &primary).is_err());
        let frame = view(&t, 0);
        let mut mode = CopyMode::select_all(&t, 0, (&frame).into(), &frame).unwrap();
        assert!(mode.instructions().contains("Alternate screen"));
        assert_eq!(copy(&t), "alt\r\n\r\n 界");
        mode.navigate(Left, &frame);
        assert!(mode.instructions().contains("Character selection"));
        t.advance_bytes("\x1b[?1049l");
        assert!(!mode.valid(&view(&t, 0)));
        assert_eq!(copy(&t), "primary\r\n\r\n");
    }

    #[test]
    fn select_all_ending_at_an_empty_row_does_not_grow_when_that_row_receives_output() {
        for initial in ["", "previous\r\n"] {
            let mut t = terminal(initial);
            let frame = view(&t, 0);
            let mut mode = CopyMode::select_all(&t, 0, (&frame).into(), &frame).unwrap();
            let last = mode.cursor;
            mode.navigate(SwapEnds, &frame);
            let selection = mode.selection().unwrap();
            assert_eq!(selection.span(last.row, frame.cols), Some(0..0));
            t.advance_bytes("new");
            assert_eq!(
                selected_text(&t, 0, mode.screen, selection, true).as_deref(),
                Ok(initial)
            );
        }
    }

    #[test]
    fn select_all_rejects_reconnect_clear_and_natural_eviction_even_at_the_same_dimensions() {
        let mut t = crate::terminal::create_with_profile(
            wezterm_term::TerminalSize {
                cols: 8,
                rows: 2,
                ..Default::default()
            },
            tokio::sync::mpsc::unbounded_channel().0,
            1u32.try_into().unwrap(),
            Default::default(),
        );
        t.advance_bytes("one\r\ntwo\r\nthree");
        let frame = view(&t, 0);
        let mode = CopyMode::select_all(&t, 0, (&frame).into(), &frame).unwrap();
        assert!(CopyMode::select_all(&t, 1, mode.screen, &frame).is_err());
        t.advance_bytes("\r\nfour");
        assert!(!mode.valid(&view(&t, 0)));
        assert_eq!(
            selected_text(&t, 0, mode.screen, mode.selection().unwrap(), true),
            Err("Selected text left scrollback")
        );
        let frame = view(&t, 0);
        let mode = CopyMode::select_all(&t, 0, (&frame).into(), &frame).unwrap();
        t.advance_bytes("\x1b[3J");
        assert!(!mode.valid(&view(&t, 0)));
        assert!(CopyMode::select_all(&t, 0, mode.screen, &frame).is_err());
    }

    #[test]
    fn select_all_accepts_the_standard_copy_gestures_in_keyboard_selection() {
        for (vk, mods) in [
            (0x43, Mods::CTRL),
            (0x43, Mods::CTRL | Mods::SHIFT),
            (0x2d, Mods::CTRL),
        ] {
            assert_eq!(CopyKey::from_vk(vk, mods), Some(Copy));
        }
        assert!(!Copy.repeats());
        for (vk, mods) in [
            (0x43, Mods::SHIFT),
            (0x2d, Mods::NONE),
            (0x2d, Mods::CTRL | Mods::SHIFT),
            (0x43, Mods::CTRL | Mods::ALT),
            (0x43, Mods::CTRL | Mods::SUPER),
        ] {
            assert_eq!(CopyKey::from_vk(vk, mods), None);
        }
    }
    #[test]
    fn reverse_line_selection_copies_pages_between_endpoints_and_joins_wrapped_lines() {
        let t =
            terminal("123456789\r\n\x1b[34mblue\x1b[0m\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven");
        let frame = view(&t, 0);
        let mut m = CopyMode::new(&frame);
        m.navigate(Line, &frame);
        m.navigate(PageUp, &frame);
        assert!(m.top < frame.first_stable_row);
        m.navigate(First, &frame);
        let selection = m.selection().unwrap();
        assert_eq!(selection.anchor, Point { row: m.top, col: 0 });
        assert_eq!(
            selected_text(&t, 0, m.screen, selection, true),
            Ok("123456789\r\nblue\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven".into())
        );
        assert_eq!(m.top, frame.oldest_stable_row);
        m.navigate(SwapEnds, &frame);
        assert_eq!(m.top, frame.first_stable_row);
        assert_eq!(
            m.selection().unwrap().anchor,
            Point {
                row: frame.oldest_stable_row,
                col: 0
            }
        );
        m.navigate(Up, &frame);
        assert_eq!(
            selected_text(&t, 0, m.screen, m.selection().unwrap(), true).unwrap(),
            "123456789\r\nblue\r\nthree\r\nfour\r\nfive\r\nsix"
        );
        m.navigate(Line, &frame);
        assert!(m.selection().is_none());
    }
    #[test]
    fn character_selection_keeps_graphemes_and_rejects_an_expired_screen() {
        let t = terminal("a界e\u{301}z");
        let frame = view(&t, 0);
        let mut m = CopyMode::new(&frame);
        for key in [Home, Right, Character, Right] {
            m.navigate(key, &frame);
        }
        assert_eq!(m.cursor.col, 3);
        assert_eq!(
            selected_text(&t, 0, m.screen, m.selection().unwrap(), true),
            Ok("界e\u{301}".into())
        );
        m.navigate(Left, &frame);
        assert_eq!(m.cursor.col, 1);
        let mut evicted = frame.clone();
        evicted.oldest_stable_row = m.cursor.row + 1;
        assert!(!m.valid(&evicted));
        assert!(selected_text(&t, 1, m.screen, m.selection().unwrap(), true).is_err());
    }

    #[test]
    fn block_copies_each_physical_row_with_the_configured_padding() {
        let t = terminal("ab界e\u{301}XYZ123 L \r\nQ\r\n---Z");
        let frame = view(&t, 0);
        let first = Point { row: 0, col: 3 };
        let last = Point { row: 3, col: 5 };
        assert!(first.row < frame.first_stable_row);
        for (anchor, end) in [(first, last), (last, first)] {
            let mut mode = CopyMode::new(&frame);
            mode.move_to(anchor, &frame);
            mode.navigate(Block, &frame);
            mode.move_to(end, &frame);
            let block = mode.selection().unwrap();
            assert!(block.block);
            assert_eq!(block.anchor, anchor);
            for row in first.row..=last.row {
                assert_eq!(block.span(row, frame.cols), Some(3..6));
            }
            // The left edge intersects the second column of 界. The following
            // row is soft-wrapped, and another row has no text in these columns.
            assert_eq!(
                selected_text(&t, 0, mode.screen, block.clone(), true).as_deref(),
                Ok("界e\u{301}X\r\n L\r\n\r\nZ")
            );
            assert_eq!(
                selected_text(&t, 0, mode.screen, block, false).as_deref(),
                Ok("界e\u{301}X\r\n L \r\n   \r\nZ  ")
            );
            mode.navigate(SwapEnds, &frame);
            let swapped = mode.selection().unwrap();
            assert_eq!(mode.cursor, anchor);
            assert_eq!(swapped.anchor, end);
            assert!(swapped.block);
            assert_eq!(
                selected_text(&t, 0, mode.screen, swapped, false).as_deref(),
                Ok("界e\u{301}X\r\n L \r\n   \r\nZ  ")
            );
        }
    }

    #[test]
    fn copy_summary_tracks_the_active_end_and_inclusive_cell_bounds() {
        let t = terminal("first\r\nsecond\r\nthird\r\nfourth\r\nfifth");
        let frame = view(&t, 0);
        let mut mode = CopyMode::new(&frame);
        assert!(mode.cursor_in_lower_half());
        mode.navigate(First, &frame);
        assert!(!mode.cursor_in_lower_half());
        assert!(mode.instructions().contains("F1 help"));
        mode.navigate(Character, &frame);
        assert!(mode.instructions().contains("1 row ·"));
        mode.navigate(Last, &frame);
        assert!(mode.cursor_in_lower_half());
        assert!(mode.instructions().contains("5 rows"));
        mode.navigate(SwapEnds, &frame);
        assert!(!mode.cursor_in_lower_half());
        mode.navigate(Line, &frame);
        assert!(mode.instructions().contains("Line selection · 5 rows"));
        mode.navigate(Block, &frame);
        mode.move_to(
            Point {
                row: mode.top,
                col: 2,
            },
            &frame,
        );
        let size = mode.instructions();
        assert!(size.contains("× 5"));
        mode.navigate(SwapEnds, &frame);
        assert_eq!(mode.instructions(), size);
        assert!(mode.cursor_in_lower_half());
    }

    #[test]
    fn changing_shape_keeps_the_original_anchor_and_toggling_it_off_releases_it() {
        let t = terminal("123456\r\nABCDEF");
        let frame = view(&t, 0);
        let mut mode = CopyMode::new(&frame);
        let anchor = Point { row: 1, col: 2 };
        let end = Point { row: 0, col: 4 };
        mode.move_to(anchor, &frame);
        mode.navigate(Character, &frame);
        mode.move_to(end, &frame);
        mode.navigate(Block, &frame);
        assert!(
            mode.instructions()
                .contains("Rectangular selection · 3 × 2")
        );
        assert_eq!(mode.selection().unwrap().anchor, anchor);
        mode.navigate(Line, &frame);
        let lines = mode.selection().unwrap();
        assert!(!lines.block);
        assert_eq!(lines.span(0, frame.cols), Some(0..frame.cols));
        mode.navigate(Block, &frame);
        assert_eq!(mode.selection().unwrap().span(0, frame.cols), Some(2..5));
        mode.navigate(Character, &frame);
        let linear = mode.selection().unwrap();
        assert!(!linear.block);
        assert_eq!(linear.anchor, anchor);
        assert_eq!(linear.end, end);
        mode.navigate(Block, &frame);
        mode.navigate(Block, &frame);
        assert!(mode.selection().is_none());
        mode.navigate(Block, &frame);
        assert_eq!(mode.selection().unwrap().anchor, end);

        assert_eq!(CopyKey::from_vk(0x52, Mods::NONE), Some(Block));
        assert_eq!(CopyKey::from_vk(0x56, Mods::CTRL), Some(Block));
        assert_eq!(CopyKey::from_vk(0x56, Mods::CTRL | Mods::SHIFT), None);
        assert_eq!(CopyKey::from_vk(0x52, Mods::SHIFT), None);
        assert!(!Block.repeats());
    }
    #[test]
    fn alternate_screen_has_no_history_and_historical_entry_keeps_original_viewport() {
        let mut t = terminal("1\r\n2\r\n3\r\n4\r\n5");
        let f = view(&t, 1);
        let m = CopyMode::new(&f);
        assert_eq!(m.original_top, Some(f.first_stable_row));
        assert_eq!(
            m.cursor,
            Point {
                row: f.first_stable_row,
                col: 0
            }
        );
        t.advance_bytes(b"\x1b[?1049h");
        let alt = view(&t, 0);
        assert!(!m.valid(&alt));
        let mut m = CopyMode::new(&alt);
        for key in [Last, PageDown, First, PageUp] {
            m.navigate(key, &alt);
        }
        assert_eq!(m.top, alt.first_stable_row);
        assert_eq!(m.cursor.row, alt.first_stable_row);
        assert_eq!(CopyKey::from_vk(0x56, Mods::SHIFT), Some(Line));
        assert_eq!(CopyKey::from_vk(0x56, Mods::CTRL), Some(Block));
    }

    #[test]
    fn counted_columns_equal_repeated_keys_with_wide_text_padding_and_both_edges() {
        for input in ["a界e\u{301}z", "ab界界界", "abc", ""] {
            let t = terminal(input);
            let frame = view(&t, 0);
            for start in 0..frame.cols {
                for motion in [Left, Right] {
                    let mut repeated = CopyMode::new(&frame);
                    repeated.move_to(Point { row: 0, col: start }, &frame);
                    for steps in 1..=10 {
                        repeated.navigate(motion, &frame);
                        let mut counted = CopyMode::new(&frame);
                        counted.move_to(Point { row: 0, col: start }, &frame);
                        counted.navigate_by(motion, steps, &frame);
                        assert_eq!(
                            counted.cursor, repeated.cursor,
                            "{input} {start} {steps} {motion:?}"
                        );
                    }
                }
            }
        }

        let t = terminal("ab界界界");
        let frame = view(&t, 0);
        let mut mode = CopyMode::new(&frame);
        mode.navigate(Home, &frame);
        mode.navigate_by(Right, 3, &frame);
        assert_eq!(mode.cursor.col, 4);
        mode.navigate_by(Right, 99, &frame);
        assert_eq!(mode.cursor.col, 6);
        mode.navigate_by(Left, 2, &frame);
        assert_eq!(mode.cursor.col, 2);
    }

    #[test]
    fn counted_vertical_motions_keep_the_anchor_and_clamp_at_history_bounds() {
        let t = terminal(&"abc\r\n".repeat(50));
        let frame = view(&t, 0);
        let mut mode = CopyMode::new(&frame);
        mode.navigate(First, &frame);
        mode.navigate(Line, &frame);
        let first = mode.cursor.row;
        mode.navigate_by(Down, 9, &frame);
        assert_eq!(mode.cursor.row, first + 9);
        let selection = mode.selection().unwrap();
        assert_eq!(
            selected_text(&t, 0, mode.screen, selection, true)
                .unwrap()
                .lines()
                .count(),
            10
        );
        mode.navigate_by(PageUp, 2, &frame);
        assert_eq!(mode.cursor.row, first + 3);
        mode.navigate_by(PageDown, 9999, &frame);
        assert_eq!(mode.cursor.row, frame.first_stable_row + 2);
        mode.navigate_by(Up, 9999, &frame);
        assert_eq!(mode.cursor.row, first);
    }

    #[test]
    fn counted_word_scan_matches_individual_stops_across_hard_breaks_and_wraps() {
        use WordMotion::*;
        let t = terminal("one twoABCDEFGHI\r\nJK\r\n\r\nnext//界x\r\nα β");
        let frame = view(&t, 0);
        let id = (&frame).into();
        for motion in [NextStart, PreviousStart, NextEnd] {
            for row in frame.oldest_stable_row..frame.first_stable_row + 3 {
                for col in 0..frame.cols {
                    let from = Point { row, col };
                    for delimiters in ["/", ""] {
                        let mut point = from;
                        for steps in 1..=12 {
                            point = word_target(&t, 0, id, point, motion, delimiters).unwrap();
                            assert_eq!(
                                counted_word_target(&t, 0, id, from, motion, steps, delimiters),
                                Some(point),
                                "{motion:?} {steps} from {from:?} using {delimiters:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mouse_and_keyboard_use_only_visible_words_for_selection() {
        use WordMotion::*;
        let term = terminal("aa\x1b[8mx/y\x1b[28mbb");
        let frame = view(&term, 0);
        let point = |col| Point { row: 0, col };
        let target = |col, motion| word_target(&term, 0, (&frame).into(), point(col), motion, "/");
        assert_eq!(target(0, NextEnd), Some(point(1)));
        assert_eq!(target(1, NextEnd), Some(point(6)));
        assert_eq!(target(0, NextStart), Some(point(5)));
        assert_eq!(target(5, PreviousStart), Some(point(0)));
        let range = |col| crate::interaction::word_range(&frame, point(col), "/");
        assert_eq!(range(1), 0..2);
        assert_eq!(range(3), 2..5);
        assert_eq!(range(5), 5..7);
    }

    #[test]
    fn word_stops_use_delimiter_runs_and_leading_grapheme_columns() {
        use WordMotion::*;
        let t = terminal("a//界e\u{301} z");
        let id = ScreenId::from(&view(&t, 0));
        let target = |col, motion, delimiters| {
            word_target(&t, 0, id, Point { row: 0, col }, motion, delimiters).map(|p| p.col)
        };
        assert_eq!(target(0, NextStart, "/"), Some(1));
        assert_eq!(target(1, NextEnd, "/"), Some(2));
        assert_eq!(target(1, NextStart, "/"), Some(3));
        assert_eq!(target(5, PreviousStart, "/"), Some(3));
        assert_eq!(target(4, PreviousStart, "/"), Some(1)); // second column of 界
        assert_eq!(target(4, NextEnd, "/"), Some(5)); // e + combining accent
        assert_eq!(target(0, NextEnd, ""), Some(5));
        assert_eq!(target(0, NextStart, ""), Some(7));
        assert_eq!(target(7, NextStart, "/"), Some(7));
        assert_eq!(target(7, NextEnd, "/"), Some(7));
        assert_eq!(target(0, PreviousStart, "/"), Some(0));

        let wrapped = terminal("abcdef界g x");
        let id = ScreenId::from(&view(&wrapped, 0));
        let p = |row, col| Point { row, col };
        let target = |point, motion| word_target(&wrapped, 0, id, point, motion, "");
        assert_eq!(target(p(0, 7), NextEnd), Some(p(1, 0)));
        assert_eq!(target(p(1, 0), PreviousStart), Some(p(0, 0)));
        assert_eq!(target(p(0, 6), NextStart), Some(p(1, 2)));
    }

    #[test]
    fn word_stops_join_soft_wraps_and_cross_empty_hard_rows() {
        use WordMotion::*;
        let t = terminal("one twoABCDEFGHI\r\nJK\r\n\r\nnext");
        let frame = view(&t, 0);
        let p = |row, col| Point { row, col };
        let target =
            |origin, motion| word_target(&t, 0, (&frame).into(), origin, motion, "").unwrap();
        assert_eq!(target(p(0, 4), NextEnd), p(1, 7));
        assert_eq!(target(p(1, 3), PreviousStart), p(0, 4));
        assert_eq!(target(p(0, 4), NextStart), p(2, 0));
        assert_eq!(target(p(1, 7), NextEnd), p(2, 1));
        assert_eq!(target(p(2, 0), PreviousStart), p(0, 4));
        assert_eq!(target(p(2, 7), PreviousStart), p(2, 0)); // blank row padding
        assert_eq!(target(p(2, 7), NextStart), p(4, 0));
        assert_eq!(target(p(3, 0), NextEnd), p(4, 3));
        assert_eq!(target(p(4, 0), PreviousStart), p(2, 0));

        let mut mode = CopyMode::new(&frame);
        mode.move_to(p(0, 4), &frame);
        mode.navigate(Character, &frame);
        mode.move_to(target(mode.cursor, NextEnd), &frame);
        assert_eq!(mode.top, 0);
        assert_eq!(
            selected_text(&t, 0, mode.screen, mode.selection().unwrap(), true).as_deref(),
            Ok("twoABCDEFGHI")
        );
    }

    #[test]
    fn word_queries_require_the_original_screen_and_a_retained_origin() {
        let mut t = terminal("abc");
        let id = ScreenId::from(&view(&t, 0));
        let origin = Point { row: 0, col: 0 };
        let target = |t: &TerminalState, generation, point| {
            word_target(t, generation, id, point, WordMotion::NextEnd, "")
        };
        assert_eq!(target(&t, 0, origin), Some(Point { row: 0, col: 2 }));
        assert_eq!(target(&t, 1, origin), None);
        assert_eq!(target(&t, 0, Point { row: -1, col: 0 }), None);
        assert_eq!(target(&t, 0, Point { row: 0, col: 8 }), None);
        t.advance_bytes(b"\x1b[?1049h");
        assert_eq!(target(&t, 0, origin), None);
        t.advance_bytes(b"\x1b[?1049l");
        assert_eq!(target(&t, 0, origin), None);

        t.advance_bytes(b"\r\n1\r\n2\r\n3\r\n4");
        let id = ScreenId::from(&view(&t, 0));
        let live = Point {
            row: t.screen().visible_row_to_stable_row(0),
            col: 0,
        };
        t.advance_bytes(b"\x1b[3J");
        assert!(t.screen().stable_row_to_phys(origin.row).is_none());
        assert!(t.screen().stable_row_to_phys(live.row).is_some());
        assert_eq!(
            word_target(&t, 0, id, live, WordMotion::NextStart, ""),
            None
        );
        let after_clear = ScreenId::from(&view(&t, 0));
        assert_eq!(
            word_target(&t, 0, after_clear, origin, WordMotion::NextStart, ""),
            None
        );
        assert!(word_target(&t, 0, after_clear, live, WordMotion::NextStart, "").is_some());
    }

    #[test]
    fn exchange_moves_the_active_end_and_preserves_the_original_viewport() {
        let t = terminal("first\r\nsecond\r\nthird\r\nfourth\r\nfifth");
        let frame = view(&t, 1);
        let mut mode = CopyMode::new(&frame);
        let start = mode.cursor;
        mode.navigate(SwapEnds, &frame);
        assert_eq!(mode.cursor, start);
        assert!(mode.selection().is_none());
        mode.navigate(Character, &frame);
        mode.navigate(Last, &frame);
        let end = mode.cursor;
        mode.navigate(SwapEnds, &frame);
        assert_eq!(mode.cursor, start);
        assert_eq!(mode.top, start.row);
        assert_eq!(mode.original_top, Some(start.row));
        mode.navigate(Right, &frame);
        mode.navigate(SwapEnds, &frame);
        assert_eq!(mode.cursor, end);
        assert_eq!(mode.selection().unwrap().anchor.col, 1);
        assert_eq!(
            selected_text(&t, 0, mode.screen, mode.selection().unwrap(), true).unwrap(),
            "econd\r\nthird\r\nfourth\r\nf"
        );
    }

    #[test]
    fn selection_capture_keys_are_explicit_single_presses() {
        assert_eq!(CopyKey::from_vk(0xbf, Mods::SHIFT), Some(Help));
        assert_eq!(CopyKey::from_vk(0xbf, Mods::NONE), None);
        assert_eq!(CopyKey::from_vk(0xbf, Mods::CTRL | Mods::SHIFT), None);
        assert_eq!(CopyKey::from_vk(0x43, Mods::NONE), Some(SelectOutput));
        assert_eq!(CopyKey::from_vk(0x43, Mods::CTRL), Some(Copy));
        assert!(!SelectOutput.repeats());
        assert_eq!(CopyKey::from_vk(0x4d, Mods::NONE), Some(ToggleBookmark));
        assert_eq!(CopyKey::from_vk(0x4d, Mods::SHIFT), Some(CopyMarkdown));
        assert!(!ToggleBookmark.repeats());
        assert!(!CopyMarkdown.repeats());
        for modifier in [Mods::CTRL, Mods::ALT, Mods::SUPER] {
            assert_eq!(CopyKey::from_vk(0x4d, modifier), None);
            assert_eq!(CopyKey::from_vk(0x4d, modifier | Mods::SHIFT), None);
        }
        for (key, action) in [
            (0x70, Help),
            (0x71, Compose),
            (0x41, Analyze),
            (0x46, FollowUp),
            (0x58, SwapEnds),
            (0x50, PinText),
            (0x44, CompareText),
            (0x53, SaveText),
        ] {
            assert_eq!(CopyKey::from_vk(key, Mods::empty()), Some(action));
            assert!(!action.repeats());
            for modifier in [Mods::SHIFT, Mods::CTRL, Mods::ALT, Mods::SUPER] {
                assert_eq!(CopyKey::from_vk(key, modifier), None);
            }
        }
    }

    #[test]
    fn text_edges_skip_indentation_concealed_cells_and_unused_columns() {
        let t = terminal("  a 界  \r\n  \x1b[8mxx\x1b[28m\r\n\x1b[8mx\x1b[28me\u{301}  ");
        let frame = view(&t, 0);
        let mut mode = CopyMode::new(&frame);
        mode.navigate(First, &frame);
        mode.navigate(FirstText, &frame);
        assert_eq!(mode.cursor.col, 2);
        mode.navigate(Character, &frame);
        mode.navigate(LastText, &frame);
        assert_eq!(mode.cursor.col, 4);
        assert_eq!(
            selected_text(&t, 0, mode.screen, mode.selection().unwrap(), true).unwrap(),
            "a 界"
        );
        mode.navigate(Down, &frame);
        let selected = mode.selection().unwrap();
        for key in [FirstText, LastText] {
            mode.navigate(key, &frame);
            assert_eq!(mode.cursor, selected.end);
        }
        mode.navigate(Down, &frame);
        for key in [FirstText, LastText] {
            mode.navigate(End, &frame);
            assert_eq!(mode.cursor.col, 7);
            mode.navigate(key, &frame);
            assert_eq!(mode.cursor.col, 1);
        }
    }

    #[test]
    fn nonblank_edge_chords_keep_the_grid_and_history_shortcuts() {
        for (vk, key, shifted, ctrl) in
            [(0x24, Home, FirstText, First), (0x23, End, LastText, Last)]
        {
            assert_eq!(CopyKey::from_vk(vk, Mods::NONE), Some(key));
            assert_eq!(CopyKey::from_vk(vk, Mods::SHIFT), Some(shifted));
            assert_eq!(CopyKey::from_vk(vk, Mods::CTRL), Some(ctrl));
            assert_eq!(CopyKey::from_vk(vk, Mods::CTRL | Mods::SHIFT), Some(ctrl));
        }
        assert_eq!(CopyKey::from_vk(0x36, Mods::NONE), Some(Digit(6)));
        assert_eq!(CopyKey::from_vk(0x36, Mods::SHIFT), Some(FirstText));
        assert_eq!(CopyKey::from_vk(0x34, Mods::SHIFT), Some(End));
    }

    #[test]
    fn typed_counts_do_not_repeat_or_intercept_modified_digits() {
        for vk in [0x30, 0x31, 0x39, 0x60, 0x69] {
            let key = CopyKey::from_vk(vk, Mods::NONE).unwrap();
            assert!(matches!(key, Digit(_)));
            assert!(!key.repeats());
            for mods in [Mods::CTRL, Mods::ALT, Mods::SUPER] {
                assert_eq!(CopyKey::from_vk(vk, mods), None);
            }
        }
        assert_eq!(CopyKey::from_vk(0x34, Mods::SHIFT), Some(End));
        assert_eq!(CopyKey::from_vk(0x08, Mods::NONE), Some(Backspace));
    }

    #[test]
    fn current_word_uses_the_cursor_grapheme_and_can_cross_retained_soft_wraps() {
        for (content, cursor, count, delimiters, expected) in [
            ("one twoABCDEFGHI\r\nJK", (1, 2), 1, "/", "twoABCDEFGHI"),
            (
                "one twoABCDEFGHI\r\nJK",
                (0, 4),
                2,
                "",
                "twoABCDEFGHI\r\nJK",
            ),
            ("a//界e\u{301} z", (0, 1), 1, "/", "//"),
            ("a//界e\u{301} z", (0, 4), 1, "/", "界e\u{301}"),
            ("a//界e\u{301} z", (0, 4), 1, "", "a//界e\u{301}"),
            ("a//界e\u{301} z", (0, 0), 3, "/", "a//界e\u{301}"),
            ("ab 界 x", (0, 4), 1, "", "界"),
            ("ab 界 x", (0, 0), 99, "", "ab 界 x"),
            ("aa\x1b[8mx/y\x1b[28mbb", (0, 5), 1, "", "bb"),
        ] {
            let t = terminal(content);
            let frame = view(&t, 0);
            let mut mode = CopyMode::new(&frame);
            let target = WordAction::Select
                .resolve(
                    &t,
                    0,
                    mode.screen,
                    Point {
                        row: cursor.0,
                        col: cursor.1,
                    },
                    count,
                    delimiters,
                )
                .unwrap();
            mode.apply_word_target(target, &frame);
            let selection = mode.selection().unwrap();
            if expected == "界" {
                assert_eq!((selection.anchor.col, selection.end.col), (3, 4));
            }
            assert_eq!(
                selected_text(&t, 0, mode.screen, selection, true).unwrap(),
                expected,
                "{content:?} {cursor:?}"
            );
        }
    }

    #[test]
    fn current_word_clears_stale_selections_on_gaps_and_rejects_changing_screens() {
        let mut t = terminal("a \x1b[8mxy\x1b[28mb");
        let frame = view(&t, 0);
        let mut mode = CopyMode::new(&frame);
        let id = mode.screen;
        let select = |t: &TerminalState, generation, col| {
            WordAction::Select.resolve(t, generation, id, Point { row: 0, col }, 1, "")
        };
        for col in [1, 2, 3, 7] {
            mode.navigate(Block, &frame);
            let blank = select(&t, 0, col).unwrap();
            assert!(matches!(blank, WordTarget::NoSelection(_)));
            mode.apply_word_target(blank, &frame);
            assert!(mode.selection().is_none());
        }
        assert_eq!(select(&t, 1, 0), None);
        assert_eq!(select(&t, 0, 8), None);
        t.advance_bytes(b"\x1b[?2026h");
        assert_eq!(select(&t, 0, 0), None);
        t.advance_bytes(b"\x1b[?2026l\x1b[?1049h");
        assert_eq!(select(&t, 0, 0), None);
        for (mods, field) in [(Mods::NONE, false), (Mods::SHIFT, true)] {
            let key = CopyKey::from_vk(0x49, mods).unwrap();
            assert_eq!(key, SelectWord { field });
            assert!(!key.repeats());
        }
        assert_eq!(
            CopyKey::from_vk(0x49, Mods::CTRL),
            Some(History { forward: true })
        );
    }

    #[test]
    fn bracket_jumps_reveal_both_ends_and_keep_the_selection_anchor() {
        let text = "x({[界]}\r\nsecond\r\nthird\r\nfourth)!";
        let t = terminal(text);
        let frame = view(&t, 0);
        let mut mode = CopyMode::new(&frame);
        let start = Point { row: 0, col: 1 };
        let end = Point { row: 3, col: 6 };
        mode.move_to(start, &frame);
        mode.navigate(Character, &frame);
        for (expected, top, selected) in [
            (end, 1, "({[界]}\r\nsecond\r\nthird\r\nfourth)"),
            (start, 0, "("),
        ] {
            let target = WordAction::MatchBracket
                .resolve(&t, 0, mode.screen, mode.cursor, 1, "")
                .unwrap();
            assert_eq!(target, WordTarget::Bracket(expected));
            mode.apply_word_target(target, &frame);
            assert_eq!((mode.cursor, mode.top), (expected, top));
            assert_eq!(
                selected_text(&t, 0, mode.screen, mode.selection().unwrap(), true).unwrap(),
                selected
            );
        }
    }

    #[test]
    fn bracket_jumps_handle_wraps_ignore_concealment_and_reject_crossed_pairs() {
        for (text, col, dest) in [
            ("1234567[雪]", 7, Some((1, 2))),
            ("[a\x1b[8m]\x1b[28mb]", 0, Some((0, 4))),
            ("[a\x1b[8m[\x1b[28mb]", 4, Some((0, 0))),
            ("[a\x1b[8m]\x1b[28mb]", 2, None),
            ("([)]", 0, None),
            ("([)]", 3, None),
            ("{abc", 0, None),
            ("abc", 1, None),
            ("(界)", 2, None),
        ] {
            let t = terminal(text);
            let frame = view(&t, 0);
            let mut mode = CopyMode::new(&frame);
            mode.move_to(Point { row: 0, col }, &frame);
            mode.navigate(Character, &frame);
            let target = WordAction::MatchBracket
                .resolve(&t, 0, mode.screen, mode.cursor, 1, "")
                .unwrap();
            if let Some((row, col)) = dest {
                assert_eq!(target, WordTarget::Bracket(Point { row, col }), "{text:?}");
            } else {
                assert!(matches!(target, WordTarget::Unavailable(_)), "{text:?}");
                let previous = (mode.cursor, mode.anchor);
                mode.apply_word_target(target, &frame);
                assert_eq!((mode.cursor, mode.anchor), previous);
            }
        }
    }

    #[test]
    fn bracket_jumps_are_bounded_and_scoped_to_the_current_screen() {
        let deep = "(".repeat(257) + &")".repeat(257);
        let mut t = terminal(&deep);
        let id = ScreenId::from(&view(&t, 0));
        let jump = |t: &TerminalState, generation, id, col| {
            WordAction::MatchBracket.resolve(t, generation, id, Point { row: 0, col }, 1, "")
        };
        assert!(matches!(
            jump(&t, 0, id, 0),
            Some(WordTarget::Unavailable(_))
        ));
        assert!(matches!(jump(&t, 0, id, 1), Some(WordTarget::Bracket(_))));
        assert_eq!(jump(&t, 1, id, 0), None);
        t.advance_bytes(b"\x1b[?2026h");
        assert_eq!(jump(&t, 0, id, 0), None);
        t.advance_bytes(b"\x1b[?2026l\x1b[?1049h\x1b[H[");
        assert_eq!(jump(&t, 0, id, 0), None);
        let alt = ScreenId::from(&view(&t, 0));
        assert!(matches!(
            jump(&t, 0, alt, 0),
            Some(WordTarget::Unavailable(_))
        ));
        t.advance_bytes(b"]");
        assert_eq!(
            jump(&t, 0, alt, 0),
            Some(WordTarget::Bracket(Point { row: 0, col: 1 }))
        );
        assert_eq!(CopyKey::from_vk(0x35, Mods::NONE), Some(Digit(5)));
        assert_eq!(CopyKey::from_vk(0x35, Mods::SHIFT), Some(MatchBracket));
        assert_eq!(CopyKey::from_vk(0x54, Mods::NONE), Some(MatchBracket));
        assert!(!MatchBracket.repeats());
        for extra in [Mods::CTRL, Mods::ALT, Mods::SUPER] {
            assert_eq!(CopyKey::from_vk(0x35, Mods::SHIFT | extra), None);
            assert_eq!(CopyKey::from_vk(0x54, extra), None);
        }
    }

    #[test]
    fn select_enclosing_pair_from_either_edge_or_inside_and_count_outward() {
        for (text, row, col, depth, around, expected) in [
            ("{[a](b)}", 0, 4, 1, false, "b"),
            ("{[a](b)}", 0, 5, 1, true, "(b)"),
            ("{[a](b)}", 0, 6, 1, false, "b"),
            ("{[a](b)}", 0, 5, 2, false, "[a](b)"),
            ("{[a](b)}", 0, 6, 2, true, "{[a](b)}"),
            ("1234567(界界)", 1, 1, 1, false, "界界"),
            ("a[  雪  ]", 0, 4, 1, false, "雪"),
            ("a[  雪  ]", 0, 4, 1, true, "[  雪  ]"),
            ("[a\x1b[8m)\x1b[28mb]", 0, 1, 1, false, "a b"),
            ("{\r\n one\r\n  two\r\n}", 2, 3, 1, false, "one\r\n  two"),
            (
                "{\r\n one\r\n  two\r\n}",
                1,
                1,
                1,
                true,
                "{\r\n one\r\n  two\r\n}",
            ),
            ("[]", 0, 1, 1, true, "[]"),
        ] {
            let t = terminal(text);
            let frame = view(&t, 0);
            let mut mode = CopyMode::new(&frame);
            let target = WordAction::SelectPair { around }
                .resolve(&t, 0, mode.screen, Point { row, col }, depth, "")
                .unwrap();
            mode.apply_word_target(target, &frame);
            let result =
                selected_text(&t, 0, mode.screen, mode.selection().unwrap(), true).unwrap();
            assert_eq!(result, expected, "{text:?}, column {col}");
        }
    }

    #[test]
    fn failed_pair_selection_clears_previous_range_without_moving_cursor() {
        for (text, col, depth) in [
            ("(a)", 1, 2),
            ("(a) xyz", 4, 1),
            ("([a)]", 2, 1),
            ("[]", 0, 1),
            ("[  ]", 3, 1),
            ("(\x1b[8mx\x1b[28m)", 1, 1),
            ("[a\x1b[8m]", 1, 1),
        ] {
            let t = terminal(text);
            let frame = view(&t, 0);
            let mut mode = CopyMode::new(&frame);
            let point = Point { row: 0, col };
            mode.move_to(point, &frame);
            mode.navigate(Character, &frame);
            let target = WordAction::SelectPair { around: false }
                .resolve(&t, 0, mode.screen, point, depth, "")
                .unwrap();
            assert!(matches!(target, WordTarget::NoSelection(_)), "{text:?}");
            mode.apply_word_target(target, &frame);
            assert!(mode.selection().is_none());
            assert_eq!(mode.cursor, point);
        }
        for (mods, around) in [(Mods::NONE, false), (Mods::SHIFT, true)] {
            let key = CopyKey::from_vk(0x55, mods).unwrap();
            assert_eq!(key, SelectPair { around });
            assert!(!key.repeats());
        }
        assert_eq!(CopyKey::from_vk(0x55, Mods::CTRL), None);
    }

    #[test]
    fn quoted_text_under_cursor_handles_escapes_fields_and_soft_wraps() {
        for (text, row, col, around, expected) in [
            (r#"a="log file" b"#, 0, 2, false, "log file"),
            (r#"a="log file" b"#, 1, 3, true, r#""log file""#),
            (r#""a" "b""#, 0, 5, false, "b"),
            (r#""a\"b""#, 0, 3, false, r#"a\"b"#),
            (r#""a\\" "b""#, 0, 2, true, r#""a\\""#),
            (r#"12345"x\"b""#, 1, 0, false, r#"x\"b"#),
            ("don't 'use me'", 1, 1, false, "use me"),
            ("'x\"y'", 0, 2, true, "'x\"y'"),
            ("`界`", 0, 2, false, "界"),
            ("\"x\x1b[8m\"\x1b[28my\"", 0, 1, false, "x y"),
            ("''", 0, 0, true, "''"),
        ] {
            let t = terminal(text);
            let frame = view(&t, 0);
            let mut mode = CopyMode::new(&frame);
            let target = WordAction::SelectQuote { around }
                .resolve(&t, 0, mode.screen, Point { row, col }, 1, "")
                .unwrap();
            mode.apply_word_target(target, &frame);
            let result =
                selected_text(&t, 0, mode.screen, mode.selection().unwrap(), true).unwrap();
            assert_eq!(result, expected, "{text:?}");
        }
    }

    #[test]
    fn quoted_text_requires_a_visible_pair_on_one_logical_line() {
        for (text, col) in [
            ("''", 0),
            ("'a' 'b'", 3),
            ("'abc", 2),
            ("'a\r\nb'", 1),
            ("\\\"word\"", 2),
            ("'a\x1b[8m'", 1),
            ("'  '", 2),
        ] {
            let t = terminal(text);
            let frame = view(&t, 0);
            let mut mode = CopyMode::new(&frame);
            mode.navigate(Character, &frame);
            let target = WordAction::SelectQuote { around: false }
                .resolve(&t, 0, mode.screen, Point { row: 0, col }, 1, "")
                .unwrap();
            assert!(matches!(target, WordTarget::NoSelection(_)), "{text:?}");
            mode.apply_word_target(target, &frame);
            assert!(mode.selection().is_none());
        }
        for (mods, around) in [(Mods::NONE, false), (Mods::SHIFT, true)] {
            let key = CopyKey::from_vk(0x51, mods).unwrap();
            assert_eq!(key, SelectQuote { around });
            assert!(!key.repeats());
        }
        assert_eq!(CopyKey::from_vk(0x51, Mods::CTRL), None);
        assert_eq!(CopyKey::from_vk(0x51, Mods::ALT), None);
    }

    #[test]
    fn word_key_bindings_preserve_modified_chords() {
        use WordMotion::*;
        for (vk, mods, expected) in [
            (0x57, Mods::NONE, NextStart),
            (0x42, Mods::NONE, PreviousStart),
            (0x45, Mods::NONE, NextEnd),
            (0x27, Mods::CTRL, NextStart),
            (0x25, Mods::CTRL, PreviousStart),
        ] {
            assert_eq!(CopyKey::from_vk(vk, mods), Some(Word(expected)));
            assert!(Word(expected).repeats());
        }
        for (vk, motion) in [(0x57, NextStart), (0x42, PreviousStart), (0x45, NextEnd)] {
            assert_eq!(CopyKey::from_vk(vk, Mods::SHIFT), Some(Field(motion)));
            assert!(Field(motion).repeats());
            for extra in [Mods::CTRL, Mods::ALT, Mods::SUPER] {
                assert_eq!(CopyKey::from_vk(vk, Mods::SHIFT | extra), None);
            }
        }
        assert_eq!(CopyKey::from_vk(0x27, Mods::CTRL | Mods::SHIFT), None);
        assert_eq!(CopyKey::from_vk(0x57, Mods::ALT), None);
    }
}
