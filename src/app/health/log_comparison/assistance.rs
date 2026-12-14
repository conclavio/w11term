use super::{
    Browser, Capture, Comparison, ComponentContext, EntryTarget, Group, Row, Scope, State,
    TerminalApp, inventory, saved,
};
use crate::app::openrouter_assistance::{clip, log_comparison::Selection};
use std::fmt::Write as _;
use std::sync::{Arc, Weak};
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
                Some(page.first + index + 1),
                self.expanded
                    .filter(|_| selected == Some(index))
                    .map(|row| row.last),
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
    position: Option<usize>,
    selected_last: Option<bool>,
    timing: bool,
) {
    let [before_count, after_count] = [before, after].map(|side| row.occurrences.count[side]);
    let change = row
        .change_label(before == 1)
        .unwrap_or("First-entry timing changed");
    let expanded = match selected_last {
        None => "",
        Some(false) => " · Expanded · First occurrence selected",
        Some(true) => " · Expanded · Last occurrence selected",
    };
    if let Some(position) = position {
        let _ = write!(output, "Row {position} · ");
    }
    let _ = writeln!(output, "{change}{expanded}");
    let _ = write!(output, "Before {before_count} · After {after_count} · ");
    write_lines(output, row, [before, after], false);
    if before_count > 1 || after_count > 1 {
        write_lines(output, row, [before, after], true);
    }
    if timing && let Some(first) = row.occurrences.first_timing([before, after]) {
        let _ = writeln!(
            output,
            "First entry since window start · Before {} ms · After {} ms · Shift {:+} ms",
            first.before_ms,
            first.after_ms,
            first.delta_ms(),
        );
    }
    let _ = writeln!(output, "{}", quoted_message(&row.message));
}

fn write_lines(output: &mut String, row: &Row, sides: [usize; 2], last: bool) {
    let numbers = if last {
        row.occurrences.last
    } else {
        row.occurrences.first
    };
    let [before, after] = sides.map(|side| match numbers[side] {
        0 => "—".into(),
        number => number.to_string(),
    });
    let label = if last { "Last" } else { "First" };
    let _ = write!(output, "{label} lines Before {before}, After {after} ·");
    for (name, side) in ["before", "after"].into_iter().zip(sides) {
        let line = numbers[side];
        if line > 0 && (!last || line != row.occurrences.first[side]) {
            let _ = write!(output, " [{name}:{line}]");
        }
    }
    output.push('\n');
}

fn quoted_message(message: &str) -> String {
    let mut safe = safe_text(clip(message, MAX_MESSAGE_BYTES));
    if safe.len() > MAX_MESSAGE_BYTES || message.len() > MAX_MESSAGE_BYTES {
        safe.truncate(safe.floor_char_boundary(MAX_MESSAGE_BYTES.min(safe.len())));
        safe.push('…');
    }
    format!("{safe:?}")
}

impl TerminalApp {
    fn reviewed_log_browser(&self, model: &Weak<Comparison>) -> Option<&Browser> {
        let saved::ViewState::LogComparison(State::Ready(browser)) = self.health.saved.as_ref()?
        else {
            return None;
        };
        (self.health.open
            && browser.pending.is_none()
            && Weak::ptr_eq(model, &Arc::downgrade(&browser.model)))
        .then_some(browser)
    }

    fn selected_review_row(&self, model: &Weak<Comparison>) -> Option<(&Browser, &Row, bool)> {
        let browser = self.reviewed_log_browser(model)?;
        let expanded = browser.expanded?;
        let row = browser
            .page
            .rows
            .get(expanded.index.checked_sub(browser.page.first)?)?;
        Some((browser, row, expanded.last))
    }

    pub(in crate::app) fn selected_log_change(
        &self,
        model: &Weak<Comparison>,
        sides: [usize; 2],
    ) -> Option<Selection> {
        let (browser, row, last) = self.selected_review_row(model)?;
        Some(Selection {
            first: sides.map(|side| row.occurrences.first[side]),
            last,
            timing: browser.page.selection.group == Group::Timing,
        })
    }

    pub(in crate::app) fn expanded_log_evidence(
        &self,
        model: &Weak<Comparison>,
        sides: [usize; 2],
    ) -> Option<String> {
        let (browser, row, last) = self.selected_review_row(model)?;
        let mut text = String::from("SSH log comparison · Additional message\n");
        if browser.model.grouping.is_some() {
            text.push_str("Messages are grouped by the applied normalization rule.\n");
        }
        write_row(
            &mut text,
            row,
            sides,
            None,
            Some(last),
            browser.page.selection.group == Group::Timing,
        );
        Some(text)
    }

    pub(in crate::app) fn has_reviewed_logs(&self, model: &Weak<Comparison>) -> bool {
        self.reviewed_log_browser(model).is_some()
    }

    pub(in crate::app) fn open_reviewed_log(
        &mut self,
        model: &Weak<Comparison>,
        side: usize,
        line: usize,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(browser) = self.reviewed_log_browser(model) else {
            return;
        };
        let Some(mut entry) = browser.entry(&browser.visit, EntryTarget::Complete, side) else {
            return;
        };
        entry.number = Some(line);
        // Preserve occurrence navigation when this message is still on the
        // loaded page. An intervening page or filter change never redirects a link.
        if let Some(row) =
            browser.page.rows.iter().find(|row| {
                row.occurrences.first[side] == line || row.occurrences.last[side] == line
            })
        {
            entry.occurrence = inventory::saved_log::Position::new(
                row,
                side,
                entry.header.dropped,
                browser.model.grouping.as_deref(),
                row.occurrences.first[side] != line,
            );
        }
        if let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
            self.health.saved.take()
        {
            self.inspect_saved_health_log(browser, entry, ctx);
        }
    }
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
