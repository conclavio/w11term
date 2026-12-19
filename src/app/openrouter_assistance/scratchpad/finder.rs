//! Local search in one expanded result or across all scratchpad edits.
//! Only the displayed preview can be attached. Only the explicit checked
//! results mode takes the result checkboxes into account.
use super::*;
use crate::input::AnalysisKey;
use sha2::{Digest, Sha256};
use std::borrow::Cow;

// Match the native editor's CR convention. One byte per line break also
// matches the LF-normalized evidence used for the provider request.
fn editor_text(text: &str) -> Cow<'_, str> {
    if text.contains('\n') {
        Cow::Owned(text.replace("\r\n", "\r").replace('\n', "\r"))
    } else {
        Cow::Borrowed(text)
    }
}

// Recompute at click time. Only the draft hash and results revision are
// captured by the button, never another copy of the selected text.
pub(super) struct Addition {
    pub(super) indices: Vec<usize>,
    pub(super) text: String,
    pub(super) target: [u8; 32],
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) ticket: Arc<()>,
    pub(super) revision: Arc<()>,
    input: ElementRef<TextBox>,
    search: search::Search,
    across: Option<Across>,
}

#[derive(Default)]
struct Across {
    rows: Vec<usize>,
    current: usize,
    checked: bool,
}

#[derive(Default)]
struct Preview {
    text: String,
    coverage: Vec<(Arc<()>, Vec<usize>)>,
    skipped: bool,
    limited: bool,
}

impl Preview {
    fn add(&mut self, entry: &results::Entry, quote: search::Quote) {
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        self.text.push_str(&quote.text);
        self.coverage.push((entry.ticket.clone(), quote.rows));
        self.skipped |= quote.skipped;
        self.limited |= quote.limited;
    }
}

// Bind Save to the rendered search without keeping a second copy of it.
// The draft can change the space available even when the search hasn't moved.
#[derive(Clone)]
pub struct SaveTarget {
    revision: Arc<()>,
    room: usize,
}

impl SaveTarget {
    pub(super) fn new(panel: &Panel, room: usize) -> Self {
        Self {
            revision: panel.revision.clone(),
            room,
        }
    }

    pub(super) fn snapshot(&self, page: &PageState, results: &Arc<()>) -> Option<save::Snapshot> {
        let pad = &page.scratchpad;
        let panel = pad.finder.as_ref()?;
        if pad.busy()
            || pad.removal().is_some()
            || !Arc::ptr_eq(&pad.revision, results)
            || !Arc::ptr_eq(&panel.revision, &self.revision)
            || page.excerpt_room() != self.room
            || panel.search.position().is_none()
        {
            return None;
        }
        let preview = panel.preview(pad, self.room).ok()?;
        Some(save::Snapshot::Excerpt(preview.text))
    }
}

impl State {
    pub(in crate::app::openrouter_assistance) fn search_number(&self) -> Option<u64> {
        self.finder.as_ref().map(|_| self.finder_number)
    }

    fn start_search(&mut self, across: bool) {
        self.original = None;
        // A close and reopen can leave both the page sequence and the
        // editor unchanged. Reject shortcuts queued for the earlier finder.
        self.finder_number += 1;
        self.finder = Some(Panel {
            across: across.then(Across::default),
            ..Default::default()
        });
    }

    pub(in crate::app::openrouter_assistance) fn focus_finder(
        &self,
        ctx: &mut ViewContext<TerminalApp>,
    ) {
        if let Some(panel) = &self.finder {
            let input = panel.input.clone();
            ctx.use_effect(
                "focus scratchpad search",
                Arc::as_ptr(&panel.ticket),
                move || {
                    let _ = input.request_focus();
                    None
                },
            );
        }
    }

    pub(super) fn open_result(&self) -> Option<(usize, &results::Entry)> {
        let current = self.editing.as_ref()?;
        self.results
            .entries
            .iter()
            .enumerate()
            .find(|(_, entry)| Arc::ptr_eq(&entry.ticket, current))
    }

    pub(super) fn refresh_search(&mut self) {
        if let Some(mut panel) = self.finder.take()
            && (panel.all_results() || self.open_result().is_some())
        {
            if panel.search.error().is_none() {
                panel.update(self, panel.search.query().to_owned());
            }
            panel.revision = Arc::new(());
            self.finder = Some(panel);
        }
    }
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn scratchpad_search_key(
        &mut self,
        key: AnalysisKey,
    ) {
        let Some(panel) = &self.scratchpad.finder else {
            return;
        };
        let edit = match key {
            AnalysisKey::Find => {
                let _ = panel.input.request_focus();
                return;
            }
            AnalysisKey::Close => Edit::CloseFind(panel.ticket.clone()),
            AnalysisKey::Next | AnalysisKey::Previous => {
                Edit::Step(panel.revision.clone(), key == AnalysisKey::Previous)
            }
        };
        self.find_scratchpad(edit);
    }

    fn excerpt_room(&self) -> usize {
        let used = match &self.attachment {
            Some(Attachment::Scratchpad { scratchpad }) if !scratchpad.is_empty() => {
                editor_text(scratchpad).len() + 2
            }
            _ => 0,
        };
        self.input_limit.bytes().saturating_sub(used)
    }

    // Bind the button to the editable attachment without retaining another
    // copy of sensitive text. Source revisions alone cannot detect redactions.
    fn addition_target(&self, quote: &str) -> Result<Option<[u8; 32]>, &'static str> {
        if self.redaction_pending() {
            return Err("Finish the pending redaction first.");
        }
        let limit = self.input_limit.bytes();
        match &self.attachment {
            None if self.can_attach_scratchpad() && quote.len() <= limit => Ok(None),
            None if self.can_attach_scratchpad() => {
                Err("Uncheck a result or raise the input limit to include these lines.")
            }
            Some(Attachment::Scratchpad { scratchpad })
                if self.scratchpad_context() && !self.edit_primary =>
            {
                let current = editor_text(scratchpad);
                if current.contains(editor_text(quote).as_ref()) {
                    return Err("Already attached");
                }
                let separator = if current.is_empty() { 0 } else { 2 };
                if current.len() + separator + quote.len() > limit {
                    return Err("Shorten the attachment or raise the input limit to add more.");
                }
                Ok(Some(Sha256::digest(scratchpad.as_bytes()).into()))
            }
            _ => Err("Finish the current attachment first."),
        }
    }

    fn attach_match(&mut self, revision: Arc<()>, results: Arc<()>, target: Option<[u8; 32]>) {
        let pad = &self.scratchpad;
        let Some(panel) = &pad.finder else { return };
        if !Arc::ptr_eq(&revision, &panel.revision) || !Arc::ptr_eq(&results, &pad.revision) {
            return;
        }
        let Ok(preview) = panel.preview(pad, self.excerpt_room()) else {
            return;
        };
        if self.addition_target(&preview.text) != Ok(target) {
            return;
        }
        let tickets = preview.coverage.iter().map(|(ticket, _)| ticket.clone());
        self.stage_addition(tickets, preview.text, panel.checked() || panel.has_more());
        for (ticket, rows) in preview.coverage {
            self.scratchpad.results.cover_lines(&ticket, rows);
        }
    }

    pub(super) fn result_addition(&self) -> Result<(String, [u8; 32]), &'static str> {
        let pad = &self.scratchpad;
        let (_, entry) = pad.open_result().ok_or("Open a result first.")?;
        if pad.finder.is_some() || !entry.can_append() {
            return Err("This result is already represented in the draft.");
        }
        if entry.text.trim().is_empty() {
            return Err("Enter text in this result before adding it.");
        }
        if context::input_bytes(&entry.text) > self.input_limit.bytes() {
            return Err("Shorten the result, raise the limit or find a smaller excerpt.");
        }
        let text = entry.full_text();
        let target = self
            .addition_target(&text)?
            .ok_or("Attach a result first.")?;
        Ok((text, target))
    }

    pub(super) fn append_result(&mut self, revision: Arc<()>, number: u64, target: [u8; 32]) {
        let pad = &self.scratchpad;
        if !Arc::ptr_eq(&pad.revision, &revision) || number != pad.editor_number {
            return;
        }
        let Ok((text, current)) = self.result_addition() else {
            return;
        };
        if current == target
            && let Some(ticket) = pad.editing.clone()
        {
            self.stage_addition([ticket], text, true);
        }
    }

    pub(super) fn selected_addition(&self) -> Result<Addition, String> {
        let pad = &self.scratchpad;
        if pad.finder.is_some() || pad.comparison.is_some() || pad.removal().is_some() {
            return Err("Finish the current scratchpad action first.".into());
        }
        let (indices, text) = pad.results.additions(self.input_limit.bytes())?;
        let target = self
            .addition_target(&text)?
            .ok_or("Attach a result first.")?;
        Ok(Addition {
            indices,
            text,
            target,
        })
    }

    pub(super) fn append_selected(&mut self, revision: Arc<()>, target: [u8; 32]) {
        let pad = &self.scratchpad;
        if !Arc::ptr_eq(&revision, &pad.revision) {
            return;
        }
        let Ok(addition) = self.selected_addition() else {
            return;
        };
        if addition.target != target {
            return;
        }
        let tickets: Vec<_> = addition
            .indices
            .into_iter()
            .map(|index| pad.results.entries[index].ticket.clone())
            .collect();
        self.stage_addition(tickets, addition.text, true);
    }

    fn stage_addition(
        &mut self,
        tickets: impl IntoIterator<Item = Arc<()>>,
        quote: String,
        keep_open: bool,
    ) {
        if let Some(Attachment::Scratchpad { scratchpad }) = &mut self.attachment {
            // Append to the user's current draft. Never rebuild a previous
            // excerpt from the original result after it has been edited.
            if let Cow::Owned(normalized) = editor_text(scratchpad) {
                *scratchpad = normalized;
            }
            if !scratchpad.is_empty() {
                scratchpad.push_str("\r\r");
            }
            scratchpad.push_str(&editor_text(&quote));
            self.sequence += 1;
            self.review = None;
            self.redaction = None;
            self.status = None;
        } else {
            self.stage_excerpt(Attachment::Scratchpad { scratchpad: quote });
        }
        self.addresses = Default::default();
        for ticket in tickets {
            self.scratchpad.results.stage_match(&ticket);
        }
        if keep_open {
            self.scratchpad.invalidate_results();
        } else {
            self.scratchpad.dismiss();
        }
    }

    pub(super) fn find_scratchpad(&mut self, edit: Edit) {
        if let Edit::AttachMatch(revision, results, target) = edit {
            self.attach_match(revision, results, target);
            return;
        }
        let pad = &mut self.scratchpad;
        if let Edit::FindAll(version) = edit {
            if Arc::ptr_eq(&pad.revision, &version)
                && pad.results.entries.len() > 1
                && pad.finder.is_none()
            {
                pad.start_search(true);
            }
            return;
        }
        if let Edit::Find(ticket, editor) = edit {
            if editor == pad.editor_number
                && let Some((_, entry)) = pad.open_result()
                && Arc::ptr_eq(&ticket, &entry.ticket)
                && pad.finder.is_none()
            {
                pad.start_search(false);
            }
            return;
        }
        let Some(mut panel) = pad.finder.take() else {
            return;
        };
        match edit {
            Edit::CloseFind(ticket) if Arc::ptr_eq(&ticket, &panel.ticket) => return,
            Edit::Query(ticket, text) if Arc::ptr_eq(&ticket, &panel.ticket) => {
                panel.update(pad, text);
                panel.revision = Arc::new(());
            }
            Edit::Step(revision, backwards)
                if Arc::ptr_eq(&revision, &panel.revision) && !panel.checked() =>
            {
                panel.step(pad, backwards);
                panel.revision = Arc::new(());
            }
            Edit::LastLines(revision, last)
                if Arc::ptr_eq(&revision, &panel.revision) && panel.search.set_last_lines(last) =>
            {
                panel.revision = Arc::new(());
            }
            Edit::ExcerptMode(revision, Some(index))
                if Arc::ptr_eq(&revision, &panel.revision) && panel.mode_index() != Some(index) =>
            {
                let checked = panel.all_results() && index == search::Excerpt::ALL.len();
                if let Some(mode) = search::Excerpt::ALL
                    .get(index)
                    .copied()
                    .or_else(|| checked.then_some(search::Excerpt::Matches))
                {
                    if let Some(across) = &mut panel.across {
                        across.checked = checked;
                    }
                    panel.search.mode = mode;
                    // An older button may refer to a wider, more sensitive excerpt.
                    panel.revision = Arc::new(());
                }
            }
            _ => {}
        }
        pad.finder = Some(panel);
    }
}

impl Panel {
    pub(super) fn all_results(&self) -> bool {
        self.across.is_some()
    }

    fn checked(&self) -> bool {
        self.across.as_ref().is_some_and(|a| a.checked)
    }

    fn mode_index(&self) -> Option<usize> {
        if self.checked() {
            Some(search::Excerpt::ALL.len())
        } else {
            search::Excerpt::ALL
                .iter()
                .position(|mode| *mode == self.search.mode)
        }
    }

    fn current<'a>(&self, pad: &'a State) -> Option<(usize, &'a results::Entry)> {
        let Some(across) = &self.across else {
            return pad.open_result();
        };
        let &row = across.rows.get(across.current)?;
        Some((row, pad.results.entries.get(row)?))
    }

    fn has_more(&self) -> bool {
        self.search.position().is_some_and(|(_, n)| n > 1)
            || self.across.as_ref().is_some_and(|a| a.rows.len() > 1)
    }

    fn update(&mut self, pad: &State, query: String) {
        if let Some(across) = &mut self.across {
            across.rows = self
                .search
                .across(pad.results.entries.iter().map(|e| e.text.as_str()), query);
            across.current = 0;
        } else if let Some((_, entry)) = pad.open_result() {
            self.search.update(&entry.text, query);
        }
    }

    fn step(&mut self, pad: &State, backwards: bool) {
        let Some((at, count)) = self.search.position() else {
            return;
        };
        if let Some(across) = &mut self.across
            && across.rows.len() > 1
            && if backwards { at == 1 } else { at == count }
        {
            let len = across.rows.len();
            across.current = (across.current + if backwards { len - 1 } else { 1 }) % len;
            if let Some((_, entry)) = self.current(pad) {
                self.search.enter(&entry.text, backwards);
            }
        } else if let Some((_, entry)) = self.current(pad) {
            self.search.next(&entry.text, backwards);
        }
    }

    pub(super) fn quote(
        &self,
        index: usize,
        entry: &results::Entry,
        room: usize,
    ) -> Result<search::Quote, &'static str> {
        let covered = entry
            .shared_lines()
            .ok_or("This result is already in the draft. Remove the attachment to start over.")?;
        let quote = self
            .search
            .quote(
                &entry.text,
                covered,
                room.saturating_sub(self.heading(index, entry).len()),
            )
            .ok_or("The matching line does not fit. Raise the limit or choose Line only.")?;
        if quote.rows.is_empty() {
            return Err("Already covered by this draft. Earlier edits are preserved.");
        }
        Ok(self.label(index, entry, quote))
    }

    fn label(
        &self,
        index: usize,
        entry: &results::Entry,
        mut quote: search::Quote,
    ) -> search::Quote {
        quote.text.insert_str(0, &self.heading(index, entry));
        quote
    }

    fn heading(&self, index: usize, entry: &results::Entry) -> String {
        let kind = if self.search.mode == search::Excerpt::Matches {
            "Matching lines"
        } else {
            "Excerpt"
        };
        let mut heading = format!("Scratchpad result {} · {kind}", index + 1);
        if entry.partial() {
            heading.push('\n');
            heading.push_str(progress::PARTIAL);
        }
        if entry.truncated {
            heading.push_str("\nCapture truncated");
        }
        heading.push('\n');
        heading
    }

    fn preview(&self, pad: &State, room: usize) -> Result<Preview, String> {
        let mut preview = Preview::default();
        if let Some(across) = self.across.as_ref().filter(|a| a.checked) {
            // The current occurrence can belong to an unchecked result. Use
            // only its search pattern, never its offsets or source text.
            let mut pending = Vec::new();
            for &index in &across.rows {
                let entry = pad.results.entries.get(index).ok_or("Result removed.")?;
                if !entry.included {
                    continue;
                }
                let Some(covered) = entry.shared_lines() else {
                    preview.skipped = true;
                    continue;
                };
                pending.push((index, entry, covered, self.heading(index, entry)));
            }
            // Reserve a fair share for each checked reading. Once a smaller
            // reading fits in full its spare space goes back to larger ones.
            // At most one pass per result, with the combined preview bounded.
            let mut remaining = room;
            let mut finished = Vec::new();
            while !pending.is_empty() {
                let count = pending.len();
                let share = remaining.saturating_sub((finished.len() + count - 1) * 2) / count;
                let mut retry = Vec::new();
                for (index, entry, covered, heading) in pending {
                    let quote = self.search.matches_for(
                        &entry.text,
                        covered,
                        share.saturating_sub(heading.len()),
                    );
                    match quote {
                        Some(quote) if quote.rows.is_empty() => preview.skipped = true,
                        Some(quote) if !quote.limited => {
                            remaining -= heading.len() + quote.text.len();
                            finished.push((index, entry, quote));
                        }
                        other => retry.push(((index, entry, covered, heading), other)),
                    }
                }
                if retry.len() == count {
                    for ((index, entry, _, _), quote) in retry {
                        let Some(quote) = quote else {
                            return Err(format!(
                                "Result {} needs more space. Raise the limit, uncheck a result or choose Line only.",
                                index + 1
                            ));
                        };
                        finished.push((index, entry, quote));
                    }
                    break;
                }
                pending = retry.into_iter().map(|(source, _)| source).collect();
            }
            finished.sort_by_key(|(index, _, _)| *index);
            for (index, entry, quote) in finished {
                preview.add(entry, self.label(index, entry, quote));
            }
            if preview.coverage.is_empty() {
                return Err(if preview.skipped {
                    "Already covered by this draft. Earlier edits are preserved."
                } else {
                    "No checked results match. Check a result or change your search."
                }
                .into());
            }
        } else {
            let (index, entry) = self.current(pad).ok_or("No matches")?;
            preview.add(entry, self.quote(index, entry, room)?);
        }
        Ok(preview)
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        page: &PageState,
        idle: bool,
        find_tag: String,
    ) -> (View, Option<SaveTarget>) {
        let pad = &page.scratchpad;
        let ticket = self.ticket.clone();
        let close = self.ticket.clone();
        let revision = self.revision.clone();
        let results = pad.revision.clone();
        let current = self.current(pad);
        let position = self.search.position();
        let mut status = match position {
            Some((at, count)) => format!("Match {at} of {count}"),
            None if self.search.query().is_empty() => {
                "Find a line to attach with nearby context.".into()
            }
            None => self.search.error().unwrap_or("No matches").into(),
        };
        if let Some(across) = &self.across {
            if across.checked && position.is_some() {
                status = "Checked results".into();
            } else if let Some((index, entry)) = current {
                let checked = if entry.included { "" } else { " · Unchecked" };
                status = format!(
                    "Result {}{checked} · {status} · {} of {} results matched",
                    index + 1,
                    across.rows.len(),
                    pad.results.entries.len()
                );
            } else if self.search.query().is_empty() {
                status = "Search all local results, including unchecked ones.".into();
            }
        }
        let mut limited = false;
        let room = if position.is_some() {
            page.excerpt_room()
        } else {
            0
        };
        let quote = position.and_then(|_| match self.preview(pad, room) {
            Ok(quote) => {
                if self.checked() {
                    status = format!(
                        "{} checked in preview · {} bytes",
                        quote.coverage.len(),
                        quote.text.len()
                    );
                }
                if quote.limited {
                    limited = true;
                    status.push_str(" · ");
                    status.push_str(self.search.omission());
                }
                if quote.skipped {
                    status.push_str(" · Previously included lines skipped");
                }
                Some(quote.text)
            }
            Err(reason) => {
                status.push_str(" · ");
                status.push_str(&reason);
                None
            }
        });
        let export = quote.as_ref().map(|_| SaveTarget::new(self, room));
        let action = quote
            .as_deref()
            .and_then(|text| match page.addition_target(text) {
                Ok(target) => Some(target),
                Err(reason) => {
                    status.push_str(" · ");
                    status.push_str(reason);
                    None
                }
            });
        let step = |name: &str, glyph: &str, backwards: bool| {
            let current = self.revision.clone();
            title_tools::button(name)
                .is_enabled(idle && !self.checked() && self.has_more())
                .on_click(ctx.callback(move |_| event(id, Edit::Step(current.clone(), backwards))))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        let view =
            StackPanel::new().spacing(6.0).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        TextBox::new()
                            .element_ref(&self.input)
                            .automation_id(find_tag)
                            .automation_name("Find in scratchpad output")
                            .placeholder_text(if self.all_results() {
                                "Find in all results"
                            } else {
                                "Find in this result"
                            })
                            .is_enabled(idle)
                            .text(self.search.query())
                            .on_text_changed(ctx.callback(move |value| {
                                event(id, Edit::Query(ticket.clone(), value))
                            })),
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .grid_column(1)
                            .children((
                                step("Previous scratchpad match", "\u{e70e}", true),
                                step("Next scratchpad match", "\u{e70d}", false),
                                title_tools::button("Close scratchpad search")
                                    .is_enabled(idle)
                                    .on_click(ctx.callback(move |_| {
                                        event(id, Edit::CloseFind(close.clone()))
                                    }))
                                    .content(FontIcon::new().glyph("\u{e8bb}"))
                                    .tooltip_with(title_tools::below("Close scratchpad search")),
                            )),
                    )),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        TextBlock::new()
                            .text(status)
                            .text_wrapping(TextWrapping::Wrap)
                            .vertical_alignment(VerticalAlignment::Center),
                        if position.is_some() {
                            let version = self.revision.clone();
                            let mut modes = search::Excerpt::ALL
                                .map(|mode| mode.label().to_owned())
                                .to_vec();
                            if self.all_results() {
                                modes.push("Matching lines in checked results".into());
                            }
                            ComboBox::new()
                                .grid_column(1)
                                .automation_name("Scratchpad excerpt")
                                .items_source(modes)
                                .selected_index(self.mode_index())
                                .is_enabled(idle)
                                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                    event(id, Edit::ExcerptMode(version.clone(), index))
                                }))
                                .tooltip_with(title_tools::below(
                                    "Choose which matching lines to preview before attaching.",
                                ))
                        } else {
                            View::empty()
                        },
                        if let Some(target) = action {
                            Button::new()
                                .grid_column(2)
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| {
                                    event(
                                        id,
                                        Edit::AttachMatch(
                                            revision.clone(),
                                            results.clone(),
                                            target,
                                        ),
                                    )
                                }))
                                .content(
                                    match (
                                        target.is_some(),
                                        self.search.mode == search::Excerpt::Matches,
                                    ) {
                                        (true, true) => "Add lines",
                                        (false, true) => "Attach lines",
                                        (true, false) => "Add match",
                                        (false, false) => "Attach match",
                                    },
                                )
                                .tooltip_with(title_tools::below(
                                    "Add only this preview to the follow-up. Keep existing edits.",
                                ))
                        } else {
                            View::empty()
                        },
                    )),
                if self.search.offer_last_lines(limited || quote.is_none()) {
                    let version = self.revision.clone();
                    CheckBox::new()
                        .is_enabled(idle)
                        .is_checked(self.search.last_lines)
                        .on_is_checked_changed(ctx.callback(move |value| {
                            event(id, Edit::LastLines(version.clone(), value))
                        }))
                        .content("Show last matching lines")
                } else {
                    View::empty()
                },
                quote.map_or_else(View::empty, |text| {
                    ScrollViewer::new()
                        .max_height(190.0)
                        .content(selectable_text(&text, "scratchpad-match-preview"))
                }),
            ));
        (view, export)
    }
}
