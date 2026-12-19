//! Review one local file or import snapshots of existing Open Terminal runs.
//! File previews have no remote connection, run identity or command.
use super::*;
use crate::ui_timer::RetryTimer;
use openrouter::webui::terminal::{Connection, Output, Process};

mod browser;
mod budget;
mod collection;
mod comparison;
mod finder;
mod local;
mod local_pair;
pub use local_pair::Pick;
mod refresh;
mod view;

const PORTIONS: [(budget::Fit, &str); 3] = [
    (budget::Fit::End, "End only"),
    (budget::Fit::Start, "Start only"),
    (budget::Fit::Both, "Start and end"),
];

#[derive(Default)]
pub(super) struct Panel {
    ticket: Arc<()>,
    address: String,
    session: String,
    key: Zeroizing<String>,
    destination: Arc<()>,
    connection: Option<Arc<Connection>>,
    rows: Vec<Process>,
    browser: browser::Browser,
    collection: collection::Collection,
    preview: Option<Preview>,
    second_file: Option<String>,
    latest: Option<Preview>,
    editor_revision: u64,
    // Staging and local saves depend on edits. Keep the editor mounted
    // while retiring callbacks from the previous selection or allowance.
    staging: Arc<()>,
    fitted: bool,
    portion: budget::Fit,
    finder: Option<finder::Finder>,
    search_number: u64,
    follow: Option<RetryTimer>,
}

struct Preview {
    // A local file has no process row.
    index: Option<usize>,
    status: String,
    running: bool,
    truncated: bool,
    text: String,
    original: [u8; 32],
    earlier: bool,
    include_command: bool,
}

pub enum ComparisonEdit {
    Filter { clear: bool },
    IgnoreTimestamps(bool),
    Swap,
}

pub enum Edit {
    Close,
    Back,
    Address(String),
    Session(Arc<()>, String),
    Key(Arc<()>, Zeroizing<String>),
    List(Arc<()>),
    Filter(String),
    Page(u64, usize),
    Read(u64, usize),
    Refresh(u64),
    Follow,
    Poll,
    StopFollowing,
    Keep,
    Replace,
    Text(String),
    SecondText(String),
    CompareFiles(Arc<()>),
    Include(bool),
    Find(Arc<()>),
    Query(String),
    Step(Arc<()>, bool),
    Mode(Arc<()>, usize),
    LastLines(Arc<()>, bool),
    KeepExcerpt(Arc<()>),
    UndoExcerpt(Arc<()>),
    UseKept(Arc<()>),
    KeepRun(Arc<()>),
    ReviewOutputs,
    SelectOutput(Arc<()>, Option<usize>, bool),
    CompareOutputs(Arc<()>),
    ComparisonQuery(String),
    UpdateComparison(Arc<()>, ComparisonEdit),
    UseChanges(Arc<()>),
    SaveText(Arc<()>),
    SwapOutputs(Arc<()>, usize),
    RemoveOutput(Arc<()>, usize),
    UseOutputs(Arc<()>),
    Portion(Arc<()>, usize),
    Fit(Arc<()>),
    Use(Arc<()>),
}

pub enum Change {
    Listed(Arc<Connection>, Vec<Process>),
    Loaded(usize, Output),
}

fn event(id: TabId, ticket: Arc<()>, edit: Edit) -> Message {
    message(Action::TerminalOutput(id, ticket, edit))
}

impl Preview {
    fn new(index: usize, output: Output) -> Self {
        let running = output.status == "running" && output.exit_code.is_none();
        let mut status = output.status;
        if let Some(code) = output.exit_code {
            status.push_str(&format!(" · exit {code}"));
        }
        let text = display_safe(&output.text)
            .replace("\r\n", "\r")
            .replace('\n', "\r");
        // The transport bounds decoded output. Keep that whole snapshot
        // editable even when the current analysis has a smaller allowance.
        Self {
            index: Some(index),
            status,
            running,
            truncated: output.truncated,
            original: refresh::fingerprint(&text),
            earlier: false,
            text,
            include_command: false,
        }
    }
}

impl Panel {
    pub(super) fn local_editor(&self) -> bool {
        self.is_local() && self.finder.is_none() && self.collection.comparison.is_none()
    }

    pub(super) fn save_snapshot(
        &self,
        owner: &Arc<()>,
        version: &Arc<()>,
        limit: openrouter::InputLimit,
    ) -> Option<(text_export::Subject, String)> {
        if !Arc::ptr_eq(owner, &self.ticket)
            || !Arc::ptr_eq(version, &self.staging)
            || self.follow.is_some()
            || self.latest.is_some()
        {
            return None;
        }
        if self.collection.reviewing || self.collection.comparison.is_some() {
            return self.collection.snapshot();
        }
        let preview = self.preview.as_ref()?;
        let row = self.rows.get(preview.index?)?;
        if let Some(finder) = &self.finder {
            return finder.snapshot(preview, &row.command, limit);
        }
        if self.fitted {
            let plan = preview.plan_bytes(&row.command, self.collection.room(limit), self.portion);
            return Some((
                text_export::Subject::OpenTerminalExcerpt,
                plan.selected(true)?.to_owned(),
            ));
        }
        Some((
            text_export::Subject::OpenTerminalOutput,
            preview.full_text(&row.command),
        ))
    }

    fn can_follow(&self) -> bool {
        !self.fitted
            && self.finder.is_none()
            && self.latest.is_none()
            && self
                .preview
                .as_ref()
                .is_some_and(|preview| !preview.earlier && preview.running)
    }

    fn start_following(&mut self, send: impl Fn(Arc<()>) + 'static) -> bool {
        // One ticket per follow session. Each read still has an independent
        // worker ticket. Never let an old timer refresh a different preview.
        let ticket = Arc::new(());
        let owner = ticket.clone();
        let Ok(timer) = RetryTimer::with_next_delay(3000, move || {
            send(owner.clone());
            3000
        }) else {
            return false;
        };
        self.ticket = ticket;
        self.follow = Some(timer);
        true
    }

    pub(super) fn stop_following(&mut self) {
        if self.follow.take().is_some() {
            self.ticket = Arc::new(());
        }
    }

    pub(in crate::app::openrouter_assistance) fn changed_limit(&mut self) {
        // Retire reads and refreshes queued under the previous allowance.
        self.stop_following();
        self.browser.revision += 1;
        self.reset_staging();
    }

    fn reset_staging(&mut self) {
        self.staging = Arc::new(());
        self.fitted = false;
        self.portion = budget::Fit::End;
    }

    fn change_portion(&mut self, revision: &Arc<()>, index: usize) {
        if let Some(&(portion, _)) = PORTIONS.get(index)
            && self.portion != portion
            && Arc::ptr_eq(revision, &self.staging)
        {
            self.portion = portion;
            // A pending Use must still refer to exactly the text it showed.
            self.staging = Arc::new(());
        }
    }

    fn toggle_fit(&mut self, revision: &Arc<()>, plan: &budget::Evidence) {
        if Arc::ptr_eq(&self.staging, revision) && (self.fitted || plan.selected(true).is_some()) {
            self.fitted = !self.fitted;
            self.ticket = Arc::new(());
            self.staging = Arc::new(());
        }
    }

    fn refresh_matches(&mut self) {
        self.browser.refresh(
            self.rows
                .iter()
                .map(|row| (row.command.as_str(), row.status.as_str(), row.exit_code)),
        );
    }

    fn clear_key(&mut self) {
        self.destination = Arc::new(());
        self.key = Zeroizing::default();
    }

    fn update_setup(&mut self, edit: Edit) {
        match edit {
            Edit::Address(address) if address != self.address => {
                // Keep the URL input alive while retiring all controls that
                // could send credentials or a session ID to the old URL.
                self.clear_key();
                self.session.clear();
                self.address = address;
            }
            Edit::Session(owner, session) if Arc::ptr_eq(&owner, &self.destination) => {
                self.session = session;
            }
            Edit::Key(owner, key) if Arc::ptr_eq(&owner, &self.destination) => self.key = key,
            _ => {}
        }
    }

    fn access_label(&self) -> &'static str {
        match (self.key.is_empty(), self.session.trim().is_empty()) {
            (true, true) => "No API key or session ID",
            (true, false) => "Session ID only",
            (false, true) => "API key only",
            (false, false) => "API key and session ID",
        }
    }

    fn can_list(&self, owner: &Arc<()>) -> bool {
        self.preview.is_none() && Arc::ptr_eq(owner, &self.destination)
    }
}

impl PageState {
    pub(super) fn open_terminal_output(&mut self) {
        if !self.loaded
            || !self.show_settings
            || self.direct.editing()
            || !self.conversation_visible()
            || self.redaction_pending()
        {
            return;
        }
        self.key = Zeroizing::default();
        self.review = None;
        self.status = None;
        self.terminal_output = Some(Box::default());
    }

    pub(super) fn finish_terminal_output(&mut self, change: Change) {
        let Some(panel) = self.terminal_output.as_mut() else {
            return;
        };
        if panel.follow.is_none() {
            panel.ticket = Arc::new(());
        }
        panel.reset_staging();
        panel.finder = None;
        match change {
            Change::Listed(connection, rows) => {
                if panel
                    .connection
                    .as_ref()
                    .is_some_and(|current| !Arc::ptr_eq(current, &connection))
                {
                    return;
                }
                panel.stop_following();
                panel.connection = Some(connection);
                panel.rows = rows;
                panel.refresh_matches();
                panel.preview = None;
                panel.clear_key();
            }
            Change::Loaded(index, output)
                if index < panel.rows.len()
                    && panel
                        .preview
                        .as_ref()
                        .is_none_or(|p| p.index == Some(index))
                    && panel.latest.is_none() =>
            {
                // The list may still say running when the selected job exited.
                let row = &mut panel.rows[index];
                if row.status != output.status || row.exit_code != output.exit_code {
                    row.status.clone_from(&output.status);
                    row.exit_code = output.exit_code;
                    panel.refresh_matches();
                }
                self.status = panel.receive_preview(Preview::new(index, output));
            }
            _ => panel.stop_following(),
        }
    }

    pub(super) fn terminal_output_action(
        &mut self,
        id: TabId,
        owner: Arc<()>,
        edit: Edit,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self
            .terminal_output
            .as_mut()
            .filter(|p| Arc::ptr_eq(&p.ticket, &owner))
        else {
            return;
        };
        if matches!(edit, Edit::Close) {
            if let Some(cancel) = self.pending.take().and_then(|p| p.cancel) {
                cancel.store(true, Ordering::Release);
            }
            self.terminal_output = None;
            self.status = None;
            return;
        }
        // A user can leave or stop even while a GET is in flight. Retire its
        // ticket before returning control to the editable preview.
        let edit = if panel.follow.is_some() {
            match edit {
                Edit::Poll if self.pending.is_none() => Edit::Refresh(panel.browser.revision),
                Edit::StopFollowing | Edit::Back => {
                    panel.stop_following();
                    if let Some(cancel) = self.pending.take().and_then(|p| p.cancel) {
                        cancel.store(true, Ordering::Release);
                    }
                    self.status = None;
                    if matches!(edit, Edit::StopFollowing) {
                        return;
                    }
                    Edit::Back
                }
                _ => return,
            }
        } else {
            edit
        };
        if self.pending.is_some() {
            return;
        }
        if panel.latest.is_some() {
            if let Some(status) = panel.resolve_refresh(edit) {
                self.status = Some(status.into());
            }
            return;
        }
        if panel.collection.reviewing || panel.collection.comparison.is_some() {
            if let Some(text) = panel.collection_edit(edit, self.input_limit) {
                self.stage_terminal_output(text);
            }
            return;
        }
        if panel.second_file.is_some() {
            panel.edit_pair(edit);
            return;
        }
        let collect = matches!(edit, Edit::KeepRun(_));
        let local = panel.is_local();
        if local && collect {
            return;
        }
        // Never let single-output actions bypass an existing collection.
        if !panel.collection.is_empty() && matches!(edit, Edit::Use(_) | Edit::UseKept(_)) {
            return;
        }
        if panel.finder.is_some() {
            if let Some(text) = panel.search_edit(edit, self.input_limit) {
                self.accept_terminal_output(text, collect);
            }
            return;
        }
        let setup = panel.connection.is_none() && !local;
        match edit {
            Edit::Find(version) if Arc::ptr_eq(&version, &panel.staging) => panel.open_search(),
            Edit::ReviewOutputs
                if !setup && panel.preview.is_none() && !panel.collection.is_empty() =>
            {
                panel.ticket = Arc::new(());
                panel.reset_staging();
                panel.collection.reviewing = true;
                self.status = None;
            }
            Edit::Back if local => {
                self.terminal_output = None;
                self.status = None;
            }
            Edit::Back if !setup => {
                if panel.preview.is_none() {
                    if !panel.collection.is_empty() {
                        return;
                    }
                    panel.connection = None;
                    panel.rows.clear();
                    panel.browser = browser::Browser::default();
                    panel.clear_key();
                }
                panel.return_to_list();
                self.status = None;
            }
            Edit::List(destination) if !local && panel.can_list(&destination) => {
                let connection = match &panel.connection {
                    Some(connection) => connection.clone(),
                    None => match Connection::new(&panel.address, &panel.key, panel.session.trim())
                    {
                        Ok(connection) => Arc::new(connection),
                        Err(error) => {
                            self.status = Some(format!("{error:#}"));
                            return;
                        }
                    },
                };
                let (ticket, cancel) = self.begin("Reading Open Terminal commands…", true);
                run(ctx, id, ticket, move |stopped| {
                    let cancel = cancel.unwrap();
                    let rows = connection.list(|| stopped() || cancel.load(Ordering::Acquire))?;
                    Ok(Outcome::TerminalOutput(Change::Listed(connection, rows)))
                });
            }
            other if setup => panel.update_setup(other),
            Edit::Follow if panel.can_follow() => {
                let sender = ctx.sender();
                self.status = if panel.start_following(move |ticket| {
                    sender.send(event(id, ticket, Edit::Poll));
                }) {
                    None
                } else {
                    Some("Could not start automatic refresh. Refresh the command manually.".into())
                };
            }
            Edit::Filter(text) if panel.preview.is_none() && panel.browser.filter != text => {
                panel.browser.filter = text;
                panel.browser.page = 0;
                panel.refresh_matches();
            }
            Edit::Page(revision, page) if panel.preview.is_none() => {
                panel.browser.go_to(revision, page);
            }
            Edit::Read(..) | Edit::Refresh(_) => {
                let Some(index) = panel.requested_index(edit) else {
                    return;
                };
                let Some(connection) = panel.connection.clone() else {
                    return;
                };
                let Some(row) = panel.rows.get(index).cloned() else {
                    return;
                };
                if panel.collection.contains(&row.run_id()) {
                    return;
                }
                let refreshing = panel.preview.is_some();
                let limit = self.input_limit;
                let (ticket, cancel) = self.begin(
                    if refreshing {
                        "Checking for new output…"
                    } else {
                        "Reading command output…"
                    },
                    true,
                );
                run(ctx, id, ticket, move |stopped| {
                    let cancel = cancel.unwrap();
                    let output = connection
                        .output_with_limit(&row, limit, || {
                            stopped() || cancel.load(Ordering::Acquire)
                        })
                        .map_err(|error| {
                            if refreshing {
                                error
                                    .context("Refresh failed. The previous snapshot is still open.")
                            } else {
                                error
                            }
                        })?;
                    Ok(Outcome::TerminalOutput(Change::Loaded(index, output)))
                });
            }
            Edit::Text(text) if !panel.fitted => {
                if let Some(preview) = &mut panel.preview
                    && preview.text != text
                {
                    preview.text = text;
                    panel.reset_staging();
                }
            }
            Edit::Include(include) if !local && !panel.fitted => {
                if let Some(preview) = &mut panel.preview
                    && preview.include_command != include
                {
                    preview.include_command = include;
                    panel.reset_staging();
                }
            }
            Edit::Portion(version, index) if panel.preview.is_some() => {
                panel.change_portion(&version, index);
            }
            Edit::Fit(ref version) | Edit::Use(ref version) | Edit::KeepRun(ref version)
                if Arc::ptr_eq(version, &panel.staging) =>
            {
                let Some(preview) = &panel.preview else {
                    return;
                };
                if local && preview.text.trim().is_empty() {
                    return;
                }
                let Some(command) = preview.command(&panel.rows) else {
                    return;
                };
                let plan = preview.plan_bytes(
                    command,
                    panel.collection.room(self.input_limit),
                    panel.portion,
                );
                if matches!(edit, Edit::Fit(_)) {
                    panel.toggle_fit(version, &plan);
                    return;
                }
                let Some(text) = plan.selected(panel.fitted) else {
                    return;
                };
                self.accept_terminal_output(text.to_owned(), collect);
            }
            _ => {}
        }
    }

    fn accept_terminal_output(&mut self, text: String, collect: bool) {
        if !collect {
            return self.stage_terminal_output(text);
        }
        let Some(panel) = &mut self.terminal_output else {
            return;
        };
        let Some(row) = panel
            .preview
            .as_ref()
            .and_then(|p| panel.rows.get(p.index?))
        else {
            return;
        };
        if panel.collection.keep(row.run_id(), text, self.input_limit) {
            panel.return_to_list();
            self.status = None;
        }
    }

    fn stage_terminal_output(&mut self, text: String) {
        let local = self.terminal_output.take().is_some_and(|p| p.is_local());
        if self.quote_target().is_some() {
            self.stage_excerpt(if local {
                Attachment::LocalText { local_text: text }
            } else {
                Attachment::TerminalOutput {
                    terminal_output: text,
                }
            });
        } else {
            let limit = self.input_limit;
            // Staging the initial local preview starts the editable draft,
            // but its originating report still belongs to this conversation.
            let report = if local && self.task == Some(Task::LocalText) && self.evidence.is_empty()
            {
                self.folder_return.take()
            } else {
                None
            };
            self.switch_away();
            self.folder_return = report;
            self.input_limit = limit;
            self.set_settings_visible(!self.can_submit() || self.selected_model().is_empty());
            self.pane = None;
            self.source_tab = None;
            self.task = Some(if local {
                Task::LocalText
            } else {
                Task::Explain
            });
            self.set_evidence(Ok(text));
            self.input_edited = true;
        }
        self.status = Some(if local {
            "Diagnostic text staged. Check for secrets and review the destination before sending."
        } else {
            "Open Terminal output staged. Review the text and destination before sending."
        }.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_the_excerpt_retires_old_staging_and_the_limit_restores_the_default() {
        let mut panel = Panel {
            fitted: true,
            ..Default::default()
        };
        let end = panel.staging.clone();
        panel.change_portion(&end, 1);
        assert!(panel.fitted);
        assert!(!Arc::ptr_eq(&end, &panel.staging));
        panel.change_portion(&end, 2);
        assert_eq!(panel.portion, budget::Fit::Start);
        let start = panel.staging.clone();
        panel.change_portion(&start, 2);
        assert_eq!(panel.portion, budget::Fit::Both);
        let both = panel.staging.clone();
        panel.changed_limit();
        panel.change_portion(&both, 1);
        assert!(!panel.fitted);
        assert_eq!(panel.portion, budget::Fit::End);
    }

    #[test]
    fn changing_the_url_retires_the_session_key_and_queued_list_request() {
        let mut panel = Panel::default();
        let first = "https://example.org/first";
        panel.update_setup(Edit::Address(first.into()));
        let old = panel.destination.clone();
        panel.update_setup(Edit::Session(old.clone(), "session-one".into()));
        panel.update_setup(Edit::Key(old.clone(), Zeroizing::new("key-one".into())));
        // A redundant change notification must not erase valid edits.
        panel.update_setup(Edit::Address(first.into()));
        assert!(panel.can_list(&old));
        assert_eq!(panel.session, "session-one");
        assert_eq!(panel.key.as_str(), "key-one");
        assert_eq!(panel.access_label(), "API key and session ID");
        panel.update_setup(Edit::Session(old.clone(), "  ".into()));
        assert_eq!(panel.access_label(), "API key only");

        panel.update_setup(Edit::Address("https://example.org/second".into()));
        assert!(!panel.can_list(&old));
        assert!(panel.session.is_empty() && panel.key.is_empty());
        assert_eq!(panel.access_label(), "No API key or session ID");
        let current = panel.destination.clone();
        panel.update_setup(Edit::Session(current.clone(), "session-two".into()));
        assert_eq!(panel.access_label(), "Session ID only");
        panel.update_setup(Edit::Key(current.clone(), Zeroizing::new("key-two".into())));
        panel.update_setup(Edit::Session(old.clone(), "late-session".into()));
        panel.update_setup(Edit::Key(old.clone(), Zeroizing::new("late-key".into())));
        assert_eq!(panel.session, "session-two");
        assert_eq!(panel.key.as_str(), "key-two");
        assert_eq!(panel.access_label(), "API key and session ID");
        assert!(panel.can_list(&current));

        panel.update_setup(Edit::Address(first.into()));
        assert!(!panel.can_list(&old));
        assert!(panel.session.is_empty() && panel.key.is_empty());
    }

    #[test]
    fn pasted_edits_fit_only_if_the_full_visible_text_fits_the_analysis_editor() {
        let mut preview = Preview {
            index: Some(0),
            status: "done".into(),
            running: false,
            truncated: false,
            original: [0; 32],
            earlier: false,
            text: format!(
                "{}final error",
                "\u{200b}".repeat(openrouter::MAX_INPUT / 4)
            ),
            include_command: false,
        };
        assert!(preview.text.len() < openrouter::MAX_INPUT);
        assert!(preview.plan("", Default::default()).oversized);
        preview.text = "\u{200b}\r\nfinal error".into();
        let plan = preview.plan("", Default::default());
        let visible = plan.selected(false).unwrap();
        assert!(visible.ends_with("\\u{200b}\nfinal error"));
        preview
            .text
            .push_str(&"x".repeat(openrouter::MAX_INPUT - visible.len()));
        let plan = preview.plan("", Default::default());
        let full = plan.selected(false).unwrap();
        assert_eq!(full.len(), openrouter::MAX_INPUT);
        let mut page = PageState::default();
        assert_eq!(page.prepare_text(full), full.replace('\n', "\r"));
        assert!(page.status.is_none());
        preview.text.push('x');
        assert!(preview.plan("", Default::default()).oversized);
    }

    #[test]
    fn late_output_keeps_the_tail_on_a_character_boundary_and_excludes_the_command() {
        let mut preview = Preview::new(
            0,
            Output {
                text: format!(
                    "{}\nfinal error",
                    "界".repeat((openrouter::MAX_INPUT - 16) / 3)
                ),
                status: "done".into(),
                exit_code: Some(2),
                truncated: false,
            },
        );
        let plan = preview.plan("private", Default::default());
        assert!(plan.selected(false).is_none());
        assert!(!preview.truncated);
        let text = plan.selected(true).unwrap();
        assert!(text.contains("exit 2") && text.contains("earlier output omitted"));
        assert!(text.ends_with("\nfinal error") && !text.contains("private"));
        preview.include_command = true;
        assert!(
            preview
                .plan("private", Default::default())
                .selected(true)
                .unwrap()
                .contains("\nCommand\nprivate\n")
        );
        let larger = preview.plan("private", openrouter::InputLimit::CHOICES[3]);
        let complete = larger.selected(false).unwrap();
        assert!(!complete.contains("omitted"));
        assert!(complete.ends_with(&preview.text.replace('\r', "\n")));
        assert!(larger.selected(true).is_none());
    }
}
