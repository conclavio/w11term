#![allow(clippy::range_plus_one)]

use super::*;
use crate::config::BidiMode;
use log::debug;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use termwiz::input::KeyboardEncoding;
use wezterm_surface::SequenceNo;

mod live_command_output;
mod multicell_reflow;
mod multicell_text;
pub use live_command_output::{
    LiveCommandOutput, LiveOutputBatch, LiveOutputCursor, LiveOutputLine,
};
use multicell_reflow::{multicell_regions, reflow_multicell_rows, ReflowPoint};

#[derive(Clone, Copy)]
pub(crate) enum CommandText {
    Input,
    Output,
}

/// Horizontal scale of a DEC line rendition relative to the terminal grid.
pub fn line_width_scale(line: &Line) -> usize {
    if line.is_double_width() || line.is_double_height_top() || line.is_double_height_bottom() {
        2
    } else {
        1
    }
}

pub(crate) fn clip_sized_line(line: &mut Line, cols: usize, seqno: SequenceNo) {
    let limit = (cols / line_width_scale(line)).max(1);
    if line.len() < limit {
        return;
    }
    // Drop a grapheme that overlaps the new edge along with its continuation.
    let split = line.visible_cells().find_map(|cell| {
        let col = cell.cell_index();
        (col < limit && col + cell.width() > limit).then_some(col)
    });
    if let Some(col) = split {
        line.fill_range(col..limit, &Cell::blank(), seqno);
    }
    if line.len() > limit {
        line.resize(limit, seqno);
    }
}

/// Holds the model of a screen.  This can either be the primary screen
/// which includes lines of scrollback text, or the alternate screen
/// which holds no scrollback.  The intent is to have one instance of
/// Screen for each of these things.
#[derive(Debug, Clone)]
pub struct Screen {
    /// Holds the line data that comprises the screen contents.
    /// The buffer starts at viewport height and grows as rows enter history.
    /// The last N lines are the visible lines, with those prior being
    /// the lines that have scrolled off the top of the screen.
    /// Index 0 is the topmost line of the screen/scrollback (depending
    /// on the current window size) and will be the first line to be
    /// popped off the front of the screen when a new line is added that
    /// would otherwise have exceeded the line capacity
    lines: VecDeque<Line>,

    /// Whenever we scroll a line off the top of the scrollback, we
    /// increment this.  We use this offset to translate between
    /// PhysRowIndex and StableRowIndex.
    stable_row_index_offset: usize,
    /// Identifies one interpretation of stable row coordinates. Ordinary output
    /// and natural history eviction preserve it.
    row_epoch: u64,
    // Buffer coordinates change on reflow, while a screen switch only
    // invalidates consumers that track whichever buffer is visible.
    command_output_revision: u64,
    /// Insertion rectangles are valid until a row is moved, reflowed or discarded.
    pub(crate) placement_row_revision: u64,
    /// Invalidates cached Kitty tile lookups when cells or row coordinates can change.
    pub(crate) kitty_grid_revision: u64,
    /// Identifies an explicit history erasure, which preserves surviving row coordinates.
    history_clear_count: u64,
    /// Start of the primary shell's current OSC 133 C/D output range.
    pub(crate) command_start: Option<(StableRowIndex, usize)>,
    // One anchor per retained completed command whose output can be located.
    command_outputs: Vec<CommandOutput>,
    scrollback_bookmarks: Vec<ScrollbackBookmark>,

    /// config so we can access Maximum number of lines of scrollback
    config: Arc<dyn TerminalConfiguration>,

    /// Whether scrollback is allowed; this is another way of saying
    /// that we're the primary rather than the alternate screen.
    allow_scrollback: bool,

    pub(crate) keyboard_stack: Vec<KeyboardEncoding>,

    /// Physical, visible height of the screen (not including scrollback)
    pub physical_rows: usize,
    /// Physical, visible width of the screen
    pub physical_cols: usize,
    pub dpi: u32,

    pub(crate) saved_cursor: Option<SavedCursor>,
}

type CommandPosition = (StableRowIndex, usize);

/// A completed output region in stable screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandOutput {
    pub id: u64,
    pub start: CommandPosition,
    /// Exclusive. Edits can invalidate the range while leaving its start
    /// available to the command history's existing jump action.
    pub end: Option<CommandPosition>,
}

impl CommandOutput {
    pub fn row_span(self) -> (u64, StableRowIndex, StableRowIndex) {
        let start = self.start.0;
        let limit = self.end.map_or(start, |(row, col)| {
            row.saturating_add(isize::from(col != 0))
        });
        (self.id, start, limit.max(start.saturating_add(1)))
    }
}

#[derive(Debug, Clone)]
struct ScrollbackBookmark {
    row: StableRowIndex,
    col: usize,
    id: u64,
    label: Option<String>,
}

impl ScrollbackBookmark {
    fn remap(&mut self, row: StableRowIndex, col: usize) -> Self {
        Self {
            row,
            col,
            id: self.id,
            label: self.label.take(),
        }
    }
}

#[derive(Clone, Copy)]
enum ReflowAnchor {
    Start(usize),
    End(usize),
    Bookmark(usize),
    Viewport,
    Cursor,
}

impl Screen {
    /// Create a new Screen with the specified dimensions.
    /// The Cells in the viewable portion of the screen are set to the
    /// default cell attributes.
    pub fn new(
        size: TerminalSize,
        config: &Arc<dyn TerminalConfiguration>,
        allow_scrollback: bool,
        seqno: SequenceNo,
        bidi_mode: BidiMode,
    ) -> Screen {
        let physical_rows = size.rows.max(1);
        let physical_cols = size.cols.max(1);

        let mut lines = VecDeque::with_capacity(physical_rows);
        for _ in 0..physical_rows {
            let mut line = Line::new(seqno);
            bidi_mode.apply_to_line(&mut line, seqno);
            lines.push_back(line);
        }

        Screen {
            lines,
            config: Arc::clone(config),
            allow_scrollback,
            physical_rows,
            physical_cols,
            stable_row_index_offset: 0,
            row_epoch: Self::next_row_epoch(),
            command_output_revision: 0,
            placement_row_revision: 0,
            kitty_grid_revision: 0,
            history_clear_count: 0,
            command_start: None,
            command_outputs: Vec::new(),
            scrollback_bookmarks: Vec::new(),
            dpi: size.dpi,
            keyboard_stack: vec![],
            saved_cursor: None,
        }
    }

    pub fn full_reset(&mut self) {
        self.invalidate_row_coordinates();
        self.keyboard_stack.clear();
        self.command_start = None;
        self.command_outputs.clear();
        self.scrollback_bookmarks.clear();
        self.saved_cursor = None;
    }

    fn next_row_epoch() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn invalidate_row_coordinates(&mut self) {
        self.command_output_revision = self.command_output_revision.wrapping_add(1);
        self.invalidate_visible_rows();
    }

    pub(crate) fn invalidate_visible_rows(&mut self) {
        self.row_epoch = Self::next_row_epoch();
        self.placement_rows_changed();
        self.kitty_grid_changed();
    }

    pub(crate) fn placement_rows_changed(&mut self) {
        self.placement_row_revision = self.placement_row_revision.wrapping_add(1);
    }

    pub(crate) fn kitty_grid_changed(&mut self) {
        self.kitty_grid_revision = self.kitty_grid_revision.wrapping_add(1);
    }

    pub fn row_epoch(&self) -> u64 {
        self.row_epoch
    }

    pub fn history_clear_count(&self) -> u64 {
        self.history_clear_count
    }

    pub(crate) fn remember_command_output(&mut self, id: u64, end: (VisibleRowIndex, usize)) {
        let Some((row, col)) = self.command_start else {
            return;
        };
        let Some(phys) = self.stable_row_to_phys(row) else {
            return;
        };
        let end = (self.visible_row_to_stable_row(end.0), end.1);
        if (row, col) > end {
            return;
        }
        let line = &self.lines[phys];
        // A C marker at the pending wrap boundary precedes output on the next row.
        let (row, col) =
            if col >= line.len() && line.last_cell_was_wrapped() && phys + 1 < self.lines.len() {
                (row + 1, 0)
            } else {
                (row, col)
            };
        self.command_outputs.push(CommandOutput {
            id,
            start: (row, col),
            end: Some(end),
        });
    }

    pub(crate) fn forget_command_output(&mut self, id: u64) {
        self.command_outputs.retain(|command| command.id != id);
    }

    pub(crate) fn command_output_row(&self, id: u64) -> Option<StableRowIndex> {
        let row = self
            .command_outputs
            .iter()
            .find(|command| command.id == id)?
            .start
            .0;
        self.stable_row_to_phys(row).map(|_| row)
    }

    /// Retained completed-command IDs and the stable rows where their output starts.
    pub fn command_output_rows(&self) -> impl Iterator<Item = (u64, StableRowIndex)> + '_ {
        self.command_output_spans()
            .map(|(id, start, _)| (id, start))
    }

    /// Retained output starts and their exclusive row limits. An invalidated
    /// extent still anchors the original start row, as does an empty command.
    pub fn command_output_spans(
        &self,
    ) -> impl Iterator<Item = (u64, StableRowIndex, StableRowIndex)> + '_ {
        self.retained_command_outputs().map(CommandOutput::row_span)
    }

    /// Include cell boundaries so a selection can exclude a prompt sharing a row.
    pub fn retained_command_outputs(&self) -> impl Iterator<Item = CommandOutput> + '_ {
        self.command_outputs
            .iter()
            .filter(move |command| self.stable_row_to_phys(command.start.0).is_some())
            .copied()
    }

    pub(crate) fn command_output_covering(
        &self,
        row: StableRowIndex,
    ) -> Option<(u64, StableRowIndex)> {
        self.command_outputs.iter().rev().find_map(|command| {
            let start = command.start.0;
            (start < row
                && command.end.is_some_and(|end| (row, 0) < end)
                && self.stable_row_to_phys(start).is_some())
            .then_some((command.id, start))
        })
    }

    fn discard_output_rows(&mut self, rows: Range<PhysRowIndex>) {
        let start = self.phys_to_stable_row_index(rows.start);
        let end = self.phys_to_stable_row_index(rows.end);
        self.scrollback_bookmarks
            .retain(|mark| !(start..end).contains(&mark.row));
        self.command_outputs.retain_mut(|command| {
            if command.start.0 < end && command.end.is_some_and(|p| (start, 0) < p) {
                command.end = None;
            }
            !(start..end).contains(&command.start.0)
        });
    }

    pub(crate) fn discard_erased_output(&mut self, row: PhysRowIndex, cols: &Range<usize>) {
        let row = self.phys_to_stable_row_index(row);
        let max_col = self.physical_cols - 1;
        self.scrollback_bookmarks
            .retain(|mark| mark.row != row || !cols.contains(&mark.col.min(max_col)));
        self.command_outputs.retain_mut(|command| {
            if cols.start < cols.end
                && (row, cols.end) > command.start
                && command.end.is_some_and(|end| (row, cols.start) < end)
            {
                command.end = None;
            }
            command.start.0 != row || !cols.contains(&command.start.1.min(max_col))
        });
    }

    fn retain_output_rows(&mut self) {
        let start = self.phys_to_stable_row_index(0);
        let end = self.phys_to_stable_row_index(self.lines.len());
        self.command_outputs.retain_mut(|command| {
            command.end = command.end.filter(|p| (start..end).contains(&p.0));
            (start..end).contains(&command.start.0)
        });
    }

    fn retain_bookmark_rows(&mut self) {
        let start = self.phys_to_stable_row_index(0);
        let end = self.phys_to_stable_row_index(self.lines.len());
        self.scrollback_bookmarks
            .retain(|mark| (start..end).contains(&mark.row));
    }

    pub fn scrollback_bookmark_rows(&self) -> impl Iterator<Item = StableRowIndex> + '_ {
        self.scrollback_bookmarks().map(|(row, _, _)| row)
    }

    pub fn scrollback_bookmarks(
        &self,
    ) -> impl Iterator<Item = (StableRowIndex, u64, Option<&str>)> + '_ {
        self.scrollback_bookmarks
            .iter()
            .filter(move |mark| self.stable_row_to_phys(mark.row).is_some())
            .map(|mark| (mark.row, mark.id, mark.label.as_deref()))
    }

    pub fn set_scrollback_bookmark_label(&mut self, id: u64, label: Option<String>) -> bool {
        self.retain_bookmark_rows();
        let Some(mark) = self
            .scrollback_bookmarks
            .iter_mut()
            .find(|mark| mark.id == id)
        else {
            return false;
        };
        mark.label = label;
        true
    }

    /// Reflow can put several anchors on one row. Picker edits address only one.
    pub fn remove_scrollback_bookmark(&mut self, id: u64) -> bool {
        self.retain_bookmark_rows();
        let Some(index) = self
            .scrollback_bookmarks
            .iter()
            .position(|mark| mark.id == id)
        else {
            return false;
        };
        self.scrollback_bookmarks.remove(index);
        true
    }

    pub fn toggle_scrollback_bookmark(&mut self, row: StableRowIndex, col: usize) -> bool {
        const MAX_BOOKMARKS: usize = 256;
        if !self.allow_scrollback || self.stable_row_to_phys(row).is_none() {
            return false;
        }
        self.retain_bookmark_rows();
        let first = self
            .scrollback_bookmarks
            .partition_point(|mark| mark.row < row);
        let last = self
            .scrollback_bookmarks
            .partition_point(|mark| mark.row <= row);
        if first != last {
            self.scrollback_bookmarks.drain(first..last);
        } else {
            // A delayed picker action must not affect a new mark on the same row.
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT_BOOKMARK_ID: AtomicU64 = AtomicU64::new(1);
            self.scrollback_bookmarks.insert(
                first,
                ScrollbackBookmark {
                    row,
                    col: col.min(self.physical_cols - 1),
                    id: NEXT_BOOKMARK_ID.fetch_add(1, Ordering::Relaxed),
                    label: None,
                },
            );
            if self.scrollback_bookmarks.len() > MAX_BOOKMARKS {
                self.scrollback_bookmarks.remove(0);
            }
        }
        true
    }

    pub(crate) fn take_command_text(
        &mut self,
        end_row: VisibleRowIndex,
        end_col: usize,
        kind: CommandText,
    ) -> Result<String, &'static str> {
        let (start_row, start_col) = self
            .command_start
            .take()
            .ok_or("No command output marker")?;
        let start = self
            .stable_row_to_phys(start_row)
            .ok_or("Command output left scrollback")?;
        let end = self.phys_row(end_row);
        self.read_command_text((start, start_col), (end, end_col), kind, |_, _, _| {})
    }

    /// Map inclusive Find cells to a UTF-8 byte range in one frozen OSC 133
    /// output. Direct writes may leave both markers in place, so verify the
    /// whole capture, even if the same text occurs elsewhere in it.
    pub fn command_output_range(
        &self,
        id: u64,
        original: &str,
        first: (StableRowIndex, usize),
        last: (StableRowIndex, usize),
    ) -> Option<Range<usize>> {
        let span = self.retained_command_outputs().find(|span| span.id == id)?;
        let end = span.end?;
        if first < span.start || first > last || last >= end {
            return None;
        }
        let right = last.1.checked_add(1)?;
        let mut from = None;
        let mut to = None;
        let current = self
            .read_command_text(
                (self.stable_row_to_phys(span.start.0)?, span.start.1),
                (self.stable_row_to_phys(end.0)?, end.1),
                CommandText::Output,
                |row, cols, bytes| {
                    // Only revisit the two boundary rows. Bytes exclude discarded
                    // right padding and CRLF, and include masked cells as spaces.
                    let stable = self.phys_to_stable_row_index(row);
                    if stable != first.0 && stable != last.0 {
                        return;
                    }
                    let mut offset = bytes.start;
                    for cell in self.lines[row]
                        .visible_cells()
                        .skip_while(|c| c.cell_index() < cols.start)
                        .take_while(|c| c.cell_index() < cols.end)
                    {
                        let next = offset
                            + if cell.attrs().invisible() {
                                cell.width()
                            } else {
                                cell.str().len()
                            };
                        if next > bytes.end {
                            break;
                        }
                        // Neither endpoint can split a wide grapheme.
                        if (stable, cell.cell_index()) == first {
                            from = Some(offset);
                        }
                        if stable == last.0 && cell.cell_index() + cell.width() == right {
                            to = Some(next);
                        }
                        offset = next;
                    }
                },
            )
            .ok()?;
        let range = from?..to?;
        (current == original && !range.is_empty()).then_some(range)
    }

    fn read_command_text(
        &self,
        (start, start_col): (PhysRowIndex, usize),
        (end, end_col): (PhysRowIndex, usize),
        kind: CommandText,
        mut row_bytes: impl FnMut(PhysRowIndex, Range<usize>, Range<usize>),
    ) -> Result<String, &'static str> {
        if (start, start_col) > (end, end_col) || end >= self.lines.len() {
            return Err("Command output is no longer on screen");
        }
        // Match the embedding's plain-text clipboard limit. Never silently
        // substitute a partial command or allocate an unbounded second history.
        let max_bytes = match kind {
            CommandText::Input => 4096,
            CommandText::Output => 1024 * 1024,
        };
        let mut output = String::new();
        for row in start..=end {
            let row_start = output.len();
            let line = &self.lines[row];
            let first = if row == start { start_col } else { 0 };
            let last = if row == end {
                end_col
            } else {
                self.physical_cols
            };
            let hard_break = row < end && !line.last_cell_was_wrapped();
            let mut pending_spaces = 0;
            for cell in line
                .visible_cells()
                .skip_while(|c| c.cell_index() < first)
                .take_while(|c| c.cell_index() < last)
            {
                if cell.attrs().invisible() {
                    // Replacing hidden input with blanks could create a
                    // different command for a future Insert or Save action.
                    if matches!(kind, CommandText::Input) {
                        return Err("Command input includes concealed cells");
                    }
                    pending_spaces += cell.width();
                    continue;
                }
                // Scrollback lines can be padded to the viewport width.
                // Drop trailing padding only where a real newline follows.
                if hard_break && cell.str() == " " {
                    pending_spaces += 1;
                    continue;
                }
                if output.len() + pending_spaces + cell.str().len() > max_bytes {
                    return Err("Command output exceeds the 1 MiB clipboard limit");
                }
                output.extend(std::iter::repeat_n(' ', pending_spaces));
                pending_spaces = 0;
                output.push_str(cell.str());
            }
            if !hard_break && pending_spaces != 0 {
                if output.len() + pending_spaces > max_bytes {
                    return Err("Command output exceeds the 1 MiB clipboard limit");
                }
                output.extend(std::iter::repeat_n(' ', pending_spaces));
            }
            row_bytes(row, first..last, row_start..output.len());
            if hard_break {
                if output.len() + 2 > max_bytes {
                    return Err("Command output exceeds the 1 MiB clipboard limit");
                }
                output.push_str("\r\n");
            }
        }
        Ok(output)
    }

    fn scrollback_size(&self) -> usize {
        if self.allow_scrollback {
            self.config.scrollback_size()
        } else {
            0
        }
    }

    fn rewrap_lines(
        &mut self,
        physical_cols: usize,
        physical_rows: usize,
        cursor_x: usize,
        cursor_y: PhysRowIndex,
        seqno: SequenceNo,
        viewport: &mut Option<StableRowIndex>,
    ) -> (usize, PhysRowIndex) {
        let mut rewrapped = VecDeque::new();
        let capacity = physical_rows + self.scrollback_size();
        let mut discarded = 0;
        let mut logical_line: Option<Line> = None;
        let mut logical_cursor_x: Option<usize> = None;
        let marker = self
            .command_start
            .and_then(|(row, col)| self.stable_row_to_phys(row).map(|row| (row, col)));
        let commands = std::mem::take(&mut self.command_outputs);
        let mut remapped = vec![(None, None); commands.len()];
        let mut outputs = Vec::new();
        for (index, command) in commands.iter().enumerate() {
            if let Some(row) = self.stable_row_to_phys(command.start.0) {
                outputs.push((row, ReflowAnchor::Start(index), command.start.1));
                if let Some((end, col)) = command.end {
                    if let Some(row) = self.stable_row_to_phys(end) {
                        outputs.push((row, ReflowAnchor::End(index), col));
                    }
                }
            }
        }
        if let Some(stable) = viewport.take() {
            if let Some(phys) = self.stable_row_to_phys(stable) {
                // A bookmark can point into a soft wrap. Keep that cell
                // at the top even if its physical row splits again.
                let col = self
                    .scrollback_bookmarks
                    .iter()
                    .find(|mark| mark.row == stable)
                    .map_or(0, |mark| mark.col);
                outputs.push((phys, ReflowAnchor::Viewport, col));
            }
        }
        let mut bookmarks = std::mem::take(&mut self.scrollback_bookmarks);
        for (index, mark) in bookmarks.iter().enumerate() {
            if let Some(row) = self.stable_row_to_phys(mark.row) {
                outputs.push((row, ReflowAnchor::Bookmark(index), mark.col));
            }
        }
        outputs.sort_unstable_by_key(|&(row, _, _)| row);
        let mut outputs = outputs.into_iter().peekable();
        let mut logical_outputs = Vec::new();
        let mut logical_marker = None;
        let mut adjusted_cursor = (cursor_x, cursor_y);

        let num_rows = self.lines.len();
        let mut multicell_regions = multicell_regions(&self.lines).into_iter().peekable();
        let mut lines = self.lines.drain(..).enumerate().peekable();
        while let Some((phys_idx, mut line)) = lines.next() {
            if let Some(region) = multicell_regions.next_if(|region| region.start == phys_idx) {
                let base = discarded + rewrapped.len();
                let mut tracked = Vec::new();
                if let Some((row, col)) = marker.filter(|(row, _)| region.contains(row)) {
                    tracked.push((None, ReflowPoint::new(row, col)));
                }
                if region.contains(&cursor_y) {
                    tracked.push((
                        Some(ReflowAnchor::Cursor),
                        ReflowPoint::new(cursor_y, cursor_x),
                    ));
                }
                while let Some((row, anchor, col)) =
                    outputs.next_if(|(row, _, _)| region.contains(row))
                {
                    tracked.push((Some(anchor), ReflowPoint::new(row, col)));
                }
                tracked.sort_unstable_by_key(|(_, point)| point.source);
                let mut points: Vec<_> = tracked.iter().map(|(_, point)| *point).collect();
                let first = std::iter::once((phys_idx, line));
                let (removed, new_lines) = reflow_multicell_rows(
                    first.chain(lines.by_ref().take(region.len() - 1)),
                    physical_cols,
                    physical_rows,
                    capacity,
                    seqno,
                    &mut points,
                );
                if removed != 0 {
                    discarded += rewrapped.len() + removed;
                    rewrapped.clear();
                }
                rewrapped.extend(new_lines);
                for ((anchor, _), point) in tracked.into_iter().zip(points) {
                    let (row, col) = point.target;
                    let row = base + row;
                    let stable = (self.stable_row_index_offset + row) as StableRowIndex;
                    match anchor {
                        Some(ReflowAnchor::Start(index)) => remapped[index].0 = Some((stable, col)),
                        Some(ReflowAnchor::End(index)) => remapped[index].1 = Some((stable, col)),
                        Some(ReflowAnchor::Viewport) => *viewport = Some(stable),
                        Some(ReflowAnchor::Bookmark(index)) => self
                            .scrollback_bookmarks
                            .push(bookmarks[index].remap(stable, col)),
                        Some(ReflowAnchor::Cursor) => {
                            adjusted_cursor = (col.min(physical_cols - 1), row)
                        }
                        None => self.command_start = Some((stable, col)),
                    }
                }
                let excess = rewrapped.len().saturating_sub(capacity);
                rewrapped.drain(..excess);
                discarded += excess;
                continue;
            }
            line.update_last_change_seqno(seqno);
            let was_wrapped = line.last_cell_was_wrapped();
            let sized = line_width_scale(&line) == 2;
            if let Some((row, col)) = marker {
                if phys_idx == row {
                    logical_marker = Some(logical_line.as_ref().map_or(0, Line::len) + col);
                }
            }
            while let Some((_, anchor, col)) = outputs.next_if(|(row, _, _)| *row == phys_idx) {
                logical_outputs.push((
                    Some(anchor),
                    logical_line.as_ref().map_or(0, Line::len) + col,
                ));
            }

            if was_wrapped {
                line.set_last_cell_was_wrapped(false, seqno);
            }

            let line = match logical_line.take() {
                None => {
                    if phys_idx == cursor_y {
                        logical_cursor_x = Some(cursor_x);
                    }
                    line
                }
                Some(mut prior) => {
                    if phys_idx == cursor_y {
                        logical_cursor_x = Some(cursor_x + prior.len());
                    }
                    prior.append_line(line, seqno);
                    prior
                }
            };

            if was_wrapped
                && !sized
                && lines
                    .peek()
                    .is_some_and(|(_, next)| line_width_scale(next) == 1)
            {
                logical_line.replace(line);
                continue;
            }

            if let Some(x) = logical_cursor_x.take() {
                if sized {
                    adjusted_cursor = (
                        x.min((physical_cols / 2).max(1) - 1),
                        discarded + rewrapped.len(),
                    );
                } else {
                    let num_lines = x / physical_cols;
                    let last_x = x - (num_lines * physical_cols);
                    adjusted_cursor = (last_x, discarded + rewrapped.len() + num_lines);

                    // Special case: if the cursor lands in column zero, we'll
                    // lose track of its logical association with the wrapped
                    // line and it won't resize with the line correctly.
                    // Put it back on the prior line. The cursor is now
                    // technically outside of the viewport width.
                    // A zero logical offset begins a hard-newline row, not a wrapped line.
                    if x > 0 && adjusted_cursor.0 == 0 && adjusted_cursor.1 > 0 {
                        if physical_cols < self.physical_cols {
                            // getting smaller: preserve its original position
                            // on the prior line
                            adjusted_cursor.0 = cursor_x;
                        } else {
                            // getting larger; we were most likely in column 1
                            // or somewhere close. Jump to the end of the
                            // prior line.
                            adjusted_cursor.0 = physical_cols;
                        }
                        adjusted_cursor.1 -= 1;
                    }
                }
            }

            let first_rewrapped = rewrapped.len();
            if sized {
                let mut line = line;
                clip_sized_line(&mut line, physical_cols, seqno);
                rewrapped.push_back(line);
            } else if line.len() <= physical_cols {
                rewrapped.push_back(line);
            } else {
                for line in line.wrap(physical_cols, seqno) {
                    rewrapped.push_back(line);
                }
            }
            for (anchor, mut col) in logical_marker
                .take()
                .map(|col| (None, col))
                .into_iter()
                .chain(logical_outputs.drain(..))
            {
                // Use the actual wrapped lengths: a wide grapheme can move to
                // the next row while there is still a single column available.
                for row in first_rewrapped..rewrapped.len() {
                    let width = rewrapped[row].len();
                    if col < width || row + 1 == rewrapped.len() {
                        let row =
                            (self.stable_row_index_offset + discarded + row) as StableRowIndex;
                        match anchor {
                            Some(ReflowAnchor::Start(index)) => {
                                remapped[index].0 = Some((row, col))
                            }
                            Some(ReflowAnchor::End(index)) => remapped[index].1 = Some((row, col)),
                            Some(ReflowAnchor::Viewport) => *viewport = Some(row),
                            Some(ReflowAnchor::Bookmark(index)) => self
                                .scrollback_bookmarks
                                .push(bookmarks[index].remap(row, col)),
                            Some(ReflowAnchor::Cursor) => unreachable!(),
                            None => self.command_start = Some((row, col)),
                        }
                        break;
                    }
                    col -= width;
                }
            }

            // resize has already pruned blank input rows below the cursor.
            // On the final logical line, prefer dropping unused bottom rows
            // over dropping history, while keeping the cursor's row.
            if phys_idx + 1 == num_rows {
                while rewrapped.len() > capacity
                    && discarded + rewrapped.len() > adjusted_cursor.1 + 1
                    && rewrapped
                        .back()
                        .is_some_and(|line| line_width_scale(line) == 1 && line.is_whitespace())
                {
                    rewrapped.pop_back();
                }
            }
            // Narrowing a screen full of independent log lines can generate
            // many times its history limit. Release each excess prefix now.
            let excess = rewrapped.len().saturating_sub(capacity);
            rewrapped.drain(..excess);
            discarded += excess;
        }
        drop(lines);
        self.lines = rewrapped;
        self.stable_row_index_offset += discarded;
        self.scrollback_bookmarks
            .sort_unstable_by_key(|mark| (mark.row, mark.col, mark.id));
        self.command_outputs = commands
            .into_iter()
            .zip(remapped)
            .filter_map(|(old, (start, end))| {
                Some(CommandOutput {
                    id: old.id,
                    start: start?,
                    end,
                })
            })
            .collect();
        self.retain_output_rows();

        adjusted_cursor
    }

    /// Resize the physical, viewable portion of the screen
    pub fn resize(
        &mut self,
        size: TerminalSize,
        cursor: CursorPosition,
        seqno: SequenceNo,
        is_conpty: bool,
    ) -> CursorPosition {
        self.resize_with_viewport(size, cursor, seqno, is_conpty, &mut None)
    }

    pub(crate) fn resize_with_viewport(
        &mut self,
        size: TerminalSize,
        cursor: CursorPosition,
        seqno: SequenceNo,
        is_conpty: bool,
        viewport: &mut Option<StableRowIndex>,
    ) -> CursorPosition {
        let physical_rows = size.rows.max(1);
        let physical_cols = size.cols.max(1);

        if physical_rows == self.physical_rows
            && physical_cols == self.physical_cols
            && size.dpi == self.dpi
        {
            return cursor;
        }
        log::debug!(
            "resize screen to {physical_cols}x{physical_rows} dpi={}",
            size.dpi
        );
        self.dpi = size.dpi;
        if physical_cols != self.physical_cols || physical_rows != self.physical_rows {
            self.invalidate_row_coordinates();
            let primary_reflow = self.allow_scrollback && physical_cols != self.physical_cols;
            if !primary_reflow
                && (physical_cols < self.physical_cols || physical_rows < self.physical_rows)
            {
                self.clip_multicell_text(physical_cols, physical_rows, seqno);
            }
        } else {
            // A DPI-only resize still prunes and can replace retained rows.
            self.kitty_grid_changed();
        }

        // pre-prune blank lines that range from the cursor position to the end of the display;
        // this avoids growing the scrollback size when rapidly switching between normal and
        // maximized states.
        let cursor_phys = self.phys_row(cursor.y);
        for _ in cursor_phys + 1..self.lines.len() {
            if self
                .lines
                .back()
                .is_some_and(|line| line_width_scale(line) == 1 && line.is_whitespace())
            {
                self.lines.pop_back();
            }
        }
        self.retain_output_rows();

        let old_origin = self.stable_row_index_offset;
        let (cursor_x, cursor_y) = if physical_cols != self.physical_cols {
            // Check to see if we need to rewrap lines that were
            // wrapped due to reaching the right hand side of the terminal.
            // For each one that we find, we need to join it with its
            // successor and then re-split it.
            // We only do this for the primary, and not for the alternate
            // screen (hence the check for allow_scrollback), to avoid
            // conflicting screen updates with full screen apps.
            if self.allow_scrollback {
                self.rewrap_lines(
                    physical_cols,
                    physical_rows,
                    cursor.x,
                    cursor_phys,
                    seqno,
                    viewport,
                )
            } else {
                for line in &mut self.lines {
                    if physical_cols < self.physical_cols {
                        // Do a simple prune of the lines instead
                        if line_width_scale(line) == 2 {
                            clip_sized_line(line, physical_cols, seqno);
                        } else {
                            line.resize(physical_cols, seqno);
                        }
                    } else {
                        // otherwise: invalidate them
                        line.update_last_change_seqno(seqno);
                    }
                }
                (cursor.x, cursor_phys)
            }
        } else {
            (cursor.x, cursor_phys)
        };

        // If we resized wider and the rewrap resulted in fewer
        // lines than the viewport size, or we resized taller,
        // pad us back out to the viewport size
        while self.lines.len() < physical_rows {
            // FIXME: borrow bidi mode from line
            self.lines.push_back(Line::new(seqno));
        }

        // cursor_y is measured from the pre-resize origin so ConPTY can
        // preserve its viewport position even when reflow evicts old rows.
        let rows_from_old_origin = self.lines.len() + (self.stable_row_index_offset - old_origin);
        let new_cursor_y;

        // true if a resize operation should consider rows that have
        // made it to scrollback as being immutable.
        // When immutable, the resize operation will pad out the screen height
        // with additional blank rows and due to implementation details means
        // that the user will need to scroll back the scrollbar post-resize
        // than they would otherwise.
        //
        // When mutable, resizing the window taller won't add extra rows;
        // instead the resize will tend to have "bottom gravity" meaning that
        // making the window taller will reveal more history than in the other
        // mode.
        //
        // mutable is generally speaking a nicer experience.
        //
        // On Windows, the PTY layer doesn't play well with a mutable scrollback,
        // frequently moving the cursor up to high and erasing portions of the
        // screen.
        //
        // This behavior only happens with the windows pty layer; it doesn't
        // manifest when using eg: ssh directly to a remote unix system.
        let resize_preserves_scrollback = is_conpty;

        if resize_preserves_scrollback {
            new_cursor_y = cursor
                .y
                .saturating_add(cursor_y as i64)
                .saturating_sub(cursor_phys as i64)
                .max(0);

            // We need to ensure that the bottom of the screen has sufficient lines;
            // we use simple subtraction of physical_rows from the bottom of the lines
            // array to define the visible region.  Our resize operation may have
            // temporarily violated that, which can result in the cursor unintentionally
            // moving up into the scrollback and damaging the output
            let required_num_rows_after_cursor =
                physical_rows.saturating_sub(new_cursor_y as usize);
            let actual_num_rows_after_cursor = rows_from_old_origin.saturating_sub(cursor_y);
            for _ in actual_num_rows_after_cursor..required_num_rows_after_cursor {
                // FIXME: borrow bidi mode from line
                self.lines.push_back(Line::new(seqno));
            }
        } else {
            // Compute the new cursor location; this is logically the inverse
            // of the phys_row() function, but given the revised cursor_y
            // (the rewrap adjusted physical row of the cursor).  This
            // computes its new VisibleRowIndex given the new viewport size.
            new_cursor_y = cursor_y as VisibleRowIndex
                - (rows_from_old_origin as VisibleRowIndex - physical_rows as VisibleRowIndex);
        }

        // Reflow and height changes can create history without a scroll_up.
        // Dropping from the front preserves the cursor relative to the viewport.
        let capacity = physical_rows + self.scrollback_size();
        let excess = self.lines.len().saturating_sub(capacity);
        self.lines.drain(..excess);
        self.stable_row_index_offset += excess;
        // A tall viewport or a single long rewrapped line can leave a large
        // allocation. Release storage beyond the deque's usual growth slack.
        if self.lines.capacity() > capacity.saturating_mul(2) {
            self.lines.shrink_to(capacity);
        }
        self.physical_rows = physical_rows;
        self.physical_cols = physical_cols;
        self.retain_bookmark_rows();
        CursorPosition {
            x: cursor_x,
            y: new_cursor_y.clamp(0, physical_rows as VisibleRowIndex - 1),
            shape: cursor.shape,
            visibility: cursor.visibility,
            seqno,
        }
    }

    /// Get mutable reference to a line, relative to start of scrollback.
    #[inline]
    pub fn line_mut(&mut self, idx: PhysRowIndex) -> &mut Line {
        &mut self.lines[idx]
    }

    pub(crate) fn line_width_scale(&self, row: VisibleRowIndex) -> usize {
        self.lines
            .get(self.phys_row(row))
            .map_or(1, line_width_scale)
    }

    pub(crate) fn logical_cols(&self, row: VisibleRowIndex) -> usize {
        (self.physical_cols / self.line_width_scale(row)).max(1)
    }

    pub(crate) fn reset_visible_line_renditions(&mut self, seqno: SequenceNo) {
        self.kitty_grid_changed();
        let start = self.phys_row(0);
        for line in self.lines.iter_mut().skip(start) {
            if line_width_scale(line) > 1 {
                clip_sized_line(line, self.physical_cols, seqno);
                line.set_single_width(seqno);
            }
        }
    }

    /// Returns the number of occupied rows of scrollback
    pub fn scrollback_rows(&self) -> usize {
        self.lines.len()
    }

    /// Sets a line dirty.  The line is relative to the visible origin.
    #[inline]
    pub fn dirty_line(&mut self, idx: VisibleRowIndex, seqno: SequenceNo) {
        let line_idx = self.phys_row(idx);
        if line_idx < self.lines.len() {
            self.lines[line_idx].update_last_change_seqno(seqno);
        }
    }

    /// Returns a copy of the visible lines in the screen (no scrollback)
    #[cfg(test)]
    pub fn visible_lines(&self) -> Vec<Line> {
        let line_idx = self.lines.len() - self.physical_rows;
        let mut lines = Vec::new();
        for line in self.lines.iter().skip(line_idx) {
            if lines.len() >= self.physical_rows {
                break;
            }
            lines.push(line.clone());
        }
        lines
    }

    /// Returns a copy of the lines in the screen (including scrollback)
    #[cfg(test)]
    pub fn all_lines(&self) -> Vec<Line> {
        self.lines.iter().map(|l| l.clone()).collect()
    }

    pub fn insert_cell(
        &mut self,
        x: usize,
        y: VisibleRowIndex,
        right_margin: usize,
        seqno: SequenceNo,
    ) {
        self.erase_multicell_text(y..y + 1, x..right_margin, seqno);
        let phys_cols = self.physical_cols;

        let line_idx = self.phys_row(y);
        let line = self.line_mut(line_idx);
        line.update_last_change_seqno(seqno);
        let col = right_margin.saturating_sub(2);
        if line_width_scale(line) > 1
            && right_margin >= 2
            && x <= col
            && right_margin <= line.len()
            && line.cells_mut_for_attr_changes_only()[col].width() > 1
        {
            // Inserting here would push this grapheme's continuation past the margin.
            line.fill_range(col..right_margin, &Cell::blank(), seqno);
        }
        line.insert_cell(x, Cell::default(), right_margin, seqno);
        if line.len() > phys_cols {
            // Don't allow the line width to grow beyond
            // the physical width
            line.resize(phys_cols, seqno);
        }
    }

    pub fn erase_cell(
        &mut self,
        x: usize,
        y: VisibleRowIndex,
        right_margin: usize,
        seqno: SequenceNo,
        blank_attr: CellAttributes,
    ) {
        self.erase_multicell_text(y..y + 1, x..right_margin, seqno);
        let line_idx = self.phys_row(y);
        let line = self.line_mut(line_idx);
        line.erase_cell_with_margin(x, right_margin, seqno, blank_attr);
    }

    /// Set a cell.  the x and y coordinates are relative to the visible screeen
    /// origin.  0,0 is the top left.
    pub fn set_cell(&mut self, x: usize, y: VisibleRowIndex, cell: &Cell, seqno: SequenceNo) {
        let line_idx = self.phys_row(y);
        self.erase_multicell_text_in_row(line_idx, x..x + cell.width().max(1), seqno);
        //debug!("set_cell x={} y={} phys={} {:?}", x, y, line_idx, cell);

        let line = self.line_mut(line_idx);
        line.set_cell(x, cell.clone(), seqno);
    }

    pub fn set_cell_clearing_image_placements(
        &mut self,
        x: usize,
        y: VisibleRowIndex,
        cell: &Cell,
        seqno: SequenceNo,
    ) {
        let line_idx = self.phys_row(y);
        let line = self.line_mut(line_idx);
        line.set_cell_clearing_image_placements(x, cell.clone(), seqno);
    }

    pub fn set_cell_grapheme(
        &mut self,
        x: usize,
        y: VisibleRowIndex,
        text: &str,
        width: usize,
        attr: CellAttributes,
        seqno: SequenceNo,
    ) {
        let line_idx = self.phys_row(y);
        self.erase_multicell_text_in_row(line_idx, x..x + width, seqno);
        let line = self.line_mut(line_idx);
        line.set_cell_grapheme(x, text, width, attr, seqno);
    }

    pub fn cell_mut(&mut self, x: usize, y: VisibleRowIndex) -> Option<&mut Cell> {
        let line_idx = self.phys_row(y);
        let line = self.lines.get_mut(line_idx)?;
        line.cells_mut().get_mut(x)
    }

    pub fn get_cell(&mut self, x: usize, y: VisibleRowIndex) -> Option<&Cell> {
        let line_idx = self.phys_row(y);
        let line = self.lines.get_mut(line_idx)?;
        line.cells_mut().get(x)
    }

    pub fn clear_line(
        &mut self,
        y: VisibleRowIndex,
        cols: Range<usize>,
        attr: &CellAttributes,
        seqno: SequenceNo,
        bidi_mode: BidiMode,
    ) {
        self.erase_multicell_text(y..y + 1, cols.clone(), seqno);
        let line_idx = self.phys_row(y);
        let line = self.line_mut(line_idx);
        if cols.start == 0 {
            bidi_mode.apply_to_line(line, seqno);
        }
        line.fill_range(cols, &Cell::blank_with_attrs(attr.clone()), seqno);
    }

    /// Ensure that row is within the range of the physical portion of
    /// the screen; 0 .. physical_rows by clamping it to the nearest
    /// boundary.
    #[inline]
    fn clamp_visible_row(&self, row: VisibleRowIndex) -> VisibleRowIndex {
        (row.max(0) as usize).min(self.physical_rows) as VisibleRowIndex
    }

    /// Translate a VisibleRowIndex into a PhysRowIndex.  The resultant index
    /// will be invalidated by inserting or removing rows!
    #[inline]
    pub fn phys_row(&self, row: VisibleRowIndex) -> PhysRowIndex {
        let row = self.clamp_visible_row(row);
        self.lines
            .len()
            .saturating_sub(self.physical_rows)
            .saturating_add(row as PhysRowIndex)
    }

    /// Given a possibly negative row number, return the corresponding physical
    /// row.  This is similar to phys_row() but allows indexing backwards into
    /// the scrollback.
    #[inline]
    pub fn scrollback_or_visible_row(&self, row: ScrollbackOrVisibleRowIndex) -> PhysRowIndex {
        ((self.lines.len() - self.physical_rows) as ScrollbackOrVisibleRowIndex + row).max(0)
            as usize
    }

    #[inline]
    pub fn scrollback_or_visible_range(
        &self,
        range: &Range<ScrollbackOrVisibleRowIndex>,
    ) -> Range<PhysRowIndex> {
        self.scrollback_or_visible_row(range.start)..self.scrollback_or_visible_row(range.end)
    }

    /// Converts a StableRowIndex range to the current effective
    /// physical row index range.  If the StableRowIndex goes off the top
    /// of the scrollback, we'll return the top n rows, but if it goes off
    /// the bottom we'll return the bottom n rows.
    pub fn stable_range(&self, range: &Range<StableRowIndex>) -> Range<PhysRowIndex> {
        let range_len = (range.end - range.start) as usize;

        let first = match self.stable_row_to_phys(range.start) {
            Some(first) => first,
            None => {
                return 0..range_len.min(self.lines.len());
            }
        };

        let last = match self.stable_row_to_phys(range.end.saturating_sub(1)) {
            Some(last) => last,
            None => {
                let last = self.lines.len() - 1;
                return last.saturating_sub(range_len)..last + 1;
            }
        };

        first..last + 1
    }

    /// Translate a range of VisibleRowIndex to a range of PhysRowIndex.
    /// The resultant range will be invalidated by inserting or removing rows!
    #[inline]
    pub fn phys_range(&self, range: &Range<VisibleRowIndex>) -> Range<PhysRowIndex> {
        self.phys_row(range.start)..self.phys_row(range.end)
    }

    #[inline]
    pub fn phys_to_stable_row_index(&self, phys: PhysRowIndex) -> StableRowIndex {
        (phys + self.stable_row_index_offset) as StableRowIndex
    }

    #[inline]
    pub fn stable_row_to_phys(&self, stable: StableRowIndex) -> Option<PhysRowIndex> {
        let idx = stable - self.stable_row_index_offset as isize;
        if idx < 0 || idx >= self.lines.len() as isize {
            // Index is no longer valid
            None
        } else {
            Some(idx as PhysRowIndex)
        }
    }

    #[inline]
    pub fn visible_row_to_stable_row(&self, vis: VisibleRowIndex) -> StableRowIndex {
        self.phys_to_stable_row_index(self.phys_row(vis))
    }

    /// Scroll the scroll_region up by num_rows, respecting left and right margins.
    /// Text outside the left and right margins is left untouched.
    /// Any rows that would be scrolled beyond the top get removed from the screen.
    /// Blank rows are added at the bottom.
    /// If left and right margins are set smaller than the screen width, scrolled rows
    /// will not be placed into scrollback, because they are not complete rows.
    pub fn scroll_up_within_margins(
        &mut self,
        scroll_region: &Range<VisibleRowIndex>,
        left_and_right_margins: &Range<usize>,
        num_rows: usize,
        seqno: SequenceNo,
        blank_attr: CellAttributes,
        bidi_mode: BidiMode,
    ) {
        log::debug!(
            "scroll_up_within_margins region:{:?} margins:{:?} rows={}",
            scroll_region,
            left_and_right_margins,
            num_rows
        );

        if left_and_right_margins.start == 0 && left_and_right_margins.end == self.physical_cols {
            return self.scroll_up(scroll_region, num_rows, seqno, blank_attr, bidi_mode);
        }

        self.placement_rows_changed();
        // Need to do the slower, more complex left and right bounded scroll
        let phys_scroll = self.phys_range(scroll_region);
        if num_rows != 0 {
            self.discard_output_rows(phys_scroll.clone());
        }

        // The scroll is really a copy + a clear operation
        let region_height = phys_scroll.end - phys_scroll.start;
        let num_rows = num_rows.min(region_height);
        let rows_to_copy = region_height - num_rows;
        if num_rows != 0 {
            self.prepare_multicell_partial_scroll(
                phys_scroll.clone(),
                left_and_right_margins,
                phys_scroll.start + num_rows..phys_scroll.end,
                seqno,
            );
        }

        if rows_to_copy > 0 {
            for dest_row in phys_scroll.start..phys_scroll.start + rows_to_copy {
                let src_row = dest_row + num_rows;

                // Copy the source cells first
                let cells = {
                    self.lines[src_row]
                        .cells_mut()
                        .iter()
                        .skip(left_and_right_margins.start)
                        .take(left_and_right_margins.end - left_and_right_margins.start)
                        .cloned()
                        .collect::<Vec<_>>()
                };

                // and place them into the dest
                let dest_row = self.line_mut(dest_row);
                if cells
                    .iter()
                    .any(|cell| cell.attrs().multicell_row().is_some())
                {
                    dest_row.mark_multicell_text();
                }
                dest_row.update_last_change_seqno(seqno);
                let dest_range =
                    left_and_right_margins.start..left_and_right_margins.start + cells.len();
                if dest_row.len() < dest_range.end {
                    dest_row.resize(dest_range.end, seqno);
                }

                let tail_range = dest_range.end..left_and_right_margins.end;

                for (src_cell, dest_cell) in
                    cells.into_iter().zip(&mut dest_row.cells_mut()[dest_range])
                {
                    *dest_cell = src_cell.clone();
                }

                dest_row.fill_range(
                    tail_range,
                    &Cell::blank_with_attrs(blank_attr.clone()),
                    seqno,
                );
            }
        }

        // and blank out rows at the bottom
        for n in phys_scroll.start + rows_to_copy..phys_scroll.end {
            let dest_row = self.line_mut(n);
            dest_row.update_last_change_seqno(seqno);
            for cell in dest_row
                .cells_mut()
                .iter_mut()
                .skip(left_and_right_margins.start)
                .take(left_and_right_margins.end - left_and_right_margins.start)
            {
                *cell = Cell::blank_with_attrs(blank_attr.clone());
            }
        }
    }

    /// ```text
    /// ---------
    /// |
    /// |--- top
    /// |
    /// |--- bottom
    /// ```
    ///
    /// scroll the region up by num_rows.  Any rows that would be scrolled
    /// beyond the top get removed from the screen.
    /// In other words, we remove (top..top+num_rows) and then insert num_rows
    /// at bottom.
    /// If the top of the region is the top of the visible display, rather than
    /// removing the lines we let them go into the scrollback.
    pub fn scroll_up(
        &mut self,
        scroll_region: &Range<VisibleRowIndex>,
        num_rows: usize,
        seqno: SequenceNo,
        blank_attr: CellAttributes,
        bidi_mode: BidiMode,
    ) {
        let phys_scroll = self.phys_range(scroll_region);
        let num_rows = num_rows.min(phys_scroll.end - phys_scroll.start);
        self.placement_rows_changed();
        let scrollback_ok = scroll_region.start == 0 && self.allow_scrollback;
        let insert_at_end = scroll_region.end as usize == self.physical_rows;
        if num_rows != 0 {
            self.split_multicell_text_at(phys_scroll.end, seqno);
            if !scrollback_ok {
                self.split_multicell_text_at(phys_scroll.start, seqno);
                self.split_multicell_text_at(phys_scroll.start + num_rows, seqno);
            }
        }
        if num_rows != 0 && (!scrollback_ok || !insert_at_end) {
            let end = if scrollback_ok {
                self.lines.len()
            } else {
                phys_scroll.end
            };
            self.discard_output_rows(phys_scroll.start..end);
        }

        debug!(
            "scroll_up {:?} num_rows={} phys_scroll={:?}",
            scroll_region, num_rows, phys_scroll
        );
        // Invalidate the lines that will move before they move so that
        // the indices of the lines are stable (we may remove lines below)
        // We only need invalidate if the StableRowIndex of the row would be
        // changed by the scroll operation.  For normal newline at the bottom
        // of the screen based scrolling, the StableRowIndex does not change,
        // so we use the scroll region bounds to gate the invalidation.
        if !scrollback_ok {
            for y in phys_scroll.clone() {
                self.line_mut(y).update_last_change_seqno(seqno);
            }
        }

        // if we're going to remove lines due to lack of scrollback capacity,
        // remember how many so that we can adjust our insertion point later.
        let lines_removed = if !scrollback_ok {
            // No scrollback available for these;
            // Remove the scrolled lines
            num_rows
        } else {
            let max_allowed = self.physical_rows + self.scrollback_size();
            if self.lines.len() + num_rows >= max_allowed {
                (self.lines.len() + num_rows) - max_allowed
            } else {
                0
            }
        };

        if scroll_region.start == 0 {
            for y in self.phys_range(&(0..num_rows as VisibleRowIndex)) {
                self.line_mut(y).compress_for_scrollback();
            }
        }

        let remove_idx = if scroll_region.start == 0 {
            0
        } else {
            phys_scroll.start
        };

        let default_blank = CellAttributes::blank();
        // To avoid thrashing the heap, prefer to move lines that were
        // scrolled off the top and re-use them at the bottom.
        let to_move = lines_removed.min(num_rows);
        let (to_remove, to_add) = {
            for _ in 0..to_move {
                let mut line = self.lines.remove(remove_idx).unwrap();
                let line = if default_blank == blank_attr {
                    Line::new(seqno)
                } else {
                    // Make the line like a new one of the appropriate width
                    line.resize_and_clear(self.physical_cols, seqno, blank_attr.clone());
                    line.update_last_change_seqno(seqno);
                    line
                };
                if insert_at_end {
                    self.lines.push_back(line);
                } else {
                    self.lines.insert(phys_scroll.end - 1, line);
                }
            }
            // We may still have some lines to add at the bottom, so
            // return revised counts for remove/add
            (lines_removed - to_move, num_rows - to_move)
        };

        // Perform the removal
        for _ in 0..to_remove {
            self.lines.remove(remove_idx);
        }

        if remove_idx == 0 && scrollback_ok {
            self.stable_row_index_offset += lines_removed;
        }

        for _ in 0..to_add {
            let mut line = if default_blank == blank_attr {
                Line::new(seqno)
            } else {
                Line::with_width_and_cell(
                    self.physical_cols,
                    Cell::blank_with_attrs(blank_attr.clone()),
                    seqno,
                )
            };
            bidi_mode.apply_to_line(&mut line, seqno);
            if insert_at_end {
                self.lines.push_back(line);
            } else {
                self.lines.insert(phys_scroll.end, line);
            }
        }

        // If we have invalidated the StableRowIndex, mark all subsequent lines as dirty
        if to_remove > 0 || (to_add > 0 && !insert_at_end) {
            for y in self.phys_range(&(scroll_region.end..self.physical_rows as VisibleRowIndex)) {
                self.line_mut(y).update_last_change_seqno(seqno);
            }
        }
    }

    pub fn erase_scrollback(&mut self) {
        let len = self.lines.len();
        let to_clear = len - self.physical_rows;
        if to_clear > 0 {
            self.placement_rows_changed();
            self.history_clear_count = self.history_clear_count.wrapping_add(1);
        }
        for _ in 0..to_clear {
            self.lines.pop_front();
            if self.allow_scrollback {
                self.stable_row_index_offset += 1;
            }
        }
        self.retain_bookmark_rows();
    }

    /// Draw the newest history rows into a full-width region starting at row 0.
    pub(crate) fn restore_scrollback_rows(
        &mut self,
        bottom: VisibleRowIndex,
        count: usize,
        seqno: SequenceNo,
    ) {
        // History and the live display share one buffer. Removing rows at the
        // region's bottom shifts the live boundary back by the same amount.
        let end = self.phys_row(bottom);
        let removed = end - count..end;
        self.split_multicell_text_at(removed.start, seqno);
        self.split_multicell_text_at(removed.end, seqno);
        let start_row = self.phys_to_stable_row_index(removed.start);
        let end_row = self.phys_to_stable_row_index(removed.end);
        let surviving_row = |row: StableRowIndex| {
            if row < start_row {
                Some(row)
            } else if row >= end_row {
                Some(row - count as StableRowIndex)
            } else {
                None
            }
        };
        self.command_outputs.retain_mut(|command| {
            let Some(start) = surviving_row(command.start.0) else {
                return false;
            };
            if let Some((row, col)) = command.end {
                command.end = if command.start.0 < end_row && (start_row, 0) < (row, col) {
                    None
                } else {
                    surviving_row(row).map(|row| (row, col))
                };
            }
            command.start.0 = start;
            true
        });
        self.command_start = self
            .command_start
            .and_then(|(row, col)| Some((surviving_row(row)?, col)));
        self.scrollback_bookmarks
            .retain_mut(|mark| match surviving_row(mark.row) {
                Some(survivor) => {
                    mark.row = survivor;
                    true
                }
                None => false,
            });
        self.lines.drain(removed);
        // Previously discarded coordinates can be reused by later output.
        self.invalidate_row_coordinates();
    }

    /// ```text
    /// ---------
    /// |
    /// |--- top
    /// |
    /// |--- bottom
    /// ```
    ///
    /// scroll the region down by num_rows.  Any rows that would be scrolled
    /// beyond the bottom get removed from the screen.
    /// In other words, we remove (bottom-num_rows..bottom) and then insert
    /// num_rows at scroll_top.
    pub fn scroll_down(
        &mut self,
        scroll_region: &Range<VisibleRowIndex>,
        num_rows: usize,
        seqno: SequenceNo,
        blank_attr: CellAttributes,
        bidi_mode: BidiMode,
    ) {
        self.placement_rows_changed();
        debug!("scroll_down {:?} {}", scroll_region, num_rows);
        let phys_scroll = self.phys_range(scroll_region);
        let num_rows = num_rows.min(phys_scroll.end - phys_scroll.start);
        if num_rows != 0 {
            self.discard_output_rows(phys_scroll.clone());
        }

        let middle = phys_scroll.end - num_rows;
        if num_rows != 0 {
            for boundary in [phys_scroll.start, middle, phys_scroll.end] {
                self.split_multicell_text_at(boundary, seqno);
            }
        }

        // dirty the rows in the region
        for y in phys_scroll.start..middle {
            self.line_mut(y).update_last_change_seqno(seqno);
        }

        for _ in 0..num_rows {
            self.lines.remove(middle);
        }

        let default_blank = CellAttributes::blank();

        for _ in 0..num_rows {
            let mut line = if blank_attr == default_blank {
                Line::new(seqno)
            } else {
                Line::with_width_and_cell(
                    self.physical_cols,
                    Cell::blank_with_attrs(blank_attr.clone()),
                    seqno,
                )
            };
            bidi_mode.apply_to_line(&mut line, seqno);
            self.lines.insert(phys_scroll.start, line);
        }
    }

    pub fn scroll_down_within_margins(
        &mut self,
        scroll_region: &Range<VisibleRowIndex>,
        left_and_right_margins: &Range<usize>,
        num_rows: usize,
        seqno: SequenceNo,
        blank_attr: CellAttributes,
        bidi_mode: BidiMode,
    ) {
        if left_and_right_margins.start == 0 && left_and_right_margins.end == self.physical_cols {
            return self.scroll_down(scroll_region, num_rows, seqno, blank_attr, bidi_mode);
        }

        self.placement_rows_changed();
        // Need to do the slower, more complex left and right bounded scroll
        let phys_scroll = self.phys_range(scroll_region);

        // The scroll is really a copy + a clear operation
        let region_height = phys_scroll.end - phys_scroll.start;
        let num_rows = num_rows.min(region_height);
        if num_rows != 0 {
            self.discard_output_rows(phys_scroll.clone());
        }
        let rows_to_copy = region_height - num_rows;
        if num_rows != 0 {
            self.prepare_multicell_partial_scroll(
                phys_scroll.clone(),
                left_and_right_margins,
                phys_scroll.start..phys_scroll.end - num_rows,
                seqno,
            );
        }

        if rows_to_copy > 0 {
            for src_row in (phys_scroll.start..phys_scroll.start + rows_to_copy).rev() {
                let dest_row = src_row + num_rows;

                // Copy the source cells first
                let cells = {
                    self.lines[src_row]
                        .cells_mut()
                        .iter()
                        .skip(left_and_right_margins.start)
                        .take(left_and_right_margins.end - left_and_right_margins.start)
                        .cloned()
                        .collect::<Vec<_>>()
                };

                // and place them into the dest
                let dest_row = self.line_mut(dest_row);
                if cells
                    .iter()
                    .any(|cell| cell.attrs().multicell_row().is_some())
                {
                    dest_row.mark_multicell_text();
                }
                dest_row.update_last_change_seqno(seqno);
                let dest_range =
                    left_and_right_margins.start..left_and_right_margins.start + cells.len();
                if dest_row.len() < dest_range.end {
                    dest_row.resize(dest_range.end, seqno);
                }
                let tail_range = dest_range.end..left_and_right_margins.end;

                for (src_cell, dest_cell) in
                    cells.into_iter().zip(&mut dest_row.cells_mut()[dest_range])
                {
                    *dest_cell = src_cell.clone();
                }

                dest_row.fill_range(
                    tail_range,
                    &Cell::blank_with_attrs(blank_attr.clone()),
                    seqno,
                );
            }
        }

        // and blank out rows at the top
        for n in phys_scroll.start..phys_scroll.start + num_rows {
            let dest_row = self.line_mut(n);
            dest_row.update_last_change_seqno(seqno);
            for cell in dest_row
                .cells_mut()
                .iter_mut()
                .skip(left_and_right_margins.start)
                .take(left_and_right_margins.end - left_and_right_margins.start)
            {
                *cell = Cell::blank_with_attrs(blank_attr.clone());
            }
        }
    }

    pub fn lines_in_phys_range(&self, phys_range: Range<PhysRowIndex>) -> Vec<Line> {
        self.lines
            .iter()
            .skip(phys_range.start)
            .take(phys_range.end - phys_range.start)
            .cloned()
            .collect()
    }

    pub fn get_changed_stable_rows(
        &self,
        stable_lines: Range<StableRowIndex>,
        seqno: SequenceNo,
    ) -> Vec<StableRowIndex> {
        let phys = self.stable_range(&stable_lines);
        let mut set = vec![];
        for (idx, line) in self
            .lines
            .iter()
            .enumerate()
            .skip(phys.start)
            .take(phys.end - phys.start)
        {
            if line.changed_since(seqno) {
                set.push(self.phys_to_stable_row_index(idx))
            }
        }
        set
    }

    pub fn with_phys_lines<F>(&self, phys_range: Range<PhysRowIndex>, mut func: F)
    where
        F: FnMut(&[&Line]),
    {
        let (first, second) = self.lines.as_slices();
        let first_range = 0..first.len();
        let second_range = first.len()..first.len() + second.len();
        let first_range = phys_intersection(&first_range, &phys_range);
        let second_range = phys_intersection(&second_range, &phys_range);

        let mut lines: Vec<&Line> = Vec::with_capacity(phys_range.end - phys_range.start);
        for line in &first[first_range] {
            lines.push(line);
        }
        for line in &second[second_range] {
            lines.push(line);
        }
        func(&lines)
    }

    pub fn with_phys_lines_mut<F>(&mut self, phys_range: Range<PhysRowIndex>, mut func: F)
    where
        F: FnMut(&mut [&mut Line]),
    {
        let (first, second) = self.lines.as_mut_slices();
        let first_len = first.len();
        let first_range = 0..first.len();
        let second_range = first.len()..first.len() + second.len();
        let first_range = phys_intersection(&first_range, &phys_range);
        let second_range = phys_intersection(&second_range, &phys_range);

        let mut lines: Vec<&mut Line> = Vec::with_capacity(phys_range.end - phys_range.start);
        for line in &mut first[first_range] {
            lines.push(line);
        }
        for line in &mut second[second_range.start.saturating_sub(first_len)
            ..second_range.end.saturating_sub(first_len)]
        {
            lines.push(line);
        }
        func(&mut lines)
    }

    pub fn for_each_phys_line<F>(&self, mut f: F)
    where
        F: FnMut(usize, &Line),
    {
        for (idx, line) in self.lines.iter().enumerate() {
            f(idx, line);
        }
    }

    /// Borrow retained rows in chronological order without copying the screen.
    pub fn physical_lines(&self) -> impl DoubleEndedIterator<Item = &Line> + ExactSizeIterator {
        self.lines.iter()
    }

    pub fn for_each_phys_line_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(usize, &mut Line),
    {
        for (idx, line) in self.lines.iter_mut().enumerate() {
            f(idx, line);
        }
    }

    pub fn for_each_logical_line_in_stable_range_mut<F>(
        &mut self,
        stable_range: Range<StableRowIndex>,
        mut f: F,
    ) where
        F: FnMut(Range<StableRowIndex>, &mut [&mut Line]) -> bool,
    {
        let mut phys_range = self.stable_range(&stable_range);

        // Avoid pathological cases where we have eg: a really long logical line
        // (such as 1.5MB of json) that we previously wrapped.  We don't want to
        // un-wrap, scan, and re-wrap that thing.
        // This is an imperfect length constraint to partially manage the cost.
        const MAX_LOGICAL_LINE_LEN: usize = 1024;

        // Look backwards to find the start of the first logical line
        let mut back_len = 0;
        while phys_range.start > 0 {
            let prior = &mut self.lines[phys_range.start - 1];
            if !prior.last_cell_was_wrapped() {
                break;
            }
            if prior.len() + back_len > MAX_LOGICAL_LINE_LEN {
                break;
            }
            back_len += prior.len();
            phys_range.start -= 1
        }

        let mut phys_row = phys_range.start;
        while phys_row < phys_range.end {
            // Look forwards until we find the end of this logical line
            let mut total_len = 0;
            let mut end_inclusive = phys_row;

            // First pass to measure number of lines
            for idx in phys_row.. {
                if let Some(line) = self.lines.get(idx) {
                    if total_len > 0 && total_len + line.len() > MAX_LOGICAL_LINE_LEN {
                        break;
                    }
                    end_inclusive = idx;
                    total_len += line.len();
                    if !line.last_cell_was_wrapped() {
                        break;
                    }
                } else if idx == phys_row {
                    // No more rows exist
                    return;
                } else {
                    break;
                }
            }

            let phys_range = phys_row..end_inclusive + 1;

            let logical_stable_range = self.phys_to_stable_row_index(phys_row)
                ..self.phys_to_stable_row_index(end_inclusive + 1);

            phys_row = end_inclusive + 1;

            if logical_stable_range.end < stable_range.start {
                continue;
            }
            if logical_stable_range.start > stable_range.end {
                break;
            }

            let mut continue_iteration = false;
            self.with_phys_lines_mut(phys_range, |lines| {
                continue_iteration = f(logical_stable_range.clone(), lines);
            });

            if !continue_iteration {
                break;
            }
        }
    }

    pub fn for_each_logical_line_in_stable_range<F>(
        &self,
        stable_range: Range<StableRowIndex>,
        mut f: F,
    ) where
        F: FnMut(Range<StableRowIndex>, &[&Line]) -> bool,
    {
        let mut phys_range = self.stable_range(&stable_range);

        // Avoid pathological cases where we have eg: a really long logical line
        // (such as 1.5MB of json) that we previously wrapped.  We don't want to
        // un-wrap, scan, and re-wrap that thing.
        // This is an imperfect length constraint to partially manage the cost.
        const MAX_LOGICAL_LINE_LEN: usize = 1024;

        // Look backwards to find the start of the first logical line
        let mut back_len = 0;
        while phys_range.start > 0 {
            let prior = &self.lines[phys_range.start - 1];
            if !prior.last_cell_was_wrapped() {
                break;
            }
            if prior.len() + back_len > MAX_LOGICAL_LINE_LEN {
                break;
            }
            back_len += prior.len();
            phys_range.start -= 1
        }

        let mut phys_row = phys_range.start;
        let mut line_vec: Vec<&Line> = vec![];
        while phys_row < phys_range.end {
            // Look forwards until we find the end of this logical line
            let mut total_len = 0;
            let mut end_inclusive = phys_row;
            line_vec.clear();

            for idx in phys_row.. {
                if let Some(line) = self.lines.get(idx) {
                    if total_len > 0 && total_len + line.len() > MAX_LOGICAL_LINE_LEN {
                        break;
                    }
                    end_inclusive = idx;
                    total_len += line.len();
                    line_vec.push(line);
                    if !line.last_cell_was_wrapped() {
                        break;
                    }
                } else if idx == phys_row {
                    // No more rows exist
                    return;
                } else {
                    break;
                }
            }

            let logical_stable_range = self.phys_to_stable_row_index(phys_row)
                ..self.phys_to_stable_row_index(end_inclusive + 1);

            phys_row = end_inclusive + 1;

            if logical_stable_range.end < stable_range.start {
                continue;
            }
            if logical_stable_range.start > stable_range.end {
                break;
            }

            let continue_iteration = f(logical_stable_range, &line_vec);

            if !continue_iteration {
                break;
            }
        }
    }
}

fn phys_intersection(r1: &Range<PhysRowIndex>, r2: &Range<PhysRowIndex>) -> Range<PhysRowIndex> {
    let start = r1.start.max(r2.start);
    let end = r1.end.min(r2.end);
    if end > start {
        start..end
    } else {
        0..0
    }
}
