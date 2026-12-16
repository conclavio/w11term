//! Copy completed commands from one live shell into local evidence.
//! Never infer a runnable command from a terminal's reported text.
use super::*;
use std::{collections::VecDeque, sync::Weak};
use wezterm_term::CompletedCommand;

#[cfg(test)]
mod tests;

type Captures = VecDeque<Arc<CompletedCommand>>;
const MAX_ROWS: usize = 64;
const STALE: &str =
    "The shell or its command history changed. Reopen the picker to choose current output.";

pub enum Action {
    Open(Source, u64, usize, Arc<()>),
    Select(Arc<()>, usize, bool),
    IncludeLines(Arc<()>, bool),
    Add(Arc<()>, Vec<usize>, bool),
    Cancel(Arc<()>),
}

pub(super) struct Picker {
    ticket: Arc<()>,
    source: clipboard_paste::Origin,
    revision: Arc<()>,
    // Do not extend the lifetime of commands that have left history.
    rows: Vec<Weak<CompletedCommand>>,
    selected: Vec<usize>,
    include_lines: bool,
}

impl Picker {
    fn new(source: clipboard_paste::Origin, pad: &State, history: &Captures) -> Self {
        Self {
            ticket: Arc::new(()),
            source,
            revision: pad.revision.clone(),
            rows: history
                .iter()
                .rev()
                .take(MAX_ROWS)
                .map(Arc::downgrade)
                .collect(),
            selected: Vec::new(),
            include_lines: false,
        }
    }

    fn available(results: &results::Results, entry: &CompletedCommand) -> bool {
        command_history::can_analyze(entry) && !results.contains_capture(entry.id)
    }

    fn select(&mut self, results: &results::Results, index: usize, checked: bool) {
        if !checked {
            self.selected.retain(|&row| row != index);
        } else if self.selected.len() + results.entries.len() < results::MAX_CHECKS
            && !self.selected.contains(&index)
            && let Some(entry) = self.rows.get(index).and_then(Weak::upgrade)
            && Self::available(results, &entry)
        {
            self.selected.push(index);
        }
    }

    fn collect(
        &self,
        pad: &State,
        origin: clipboard_paste::Origin,
        history: &Captures,
        limit: usize,
    ) -> Result<Vec<results::Entry>, &'static str> {
        if origin != self.source
            || !Arc::ptr_eq(&pad.revision, &self.revision)
            || pad
                .origin
                .is_some_and(|source| source != (origin.pane, origin.connection))
            || self.selected.is_empty()
            || self.selected.len() + pad.results.entries.len() > results::MAX_CHECKS
        {
            return Err(STALE);
        }
        let mut prepared = Vec::with_capacity(self.selected.len());
        // Display newest first. Collect in shell order, even when checks were
        // selected out of order or later commands arrived during selection.
        for (i, row) in self.rows.iter().enumerate().rev() {
            if !self.selected.contains(&i) {
                continue;
            }
            let entry = row.upgrade().ok_or(STALE)?;
            if !history.iter().any(|current| Arc::ptr_eq(current, &entry))
                || !Self::available(&pad.results, &entry)
            {
                return Err(STALE);
            }
            prepared.push(results::Entry::capture(&entry, self.include_lines, limit)?);
        }
        if prepared.len() != self.selected.len() {
            return Err(STALE);
        }
        Ok(prepared)
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        results: &results::Results,
    ) -> View {
        let count = self.selected.len();
        let capacity = results::MAX_CHECKS - results.entries.len();
        let rows = self.rows.iter().enumerate().map(|(index, row)| {
            let checked = self.selected.contains(&index);
            let ticket = self.ticket.clone();
            let entry = row.upgrade();
            let label = if let Some(c) = &entry {
                let status = if results.contains_capture(c.id) {
                    "Already in scratchpad".to_owned()
                } else if !command_history::can_analyze(c) {
                    "No captured output".to_owned()
                } else {
                    command_history::command_status(c)
                };
                let name = c
                    .command
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|text| approval_text_preview(text, 100))
                    .unwrap_or_else(|| format!("Command {}", c.id));
                format!("{name} · {status}")
            } else {
                "No longer in history".to_owned()
            };
            KeyedView::new(
                index,
                CheckBox::new()
                    .automation_name(format!("Collect shell command {}", index + 1))
                    .is_checked(checked)
                    .is_enabled(
                        checked
                            || count < capacity
                                && entry.is_some_and(|c| Self::available(results, &c)),
                    )
                    .on_is_checked_changed(ctx.callback(move |checked| {
                        event(
                            id,
                            Edit::History(Action::Select(ticket.clone(), index, checked)),
                        )
                    }))
                    .content(
                        TextBlock::new()
                            .text(label)
                            .text_wrapping(TextWrapping::Wrap),
                    ),
            )
        });
        let cancel = self.ticket.clone();
        let include = self.ticket.clone();
        let add = self.ticket.clone();
        let selected = self.selected.clone();
        let lines = self.include_lines;
        StackPanel::new().spacing(5.0).children((
            TextBlock::new().font_weight(FontWeight::SEMI_BOLD)
                .text(format!("Shell output · Pane {} · {count} of {capacity} selected", self.source.pane)),
            TextBlock::new().font_size(12.0).text_wrapping(TextWrapping::Wrap)
                .text("Newest first. Copies output and exit status into editable local results. Nothing runs or sends."),
            ScrollViewer::new().max_height(134.0).content(StackPanel::new().keyed_children(rows)),
            StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                CheckBox::new().is_checked(lines)
                    .on_is_checked_changed(ctx.callback(move |checked| event(id, Edit::History(Action::IncludeLines(include.clone(), checked)))))
                    .content("Include command lines")
                    .tooltip_with(title_tools::below("Include recorded arguments when available. Check for secrets before sharing.")),
                Button::new().on_click(ctx.callback(move |_| event(id, Edit::History(Action::Cancel(cancel.clone()))))).content("Cancel"),
                Button::new().is_enabled(count > 0)
                    .on_click(ctx.callback(move |_| event(id, Edit::History(Action::Add(add.clone(), selected.clone(), lines)))))
                    .content("Add to scratchpad"),
            )),
        ))
    }
}

impl TerminalApp {
    pub(super) fn history_action(&mut self, id: TabId, action: Action) {
        let source = self.openrouter_page(id).and_then(|p| p.check_source());
        let live = source.and_then(|s| {
            let (_, tab) = self.suggestion_source(Some(s))?;
            if tab.read_only.get() {
                return None;
            }
            self.analysis_source(s.0, s.1)
        });
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        if let Action::Open(expected, seq, turns, version) = action {
            if !page.conversation_visible()
                || page.redaction_pending()
                || source != Some(expected)
                || seq != page.sequence
                || turns != page.turns.len()
                || !Arc::ptr_eq(&version, &page.scratchpad.revision)
            {
                return;
            }
            let pad = &mut page.scratchpad;
            pad.activity = None;
            let Some((origin, frame)) = live else {
                return pad.fail(STALE.into());
            };
            if pad.origin.is_some_and(|old| old != expected) {
                return pad.fail(
                    "Clear the scratchpad before collecting from a different SSH connection."
                        .into(),
                );
            }
            if pad.results.is_full() {
                return pad.fail(
                    "The scratchpad holds 12 results. Remove one before collecting more.".into(),
                );
            }
            if frame.command_history.is_empty() {
                return pad.fail("No completed commands. Enable OSC 133 shell integration and run a command in the source pane.".into());
            }
            page.review = None;
            pad.dismiss();
            pad.history = Some(Picker::new(origin, pad, &frame.command_history));
            return;
        }
        let pad = &mut page.scratchpad;
        let Some(picker) = &mut pad.history else {
            return;
        };
        match action {
            Action::Select(ticket, index, checked) if Arc::ptr_eq(&ticket, &picker.ticket) => {
                picker.select(&pad.results, index, checked);
            }
            Action::IncludeLines(ticket, checked) if Arc::ptr_eq(&ticket, &picker.ticket) => {
                picker.include_lines = checked;
            }
            Action::Cancel(ticket) if Arc::ptr_eq(&ticket, &picker.ticket) => pad.dismiss(),
            Action::Add(ticket, selected, lines)
                if Arc::ptr_eq(&ticket, &picker.ticket)
                    && !selected.is_empty()
                    && selected == picker.selected
                    && picker.include_lines == lines =>
            {
                let picker = pad.history.take().unwrap();
                let Some((origin, frame)) = live else {
                    return pad.fail(STALE.into());
                };
                let prepared = match picker.collect(
                    pad,
                    origin,
                    &frame.command_history,
                    page.input_limit.bytes(),
                ) {
                    Ok(prepared) => prepared,
                    Err(message) => return pad.fail(message.into()),
                };
                let ticket = prepared[0].ticket.clone();
                let count = prepared.len();
                pad.results.entries.extend(prepared);
                pad.origin = source;
                pad.invalidate_results();
                pad.notice = Some(Notice {
                    message: format!(
                        "Added {count} {} from shell history. Check for sensitive text before including.",
                        if count == 1 { "result" } else { "results" }
                    ),
                    ticket,
                    anchor: Some(ElementRef::new()),
                });
            }
            _ => {}
        }
    }
}
