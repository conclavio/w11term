//! Shared search options and rendering for captured SSH log text.
use chrono::{DateTime, Local, Utc};
use std::{borrow::Cow, fmt::Write as _, path::Path, sync::LazyLock};
use w11term::ssh::health::log_snapshot::archive::Side;
use windows_reactor::{
    AutomationExt, Button, Callback, ChildrenControl, Color, ContentControl, Grid, GridChildExt,
    GridLength, LayoutControl, Orientation, RichText, RichTextBlock, RichTextInline, RichTextRun,
    StackPanel, TextBlock, TextBox, TextWrapping, VerticalAlignment, View,
};

pub(super) use w11term::ssh::health::log_snapshot::text::{Query, TimestampFormat};
const LOG_FONT: &str = "Consolas";
const MUTED: Color = Color::rgb(160, 175, 190);
const MATCH: Color = Color::rgb(134, 199, 255);
const ERROR: Color = Color::rgb(255, 157, 161);
const WARNING: Color = Color::rgb(247, 203, 119);
const INFO: Color = Color::rgb(131, 211, 181);

pub(super) const LINE_CONTEXT: usize = 2;
pub(super) const DISPLAY_COLUMNS: usize = 2048;

pub(super) const REVIEW_ENTRY: &str = "Explain log entry with OpenRouter…";
pub(super) const REVIEW_RADIUS: usize = 3;

pub(super) fn review_range(first: usize, last: usize) -> String {
    if first == last {
        format!("Page excerpt, line {first}.")
    } else {
        format!("Page excerpt, lines {first}–{last}.")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReviewTarget {
    pub(super) view: u64,
    pub(super) number: usize,
    pub(super) first: usize,
    pub(super) timestamps: TimestampFormat,
}

impl ReviewTarget {
    /// Only accept numbered rows that are already on the current page. Reserve
    /// enough space for a full 2,048-character UTF-8 preview of the selected row.
    pub(super) fn excerpt<'a>(
        self,
        source: &str,
        clock: &str,
        last: usize,
        shortened: bool,
        mut displayed: impl FnMut(usize) -> Option<Cow<'a, str>>,
    ) -> Option<String> {
        use super::openrouter_assistance::{clip, display_safe};
        if self.first == 0 || !(self.first..=last).contains(&self.number) {
            return None;
        }
        let first = self.first.max(self.number.saturating_sub(REVIEW_RADIUS));
        let last = last.min(self.number.saturating_add(REVIEW_RADIUS));
        let range = review_range(first, last);
        let mut text = format!(
            "{source}\nSelected log line {}\n{clock}\n{range} Ellipses may mark shortened text.\n",
            self.number
        );
        if shortened {
            text.push_str("The capture contains shortened entries.\n");
        }
        for number in first..=last {
            let row = display_safe(&displayed(number)?).replace('\r', "\\r");
            let budget = if number == self.number {
                4 * DISPLAY_COLUMNS + 8
            } else {
                1024
            };
            let shown = clip(&row, budget);
            let suffix = if shown.len() < row.len() { "…" } else { "" };
            let _ = write!(text, "\n{number}: {shown}{suffix}");
        }
        (text.len() <= w11term::openrouter::MAX_INPUT).then_some(text)
    }
}

/// Keep late matches in view without sending an entire long row to WinUI.
/// The offset refers to the timestamp representation being displayed.
pub(super) fn preview(line: Cow<'_, str>, focus: Option<usize>) -> Cow<'_, str> {
    preview_window(line, focus).0
}

/// Map a match in the displayed timestamp format to UTF-8 bytes in the
/// clipped preview. The inserted ellipses are never part of a match.
pub(super) fn preview_match(
    line: Cow<'_, str>,
    hit: std::ops::Range<usize>,
) -> (String, Option<std::ops::Range<usize>>) {
    let focus = line.get(hit.clone()).map(|_| hit.start);
    let (text, source) = preview_window(line, focus);
    let start = hit.start.max(source.start);
    let end = hit.end.min(source.end);
    let visible = (focus.is_some() && start < end).then(|| {
        let prefix = if source.start == 0 { 0 } else { "…".len() };
        prefix + (start - source.start)..prefix + (end - source.start)
    });
    (text.into_owned(), visible)
}

fn preview_window(
    line: Cow<'_, str>,
    focus: Option<usize>,
) -> (Cow<'_, str>, std::ops::Range<usize>) {
    let Some((end, _)) = line.char_indices().nth(DISPLAY_COLUMNS) else {
        let full = 0..line.len();
        return (line, full);
    };
    let Some(prefix) = focus
        .filter(|&byte| byte >= end)
        .and_then(|byte| line.get(..byte))
    else {
        return (format!("{}…", &line[..end]).into(), 0..end);
    };
    let start = prefix
        .char_indices()
        .rev()
        .nth(80)
        .map_or(0, |(start, _)| start);
    let context = &line[start..];
    match context.char_indices().nth(DISPLAY_COLUMNS) {
        Some((end, _)) => (format!("…{}…", &context[..end]).into(), start..start + end),
        None => (format!("…{context}").into(), start..line.len()),
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn match_ranges_use_utf8_offsets_and_skip_invalid_or_empty_spans() {
        let text = "é雪…";
        let hit = "é".len().."é雪".len();
        assert_eq!(
            preview_match(text.into(), hit.clone()),
            (text.into(), Some(hit))
        );
        for range in [0..0, 1..5, 2..4, 0..usize::MAX] {
            assert_eq!(preview_match(text.into(), range), (text.into(), None));
        }
        assert_eq!(preview_match("".into(), 0..0), (String::new(), None));
    }

    #[test]
    fn late_matches_and_crossing_matches_exclude_only_synthetic_ellipses() {
        let prefix = "界".repeat(DISPLAY_COLUMNS - 1);
        let line = format!("{prefix}…雪");
        let (text, hit) = preview_match(line.as_str().into(), prefix.len()..line.len());
        assert_eq!(text, format!("{prefix}……"));
        assert_eq!(&text[hit.unwrap()], "…");

        let start = prefix.len() + "…".len();
        let (text, hit) = preview_match(line.as_str().into(), start..line.len());
        assert_eq!(text, preview(line.as_str().into(), Some(start)));
        assert_eq!(&text[hit.unwrap()], "雪");

        let long = line + &"x".repeat(DISPLAY_COLUMNS);
        let (text, hit) = preview_match(long.as_str().into(), start..long.len());
        assert!(text.starts_with('…') && text.ends_with('…'));
        let hit = hit.unwrap();
        assert!(text[hit.clone()].starts_with('雪'));
        assert_eq!(hit.end, text.len() - "…".len());
        let (end, empty) = preview_match(long.as_str().into(), long.len()..long.len());
        assert_eq!(end, preview(long.as_str().into(), Some(long.len())));
        assert!(empty.is_none());
    }
}

pub(super) fn next_view_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub(super) fn visible_text(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch != '\t' && ch.is_control() {
                '�'
            } else {
                ch
            }
        })
        .collect()
}

pub(super) fn line_index(text: &str, first: usize, len: usize) -> Result<usize, String> {
    let text = text.trim();
    let number = if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    };
    original_line_index(number, first, len)
}

pub(super) fn original_line_index(
    number: Option<usize>,
    first: usize,
    len: usize,
) -> Result<usize, String> {
    let Some(last) = first.checked_add(len).filter(|_| len > 0) else {
        return Err("No line numbers are available in this snapshot.".into());
    };
    if let Some(number) = number
        && (first + 1..=last).contains(&number)
    {
        return Ok(number - first - 1);
    }
    Err(format!("Enter a line number from {} to {last}.", first + 1))
}

pub(super) fn line_navigation(
    summary: &str,
    summary_id: &str,
    input_id: &str,
    input: &str,
    enabled: bool,
    on_input: Callback<String>,
    on_jump: Callback<()>,
) -> View {
    Grid::new()
        .columns([GridLength::Star(1.0), GridLength::Auto])
        .column_spacing(6.0)
        .children((
            TextBlock::new()
                .automation_id(summary_id)
                .text(summary)
                .text_wrapping(TextWrapping::Wrap)
                .vertical_alignment(VerticalAlignment::Center),
            StackPanel::new()
                .grid_column(1)
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    TextBox::new()
                        .automation_name("Log line number")
                        .automation_id(input_id)
                        .placeholder_text("Line")
                        .width(82.0)
                        .min_width(0.0)
                        .is_enabled(enabled)
                        .text(input)
                        .on_text_changed(on_input),
                    Button::new()
                        .is_enabled(enabled && !input.trim().is_empty())
                        .on_click(on_jump)
                        .content("Go to line"),
                )),
        ))
}

pub(super) fn parse_time(text: &str) -> Result<DateTime<Utc>, String> {
    if let Some(stamp) = w11term::ssh::health::log_snapshot::text::exact_timestamp(text) {
        return Ok(stamp.to_utc());
    }
    w11term::ssh::health::parse_log_time(text, &Local).map_err(|error| format!("{error:#}"))
}

pub(super) struct SnapshotRef<'a> {
    pub path: &'a Path,
    pub archive: Option<(&'a Path, Side)>,
}

pub(super) fn copy_entry(
    endpoint: &str,
    source: &str,
    snapshot: Option<SnapshotRef<'_>>,
    line: usize,
    text: &str,
) -> String {
    match w11term::clipboard::write(&entry_reference(endpoint, source, snapshot, line, text)) {
        Ok(()) => format!("Copied log entry at line {line}"),
        Err(error) => format!("Could not copy the log entry. {error:#}"),
    }
}

fn entry_reference(
    endpoint: &str,
    source: &str,
    snapshot: Option<SnapshotRef<'_>>,
    line: usize,
    text: &str,
) -> String {
    use w11term::diagnostic_text::safe_text;
    let mut reference = format!("SSH {}\r\n{}\r\n", safe_text(endpoint), safe_text(source));
    if let Some(SnapshotRef { path, archive }) = snapshot {
        if let Some((archive, side)) = archive {
            let _ = write!(
                reference,
                "Comparison {}\r\nSaved side {}\r\n",
                safe_text(&archive.to_string_lossy()),
                side.label(),
            );
        }
        let _ = write!(
            reference,
            "Snapshot {}\r\n",
            safe_text(&path.to_string_lossy())
        );
    }
    let _ = write!(reference, "Line {line}\r\n{}", safe_text(text));
    reference
}

pub(super) fn time_navigation(
    input_id: &str,
    input: &str,
    enabled: bool,
    on_input: Callback<String>,
    on_jump: Callback<()>,
) -> View {
    Grid::new()
        .columns([GridLength::Star(1.0), GridLength::Auto])
        .column_spacing(6.0)
        .children((
            TextBox::new()
                .automation_name("Log timestamp")
                .automation_id(input_id)
                .placeholder_text("YYYY-MM-DD HH:MM")
                .min_width(0.0)
                .is_enabled(enabled)
                .text(input)
                .on_text_changed(on_input),
            Button::new()
                .grid_column(1)
                .is_enabled(enabled && !input.trim().is_empty())
                .on_click(on_jump)
                .content("Go to time"),
        ))
}

pub(super) fn view(
    name: &str,
    id: &str,
    first: usize,
    lines: impl IntoIterator<Item = impl AsRef<str>>,
    matched_line: Option<usize>,
) -> RichTextBlock {
    numbered_view(name, id, (first..).zip(lines), matched_line)
}

pub(super) fn numbered_view(
    name: &str,
    id: &str,
    lines: impl IntoIterator<Item = (usize, impl AsRef<str>)>,
    matched_line: Option<usize>,
) -> RichTextBlock {
    numbered_matches_view(
        name,
        id,
        lines.into_iter().map(|(number, line)| (number, line, None)),
        matched_line,
    )
}

/// Each match is a UTF-8 byte range in the displayed text, excluding its line number.
pub(super) fn numbered_matches_view(
    name: &str,
    id: &str,
    lines: impl IntoIterator<Item = (usize, impl AsRef<str>, Option<std::ops::Range<usize>>)>,
    matched_line: Option<usize>,
) -> RichTextBlock {
    numbered_lines(name, id, lines, matched_line, None, &[])
}

/// An action receives the original zero-based line, never text supplied by a log.
pub(super) fn numbered_lines(
    name: &str,
    id: &str,
    lines: impl IntoIterator<Item = (usize, impl AsRef<str>, Option<std::ops::Range<usize>>)>,
    matched_line: Option<usize>,
    inspect: Option<Callback<usize>>,
    times: &[String],
) -> RichTextBlock {
    let mut text = Vec::new();
    for (offset, (number, line, highlight)) in lines.into_iter().enumerate() {
        if offset != 0 {
            text.push(RichTextInline::LineBreak);
        }
        let matched = matched_line == Some(number);
        if inspect.is_some() {
            let label = (number + 1).to_string();
            let padding = 7usize.saturating_sub(label.len());
            if padding > 0 {
                text.push(RichTextInline::Run(RichTextRun::plain(" ".repeat(padding))));
            }
            text.push(RichTextInline::Action {
                text: label,
                id: number,
            });
            text.push(RichTextInline::Run(RichTextRun::plain("  ")));
        } else {
            text.push(RichTextInline::Run(RichTextRun {
                text: format!("{:>7}  ", number + 1),
                is_bold: matched,
                foreground: Some(if matched { MATCH } else { MUTED }),
                ..Default::default()
            }));
        }
        if let Some(delta) = times.get(offset) {
            text.push(RichTextInline::Run(RichTextRun {
                text: delta.clone(),
                foreground: Some(Color::rgb(157, 218, 201)),
                ..Default::default()
            }));
        }
        text.extend(
            line_runs(line.as_ref(), matched, highlight)
                .into_iter()
                .map(RichTextInline::Run),
        );
    }
    let mut paragraph = RichText::single_paragraph(text);
    if let Some(inspect) = inspect {
        paragraph = paragraph.on_action(inspect);
    }
    log_block(name, id, paragraph)
}

fn log_block(name: &str, id: &str, paragraph: RichText) -> RichTextBlock {
    RichTextBlock::new()
        .automation_id(id)
        .automation_name(name)
        .font_family(LOG_FONT)
        .font_size(13.0)
        .text_wrapping(TextWrapping::NoWrap)
        .is_text_selection_enabled(true)
        .paragraphs(paragraph)
}

const MATCH_TEXT: Color = Color::rgb(88, 218, 255);

/// Each inline action carries only the byte offset in this entry. The reader
/// looks up the value again in the displayed part before starting a search.
pub(super) fn entry_view(
    number: usize,
    text: &str,
    highlight: Option<std::ops::Range<usize>>,
    offset: usize,
    ids: &[std::ops::Range<usize>],
    click: Callback<usize>,
) -> RichTextBlock {
    let mut inlines = vec![RichTextInline::Run(RichTextRun {
        text: format!("{:>7}  ", number + 1),
        foreground: Some(MUTED),
        ..Default::default()
    })];
    let mut base = offset;
    for run in line_runs(text, false, highlight) {
        let mut cursor = 0;
        for id in ids
            .iter()
            .filter(|id| id.start >= base && id.end <= base + run.text.len())
        {
            let start = id.start - base;
            let end = id.end - base;
            if cursor < start {
                inlines.push(RichTextInline::Run(RichTextRun {
                    text: run.text[cursor..start].into(),
                    ..run
                }));
            }
            inlines.push(RichTextInline::Action {
                text: run.text[start..end].into(),
                id: id.start,
            });
            cursor = end;
        }
        base += run.text.len();
        if cursor == 0 {
            inlines.push(RichTextInline::Run(run));
        } else if cursor < run.text.len() {
            inlines.push(RichTextInline::Run(RichTextRun {
                text: run.text[cursor..].into(),
                ..run
            }));
        }
    }
    log_block(
        "Full log entry",
        "ssh-inventory-log",
        RichText::single_paragraph(inlines).on_action(click),
    )
}

fn line_runs(
    line: &str,
    matched: bool,
    highlight: Option<std::ops::Range<usize>>,
) -> Vec<RichTextRun> {
    static TIMESTAMP: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^\[?(?:\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}",
            r"(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?",
            r"|[A-Z][a-z]{2}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2})\]?"
        ))
        .unwrap()
    });
    static SEVERITY: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(trace|debug|info|warn(?:ing)?|error|critical|fatal)\b").unwrap()
    });
    let time_end = TIMESTAMP.find(line).map_or(0, |timestamp| timestamp.end());
    let body = &line[time_end..];
    let highlight =
        highlight.filter(|range| !range.is_empty() && line.get(range.clone()).is_some());
    let mut runs = Vec::with_capacity(if highlight.is_some() { 6 } else { 4 });
    let mut start = 0;
    // Intersect the highlight with each styled segment before allocating its
    // text. A match can start in the timestamp and end inside a severity label.
    let mut segment = |end: usize, bold, italic, foreground| {
        let mut push = |a: usize, b: usize, hit: bool| {
            if a < b {
                runs.push(RichTextRun {
                    text: line[a..b].to_owned(),
                    is_bold: hit || bold,
                    is_italic: italic,
                    foreground: if hit { Some(MATCH_TEXT) } else { foreground },
                });
            }
        };
        if let Some(hit) = &highlight {
            let left = hit.start.clamp(start, end);
            let right = hit.end.clamp(start, end);
            push(start, left, false);
            push(left, right, true);
            push(right, end, false);
        } else {
            push(start, end, false);
        }
        start = end;
    };
    segment(time_end, matched, true, Some(MUTED));
    let header = body
        .char_indices()
        .nth(80)
        .map_or(body, |(end, _)| &body[..end]);
    if let Some(severity) = SEVERITY.find(header) {
        segment(time_end + severity.start(), matched, false, None);
        let label = severity.as_str();
        let color = match label.to_ascii_lowercase().as_str() {
            "error" | "critical" | "fatal" => ERROR,
            "warning" | "warn" => WARNING,
            "info" => INFO,
            _ => MUTED,
        };
        segment(time_end + severity.end(), true, false, Some(color));
    }
    segment(line.len(), matched, false, None);
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_accepts_server_and_windows_timestamps_without_losing_precision() {
        let expected = DateTime::parse_from_rfc3339("2026-07-01T00:05:00.012345678Z")
            .unwrap()
            .to_utc();
        for stamp in [
            "[2026-07-01T00:05:00.012345678Z]",
            "2026-06-30 17:05:00.012345678-0700",
            "[2026-07-01 00:05:00.012345678+0000]",
            "2026-07-01T05:35:00.012345678+0530",
            "[2026-06-30 17:05:00.012345678-07:00]",
        ] {
            for format in [TimestampFormat::Server, TimestampFormat::Windows] {
                let displayed = format.for_line(stamp);
                assert_eq!(
                    parse_time(&format!(" \t{displayed} ")),
                    Ok(expected),
                    "{displayed}"
                );
            }
        }
    }

    #[test]
    fn jump_keeps_local_and_explicit_offset_inputs_but_rejects_partial_stamps() {
        let local = chrono::NaiveDateTime::parse_from_str("2026-07-01 12:34", "%Y-%m-%d %H:%M")
            .unwrap()
            .and_local_timezone(Local)
            .single()
            .unwrap();
        assert_eq!(parse_time("2026-07-01 12:34"), Ok(local.to_utc()));
        assert_eq!(parse_time("2026-07-01 12:34:00"), Ok(local.to_utc()));
        let earlier = DateTime::parse_from_rfc3339("2026-11-01T08:30:00Z")
            .unwrap()
            .to_utc();
        assert_eq!(parse_time("2026-11-01 01:30:00 -07:00"), Ok(earlier));
        assert_eq!(parse_time("[2026-11-01T08:30:00Z]"), Ok(earlier));
        for text in [
            "[2026-07-01T00:05:00Z",
            "2026-07-01T00:05:00Z]",
            "[[2026-07-01T00:05:00Z]]",
            "[2026-07-01 00:05:00+0000] message",
            "2026-07-01T00:05:00Z\tmessage",
            "2026-07-01T00:05:00Zsuffix",
            "2026-07-01 12:34:00 -07:00 message",
            "2026-07-01 12:34 other",
            "[2026-02-31T00:05:00+0000]",
        ] {
            assert!(parse_time(text).is_err(), "{text}");
        }
    }

    #[test]
    fn copies_source_path_and_original_line_as_literal_text() {
        let reference = entry_reference(
            "dev@[2001:db8::1]:2222",
            "System journal",
            Some(SnapshotRef {
                path: Path::new(r"C:\Logs\worker log.txt"),
                archive: None,
            }),
            2003,
            "2026-11-01T01:30:00-07:00 worker ready 雪",
        );
        assert_eq!(
            reference,
            concat!(
                "SSH dev@[2001:db8::1]:2222\r\nSystem journal\r\n",
                "Snapshot C:\\Logs\\worker log.txt\r\nLine 2003\r\n",
                "2026-11-01T01:30:00-07:00 worker ready 雪",
            )
        );
        assert_eq!(
            entry_reference(
                "dev@example:22",
                "SFTP /var/log/a\nb",
                None,
                3,
                "response\rtext"
            ),
            "SSH dev@example:22\r\nSFTP /var/log/a\\nb\r\nLine 3\r\nresponse\\rtext",
        );
    }

    #[test]
    fn validates_original_line_numbers_in_retained_and_complete_logs() {
        assert_eq!(line_index(" 1 ", 0, 10), Ok(0));
        assert_eq!(line_index("1001", 1000, 60), Ok(0));
        assert_eq!(line_index("1060", 1000, 60), Ok(59));
        for input in ["1000", "1061", "0", "+1001", "1.5", "18446744073709551616"] {
            assert_eq!(
                line_index(input, 1000, 60).unwrap_err(),
                "Enter a line number from 1001 to 1060."
            );
        }
        assert!(line_index("1", 0, 0).is_err());
        assert!(line_index("1", usize::MAX, 2).is_err());
    }

    #[test]
    fn highlights_across_timestamp_unicode_and_severity_without_restyling_the_rest() {
        let line = "2026-11-29T18:12:14Z 雪 ERROR client timed out";
        let start = line.find("14Z").unwrap();
        let end = line.find("ERROR").unwrap() + 2;
        let runs = line_runs(line, false, Some(start..end));
        assert_eq!(
            runs.iter().map(|run| run.text.as_str()).collect::<String>(),
            line
        );
        assert_eq!(runs[0].text, &line[..start]);
        assert_eq!(runs[0].foreground, Some(MUTED));
        assert!(runs[0].is_italic && !runs[0].is_bold);
        let highlighted: String = runs
            .iter()
            .filter(|run| run.foreground == Some(MATCH_TEXT))
            .map(|run| {
                assert!(run.is_bold);
                run.text.as_str()
            })
            .collect();
        assert_eq!(highlighted, "14Z 雪 ER");
        let remainder = runs.iter().find(|run| run.text == "ROR").unwrap();
        assert_eq!(remainder.foreground, Some(ERROR));
        assert!(remainder.is_bold && !remainder.is_italic);
        let tail = runs.last().unwrap();
        assert_eq!(tail.text, " client timed out");
        assert!(!tail.is_bold && !tail.is_italic && tail.foreground.is_none());
    }

    #[test]
    fn highlights_only_valid_nonempty_utf8_byte_ranges() {
        let line = "雪 a雪";
        let start = line.rfind('雪').unwrap();
        let runs = line_runs(line, true, Some(start..line.len()));
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "雪 a");
        assert_eq!(runs[0].foreground, None);
        assert_eq!(runs[1].text, "雪");
        assert_eq!(runs[1].foreground, Some(MATCH_TEXT));
        assert!(runs.iter().all(|run| run.is_bold));
        let plain = line_runs(line, false, None);
        for invalid in [0..0, 1..3, 0..1, start..0, start..usize::MAX] {
            assert_eq!(line_runs(line, false, Some(invalid)), plain);
        }
    }

    #[test]
    fn styles_timestamps_and_log_levels_and_preserves_the_original_text() {
        let line = "2026-11-29T18:12:14Z gateway ERROR client timed out";
        let runs = line_runs(line, true, None);
        assert_eq!(
            runs.iter().map(|run| run.text.as_str()).collect::<String>(),
            line
        );
        assert_eq!(runs[0].text, "2026-11-29T18:12:14Z");
        assert_eq!(runs[0].foreground, Some(MUTED));
        assert_eq!(runs[2].text, "ERROR");
        assert_eq!(runs[2].foreground, Some(ERROR));
        assert!(runs.iter().all(|run| run.is_bold));

        for (label, color) in [("Warning", WARNING), ("INFO", INFO), ("TRACE", MUTED)] {
            let line = format!("{label} report");
            let runs = line_runs(&line, false, None);
            assert!(
                runs.iter()
                    .any(|run| run.text == label && run.foreground == Some(color))
            );
            assert!(
                runs.iter()
                    .any(|run| run.text == " report" && run.foreground.is_none())
            );
        }
    }
}
