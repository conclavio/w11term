//! Keyboard targets in a single committed viewport, in terminal reading order.
use crate::{
    interaction::{Point, Selection, safe_terminal_url, target_cell_text, text_urls},
    terminal::Snapshot,
};
use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};
use wezterm_term::Hyperlink;
mod patterns;
pub use patterns::{MAX_PATTERNS, Patterns};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Url(String),
    Path(String),
    Pattern { name: String, text: String },
}

impl Target {
    pub fn text(&self) -> &str {
        match self {
            Self::Url(s) | Self::Path(s) | Self::Pattern { text: s, .. } => s,
        }
    }

    pub fn file_path(&self) -> Option<&str> {
        match self {
            Self::Path(path) => Some(path),
            Self::Pattern { text, .. } if self.pattern_url().is_none() => path_token(text),
            _ => None,
        }
    }

    pub fn pattern_url(&self) -> Option<String> {
        let Self::Pattern { text, .. } = self else {
            return None;
        };
        text_urls(text)
            .find(|(span, _)| span.start == 0 && span.end == text.len())
            .map(|(_, url)| url)
    }
}

/// One-based coordinates exactly as reported by the diagnostic producer.
/// A compiler's columns are independent of terminal cell widths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourcePosition {
    pub line: NonZeroUsize,
    pub column: Option<NonZeroUsize>,
}

impl From<NonZeroUsize> for SourcePosition {
    fn from(line: NonZeroUsize) -> Self {
        Self { line, column: None }
    }
}

impl std::fmt::Display for SourcePosition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.line)?;
        if let Some(column) = self.column {
            write!(f, ":{column}")?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct Hint {
    pub target: Target,
    /// One-based source location, separate from the literal filename used for copy and reveal.
    pub position: Option<SourcePosition>,
    pub row: usize,
    pub col: usize,
    pub label: String,
    // Inclusive last visible cell. An OSC 8 caption can differ completely
    // from the URL, and automatic links can add a scheme when opening.
    last: (usize, usize),
}

impl Hint {
    fn selection(&self, frame: &Snapshot) -> Selection {
        let point = |row, col| Point {
            row: frame.first_stable_row.saturating_add_unsigned(row),
            col,
        };
        let mut selection = Selection::new(point(self.row, self.col), false, frame.alternate);
        selection.update(point(self.last.0, self.last.1));
        selection.active = true; // Single-cell targets are valid.
        selection.finish_drag();
        selection.observe(frame);
        selection
    }

    /// Carry only the original on-screen cells into a live selection.
    /// Output can move into history or be overwritten while hints are frozen.
    pub fn copy_mode(
        &self,
        frozen: &Snapshot,
        live: &Snapshot,
    ) -> Option<crate::copy_mode::CopyMode> {
        let selection = self.selection(frozen);
        if !selection.find_target(frozen)?.current(live) {
            return None;
        }
        crate::copy_mode::CopyMode::from_selection(live, &selection)
    }

    /// Find searches the frozen screen text. Never use a hyperlink's hidden
    /// destination or a guessed absolute path as a search term.
    pub fn find_text(&self, frame: &Snapshot) -> Option<String> {
        let limit = crate::search::MAX_QUERY_BYTES;
        match &self.target {
            Target::Url(_) => self.selection(frame).visible_logical_line(frame, limit),
            Target::Pattern { text, .. } | Target::Path(text) => {
                (text.len() <= limit && !text.is_empty() && !text.contains(['\r', '\n']))
                    .then(|| text.clone())
            }
        }
    }
}

struct Cell {
    start: usize,
    row: usize,
    col: usize,
    occupied: bool,
}

// MSBuild emits file(line,column) and file(line,column,endLine,endColumn).
// A lone number needs a trailing colon to distinguish "file(1)" from a diagnostic.
fn build_location(token: &str) -> Option<(&str, SourcePosition)> {
    let (path, coordinates) = token
        .strip_suffix(':')
        .unwrap_or(token)
        .strip_suffix(')')?
        .rsplit_once('(')?;
    let valid_count = match coordinates.split(',').count() {
        1 => token.ends_with(':'),
        2 | 4 => true,
        _ => false,
    };
    if !valid_count
        || coordinates
            .split(',')
            .any(|field| field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let mut fields = coordinates.split(',');
    Some((
        path,
        SourcePosition {
            line: fields.next()?.parse().ok()?,
            column: fields.next().and_then(|field| field.parse().ok()),
        },
    ))
}

fn traceback_line(after: &str) -> Option<NonZeroUsize> {
    let suffix = after.strip_prefix(", line ")?;
    let digits = suffix.bytes().take_while(u8::is_ascii_digit).count();
    let (number, tail) = suffix.split_at(digits);
    if !tail.starts_with(", in ") && !tail.trim_start().is_empty() {
        return None;
    }
    number.parse().ok()
}

fn quoted_position(after: &str) -> Option<SourcePosition> {
    if after.starts_with('(') {
        // Only scan this location, even if many quoted paths share a long logical line.
        let suffix = after.split([' ', '\t', '"', '\'', '`']).next()?;
        let (prefix, line) = build_location(suffix)?;
        return prefix.is_empty().then_some(line);
    }
    let Some(suffix) = after.strip_prefix(':') else {
        return traceback_line(after).map(Into::into);
    };
    let digits = suffix.bytes().take_while(u8::is_ascii_digit).count();
    let tail = &suffix[digits..];
    if !tail.is_empty() && !tail.starts_with([':', ',', ';', ')', ']', '}', ' ', '\t']) {
        return None;
    }
    let column = tail.strip_prefix(':').and_then(|rest| {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (number, tail) = rest.split_at(digits);
        if !tail.is_empty() && !tail.starts_with([':', ',', ';', ')', ']', '}', ' ', '\t']) {
            return None;
        }
        number.parse().ok()
    });
    Some(SourcePosition {
        line: suffix[..digits].parse().ok()?,
        column,
    })
}

fn diagnostic_path(token: &str) -> (&str, Option<SourcePosition>) {
    if let Some((path, line)) = build_location(token) {
        return (path, Some(line));
    }
    // Strip diagnostic punctuation, including rustc's path:line:column.
    let mut path = token
        .trim_start_matches(['(', '[', '{'])
        .trim_end_matches([')', ']', '}', ',', ';', ':', '!']);
    if !matches!(path.rsplit(['/', '\\']).next(), Some("." | "..")) {
        path = path.trim_end_matches('.');
    }
    let mut number = None;
    let mut column = None;
    for _ in 0..2 {
        if let Some((base, line)) = path.rsplit_once(':')
            && !line.is_empty()
            && line.bytes().all(|b| b.is_ascii_digit())
        {
            // In path:line:column, the second suffix removed is the line.
            column = number;
            number = line.parse().ok();
            path = base;
        }
    }
    (path, number.map(|line| SourcePosition { line, column }))
}

/// Interpret one selected path for an editable draft. A selection can include spaces,
/// but never combine separate lines or treat a URL as a filename.
pub fn selected_file_location(text: &str) -> Option<(&str, Option<NonZeroUsize>)> {
    let (path, position) = selected_file_position(text)?;
    Some((path, position.map(|value| value.line)))
}

pub fn selected_file_position(text: &str) -> Option<(&str, Option<SourcePosition>)> {
    if text.len() > 4096 || text.chars().any(char::is_control) {
        return None;
    }
    let text = text.trim();
    // A selected Python frame may include both the File prefix and the
    // function name. Neither belongs in the reviewed remote path.
    if let Some(rest) = text.strip_prefix("File ").unwrap_or(text).strip_prefix('"')
        && let Some((path, after)) = rest.split_once('"')
        && after.starts_with(", line ")
    {
        return Some((
            selected_filename(path)?,
            Some(traceback_line(after)?.into()),
        ));
    }
    let (candidate, number) = diagnostic_path(text);
    // Preserve filename punctuation when there is no numeric location suffix.
    let mut path = if number.is_some() { candidate } else { text };
    for quote in ['"', '\'', '`'] {
        if let Some(unquoted) = path.strip_prefix(quote).and_then(|s| s.strip_suffix(quote)) {
            path = unquoted;
            break;
        }
    }
    Some((selected_filename(path)?, number))
}

fn selected_filename(path: &str) -> Option<&str> {
    if path.ends_with('/') || matches!(path.rsplit('/').next(), Some("." | "..")) {
        return None;
    }
    path_token(path)
}

fn path_token(path: &str) -> Option<&str> {
    let rest = if path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic()
    {
        &path[2..]
    } else {
        path
    };
    if rest.is_empty()
        || rest.contains([':', '=', '*', '?', '|', '<', '>'])
        || rest.chars().any(char::is_control)
        || path.len() > 4096
    {
        return None;
    }
    let filename = rest.rsplit(['/', '\\']).next()?;
    let has_extension = filename.rsplit_once('.').is_some_and(|(stem, ext)| {
        (stem.is_empty() || stem.chars().any(|c| c.is_alphabetic() || c == '_'))
            && ext.starts_with(char::is_alphabetic)
            && ext.chars().all(char::is_alphanumeric)
    });
    (has_extension || (rest.contains(['/', '\\']) && rest.chars().any(char::is_alphanumeric)))
        .then_some(path)
}

// A pattern is local configuration, but the haystack comes from the remote pane.
// Skip oversized logical lines intact to preserve boundary and anchor semantics.
const MAX_PATTERN_LINE: usize = 16 * 1024;
const MAX_PATTERN_VIEW: usize = 256 * 1024;
const MAX_PATTERN_MATCHES: usize = 512;
const MAX_EXPLICIT_URL_HINTS: usize = 512;
const MAX_EXPLICIT_URL_BYTES: usize = 256 * 1024;

struct Scan<'a> {
    patterns: &'a Patterns,
    bytes_left: usize,
    matches_left: usize,
    explicit_urls_left: usize,
    explicit_url_bytes_left: usize,
}

impl<'a> Scan<'a> {
    fn new(patterns: &'a Patterns) -> Self {
        Self {
            patterns,
            bytes_left: MAX_PATTERN_VIEW,
            matches_left: MAX_PATTERN_MATCHES,
            explicit_urls_left: MAX_EXPLICIT_URL_HINTS,
            explicit_url_bytes_left: MAX_EXPLICIT_URL_BYTES,
        }
    }

    fn explicit_url(&mut self, link: &Hyperlink) -> Option<String> {
        let uri = link.uri();
        if self.explicit_urls_left == 0
            || uri.len() > self.explicit_url_bytes_left
            || !safe_terminal_url(uri)
        {
            return None;
        }
        self.explicit_urls_left -= 1;
        self.explicit_url_bytes_left -= uri.len();
        Some(uri.to_owned())
    }
}

// Separately opened links can continue the same run. Compare their OSC
// parameters only when their total size and count are small.
fn equivalent_links(left: &Hyperlink, right: &Hyperlink) -> bool {
    let comparable_parameters = |link: &Hyperlink| {
        let mut bytes_left = Hyperlink::MAX_PARAMS_BYTES;
        link.params().iter().all(|(key, value)| {
            let bytes = key.len().saturating_add(value.len()).saturating_add(1);
            let Some(left) = bytes_left.checked_sub(bytes) else {
                return false;
            };
            bytes_left = left;
            true
        })
    };
    left.uri() == right.uri()
        && left.is_implicit() == right.is_implicit()
        && comparable_parameters(left)
        && comparable_parameters(right)
        && left.params() == right.params()
}

pub(crate) struct PathToken {
    pub token: Range<usize>,
    pub path: Range<usize>,
    pub position: Option<SourcePosition>,
}

/// Keyboard labels and pointer targets must resolve the same filename and
/// source coordinates, even for a quoted path that spans soft-wrapped rows.
pub(crate) fn path_tokens(text: &str) -> impl Iterator<Item = PathToken> + '_ {
    static TOKENS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#""([^"]+)"|'([^']+)'|`([^`]+)`|([^\s"'`<>]+)"#).unwrap()
    });
    TOKENS.captures_iter(text).filter_map(move |captures| {
        let token = captures.iter().skip(1).flatten().next()?;
        let (path, position) = if captures.get(4).is_some() {
            diagnostic_path(token.as_str())
        } else {
            // A quoted path is literal. Only accept a location after its closing quote.
            let after = &text[captures.get(0)?.end()..];
            (token.as_str(), quoted_position(after))
        };
        let path = path_token(path)?;
        let start = token.start() + token.as_str().find(path)?;
        Some(PathToken {
            token: token.range(),
            path: start..start + path.len(),
            position,
        })
    })
}

fn line_targets(
    text: &str,
    cells: &mut [Cell],
    detect_urls: bool,
    scan: &mut Scan<'_>,
    hints: &mut Vec<Hint>,
) {
    let mut urls: Vec<_> = text_urls(text).collect();
    let mut add = |range: Range<usize>, target, position| {
        let first = cells
            .partition_point(|c| c.start <= range.start)
            .saturating_sub(1);
        let end = cells.partition_point(|c| c.start < range.end);
        let segment = &mut cells[first..end];
        if let Some(first) = segment.first()
            && let Some(last) = segment.last()
            && !segment.iter().any(|c| c.occupied)
        {
            hints.push(Hint {
                target,
                position,
                row: first.row,
                col: first.col,
                last: (last.row, last.col),
                label: String::new(),
            });
            for cell in segment {
                cell.occupied = true;
            }
        }
    };
    if !scan.patterns.is_empty() && text.len() <= MAX_PATTERN_LINE && text.len() <= scan.bytes_left
    {
        scan.bytes_left -= text.len();
        for pattern in scan.patterns.rules() {
            if scan.matches_left == 0 {
                break;
            }
            for m in pattern.regex.find_iter(text).take(scan.matches_left) {
                scan.matches_left -= 1;
                add(
                    m.range(),
                    Target::Pattern {
                        name: pattern.name.clone(),
                        text: m.as_str().into(),
                    },
                    None,
                );
            }
        }
    }
    let mut next_url = 0;
    for PathToken {
        token,
        path,
        position,
    } in path_tokens(text)
    {
        while next_url < urls.len() && urls[next_url].0.end <= token.start {
            next_url += 1;
        }
        if urls.get(next_url).is_some_and(|(r, _)| r.start < token.end) {
            continue;
        }
        let target = Target::Path(text[path.clone()].to_owned());
        add(path, target, position);
    }
    if detect_urls {
        for (range, uri) in urls.drain(..) {
            add(range, Target::Url(uri), None);
        }
    }
}

pub fn viewport(frame: &Snapshot, detect_urls: bool) -> Vec<Hint> {
    viewport_with_patterns(frame, detect_urls, &Patterns::default())
}

pub fn viewport_with_patterns(
    frame: &Snapshot,
    detect_urls: bool,
    patterns: &Patterns,
) -> Vec<Hint> {
    let mut hints = Vec::new();
    let mut text = String::new();
    let mut cells = Vec::new();
    let mut previous_link: Option<Arc<Hyperlink>> = None;
    let mut explicit = None;
    let mut scan = Scan::new(patterns);
    for (row, line) in frame.rows.iter().enumerate() {
        for cell in line
            .visible_cells()
            .take_while(|c| c.cell_index() < frame.cols)
        {
            let col = cell.cell_index();
            let hidden = cell.attrs().invisible();
            let link = cell.attrs().hyperlink().filter(|_| !hidden);
            if link.map(Arc::as_ptr) != previous_link.as_ref().map(Arc::as_ptr) {
                if explicit.is_none()
                    || !link
                        .zip(previous_link.as_ref())
                        .is_some_and(|(next, prev)| equivalent_links(next, prev))
                {
                    explicit = link.and_then(|link| scan.explicit_url(link)).map(|uri| {
                        hints.push(Hint {
                            target: Target::Url(uri),
                            position: None,
                            row,
                            col,
                            last: (row, col),
                            label: String::new(),
                        });
                        hints.len() - 1
                    });
                }
                previous_link = link.cloned();
            }
            if let Some(index) = explicit {
                hints[index].last = (row, col);
            }
            cells.push(Cell {
                start: text.len(),
                row,
                col,
                occupied: hidden || link.is_some(),
            });
            text.push_str(target_cell_text(&cell));
        }
        if !line.last_cell_was_wrapped() || row + 1 == frame.rows.len() {
            line_targets(&text, &mut cells, detect_urls, &mut scan, &mut hints);
            text.clear();
            cells.clear();
            previous_link = None;
            explicit = None;
        }
    }
    hints.sort_unstable_by_key(|h| (h.row, h.col));
    // Equal-width labels are prefix-free, so selection never needs a timeout.
    let mut width = 1;
    let mut capacity = 26;
    while hints.len() > capacity {
        capacity *= 26;
        width += 1;
    }
    for (i, h) in hints.iter_mut().enumerate() {
        let mut label = vec![b'a'; width];
        let mut value = i;
        for byte in label.iter_mut().rev() {
            *byte += (value % 26) as u8;
            value /= 26;
        }
        h.label = String::from_utf8(label).unwrap();
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;
    use wezterm_term::TerminalSize;
    fn screen(text: &str, cols: usize, rows: usize) -> Snapshot {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut t = crate::terminal::create(
            TerminalSize {
                cols,
                rows,
                ..Default::default()
            },
            tx,
        );
        t.advance_bytes(text.as_bytes());
        Snapshot::capture(&t, None, 1, 0, "test".into(), 0)
    }
    #[test]
    fn hint_selection_keeps_the_visible_path_and_rejects_replaced_cells() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = crate::terminal::create(
            TerminalSize {
                cols: 9,
                rows: 5,
                ..Default::default()
            },
            tx,
        );
        let snapshot =
            |t: &wezterm_term::Terminal| Snapshot::capture(t, None, 1, 0, String::new(), 0);
        term.advance_bytes("src/雪/file.rs:13:5\r\n".as_bytes());
        let frozen = snapshot(&term);
        let hint = &viewport(&frozen, true)[0];
        term.advance_bytes(b"unrelated");
        let live = snapshot(&term);
        let mode = hint.copy_mode(&frozen, &live).unwrap();
        let selected = mode.selection().unwrap();
        assert_eq!(selected.anchor, Point { row: 0, col: 0 });
        assert_eq!(selected.end, Point { row: 1, col: 4 });
        let mut other = live.clone();
        other.connection_generation += 1;
        assert!(hint.copy_mode(&frozen, &other).is_none());
        term.advance_bytes(b"\x1b[Hchanged");
        assert!(hint.copy_mode(&frozen, &snapshot(&term)).is_none());
    }

    #[test]
    fn hint_selection_can_choose_one_visible_cell_without_the_url() {
        let frozen = screen("\x1b]8;;https://hidden.test\x07X\x1b]8;;\x07", 15, 2);
        let hint = &viewport(&frozen, false)[0];
        let mode = hint.copy_mode(&frozen, &frozen).unwrap();
        assert_eq!(
            mode.selection().unwrap().anchor,
            mode.selection().unwrap().end
        );
        assert_eq!(hint.selection(&frozen).text(&frozen, true), "X");
    }

    #[test]
    fn find_uses_wrapped_link_captions_and_the_literal_diagnostic_path() {
        let frame = screen(
            concat!(
                "\x1b]8;id=1;https://internal.test/hidden\x07ticket-",
                "\x1b]8;id=1;https://internal.test/hidden\x07雪.42\x1b]8;;\x07\r\n",
                "www.example.test\r\nsrc/a.rs:12:8"
            ),
            10,
            8,
        );
        let entries = viewport(&frame, true);
        assert_eq!(entries.len(), 3);
        let text = |i: usize| entries[i].find_text(&frame).unwrap();
        assert_eq!(text(0), "ticket-雪.42");
        assert_eq!(text(1), "www.example.test");
        assert_eq!(text(2), "src/a.rs");
        assert_eq!(entries[0].target.text(), "https://internal.test/hidden");
        assert_eq!(entries[1].target.text(), "https://www.example.test");
    }

    #[test]
    fn hint_find_keeps_adjacent_links_separate_and_rejects_oversized_text_intact() {
        let frame = screen(
            concat!(
                "\x1b]8;id=a;https://a.test\x07a",
                "\x1b]8;id=b;https://a.test\x07b\x1b]8;;\x07"
            ),
            20,
            2,
        );
        let entries = viewport(&frame, false);
        assert_eq!(entries[0].find_text(&frame).as_deref(), Some("a"));
        assert_eq!(entries[1].find_text(&frame).as_deref(), Some("b"));
        let text = "x".repeat(crate::search::MAX_QUERY_BYTES + 1);
        let frame = screen(
            &format!("\x1b]8;;https://a.test\x07{text}\x1b]8;;\x07"),
            100,
            50,
        );
        assert_eq!(viewport(&frame, true)[0].find_text(&frame), None);
    }

    #[test]
    fn hidden_cells_cannot_create_hints_or_change_a_visible_target() {
        let mut rules = Patterns::default();
        rules.save(None, "Ticket", r"OPS-.1").unwrap();
        let frame = screen(
            "https://good.test\x1b[8m.evil\x1b[28m \"src/\x1b[8mx\x1b[28ma.rs\" OPS-\x1b[8mx\x1b[28m1 keep.rs",
            17,
            5,
        );
        let hints = viewport_with_patterns(&frame, true, &rules);
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].target, Target::Path("keep.rs".into()));
        let frame = screen(
            "\x1b]8;;https://example.test\x07\x1b[8m界\x1b[28mgo\x1b]8;;\x07 \x1b[8m\x1b]8;;https://hidden.test\x07hidden\x1b]8;;\x07",
            40,
            2,
        );
        let hints = viewport(&frame, false);
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].col, 2);
        assert_eq!(hints[0].target, Target::Url("https://example.test".into()));
    }
    #[test]
    fn paths_links_and_labels_follow_visible_logical_lines_and_cells() {
        let f = screen(
            "界 https://example.org/a(b).\r\nsrc/foo.rs:12:8: \"build/my file.rs\"\r\nC:\\work\\code.go:7 a.out",
            12,
            10,
        );
        let hints = viewport(&f, true);
        assert_eq!(
            hints.iter().map(|h| h.target.text()).collect::<Vec<_>>(),
            [
                "https://example.org/a(b)",
                "src/foo.rs",
                "build/my file.rs",
                r"C:\work\code.go",
                "a.out"
            ]
        );
        assert_eq!(
            (hints[0].row, hints[0].col, hints[0].label.as_str()),
            (0, 3, "a")
        );
        assert!(
            viewport(&f, false)
                .iter()
                .all(|h| matches!(h.target, Target::Path(_)))
        );
        let f = screen("old/file.rs\r\n\r\n\r\nnext.rs", 16, 3);
        assert_eq!(viewport(&f, true).len(), 1);
    }
    #[test]
    fn selection_keeps_spaces_and_literal_punctuation_but_rejects_non_file_input() {
        for (text, expected, line) in [
            ("src/trace.rs:11:1", "src/trace.rs", Some(11)),
            (
                " \"build output/trace file.log\":7 ",
                "build output/trace file.log",
                Some(7),
            ),
            ("'/var/log/雪 [1].log'", "/var/log/雪 [1].log", None),
            ("/var/log/syslog", "/var/log/syslog", None),
            ("/var/log/literal!", "/var/log/literal!", None),
        ] {
            let (path, number) = selected_file_location(text).unwrap();
            assert_eq!((path, number.map(NonZeroUsize::get)), (expected, line));
        }
        for invalid in [
            "",
            "/tmp/",
            "/tmp/..",
            "two\nfiles.log",
            "https://example.org/a.log",
            "x.log:0",
            "a.log\0",
        ] {
            assert!(selected_file_location(invalid).is_none(), "{invalid:?}");
        }
        assert!(selected_file_location(&format!("/{}", "x".repeat(4096))).is_none());
    }

    #[test]
    fn source_coordinates_agree_for_wrapped_hints_and_selected_diagnostics() {
        for (text, expected) in [
            ("src/foo.rs:42:8:", "42:8"),
            ("src/foo.rs:42:0", "42"),
            ("src/foo.rs:42:9999999999999999999999", "42"),
            (r#""src/one two.rs":12:3"#, "12:3"),
            ("src/Program.cs(37,2,37,18)", "37:2"),
            (r#""build dir/App.cs"(5,9):"#, "5:9"),
            ("File \"main.py\", line 12, in start", "12"),
        ] {
            let (path, position) = selected_file_position(text).unwrap();
            let hints = viewport(&screen(text, 14, 8), true);
            assert_eq!(hints.len(), 1, "{text}");
            assert_eq!(hints[0].target.text(), path);
            assert_eq!(hints[0].position, position, "{text}");
            assert_eq!(position.unwrap().to_string(), expected);
        }
    }

    #[test]
    fn build_and_traceback_locations_agree_across_wrapped_hints_and_selections() {
        for (text, path, line) in [
            (
                r#"File "src/task runner.py", line 42, in update"#,
                "src/task runner.py",
                42,
            ),
            (r#""/tmp/雪.py", line 17"#, "/tmp/雪.py", 17),
            (r#"File "'src/odd.py'", line 2"#, "'src/odd.py'", 2),
            (r#"File "report.py", line 6, in <module>"#, "report.py", 6),
            (r"C:\src\Main.cs(24,10):", r"C:\src\Main.cs", 24),
            ("src/Program.cs(37,2,37,18)", "src/Program.cs", 37),
            ("src/File.cs(18):", "src/File.cs", 18),
            (r#""build dir/App.cs"(5,9):"#, "build dir/App.cs", 5),
        ] {
            let selected = selected_file_location(text).unwrap();
            assert_eq!(selected, (path, NonZeroUsize::new(line)), "{text}");
            let hints = viewport(&screen(text, 14, 8), true);
            assert_eq!(hints.len(), 1, "{text}: {hints:?}");
            assert_eq!(hints[0].target.text(), path);
            assert_eq!(hints[0].position.map(|p| p.line), selected.1);
        }
    }

    #[test]
    fn traceback_and_build_syntax_require_a_real_location_outside_quotes() {
        for text in [
            r#"File "src/report.py", line 0"#,
            r#""src/report.py", line 7x"#,
            r#"File "src/report.py", line 18446744073709551616"#,
            r#"File "https://example.org/report.py", line 2"#,
            r#"File "<stdin>", line 1"#,
        ] {
            assert!(selected_file_location(text).is_none(), "{text}");
        }
        for token in [
            "src/a(1)",
            "a.cs(0,2)",
            "a.cs(2,)",
            "a.cs(1,2,3)",
            "a.cs(x,3):",
        ] {
            assert!(build_location(token).is_none(), "{token}");
        }
        let literal = r#""src/final.cs(7,9)""#;
        assert_eq!(
            selected_file_location(literal),
            Some(("src/final.cs(7,9)", None))
        );
        let hints = viewport(&screen(literal, 12, 4), true);
        assert_eq!(hints[0].target.text(), "src/final.cs(7,9)");
        assert_eq!(hints[0].position, None);
    }

    #[test]
    fn diagnostic_lines_survive_wrapping_without_becoming_part_of_the_filename() {
        let f = screen(
            "src/foo.rs:123:8: (build/log.txt:7) \"test dir/run.log\":6:3\r\na.rs:0:2 b.rs:18446744073709551616:4 c.rs \"test/a.log\":8x",
            18,
            12,
        );
        let hints = viewport(&f, true);
        let actual: Vec<_> = hints
            .iter()
            .map(|h| (h.target.text(), h.position.map(|p| p.line.get())))
            .collect();
        assert_eq!(
            actual,
            [
                ("src/foo.rs", Some(123)),
                ("build/log.txt", Some(7)),
                ("test dir/run.log", Some(6)),
                ("a.rs", None),
                ("b.rs", None),
                ("c.rs", None),
                ("test/a.log", None),
            ]
        );
    }

    #[test]
    fn osc8_owns_its_label_and_unsafe_schemes_never_become_paths_or_actions() {
        let f = screen(
            "\x1b]8;;https://example.org\x1b\\src/link.rs\x1b]8;;\x1b\\ \x1b]8;;file:///tools\x1b\\skip/me.rs\x1b]8;;\x1b\\ file:///x.txt javascript:evil",
            80,
            2,
        );
        let h = viewport(&f, false);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].target, Target::Url("https://example.org".into()));
    }

    #[test]
    fn equivalent_osc8_links_share_a_hint_across_a_wrap_but_different_ids_do_not() {
        let frame = screen(
            concat!(
                "\x1b]8;id=first:style=label;https://example.org\x07aa",
                "\x1b]8;style=label:id=first;https://example.org\x07bb",
                "\x1b]8;id=second:style=label;https://example.org\x07cc",
                "\x1b]8;;\x07",
            ),
            3,
            3,
        );
        let hints = viewport(&frame, false);
        assert_eq!(
            hints
                .iter()
                .map(|hint| (hint.row, hint.col, hint.target.text()))
                .collect::<Vec<_>>(),
            [(0, 0, "https://example.org"), (1, 1, "https://example.org")]
        );
    }

    #[test]
    fn overlong_osc8_destination_still_owns_its_label_cells() {
        let target_path = "x".repeat(Hyperlink::MAX_URI_BYTES);
        let text = format!(
            "\x1b]8;;https://example.org/{target_path}\x07src/blocked.rs\x1b]8;;\x07 src/keep.rs"
        );
        let mut rules = Patterns::default();
        rules
            .save(None, "Blocked label", r"src/blocked\.rs")
            .unwrap();
        let hints = viewport_with_patterns(&screen(&text, 80, 2), true, &rules);
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].target, Target::Path("src/keep.rs".into()));
    }

    #[test]
    fn explicit_link_count_limit_preserves_later_path_hints() {
        let text = format!(
            "{}\x1b]8;;https://example.org/extra\x07src/blocked.rs\x1b]8;;\x07 src/keep.rs",
            "\x1b]8;;https://example.org\x07x\x1b]8;;\x07 ".repeat(MAX_EXPLICIT_URL_HINTS),
        );
        let hints = viewport(&screen(&text, 120, 12), true);
        assert_eq!(hints.len(), MAX_EXPLICIT_URL_HINTS + 1);
        assert!(
            hints[..MAX_EXPLICIT_URL_HINTS]
                .iter()
                .all(|hint| hint.target.text() == "https://example.org")
        );
        assert_eq!(
            hints[MAX_EXPLICIT_URL_HINTS].target,
            Target::Path("src/keep.rs".into())
        );
    }

    #[test]
    fn explicit_url_byte_budget_only_charges_admitted_links() {
        let patterns = Patterns::default();
        let mut scan = Scan::new(&patterns);
        let short = Hyperlink::new("https://example.org");
        let longer = Hyperlink::new("https://example.org/document");
        scan.explicit_url_bytes_left = short.uri().len();
        assert!(scan.explicit_url(&longer).is_none());
        assert_eq!(scan.explicit_url(&short).as_deref(), Some(short.uri()));
        assert!(scan.explicit_url(&short).is_none());
        assert_eq!(scan.explicit_urls_left, MAX_EXPLICIT_URL_HINTS - 1);

        let left = Hyperlink::new_with_id(short.uri(), "a".repeat(Hyperlink::MAX_PARAMS_BYTES));
        let right = left.clone();
        assert!(!equivalent_links(&left, &right));
    }
    #[test]
    fn all_hint_labels_have_equal_length_when_one_letter_is_insufficient() {
        let line = (0..27).map(|i| format!("log{i}.txt ")).collect::<String>();
        let h = viewport(&screen(&line, 80, 6), true);
        assert_eq!(h.len(), 27);
        assert_eq!(h[0].label, "aa");
        assert_eq!(h[26].label, "ba");
    }

    #[test]
    fn named_patterns_match_whole_logical_lines_and_reserve_only_their_cells() {
        let mut rules = Patterns::default();
        rules.save(None, "Ticket", r"OPS-[0-9]+").unwrap();
        rules.save(None, "Number", r"[0-9]+").unwrap();
        let frame = screen(
            "界 OPS-\x1b[32m104\x1b[m 7\r\n\x1b]8;;https://example.org\x07OPS-16\x1b]8;;\x07\r\n\x1b]8;;file:///x\x07OPS-17\x1b]8;;\x07",
            7,
            8,
        );
        let hints = viewport_with_patterns(&frame, true, &rules);
        assert_eq!(
            hints.iter().map(|h| h.target.text()).collect::<Vec<_>>(),
            ["OPS-104", "7", "https://example.org"]
        );
        assert_eq!((hints[0].row, hints[0].col), (0, 3));
        assert!(matches!(&hints[0].target, Target::Pattern { name, .. } if name == "Ticket"));
        assert!(matches!(&hints[1].target, Target::Pattern { name, .. } if name == "Number"));
        assert!(
            viewport_with_patterns(&screen("OPS-\r\n104", 10, 2), false, &rules)
                .iter()
                .all(|h| h.target.text() != "OPS-104")
        );
    }

    #[test]
    fn pattern_actions_require_a_whole_recognized_url_or_path_and_preserve_copy_text() {
        let mut rules = Patterns::default();
        rules.save(None, "Item", r"\S+").unwrap();
        let hints = viewport_with_patterns(
            &screen("www.example.org src/a.rs file:///x", 60, 2),
            true,
            &rules,
        );
        assert_eq!(hints[0].target.text(), "www.example.org");
        assert_eq!(
            hints[0].target.pattern_url().as_deref(),
            Some("https://www.example.org")
        );
        assert_eq!(hints[1].target.file_path(), Some("src/a.rs"));
        assert_eq!(hints[2].target.text(), "file:///x");
        assert_eq!(hints[2].target.pattern_url(), None);
        assert_eq!(hints[2].target.file_path(), None);
    }

    #[test]
    fn dense_patterns_and_oversized_logical_lines_respect_the_scan_budget() {
        let mut rules = Patterns::default();
        rules.save(None, "Letter", "x").unwrap();
        let frame = screen(&"x".repeat(MAX_PATTERN_MATCHES + 64), 128, 6);
        assert_eq!(
            viewport_with_patterns(&frame, false, &rules).len(),
            MAX_PATTERN_MATCHES
        );
        let oversized = format!("{}\r\nx", "x".repeat(MAX_PATTERN_LINE + 1));
        let frame = screen(&oversized, 256, 68);
        let hints = viewport_with_patterns(&frame, false, &rules);
        assert_eq!(hints.len(), 1);
        assert!(hints[0].row > 0);
    }
}
