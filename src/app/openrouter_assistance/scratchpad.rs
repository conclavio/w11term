//! Run a user-reviewed check on the same SSH connection as the evidence.
//! A conversation owns its local results. Only a staged copy can reach a model.
use super::line_search as search;
use super::*;
use w11term::{
    diagnostic_text::{approval_multiline_text, ssh_endpoint},
    ssh::{ReviewedCheck, TriageTarget},
};

mod activity;
mod alternative;
pub(super) use alternative::recheck_hint;
mod baselines;
mod choices;
mod comparison;
mod finder;
mod folder;
mod history;
#[cfg(test)]
mod initial;
mod intervals;
mod original;
mod progress;
mod reading;
mod results;
mod review;
mod save;
mod saved;
mod sets;
#[cfg(test)]
mod tests;
mod values;
mod view;

type Source = (u64, u64);

#[derive(Default)]
pub(super) struct State {
    // Recorded by a live capture, never derived from a report on disk.
    pub(super) triage: Option<Source>,
    origin: Option<Source>,
    results: results::Results,
    draft: Option<Draft>,
    history: Option<history::Picker>,
    running: Option<progress::Running>,
    sample: Option<reading::Request>,
    activity: Option<activity::Batch>,
    notice: Option<Notice>,
    revision: Arc<()>,
    summary: std::cell::RefCell<Option<Summary>>,
    selection_menu: std::cell::RefCell<Option<view::SelectionMenu>>,
    alternative_menu: std::cell::RefCell<Option<alternative::AddMenu>>,
    removal: Option<Removal>,
    editing: Option<Arc<()>>,
    editor_number: u64,
    original: Option<original::Panel>,
    finder: Option<finder::Panel>,
    finder_number: u64,
    comparison: Option<comparison::Preview>,
}

struct Removal {
    ticket: Arc<()>,
    version: Arc<()>,
    scope: results::Scope,
    count: usize,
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
    saved: Option<saved::Picker>,
    sets: sets::State,
    values: Option<values::Values>,
    choices: Option<choices::Offers>,
    commands: Vec<Arc<str>>,
    previous: [Option<Arc<str>>; ReviewedCheck::MAX_GROUP],
}

impl Draft {
    fn new(target: Destination, commands: Vec<Arc<str>>) -> Self {
        Self {
            target,
            commands,
            saved: None,
            sets: Default::default(),
            values: None,
            choices: None,
            ticket: Arc::new(()),
            previous: Default::default(),
        }
    }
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
    CollectHealth(Source, u64, usize, Arc<()>),
    MeasureHealth(Arc<()>, u64, Arc<()>),
    HealthReady(Arc<()>, Result<reading::Reading, String>),
    StopHealth(Arc<()>),
    History(history::Action),
    Review(Arc<str>),
    Choose(Source, u64, usize, Arc<str>),
    FilterChoices(Arc<()>, String),
    PageChoices(Arc<()>, bool),
    ToggleChoice(Arc<()>, usize, bool),
    ReviewChoices(Arc<()>, Vec<Arc<str>>),
    RecheckSample(performance::SampleTarget, std::sync::Weak<TriageReport>),
    KeepSample(
        performance::SampleTarget,
        std::sync::Weak<TriageReport>,
        Arc<()>,
    ),
    KeepOriginals(baselines::Request),
    Recheck(Arc<()>, u64, Arc<()>),
    RecheckSelected(Arc<()>),
    Custom {
        source: Source,
        sequence: u64,
        turns: usize,
    },
    Command(Arc<()>, usize, String),
    Saved(Arc<()>, saved::Action),
    CheckSets(Arc<()>, sets::Action),
    FillChecks(Arc<()>, Vec<Arc<str>>),
    CheckValue(Arc<()>, command_template::Action),
    UseInspectedValue(Arc<()>, health::CheckSubject),
    UseSourceFolder(folder::Choice),
    SaveCommand(Arc<()>, Arc<()>),
    AddCheck(Arc<()>),
    AddAlternative(Arc<()>, std::sync::Weak<TriageReport>, usize),
    Alternative(Arc<()>, usize, Arc<str>),
    RemoveCheck(Arc<()>, usize),
    Run(Arc<()>, Vec<Arc<str>>),
    Cancel(Arc<()>),
    Stop(Arc<()>),
    Keep(Arc<()>),
    Tick(Arc<()>),
    Dismiss(Arc<()>),
    ViewResult(Arc<()>),
    Expand(Arc<()>),
    ShowOriginal(Arc<()>, u64),
    CloseOriginal(Arc<()>),
    OriginalPage(Arc<()>, usize),
    Find(Arc<()>, u64),
    FindAll(Arc<()>),
    Query(Arc<()>, String),
    ExcerptMode(Arc<()>, Option<usize>),
    LastLines(Arc<()>, bool),
    Step(Arc<()>, bool),
    CloseFind(Arc<()>),
    AttachMatch(Arc<()>, Arc<()>, Option<[u8; 32]>),
    AppendResult(Arc<()>, u64, [u8; 32]),
    AppendSelected(Arc<()>, [u8; 32]),
    SaveText(Arc<()>, Option<finder::SaveTarget>),
    Compare(Arc<()>),
    ComparisonQuery(Arc<()>, String),
    FilterComparison(Arc<()>, bool),
    IgnoreTimestamps(Arc<()>, bool),
    SwapSides(Arc<()>),
    SelectPair(Arc<()>, usize, bool),
    CloseComparison(Arc<()>),
    AttachChanges(Arc<()>),
    LocalName(Arc<()>, u64, String),
    Text(Arc<()>, u64, String),
    Select(Arc<()>, bool),
    SelectGroup(Arc<()>, results::Group),
    Remove(Arc<()>),
    ReviewRemoval(Arc<()>, results::Scope),
    FinishRemoval(Arc<()>, bool),
    Include(Arc<()>, bool),
    IncludeSummaries(Arc<()>),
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
        let (mut caption, excerpt) = match self.results.combined(limit) {
            Ok(text) => (
                format!("{} bytes selected · {} KiB limit", text.len(), limit / 1024),
                Some(false),
            ),
            Err(reason) => (reason, self.results.excerpt(limit).ok().map(|_| true)),
        };
        if let Some((ready, selected)) = self.results.mixed_summaries() {
            caption.push_str(&format!(
                " · {ready} of {selected} selected results have summaries. Uncheck the others to share just the summaries."
            ));
        }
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

    pub(super) fn has_results(&self) -> bool {
        !self.results.entries.is_empty()
    }

    pub(super) fn busy(&self) -> bool {
        self.running.is_some()
            || self.sample.is_some()
            || self.draft.is_some()
            || self.history.is_some()
    }

    pub(super) fn finish_attachment(&mut self, sent: bool) {
        if self.results.finish_selection(sent) {
            self.invalidate_results();
        }
    }

    fn invalidate_results(&mut self) {
        self.removal = None;
        self.comparison = None;
        self.revision = Arc::new(());
    }

    fn removal(&self) -> Option<&Removal> {
        self.removal
            .as_ref()
            .filter(|review| Arc::ptr_eq(&review.version, &self.revision))
    }

    fn next_editor(&mut self) {
        self.editor_number += 1;
        self.original = None;
    }

    pub(super) fn dismiss(&mut self) {
        self.history = None;
        self.draft = None;
        self.alternative_menu.take();
        self.notice = None;
        self.activity = None;
        self.finder = None;
        // A restored analysis can reopen the same entry in a new native editor.
        self.next_editor();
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

    fn record(&mut self, done: Completed, keeping: bool) -> Result<String, String> {
        if done.check.partial && !keeping {
            return Err("Unrequested partial output discarded.".into());
        }
        if self.origin.is_some_and(|old| old != done.source) {
            return Err("Result from another SSH connection discarded.".into());
        }
        let summary = progress::completed(&done.check);
        self.results.push(&done.command, done.check)?;
        self.origin = Some(done.source);
        self.invalidate_results();
        Ok(summary)
    }

    pub(super) fn finish(&mut self, done: Completed) {
        let keeping = self.keeping();
        self.running = None;
        let partial = done.check.partial;
        let summary = match self.record(done, keeping) {
            Ok(summary) => summary,
            Err(problem) => return self.fail(problem),
        };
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
}

impl TerminalApp {
    pub(in crate::app) fn can_open_ssh_scratchpad(&self, origin: clipboard_paste::Origin) -> bool {
        let source = (origin.pane, origin.connection);
        self.check_pane(source).is_ok()
            && self.tabs.entries().iter().all(|tab| {
                let Page::OpenRouter(page) = &tab.value.page else {
                    return true;
                };
                page.is_scratchpad_for(source)
                    || (page.conversation_visible()
                        && !page.direct.editing()
                        && (!page.turns.is_empty()
                            || !page.scratchpad.has_results()
                            || page.keep_draft())
                        && page.key.is_empty()
                        && !page.needs_provider
                        && page.review.is_none())
            })
    }
    pub(in crate::app) fn live_scratchpad_return(
        &self,
        id: TabId,
        pane: u64,
        generation: u64,
    ) -> bool {
        let source = (pane, generation);
        matches!(self.tabs.get(id).map(|t| &t.page),
            Some(Page::OpenRouter(page)) if page.is_scratchpad_for(source))
            && self.suggestion_source(Some(source)).is_some()
    }

    pub(in crate::app) fn health_checks_problem(
        &self,
        origin: clipboard_paste::Origin,
    ) -> Option<&'static str> {
        if self.picker.is_some() {
            return Some("Close the palette before starting a Health review.");
        }
        self.new_checks_problem(origin, 2)
    }

    pub(in crate::app) fn new_checks_problem(
        &self,
        origin: clipboard_paste::Origin,
        count: usize,
    ) -> Option<&'static str> {
        let source = (origin.pane, origin.connection);
        if self.paste_origin() != Some(origin)
            || self.check_pane(source).is_err()
            || self.incoming.is_some()
            || self.outgoing.is_some()
        {
            return Some("Choose the original writable SSH pane when it is ready.");
        }
        if !self.can_prepare_analysis() || !self.can_open_ssh_scratchpad(origin) {
            return Some("Finish the current analysis or command review first.");
        }
        self.tabs.entries().iter().find_map(|entry| {
            let Page::OpenRouter(page) = &entry.value.page else {
                return None;
            };
            page.new_checks_problem(source, count)
        })
    }

    pub(in crate::app) fn review_saved_checks(
        &mut self,
        origin: clipboard_paste::Origin,
        commands: &[String],
        ctx: &ComponentContext<Self>,
    ) {
        if !self.can_start_analysis() || self.saved_command_origin() != Some(origin) {
            self.window_error = Some("Return to the original SSH pane and try again.".into());
            return;
        }
        if !(1..=ReviewedCheck::MAX_GROUP).contains(&commands.len()) {
            return;
        }
        if let Some(reason) = self.new_checks_problem(origin, commands.len()) {
            self.window_error = Some(reason.into());
            return;
        }
        if let Err(reason) = commands
            .iter()
            .try_for_each(|line| ReviewedCheck::validate(line))
        {
            self.window_error = Some(reason.to_string());
            return;
        }
        let checks = commands
            .iter()
            .map(|line| Arc::from(line.as_str()))
            .collect();
        if let Some(source) = self.tab_for_pane(origin.pane)
            && let Some(id) = self.start_scratchpad(origin, Some(checks), ctx)
            && let Some(page) = self.openrouter_page(id)
        {
            page.source_tab = Some(source);
        }
    }

    pub(in crate::app) fn review_health_checks(
        &mut self,
        origin: clipboard_paste::Origin,
        checks: [String; 2],
        ctx: &ComponentContext<Self>,
    ) {
        if self.health_checks_problem(origin).is_some()
            || checks
                .iter()
                .any(|check| ReviewedCheck::validate(check).is_err())
        {
            return;
        }
        let commands = checks.into_iter().map(Arc::from).collect();
        if let Some(id) = self.start_scratchpad(origin, Some(commands), ctx) {
            self.preserve_health_for_capture(health::Capture::Scratchpad(id));
        }
    }

    pub(in crate::app) fn open_ssh_scratchpad(
        &mut self,
        origin: clipboard_paste::Origin,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_scratchpad(origin, None, ctx);
    }

    fn start_scratchpad(
        &mut self,
        origin: clipboard_paste::Origin,
        checks: Option<Vec<Arc<str>>>,
        ctx: &ComponentContext<Self>,
    ) -> Option<TabId> {
        if self.paste_origin() != Some(origin) || !self.can_open_ssh_scratchpad(origin) {
            return None;
        }
        let source = (origin.pane, origin.connection);
        let current = self.scratchpad_tab(source);
        // The palette can return to an unfinished edit. Only a new review
        // needs an idle page and a freshly verified destination.
        let draft = if current.is_some() && checks.is_none() {
            None
        } else {
            let (target, _) = match self.check_destination(source, None) {
                Ok(destination) => destination,
                Err(reason) => {
                    self.window_error = Some(reason);
                    return None;
                }
            };
            Some(Draft::new(
                target,
                checks.unwrap_or_else(|| vec![Arc::from("")]),
            ))
        };
        let id = self.focus_scratchpad(source, current, ctx)?;
        let page = self.openrouter_page(id)?;
        if let Some(draft) = draft {
            page.source_tab = None;
            page.scratchpad.activity = None;
            page.scratchpad.notice = None;
            page.scratchpad.draft = Some(draft);
        }
        Some(id)
    }

    fn scratchpad_tab(&self, source: Source) -> Option<TabId> {
        self.tabs.entries().iter().find_map(|entry| {
            matches!(&entry.value.page, Page::OpenRouter(page) if page.is_scratchpad_for(source))
                .then_some(entry.id)
        })
    }

    fn focus_scratchpad(
        &mut self,
        source: Source,
        current: Option<TabId>,
        ctx: &ComponentContext<Self>,
    ) -> Option<TabId> {
        if let Some(id) = current {
            self.tabs.select(id);
            self.sync_selection(ctx);
            self.activate(ctx);
        } else {
            self.show_openrouter(Task::Scratchpad, Evidence::Scratchpad(source), ctx);
        }
        let id = self.tabs.active_id()?;
        let page = self
            .openrouter_page(id)
            .filter(|p| p.is_scratchpad_for(source))?;
        if current.is_none() {
            page.set_settings_visible(false);
        }
        Some(id)
    }

    fn check_pane(&self, source: Source) -> Result<(TabId, TabId, &LiveTab), String> {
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
        Ok((tab, group, live))
    }

    fn check_destination(
        &self,
        source: Source,
        report: Option<&TriageReport>,
    ) -> Result<(Destination, TriageTarget), String> {
        let (tab, group, live) = self.check_pane(source)?;
        let target = live.session.triage_target().map_err(|e| format!("{e:#}"))?;
        let plan = target.preview();
        if plan.connection_generation != source.1
            || report.is_some_and(|report| !report.target.same_endpoint(&plan))
        {
            return Err(
                "The SSH connection changed or closed. Review the check on a live connection."
                    .into(),
            );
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
        if let Edit::HealthReady(ticket, result) = edit {
            return self.health_reading_ready(id, ticket, result);
        }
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
        if let Edit::StopHealth(ticket) = edit {
            return self.health_reading_ready(
                id,
                ticket,
                Err("Stopped collecting SSH Health.".into()),
            );
        }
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
        if page.pending.is_some() || page.requires_provider_choice() || page.direct.editing() {
            return;
        }
        if let Edit::History(action) = edit {
            return self.history_action(id, action);
        }
        let source = page.check_source();
        if let Some(draft) = &page.scratchpad.draft {
            if let Edit::Run(ticket, commands) = edit {
                let Some(bound) = page.scratchpad.reviewed(&ticket, &commands) else {
                    return;
                };
                let destination =
                    self.check_destination(bound, None)
                        .and_then(|(current, target)| {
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
                let count = commands.len();
                page.run_checks(id, ctx, bound, target, commands);
                page.track_checks(bound.0, count);
            } else if let Edit::UseSourceFolder(choice) = edit {
                if let Some(current) = self.source_shell_folder(source, &draft.target)
                    && let Some(page) = self.openrouter_page(id)
                    && let Some(draft) = &mut page.scratchpad.draft
                {
                    draft.use_source_folder(choice, &current);
                }
            } else if let Edit::UseInspectedValue(ticket, subject) = edit {
                if source == Some(draft.target.source)
                    && self.scratchpad_subject(id, draft.target.source).as_ref() == Some(&subject)
                    && let Some(page) = self.openrouter_page(id)
                    && let Some(draft) = &mut page.scratchpad.draft
                {
                    draft.use_inspected_value(&ticket, &subject);
                }
            } else if let Edit::SaveCommand(ticket, revision) = edit {
                if let Some(page) = self.openrouter_page(id)
                    && let Some(draft) = &mut page.scratchpad.draft
                    && let Some(commands) =
                        draft.save_command(&ticket, &revision, crate::app::saved_commands::create)
                {
                    self.saved_commands = commands;
                }
            } else if let Some(page) = self.openrouter_page(id) {
                page.edit_check_review(edit);
            }
            return;
        }
        if !page.conversation_visible() {
            return;
        }
        if let Edit::SaveText(version, excerpt) = edit {
            if self.export.pending.is_some() {
                return;
            }
            let snapshot = match excerpt {
                Some(target) => target.snapshot(page, &version),
                None => page.scratchpad.save_snapshot(&version),
            };
            if let Some(snapshot) = snapshot {
                self.begin_text_export(
                    snapshot.subject(),
                    move |file| snapshot.write_to(file),
                    ctx,
                );
            }
            return;
        }
        if let Edit::KeepOriginals(request) = edit {
            return self.keep_matching_originals(id, request);
        }
        if let Edit::KeepSample(target, owner, revision) = edit {
            let Some((report, source, _)) = self.triage_recheck(target, &owner) else {
                return;
            };
            if !page
                .baseline_revision(report, source, target.sample)
                .is_some_and(|current| Arc::ptr_eq(&current, &revision))
            {
                return;
            }
            if let Err(message) = self.check_destination(source, Some(report)) {
                if let Some(page) = self.openrouter_page(id) {
                    page.status = Some(message);
                }
                return;
            }
            let Some(entry) = results::Entry::report_sample(report, target.sample) else {
                return;
            };
            let Some(page) = self.openrouter_page(id) else {
                return;
            };
            page.keep_originals(source, vec![entry]);
            self.set_diagnostics_drawer(None);
            return;
        }
        if let Edit::MeasureHealth(ticket, number, revision) = edit {
            if let Some(expected) = page.scratchpad.origin
                && source == Some(expected)
                && page.can_measure_health(&ticket, number, &revision)
            {
                self.collect_health_reading(id, expected, true, ctx);
            }
            return;
        }
        if let Edit::CollectHealth(expected, sequence, turns, revision) = edit {
            if source == Some(expected)
                && sequence == page.sequence
                && turns == page.turns.len()
                && Arc::ptr_eq(&revision, &page.scratchpad.revision)
                && !page.redaction_pending()
            {
                self.collect_health_reading(id, expected, false, ctx);
            }
            return;
        }
        if matches!(
            edit,
            Edit::Review(_)
                | Edit::Choose(..)
                | Edit::Custom { .. }
                | Edit::Recheck(..)
                | Edit::RecheckSelected(_)
                | Edit::RecheckSample(..)
        ) {
            let mut choices = None;
            let (source, commands, report) = if let Edit::Choose(source, sequence, turns, first) =
                edit
            {
                let Some(options) = page.reply_choices(source, sequence, turns, &first) else {
                    return;
                };
                choices = Some(options);
                (source, Vec::new(), None)
            } else if let Edit::RecheckSample(target, owner) = edit {
                let Some((report, source, command)) = self.triage_recheck(target, &owner) else {
                    return;
                };
                (source, vec![Arc::from(command)], Some(report))
            } else {
                let Some((source, commands)) = page.check_plan(edit) else {
                    return;
                };
                (source, commands, None)
            };
            let close_report = report.is_some();
            let destination = self.check_destination(source, report);
            let Some(page) = self.openrouter_page(id) else {
                return;
            };
            let state = &mut page.scratchpad;
            state.activity = None;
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
                    let mut draft = Draft::new(target, commands);
                    draft.choices = choices;
                    if close_report {
                        draft.prefer_missing_alternative(page);
                    }
                    page.scratchpad.draft = Some(draft);
                    if close_report {
                        self.set_diagnostics_drawer(None);
                    }
                }
                Err(reason) => state.fail(reason),
            }
        } else if let Some(page) = self.openrouter_page(id) {
            page.edit_scratchpad(edit);
        }
    }
}

impl PageState {
    pub(super) fn baseline_revision(
        &self,
        report: &TriageReport,
        source: Source,
        index: usize,
    ) -> Option<Arc<()>> {
        if !self.can_keep_baselines(report, source) || self.scratchpad.results.is_full() {
            return None;
        }
        self.missing_original(report, index)?;
        Some(self.scratchpad.revision.clone())
    }

    fn can_keep_baselines(&self, report: &TriageReport, source: Source) -> bool {
        let pad = &self.scratchpad;
        self.task == Some(Task::Triage)
            && self.pending.is_none()
            && !self.redaction_pending()
            && self.attachment.is_none()
            && pad.triage == Some(source)
            && source.1 == report.target.connection_generation
            && pad.origin.is_none_or(|s| s == source)
            && !pad.busy()
            && pad.removal.is_none()
            && pad.comparison.is_none()
            && pad.finder.is_none()
    }

    fn missing_original(&self, report: &TriageReport, index: usize) -> Option<String> {
        if self.scratchpad.results.contains_sample(index) {
            return None;
        }
        let sample = report.collection.samples.get(index)?;
        if sample.stdout.text.is_empty() && sample.stderr.text.is_empty() {
            return None;
        }
        report.recheck_command(index)
    }

    fn new_checks_problem(&self, source: Source, count: usize) -> Option<&'static str> {
        if !self.is_scratchpad_for(source) {
            return None;
        }
        self.scratchpad_review_problem(source).or_else(|| {
            (self.scratchpad.capacity() < count).then_some(match count {
                1 => "Make room for a result in the SSH scratchpad.",
                2 => "Make room for two results in the SSH scratchpad.",
                _ => "Make room for three results in the SSH scratchpad.",
            })
        })
    }

    fn scratchpad_review_problem(&self, source: Source) -> Option<&'static str> {
        let pad = &self.scratchpad;
        if !self.conversation_visible()
            || self.direct.editing()
            || self.requires_provider_choice()
            || !self.key.is_empty()
            || self.review.is_some()
            || pad.finder.is_some()
            || pad.removal.is_some()
            || pad.comparison.is_some()
            || pad.origin.is_some_and(|origin| origin != source)
        {
            return Some("Finish the current scratchpad review first.");
        }
        None
    }

    fn is_scratchpad_for(&self, source: Source) -> bool {
        self.task == Some(Task::Scratchpad) && self.pane == Some(source)
    }

    fn check_source(&self) -> Option<Source> {
        if self.turns.is_empty() {
            // Before the first reply, accept only the original capture's
            // source. A linked saved conversation is never a first draft.
            return match self.task? {
                Task::Viewport
                | Task::Explain
                | Task::Scrollback
                | Task::ScrollbackContext
                | Task::CommandOutput
                | Task::LogEntry
                | Task::Scratchpad => self.pane,
                Task::Triage => self.scratchpad.triage,
                _ => None,
            };
        }
        self.scratchpad.triage.or_else(|| self.suggestion_pane())
    }

    fn scratchpad_context(&self) -> bool {
        !self.turns.is_empty()
            || self
                .scratchpad
                .origin
                .is_some_and(|source| self.check_source() == Some(source))
    }

    fn scratchpad_ready(&self) -> bool {
        self.scratchpad_context()
            && (!self.turns.is_empty() || !self.evidence.trim().is_empty())
            && !self.redaction_pending()
    }

    fn can_attach_scratchpad(&self) -> bool {
        self.attachment.is_none() && self.scratchpad_ready()
    }

    fn repeat_count(&self) -> Option<usize> {
        let pad = &self.scratchpad;
        // A repeat only opens a local command review. An existing scratchpad
        // draft stays separate until the user explicitly adds new results.
        if !self.scratchpad_ready()
            || !matches!(self.attachment, None | Some(Attachment::Scratchpad { .. }))
            || self.edit_primary
            || pad.busy()
            || pad.removal().is_some()
            || pad.finder.is_some()
            || pad.comparison.is_some()
            || self.check_source()? != pad.origin?
        {
            return None;
        }
        let mut count = 0;
        for entry in pad.results.entries.iter().filter(|e| e.included) {
            if !entry.can_recheck() {
                return None;
            }
            count += 1;
        }
        (2..=ReviewedCheck::MAX_GROUP)
            .contains(&count)
            .then_some(count)
    }

    fn check_plan(&self, edit: Edit) -> Option<(Source, Vec<Arc<str>>)> {
        let Edit::RecheckSelected(revision) = edit else {
            return self
                .check_draft(edit)
                .map(|(source, line)| (source, vec![line]));
        };
        let pad = &self.scratchpad;
        if !Arc::ptr_eq(&revision, &pad.revision) || self.repeat_count()? > pad.capacity() {
            return None;
        }
        // Reconstruct every approved header from the same revision. Never
        // interpret captured output, or silently omit an edited command.
        let commands = pad
            .results
            .entries
            .iter()
            .filter(|e| e.included)
            .map(results::Entry::command)
            .collect::<Option<Vec<_>>>()?;
        Some((pad.origin?, commands))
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
        if let Edit::AppendSelected(revision, target) = edit {
            return self.append_selected(revision, target);
        }
        if let Edit::AppendResult(revision, number, target) = edit {
            return self.append_result(revision, number, target);
        }
        if matches!(
            edit,
            Edit::Find(..)
                | Edit::FindAll(_)
                | Edit::Query(..)
                | Edit::ExcerptMode(..)
                | Edit::LastLines(..)
                | Edit::Step(..)
                | Edit::CloseFind(..)
                | Edit::AttachMatch(..)
        ) {
            self.find_scratchpad(edit);
            return;
        }
        let can_attach = self.can_attach_scratchpad();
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
                    .and_then(|notice| notice.anchor.clone())
                {
                    if !pad
                        .editing
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &ticket))
                    {
                        pad.next_editor();
                        pad.finder = None;
                        pad.editing = Some(ticket);
                    }
                    // Use the already mounted row so the native request runs
                    // after its editor expands, without moving keyboard focus.
                    let _ = anchor.request_bring_into_view();
                }
                false
            }
            Edit::ShowOriginal(ticket, number) => {
                if pad.finder.is_none()
                    && pad.original.is_none()
                    && pad.editor_number == number
                    && pad.open_result().is_some_and(|(_, entry)| {
                        entry.shell_id().is_some() && Arc::ptr_eq(&entry.ticket, &ticket)
                    })
                {
                    pad.original = Some(original::Panel::default());
                }
                return;
            }
            Edit::CloseOriginal(owner) => {
                if pad
                    .original
                    .as_ref()
                    .is_some_and(|panel| Arc::ptr_eq(&panel.owner, &owner))
                {
                    pad.original = None;
                }
                return;
            }
            Edit::OriginalPage(owner, to) => {
                if let Some(panel) = &mut pad.original
                    && Arc::ptr_eq(&panel.owner, &owner)
                {
                    panel.owner = Arc::new(());
                    panel.page = to;
                }
                return;
            }
            Edit::Expand(ticket) => {
                if pad
                    .results
                    .entries
                    .iter()
                    .any(|e| Arc::ptr_eq(&e.ticket, &ticket))
                {
                    pad.next_editor();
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
            Edit::LocalName(ticket, number, value)
                if number == pad.editor_number
                    && pad
                        .editing
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &ticket)) =>
            {
                pad.results.rename(&ticket, &value);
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
            Edit::SelectGroup(version, group) if Arc::ptr_eq(&version, &pad.revision) => {
                pad.results.select_group(group)
            }
            Edit::Remove(ticket) => {
                if !pad.results.remove(&ticket) {
                    return;
                }
                pad.refresh_search();
                true
            }
            Edit::ReviewRemoval(version, scope) if Arc::ptr_eq(&version, &pad.revision) => {
                let count = pad.results.count_for(scope);
                if count > 0 {
                    pad.removal = Some(Removal {
                        version,
                        scope,
                        count,
                        ticket: Arc::new(()),
                    });
                }
                return;
            }
            Edit::FinishRemoval(ticket, confirm)
                if pad
                    .removal()
                    .is_some_and(|r| Arc::ptr_eq(&ticket, &r.ticket)) =>
            {
                let review = pad.removal.take().unwrap();
                if !confirm || pad.results.count_for(review.scope) != review.count {
                    return;
                }
                pad.results.remove_group(review.scope);
                pad.refresh_search();
                true
            }
            Edit::Compare(version) if Arc::ptr_eq(&version, &pad.revision) && can_attach => {
                if let Some(pairs) = pad.results.pairs() {
                    pad.comparison = Some(comparison::Preview::build(pairs));
                    pad.revision = Arc::new(());
                }
                return;
            }
            Edit::ComparisonQuery(owner, query) => {
                if let Some(preview) = &mut pad.comparison
                    && preview.set_filter(&owner, query)
                {
                    // A queued Attach must never use the unfiltered differences.
                    pad.revision = Arc::new(());
                }
                return;
            }
            Edit::FilterComparison(version, clear) if Arc::ptr_eq(&version, &pad.revision) => {
                if let Some(preview) = &mut pad.comparison {
                    preview.apply_filter(&pad.results, clear);
                    pad.revision = Arc::new(());
                }
                return;
            }
            Edit::IgnoreTimestamps(version, ignore) if Arc::ptr_eq(&version, &pad.revision) => {
                if let Some(preview) = &mut pad.comparison
                    && preview.set_ignore_timestamps(&pad.results, ignore)
                {
                    pad.revision = Arc::new(());
                }
                return;
            }
            Edit::SwapSides(version) if Arc::ptr_eq(&version, &pad.revision) && can_attach => {
                if let Some(preview) = &pad.comparison
                    && !preview.pending()
                {
                    pad.comparison = preview.swapped(&pad.results);
                    pad.revision = Arc::new(());
                }
                return;
            }
            Edit::SelectPair(version, index, selected) if Arc::ptr_eq(&version, &pad.revision) => {
                if let Some(preview) = &mut pad.comparison
                    && preview.select(index, selected)
                {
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
                    let (scratchpad, tickets) = pad.comparison.take().unwrap().into_attachment();
                    pad.dismiss();
                    self.stage_excerpt(Attachment::Scratchpad { scratchpad });
                    for ticket in tickets {
                        self.scratchpad.results.stage_match(&ticket);
                    }
                }
                return;
            }
            Edit::IncludeSummaries(version)
                if Arc::ptr_eq(&version, &pad.revision) && can_attach =>
            {
                if let Some(scratchpad) = pad.results.summaries(self.input_limit.bytes()) {
                    pad.dismiss();
                    self.stage_excerpt(Attachment::Scratchpad { scratchpad });
                    self.scratchpad.results.stage_summaries();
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
                if !pad.finder.as_ref().is_some_and(|panel| panel.all_results()) {
                    pad.finder = None;
                }
                pad.next_editor();
            }
            if pad.results.entries.is_empty() {
                pad.origin = None;
                pad.finder = None;
            }
        }
    }
}
