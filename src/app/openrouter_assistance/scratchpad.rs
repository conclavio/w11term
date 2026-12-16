//! Run a user-reviewed check on the same SSH connection as the evidence.
//! A conversation owns its local results. Only a staged copy can reach a model.
use super::*;
use w11term::{
    diagnostic_text::{approval_multiline_text, ssh_endpoint},
    ssh::{ReviewedCheck, TriageTarget},
};

mod comparison;
mod finder;
mod progress;
mod results;
mod search;
#[cfg(test)]
mod tests;
mod view;

type Source = (u64, u64);

#[derive(Default)]
pub(super) struct State {
    // Recorded by a live capture, never derived from a report on disk.
    pub(super) triage: Option<Source>,
    origin: Option<Source>,
    results: results::Results,
    draft: Option<Draft>,
    running: Option<progress::Running>,
    notice: Option<Notice>,
    revision: Arc<()>,
    summary: std::cell::RefCell<Option<Summary>>,
    editing: Option<Arc<()>>,
    editor_number: u64,
    finder: Option<finder::Panel>,
    comparison: Option<comparison::Preview>,
}

struct Notice {
    message: String,
    // A successful notice shares the entry ticket. An error never points at
    // an older result, even if that result is still the last item.
    ticket: Arc<()>,
    anchor: Option<ElementRef<Grid>>,
}

// Only cache the size/status, never a second copy of potentially sensitive output.
struct Summary {
    revision: Arc<()>,
    limit: usize,
    caption: String,
    excerpt: Option<bool>,
}

struct Draft {
    ticket: Arc<()>,
    target: Destination,
    command: Arc<str>,
}

#[derive(PartialEq, Eq)]
struct Destination {
    source: Source,
    tab: TabId,
    group: TabId,
    label: String,
    fingerprint: String,
}

pub struct Completed {
    source: Source,
    command: Arc<str>,
    check: ReviewedCheck,
}

pub enum Edit {
    Review(Arc<str>),
    Recheck(Arc<()>, u64, Arc<()>),
    Custom {
        source: Source,
        sequence: u64,
        turns: usize,
    },
    Command(Arc<()>, String),
    Run(Arc<()>, Arc<str>),
    Cancel(Arc<()>),
    Stop(Arc<()>),
    Keep(Arc<()>),
    Tick(Arc<()>),
    Dismiss(Arc<()>),
    ViewResult(Arc<()>),
    Expand(Arc<()>),
    Find(Arc<()>, u64),
    Query(Arc<()>, String),
    Step(Arc<()>, bool),
    CloseFind(Arc<()>),
    AttachMatch(Arc<()>, Arc<()>),
    Compare(Arc<()>),
    CloseComparison(Arc<()>),
    AttachChanges(Arc<()>),
    Text(Arc<()>, u64, String),
    Select(Arc<()>, bool),
    Remove(Arc<()>),
    Clear(Arc<()>),
    Include(Arc<()>, bool),
}

fn event(id: TabId, edit: Edit) -> Message {
    message(Action::Scratchpad(id, edit))
}

pub(super) fn eligible(language: Option<&str>, code: &str) -> bool {
    language.is_some_and(|lang| {
        ["bash", "sh", "shell", "zsh"]
            .iter()
            .any(|s| lang.eq_ignore_ascii_case(s))
    }) && ReviewedCheck::validate(code).is_ok()
}

pub(super) fn run_button(id: TabId, ctx: &ViewContext<TerminalApp>, code: Arc<str>) -> View {
    title_tools::button("Run in scratchpad")
        .on_click(ctx.callback(move |_| event(id, Edit::Review(code.clone()))))
        .content(FontIcon::new().glyph("\u{e768}"))
        .tooltip_with(title_tools::below("Review and run in scratchpad"))
}

impl State {
    fn summary(&self, limit: usize) -> (String, Option<bool>) {
        if let Some(summary) = self.summary.borrow().as_ref()
            && Arc::ptr_eq(&summary.revision, &self.revision)
            && summary.limit == limit
        {
            return (summary.caption.clone(), summary.excerpt);
        }
        let (caption, excerpt) = match self.results.combined(limit) {
            Ok(text) => (
                format!("{} bytes selected · {} KiB limit", text.len(), limit / 1024),
                Some(false),
            ),
            Err(reason) => (reason, self.results.excerpt(limit).ok().map(|_| true)),
        };
        self.summary.replace(Some(Summary {
            revision: self.revision.clone(),
            limit,
            caption: caption.clone(),
            excerpt,
        }));
        (caption, excerpt)
    }

    pub(super) fn changed_limit(&mut self) {
        self.revision = Arc::new(());
        if let Some(draft) = self.draft.as_mut() {
            draft.ticket = Arc::new(());
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.running.is_some() || self.draft.is_some()
    }

    pub(super) fn finish_attachment(&mut self, sent: bool) {
        if self.results.finish_selection(sent) {
            self.invalidate_results();
        }
    }

    fn invalidate_results(&mut self) {
        self.comparison = None;
        self.revision = Arc::new(());
    }

    pub(super) fn dismiss(&mut self) {
        self.draft = None;
        self.notice = None;
        self.finder = None;
        // A restored analysis can reopen the same entry in a new native editor.
        self.editor_number += 1;
        self.invalidate_results();
    }

    pub(super) fn branch(&self) -> Self {
        Self {
            triage: self.triage,
            ..Self::default()
        }
    }

    pub(super) fn fail(&mut self, reason: String) {
        self.running = None;
        self.draft = None;
        self.notice = Some(Notice {
            message: reason,
            ticket: Arc::new(()),
            anchor: None,
        });
    }

    pub(super) fn finish(&mut self, done: Completed) {
        let keeping = self.keeping();
        self.running = None;
        let partial = done.check.partial;
        if partial && !keeping {
            return self.fail("Unrequested partial output discarded.".into());
        }
        let summary = progress::completed(&done.check);
        if let Err(problem) = self.results.push(&done.command, done.check) {
            return self.fail(problem);
        }
        self.origin = Some(done.source);
        self.invalidate_results();
        let n = self.results.entries.len();
        let detail = if partial {
            "Unchecked · The command may still be running."
        } else if keeping {
            "Finished before collection stopped · Added to scratchpad"
        } else {
            "Added to scratchpad"
        };
        self.notice = Some(Notice {
            message: format!("Check {n} · {summary} · {detail}"),
            ticket: self.results.entries[n - 1].ticket.clone(),
            anchor: Some(ElementRef::new()),
        });
    }

    fn reviewed(&self, ticket: &Arc<()>, command: &Arc<str>) -> Option<Source> {
        let draft = self.draft.as_ref()?;
        (Arc::ptr_eq(ticket, &draft.ticket)
            && Arc::ptr_eq(command, &draft.command)
            && ReviewedCheck::validate(command).is_ok())
        .then_some(draft.target.source)
    }
}

impl TerminalApp {
    fn check_destination(&self, source: Source) -> Result<(Destination, TriageTarget), String> {
        let changed =
            "The SSH connection changed or closed. Review the check on a live connection.";
        let (tab, live) = self.suggestion_source(Some(source)).ok_or(changed)?;
        let group = self.tabs.group_id(tab).ok_or(changed)?;
        if live.read_only.get() {
            return Err("The source SSH pane is read-only.".into());
        }
        if live.device_busy
            || live.browsing_sessions()
            || live.session.prompts.current().is_some()
            || self
                .outgoing
                .as_ref()
                .is_some_and(|t| t.includes_group(group))
        {
            return Err("The source SSH pane is busy. Try again when it is ready.".into());
        }
        let target = live.session.triage_target().map_err(|e| format!("{e:#}"))?;
        let plan = target.preview();
        if plan.connection_generation != source.1 {
            return Err(changed.into());
        }
        let endpoint = approval_multiline_text(&ssh_endpoint(&plan.user, &plan.host, plan.port));
        Ok((
            Destination {
                source,
                tab,
                group,
                label: format!("{endpoint} · Pane {}", source.0),
                fingerprint: plan.host_key_fingerprint,
            },
            target,
        ))
    }

    pub(super) fn scratchpad_action(
        &mut self,
        id: TabId,
        edit: Edit,
        ctx: &ComponentContext<Self>,
    ) {
        if let Edit::Tick(ticket) = edit {
            // Route progress to its own analysis even while another tab is active.
            if let Some(page) = self.openrouter_page(id) {
                page.scratchpad.tick(&ticket);
            }
            return;
        }
        if self.tabs.active_id() != Some(id) || self.picker.is_some() || self.switcher.is_some() {
            return;
        }
        let Some(Page::OpenRouter(page)) = self.tabs.active().map(|entry| &entry.page) else {
            return;
        };
        if let Edit::Stop(owner) | Edit::Keep(owner) = &edit {
            if let Some(page) = self.openrouter_page(id) {
                if matches!(edit, Edit::Keep(_)) {
                    page.keep_check(owner);
                } else {
                    page.stop_check(owner);
                }
            }
            return;
        }
        if page.pending.is_some() || page.needs_provider || page.direct.editing() {
            return;
        }
        let source = page.check_source();
        if let Some(draft) = &page.scratchpad.draft {
            if let Edit::Run(ticket, command) = edit {
                let Some(bound) = page.scratchpad.reviewed(&ticket, &command) else {
                    return;
                };
                let destination = self.check_destination(bound).and_then(|(current, target)| {
                    if Some(bound) == source && current == draft.target {
                        Ok(target)
                    } else {
                        Err("The command destination changed. Review it again.".into())
                    }
                });
                let Some(page) = self.openrouter_page(id) else {
                    return;
                };
                let target = match destination {
                    Ok(target) => target,
                    Err(reason) => return page.scratchpad.fail(reason),
                };
                page.scratchpad.dismiss();
                let limit = page.input_limit.bytes();
                let (request, cancel) = page.begin("Running the reviewed SSH check…", true);
                page.status = None;
                let (progress, keep) = progress::Running::new(request.clone(), &command);
                let latest = progress.latest.clone();
                page.pending.as_mut().unwrap().preview_timer = progress.timer(id, ctx);
                page.scratchpad.running = Some(progress);
                run(ctx, id, request, move |stopped| {
                    let cancel = cancel.unwrap();
                    let check = target.run_reviewed_check_with_keep(
                        &command,
                        limit,
                        || stopped() || cancel.load(Ordering::Acquire),
                        |sample| *latest.lock().unwrap() = Some(sample),
                        keep,
                    )?;
                    Ok(Outcome::Check(Completed {
                        source: bound,
                        command,
                        check,
                    }))
                });
            } else if let Some(page) = self.openrouter_page(id) {
                let Some(draft) = page.scratchpad.draft.as_mut() else {
                    return;
                };
                match edit {
                    Edit::Command(ticket, value) if Arc::ptr_eq(&ticket, &draft.ticket) => {
                        let value = value.replace("\r\n", "\n").replace('\r', "\n");
                        if draft.command.as_ref() != value {
                            draft.command = value.into();
                        }
                    }
                    Edit::Cancel(ticket) if Arc::ptr_eq(&ticket, &draft.ticket) => {
                        page.scratchpad.dismiss()
                    }
                    _ => {}
                }
            }
            return;
        }
        if !page.conversation_visible() {
            return;
        }
        if matches!(
            edit,
            Edit::Review(_) | Edit::Custom { .. } | Edit::Recheck(..)
        ) {
            let Some((source, command)) = page.check_draft(edit) else {
                return;
            };
            let destination = self.check_destination(source);
            let Some(page) = self.openrouter_page(id) else {
                return;
            };
            let state = &mut page.scratchpad;
            if state.results.is_full() {
                return state.fail(
                    "The scratchpad holds 12 checks. Remove one before running another.".into(),
                );
            }
            if state.origin.is_some_and(|original| original != source) {
                return state.fail(
                    "Clear the scratchpad before collecting from a different SSH connection."
                        .into(),
                );
            }
            match destination {
                Ok((target, _)) => {
                    page.review = None;
                    state.notice = None;
                    state.draft = Some(Draft {
                        target,
                        ticket: Arc::new(()),
                        command,
                    });
                }
                Err(reason) => state.fail(reason),
            }
        } else if let Some(page) = self.openrouter_page(id) {
            page.edit_scratchpad(edit);
        }
    }
}

impl PageState {
    fn check_source(&self) -> Option<Source> {
        self.scratchpad.triage.or_else(|| self.suggestion_pane())
    }

    fn check_draft(&self, edit: Edit) -> Option<(Source, Arc<str>)> {
        let source = self.check_source()?;
        let command = match edit {
            Edit::Recheck(ticket, editor, revision) => {
                let pad = &self.scratchpad;
                let (_, entry) = pad.open_result()?;
                if pad.origin != Some(source)
                    || pad.finder.is_some()
                    || !Arc::ptr_eq(&entry.ticket, &ticket)
                    || editor != pad.editor_number
                    || !Arc::ptr_eq(&pad.revision, &revision)
                    || self.redaction_pending()
                {
                    return None;
                }
                entry.command()?
            }
            // Custom checks never accept text from the callback. Start with a
            // blank, disabled review even if a previous command was cancelled.
            Edit::Custom {
                source: expected,
                sequence,
                turns,
            } if source == expected
                && sequence == self.sequence
                && turns > 0
                && turns == self.turns.len()
                && !self.redaction_pending() =>
            {
                Arc::from("")
            }
            Edit::Review(command)
                if self
                    .turns
                    .iter()
                    .filter_map(|turn| turn.formatted.get())
                    .flat_map(|f| &f.checks)
                    .any(|s| Arc::ptr_eq(s, &command)) =>
            {
                command
            }
            _ => return None,
        };
        Some((source, command))
    }

    fn edit_scratchpad(&mut self, edit: Edit) {
        if matches!(
            edit,
            Edit::Find(..)
                | Edit::Query(..)
                | Edit::Step(..)
                | Edit::CloseFind(..)
                | Edit::AttachMatch(..)
        ) {
            self.find_scratchpad(edit);
            return;
        }
        let can_attach = self.can_attach();
        let pad = &mut self.scratchpad;
        let changed = match edit {
            Edit::Dismiss(ticket)
                if pad
                    .notice
                    .as_ref()
                    .is_some_and(|n| Arc::ptr_eq(&n.ticket, &ticket)) =>
            {
                pad.notice = None;
                false
            }
            Edit::ViewResult(ticket) => {
                if let Some(anchor) = pad
                    .notice
                    .as_ref()
                    .filter(|notice| Arc::ptr_eq(&notice.ticket, &ticket))
                    .and_then(|notice| notice.anchor.as_ref())
                {
                    if !pad
                        .editing
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &ticket))
                    {
                        pad.editor_number += 1;
                        pad.finder = None;
                        pad.editing = Some(ticket);
                    }
                    // Use the already mounted row so the native request runs
                    // after its editor expands, without moving keyboard focus.
                    let _ = anchor.request_bring_into_view();
                }
                false
            }
            Edit::Expand(ticket) => {
                if pad
                    .results
                    .entries
                    .iter()
                    .any(|e| Arc::ptr_eq(&e.ticket, &ticket))
                {
                    pad.editor_number += 1;
                    pad.finder = None;
                    pad.editing = if pad
                        .editing
                        .as_ref()
                        .is_some_and(|old| Arc::ptr_eq(old, &ticket))
                    {
                        None
                    } else {
                        Some(ticket)
                    };
                }
                false
            }
            Edit::Text(ticket, number, value)
                if number == pad.editor_number
                    && pad
                        .editing
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &ticket)) =>
            {
                if !pad.results.edit(&ticket, value) {
                    return;
                }
                pad.refresh_search();
                true
            }
            Edit::Select(ticket, checked) => pad.results.include(&ticket, checked),
            Edit::Remove(ticket) => pad.results.remove(&ticket),
            Edit::Clear(version) if Arc::ptr_eq(&version, &pad.revision) => pad.results.clear(),
            Edit::Compare(version) if Arc::ptr_eq(&version, &pad.revision) && can_attach => {
                if let Some(pair) = pad.results.pair() {
                    pad.comparison = Some(comparison::Preview::build(pair));
                    pad.revision = Arc::new(());
                }
                return;
            }
            Edit::CloseComparison(version) if Arc::ptr_eq(&version, &pad.revision) => {
                pad.invalidate_results();
                return;
            }
            Edit::AttachChanges(version) if Arc::ptr_eq(&version, &pad.revision) && can_attach => {
                if pad
                    .comparison
                    .as_ref()
                    .is_some_and(|preview| preview.fits(self.input_limit.bytes()))
                {
                    let scratchpad = pad.comparison.take().unwrap().into_text();
                    pad.dismiss();
                    self.stage_excerpt(Attachment::Scratchpad { scratchpad });
                    self.scratchpad.results.stage_selection();
                }
                return;
            }
            Edit::Include(version, excerpt)
                if Arc::ptr_eq(&version, &pad.revision) && can_attach =>
            {
                let selected = if excerpt {
                    pad.results.excerpt(self.input_limit.bytes())
                } else {
                    pad.results.combined(self.input_limit.bytes())
                };
                if let Ok(scratchpad) = selected {
                    pad.dismiss();
                    self.stage_excerpt(Attachment::Scratchpad { scratchpad });
                    self.scratchpad.results.stage_selection();
                }
                return;
            }
            _ => false,
        };
        if changed {
            pad.notice = None;
            pad.invalidate_results();
            if pad.editing.is_some() && pad.open_result().is_none() {
                pad.editing = None;
                pad.finder = None;
                pad.editor_number += 1;
            }
            if pad.results.entries.is_empty() {
                pad.origin = None;
            }
        }
    }
}
