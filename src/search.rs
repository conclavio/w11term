//! Scrollback search with stable cell coordinates and text queries for pickers and saved reports.
use crate::interaction::Point;
use crate::terminal::visible_cell_text as visible_text;
use regex::{Regex, RegexBuilder};
use std::sync::Arc;
use wezterm_term::{SemanticType, Terminal};

mod bookmark;
pub use bookmark::MatchBookmark;
mod context;
pub use context::ContextLine;
pub(crate) use context::logical_line;
mod copy_match;
pub use copy_match::MatchText;
mod copy_lines;
pub use copy_lines::{LineRequest, LineTarget};
mod occurrences;
pub use occurrences::{CopyLookup, CopyMatch};
mod values;
pub use values::{ValueCount, ValueSet};
mod line_watch;
pub use line_watch::MatchLocation;
pub mod highlights;
mod literal;
mod navigation;
mod newest;
pub use navigation::FindPage;
use navigation::Position;
mod panes;
pub mod query;
pub mod saved;
pub use panes::{
    PaneSearchAnchor, PaneSearchBatch, PaneSearchPreview, PaneSearchQuery, PaneSearchTarget,
};

const LIMIT: usize = 10_000;
const PAGE_LIMIT: usize = 64;

/// Bound both the number of retained anchors and the size of a control reply.
pub(crate) fn match_page(offset: usize, limit: usize) -> Result<std::ops::Range<usize>, String> {
    if offset >= LIMIT {
        return Err(format!("--offset must be between 0 and {}", LIMIT - 1));
    }
    if !(1..=PAGE_LIMIT).contains(&limit) {
        return Err(format!("--limit must be between 1 and {PAGE_LIMIT}"));
    }
    Ok(offset..(offset + limit).min(LIMIT))
}
pub const MAX_QUERY_BYTES: usize = 4096;
// Buffer one logical line and its cell offsets. Each stored cell contributes
// at least one byte, so this bound also limits the coordinate map.
const MAX_REGEX_LINE_BYTES: usize = 64 * 1024;

/// Validate a one-based occurrence number for a retained search result.
pub fn validate_occurrence(number: usize) -> Result<(), String> {
    if (1..=LIMIT).contains(&number) {
        Ok(())
    } else {
        Err(format!("occurrence must be between 1 and {LIMIT}"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub spans: Vec<(Point, usize)>,
    // More than one regex or literal hit can start in one grapheme.
    ordinal: usize,
}
impl Match {
    fn from_cells<'a>(cells: impl Iterator<Item = &'a Cell>, ordinal: usize) -> Option<Self> {
        let mut spans: Vec<(Point, usize)> = Vec::new();
        for cell in cells {
            if let Some((point, right)) = spans.last_mut().filter(|(p, _)| p.row == cell.point.row)
            {
                *right = (*right).max(cell.point.col + cell.width);
                point.col = point.col.min(cell.point.col);
            } else {
                spans.push((cell.point, cell.point.col + cell.width));
            }
        }
        (!spans.is_empty()).then_some(Self { spans, ordinal })
    }

    pub fn start(&self) -> Point {
        self.spans[0].0
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchSnapshot {
    pub query: String,
    /// Named and unnamed groups in the Find export menu, starting at group 1.
    pub capture_names: Arc<[Option<String>]>,
    pub sensitive: bool,
    pub regex: bool,
    pub whole_word: bool,
    pub error: Option<String>,
    pub incomplete: bool,
    pub total: usize,
    pub selected: Option<usize>,
    /// Sorted, distinct stable physical rows on which a retained match starts.
    pub match_rows: Arc<[isize]>,
    pub selected_row: Option<isize>,
    pub bookmark: Option<MatchBookmark>,
    pub matched_text: Option<MatchText>,
    pub line_target: Option<LineTarget>,
    pub truncated: bool,
    pub newest_window: bool,
    pub page: Option<FindPage>,
    pub visible: Vec<(bool, Match)>,
}
#[derive(Default)]
pub struct Search {
    pub open: bool,
    pub query: String,
    sensitive: bool,
    regex: bool,
    whole_word: bool,
    compiled: Option<Regex>,
    capture_names: Arc<[Option<String>]>,
    error: Option<String>,
    incomplete: bool,
    matches: Vec<Match>,
    match_rows: Arc<[isize]>,
    match_row_epoch: u64,
    match_seqno: usize,
    matched_text: Option<MatchText>,
    selected: Option<usize>,
    truncated: bool,
    newest_window: bool,
    list_newest_first: Option<bool>,
    boundary: Option<Position>,
    alternate: bool,
}
struct Cell {
    start: usize,
    end: usize,
    point: Point,
    width: usize,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct SearchOptions {
    pub sensitive: bool,
    pub regex: bool,
    pub whole_word: bool,
}

impl SearchOptions {
    fn compile(self, query: &str) -> Result<Option<Regex>, String> {
        if query.len() > MAX_QUERY_BYTES {
            return Err(format!("Search text exceeds {MAX_QUERY_BYTES} UTF-8 bytes"));
        }
        if !self.regex || query.is_empty() {
            return Ok(None);
        }
        if !self.whole_word {
            return compile_regex(query, self.sensitive).map(Some);
        }
        compile_regex(&whole_word_pattern(query)?, self.sensitive).map(Some)
    }
}

/// Wrap regex source (including escaped literals) for terminal and log searches.
pub(crate) fn whole_word_pattern(query: &str) -> Result<String, String> {
    // Parse first so a malformed group cannot close the wrapper. A final
    // extended-mode comment would otherwise eat its closing parenthesis.
    let parsed = regex_syntax::ast::parse::Parser::new()
        .parse_with_comments(query)
        .map_err(|error| {
            error
                .kind()
                .to_string()
                .chars()
                .take(160)
                .collect::<String>()
        })?;
    let newline = if parsed
        .comments
        .last()
        .is_some_and(|c| c.span.end.offset == query.len())
    {
        "\n"
    } else {
        ""
    };
    // Half boundaries test only the outside characters, so CLI flags
    // and paths can start or end with punctuation. Keep both assertions
    // inside the regex engine so it can try a longer alternative.
    Ok(format!(
        r"\b{{start-half}}(?:{query}{newline})\b{{end-half}}"
    ))
}

impl Search {
    pub fn configure(
        &mut self,
        query: String,
        sensitive: bool,
        terminal: &Terminal,
        offset: usize,
    ) -> usize {
        self.configure_with_mode(query, sensitive, false, terminal, offset)
    }

    pub fn configure_with_mode(
        &mut self,
        query: String,
        sensitive: bool,
        regex: bool,
        terminal: &Terminal,
        offset: usize,
    ) -> usize {
        self.configure_with_options(
            query,
            SearchOptions {
                sensitive,
                regex,
                whole_word: false,
            },
            terminal,
            offset,
        )
    }

    pub fn configure_with_options(
        &mut self,
        query: String,
        options: SearchOptions,
        terminal: &Terminal,
        offset: usize,
    ) -> usize {
        let changed = self.query != query
            || self.sensitive != options.sensitive
            || self.regex != options.regex
            || self.whole_word != options.whole_word;
        if changed || !self.open {
            self.selected = None;
            self.newest_window = false;
            self.list_newest_first = None;
            self.boundary = None;
            // A click can arrive after editing or reopening Find. Give the
            // new query its own marks even if it hits exactly the same rows.
            self.match_rows = Arc::default();
        }
        self.open = true;
        self.query = query;
        self.sensitive = options.sensitive;
        self.regex = options.regex;
        self.whole_word = options.whole_word;
        if changed {
            self.error = None;
            match options.compile(&self.query) {
                Ok(pattern) => self.set_pattern(pattern),
                Err(error) => {
                    self.set_pattern(None);
                    self.error = Some(error);
                }
            }
        }
        self.refresh(terminal, offset);
        self.reveal(terminal, offset)
    }

    // Direct Find and a result revealed from all panes must carry the same
    // groups. Compute their names once per query, never on a rendering pass.
    fn set_pattern(&mut self, pattern: Option<Regex>) {
        self.capture_names = pattern
            .iter()
            .flat_map(|pattern| pattern.capture_names().skip(1))
            .take(8)
            .map(|name| name.map(str::to_owned))
            .collect();
        self.compiled = pattern;
    }

    pub fn refresh(&mut self, terminal: &Terminal, offset: usize) {
        let previous = self
            .selected
            .and_then(|i| self.matches.get(i))
            .map(Match::position);
        if self.match_row_epoch != terminal.screen().row_epoch()
            || self.alternate != terminal.is_alt_screen_active()
            || self.boundary.is_some_and(|cut| {
                terminal
                    .screen()
                    .stable_row_to_phys(cut.point.row)
                    .is_none()
            })
        {
            self.boundary = None;
        }
        self.matches.clear();
        self.truncated = false;
        self.incomplete = false;
        self.alternate = terminal.is_alt_screen_active();
        if !self.open || self.query.is_empty() || self.error.is_some() {
            self.update_match_rows(terminal.screen().row_epoch());
            self.selected = None;
            self.matched_text = None;
            return;
        }
        self.collect_matches(terminal, || false);
        self.normalize_page(terminal, &|| false);
        let screen = terminal.screen();
        self.update_match_rows(screen.row_epoch());
        let anchor = previous.unwrap_or(Position {
            point: Point {
                row: screen.visible_row_to_stable_row(0) - offset as isize,
                col: 0,
            },
            ordinal: 0,
        });
        self.selected = self
            .matches
            .iter()
            .position(|m| m.position() >= anchor)
            .or_else(|| self.matches.len().checked_sub(1));
        self.capture_match_text(terminal);
    }
    fn collect_matches(&mut self, terminal: &Terminal, cancelled: impl Fn() -> bool) {
        self.match_seqno = terminal.current_seqno();
        if self.newest_window {
            let recent = newest::scan(
                terminal,
                &self.query,
                SearchOptions {
                    sensitive: self.sensitive,
                    regex: self.regex,
                    whole_word: self.whole_word,
                },
                self.compiled.as_ref(),
                LIMIT,
                self.boundary,
                cancelled,
            );
            self.truncated = recent.truncated;
            self.incomplete = recent.incomplete;
            self.matches = recent.hits;
            // Find navigation, visible spans and scrollbar marks all use
            // screen order, regardless of which end we retained.
            self.matches.reverse();
        } else {
            let first = self
                .boundary
                .and_then(|cut| cut.logical_line(terminal))
                .map_or(0, |r| r.start);
            let rows = first..terminal.screen().scrollback_rows();
            let mut previous = None;
            let mut add = |hit: Match| {
                if self.matches.len() == LIMIT {
                    return false;
                }
                self.matches.push(hit);
                true
            };
            if let Some(pattern) = &self.compiled {
                (self.truncated, self.incomplete) =
                    scan_regex(terminal, rows, pattern, cancelled, |cells| {
                        Match::in_page(cells.iter(), &mut previous, self.boundary, false)
                            .is_none_or(&mut add)
                    });
            } else {
                self.truncated = literal::scan(
                    terminal,
                    rows,
                    &self.query,
                    self.sensitive,
                    self.whole_word,
                    cancelled,
                    |cells| {
                        Match::in_page(cells, &mut previous, self.boundary, false)
                            .is_none_or(&mut add)
                    },
                );
            }
        }
    }

    fn update_match_rows(&mut self, row_epoch: u64) {
        self.match_row_epoch = row_epoch;
        // Both scanners return matches in screen order. An output refresh can
        // change the number of hits on a row without moving any scrollbar marks.
        let rows = || {
            self.matches
                .chunk_by(|a, b| a.start().row == b.start().row)
                .map(|group| group[0].start().row)
        };
        if !rows().eq(self.match_rows.iter().copied()) {
            self.match_rows = rows().collect();
        }
    }

    pub(crate) fn select_mark(
        &mut self,
        row: isize,
        painted: &Arc<[isize]>,
        terminal: &Terminal,
        offset: usize,
    ) -> usize {
        if !self.open || self.alternate || !Arc::ptr_eq(painted, &self.match_rows) {
            return offset;
        }
        // Several matches can start on the same physical row. Keep an
        // already selected one, otherwise start with the leftmost match.
        let index = self.matches.partition_point(|m| m.start().row < row);
        if self.matches.get(index).is_none_or(|m| m.start().row != row) {
            return offset;
        }
        if self
            .selected
            .is_none_or(|i| self.matches[i].start().row != row)
        {
            self.selected = Some(index);
            self.capture_match_text(terminal);
        }
        self.reveal(terminal, offset)
    }

    pub fn jump_to_edge(&mut self, newest: bool, terminal: &Terminal, offset: usize) -> usize {
        // A capped search may have discarded the requested edge. Rebuild
        // only when the retained range does not contain it.
        if self.truncated && (self.newest_window != newest || self.boundary.is_some()) {
            self.boundary = None;
            self.newest_window = newest;
            self.refresh(terminal, offset);
        }
        if !self.matches.is_empty() {
            self.selected = Some(if newest { self.matches.len() - 1 } else { 0 });
            self.capture_match_text(terminal);
        }
        self.reveal(terminal, offset)
    }
    fn reveal(&self, terminal: &Terminal, offset: usize) -> usize {
        if terminal.is_alt_screen_active() {
            return offset;
        }
        let Some(matched) = self.selected.and_then(|i| self.matches.get(i)) else {
            return offset;
        };
        let screen = terminal.screen();
        let live = screen.visible_row_to_stable_row(0);
        let top = live - offset as isize;
        let last = matched.spans.last().unwrap().0.row;
        if matched.start().row >= top && last < top + screen.physical_rows as isize {
            return offset;
        }
        let desired = matched.start().row - screen.physical_rows.saturating_sub(1) as isize / 2;
        (live - desired).max(0).min(screen.phys_row(0) as isize) as usize
    }
    pub(crate) fn snapshot_for_frame(
        &self,
        frame: &crate::terminal::Snapshot,
        terminal: &Terminal,
    ) -> Option<SearchSnapshot> {
        let mut result =
            self.snapshot(frame.first_stable_row, frame.rows.len(), frame.alternate)?;
        // Between a reflow/reset and the next debounced scan the query and
        // count remain useful, but its stable rows belong to a different grid.
        if frame.row_epoch != self.match_row_epoch {
            result.match_rows = Arc::default();
            result.selected_row = None;
        } else {
            result.matched_text = self.current_match_text(terminal);
            result.line_target = self.line_target(terminal);
            if let Some(screen) = frame.bookmark_screen() {
                result.bookmark =
                    self.match_bookmark(terminal, screen, frame.connection_generation);
            }
        }
        Some(result)
    }

    pub fn snapshot(&self, first: isize, rows: usize, alternate: bool) -> Option<SearchSnapshot> {
        if !self.open || self.alternate != alternate {
            return None;
        }
        // Match spans are nonempty and ordered by both start and end, including
        // hits that start above this viewport and wrap onto its first row.
        let end = first.saturating_add_unsigned(rows);
        let start_index = self
            .matches
            .partition_point(|m| m.spans.last().unwrap().0.row < first);
        let visible = self.matches[start_index..]
            .iter()
            .take_while(|m| rows != 0 && m.start().row < end);
        Some(SearchSnapshot {
            query: self.query.clone(),
            capture_names: self.capture_names.clone(),
            sensitive: self.sensitive,
            regex: self.regex,
            whole_word: self.whole_word,
            error: self.error.clone(),
            incomplete: self.incomplete,
            total: self.matches.len(),
            selected: self.selected,
            match_rows: self.match_rows.clone(),
            selected_row: self.selected.map(|i| self.matches[i].start().row),
            bookmark: None,
            matched_text: None,
            line_target: None,
            truncated: self.truncated,
            newest_window: self.newest_window,
            page: self.find_page(),
            visible: visible
                .enumerate()
                .map(|(i, m)| (Some(start_index + i) == self.selected, m.clone()))
                .collect(),
        })
    }
}

/// Compile a bounded search pattern and return a one-line diagnostic on failure.
pub fn compile_regex(query: &str, sensitive: bool) -> Result<Regex, String> {
    RegexBuilder::new(query)
        .case_insensitive(!sensitive)
        .size_limit(1024 * 1024)
        .dfa_size_limit(256 * 1024)
        .build()
        .map_err(|error| match error {
            // The full diagnostic includes the pasted pattern and a multiline caret.
            regex::Error::Syntax(message) => message
                .lines()
                .rev()
                .find_map(|line| line.strip_prefix("error: "))
                .unwrap_or("Invalid regular expression")
                .chars()
                .take(160)
                .collect(),
            regex::Error::CompiledTooBig(_) => "Compiled pattern exceeds the 1 MiB limit".into(),
            _ => "Invalid regular expression".into(),
        })
}

/// Search complete hard lines. Running a regex on a clipped prefix can
/// fabricate an end anchor, a word boundary, or a shorter greedy match.
fn scan_regex(
    terminal: &Terminal,
    rows: std::ops::Range<usize>,
    pattern: &Regex,
    cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(&[Cell]) -> bool,
) -> (bool, bool) {
    scan_regex_lines(terminal, rows, &cancelled, |text, cells| {
        for found in pattern.find_iter(text) {
            if cancelled() {
                break;
            }
            if !found.is_empty() && !emit(regex_cells(cells, found)) {
                return false;
            }
        }
        true
    })
}

// Regex and capture boundaries can split a grapheme. Use the full terminal
// cell on either side, including its wide columns.
fn regex_cells<'a>(cells: &'a [Cell], found: regex::Match<'_>) -> &'a [Cell] {
    let first = cells.partition_point(|c| c.end <= found.start());
    let end = cells.partition_point(|c| c.start < found.end());
    &cells[first..end]
}

fn scan_regex_lines(
    terminal: &Terminal,
    rows: std::ops::Range<usize>,
    cancelled: &impl Fn() -> bool,
    visit: impl FnMut(&str, &[Cell]) -> bool,
) -> (bool, bool) {
    let screen = terminal.screen();
    let lines = screen
        .physical_lines()
        .enumerate()
        .take(rows.end)
        .skip(rows.start)
        .map(|(i, line)| {
            (
                screen.phys_to_stable_row_index(i),
                line,
                i + 1 < screen.scrollback_rows(),
            )
        });
    scan_regex_rows(lines, cancelled, visit)
}

fn scan_regex_rows<'a>(
    lines: impl Iterator<Item = (isize, &'a wezterm_term::Line, bool)>,
    cancelled: &impl Fn() -> bool,
    mut visit: impl FnMut(&str, &[Cell]) -> bool,
) -> (bool, bool) {
    let mut text = String::new();
    let mut cells = Vec::new();
    let mut skip_line = false;
    let mut incomplete = false;
    for (stable, line, has_next) in lines {
        if cancelled() {
            break;
        }
        if !skip_line {
            for cell in line.visible_cells() {
                let value = visible_text(&cell);
                if value.is_empty() {
                    continue;
                }
                if value.len() > MAX_REGEX_LINE_BYTES - text.len() {
                    skip_line = true;
                    incomplete = true;
                    break;
                }
                let start = text.len();
                text.push_str(value);
                cells.push(Cell {
                    start,
                    end: text.len(),
                    point: Point {
                        row: stable,
                        col: cell.cell_index(),
                    },
                    width: cell.width(),
                });
            }
        }
        if line.last_cell_was_wrapped() && has_next {
            continue;
        }
        if !skip_line && !visit(&text, &cells) {
            return (true, incomplete);
        }
        skip_line = false;
        text.clear();
        cells.clear();
    }
    (false, incomplete)
}

pub fn max_offset(terminal: &Terminal) -> usize {
    terminal.screen().phys_row(0)
}
pub fn prompt_offset(terminal: &mut Terminal, offset: usize, direction: isize) -> usize {
    if terminal.is_alt_screen_active() {
        return offset;
    }
    let screen = terminal.screen();
    let live = screen.visible_row_to_stable_row(0);
    let anchor = live - offset as isize;
    let Ok(zones) = terminal.get_semantic_zones() else {
        return offset;
    };
    let rows = zones
        .iter()
        .filter(|z| z.semantic_type == SemanticType::Prompt)
        .map(|z| z.start_y);
    let target = if direction < 0 {
        rows.filter(|row| *row < anchor).max()
    } else {
        rows.filter(|row| *row > anchor).min()
    };
    target.map_or(offset, |row| {
        (live - row).max(0).min(max_offset(terminal) as isize) as usize
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal;
    use tokio::sync::mpsc;
    use wezterm_term::TerminalSize;
    #[test]
    fn whole_words_match_across_wraps_and_exclude_adjacent_unicode_word_chars() {
        let term = screen(
            6,
            14,
            "error1 ERROR!\r\n_xerror error_ error界\r\n雪error error\u{301}\r\nx error\r\nerror",
        );
        for regex in [false, true] {
            let mut search = Search::default();
            let options = SearchOptions {
                whole_word: true,
                sensitive: false,
                regex,
            };
            search.configure_with_options("error".into(), options, &term, 0);
            let hits = search.snapshot(0, 14, false).unwrap();
            assert!(hits.whole_word && hits.error.is_none());
            assert_eq!(hits.total, 3);
            assert_eq!(hits.visible[1].1.spans.len(), 2);
            search.configure_with_options(
                "error".into(),
                SearchOptions {
                    sensitive: true,
                    ..options
                },
                &term,
                0,
            );
            assert_eq!(search.matches.len(), 2);
            search.configure_with_mode("error".into(), true, regex, &term, 0);
            assert!(!search.whole_word && search.matches.len() > 2);
        }
    }

    #[test]
    fn whole_word_search_handles_punctuation_overlaps_and_surrounding_cells() {
        let term = screen(30, 4, "xa-a-a! --debug=1 x--debug\r\n[雪] 雪人");
        for regex in [false, true] {
            let mut search = Search::default();
            let options = SearchOptions {
                whole_word: true,
                sensitive: true,
                regex,
            };
            for (query, col) in [("a-a", 3), ("--debug", 8), ("雪", 1)] {
                search.configure_with_options(query.into(), options, &term, 0);
                assert_eq!(search.matches.len(), 1, "{query}");
                let hit = &search.matches[0];
                assert_eq!(hit.start().col, col);
                assert_eq!(
                    hit.spans[0].1,
                    col + if query == "雪" { 2 } else { query.len() }
                );
            }
        }
    }

    #[test]
    fn whole_word_regex_keeps_alternatives_and_extended_comments_scoped() {
        let term = screen(40, 3, "logs logger xlog");
        let options = SearchOptions {
            whole_word: true,
            regex: true,
            sensitive: true,
        };
        let mut search = Search::default();
        for pattern in ["log|logs", "(?x) log | logs # trailing comment"] {
            search.configure_with_options(pattern.into(), options, &term, 0);
            assert_eq!(search.error, None);
            assert_eq!(search.matches.len(), 1);
            assert_eq!(search.matches[0].spans[0].1, 4);
        }
        search.configure_with_options("log)|xlog(?:".into(), options, &term, 0);
        assert!(search.error.is_some() && search.matches.is_empty());
    }

    #[test]
    fn long_wrapped_literal_whole_words_keep_the_streaming_search_path() {
        let input = format!("{} hit tail", "a".repeat(MAX_REGEX_LINE_BYTES + 3));
        let term = screen(100, 8, &input);
        let mut search = Search::default();
        search.configure_with_options(
            "hit".into(),
            SearchOptions {
                whole_word: true,
                ..Default::default()
            },
            &term,
            0,
        );
        assert_eq!(search.matches.len(), 1);
        assert!(!search.incomplete);
    }

    #[test]
    fn find_marks_share_sorted_start_rows_across_navigation_and_paints() {
        let term = screen(8, 3, "aa aa\r\n.......aa\r\nnone\r\naa aa");
        for regex in [false, true] {
            let mut search = Search::default();
            let query = if regex { "a{2}" } else { "aa" };
            let offset =
                search.configure_with_mode(query.into(), true, regex, &term, max_offset(&term));
            let first = search.snapshot(0, 3, false).unwrap();
            assert_eq!(first.total, 5);
            assert_eq!(&*first.match_rows, &[0, 1, 4]);
            assert_eq!(first.selected_row, Some(0));
            let offset = search.navigate(1, &term, offset);
            assert_eq!(search.snapshot(0, 3, false).unwrap().selected_row, Some(0));
            search.navigate(1, &term, offset);
            // Only the second half of the selected hit is in this viewport.
            let tail = search.snapshot(2, 1, false).unwrap();
            assert!(Arc::ptr_eq(&first.match_rows, &tail.match_rows));
            assert_eq!(tail.selected_row, Some(1));
            assert_eq!(tail.visible.len(), 1);
            assert!(tail.visible[0].0);
            assert_eq!(tail.visible[0].1.spans.len(), 2);
            assert!(search.snapshot(2, 0, false).unwrap().visible.is_empty());
            search.refresh(&term, 0);
            assert!(Arc::ptr_eq(&first.match_rows, &search.match_rows));
            search.open = false;
            assert!(search.snapshot(0, 3, false).is_none());
            search.configure_with_mode("[".into(), false, true, &term, 0);
            let invalid = search.snapshot(0, 3, false).unwrap();
            assert!(invalid.match_rows.is_empty());
            assert_eq!(invalid.selected_row, None);
        }
    }

    #[test]
    fn find_mark_selects_the_first_hit_and_keeps_a_selected_sibling() {
        let term = screen(8, 2, "aa aa\r\n.......aa\r\nnone\r\naa");
        let mut search = Search::default();
        let offset = search.configure_with_mode("aa".into(), true, false, &term, 0);
        let marks = search.match_rows.clone();
        let offset = search.select_mark(0, &marks, &term, offset);
        assert_eq!(offset, max_offset(&term));
        assert_eq!(search.selected, Some(0));
        let offset = search.navigate(1, &term, offset);
        search.select_mark(0, &marks, &term, offset);
        assert_eq!(search.selected, Some(1));
        search.select_mark(1, &marks, &term, offset);
        assert_eq!(search.selected, Some(2));
        // A wrap continuation has no mark of its own.
        assert_eq!(search.select_mark(2, &marks, &term, 0), 0);
        assert_eq!(search.selected, Some(2));
    }

    #[test]
    fn find_mark_rejects_identical_rows_from_another_query_or_closed_search() {
        let term = screen(10, 2, "abc\r\nnone\r\nabc");
        let mut search = Search::default();
        search.configure_with_mode("a".into(), true, false, &term, 0);
        let old = search.match_rows.clone();
        search.configure_with_mode("b".into(), true, false, &term, 0);
        assert_eq!(search.match_rows, old);
        assert_eq!(search.select_mark(0, &old, &term, 0), 0);
        let latest = search.match_rows.clone();
        search.open = false;
        assert_eq!(search.select_mark(0, &latest, &term, 0), 0);
        search.configure_with_mode("b".into(), true, false, &term, 0);
        assert_eq!(search.select_mark(0, &latest, &term, 0), 0);
        assert_eq!(search.selected, Some(1));
    }

    #[test]
    fn find_marks_follow_eviction_clear_rewrites_and_screen_switches() {
        let (tx, _) = mpsc::unbounded_channel();
        let mut term = terminal::create_with_profile(
            TerminalSize {
                cols: 20,
                rows: 2,
                ..Default::default()
            },
            tx,
            2u32.try_into().unwrap(),
            crate::options::ColorScheme::Default,
        );
        let mut search = Search::default();
        term.advance_bytes("hit\r\nhit\r\nhit\r\nhit");
        search.configure("hit".into(), true, &term, 0);
        let initial = search.match_rows.clone();
        assert_eq!(&*initial, &[0, 1, 2, 3]);
        term.advance_bytes("\r\nhit");
        search.refresh(&term, 0);
        assert_eq!(&*search.match_rows, &[1, 2, 3, 4]);
        assert_eq!(&*initial, &[0, 1, 2, 3]);
        term.erase_scrollback();
        search.refresh(&term, 0);
        assert_eq!(&*search.match_rows, &[3, 4]);
        term.advance_bytes("\rnew");
        search.refresh(&term, 0);
        assert_eq!(&*search.match_rows, &[3]);
        term.advance_bytes("\x1b[?1049h\x1b[Halt hit");
        search.refresh(&term, 0);
        assert!(search.snapshot(0, 2, false).is_none());
        assert_eq!(&*search.snapshot(0, 2, true).unwrap().match_rows, &[0]);
        term.advance_bytes("\x1b[?1049l");
        search.refresh(&term, 0);
        assert_eq!(&*search.match_rows, &[3]);
    }

    #[test]
    fn wrapped_unicode_search_navigation_and_alternate_isolation() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut term = terminal::create(
            TerminalSize {
                cols: 8,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        term.advance_bytes("prefix界e\u{301}abc\r\nsecond ABC\r\nthird\r\nlast\r\n");
        let mut search = Search::default();
        let offset = search.configure("界e\u{301}abc".into(), false, &term, 0);
        assert_eq!(search.matches.len(), 1);
        assert_eq!(search.matches[0].spans.len(), 2);
        assert_eq!(search.matches[0].spans[0].0.col, 6);
        assert!(offset > 0);
        let offset = search.configure("abc".into(), false, &term, offset);
        assert_eq!(search.matches.len(), 2);
        let first = search.selected;
        search.navigate(1, &term, offset);
        assert_ne!(search.selected, first);
        search.navigate(1, &term, offset);
        assert_eq!(search.selected, first);
        search.configure("abc".into(), true, &term, offset);
        assert_eq!(search.matches.len(), 1);
        term.advance_bytes(b"\x1b[?1049halt");
        search.refresh(&term, offset);
        assert!(search.matches.is_empty());
        term.advance_bytes(b"\x1b[?1049l");
        search.refresh(&term, offset);
        assert_eq!(search.matches.len(), 1);
    }
    #[test]
    fn hard_newlines_case_mapping_reflow_and_match_cap() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut term = terminal::create(
            TerminalSize {
                cols: 20,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        term.advance_bytes("abc\r\ndef ΟΣ\r\n");
        let mut search = Search::default();
        search.configure("cdef".into(), true, &term, 0);
        assert!(search.matches.is_empty());
        search.configure("ΟΣ".into(), false, &term, 0);
        assert_eq!(search.matches.len(), 1);
        term.resize(TerminalSize {
            cols: 5,
            rows: 3,
            ..Default::default()
        });
        search.refresh(&term, 0);
        assert_eq!(search.matches.len(), 1);
        term.advance_bytes("z".repeat(20_001));
        search.configure("z".into(), true, &term, 0);
        assert_eq!(search.matches.len(), LIMIT);
        assert!(search.truncated);
    }
    #[test]
    fn find_edges_switch_capped_ranges_and_keep_copy_and_marks_in_screen_order() {
        let text = format!("Hit\r\n{}\r\nHIT", "hit ".repeat(LIMIT + 1));
        let term = screen(100, 4, &text);
        for regex in [false, true] {
            let mut search = Search::default();
            search.configure_with_mode("hit".into(), false, regex, &term, 0);
            assert!(search.truncated && !search.newest_window);
            let oldest = search.jump_to_edge(false, &term, 0);
            assert!(oldest > 0);
            for (newest, expected, index) in [(true, "HIT", LIMIT - 1), (false, "Hit", 0)] {
                let offset = search.jump_to_edge(newest, &term, if newest { oldest } else { 0 });
                assert_eq!(offset, if newest { 0 } else { oldest });
                assert_eq!(search.newest_window, newest);
                assert_eq!(search.selected, Some(index));
                assert_eq!(
                    search.matched_text,
                    Some(MatchText::Complete(expected.into()))
                );
                assert!(search.match_rows.windows(2).all(|w| w[0] < w[1]));
            }
            search.jump_to_edge(true, &term, oldest);
            search.configure("absent".into(), true, &term, oldest);
            assert!(!search.newest_window);
            assert_eq!(search.jump_to_edge(true, &term, oldest), oldest);
            assert!(search.selected.is_none() && search.matched_text.is_none());
        }
    }
    pub(super) fn screen(cols: usize, rows: usize, text: &str) -> Terminal {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut term = terminal::create(
            TerminalSize {
                cols,
                rows,
                ..Default::default()
            },
            tx,
        );
        term.advance_bytes(text);
        term
    }

    #[test]
    fn regex_maps_wrapped_wide_and_combining_cells_and_respects_hard_breaks() {
        let mut term = screen(4, 6, "ab界e\u{301}42\r\nAB界E\u{301}09\r\nlast");
        let mut search = Search::default();
        let pattern = r"^ab界e\p{M}\d{2}$";
        search.configure_with_mode(pattern.into(), false, true, &term, 0);
        let snapshot = search.snapshot(0, 6, false).unwrap();
        assert!(snapshot.regex && snapshot.error.is_none());
        assert_eq!(snapshot.total, 2);
        assert_eq!(
            snapshot.visible[0].1.spans,
            [(Point { row: 0, col: 0 }, 4), (Point { row: 1, col: 0 }, 3),]
        );
        search.navigate(1, &term, 0);
        let selected = search.selected;
        // Unchanged input and screen refresh keep both the compiled pattern
        // and the navigation anchor. The clone keeps the original allocation live.
        let compiled = search.compiled.clone().unwrap();
        search.configure_with_mode(pattern.into(), false, true, &term, 0);
        assert_eq!(search.selected, selected);
        assert_eq!(
            compiled.as_str().as_ptr(),
            search.compiled.as_ref().unwrap().as_str().as_ptr()
        );
        search.configure_with_mode(pattern.into(), true, true, &term, 0);
        assert_eq!(search.matches.len(), 1);
        search.configure_with_mode(r"界|\p{M}".into(), true, true, &term, 0);
        assert_eq!(search.matches[0].spans, [(Point { row: 0, col: 2 }, 4)]);
        assert_eq!(search.matches[1].spans, [(Point { row: 1, col: 0 }, 1)]);
        search.configure_with_mode("(?s)42.*AB".into(), false, true, &term, 0);
        assert!(search.matches.is_empty());
        term.advance_bytes(b"\x1b[?1049h42AB");
        search.refresh(&term, 0);
        assert!(search.snapshot(0, 6, false).is_none());
        assert_eq!(search.snapshot(0, 6, true).unwrap().total, 1);
        term.advance_bytes(b"\x1b[?1049l");
        search.refresh(&term, 0);
        assert!(search.matches.is_empty());
    }

    #[test]
    fn invalid_regex_replaces_old_results_and_recovers_on_edit_or_mode_change() {
        let term = screen(32, 3, "[error] and [error]");
        let mut search = Search::default();
        search.configure_with_mode(r"\[error\]".into(), true, true, &term, 0);
        assert_eq!(search.matches.len(), 2);
        for (pattern, message) in [
            ("[".into(), "unclosed character class"),
            ("界".repeat(MAX_QUERY_BYTES / 3 + 1), "4096 UTF-8 bytes"),
            (r"\w{10000}".into(), "1 MiB limit"),
        ] {
            search.configure_with_mode(pattern.clone(), false, true, &term, 0);
            search.refresh(&term, 0);
            let snapshot = search.snapshot(0, 3, false).unwrap();
            assert_eq!(snapshot.query, pattern);
            let error = snapshot.error.unwrap();
            assert!(error.contains(message), "{error}");
            assert_eq!(error.lines().count(), 1);
            assert_eq!((snapshot.total, snapshot.selected), (0, None));
            assert!(!snapshot.truncated && !snapshot.incomplete);
            assert_eq!(search.navigate(1, &term, 0), 0);
        }
        search.configure("x".repeat(MAX_QUERY_BYTES + 1), true, &term, 0);
        assert!(
            search
                .error
                .as_deref()
                .unwrap()
                .contains("4096 UTF-8 bytes")
        );
        assert!(search.matches.is_empty());
        search.configure_with_mode("[".into(), true, true, &term, 0);
        search.configure("[".into(), true, &term, 0);
        let literal = search.snapshot(0, 3, false).unwrap();
        assert!(!literal.regex && literal.error.is_none());
        assert_eq!(literal.total, 2);
        search.configure_with_mode("error".into(), true, true, &term, 0);
        assert!(search.error.is_none() && search.matches.len() == 2);
        search.configure_with_mode(String::new(), true, true, &term, 0);
        assert!(search.error.is_none() && search.matches.is_empty());
    }

    #[test]
    fn regex_skips_whole_oversized_lines_with_explicit_partial_status() {
        let mut text = "x".repeat(MAX_REGEX_LINE_BYTES - 3);
        text.push_str("CUT");
        let exact = text.clone();
        text.push_str("tail\r\n");
        text.push_str(&exact);
        text.push_str("\r\nkept");
        let term = screen(128, 4, &text);
        let mut search = Search::default();
        search.configure_with_mode(r"CUT$|^tail|^kept$".into(), true, true, &term, 0);
        let snapshot = search.snapshot(0, usize::from(u16::MAX), false).unwrap();
        assert_eq!(
            snapshot.total, 2,
            "only the exact-size line and the final hard line may match"
        );
        assert!(snapshot.incomplete && !snapshot.truncated);
        assert!(snapshot.visible[0].1.start().row > (MAX_REGEX_LINE_BYTES / 128) as isize);
        search.configure("CUT".into(), true, &term, 0);
        assert_eq!(
            search.matches.len(),
            2,
            "literal KMP still scans the long line"
        );
        assert!(!search.incomplete);
    }

    #[test]
    fn regex_skips_zero_width_matches_and_caps_only_real_results() {
        let mut term = screen(120, 4, &"z".repeat(LIMIT));
        let mut search = Search::default();
        search.configure_with_mode(r"^|\b|$".into(), true, true, &term, 0);
        assert_eq!(search.matches.len(), 0);
        search.configure_with_mode(r"z|\b".into(), true, true, &term, 0);
        assert_eq!(search.matches.len(), LIMIT);
        assert!(!search.truncated);
        let marks = search.match_rows.clone();
        term.advance_bytes("\r\nz");
        search.refresh(&term, 0);
        assert_eq!(search.matches.len(), LIMIT);
        assert!(search.truncated && !search.incomplete);
        assert!(
            Arc::ptr_eq(&search.match_rows, &marks),
            "the capped-out row must have no mark"
        );
    }

    #[test]
    fn osc133_regions_and_prompt_navigation_survive_scrollback() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut term = terminal::create(
            TerminalSize {
                cols: 40,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        for i in 0..6 {
            term.advance_bytes(format!("\x1b]133;A\x07$ \x1b]133;B\x07echo {i}\r\n\x1b]133;C\x07output {i}\r\n\x1b]133;D;0\x07"));
        }
        let zones = term.get_semantic_zones().unwrap();
        assert!(
            zones
                .iter()
                .any(|z| z.semantic_type == SemanticType::Prompt)
        );
        assert!(zones.iter().any(|z| z.semantic_type == SemanticType::Input));
        assert!(
            zones
                .iter()
                .any(|z| z.semantic_type == SemanticType::Output)
        );
        let older = prompt_offset(&mut term, 0, -1);
        assert!(older > 0);
        assert!(prompt_offset(&mut term, older, -1) > older);
        assert!(prompt_offset(&mut term, older, 1) < older);
    }
}
