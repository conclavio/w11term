use super::{Snapshot, Terminal};
use crate::session::Command;
use std::sync::Arc;

mod jumps;
pub(crate) use jumps::JumpHistory;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandContext {
    pub start: isize,
    pub label: Arc<str>,
}

pub(super) fn command_context(
    terminal: &wezterm_term::TerminalState,
    top: isize,
    offset: usize,
    previous: Option<&Snapshot>,
) -> Option<CommandContext> {
    if offset == 0 {
        return None;
    }
    let (start, command) = terminal.command_context(top)?;
    let label = crate::events::display_field(command);
    if label.is_empty() {
        return None;
    }
    if let Some(old) = previous.and_then(|frame| frame.command_context.as_ref())
        && old.start == start
        && old.label.as_ref() == label
    {
        return Some(old.clone());
    }
    Some(CommandContext {
        start,
        label: label.into(),
    })
}

pub(super) struct CommandRows {
    pub spans: Arc<[wezterm_term::CommandOutput]>,
    pub failed: Arc<[isize]>,
}

pub(super) fn command_rows(
    terminal: &wezterm_term::TerminalState,
    previous: Option<&Snapshot>,
) -> CommandRows {
    let history = terminal.command_history();
    let screen = terminal.screen();
    // Ordinary redraws need neither new arrays nor per-command status lookups.
    if let Some(old) = previous
        && Arc::ptr_eq(history, &old.command_history)
        && screen
            .retained_command_outputs()
            .eq(old.command_output_spans.iter().copied())
    {
        return CommandRows {
            spans: old.command_output_spans.clone(),
            failed: old.failed_command_rows.clone(),
        };
    }
    let spans: Arc<[_]> = screen.retained_command_outputs().collect();
    let failed = spans
        .iter()
        .filter_map(|span| {
            let (id, row, _) = span.row_span();
            let entry = &history[history.binary_search_by_key(&id, |entry| entry.id).ok()?];
            entry.exit_code.is_some_and(|code| code != 0).then_some(row)
        })
        .collect();
    CommandRows { spans, failed }
}

pub(super) fn bookmark_rows(
    screen: &wezterm_term::Screen,
    previous: Option<&Snapshot>,
) -> (Arc<[isize]>, Arc<[BookmarkKey]>) {
    let keys = || {
        screen
            .scrollback_bookmarks()
            .map(|(row, id, _)| BookmarkKey { row, id })
    };
    if let Some(old) = previous.filter(|old| keys().eq(old.bookmark_keys.iter().copied())) {
        (old.scrollback_bookmarks.clone(), old.bookmark_keys.clone())
    } else {
        let keys: Arc<[BookmarkKey]> = keys().collect();
        (keys.iter().map(|key| key.row).collect(), keys)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BookmarkTarget {
    row: isize,
    col: usize,
    screen: BookmarkScreen,
    observed: Option<ObservedBookmark>,
}

#[derive(Clone, Copy, Debug)]
struct ObservedBookmark {
    line_revision: usize,
    existing: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BookmarkScreen {
    epoch: u64,
    clear: u64,
    connection: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BookmarkKey {
    pub row: isize,
    pub id: u64,
}

/// A line can move into history or be repainted without its contents changing.
/// Keep a bounded digest of its rows, never a second copy of the screen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BookmarkRevision {
    first: isize,
    rows: usize,
    seqno: usize,
    geometry: Option<u64>,
}

fn bookmark_geometry(
    term: &Terminal,
    range: std::ops::Range<usize>,
    budget: &mut usize,
) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let screen = term.screen();
    let mut hash = DefaultHasher::new();
    for line in screen.physical_lines().skip(range.start).take(range.len()) {
        line.last_cell_was_wrapped().hash(&mut hash);
        super::retained_rows::text_geometry(line, screen.physical_cols, budget)?.hash(&mut hash);
    }
    Some(hash.finish())
}

#[derive(Debug)]
pub struct BookmarkEntry {
    pub key: BookmarkKey,
    pub observed: BookmarkRevision,
    pub label: Option<String>,
    pub excerpt: String,
}

impl BookmarkScreen {
    pub(crate) fn matches(self, term: &Terminal, connection: u64) -> bool {
        !term.is_alt_screen_active()
            && !term.synchronized_output()
            && self.connection == connection
            && self.epoch == term.screen().row_epoch()
            && self.clear == term.screen().history_clear_count()
    }

    pub(crate) fn list(self, term: &Terminal, connection: u64) -> Option<Vec<BookmarkEntry>> {
        if !self.matches(term, connection) {
            return None;
        }
        let screen = term.screen();
        let mut entries = Vec::new();
        let mut budget = super::retained_rows::TEXT_BUDGET;
        let mut revisions = std::collections::BTreeMap::<usize, BookmarkRevision>::new();
        // Reflow can join two marked lines. Each mark keeps its own name.
        for (row, id, label) in screen.scrollback_bookmarks() {
            let at = screen.stable_row_to_phys(row)?;
            let line = screen.physical_lines().nth(at)?;
            let observed = revisions
                .range(..=at)
                .next_back()
                .filter(|(first, rev)| at - **first < rev.rows)
                .map(|(_, rev)| *rev)
                .unwrap_or_else(|| {
                    let range = crate::search::logical_line(term, at);
                    let start = range.start;
                    let revision = BookmarkRevision {
                        first: screen.phys_to_stable_row_index(start),
                        rows: range.len(),
                        seqno: term.current_seqno(),
                        geometry: bookmark_geometry(term, range, &mut budget),
                    };
                    revisions.insert(start, revision);
                    revision
                });
            entries.push(BookmarkEntry {
                key: BookmarkKey { row, id },
                observed,
                label: label.map(str::to_owned),
                excerpt: bookmark_excerpt(line),
            });
        }
        Some(entries)
    }

    fn checked_line(
        self,
        term: &Terminal,
        connection: u64,
        key: BookmarkKey,
        observed: BookmarkRevision,
    ) -> Result<std::ops::Range<usize>, &'static str> {
        const CHANGED: &str = "Bookmark changed. Press F5 to refresh.";
        self.offset(term, connection, key).ok_or(CHANGED)?;
        let screen = term.screen();
        let at = screen.stable_row_to_phys(key.row).ok_or(CHANGED)?;
        let range = crate::search::logical_line(term, at);
        let rows = || screen.physical_lines().skip(range.start).take(range.len());
        if screen.phys_to_stable_row_index(range.start) != observed.first
            || range.len() != observed.rows
        {
            return Err(CHANGED);
        }
        if rows().any(|row| row.current_seqno() > observed.seqno) {
            let mut budget = super::retained_rows::TEXT_BUDGET;
            if !observed
                .geometry
                .is_some_and(|old| bookmark_geometry(term, range.clone(), &mut budget) == Some(old))
            {
                return Err(CHANGED);
            }
        }
        Ok(range)
    }

    pub(crate) fn line_text(
        self,
        term: &Terminal,
        connection: u64,
        key: BookmarkKey,
        observed: BookmarkRevision,
    ) -> Result<String, &'static str> {
        use crate::interaction::{TextShape, TextVisibility, plain_text};
        let range = self.checked_line(term, connection, key, observed)?;
        let screen = term.screen();
        let cols = screen.physical_cols;
        let rows = screen.physical_lines().skip(range.start).take(range.len());
        let text = plain_text(
            rows.map(|row| (row, 0..cols)),
            cols,
            TextShape::Linear,
            TextVisibility::Visible,
            crate::clipboard::MAX_TEXT,
            "Bookmarked line exceeds the 1 MiB clipboard limit.",
        )?;
        if text.is_empty() {
            return Err("No visible text on this line.");
        }
        Ok(text)
    }

    pub(crate) fn range_text(
        self,
        term: &Terminal,
        connection: u64,
        endpoints: [(BookmarkKey, BookmarkRevision); 2],
        output: crate::session::BookmarkRangeOutput,
    ) -> Result<String, &'static str> {
        use crate::interaction::{TextShape, TextVisibility, plain_text};
        let [(a, first), (b, second)] = endpoints;
        if a.id == b.id {
            return Err("Choose two different bookmarks in one pane.");
        }
        let mut start = self.checked_line(term, connection, a, first)?;
        let mut end = self.checked_line(term, connection, b, second)?;
        if start.start > end.start {
            std::mem::swap(&mut start, &mut end);
        }
        // Only the boundaries have content digests. Never silently include a
        // rewritten interior line, or reject unrelated output after the range.
        let screen = term.screen();
        let interior = start.end..end.start;
        if screen
            .physical_lines()
            .skip(interior.start)
            .take(interior.len())
            .any(|line| line.current_seqno() > first.seqno.min(second.seqno))
        {
            return Err("Bookmark range changed. Press F5 to refresh.");
        }
        // Two marks can belong to one wrapped line. Emit it just once.
        let (limit, too_large) = output.limit();
        let cols = screen.physical_cols;
        let rows = screen
            .physical_lines()
            .skip(start.start)
            .take(end.end - start.start);
        let text = plain_text(
            rows.map(|row| (row, 0..cols)),
            cols,
            TextShape::Linear,
            TextVisibility::Visible,
            limit,
            too_large,
        )?;
        if text.trim().is_empty() {
            return Err("No visible text in this bookmark range.");
        }
        Ok(text)
    }

    pub(crate) fn offset(
        self,
        term: &Terminal,
        connection: u64,
        key: BookmarkKey,
    ) -> Option<usize> {
        let screen = term.screen();
        if !self.matches(term, connection)
            || !screen
                .scrollback_bookmarks()
                .any(|(row, id, _)| row == key.row && id == key.id)
        {
            return None;
        }
        let live = screen.visible_row_to_stable_row(0);
        Some(live.saturating_sub(key.row).max(0) as usize)
    }
}

fn bookmark_excerpt(line: &wezterm_term::Line) -> String {
    const MAX_CELLS: usize = 1024;
    const MAX_CHARS: usize = 200;
    let mut remaining = MAX_CHARS;
    let mut text = String::new();
    for cell in line.visible_cells().take(MAX_CELLS) {
        let visible = super::visible_cell_text(&cell);
        if text.is_empty() && visible == " " {
            continue;
        }
        for ch in visible.chars().take(remaining) {
            if !text.is_empty() || !ch.is_whitespace() {
                text.push(ch);
            }
            remaining -= 1;
        }
        if remaining == 0 {
            break;
        }
    }
    crate::events::display_field(&text)
}

impl BookmarkTarget {
    pub(crate) fn toggle(self, term: &mut Terminal, connection: u64) -> bool {
        if !self.screen.matches(term, connection) {
            return false;
        }
        if let Some(seen) = self.observed {
            let screen = term.screen();
            let Some(row) = screen.stable_row_to_phys(self.row) else {
                return false;
            };
            if screen
                .physical_lines()
                .nth(row)
                .is_none_or(|line| line.current_seqno() != seen.line_revision)
            {
                return false;
            }
            let mut marks = screen
                .scrollback_bookmarks()
                .filter(|(row, _, _)| *row == self.row);
            if marks.next().map(|(_, id, _)| id) != seen.existing || marks.next().is_some() {
                return false;
            }
        }
        if !term
            .screen_mut()
            .toggle_scrollback_bookmark(self.row, self.col)
        {
            return false;
        }
        // At capacity a new mark before the oldest retained mark is evicted
        // immediately. Don't acknowledge a bookmark that did not stick.
        self.observed.is_none_or(|seen| {
            seen.existing.is_some()
                || term
                    .screen()
                    .scrollback_bookmark_rows()
                    .any(|row| row == self.row)
        })
    }
}

/// The primary viewport in stable row coordinates, including the newest possible top row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScrollbackView {
    pub oldest: isize,
    pub top: isize,
    pub live: isize,
    pub rows: usize,
    cols: usize,
    epoch: u64,
    connection: u64,
    clear: u64,
}

impl Snapshot {
    pub(crate) fn command_output_rows(&self) -> impl Iterator<Item = isize> + '_ {
        self.command_output_spans.iter().map(|span| span.start.0)
    }

    /// Directory report for a path's first cell. Unlike command navigation,
    /// a path must not borrow another command's directory on the same row.
    pub fn path_directory_report(&self, start: crate::interaction::Point) -> Option<&str> {
        let row = usize::try_from(start.row.checked_sub(self.first_stable_row)?).ok()?;
        if self.prompt.is_some() || row >= self.rows.len() || start.col >= self.cols {
            return None;
        }
        if self.alternate {
            return self.reported_directory.as_deref();
        }
        let point = (start.row, start.col);
        // Only the bounded completed-command index is searched, never the
        // scrollback text. A newer output can overwrite an older one.
        let mut after_output = false;
        for span in self.command_output_spans.iter().rev() {
            if point < span.start {
                continue;
            }
            let Some(end) = span.end else {
                // Erasing part of an output can leave just its start marker.
                if !after_output {
                    return None;
                }
                continue;
            };
            if point < end {
                let index = self
                    .command_history
                    .binary_search_by_key(&span.id, |entry| entry.id)
                    .ok()?;
                return self.command_history[index].reported_directory.as_deref();
            }
            after_output = true;
        }
        // History eviction and reconnect discard command metadata before
        // they discard the text. Don't reinterpret older rows in a new cwd.
        if !after_output
            && (self
                .command_history
                .front()
                .is_some_and(|first| first.id > 1)
                || (self.connection_generation > 1 && row < self.scroll_offset))
        {
            return None;
        }
        self.reported_directory.as_deref()
    }

    pub(crate) fn command_output_at(
        &self,
        cursor: crate::interaction::Point,
    ) -> Option<(crate::interaction::Point, crate::interaction::Point)> {
        use crate::interaction::Point;
        if self.alternate || self.prompt.is_some() {
            return None;
        }
        let position = (cursor.row, cursor.col);
        // Prefer the exact output under the cursor. A jump to column zero
        // can also land before a start marker on the same row.
        let span = self
            .command_output_spans
            .iter()
            .rev()
            .find(|span| span.start <= position && span.end.is_some_and(|end| position < end))
            .or_else(|| {
                self.command_output_spans
                    .iter()
                    .rev()
                    .find(|span| span.start.0 == cursor.row && cursor.col == 0)
            })?;
        let (row, col) = span.end.filter(|&end| span.start < end)?;
        let start = Point {
            row: span.start.0,
            col: span.start.1,
        };
        // OSC 133 D commonly arrives just after CRLF. Select the preceding
        // row through its right edge, leaving the new prompt untouched.
        let end = if col == 0 {
            Point {
                row: row.checked_sub(1)?,
                col: self.cols.checked_sub(1)?,
            }
        } else {
            Point { row, col: col - 1 }
        };
        (start <= end && start.col < self.cols && end.col < self.cols).then_some((start, end))
    }

    pub fn bookmark_screen(&self) -> Option<BookmarkScreen> {
        (!self.alternate && !self.rows.is_empty()).then_some(BookmarkScreen {
            epoch: self.row_epoch,
            clear: self.history_clear_count,
            connection: self.connection_generation,
        })
    }

    pub fn has_bookmark(&self, key: BookmarkKey) -> bool {
        let start = self
            .bookmark_keys
            .partition_point(|mark| mark.row < key.row);
        self.bookmark_keys[start..]
            .iter()
            .take_while(|mark| mark.row == key.row)
            .any(|mark| mark.id == key.id)
    }

    pub fn bookmark_target(&self) -> Option<BookmarkTarget> {
        let screen = self.bookmark_screen()?;
        let (row, col) = if self.scroll_offset == 0 {
            (
                self.first_stable_row.saturating_add(self.cursor.y as isize),
                self.cursor.x,
            )
        } else {
            (self.first_stable_row, 0)
        };
        Some(BookmarkTarget {
            row,
            col,
            screen,
            observed: None,
        })
    }

    pub fn copy_bookmark_target(
        &self,
        cursor: crate::interaction::Point,
    ) -> Option<BookmarkTarget> {
        let screen = self.bookmark_screen()?;
        let index = usize::try_from(cursor.row.checked_sub(self.first_stable_row)?).ok()?;
        let line = self.rows.get(index)?;
        if self.prompt.is_some() || cursor.col >= self.cols {
            return None;
        }
        let mut marks = self
            .bookmark_keys
            .iter()
            .filter(|key| key.row == cursor.row);
        let existing = marks.next().map(|key| key.id);
        // Reflow can put two named marks on one row. Never remove them together.
        if marks.next().is_some() {
            return None;
        }
        Some(BookmarkTarget {
            row: cursor.row,
            col: cursor.col,
            screen,
            observed: Some(ObservedBookmark {
                existing,
                line_revision: line.current_seqno(),
            }),
        })
    }

    pub fn adjacent_bookmark(&self, older: bool) -> Option<ScrollbackTarget> {
        let view = self.scrollback_view()?;
        let rows = &self.scrollback_bookmarks;
        let row = if older {
            let end = rows.partition_point(|&row| row < view.top);
            *rows.get(end.checked_sub(1)?)?
        } else {
            (view.top < view.live).then_some(())?;
            *rows.get(rows.partition_point(|&row| row <= view.top))?
        };
        Some(ScrollbackTarget {
            view,
            top: Some(row),
            anchor: Anchor::Row,
        })
    }

    pub fn command_context_target(&self) -> Option<ScrollbackTarget> {
        let start = self.command_context.as_ref()?.start;
        let view = self.scrollback_view()?;
        Some(ScrollbackTarget {
            view,
            top: Some(start),
            anchor: Anchor::Row,
        })
    }

    /// At the live edge prefer the latest visible completion. In scrollback
    /// follow the first visible output, even if its start is above the view.
    pub fn command_in_view(&self) -> Option<crate::events::CommandLink> {
        if self.alternate || self.prompt.is_some() || self.rows.is_empty() {
            return None;
        }
        let top = self.first_stable_row;
        let bottom = top.saturating_add_unsigned(self.rows.len());
        let visible = self
            .command_output_spans
            .iter()
            .map(|span| span.row_span())
            .filter(|&(_, start, limit)| start < bottom && top < limit);
        let (id, _, _) = if self.scroll_offset == 0 {
            visible.max_by_key(|&(id, _, _)| id)?
        } else {
            visible.min_by_key(|&(id, start, _)| (start.max(top), std::cmp::Reverse(id)))?
        };
        self.retained_command_link(id)
    }

    /// Resolve the exact selected Find occurrence, even after scrolling away.
    /// Unlike a row click there is no nearest-command fallback.
    pub fn command_for_find_match(&self) -> Option<crate::events::CommandLink> {
        if self.alternate || self.prompt.is_some() {
            return None;
        }
        let search = self.search.as_ref()?;
        // The worker withholds this target while a new scan is pending.
        // A capped list of other hits doesn't invalidate this occurrence.
        let hit = search.line_target?;
        let crate::search::MatchText::Complete(text) = search.matched_text.as_ref()? else {
            return None;
        };
        let first = (hit.start.row, hit.start.col);
        let last = (hit.end.row, hit.end.col);
        // Find's last cell is inclusive. The OSC 133 end is exclusive.
        // Reject even partial overlap with a second capture after cursor motion.
        let mut overlaps = self.command_output_spans.iter().filter(|span| {
            span.start <= last && span.end.is_some_and(|end| span.start < end && first < end)
        });
        let span = overlaps.next()?;
        if overlaps.next().is_some() || first < span.start || last >= span.end? {
            return None;
        }
        let link = crate::events::CommandLink {
            generation: self.connection_generation,
            id: span.id,
        };
        // A direct overwrite can leave the marker coordinates intact.
        // Check the original spelling, not the user's case-folded query or regex.
        let output = self.command_for_link(link)?.output.as_ref().ok()?;
        output.contains(text.as_ref()).then_some(link)
    }

    /// Pick a completion covering this specific visible row. If several
    /// commands share a row, the latest one owns the click.
    pub fn command_on_row(&self, row: isize) -> Option<crate::events::CommandLink> {
        let top = self.first_stable_row;
        if self.alternate
            || self.prompt.is_some()
            || !(top..top.saturating_add_unsigned(self.rows.len())).contains(&row)
        {
            return None;
        }
        let (id, _, _) = self
            .command_output_spans
            .iter()
            .rev()
            .map(|span| span.row_span())
            .find(|&(_, start, limit)| start <= row && row < limit)?;
        self.retained_command_link(id)
    }

    fn retained_command_link(&self, id: u64) -> Option<crate::events::CommandLink> {
        let link = crate::events::CommandLink {
            generation: self.connection_generation,
            id,
        };
        self.has_command(link).then_some(link)
    }

    pub fn adjacent_command_output(&self, older: bool) -> Option<ScrollbackTarget> {
        let view = self.scrollback_view()?;
        // Cursor movement can place a later command above an earlier one.
        // Travel in screen order, skipping all starts on the current row.
        let rows = self
            .command_output_spans
            .iter()
            .map(|span| (span.id, span.start.0));
        let (id, row) = if older {
            rows.filter(|&(_, row)| row < view.top)
                .max_by_key(|&(_, row)| row)?
        } else {
            (view.top < view.live).then_some(())?;
            rows.filter(|&(_, row)| row > view.top)
                .min_by_key(|&(_, row)| row)?
        };
        Some(ScrollbackTarget {
            view,
            top: Some(row),
            anchor: Anchor::Command(id),
        })
    }

    pub fn adjacent_failed_command(&self, older: bool) -> Option<(ScrollbackView, isize)> {
        let view = self.scrollback_view()?;
        let rows = self.failed_command_rows.iter().copied();
        let target = if older {
            rows.filter(|&row| row < view.top).max()?
        } else {
            // Rows within the live viewport share the same scroll position.
            (view.top < view.live).then_some(())?;
            rows.filter(|&row| row > view.top).min()?
        };
        Some((view, target))
    }

    pub fn scrollback_view(&self) -> Option<ScrollbackView> {
        let live = self
            .first_stable_row
            .saturating_add_unsigned(self.scroll_offset);
        (!self.alternate && !self.rows.is_empty() && self.oldest_stable_row < live).then_some(
            ScrollbackView {
                oldest: self.oldest_stable_row,
                top: self.first_stable_row,
                live,
                rows: self.rows.len(),
                cols: self.cols,
                epoch: self.row_epoch,
                connection: self.connection_generation,
                clear: self.history_clear_count,
            },
        )
    }
}

impl ScrollbackView {
    pub fn same_screen(&self, other: &Self) -> bool {
        self.epoch == other.epoch
            && self.connection == other.connection
            && self.clear == other.clear
            && self.rows == other.rows
            && self.cols == other.cols
    }

    pub(crate) fn max_offset(&self, term: &Terminal, connection: u64) -> Option<usize> {
        let screen = term.screen();
        if term.is_alt_screen_active()
            || term.synchronized_output()
            || self.connection != connection
            || self.clear != screen.history_clear_count()
            || self.epoch != screen.row_epoch()
            || self.rows != screen.physical_rows
            || self.cols != screen.physical_cols
        {
            return None;
        }
        let max = crate::search::max_offset(term);
        (max != 0).then_some(max)
    }

    /// None follows the newest output, even if output arrived after the gesture began.
    pub fn target(&self, top: Option<isize>) -> ScrollbackTarget {
        ScrollbackTarget {
            view: *self,
            top,
            anchor: Anchor::Clamp,
        }
    }

    pub fn scroll_to(&self, top: Option<isize>) -> Command {
        Command::ScrollViewport(self.target(top))
    }

    pub fn jump_to(&self, top: Option<isize>) -> Command {
        Command::JumpViewport(self.target(top).exact())
    }
}

#[derive(Clone, Copy, Debug)]
enum Anchor {
    Clamp,
    Row,
    Command(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct ScrollbackTarget {
    view: ScrollbackView,
    top: Option<isize>,
    anchor: Anchor,
}

impl ScrollbackTarget {
    /// A jump to a named row must not drift to the first remaining line.
    fn exact(mut self) -> Self {
        if self.top.is_some() && matches!(self.anchor, Anchor::Clamp) {
            self.anchor = Anchor::Row;
        }
        self
    }

    /// Save a live edge even before the first row scrolls into history. A
    /// scrolled reader instead follows the same row as more output arrives.
    pub(crate) fn position(term: &Terminal, connection: u64, offset: usize) -> Option<Self> {
        if term.is_alt_screen_active() || term.synchronized_output() {
            return None;
        }
        let screen = term.screen();
        let live = screen.visible_row_to_stable_row(0);
        let oldest = screen.phys_to_stable_row_index(0);
        let top = live.saturating_sub_unsigned(offset).max(oldest);
        let view = ScrollbackView {
            oldest,
            top,
            live,
            rows: screen.physical_rows,
            cols: screen.physical_cols,
            epoch: screen.row_epoch(),
            connection,
            clear: screen.history_clear_count(),
        };
        Some(view.target((top < live).then_some(top)))
    }

    pub(crate) fn offset(&self, term: &Terminal, connection: u64) -> Option<usize> {
        let max = self.view.max_offset(term, connection)?;
        match self.anchor {
            Anchor::Clamp => {}
            Anchor::Row => {
                term.screen().stable_row_to_phys(self.top?)?;
            }
            Anchor::Command(id) => {
                if term.command_output_row(id)? != self.top? {
                    return None;
                }
            }
        }
        let live = term.screen().visible_row_to_stable_row(0);
        Some(
            self.top
                .map_or(0, |top| live.saturating_sub(top).max(0) as usize)
                .min(max),
        )
    }
}

#[cfg(test)]
#[path = "scrollback_view_tests.rs"]
mod tests;
