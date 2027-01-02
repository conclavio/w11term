//! Window interaction preferences and cell-based selections, independent of native UI.
use crate::terminal::Snapshot;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
use termwiz::escape::osc::Hyperlink;
mod comparison;
pub use comparison::ComparisonSelection;
mod find;
pub use find::FindSelection;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TabSwitcherMode {
    Disabled,
    #[default]
    InOrder,
    Mru,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TabWidth {
    Compact,
    #[default]
    Standard,
    Wide,
    Adaptive,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TabNumbers {
    #[default]
    Duplicates,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ToolbarMode {
    #[default]
    Automatic,
    Compact,
    Minimal,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MultiLinePasteWarning {
    #[default]
    Automatic,
    Always,
    Never,
}

// Windows Terminal also accepts true for automatic and false for never.
fn multiline_setting<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<MultiLinePasteWarning, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Setting {
        Mode(MultiLinePasteWarning),
        Enabled(bool),
    }
    Ok(match Setting::deserialize(input)? {
        Setting::Mode(mode) => mode,
        Setting::Enabled(true) => MultiLinePasteWarning::Automatic,
        Setting::Enabled(false) => MultiLinePasteWarning::Never,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteWarning {
    OneLine,
    MultiLine,
    Large,
    LargeMultiLine,
    ControlCharacters,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabPlacement {
    Top,
    Left,
    Both,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Interaction {
    pub copy_on_select: bool,
    pub send_ctrl_v_to_terminal: bool,
    pub trim_block_selection: bool,
    pub trim_paste: bool,
    #[serde(deserialize_with = "multiline_setting")]
    pub multi_line_paste_warning: MultiLinePasteWarning,
    pub large_paste_warning: bool,
    pub snap_to_grid_on_resize: bool,
    pub tab_switcher_mode: TabSwitcherMode,
    pub tab_width: TabWidth,
    pub tab_numbers: TabNumbers,
    pub tab_sidebar: bool,
    pub hide_top_tabs_with_sidebar: bool,
    pub restore_window_on_tab_switch: bool,
    pub toolbar_mode: ToolbarMode,
    pub application_tab_titles: bool,
    pub scroll_to_zoom: bool,
    pub focus_follows_mouse: bool,
    pub failed_command_marks: bool,
    pub sticky_command_context: bool,
    pub visual_bell: bool,
    pub detect_urls: bool,
    pub osc52: bool,
    pub osc52_foreground_only: bool,
    pub word_delimiters: String,
}
impl Default for Interaction {
    fn default() -> Self {
        Self {
            copy_on_select: true,
            send_ctrl_v_to_terminal: false,
            trim_block_selection: true,
            trim_paste: true,
            multi_line_paste_warning: MultiLinePasteWarning::Automatic,
            large_paste_warning: true,
            snap_to_grid_on_resize: true,
            tab_switcher_mode: TabSwitcherMode::InOrder,
            tab_width: TabWidth::default(),
            tab_numbers: TabNumbers::default(),
            tab_sidebar: false,
            hide_top_tabs_with_sidebar: false,
            restore_window_on_tab_switch: false,
            toolbar_mode: ToolbarMode::default(),
            application_tab_titles: false,
            scroll_to_zoom: true,
            focus_follows_mouse: false,
            failed_command_marks: true,
            sticky_command_context: true,
            visual_bell: false,
            detect_urls: true,
            osc52: true,
            osc52_foreground_only: true,
            word_delimiters: " /\\()\"'-:,.;<>~!@#$%^&*|+=[]{}?│".into(),
        }
    }
}
pub fn paste_text(text: &str, trim: bool) -> &str {
    if trim { text.trim_end() } else { text }
}

impl Interaction {
    pub fn tab_placement(&self) -> TabPlacement {
        match (self.tab_sidebar, self.hide_top_tabs_with_sidebar) {
            (false, _) => TabPlacement::Top,
            (true, true) => TabPlacement::Left,
            (true, false) => TabPlacement::Both,
        }
    }

    pub fn set_tab_placement(&mut self, placement: TabPlacement) {
        self.tab_sidebar = placement != TabPlacement::Top;
        // Collapsing the sidebar remembers how it should look when reopened.
        if self.tab_sidebar {
            self.hide_top_tabs_with_sidebar = placement == TabPlacement::Left;
        }
    }

    pub fn remote_clipboard_policy(&self) -> crate::clipboard::RemoteClipboardPolicy {
        use crate::clipboard::RemoteClipboardPolicy::*;
        match (self.osc52, self.osc52_foreground_only) {
            (false, _) => Disabled,
            (true, false) => AnyPane,
            (true, true) => ForegroundPane,
        }
    }

    /// Use the actual clipboard payload, after any trimming, for both the
    /// prompt decision and delivery. Raw paste never has bracket protection.
    pub fn clipboard_paste<'a>(
        &self,
        text: &'a str,
        raw: bool,
        bracketed: bool,
    ) -> (&'a str, Option<PasteWarning>) {
        let bracketed = !raw && bracketed;
        let text = paste_text(text, self.trim_paste && !raw && !bracketed);
        let warn_multiline = match self.multi_line_paste_warning {
            MultiLinePasteWarning::Automatic => !bracketed,
            MultiLinePasteWarning::Always => true,
            MultiLinePasteWarning::Never => false,
        };
        // Windows measures the clipboard's UTF-16 units. Count only far
        // enough to distinguish the last unprompted unit from the first over.
        let large = self.large_paste_warning && text.encode_utf16().nth(5 * 1024).is_some();
        let has_control = text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'));
        let warning = if has_control {
            Some(PasteWarning::ControlCharacters)
        } else {
            match (warn_multiline && text.contains(['\r', '\n']), large) {
                (true, true) => Some(PasteWarning::LargeMultiLine),
                (true, false) => Some(PasteWarning::MultiLine),
                (false, true) => Some(PasteWarning::Large),
                (false, false) => None,
            }
        };
        (text, warning)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub row: isize,
    pub col: usize,
}
#[derive(Clone, Debug)]
pub struct Selection {
    pub anchor: Point,
    pub end: Point,
    /// The upper endpoint is an insertion point instead of a selected cell.
    /// Select All uses this at column zero after a final hard line break.
    pub end_exclusive: bool,
    pub block: bool,
    pub alternate: bool,
    pub active: bool,
    pub dragging: bool,
    unit_drag: Option<Box<UnitDrag>>,
    pub cols: usize,
    lines: BTreeMap<isize, Arc<wezterm_term::Line>>,
    clear_generation: Option<u64>,
    observed_screen: Option<crate::copy_mode::ScreenId>,
}
impl Selection {
    pub fn new(point: Point, block: bool, alternate: bool) -> Self {
        Self {
            anchor: point,
            end: point,
            end_exclusive: false,
            block,
            alternate,
            active: false,
            dragging: true,
            unit_drag: None,
            cols: 0,
            lines: BTreeMap::new(),
            clear_generation: None,
            observed_screen: None,
        }
    }
    pub fn survives_scrollback_clear(&self, frame: &Snapshot) -> bool {
        self.alternate
            || self
                .clear_generation
                .is_none_or(|old| old == frame.scrollback_clear_generation)
            || frame
                .scrollback_clear_floor
                .is_none_or(|floor| self.anchor.row.min(self.end.row) >= floor)
    }

    pub fn reconcile_scrollback_clear(&mut self, frame: &Snapshot) -> bool {
        if !self.survives_scrollback_clear(frame) {
            return false;
        }
        if self
            .clear_generation
            .replace(frame.scrollback_clear_generation)
            != Some(frame.scrollback_clear_generation)
            && !self.alternate
            && let Some(floor) = frame.scrollback_clear_floor
        {
            self.lines = self.lines.split_off(&floor);
        }
        true
    }

    pub fn observe(&mut self, frame: &Snapshot) {
        self.observed_screen.get_or_insert_with(|| frame.into());
        if !self.reconcile_scrollback_clear(frame) {
            return;
        }
        if self.cols != 0 && self.cols != frame.cols {
            self.active = false;
            self.finish_drag();
            self.lines.clear();
        }
        self.cols = frame.cols;
        for (i, line) in frame.rows.iter().enumerate() {
            self.lines
                .insert(frame.first_stable_row + i as isize, line.clone());
        }
        while self.lines.len() > 10000 {
            self.lines.pop_first();
        }
    }
    pub fn begin_drag(&mut self, frame: &Snapshot, point: Point, clicks: u8, delimiters: &str) {
        self.dragging = true;
        self.unit_drag = None;
        self.update(point);
        let unit = match clicks {
            2 => ClickUnit::Word,
            3 => ClickUnit::Line,
            _ => return,
        };
        let (first, last) = unit.bounds(frame, point, delimiters, !self.block);
        if self.block {
            self.anchor.col = first.col;
        } else {
            self.anchor = first;
            self.unit_drag = Some(Box::new(UnitDrag {
                unit,
                first,
                last,
                pointer_col: point.col,
                delimiters: delimiters.into(),
            }));
        }
        self.end = last;
        self.active = true;
    }

    pub fn finish_drag(&mut self) {
        self.dragging = false;
        self.unit_drag = None;
    }

    pub fn drag_to(&mut self, frame: &Snapshot, point: Point) {
        if !self.dragging {
            return;
        }
        let Some(origin) = &mut self.unit_drag else {
            self.update(point);
            return;
        };
        origin.pointer_col = point.col;
        // Keep the original word or line selected even if the pointer
        // jitters inside it or reverses direction across the press.
        if point < origin.first {
            self.anchor = origin.last;
            self.end = origin.unit.bounds(frame, point, &origin.delimiters, true).0;
        } else if point > origin.last {
            self.anchor = origin.first;
            self.end = origin.unit.bounds(frame, point, &origin.delimiters, true).1;
        } else {
            self.anchor = origin.first;
            self.end = origin.last;
        }
    }

    pub fn scroll_drag_to(&mut self, frame: &Snapshot, row: isize) {
        // The pointer can be several cells away from a snapped word boundary.
        let col = self
            .unit_drag
            .as_ref()
            .map_or(self.end.col, |drag| drag.pointer_col);
        self.drag_to(frame, Point { row, col });
    }

    pub fn update(&mut self, point: Point) {
        if point != self.anchor {
            self.active = true;
        }
        self.end = point;
        self.end_exclusive = false;
    }
    pub fn span(&self, row: isize, cols: usize) -> Option<Range<usize>> {
        if !self.active {
            return None;
        }
        let (first, last) = if self.anchor <= self.end {
            (self.anchor, self.end)
        } else {
            (self.end, self.anchor)
        };
        if row < first.row || row > last.row {
            return None;
        }
        let (start, end) = if self.block {
            (
                self.anchor.col.min(self.end.col),
                self.anchor.col.max(self.end.col).saturating_add(1),
            )
        } else {
            (
                if row == first.row { first.col } else { 0 },
                if row == last.row {
                    last.col.saturating_add(usize::from(!self.end_exclusive))
                } else {
                    cols
                },
            )
        };
        Some(start.min(cols)..end.min(cols))
    }
    pub fn can_copy(&self, frame: &Snapshot) -> bool {
        self.active
            && self.alternate == frame.alternate
            && self.cols == frame.cols
            && self.survives_scrollback_clear(frame)
    }
    pub(crate) fn can_adjust(&self, frame: &Snapshot) -> bool {
        self.can_copy(frame)
            && !self.dragging
            && !self.end_exclusive
            && self.observed_screen == Some(frame.into())
            && self.anchor.col < frame.cols
            && self.end.col < frame.cols
    }
    pub fn text(&self, frame: &Snapshot, trim_block: bool) -> String {
        self.text_bounded(frame, trim_block, usize::MAX)
            .expect("unlimited selection")
    }

    pub fn text_bounded(
        &self,
        frame: &Snapshot,
        trim_block: bool,
        limit: usize,
    ) -> Result<String, &'static str> {
        if !self.can_copy(frame) {
            return Ok(String::new());
        }
        let first = self.anchor.row.min(self.end.row);
        let last = self.anchor.row.max(self.end.row);
        let mut lines: BTreeMap<_, _> = self
            .lines
            .range(first..=last)
            .map(|(&row, line)| (row, line))
            .collect();
        for (i, line) in frame.rows.iter().enumerate() {
            let row = frame.first_stable_row + i as isize;
            if (first..=last).contains(&row) {
                lines.insert(row, line);
            }
        }
        self.text_from_rows(
            lines.into_iter().map(|(row, line)| (row, &**line)),
            trim_block,
            limit,
        )
    }

    pub(crate) fn text_from_rows<'a>(
        &self,
        lines: impl Iterator<Item = (isize, &'a wezterm_term::Line)>,
        trim_block: bool,
        limit: usize,
    ) -> Result<String, &'static str> {
        self.format_rows(
            lines,
            trim_block,
            limit,
            "Selection exceeds the clipboard size limit",
        )
    }

    fn format_rows<'a>(
        &self,
        lines: impl Iterator<Item = (isize, &'a wezterm_term::Line)>,
        trim_block: bool,
        limit: usize,
        limit_error: &'static str,
    ) -> Result<String, &'static str> {
        let shape = match (self.block, trim_block) {
            (false, _) => TextShape::Linear,
            (true, true) => TextShape::TrimmedBlock,
            (true, false) => TextShape::PaddedBlock,
        };
        plain_text(
            lines.filter_map(|(row, line)| Some((line, self.span(row, self.cols)?))),
            self.cols,
            shape,
            TextVisibility::Visible,
            limit,
            limit_error,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextShape {
    Linear,
    TrimmedBlock,
    PaddedBlock,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextVisibility {
    All,
    Visible,
}

/// Copy and export use the same grapheme, wrap and whitespace rules. Check the
/// actual UTF-8 byte count before appending, including column gaps and CRLF.
pub(crate) fn plain_text<'a>(
    rows: impl Iterator<Item = (&'a wezterm_term::Line, Range<usize>)>,
    cols: usize,
    shape: TextShape,
    visibility: TextVisibility,
    limit: usize,
    limit_error: &'static str,
) -> Result<String, &'static str> {
    let mut output = String::new();
    let mut hard_break = false;
    for (line, range) in rows {
        if hard_break {
            append_text(&mut output, 0, "\r\n", limit, limit_error)?;
        }
        hard_break =
            shape != TextShape::Linear || range.end != cols || !line.last_cell_was_wrapped();
        let row_cols = (cols / wezterm_term::line_width_scale(line)).max(cols.min(1));
        let range = range.start.min(row_cols)..range.end.min(row_cols);
        let trim = hard_break && shape != TextShape::PaddedBlock;
        let last_text = if trim {
            // Locate the last non-whitespace cell before allocating. A large
            // blank or padded row can legitimately serialize to zero bytes.
            let last = line
                .visible_cells()
                .take_while(|c| c.cell_index() < range.end)
                .filter(|c| visibility == TextVisibility::All || !c.attrs().invisible())
                .filter(|c| {
                    c.cell_index() + c.width() > range.start && !c.str().trim_end().is_empty()
                })
                .last();
            let Some(cell) = last else { continue };
            Some(cell.cell_index())
        } else {
            None
        };
        let mut column = range.start;
        for cell in line
            .visible_cells()
            .take_while(|c| c.cell_index() < range.end)
        {
            let start = cell.cell_index();
            if start + cell.width() <= range.start {
                continue;
            }
            if visibility == TextVisibility::Visible && cell.attrs().invisible() {
                // A concealed run can end exactly at a soft wrap, with no
                // following cell in this row to account for the gap.
                let end = (start + cell.width()).min(range.end);
                append_text(
                    &mut output,
                    end.saturating_sub(column),
                    "",
                    limit,
                    limit_error,
                )?;
                column = end;
                continue;
            }
            let last = Some(start) == last_text;
            let text = if last {
                cell.str().trim_end()
            } else {
                cell.str()
            };
            append_text(
                &mut output,
                start.saturating_sub(column),
                text,
                limit,
                limit_error,
            )?;
            column = start + cell.width();
            if last {
                break;
            }
        }
        if shape == TextShape::PaddedBlock {
            append_text(
                &mut output,
                range.end.saturating_sub(column),
                "",
                limit,
                limit_error,
            )?;
        }
    }
    Ok(output)
}

fn append_text(
    output: &mut String,
    spaces: usize,
    text: &str,
    limit: usize,
    limit_error: &'static str,
) -> Result<(), &'static str> {
    let size = output
        .len()
        .checked_add(spaces)
        .and_then(|size| size.checked_add(text.len()))
        .filter(|&size| size <= limit)
        .ok_or(limit_error)?;
    if size > output.capacity() {
        let capacity = size
            .max(output.capacity().saturating_mul(2))
            .max(64)
            .min(limit);
        output
            .try_reserve_exact(capacity - output.len())
            .map_err(|_| "Not enough memory to capture terminal text")?;
    }
    output.extend(std::iter::repeat_n(' ', spaces));
    output.push_str(text);
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordClass {
    Whitespace,
    Delimiter,
    Text,
}

pub fn word_class(grapheme: &str, delimiters: &str) -> WordClass {
    if grapheme.chars().all(char::is_whitespace) {
        WordClass::Whitespace
    } else if grapheme.chars().any(|c| delimiters.contains(c)) {
        WordClass::Delimiter
    } else {
        WordClass::Text
    }
}

pub(crate) fn cell_word_class(cell: &wezterm_term::CellRef<'_>, delimiters: &str) -> WordClass {
    word_class(crate::terminal::visible_cell_text(cell), delimiters)
}

/// The word on one physical row, for callers that need a column range.
pub fn word_range(frame: &Snapshot, point: Point, delimiters: &str) -> Range<usize> {
    let (first, last) = ClickUnit::Word.bounds(frame, point, delimiters, false);
    first.col..last.col.saturating_add(1)
}

/// Inclusive visible bounds of the soft-wrapped line containing this grid row.
pub fn logical_rows(frame: &Snapshot, index: usize) -> (usize, usize) {
    let mut first = index;
    let mut last = index;
    while first > 0 && frame.row_is_wrapped(first - 1) {
        first -= 1;
    }
    while last + 1 < frame.rows.len() && frame.row_is_wrapped(last) {
        last += 1;
    }
    (first, last)
}

#[derive(Clone, Copy, Debug)]
enum ClickUnit {
    Word,
    Line,
}

#[derive(Clone, Debug)]
struct UnitDrag {
    unit: ClickUnit,
    first: Point,
    last: Point,
    pointer_col: usize,
    delimiters: Box<str>,
}

impl ClickUnit {
    /// Inclusive endpoints in the visible portion of this logical line.
    fn bounds(
        self,
        frame: &Snapshot,
        point: Point,
        delimiters: &str,
        wrap: bool,
    ) -> (Point, Point) {
        let Some(index) = point
            .row
            .checked_sub(frame.first_stable_row)
            .and_then(|row| usize::try_from(row).ok())
            .filter(|&row| row < frame.rows.len())
        else {
            return (point, point);
        };
        let (first, last) = if wrap {
            logical_rows(frame, index)
        } else {
            (index, index)
        };
        let at = |row: usize, col| Point {
            row: frame.first_stable_row + row as isize,
            col,
        };
        if matches!(self, Self::Line) {
            return (at(first, 0), at(last, frame.cols.saturating_sub(1)));
        }

        // Track the run containing the clicked cell without materializing a
        // string or indexing UTF-8. Both halves of a wide glyph select it.
        let mut class = None;
        let mut start = point;
        let mut end = None;
        for row in first..=last {
            for cell in frame.rows[row]
                .visible_cells()
                .take_while(|c| c.cell_index() < frame.cols)
            {
                let current = cell_word_class(&cell, delimiters);
                if class != Some(current) {
                    if let Some(end) = end {
                        return (start, end);
                    }
                    start = at(row, cell.cell_index());
                    class = Some(current);
                }
                let limit = (cell.cell_index() + cell.width()).min(frame.cols);
                if end.is_some()
                    || (row == index && (cell.cell_index()..limit).contains(&point.col))
                {
                    end = Some(at(row, limit.saturating_sub(1)));
                }
            }
        }
        end.map_or((point, point), |end| (start, end))
    }
}

pub type LinkSpans = Vec<(isize, Range<usize>)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub uri: String,
    pub spans: LinkSpans,
}

pub enum PointerTarget {
    Url(Link),
    Path {
        path: String,
        position: Option<crate::hints::SourcePosition>,
        spans: LinkSpans,
    },
}

pub fn safe_url(uri: &str) -> bool {
    ["http://", "https://", "mailto:"].iter().any(|prefix| {
        uri.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    }) && !uri.chars().any(char::is_control)
}

pub fn safe_terminal_url(uri: &str) -> bool {
    uri.len() <= Hyperlink::MAX_URI_BYTES && safe_url(uri)
}

fn blocked_explicit_link(link: &Hyperlink) -> bool {
    link.uri().is_empty() || link.uri().len() > Hyperlink::MAX_URI_BYTES
}

fn hyperlink_spans(frame: &Snapshot, link: &Arc<Hyperlink>) -> Vec<(isize, Range<usize>)> {
    let mut same_destination = HashMap::new();
    let mut spans: Vec<(isize, Range<usize>)> = Vec::new();
    for (index, line) in frame.rows.iter().enumerate() {
        let row = frame.first_stable_row + index as isize;
        for cell in line
            .visible_cells()
            .take_while(|cell| cell.cell_index() < frame.cols)
            .filter(|cell| !cell.attrs().invisible())
        {
            let Some(candidate) = cell.attrs().hyperlink() else {
                continue;
            };
            // Cells in one run share an Arc. For separately emitted links,
            // check the destination once per Arc to preserve URI highlighting.
            if !Arc::ptr_eq(candidate, link)
                && !*same_destination
                    .entry(Arc::as_ptr(candidate))
                    .or_insert_with(|| candidate.uri() == link.uri())
            {
                continue;
            }
            let start = cell.cell_index();
            let end = (start + cell.width()).min(frame.cols);
            if let Some((last_row, cols)) = spans.last_mut()
                && *last_row == row
                && cols.end == start
            {
                cols.end = end;
            } else {
                spans.push((row, start..end));
            }
        }
    }
    spans
}

/// Keep hidden cells inside URL and path tokens so the scanner rejects the
/// entire match. Whitespace would make a visible prefix a different target.
pub(crate) fn target_cell_text<'a>(cell: &'a wezterm_term::CellRef<'_>) -> &'a str {
    if cell.attrs().invisible() {
        "\u{fffc}"
    } else {
        cell.str()
    }
}

pub fn link_at(frame: &Snapshot, point: Point, detect: bool) -> Option<Link> {
    match pointer_target(frame, point, detect, false)? {
        PointerTarget::Url(link) => Some(link),
        PointerTarget::Path { .. } => None,
    }
}

/// Use the URL hit test's logical line and cell map. Only consider file
/// locations when the caller can open them and the pointer gesture requests it.
pub fn pointer_target(
    frame: &Snapshot,
    point: Point,
    detect: bool,
    paths: bool,
) -> Option<PointerTarget> {
    if point.col >= frame.cols {
        return None;
    }
    let index = usize::try_from(point.row - frame.first_stable_row).ok()?;
    let line = frame.rows.get(index)?;
    let cell = line
        .visible_cells()
        .find(|c| c.cell_index() <= point.col && c.cell_index() + c.width() > point.col)?;
    if cell.attrs().invisible() {
        return None;
    }
    if let Some(link) = cell.attrs().hyperlink() {
        if blocked_explicit_link(link) {
            return None;
        }
        if safe_terminal_url(link.uri()) {
            return Some(PointerTarget::Url(Link {
                uri: link.uri().to_owned(),
                spans: hyperlink_spans(frame, link),
            }));
        }
    }
    if !detect {
        return None;
    }
    let (first, last) = logical_rows(frame, index);
    let mut text = String::new();
    let mut map = Vec::new();
    for y in first..=last {
        for cell in frame.rows[y]
            .visible_cells()
            .take_while(|c| c.cell_index() < frame.cols)
        {
            let start = text.len();
            text.push_str(target_cell_text(&cell));
            map.push((
                start..text.len(),
                Point {
                    row: frame.first_stable_row + y as isize,
                    col: cell.cell_index(),
                },
                cell.width().min(frame.cols - cell.cell_index()),
                cell.attrs().invisible()
                    || cell
                        .attrs()
                        .hyperlink()
                        .is_some_and(|link| blocked_explicit_link(link)),
                cell.attrs().hyperlink().is_some(),
            ));
        }
    }
    let (at_pointer, ..) = map.iter().find(|(_, p, width, ..)| {
        p.row == point.row && (p.col..p.col + width).contains(&point.col)
    })?;
    let overlaps = |left: &Range<usize>, right: &Range<usize>| {
        left.start < right.end && right.start < left.end
    };
    let spans = |range: &Range<usize>, path: bool| -> Option<LinkSpans> {
        map.iter()
            .filter(|(bytes, ..)| overlaps(bytes, range))
            .map(|(_, p, width, blocked, explicit)| {
                (!(*blocked || path && *explicit)).then_some((p.row, p.col..p.col + width))
            })
            .collect()
    };
    if let Some((range, uri)) = text_urls(&text).find(|(range, _)| overlaps(at_pointer, range)) {
        return Some(PointerTarget::Url(Link {
            uri,
            spans: spans(&range, false)?,
        }));
    }
    if !paths || text.len() > 16 * 1024 {
        return None;
    }
    let location =
        crate::hints::path_tokens(&text).find(|item| overlaps(at_pointer, &item.token))?;
    if text_urls(&text).any(|(range, _)| overlaps(&range, &location.token)) {
        return None;
    }
    let hit = if location.position.is_some() {
        &location.token
    } else {
        &location.path
    };
    if !overlaps(hit, at_pointer) {
        return None;
    }
    Some(PointerTarget::Path {
        path: text[location.path.clone()].to_owned(),
        position: location.position,
        spans: spans(hit, true)?,
    })
}

/// Shared by pointer hit testing and keyboard hints, including punctuation rules.
pub(crate) fn text_urls(text: &str) -> impl Iterator<Item = (Range<usize>, String)> + '_ {
    static URL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)(?:https?://|mailto:|www\.)[^\s\p{Cc}<>"'`]*"#).unwrap()
    });
    URL.find_iter(text).filter_map(|m| {
        let mut url = m.as_str().trim_end_matches(['.', ',', ';', '!', '?']);
        if url.len() > Hyperlink::MAX_URI_BYTES {
            return None;
        }
        let surplus = |open, close| {
            url.matches(close)
                .count()
                .saturating_sub(url.matches(open).count())
        };
        let mut excess = [surplus('(', ')'), surplus('[', ']'), surplus('{', '}')];
        while let Some(byte) = url.as_bytes().last() {
            if let Some(i) = b")]}".iter().position(|c| c == byte) {
                if excess[i] == 0 {
                    break;
                }
                excess[i] -= 1;
            } else if !b".,;!?".contains(byte) {
                break;
            }
            url = &url[..url.len() - 1];
        }
        let range = m.start()..m.start() + url.len();
        if url.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("www.")) {
            const SCHEME: &str = "https://";
            (url.len() <= Hyperlink::MAX_URI_BYTES - SCHEME.len())
                .then(|| (range, format!("{SCHEME}{url}")))
        } else {
            safe_url(url).then(|| (range, url.to_owned()))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_placement_preserves_old_settings_and_the_last_sidebar_layout() {
        let mut settings: Interaction = serde_json::from_str(r#"{"tabSidebar":true}"#).unwrap();
        assert_eq!(settings.tab_placement(), TabPlacement::Both);
        assert_eq!(Interaction::default().tab_placement(), TabPlacement::Top);
        settings.set_tab_placement(TabPlacement::Left);
        settings.set_tab_placement(TabPlacement::Top);
        assert_eq!(settings.tab_placement(), TabPlacement::Top);
        let mut saved: Interaction =
            serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
        saved.tab_sidebar = true;
        assert_eq!(saved.tab_placement(), TabPlacement::Left);
        saved.set_tab_placement(TabPlacement::Both);
        assert_eq!(saved.tab_placement(), TabPlacement::Both);
        assert!(!saved.hide_top_tabs_with_sidebar);
    }

    #[test]
    fn legacy_osc52_settings_keep_their_scope_and_the_disable_switch_takes_precedence() {
        use crate::clipboard::RemoteClipboardPolicy::*;
        for (json, expected) in [
            (r#"{}"#, ForegroundPane),
            (r#"{"osc52":true}"#, ForegroundPane),
            (r#"{"osc52ForegroundOnly":false}"#, AnyPane),
            (r#"{"osc52":false}"#, Disabled),
            (r#"{"osc52ForegroundOnly":true}"#, ForegroundPane),
            (r#"{"osc52":false,"osc52ForegroundOnly":true}"#, Disabled),
            (r#"{"osc52":false,"osc52ForegroundOnly":false}"#, Disabled),
        ] {
            let settings: Interaction = serde_json::from_str(json).unwrap();
            assert_eq!(settings.remote_clipboard_policy(), expected);
        }
    }
    fn screen(bytes: &[u8], cols: usize) -> Snapshot {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut terminal = crate::terminal::create(
            wezterm_term::TerminalSize {
                cols,
                rows: 8,
                ..Default::default()
            },
            tx,
        );
        for chunk in bytes.chunks(7) {
            terminal.advance_bytes(chunk);
        }
        Snapshot::capture(&terminal, None, 1, 0, "test".into(), 0)
    }
    fn selection(
        frame: &Snapshot,
        start: (usize, usize),
        end: (usize, usize),
        block: bool,
    ) -> Selection {
        let mut selection = Selection::new(
            Point {
                row: frame.first_stable_row + start.0 as isize,
                col: start.1,
            },
            block,
            frame.alternate,
        );
        selection.update(Point {
            row: frame.first_stable_row + end.0 as isize,
            col: end.1,
        });
        selection.observe(frame);
        selection
    }
    #[test]
    fn copying_joins_soft_wraps_trims_hard_lines_and_uses_plain_graphemes() {
        let frame = screen(b"\x1b[31m1234567890abc\x1b[0m\r\nnext   ", 10);
        let selected = selection(&frame, (0, 0), (2, 8), false);
        let expected = "1234567890abc\r\nnext";
        assert_eq!(selected.text(&frame, true), expected);
        assert_eq!(
            selected.text_bounded(&frame, true, expected.len()),
            Ok(expected.into())
        );
        assert!(
            selected
                .text_bounded(&frame, true, expected.len() - 1)
                .is_err()
        );
        let frame = screen("a界e\u{301}z".as_bytes(), 20);
        assert_eq!(
            selection(&frame, (0, 2), (0, 3), false).text(&frame, true),
            "界e\u{301}"
        );
    }
    #[test]
    fn copying_masks_concealed_cells_across_soft_wraps_and_block_edges() {
        let frame = screen("ab\x1b[8m界xy\x1b[28mz".as_bytes(), 4);
        let selected = selection(&frame, (0, 0), (1, 2), false);
        assert_eq!(selected.text(&frame, true), "ab    z");
        assert!(selected.text_bounded(&frame, true, 6).is_err());
        let block = selection(&frame, (0, 1), (1, 2), true);
        assert_eq!(block.text(&frame, false), "b \r\n z");
        assert_eq!(block.text(&frame, true), "b\r\n z");
    }
    #[test]
    fn rectangular_copy_padding_and_reverse_selection() {
        let frame = screen(b"alpha\r\nb\r\ncat", 20);
        let selected = selection(&frame, (2, 4), (0, 0), true);
        assert_eq!(selected.text(&frame, true), "alpha\r\nb\r\ncat");
        assert_eq!(selected.text(&frame, false), "alpha\r\nb    \r\ncat  ");
        let mut other = frame.clone();
        other.alternate = !other.alternate;
        assert!(selected.text(&other, true).is_empty());
    }
    #[test]
    fn double_click_joins_only_matching_cells_on_soft_wraps() {
        let frame = screen("ab:cd界fg/hi\r\njkl".as_bytes(), 5);
        let first = frame.first_stable_row;
        let select = |row, col, delimiters, block| {
            let point = Point {
                row: first + row,
                col,
            };
            let mut selection = Selection::new(point, block, frame.alternate);
            selection.begin_drag(&frame, point, 2, delimiters);
            selection.observe(&frame);
            selection.text(&frame, true)
        };
        for (row, col) in [(0, 3), (0, 4), (1, 0), (1, 1), (1, 3)] {
            assert_eq!(select(row, col, ":/", false), "cd界fg");
        }
        assert_eq!(select(1, 1, ":", false), "cd界fg/hi");
        assert_eq!(select(2, 1, "", false), "ab:cd界fg/hi");
        assert_eq!(select(3, 0, "", false), "jkl");
        assert_eq!(select(1, 1, ":/", true), "界fg");
        assert_eq!(select(0, 4, ":/", true), "cd");
    }

    #[test]
    fn triple_click_stops_at_hard_breaks_and_viewport_edges() {
        let mut frame = screen(b"ok\r\n/one/two/three\r\nnext", 5);
        let select = |frame: &Snapshot, row, clicks, block| {
            let point = Point {
                row: frame.first_stable_row + row,
                col: 1,
            };
            let mut selection = Selection::new(point, block, frame.alternate);
            selection.begin_drag(frame, point, clicks, "");
            selection.observe(frame);
            selection.text(frame, true)
        };
        for row in 1..=3 {
            assert_eq!(select(&frame, row, 3, false), "/one/two/three");
        }
        assert_eq!(select(&frame, 2, 3, true), "two/t");
        frame.rows = frame.rows[2..3].to_vec();
        frame.first_stable_row += 2;
        for clicks in [2, 3] {
            assert_eq!(select(&frame, 0, clicks, false), "two/t");
        }
    }

    #[test]
    fn double_click_drag_keeps_the_whole_word_across_moves_and_reversals() {
        let frame = screen(b"one/beta/three", 6);
        let point = |row, col| Point {
            row: frame.first_stable_row + row,
            col,
        };
        let mut s = Selection::new(point(1, 0), false, false);
        s.begin_drag(&frame, s.anchor, 2, "/");
        s.observe(&frame);
        for (to, expected) in [
            (point(0, 5), "beta"),
            (point(1, 3), "beta/three"),
            (point(0, 2), "one/beta"),
            (point(0, 3), "/beta"),
            (point(1, 1), "beta"),
            (point(2, 0), "beta/three"),
        ] {
            s.drag_to(&frame, to);
            assert_eq!(s.text(&frame, true), expected);
        }
        s.finish_drag();
        s.drag_to(&frame, point(0, 1));
        assert_eq!(s.text(&frame, true), "beta/three");
        // A subsequent single Shift-click extends from the anchor by cells.
        s.begin_drag(&frame, point(1, 0), 1, "/");
        s.drag_to(&frame, point(1, 3));
        assert_eq!(s.text(&frame, true), "beta/t");
    }

    #[test]
    fn triple_click_drag_reverses_by_logical_line() {
        let frame = screen(b"top\r\nmiddle line\r\nbottom", 6);
        let point = |row, col| Point {
            row: frame.first_stable_row + row,
            col,
        };
        let mut s = Selection::new(point(2, 2), false, false);
        s.begin_drag(&frame, s.anchor, 3, "");
        s.observe(&frame);
        s.drag_to(&frame, point(1, 2));
        assert_eq!(s.text(&frame, true), "middle line");
        s.drag_to(&frame, point(3, 0));
        assert_eq!(s.text(&frame, true), "middle line\r\nbottom");
        s.drag_to(&frame, point(0, 2));
        assert_eq!(s.text(&frame, true), "top\r\nmiddle line");
    }

    #[test]
    fn word_auto_scroll_uses_the_pointer_column_and_rectangle_drags_stay_cell_based() {
        let mut frame = screen(b"alpha\r\nlongword\r\nxx f yyy", 10);
        let first = frame.first_stable_row;
        let p = Point { row: first, col: 2 };
        let mut s = Selection::new(p, false, false);
        s.begin_drag(&frame, p, 2, "");
        s.observe(&frame);
        let to = Point {
            row: first + 1,
            col: 3,
        };
        s.drag_to(&frame, to);
        assert_eq!(s.end.col, 7);
        let mut block = Selection::new(p, true, false);
        block.begin_drag(&frame, p, 2, "");
        block.observe(&frame);
        block.drag_to(&frame, to);
        assert_eq!(block.text(&frame, true), "alph\r\nlong");
        frame.rows.remove(0);
        frame.first_stable_row += 1;
        s.observe(&frame);
        s.scroll_drag_to(&frame, first + 2);
        assert_eq!(s.text(&frame, true), "alpha\r\nlongword\r\nxx f");
    }

    #[test]
    fn wrapped_clicks_keep_concealed_text_out_of_word_and_line_selections() {
        let frame = screen(b"ab\x1b[8mcd/ef\x1b[28mgh", 4);
        let select = |row, col, clicks| {
            let point = Point {
                row: frame.first_stable_row + row,
                col,
            };
            let mut selection = Selection::new(point, false, frame.alternate);
            selection.begin_drag(&frame, point, clicks, "/");
            selection.observe(&frame);
            selection
        };
        let hidden = select(1, 0, 2);
        assert_eq!(hidden.anchor.col, 2);
        assert_eq!(hidden.end.col, 2);
        assert_eq!(hidden.end.row - hidden.anchor.row, 1);
        assert_eq!(select(0, 1, 2).text(&frame, true), "ab");
        assert_eq!(select(2, 0, 2).text(&frame, true), "gh");
        assert_eq!(select(1, 0, 3).text(&frame, true), "ab     gh");
    }

    #[test]
    fn word_selection_and_paste_trim_preserve_internal_whitespace() {
        let frame = screen(b"hello/world  words", 30);
        let range = word_range(
            &frame,
            Point {
                row: frame.first_stable_row,
                col: 8,
            },
            &Interaction::default().word_delimiters,
        );
        assert_eq!(range, 6..11);
        assert_eq!(paste_text("one  \r\n  two \r\n\t ", true), "one  \r\n  two");
        assert_eq!(paste_text("x \r\n", false), "x \r\n");
    }

    #[test]
    fn clipboard_paste_warns_for_the_bytes_that_will_be_sent() {
        let mut settings = Interaction::default();
        let text = "one\r\ntwo \r\n";
        assert_eq!(
            settings.clipboard_paste(text, false, false),
            ("one\r\ntwo", Some(PasteWarning::MultiLine))
        );
        assert_eq!(settings.clipboard_paste(text, false, true), (text, None));
        assert_eq!(
            settings.clipboard_paste(text, true, true),
            (text, Some(PasteWarning::MultiLine))
        );
        assert_eq!(
            settings.clipboard_paste("one\r\n", false, false),
            ("one", None)
        );
        assert_eq!(settings.clipboard_paste("", true, false), ("", None));
        settings.multi_line_paste_warning = MultiLinePasteWarning::Always;
        assert_eq!(
            settings.clipboard_paste(text, false, true).1,
            Some(PasteWarning::MultiLine)
        );
        settings.multi_line_paste_warning = MultiLinePasteWarning::Never;
        settings.trim_paste = false;
        assert_eq!(settings.clipboard_paste(text, false, false), (text, None));
    }

    #[test]
    fn large_paste_counts_windows_clipboard_units_and_combines_warnings() {
        let mut settings = Interaction::default();
        let at_limit = "😀".repeat(2560);
        assert!(
            settings
                .clipboard_paste(&at_limit, false, false)
                .1
                .is_none()
        );
        let over = format!("{at_limit}\n");
        assert_eq!(
            settings.clipboard_paste(&over, false, false),
            (at_limit.as_str(), None)
        );
        assert_eq!(
            settings.clipboard_paste(&over, false, true).1,
            Some(PasteWarning::Large)
        );
        assert_eq!(
            settings.clipboard_paste(&over, true, false).1,
            Some(PasteWarning::LargeMultiLine)
        );
        settings.large_paste_warning = false;
        assert_eq!(
            settings.clipboard_paste(&over, true, false).1,
            Some(PasteWarning::MultiLine)
        );
    }

    #[test]
    fn clipboard_paste_warns_on_control_and_escape_characters_even_when_bracketed() {
        let mut settings = Interaction::default();
        for payload in [
            "echo ok\x1b[201~\nid",
            "echo ok\x1b[2\x1b[201~01~\nid",
            "echo ok\u{009b}201~\nid",
            "plain\x07bell",
        ] {
            assert_eq!(
                settings.clipboard_paste(payload, false, true).1,
                Some(PasteWarning::ControlCharacters),
                "{payload:?}"
            );
            settings.multi_line_paste_warning = MultiLinePasteWarning::Never;
            assert_eq!(
                settings.clipboard_paste(payload, false, true).1,
                Some(PasteWarning::ControlCharacters),
                "{payload:?}"
            );
            settings.multi_line_paste_warning = MultiLinePasteWarning::Automatic;
        }
        assert_eq!(settings.clipboard_paste("a\tb", false, true).1, None);
    }

    #[test]
    fn paste_preferences_accept_legacy_booleans_and_round_trip() {
        for (value, mode) in [
            (serde_json::json!(true), MultiLinePasteWarning::Automatic),
            (serde_json::json!(false), MultiLinePasteWarning::Never),
            (serde_json::json!("always"), MultiLinePasteWarning::Always),
        ] {
            let settings: Interaction = serde_json::from_value(
                serde_json::json!({"multiLinePasteWarning":value, "largePasteWarning":false}),
            )
            .unwrap();
            assert_eq!(settings.multi_line_paste_warning, mode);
            let saved = serde_json::to_value(&settings).unwrap();
            assert_eq!(
                saved["multiLinePasteWarning"],
                serde_json::to_value(mode).unwrap()
            );
            assert_eq!(saved["largePasteWarning"], false);
        }
        let old: Interaction = serde_json::from_str("{}").unwrap();
        assert_eq!(
            old.multi_line_paste_warning,
            MultiLinePasteWarning::Automatic
        );
        assert!(old.large_paste_warning);
    }
    #[test]
    fn pointer_paths_include_diagnostic_coordinates_and_soft_wrapped_wide_cells() {
        let frame = screen("src/界.rs:12:3".as_bytes(), 8);
        let row = frame.first_stable_row;
        for point in [
            Point { row, col: 5 },
            Point {
                row: row + 1,
                col: 3,
            },
        ] {
            let Some(PointerTarget::Path {
                path,
                position,
                spans,
            }) = pointer_target(&frame, point, true, true)
            else {
                panic!("missing wrapped file location at {point:?}");
            };
            assert_eq!(path, "src/界.rs");
            assert_eq!(position.unwrap().to_string(), "12:3");
            assert!(spans.contains(&(row, 4..6)));
            assert!(spans.contains(&(row + 1, 3..4)));
            assert!(pointer_target(&frame, point, false, true).is_none());
            assert!(link_at(&frame, point, true).is_none());
        }
        let frame = screen(b"File \"src/task runner.py\", line 4, in check", 51);
        let point = Point {
            row: frame.first_stable_row,
            col: 17,
        };
        assert!(matches!(pointer_target(&frame, point, true, true),
            Some(PointerTarget::Path {path, position: Some(n), ..}) if path == "src/task runner.py" && n.to_string() == "4"));
    }

    #[test]
    fn pointer_paths_never_reinterpret_links_or_concealed_tokens() {
        for text in [
            "src/other.rs\x1b[8m.bak\x1b[28m",
            "src/\x1b]8;;file:///tmp/a\x07other\x1b]8;;\x07.rs",
            "\x1b]8;;file:///tmp/a\x07src/other.rs\x1b]8;;\x07",
            "\"src/a https://example.test/file.txt\"",
        ] {
            let frame = screen(text.as_bytes(), 11);
            let point = Point {
                row: frame.first_stable_row,
                col: 2,
            };
            assert!(
                pointer_target(&frame, point, true, true).is_none(),
                "{text:?}"
            );
        }
        for text in [
            "https://example.test/src/other.rs",
            "\x1b]8;;https://example.test\x07src/other.rs\x1b]8;;\x07",
        ] {
            let frame = screen(text.as_bytes(), 40);
            let point = Point {
                row: frame.first_stable_row,
                col: 2,
            };
            assert!(matches!(
                pointer_target(&frame, point, true, true),
                Some(PointerTarget::Url(_))
            ));
        }
    }

    #[test]
    fn pointer_links_skip_concealed_labels_and_reject_wrapped_hidden_suffixes() {
        let frame = screen(
            "\x1b]8;;https://example.test\x07\x1b[8m界\x1b[28mgo\x1b]8;;\x07".as_bytes(),
            20,
        );
        let row = frame.first_stable_row;
        for detect in [false, true] {
            for col in 0..2 {
                assert!(link_at(&frame, Point { row, col }, detect).is_none());
            }
            let link = link_at(&frame, Point { row, col: 2 }, detect).unwrap();
            assert_eq!(link.spans, [(row, 2..4)]);
        }
        let frame = screen(b"https://good.test\x1b[8m.evil\x1b[28m https://ok.test", 17);
        let row = frame.first_stable_row;
        assert!(link_at(&frame, Point { row, col: 0 }, true).is_none());
        assert!(
            link_at(
                &frame,
                Point {
                    row: row + 1,
                    col: 1
                },
                true
            )
            .is_none()
        );
        assert_eq!(
            link_at(
                &frame,
                Point {
                    row: row + 1,
                    col: 6
                },
                true
            )
            .unwrap()
            .uri,
            "https://ok.test"
        );
    }

    #[test]
    fn urls_cover_wrapped_lines_explicit_links_and_safe_schemes() {
        let frame = screen(b"https://example.com/a(b).", 12);
        let point = Point {
            row: frame.first_stable_row + 1,
            col: 2,
        };
        let link = link_at(&frame, point, true).unwrap();
        assert_eq!(link.uri, "https://example.com/a(b)");
        assert!(
            link.spans
                .iter()
                .any(|(row, _)| *row == frame.first_stable_row)
        );
        assert!(link_at(&frame, point, false).is_none());
        let frame = screen(b"\x1b]8;;https://example.com\x1b\\label\x1b]8;;\x1b\\", 20);
        assert_eq!(
            link_at(
                &frame,
                Point {
                    row: frame.first_stable_row,
                    col: 1
                },
                false
            )
            .unwrap()
            .uri,
            "https://example.com"
        );
        assert!(!safe_url("javascript:alert(1)"));
        assert!(!safe_url("file:///C:/Windows/notepad.exe"));
        assert!(!safe_url("https://example.com\nattack"));
    }

    #[test]
    fn inferred_urls_enforce_the_destination_byte_limit_without_cutting_a_url() {
        let prefix = "HTTPS://example.test/";
        let remaining = Hyperlink::MAX_URI_BYTES - prefix.len();
        let exact = format!(
            "{prefix}{}{}",
            "é".repeat(remaining / 2),
            "x".repeat(remaining % 2)
        );
        let longer = format!("{exact}x");
        assert!(safe_terminal_url(&exact));
        assert!(!safe_terminal_url(&longer));
        assert!(safe_url(&longer));
        let text = format!("{exact}. {longer} https://example.test/next");
        assert_eq!(
            text_urls(&text).map(|(_, uri)| uri).collect::<Vec<_>>(),
            [exact, "https://example.test/next".to_owned()]
        );

        let prefix = "www.example.test/";
        let token = format!(
            "{prefix}{}",
            "x".repeat(Hyperlink::MAX_URI_BYTES - "https://".len() - prefix.len())
        );
        assert_eq!(
            text_urls(&token).next().unwrap().1.len(),
            Hyperlink::MAX_URI_BYTES
        );
        assert!(text_urls(&format!("{token}x")).next().is_none());
    }

    #[test]
    fn hyperlink_parser_counts_uri_separators_and_preserves_rejected_labels() {
        let tail = "a".repeat(Hyperlink::MAX_URI_BYTES - 2);
        let allowed = Hyperlink::parse(&[b"8", b"id=example", b"x", tail.as_bytes()])
            .unwrap()
            .unwrap();
        assert_eq!(allowed.uri().len(), Hyperlink::MAX_URI_BYTES);
        assert!(allowed.uri().starts_with("x;"));
        assert_eq!(
            allowed.params().get("id").map(String::as_str),
            Some("example")
        );

        let rejected = Hyperlink::parse(&[b"8", b"", b"xx", tail.as_bytes()])
            .unwrap()
            .unwrap();
        assert!(rejected.uri().is_empty());
        let marker = rejected.to_string();
        assert!(marker.len() < 64);
        let fields: Vec<_> = marker.as_bytes().split(|byte| *byte == b';').collect();
        assert_eq!(Hyperlink::parse(&fields).unwrap(), Some(rejected));

        let params = format!("id={}", "a".repeat(Hyperlink::MAX_PARAMS_BYTES - 3));
        assert_eq!(
            Hyperlink::parse(&[b"8", params.as_bytes(), b"https://example.test"])
                .unwrap()
                .unwrap()
                .uri(),
            "https://example.test"
        );
        let params = format!("{params}a");
        assert!(
            Hyperlink::parse(&[b"8", params.as_bytes(), b"https://example.test"])
                .unwrap()
                .unwrap()
                .uri()
                .is_empty()
        );
        assert!(Hyperlink::parse(&[b"8", b"", b""]).unwrap().is_none());
    }

    #[test]
    fn osc8_keeps_semicolon_urls_across_fragments_and_rejects_the_whole_overlong_link() {
        let uri = format!("https://example.test/{}last", "item;".repeat(80));
        let overlong = format!("{uri}{}", "x".repeat(Hyperlink::MAX_URI_BYTES));
        let bytes = format!(
            "\x1b]8;id=first;{uri}\x1b\\first \x1b]8;;{overlong}\x1b\\second\x1b]8;;\x1b\\"
        );
        let frame = screen(bytes.as_bytes(), 20);
        let row = frame.first_stable_row;
        assert_eq!(
            link_at(&frame, Point { row, col: 0 }, false).unwrap().uri,
            uri
        );
        assert!(link_at(&frame, Point { row, col: 6 }, true).is_none());
        let cell = frame.rows[0]
            .visible_cells()
            .find(|c| c.cell_index() == 6)
            .unwrap();
        assert!(cell.attrs().hyperlink().unwrap().uri().is_empty());
    }

    #[test]
    fn explicit_hover_groups_visible_cells_by_destination() {
        let frame = screen(
            concat!(
                "\x1b]8;id=first;https://example.test/a\x07hello\x1b]8;;\x07\r\n",
                "\x1b]8;id=second;https://example.test/a\x1b\\same\x1b]8;;\x1b\\ ",
                "\x1b]8;id=second;https://example.test/b\x07other\x1b]8;;\x07",
            )
            .as_bytes(),
            20,
        );
        let first = frame.first_stable_row;
        let link = link_at(&frame, Point { row: first, col: 1 }, false).unwrap();
        assert_eq!(link.uri, "https://example.test/a");
        assert_eq!(link.spans, [(first, 0..5), (first + 1, 0..4)]);
        assert!(
            link_at(
                &frame,
                Point {
                    row: first,
                    col: frame.cols
                },
                true
            )
            .is_none()
        );
    }

    #[test]
    fn rejected_explicit_links_block_hover_for_their_label_and_overlapping_urls() {
        let params = format!("id={}", "a".repeat(Hyperlink::MAX_PARAMS_BYTES));
        let label = "https://example.test/label";
        let nearby = "https://example.test/nearby";
        let contents = format!(
            concat!(
                "\x1b]8;;https://example.test/old\x07old ",
                "\x1b]8;{0};https://example.test/destination\x07{1}\x1b]8;;\x07 {2}\r\n",
                "https://example.test/\x1b]8;{0};https://example.test/destination\x07part\x1b]8;;\x07",
            ),
            params, label, nearby
        );
        let frame = screen(contents.as_bytes(), 80);
        let first = frame.first_stable_row;
        assert_eq!(
            link_at(&frame, Point { row: first, col: 1 }, true)
                .unwrap()
                .uri,
            "https://example.test/old"
        );
        assert!(link_at(&frame, Point { row: first, col: 5 }, true).is_none());
        assert_eq!(
            link_at(
                &frame,
                Point {
                    row: first,
                    col: 5 + label.len()
                },
                true
            )
            .unwrap()
            .uri,
            nearby
        );
        assert!(
            link_at(
                &frame,
                Point {
                    row: first + 1,
                    col: 5
                },
                true
            )
            .is_none()
        );
    }
    #[test]
    fn clearing_scrollback_invalidates_only_selections_touching_erased_rows() {
        let original = screen(b"old\r\nkeep\r\nlast", 12);
        let first = original.first_stable_row;
        let mut reversed = selection(&original, (2, 3), (0, 1), true);
        let mut retained = selection(&original, (1, 0), (2, 3), false);
        // "keep" was on screen at clear time, then ordinary output evicted it
        // before the UI observed this frame. Its selection is still copyable.
        let mut frame = screen(b"last\r\nnew", 12);
        frame.first_stable_row = first + 2;
        frame.oldest_stable_row = first + 2;
        frame.scrollback_clear_generation += 1;
        frame.scrollback_clear_floor = Some(first + 1);
        // Copy can run before the UI has received the committed frame notification.
        assert_eq!(reversed.text(&frame, true), "");
        assert!(!reversed.reconcile_scrollback_clear(&frame));
        assert!(retained.reconcile_scrollback_clear(&frame));
        assert!(!retained.lines.contains_key(&first));
        assert_eq!(retained.text(&frame, true), "keep\r\nlast");
    }

    #[test]
    fn selection_remembers_rows_scrolled_out_of_the_viewport() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut terminal = crate::terminal::create(
            wezterm_term::TerminalSize {
                cols: 10,
                rows: 2,
                ..Default::default()
            },
            tx,
        );
        terminal.advance_bytes(b"first\r\nsecond");
        let first = Snapshot::capture(&terminal, None, 1, 0, "test".into(), 0);
        let mut selected = selection(&first, (0, 0), (1, 5), false);
        terminal.advance_bytes(b"\r\nthird\r\nfourth");
        let last = Snapshot::capture(&terminal, None, 2, 0, "test".into(), 0);
        selected.observe(&last);
        selected.update(Point {
            row: last.first_stable_row + 1,
            col: 5,
        });
        assert_eq!(
            selected.text(&last, true),
            "first\r\nsecond\r\nthird\r\nfourth"
        );
    }
}
