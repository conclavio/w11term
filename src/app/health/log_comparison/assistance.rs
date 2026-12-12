use super::{Browser, Capture, Group, Row, Scope};
use crate::app::openrouter_assistance::clip;
use std::fmt::Write as _;
use w11term::diagnostic_text::safe_text;

const MAX_REVIEW_ROWS: usize = 8;
const MAX_MESSAGE_BYTES: usize = 320;

impl Browser {
    pub(super) fn can_review(&self) -> bool {
        self.pending.is_none() && !self.page.rows.is_empty()
    }

    pub(super) fn review_evidence(&self) -> String {
        let page = &self.page;
        let sides = page.selection.sides();
        let selected = self
            .expanded
            .and_then(|entry| entry.index.checked_sub(page.first));
        let shown = page.rows.len().min(MAX_REVIEW_ROWS);
        let mut evidence = format!(
            "SSH log comparison\n{} · Rows {}–{} of {} matching rows · {shown} included\n",
            page.selection.group.label(),
            page.first + 1,
            page.first + page.rows.len(),
            page.table.len,
        );
        if !page.selection.filter.text.is_empty() {
            evidence.push_str("An applied message filter limits these results.\n");
        }
        if self.model.grouping.is_some() {
            evidence.push_str("Messages are grouped by the applied normalization rule.\n");
        }
        for (side, index) in ["Before", "After"].into_iter().zip(sides) {
            write_coverage(&mut evidence, side, &self.model.captures[index]);
        }
        evidence.push_str("\nMessages from the current page\n");
        let selected_row = selected.and_then(|index| page.rows.get(index).map(|row| (index, row)));
        let other_rows = page
            .rows
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != selected);
        for (index, row) in selected_row
            .into_iter()
            .chain(other_rows)
            .take(MAX_REVIEW_ROWS)
        {
            write_row(
                &mut evidence,
                row,
                sides,
                page.first + index + 1,
                selected == Some(index),
                page.selection.group == Group::Timing,
            );
        }
        evidence
    }
}

fn write_coverage(output: &mut String, side: &str, capture: &Capture) {
    let header = &capture.header;
    let scope = match header.scope {
        Scope::Recent => "Recent entries".into(),
        Scope::Retained => "Retained live entries".into(),
        Scope::SftpFile => "Saved remote file".into(),
        Scope::Range(range) => {
            let (start, end) = range.bounds();
            format!("{}-second window", (end - start).num_seconds())
        }
    };
    let _ = write!(
        output,
        "{side} · {scope} · {} lines compared · severity {}",
        capture.compared,
        header.severity.label(),
    );
    if capture.skipped > 0 {
        let _ = write!(output, " · {} long lines skipped", capture.skipped);
    }
    if header.dropped > 0 {
        let _ = write!(output, " · {} earlier lines dropped", header.dropped);
    }
    if header.shortened {
        let _ = write!(output, " · {}", header.shortened_label());
    }
    output.push('\n');
}

fn write_row(
    output: &mut String,
    row: &Row,
    [before, after]: [usize; 2],
    position: usize,
    selected: bool,
    timing: bool,
) {
    let [before_count, after_count] = [before, after].map(|side| row.occurrences.count[side]);
    let [before_line, after_line] = [before, after].map(|side| match row.occurrences.first[side] {
        0 => "—".into(),
        number => number.to_string(),
    });
    let change = row
        .change_label(before == 1)
        .unwrap_or("First-entry timing changed");
    let expanded = if selected { " · Expanded" } else { "" };
    let _ = writeln!(output, "Row {position} · {change}{expanded}");
    let _ = writeln!(
        output,
        "Before {before_count} · After {after_count} · First lines Before {before_line}, After {after_line}"
    );
    if timing && let Some(first) = row.occurrences.first_timing([before, after]) {
        let _ = writeln!(
            output,
            "Since window start · Before {} ms · After {} ms · Shift {:+} ms",
            first.before_ms,
            first.after_ms,
            first.delta_ms(),
        );
    }
    let _ = writeln!(output, "{}", quoted_message(&row.message));
}

fn quoted_message(message: &str) -> String {
    let mut safe = safe_text(clip(message, MAX_MESSAGE_BYTES));
    if safe.len() > MAX_MESSAGE_BYTES || message.len() > MAX_MESSAGE_BYTES {
        safe.truncate(safe.floor_char_boundary(MAX_MESSAGE_BYTES.min(safe.len())));
        safe.push('…');
    }
    format!("{safe:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_excerpts_are_single_line_and_clipped_on_utf8_boundaries() {
        let message = format!("warning\n\u{202e}{}", "é".repeat(250));
        let quoted = quoted_message(&message);
        assert!(quoted.starts_with("\"warning\\\\n\\\\u{202e}"));
        assert!(quoted.ends_with("…\""));
        assert_eq!(quoted.lines().count(), 1);
        assert!(!quoted.contains('\u{202e}'));
    }
}
