use super::{ChildrenControl, KeyedView, StackPanel, TextBlock, TextWrapping, View};
use std::{
    collections::HashMap,
    io::{self, Write},
};

mod file_changes;
pub(super) use file_changes::{ChangePosition, FileChanges};
mod merge;
pub(super) use merge::{MergePlan, Side, plan_file_merge};

const MAX_ALIGNMENT_CELLS: usize = 1_000_000;
const MAX_CHANGED_LINES: usize = 256;
const MAX_LINE_BYTES: usize = 2048;

#[derive(Clone, Copy)]
enum LineFormat {
    Output,
    OutputWithoutTimestamps,
    Review(ReviewMode),
    File,
    Normalized(TextComparison),
}

use w11term::sftp::{TextComparison, comparison_lines as file_lines};

const WITHOUT_TIMESTAMPS: TextComparison = TextComparison {
    ignore_line_endings: false,
    ignore_timestamps: true,
};

/// Analysis reviews compare edited text. Numbered command captures have an
/// additional "N: " label before the message. That label stays significant.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReviewMode {
    Exact,
    Messages,
    NumberedMessages,
}

impl ReviewMode {
    fn key(self, line: &str) -> (&str, &str) {
        if self == Self::Exact {
            return ("", line);
        }
        let (label, rest) = if self == Self::NumberedMessages
            && let Some((label, rest)) = line.split_once(": ")
            && (1..=20).contains(&label.len())
            && label.bytes().all(|b| b.is_ascii_digit())
        {
            (&line[..label.len() + 2], rest)
        } else {
            ("", line)
        };
        let (body, ending) = WITHOUT_TIMESTAMPS.line_key(rest);
        (label, &rest[rest.len() - body.len() - ending.len()..])
    }

    pub(super) fn has_timestamp(self, text: &str) -> bool {
        text.split(['\r', '\n']).any(|line| {
            let (label, message) = self.key(line);
            label.len() + message.len() != line.len()
        })
    }
}

// Align the unescaped edits first so a real tab after a timestamp is a
// separator, while a typed backslash and 't' are still literal content.
fn safe_review_line(raw: &str) -> String {
    let mut safe = w11term::diagnostic_text::approval_multiline_text(raw.trim_end_matches("\r\n"));
    if raw.ends_with("\r\n") {
        safe.push_str("\r\n");
    }
    safe
}

pub(super) fn has_timestamp(line: &str) -> bool {
    let (body, ending) = WITHOUT_TIMESTAMPS.line_key(line);
    body.len() + ending.len() != line.len()
}

// Command outputs use LF row numbering even when a message contains a bare CR.
pub(super) fn output_messages(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.split_inclusive('\n')
        .map(|line| WITHOUT_TIMESTAMPS.line_key(line))
}

pub(super) fn has_output_timestamp(before: &str, after: &str) -> bool {
    before
        .split_inclusive('\n')
        .chain(after.split_inclusive('\n'))
        .any(has_timestamp)
}

impl LineFormat {
    fn lines(self, text: &str) -> Vec<&str> {
        match self {
            Self::Output | Self::OutputWithoutTimestamps | Self::Review(_) => {
                text.split_inclusive('\n').collect()
            }
            Self::File | Self::Normalized(_) => file_lines(text).collect(),
        }
    }

    // Match using the same keys as the CLI. Keep the original slices intact
    // for line numbers, context, filtering and text reports.
    fn key(self, line: &str) -> (&str, &str) {
        match self {
            Self::Normalized(options) => options.line_key(line),
            Self::OutputWithoutTimestamps => WITHOUT_TIMESTAMPS.line_key(line),
            Self::Review(mode) => mode.key(line),
            _ => (line, ""),
        }
    }

    fn describe(self, line: usize, text: &str) -> (&str, &'static str, &'static str) {
        let (mut text, mut ending) = line_parts(text);
        let mut bom = "";
        if matches!(self, Self::File | Self::Normalized(_)) {
            if ending.is_empty() {
                ending = " [CRLF]";
            } else if let Some(body) = text.strip_suffix('\r') {
                text = body;
                ending = " [CR]";
            }
            if line == 1
                && let Some(body) = text.strip_prefix('\u{feff}')
            {
                bom = "[UTF-8 BOM] ";
                text = body;
            }
        }
        (text, bom, ending)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edit {
    Removed,
    Added,
}

impl Edit {
    pub(super) fn verb(self) -> &'static str {
        match self {
            Self::Removed => "Removed",
            Self::Added => "Added",
        }
    }
}

pub(super) struct Change {
    pub(super) edit: Edit,
    pub(super) line: usize,
    pub(super) text: String,
    pub(super) omitted_bytes: usize,
}

#[derive(Default)]
pub struct Difference {
    pub(super) changes: Vec<Change>,
    pub(super) unaligned: bool,
    pub(super) limited: bool,
    pub(super) ignore_timestamps: bool,
}

struct ChangedSections<'a> {
    before: Vec<&'a str>,
    after: Vec<&'a str>,
    prefix: usize,
    format: LineFormat,
}

impl<'a> ChangedSections<'a> {
    fn new(before: &'a str, after: &'a str, format: LineFormat) -> Self {
        let mut before = format.lines(before);
        let mut after = format.lines(after);
        let prefix = before
            .iter()
            .zip(&after)
            .take_while(|(a, b)| format.key(a) == format.key(b))
            .count();
        let suffix = before[prefix..]
            .iter()
            .rev()
            .zip(after[prefix..].iter().rev())
            .take_while(|(a, b)| format.key(a) == format.key(b))
            .count();
        before.truncate(before.len() - suffix);
        after.truncate(after.len() - suffix);
        Self {
            before,
            after,
            prefix,
            format,
        }
    }

    fn before(&self) -> &[&'a str] {
        &self.before[self.prefix..]
    }

    fn after(&self) -> &[&'a str] {
        &self.after[self.prefix..]
    }

    fn unaligned(&self) -> bool {
        !self.before().is_empty()
            && !self.after().is_empty()
            && (self.before().len() + 1).saturating_mul(self.after().len() + 1)
                > MAX_ALIGNMENT_CELLS
    }

    fn visit<E>(&self, mut line: impl FnMut(Edit, usize, &str) -> Result<(), E>) -> Result<(), E> {
        let before = self.before();
        let after = self.after();
        if before.is_empty() || after.is_empty() || self.unaligned() {
            return self.visit_sources(before.len(), after.len(), line);
        }
        let mut ids = HashMap::new();
        let mut tokens = |lines: &[&'a str]| {
            lines
                .iter()
                .map(|&line| {
                    let next = ids.len();
                    *ids.entry(self.format.key(line)).or_insert(next)
                })
                .collect::<Vec<_>>()
        };
        let (before_ids, after_ids) = (tokens(before), tokens(after));
        // Each cell holds the longest common subsequence of the two suffixes.
        let width = after.len() + 1;
        let index = |i: usize, j: usize| i * width + j;
        let mut common = vec![0_u32; (before.len() + 1) * width];
        for i in (0..before.len()).rev() {
            for j in (0..after.len()).rev() {
                common[index(i, j)] = if before_ids[i] == after_ids[j] {
                    1 + common[index(i + 1, j + 1)]
                } else {
                    common[index(i + 1, j)].max(common[index(i, j + 1)])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < before.len() || j < after.len() {
            if i < before.len() && j < after.len() && before_ids[i] == after_ids[j] {
                i += 1;
                j += 1;
                continue;
            }
            let removing = j == after.len()
                || (i < before.len() && common[index(i + 1, j)] >= common[index(i, j + 1)]);
            if removing {
                i += 1;
                line(Edit::Removed, self.prefix + i, before[i - 1])?;
            } else {
                j += 1;
                line(Edit::Added, self.prefix + j, after[j - 1])?;
            }
        }
        Ok(())
    }

    fn visit_sources<E>(
        &self,
        removed: usize,
        added: usize,
        mut line: impl FnMut(Edit, usize, &str) -> Result<(), E>,
    ) -> Result<(), E> {
        for (index, text) in self.before().iter().take(removed).enumerate() {
            line(Edit::Removed, self.prefix + index + 1, text)?;
        }
        for (index, text) in self.after().iter().take(added).enumerate() {
            line(Edit::Added, self.prefix + index + 1, text)?;
        }
        Ok(())
    }
}

fn line_parts(text: &str) -> (&str, &'static str) {
    if let Some(text) = text.strip_suffix("\r\n") {
        (text, "")
    } else if let Some(text) = text.strip_suffix('\n') {
        (text, " [LF]")
    } else {
        (text, " [no newline]")
    }
}

// Retain the two bounded previews, never a second copy of the raw commands.
pub struct OutputComparison {
    pub(super) shown: Difference,
    other: Option<Box<Difference>>,
}

impl OutputComparison {
    pub(super) fn new(before: &str, after: &str) -> Self {
        let shown = Difference::build(before, after);
        let other = (!shown.changes.is_empty() && has_output_timestamp(before, after)).then(|| {
            Box::new(Difference::build_with(
                before,
                after,
                LineFormat::OutputWithoutTimestamps,
            ))
        });
        Self { shown, other }
    }

    pub(super) fn timestamp_option(&self) -> Option<bool> {
        self.other.as_ref().map(|_| self.shown.ignore_timestamps)
    }

    pub(super) fn set_ignore_timestamps(&mut self, ignore: bool) -> bool {
        if let Some(other) = &mut self.other
            && self.shown.ignore_timestamps != ignore
        {
            std::mem::swap(&mut self.shown, other);
            return true;
        }
        false
    }
}

impl Difference {
    pub(super) fn output_key<'a>(&self, line: &'a str) -> (&'a str, &'a str) {
        if self.ignore_timestamps {
            WITHOUT_TIMESTAMPS.line_key(line)
        } else {
            (line, "")
        }
    }
    fn preview_counts(before: usize, after: usize) -> (usize, usize) {
        let removed = before.min(MAX_CHANGED_LINES - after.min(MAX_CHANGED_LINES / 2));
        (removed, after.min(MAX_CHANGED_LINES - removed))
    }

    pub(super) fn build(before: &str, after: &str) -> Self {
        Self::build_with(before, after, LineFormat::Output)
    }

    /// A single replaced line is unambiguous. If both previews would show
    /// just the common prefix, keep some context around the first change.
    pub(super) fn review_output(before: &str, after: &str, mode: ReviewMode) -> Self {
        let mut diff = Self::build_with(before, after, LineFormat::Review(mode));
        if let [old, new] = diff.changes.as_mut_slice()
            && old.edit == Edit::Removed
            && new.edit == Edit::Added
            && old.line == new.line
            && (old.omitted_bytes > 0 || new.omitted_bytes > 0)
            && let Some(left) = before.split_inclusive('\n').nth(old.line - 1)
            && let Some(right) = after.split_inclusive('\n').nth(new.line - 1)
            && mode.key(left).0 == mode.key(right).0
        {
            let excerpts = [left, right].map(|line| {
                let (_, message) = mode.key(line);
                let prefix = &line[..line.len() - message.len()];
                (safe_review_line(prefix), safe_review_line(message))
            });
            let [(a, left), (b, right)] = &excerpts;
            let common = left
                .bytes()
                .zip(right.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            // The clock and line number can differ in width. Find the cut
            // inside the shared message and preserve both original prefixes.
            if common + a.len().max(b.len()) >= MAX_LINE_BYTES - 3 {
                let start = left.floor_char_boundary(common.saturating_sub(MAX_LINE_BYTES / 4));
                for (change, (prefix, raw)) in [old, new].into_iter().zip(excerpts) {
                    let (visible, omitted) = LineFormat::Output.display_line(
                        change.line,
                        &raw[start..],
                        MAX_LINE_BYTES.saturating_sub(prefix.len()),
                    );
                    change.text = format!("{prefix}[{start} earlier bytes omitted] …{visible}");
                    change.omitted_bytes = omitted;
                }
            }
        }
        diff
    }

    pub(super) fn compare_files(remote: &str, local: &str) -> Self {
        Self::build_with(remote, local, LineFormat::File)
    }

    fn build_with(before: &str, after: &str, format: LineFormat) -> Self {
        let sections = ChangedSections::new(before, after, format);
        let mut difference = Self {
            ignore_timestamps: matches!(
                format,
                LineFormat::OutputWithoutTimestamps
                    | LineFormat::Review(ReviewMode::Messages | ReviewMode::NumberedMessages)
            ),
            unaligned: sections.unaligned(),
            ..Self::default()
        };
        if difference.unaligned {
            let before = sections.before().len();
            let after = sections.after().len();
            let (removed, added) = Self::preview_counts(before, after);
            difference.limited = removed < before || added < after;
            let _ = sections.visit_sources(removed, added, |edit, line, text| {
                difference.push(edit, line, text, format)
            });
        } else if matches!(
            format,
            LineFormat::Output | LineFormat::OutputWithoutTimestamps | LineFormat::Review(_)
        ) && !sections.before().is_empty()
            && !sections.after().is_empty()
            && sections.before().len() + sections.after().len() > MAX_CHANGED_LINES
        {
            // Alignment can put hundreds of removals before the first addition.
            // Keep positions only, then spend any unused quota on the other side.
            let mut positions = Vec::new();
            let (mut removed, mut added) = (0, 0);
            let _: Result<(), std::convert::Infallible> = sections.visit(|edit, line, _| {
                let count = match edit {
                    Edit::Removed => &mut removed,
                    Edit::Added => &mut added,
                };
                *count += 1;
                if *count <= MAX_CHANGED_LINES {
                    positions.push((edit, line, *count));
                }
                Ok(())
            });
            difference.limited = removed + added > MAX_CHANGED_LINES;
            let (removed, added) = Self::preview_counts(removed, added);
            for (edit, line, rank) in positions {
                let source = match edit {
                    Edit::Removed if rank <= removed => &sections.before,
                    Edit::Added if rank <= added => &sections.after,
                    _ => continue,
                };
                let _ = difference.push(edit, line, source[line - 1], format);
            }
        } else {
            let _ = sections.visit(|edit, line, text| difference.push(edit, line, text, format));
        }
        difference
    }

    fn push(&mut self, edit: Edit, line: usize, text: &str, format: LineFormat) -> Result<(), ()> {
        if self.changes.len() == MAX_CHANGED_LINES {
            self.limited = true;
            return Err(());
        }
        let (text, omitted_bytes) = format.preview_line(line, text);
        self.changes.push(Change {
            edit,
            line,
            text,
            omitted_bytes,
        });
        Ok(())
    }
}

impl LineFormat {
    fn preview_line(self, line: usize, text: &str) -> (String, usize) {
        if matches!(self, Self::Review(_)) {
            return self.display_line(line, &safe_review_line(text), MAX_LINE_BYTES);
        }
        self.display_line(line, text, MAX_LINE_BYTES)
    }

    fn display_line(self, line: usize, text: &str, max_bytes: usize) -> (String, usize) {
        let (text, bom, ending) = self.describe(line, text);
        let end = text.floor_char_boundary(text.len().min(max_bytes));
        let clipped = if end < text.len() { "…" } else { "" };
        let trailing_spaces = text.len() - text.trim_end_matches(' ').len();
        let trailing = if trailing_spaces > 0 {
            let unit = if trailing_spaces == 1 {
                "space"
            } else {
                "spaces"
            };
            format!(" [{trailing_spaces} trailing {unit}]")
        } else {
            String::new()
        };
        (
            format!("{bom}{}{clipped}{trailing}{ending}", &text[..end]),
            text.len() - end,
        )
    }
}

impl Change {
    pub(super) fn file_context(&self, before: &str, after: &str) -> String {
        use std::fmt::Write as _;
        let source = match self.edit {
            Edit::Removed => before,
            Edit::Added => after,
        };
        let mut output = String::new();
        let start = self.line.saturating_sub(3);
        for (offset, raw) in file_lines(source)
            .enumerate()
            .skip(start)
            .take(self.line + 2 - start)
        {
            let line = offset + 1;
            let mark = if line == self.line { "▶" } else { " " };
            // A match can start past the list's clipping point. Only the
            // selected line is expanded, within the captured file size cap.
            let limit = if line == self.line {
                raw.len()
            } else {
                MAX_LINE_BYTES
            };
            let (text, _) = LineFormat::File.display_line(line, raw, limit);
            let _ = writeln!(output, "{mark} {line} · {text}");
        }
        output
    }
}

pub(super) fn write_changes(
    file: impl Write,
    before: &str,
    after: &str,
    identical: &str,
) -> io::Result<()> {
    write_changes_with(file, before, after, identical, LineFormat::Output)
}

pub(super) fn write_command_changes(
    mut file: impl Write,
    before: &str,
    after: &str,
    ignore_timestamps: bool,
    identical: &str,
) -> io::Result<()> {
    if !ignore_timestamps {
        return write_changes(file, before, after, identical);
    }
    writeln!(file, "Leading timestamps ignored for comparison.\r")?;
    write_changes_with(
        file,
        before,
        after,
        identical,
        LineFormat::OutputWithoutTimestamps,
    )
}

pub(super) fn write_file_changes(file: impl Write, before: &str, after: &str) -> io::Result<()> {
    write_changes_with(
        file,
        before,
        after,
        "The file snapshots are identical.",
        LineFormat::File,
    )
}

pub(super) fn match_message(options: TextComparison, exact: &str) -> &str {
    match (options.ignore_line_endings, options.ignore_timestamps) {
        (false, false) => exact,
        (true, false) => "The captured text matches when line endings are ignored.",
        (false, true) => "The captured text matches when timestamps are ignored.",
        (true, true) => "The captured text matches when timestamps and line endings are ignored.",
    }
}

pub(super) fn write_snapshot_changes(
    file: impl Write,
    before: &str,
    after: &str,
    options: TextComparison,
) -> io::Result<()> {
    write_changes_with(
        file,
        before,
        after,
        match_message(options, "The captured text is identical."),
        LineFormat::Normalized(options),
    )
}

fn write_changes_with(
    mut file: impl Write,
    before: &str,
    after: &str,
    identical: &str,
    format: LineFormat,
) -> io::Result<()> {
    let sections = ChangedSections::new(before, after, format);
    if sections.before().is_empty() && sections.after().is_empty() {
        return writeln!(file, "{identical}\r");
    }
    if sections.unaligned() {
        writeln!(
            file,
            "Line alignment limit reached. The full unmatched sections follow by source.\r"
        )?;
    }
    sections.visit(|edit, line, text| {
        let (body, bom, ending) = format.describe(line, text);
        writeln!(file, "{} line {line} · {bom}{body}{ending}\r", edit.verb())
    })
}

pub(super) fn command_output_view(
    result: Option<&Result<OutputComparison, &'static str>>,
    identical: &str,
) -> View {
    let text = |value: &str| {
        TextBlock::new()
            .text(value)
            .text_wrapping(TextWrapping::Wrap)
    };
    let diff = match result {
        None => return text("Comparing output lines…").into(),
        Some(Err(message)) => return text(message).into(),
        Some(Ok(diff)) => &diff.shown,
    };
    if diff.changes.is_empty() {
        return text(identical).into();
    }
    StackPanel::new().spacing(5.0).children((
        if diff.unaligned {
            text("The changed sections are too large to align. Lines are shown by source.").into()
        } else {
            View::empty()
        },
        if diff.limited {
            text("More changed lines are available in the full output.").into()
        } else {
            View::empty()
        },
        StackPanel::new()
            .spacing(4.0)
            .keyed_children(diff.changes.iter().enumerate().map(|(index, change)| {
                let verb = change.edit.verb();
                KeyedView::new(
                    index,
                    text(&format!("{verb} line {} · {}", change.line, change.text)),
                )
            })),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_mode_preserves_output_numbers_and_report_bytes_on_changed_rows() {
        let before = "2026-12-04T18:30:01Z same\r\n[2026-12-04T18:30:02Z] slow\r\n";
        let after = "2026-12-04T10:30:01-08:00 same\r\nfast\r\n";
        let mut result = OutputComparison::new(before, after);
        assert_eq!(result.timestamp_option(), Some(false));
        assert_eq!(result.shown.changes.len(), 4);
        assert!(result.set_ignore_timestamps(true));
        assert!(!result.set_ignore_timestamps(true));
        assert_eq!(result.shown.changes.len(), 2);
        assert_eq!(result.shown.changes[0].line, 2);
        assert_eq!(result.shown.changes[0].text, "[2026-12-04T18:30:02Z] slow");
        let mut bytes = vec![];
        write_command_changes(
            &mut bytes,
            before,
            after,
            result.shown.ignore_timestamps,
            "same",
        )
        .unwrap();
        let report = String::from_utf8(bytes).unwrap();
        assert!(report.contains("Leading timestamps ignored for comparison."));
        assert!(report.contains("Removed line 2 · [2026-12-04T18:30:02Z] slow"));
        assert!(report.contains("Added line 2 · fast") && !report.contains("same"));
        assert!(result.set_ignore_timestamps(false));
        assert_eq!(result.shown.changes.len(), 4);
        assert_eq!(
            OutputComparison::new("before", "after").timestamp_option(),
            None
        );
        assert_eq!(
            OutputComparison::new(before, before).timestamp_option(),
            None
        );
    }

    #[test]
    fn change_context_reads_only_nearby_lines_from_the_corresponding_snapshot() {
        let before = "\u{feff}top\r\nsame\rold \rnext\nlast\ntail";
        let after = "\u{feff}top\r\nsame\rnew\nnext\nlast\ntail";
        let diff = Difference::compare_files(before, after);
        let old = diff.changes[0].file_context(before, after);
        assert!(old.contains("1 · [UTF-8 BOM] top [CRLF]"));
        assert!(old.contains("▶ 3 · old  [1 trailing space] [CR]"));
        assert!(old.contains("5 · last [LF]"));
        assert!(!old.contains("tail"));
        let new = diff.changes[1].file_context(before, after);
        assert!(new.contains("▶ 3 · new [LF]"));
        assert!(!new.contains("old"));
        let end = "雪".repeat(MAX_LINE_BYTES);
        let diff = Difference::compare_files("", &end);
        let one = diff.changes[0].file_context("", &end);
        assert!(one.starts_with("▶ 1 · 雪"));
        assert!(one.ends_with("雪 [no newline]\n"));
        assert_eq!(one.matches('雪').count(), MAX_LINE_BYTES);
    }

    #[test]
    fn file_comparison_discloses_bom_and_line_ending_changes() {
        let diff = Difference::compare_files("\u{feff}first\r\nold\r\n", "first\nold");
        assert_eq!(diff.changes[0].text, "[UTF-8 BOM] first [CRLF]");
        assert_eq!(diff.changes[1].text, "old [CRLF]");
        assert_eq!(diff.changes[2].text, "first [LF]");
        assert_eq!(diff.changes[3].text, "old [no newline]");
        assert!(
            Difference::compare_files("\u{feff}first\r\n", "\u{feff}first\r\n")
                .changes
                .is_empty()
        );
        let diff = Difference::compare_files("same\rold\rsame\n", "same\rnew\rsame\n");
        assert_eq!(diff.changes.len(), 2);
        assert_eq!(diff.changes[0].line, 2);
        assert_eq!(diff.changes[0].text, "old [CR]");
        assert_eq!(diff.changes[1].text, "new [CR]");
    }

    #[test]
    fn aligns_insertions_and_removals_and_keeps_original_line_numbers() {
        let result = Difference::build(
            "same\r\nold\r\nanchor\r\ntail\r\n",
            "same\r\nnew\r\nanchor\r\ninserted\r\ntail\r\n",
        );
        let edits: Vec<_> = result
            .changes
            .iter()
            .map(|change| (change.edit, change.line, change.text.as_str()))
            .collect();
        assert_eq!(
            edits,
            [
                (Edit::Removed, 2, "old"),
                (Edit::Added, 2, "new"),
                (Edit::Added, 4, "inserted")
            ],
        );
        assert!(!result.unaligned && !result.limited);
        assert!(Difference::build("same", "same").changes.is_empty());
        let result = Difference::build("same\r\n", "same \r\n");
        assert_eq!(result.changes[1].text, "same  [1 trailing space]");
    }

    #[test]
    fn aligns_a_late_small_change_and_marks_line_endings() {
        let common = "same\r\n".repeat(10_000);
        let result = Difference::build(&format!("{common}end\r\n"), &format!("{common}end"));
        assert_eq!(result.changes.len(), 2);
        assert_eq!(result.changes[0].line, 10_001);
        assert_eq!(result.changes[1].text, "end [no newline]");
        assert!(!result.unaligned && !result.limited);
    }

    #[test]
    fn numbered_review_skips_only_clocks_and_keeps_long_edited_messages_safe() {
        let first = "12: [2026-11-01T01:42:00-07:00] ";
        let next = "12: 2026-11-01T10:42:00Z\t";
        let mode = ReviewMode::NumberedMessages;
        assert!(!ReviewMode::Messages.has_timestamp(first));
        assert!(mode.has_timestamp(next));
        let left = format!("{first}ready\r\n");
        let right = format!("{next}ready\r\n");
        assert!(
            Difference::review_output(&left, &right, mode)
                .changes
                .is_empty()
        );
        for other in [
            right.replace("12:", "13:"),
            right.replace('\t', "\\t"),
            right.replace('\t', "  "),
            right.trim_end().to_owned(),
        ] {
            assert_eq!(
                Difference::review_output(&left, &other, mode).changes.len(),
                2
            );
        }
        let large = "雪".repeat(2_000);
        let review = Difference::review_output(
            &format!("{first}{large}\u{200b}old\r\n"),
            &format!("{next}{large}\\u{{200b}}new\r\n"),
            mode,
        );
        assert!(review.changes[0].text.starts_with(first));
        assert!(review.changes[0].text.ends_with(r"\u{200b}old"));
        assert!(
            review.changes[1]
                .text
                .starts_with(r"12: 2026-11-01T10:42:00Z\t")
        );
        assert!(review.changes[1].text.ends_with(r"\\u{200b}new"));
        assert!(
            review
                .changes
                .iter()
                .all(|change| change.text.contains("earlier bytes omitted"))
        );
    }

    #[test]
    fn review_reveals_late_replacements_appends_and_changed_endings() {
        let long = "雪".repeat(8000);
        for (prefix, left, right) in [
            ("x".repeat(MAX_LINE_BYTES - 1), "日", "星"),
            (long.clone(), "was", "now"),
            (long.clone(), "", "added"),
        ] {
            let diff = Difference::review_output(
                &format!("same\r\n{prefix}{left}\r\n"),
                &format!("same\r\n{prefix}{right}\r\n"),
                ReviewMode::Exact,
            );
            for (row, suffix) in diff.changes.iter().zip([left, right]) {
                assert_eq!(row.line, 2);
                assert!(row.text.contains("earlier bytes omitted"));
                assert!(row.text.ends_with(suffix));
                assert_eq!(row.omitted_bytes, 0);
            }
            assert_eq!(diff.changes.len(), 2);
            assert_ne!(diff.changes[0].text, diff.changes[1].text);
        }
        let diff = Difference::review_output(&long, &format!("{long}\r\n"), ReviewMode::Exact);
        assert!(diff.changes[0].text.ends_with(" [no newline]"));
        assert!(diff.changes[1].text.ends_with('雪'));
    }

    #[test]
    fn aligned_output_keeps_both_samples_and_lends_unused_rows_to_the_other_side() {
        for (old, new, expected_old) in [(300, 300, 128), (300, 1, 255), (1, 300, 1)] {
            let result = Difference::build(
                &format!("shared\r\n{}end", "old\r\n".repeat(old)),
                &format!("shared\r\n{}end", "new\r\n".repeat(new)),
            );
            assert!(!result.unaligned && result.limited);
            assert_eq!(result.changes.len(), MAX_CHANGED_LINES);
            assert_eq!(result.changes[expected_old - 1].line, expected_old + 1);
            assert_eq!(result.changes[expected_old - 1].text, "old");
            assert_eq!(result.changes[expected_old].line, 2);
            assert_eq!(result.changes[expected_old].text, "new");
        }
    }

    #[test]
    fn shows_both_sources_when_the_changed_sections_exceed_the_alignment_budget() {
        let result = Difference::build(&"east\r\n".repeat(1100), &"west\r\n".repeat(1100));
        assert!(result.unaligned && result.limited);
        assert_eq!(result.changes.len(), MAX_CHANGED_LINES);
        assert_eq!(
            result.changes[MAX_CHANGED_LINES / 2 - 1].edit,
            Edit::Removed
        );
        assert_eq!(result.changes[MAX_CHANGED_LINES / 2].edit, Edit::Added);

        let result = Difference::build("", &"雪".repeat(MAX_LINE_BYTES));
        assert!(result.changes[0].text.ends_with("… [no newline]"));
    }

    #[test]
    fn export_includes_every_line_and_marks_an_unaligned_difference() {
        let before = "east\r\n".repeat(1100);
        let mut after = "west\r\n".repeat(1100);
        let final_line = "雪".repeat(MAX_LINE_BYTES);
        after.push_str(&final_line);
        after.push(' ');
        let mut bytes = Vec::new();
        write_changes(&mut bytes, &before, &after, "Identical.").unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("Line alignment limit reached."));
        assert_eq!(text.matches("Removed line ").count(), 1100);
        assert_eq!(text.matches("Added line ").count(), 1101);
        assert!(text.ends_with(&format!("Added line 1101 · {final_line}  [no newline]\r\n")));
    }

    #[test]
    fn export_reuses_line_alignment_and_preserves_source_whitespace() {
        let mut bytes = Vec::new();
        write_changes(
            &mut bytes,
            "old \r\ncommon\r\n",
            "new\ncommon\r\n",
            "Identical.",
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "Removed line 1 · old \r\nAdded line 1 · new [LF]\r\n"
        );
    }

    #[test]
    fn file_export_keeps_line_formats_and_changes_beyond_the_preview() {
        let identical = "shared\r\n";
        let base = format!("\u{feff}first \rsecond\r\n{identical}");
        let long_line = "雪".repeat(MAX_LINE_BYTES);
        let additions = "new\n".repeat(MAX_CHANGED_LINES + 1);
        let current = format!("first \nsecond\r{identical}{additions}{long_line}");
        let mut bytes = Vec::new();
        write_file_changes(&mut bytes, &base, &current).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("Removed line 1 · [UTF-8 BOM] first  [CR]\r\n"));
        assert!(text.contains("Removed line 2 · second [CRLF]\r\n"));
        assert!(text.contains("Added line 1 · first  [LF]\r\n"));
        assert!(text.contains("Added line 2 · second [CR]\r\n"));
        assert!(!text.contains(identical));
        assert_eq!(text.matches("Added line ").count(), MAX_CHANGED_LINES + 4);
        assert!(text.ends_with(&format!(
            "Added line {} · {long_line} [no newline]\r\n",
            MAX_CHANGED_LINES + 5
        )));
    }
}
