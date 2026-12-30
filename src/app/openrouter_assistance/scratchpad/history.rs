//! Copy completed commands from one live shell into local evidence.
//! Never infer a runnable command from a terminal's reported text.
use super::*;
use std::{collections::VecDeque, sync::Weak};
use w11term::search::query::Query;
use wezterm_term::CompletedCommand;

#[cfg(test)]
mod tests;

type Captures = VecDeque<Arc<CompletedCommand>>;
const MAX_ROWS: usize = 64;
const STALE: &str =
    "The shell or its command history changed. Reopen the picker to choose current output.";

pub enum Action {
    Open(Source, u64, usize, Arc<()>),
    Search(Arc<()>, String),
    Failed(Arc<()>, bool),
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
    query: String,
    failed_only: bool,
    visible_ticket: Arc<()>,
    selected: Vec<usize>,
    pinned: Vec<usize>,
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
            query: String::new(),
            failed_only: false,
            visible_ticket: Arc::new(()),
            selected: Vec::new(),
            pinned: Vec::new(),
            include_lines: false,
        }
    }

    fn preselect(&mut self, results: &results::Results, capture: &Weak<CompletedCommand>) -> bool {
        let Some(index) = self.rows.iter().position(|row| row.ptr_eq(capture)) else {
            return false;
        };
        if self.pinned.contains(&index) || self.pinned.len() == 2 {
            return false;
        }
        self.select(results, index, true);
        if !self.selected.contains(&index)
            && !capture
                .upgrade()
                .is_some_and(|entry| results.contains_capture(entry.id))
        {
            return false;
        }
        self.pinned.push(index);
        true
    }

    // Changing the selection turns this back into a normal import. A result
    // already in the pad stays disabled and contributes only its edited text.
    fn comparison_ids(&self, results: &results::Results) -> Option<[u64; 2]> {
        let &[before, after] = self.pinned.as_slice() else {
            return None;
        };
        if self.selected.iter().any(|i| !self.pinned.contains(i)) {
            return None;
        }
        let id = |index: usize| {
            let entry = self.rows[index].upgrade()?;
            (self.selected.contains(&index) || results.contains_capture(entry.id))
                .then_some(entry.id)
        };
        Some([id(before)?, id(after)?])
    }

    fn display_rows(&self) -> Vec<usize> {
        let mut rows = self.matches();
        // Move only the visual row. Keep selection and collection in the
        // original index space, even for identically named commands.
        for index in self.pinned.iter().rev() {
            if let Some(i) = rows.iter().position(|row| row == index) {
                rows[..=i].rotate_right(1);
            }
        }
        rows
    }

    fn available(results: &results::Results, entry: &CompletedCommand) -> bool {
        command_history::can_analyze(entry) && !results.contains_capture(entry.id)
    }

    fn filter(&mut self, query: String, failed_only: bool) {
        if self.query != query || self.failed_only != failed_only {
            self.query = query;
            self.failed_only = failed_only;
            self.visible_ticket = Arc::new(());
        }
    }

    fn matches(&self) -> Vec<usize> {
        let query = Query::names_and_details(&self.query);
        if query.is_empty() && !self.failed_only {
            return (0..self.rows.len()).collect();
        }
        // Keep shell order and original indices across filters. Never search
        // megabytes of captured output on the UI thread.
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let entry = row.upgrade()?;
                if self.failed_only && entry.exit_code.unwrap_or(0) == 0 {
                    return None;
                }
                if !query.is_empty() {
                    let status = command_history::command_status(&entry);
                    query.rank_text_fields(
                        [
                            (entry.command.as_deref().unwrap_or(""), true),
                            (status.as_str(), false),
                        ]
                        .into_iter(),
                    )?;
                }
                Some(index)
            })
            .collect()
    }

    fn select_visible(
        &mut self,
        results: &results::Results,
        ticket: &Arc<()>,
        index: usize,
        checked: bool,
    ) {
        if Arc::ptr_eq(ticket, &self.visible_ticket) && self.matches().contains(&index) {
            self.select(results, index, checked);
        }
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
        let visible = self.display_rows();
        let hidden = self
            .selected
            .iter()
            .filter(|index| !visible.contains(index))
            .count();
        let mut title = format!(
            "Shell output · Pane {} · {count} of {capacity} selected",
            self.source.pane
        );
        if hidden > 0 {
            title.push_str(&format!(" · {hidden} hidden"));
        }
        let empty = visible.is_empty();
        let rows = visible.into_iter().map(|index| {
            let checked = self.selected.contains(&index);
            let ticket = self.visible_ticket.clone();
            let entry = self.rows[index].upgrade();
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
            let label = match self.pinned.as_slice() {
                [before, _] if *before == index => format!("Reference · {label}"),
                [_, after] if *after == index => format!("Selected · {label}"),
                _ => label,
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
        let search = self.ticket.clone();
        let failed = self.ticket.clone();
        let include = self.ticket.clone();
        let add = self.ticket.clone();
        let selected = self.selected.clone();
        let lines = self.include_lines;
        StackPanel::new().spacing(5.0).children((
            TextBlock::new().font_weight(FontWeight::SEMI_BOLD).text(title),
            TextBlock::new().font_size(12.0).text_wrapping(TextWrapping::Wrap)
                .text(match self.pinned.len() {
                    2 => "Keep the pair to compare local edits, or change the selection to collect other results. Nothing runs or sends.",
                    1 => "Selected history entry first. Review output and exit status. Nothing runs or sends.",
                    _ => "Newest first. Copies output and exit status into editable local results. Nothing runs or sends."
                }),
            Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(8.0).children((
                TextBox::new().automation_name("Search shell commands")
                    .placeholder_text("Search commands and exit status")
                    .text(&self.query)
                    .on_text_changed(ctx.callback(move |text| event(id, Edit::History(Action::Search(search.clone(), text))))),
                CheckBox::new().grid_column(1).is_checked(self.failed_only)
                    .on_is_checked_changed(ctx.callback(move |checked| event(id, Edit::History(Action::Failed(failed.clone(), checked)))))
                    .content("Failed only"),
            )),
            if empty {
                TextBlock::new().text("No matching shell commands").into()
            } else {
                ScrollViewer::new().max_height(116.0).content(StackPanel::new().keyed_children(rows))
            },
            StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                CheckBox::new().is_checked(lines)
                    .on_is_checked_changed(ctx.callback(move |checked| event(id, Edit::History(Action::IncludeLines(include.clone(), checked)))))
                    .content("Include command lines")
                    .tooltip_with(title_tools::below("Include recorded arguments when available. Check for secrets before sharing.")),
                Button::new().on_click(ctx.callback(move |_| event(id, Edit::History(Action::Cancel(cancel.clone()))))).content("Cancel"),
                Button::new().is_enabled(count > 0)
                    .on_click(ctx.callback(move |_| event(id, Edit::History(Action::Add(add.clone(), selected.clone(), lines)))))
                    .content(if self.comparison_ids(results).is_some() { "Add and compare" } else { "Add to scratchpad" }),
            )),
        ))
    }
}

fn same_result(expected: Option<&Arc<()>>, actual: Option<&Arc<()>>) -> bool {
    match (expected, actual) {
        (Some(before), Some(now)) => Arc::ptr_eq(before, now),
        (None, None) => true,
        _ => false,
    }
}

impl State {
    fn compare_shell_pair(&mut self, ids: [u64; 2]) {
        // Use the explicit reference order even if the baseline ran later.
        // Reading the edits directly leaves all inclusion checkboxes intact.
        if let Some(pair) = self.results.capture_pair(ids) {
            self.comparison = Some(comparison::Preview::build(vec![pair]));
        } else {
            self.fail(STALE.into());
        }
    }
}

impl TerminalApp {
    pub(in crate::app) fn collected_shell_result(
        &self,
        source: Source,
        command: u64,
    ) -> Option<Arc<()>> {
        let Page::OpenRouter(page) = &self.tabs.get(self.scratchpad_tab(source)?)?.page else {
            return None;
        };
        let pad = &page.scratchpad;
        if pad.origin != Some(source) {
            return None;
        }
        pad.results.capture_ticket(command).cloned()
    }

    pub(in crate::app) fn collect_from_command_history(
        &mut self,
        return_to: TabId,
        origin: clipboard_paste::Origin,
        captures: &[command_history::ScratchpadCapture],
        ctx: &ComponentContext<Self>,
    ) -> Result<(), &'static str> {
        let source = (origin.pane, origin.connection);
        let (_, frame) = self
            .analysis_source(source.0, source.1)
            .filter(|(current, _)| *current == origin)
            .ok_or(STALE)?;
        if self.incoming.is_some()
            || self.outgoing.is_some()
            || !self.can_start_analysis()
            || !self.can_open_ssh_scratchpad(origin)
        {
            return Err("Finish the current review or check the source SSH pane.");
        }
        // A queued View cannot import a fresh copy after removal, and a
        // queued Collect cannot open an entry the user hasn't seen.
        let mut missing = 0;
        let mut ids = Vec::with_capacity(captures.len());
        for capture in captures {
            let entry = capture.entry.upgrade().ok_or(STALE)?;
            if ids.contains(&entry.id)
                || !command_history::can_analyze(&entry)
                || !frame
                    .command_history
                    .iter()
                    .rev()
                    .take(MAX_ROWS)
                    .any(|row| Arc::ptr_eq(row, &entry))
            {
                return Err(STALE);
            }
            ids.push(entry.id);
            let actual = self.collected_shell_result(source, entry.id);
            if !same_result(capture.existing.as_ref(), actual.as_ref()) {
                return Err("The scratchpad changed. Choose the command again.");
            }
            missing += usize::from(actual.is_none());
        }
        let current = self.scratchpad_tab(source);
        if let Some(id) = current {
            let page = self.openrouter_page(id).ok_or(STALE)?;
            if let Some(problem) = page.scratchpad_review_problem(source) {
                return Err(problem);
            }
            if page.scratchpad.results.entries.len() + missing > results::MAX_CHECKS {
                return Err("Make room for the selected output in the SSH scratchpad.");
            }
        }
        let id = self.focus_scratchpad(source, current, ctx).ok_or(STALE)?;
        let page = self.openrouter_page(id).ok_or(STALE)?;
        page.source_tab = Some(return_to);
        let pad = &mut page.scratchpad;
        pad.dismiss();
        if missing == 0
            && let [before, after] = ids.as_slice()
        {
            pad.compare_shell_pair([*before, *after]);
            return Ok(());
        }
        if let [single] = captures
            && let Some(ticket) = single.existing.clone()
        {
            pad.notice = Some(Notice {
                message: "Showing the existing local result. Your edits are preserved.".into(),
                ticket: ticket.clone(),
                anchor: Some(ElementRef::new()),
            });
            // Let Reactor bind the row after switching tabs. ViewResult checks
            // the active tab and notice ticket before expanding or scrolling.
            ctx.sender().send(event(id, Edit::ViewResult(ticket)));
            return Ok(());
        }
        let mut picker = Picker::new(origin, pad, &frame.command_history);
        if captures
            .iter()
            .all(|capture| picker.preselect(&pad.results, &capture.entry))
        {
            pad.history = Some(picker);
        } else {
            pad.fail(STALE.into());
        }
        Ok(())
    }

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
            Action::Search(ticket, text) if Arc::ptr_eq(&ticket, &picker.ticket) => {
                picker.filter(text, picker.failed_only);
            }
            Action::Failed(ticket, checked) if Arc::ptr_eq(&ticket, &picker.ticket) => {
                picker.filter(picker.query.clone(), checked);
            }
            Action::Select(ticket, index, checked) => {
                picker.select_visible(&pad.results, &ticket, index, checked);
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
                let comparison = picker.comparison_ids(&pad.results);
                let ticket = prepared[0].ticket.clone();
                let count = prepared.len();
                pad.results.entries.extend(prepared);
                pad.origin = source;
                pad.invalidate_results();
                if let Some(ids) = comparison {
                    pad.compare_shell_pair(ids);
                    return;
                }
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
