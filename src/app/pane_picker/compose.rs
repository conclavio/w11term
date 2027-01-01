//! Keep the next line local until the user explicitly inserts it at a
//! fresh prompt. The picker owns focus. The draft belongs to the login.
use super::*;
use clipboard_paste::Origin;
use w11term::saved_commands::{Commands, Entry};
use w11term::{
    events::{PromptToken, ShellPrompt},
    session::{ClipboardPaste, PendingPaste},
};

#[derive(Default)]
pub(in crate::app) struct Draft {
    text: String,
    // Each path action extends a literal prefix. Keep its byte boundary
    // only, so undo never retains copies of old commands or filenames.
    path_starts: Vec<usize>,
    revision: u64,
    sending: Option<Arc<()>>,
    error: Option<String>,
}

pub enum Action {
    FocusEditor(Arc<()>),
    EditorFocused(Arc<()>),
    Edit(Arc<()>, String),
    UndoPaths(Arc<()>, u64),
    UseSelection(Arc<()>, String),
    // Clicks name the displayed revision. F3 reads the editor after queued text changes.
    Review(Arc<()>, Option<u64>),
    Save(Arc<()>, SaveAction),
    Insert(Arc<()>, PromptToken),
    Delivered(TabId, Arc<()>, Result<(), String>),
}

pub enum SaveAction {
    Begin(u64),
    Name(String),
    Commit(String),
    Cancel,
}

// The picker owns the temporary form. The draft, including its path undo
// stack, remains with the login. Only the explicit commit writes its text.
#[derive(Default)]
pub(super) struct Save {
    form: Option<NameForm>,
    saved: Option<(u64, String)>,
    focus: Option<EditorFocus>,
}

struct EditorFocus {
    _timer: crate::ui_timer::RetryTimer,
    remaining: u8,
}

struct NameForm {
    revision: u64,
    name: String,
    error: Option<String>,
}

impl Save {
    fn update(
        &mut self,
        launch: &mut Arc<()>,
        key: &Arc<()>,
        action: SaveAction,
        draft: &Draft,
        create: impl FnOnce(Entry) -> anyhow::Result<Commands>,
    ) -> Option<Commands> {
        if !Arc::ptr_eq(launch, key) {
            return None;
        }
        let mut result = None;
        match action {
            SaveAction::Begin(revision) => {
                if self.form.is_some() || !draft.can_save(revision) {
                    return None;
                }
                self.saved = None;
                self.form = Some(NameForm {
                    revision,
                    name: String::new(),
                    error: None,
                });
            }
            SaveAction::Name(name) => {
                let form = self.form.as_mut()?;
                form.name = name;
                form.error = None;
                return None;
            }
            SaveAction::Cancel => {
                self.form.take()?;
            }
            SaveAction::Commit(name) => {
                let form = self.form.as_mut()?;
                if name != form.name || name.trim().is_empty() {
                    return None;
                }
                if !draft.can_save(form.revision) {
                    form.error =
                        Some("The draft changed. Cancel and review the command again.".into());
                    return None;
                }
                let entry = Entry {
                    name,
                    text: draft.text.clone(),
                };
                match create(entry) {
                    Ok(commands) => {
                        result = Some(commands);
                        self.saved = Some((
                            form.revision,
                            format!("Saved command · {}", form.name.trim()),
                        ));
                        self.form = None;
                    }
                    Err(error) => {
                        form.error = Some(format!("{error:#}"));
                        return None;
                    }
                }
            }
        }
        // Retire all queued edits, Insert presses and form callbacks from
        // the previous view, even after canceling and reopening the form.
        *launch = Arc::new(());
        result
    }
}

impl Draft {
    fn review_problem(&self, offered: Option<u64>) -> Option<&'static str> {
        if offered.is_some_and(|revision| revision != self.revision) {
            return Some("The draft changed. Review the current line.");
        }
        if self.sending.is_some() {
            return Some("Wait for the current insert to finish.");
        }
        if self.text.trim().is_empty() {
            return Some("Enter a command to review.");
        }
        PendingPaste::edit_error(&self.text)
    }

    fn can_save(&self, revision: u64) -> bool {
        self.review_problem(Some(revision)).is_none()
    }

    pub(in crate::app) fn insert_pending(&self) -> bool {
        self.sending.is_some()
    }

    pub(in crate::app) fn close_revision(&self) -> Option<u64> {
        // Keep a pending insert protected until the original shell accepts it.
        (!self.text.is_empty()).then_some(self.revision)
    }

    #[cfg(test)]
    pub(in crate::app) fn test_edit(&mut self, text: &str) {
        self.edit(text.to_owned());
    }

    fn with_paths(&self, args: &str) -> Result<String, &'static str> {
        if self.sending.is_some() {
            return Err("Wait for the current insert to finish.");
        }
        // These arguments are quoted for a new shell word. Only append after
        // a simple command with literal words, never inside an unfinished
        // quote, a substitution, a comment, or a second shell command.
        // SSH Health quotes the entire executable, escaping apostrophes as '\''.
        static SIMPLE_COMMAND: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(
                r#"\A *(?:[a-zA-Z0-9_./+-]+|'(?:[^']|'\\'')+')(?: (?:[ a-zA-Z0-9_./+,=:@%-]|'[^']*'|"[^"$`!\\]*"|\\['\\])*)?\z"#,
            ).expect("literal shell arguments")
        });
        let prefix = if self.text.is_empty() {
            "ls -ld --"
        } else {
            self.text.as_str()
        };
        if let Some(error) = PendingPaste::edit_error(prefix) {
            return Err(error);
        }
        if !SIMPLE_COMMAND.is_match(prefix) {
            return Err(
                "Start with a simple command and complete any quoted arguments, or use Copy for shell.",
            );
        }
        let separator = if prefix.ends_with(' ') { "" } else { " " };
        let line = format!("{prefix}{separator}{args}");
        if let Some(error) = PendingPaste::edit_error(&line) {
            return Err(error);
        }
        Ok(line)
    }

    fn with_powershell_paths(&self, args: &str) -> Result<String, &'static str> {
        // PowerShell array syntax depends on the parameter. Don't append
        // a comma list to an arbitrary (possibly unfinished) user command.
        if !self.can_seed() {
            return Err("A draft is already open. Use Q to copy the arguments.");
        }
        let line = format!("Get-Item -LiteralPath {args}");
        if let Some(error) = PendingPaste::edit_error(&line) {
            return Err(error);
        }
        Ok(line)
    }

    fn can_seed(&self) -> bool {
        self.text.is_empty() && self.sending.is_none()
    }

    fn use_selection(&mut self, offered: &str, current: Option<String>) {
        if !self.can_seed() {
            return;
        }
        if let Some(line) = current
            && line == offered
            && PendingPaste::edit_error(&line).is_none()
        {
            self.edit(line);
        } else {
            self.error =
                Some("The selection changed. Select one visible command and try again.".into());
        }
    }

    fn edit(&mut self, text: String) {
        if self.sending.is_none() && self.text != text {
            self.path_starts.clear();
            self.text = text;
            self.changed();
        }
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.error = None;
    }

    fn add_path_line(&mut self, line: String) -> bool {
        if self.sending.is_some() || line.len() <= self.text.len() || !line.starts_with(&self.text)
        {
            return false;
        }
        self.path_starts.push(self.text.len());
        self.text = line;
        self.changed();
        true
    }

    fn undo_paths(&mut self, revision: u64) -> bool {
        if self.sending.is_some() || revision != self.revision {
            return false;
        }
        let Some(start) = self.path_starts.pop() else {
            return false;
        };
        self.text.truncate(start);
        self.changed();
        true
    }

    fn delivered(&mut self, id: &Arc<()>, result: Result<(), String>) -> bool {
        if !self
            .sending
            .as_ref()
            .is_some_and(|key| Arc::ptr_eq(key, id))
        {
            return false;
        }
        self.sending = None;
        self.error = result.err();
        if self.error.is_some() {
            return false;
        }
        self.edit(String::new());
        true
    }
}

impl Picker {
    // Replacing a focused button can move WinUI focus to the title bar while
    // it lays out the new editor. Retry across UI ticks, never on a worker
    // that can be busy with SSH tasks. Each form change retires its launch.
    fn focus_replacement_editor(&mut self, ctx: &ComponentContext<TerminalApp>) {
        const AFTER_LAYOUT_MS: u32 = 40;
        let sender = ctx.sender();
        let key = self.launch.clone();
        self.draft_save.focus =
            crate::ui_timer::RetryTimer::with_next_delay(AFTER_LAYOUT_MS, move || {
                sender.send(Message::Draft(Action::FocusEditor(key.clone())));
                AFTER_LAYOUT_MS
            })
            .ok()
            .map(|timer| EditorFocus {
                _timer: timer,
                remaining: 5,
            });
    }

    fn focus_editor_tick(&mut self, key: Arc<()>, ctx: &ComponentContext<TerminalApp>) {
        let Some(pending) = self.draft_save.focus.as_mut() else {
            return;
        };
        pending.remaining -= 1;
        if pending.remaining == 0 {
            self.draft_save.focus = None;
        }
        let _ = self.input.request_bring_into_view();
        let sender = ctx.sender();
        let _ = self.input.request_focus_result(move |result| {
            if result.unwrap_or(false) {
                sender.send(Message::Draft(Action::EditorFocused(key.clone())));
            }
        });
    }

    pub(in crate::app) fn composing(&self) -> bool {
        matches!(self.mode, Mode::Compose(_))
    }

    pub(super) fn draft_view(
        &self,
        origin: Origin,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(live) = app.draft_pane(origin) else {
            return View::empty();
        };
        let draft = &live.draft;
        if let Some(form) = &self.draft_save.form {
            let edit = self.launch.clone();
            let save = self.launch.clone();
            let cancel = self.launch.clone();
            let offered = form.name.clone();
            let content = StackPanel::new().spacing(8.).children((
                TextBlock::new().text(format!("Save as command · Pane {}", origin.pane)),
                TextBlock::new()
                    .text(concat!(
                        "This line will be stored in plaintext in saved-commands.json. ",
                        "Remove passwords, keys and other secrets first."
                    ))
                    .text_wrapping(TextWrapping::Wrap),
                ScrollViewer::new().max_height(156.).content(
                    TextBlock::new()
                        .text(&draft.text)
                        .text_wrapping(TextWrapping::Wrap),
                ),
                saved_commands::name_form_with_input(
                    &form.name,
                    ctx.callback(move |name| {
                        Message::Draft(Action::Save(edit.clone(), SaveAction::Name(name)))
                    }),
                    ctx.callback(move |_| {
                        Message::Draft(Action::Save(
                            save.clone(),
                            SaveAction::Commit(offered.clone()),
                        ))
                    }),
                    ctx.callback(move |_| {
                        Message::Draft(Action::Save(cancel.clone(), SaveAction::Cancel))
                    }),
                    Some((&self.input, app.keyboard.draft_tag())),
                ),
                TextBlock::new()
                    .text(
                        form.error
                            .as_deref()
                            .unwrap_or("Esc to return to the draft"),
                    )
                    .text_wrapping(TextWrapping::Wrap),
            ));
            return Self::overlay(
                ScrollViewer::new()
                    .max_height((app.window_height - 68.).max(90.))
                    .content(content),
                (app.width - 32.).clamp(1., 740.),
            );
        }
        let edit = self.launch.clone();
        let insert = self.launch.clone();
        let save = self.launch.clone();
        let revision = draft.revision;
        let review =
            if live.session.is_direct_ssh_shell() {
                let key = self.launch.clone();
                let reason = app.draft_review_problem(origin, draft, Some(revision));
                title_tools::button("Review command draft in SSH scratchpad")
                    .grid_column(2)
                    .width(32.)
                    .height(32.)
                    .is_enabled(reason.is_none())
                    .on_click(ctx.callback(move |_| {
                        Message::Draft(Action::Review(key.clone(), Some(revision)))
                    }))
                    .content(FontIcon::new().glyph("\u{e768}"))
                    .tooltip_with(title_tools::below(
                        reason.unwrap_or("Review a copy in SSH scratchpad · F3"),
                    ))
            } else {
                View::empty()
            };
        let prompt = app.insert_prompt(origin);
        let notice = match &prompt {
            Err(reason) => *reason,
            Ok(_) => "Enter inserts without running. Press Enter again in the terminal to run.",
        };
        let saved = self
            .draft_save
            .saved
            .as_ref()
            .filter(|(saved, _)| *saved == revision && !draft.insert_pending())
            .map_or_else(View::empty, |(_, message)| {
                TextBlock::new()
                    .text(message)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            });
        let ready = prompt.ok();
        let accessory = if !draft.path_starts.is_empty() {
            let key = self.launch.clone();
            Button::new()
                .grid_column(1)
                .automation_name("Undo paths")
                .is_enabled(draft.sending.is_none())
                .on_click(
                    ctx.callback(move |_| Message::Draft(Action::UndoPaths(key.clone(), revision))),
                )
                .content("Undo paths")
        } else if draft.can_seed()
            && let Some(line) = app.draft_selection(origin)
        {
            let key = self.launch.clone();
            Button::new()
                .grid_column(1)
                .automation_name("Use selection")
                .on_click(ctx.callback(move |_| {
                    Message::Draft(Action::UseSelection(key.clone(), line.clone()))
                }))
                .content("Use selection")
        } else {
            View::empty()
        };
        Self::overlay(
            StackPanel::new().spacing(8.).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        TextBlock::new()
                            .text(format!("Compose command · Pane {}", origin.pane))
                            .vertical_alignment(VerticalAlignment::Center),
                        TextBlock::new()
                            .grid_column(1)
                            .text("Esc to keep draft")
                            .vertical_alignment(VerticalAlignment::Center),
                    )),
                TextBox::new()
                    .element_ref(&self.input)
                    .automation_id(app.keyboard.draft_tag())
                    .automation_name("Command draft")
                    .placeholder_text("Type the next command")
                    .is_enabled(draft.sending.is_none())
                    .accepts_return(true)
                    .text_wrapping(TextWrapping::Wrap)
                    .min_height(60.)
                    .max_height(156.)
                    .text(&draft.text)
                    .on_text_changed(
                        ctx.callback(move |text| Message::Draft(Action::Edit(edit.clone(), text))),
                    ),
                saved,
                TextBlock::new()
                    .text(draft.error.as_deref().unwrap_or(notice))
                    .text_wrapping(TextWrapping::Wrap),
                Grid::new()
                    .columns([
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .column_spacing(6.)
                    .children((
                        accessory,
                        review,
                        title_tools::button("Save as command…")
                            .grid_column(3)
                            .width(32.)
                            .height(32.)
                            .is_enabled(draft.can_save(revision))
                            .on_click(ctx.callback(move |_| {
                                Message::Draft(Action::Save(
                                    save.clone(),
                                    SaveAction::Begin(revision),
                                ))
                            }))
                            .content(FontIcon::new().glyph("\u{e74e}"))
                            .tooltip_with(title_tools::below("Save as command…")),
                        Button::new()
                            .grid_column(4)
                            .automation_name("Insert draft into prompt")
                            .is_enabled(ready.is_some())
                            .on_click(ctx.callback(move |_| match ready {
                                Some(prompt) => {
                                    Message::Draft(Action::Insert(insert.clone(), prompt))
                                }
                                None => Message::ControlIdle,
                            }))
                            .content("Insert"),
                    )),
            )),
            (app.width - 32.).clamp(1., 740.),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn hidden_command_draft(&self, id: TabId) -> Option<Origin> {
        let Page::Terminal(live) = &self.tabs.get(id)?.page else {
            return None;
        };
        if live.draft.close_revision().is_none() || !live.can_resume_draft() {
            return None;
        }
        let connection = live.connection_generation;
        if live.session.frames.load().connection_generation != connection {
            return None;
        }
        Some(Origin {
            pane: live.session.pane_id,
            group: self.tabs.group_id(id)?,
            connection,
        })
    }

    pub(in crate::app) fn resume_command_draft(
        &mut self,
        id: TabId,
        origin: Origin,
        ctx: &ComponentContext<Self>,
    ) {
        if self.can_open_window_dialog()
            && self.hidden_command_draft(id) == Some(origin)
            && self.picker.as_ref().is_some_and(|picker| {
                picker.mode == Mode::Commands(Search::ReviewedDrafts)
                    && picker.command_drafts.contains(&(id, origin))
            })
        {
            self.focus_command_draft(id, origin, ctx);
        } else {
            self.refresh_open_commands();
            self.focus_picker_input(0, ctx);
        }
    }

    pub(in crate::app) fn focus_command_draft(
        &mut self,
        id: TabId,
        origin: Origin,
        ctx: &ComponentContext<Self>,
    ) {
        self.focus_picker_leaf(id, ctx);
        self.open_command_draft(Some(origin), ctx);
    }

    fn draft_pane(&self, origin: Origin) -> Option<&LiveTab> {
        if self.paste_origin() != Some(origin) || origin.connection == 0 {
            return None;
        }
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        (live.connection_generation == origin.connection).then_some(live)
    }

    pub(in crate::app) fn can_compose(&self, origin: Option<Origin>) -> bool {
        origin
            .and_then(|o| self.draft_pane(o))
            .is_some_and(LiveTab::can_resume_draft)
    }

    fn draft_selection(&self, origin: Origin) -> Option<String> {
        let live = self.draft_pane(origin)?;
        let frame = live.session.frames.load();
        if frame.connection_generation != origin.connection || !live.can_edit_draft() {
            return None;
        }
        Self::selected_command(&self.terminal_selection(live, &frame)?, &frame)
    }

    fn selected_command(
        selection: &Selection,
        frame: &w11term::terminal::Snapshot,
    ) -> Option<String> {
        selection
            .visible_logical_line(frame, 4096)
            .filter(|line| PendingPaste::edit_error(line).is_none())
    }

    pub(in crate::app) fn copy_draft_line(
        &self,
        pane: TabId,
        mut selection: Selection,
        frame: &w11term::terminal::Snapshot,
    ) -> Result<(Origin, String), &'static str> {
        let origin = self
            .paste_origin()
            .filter(|origin| {
                self.tabs.active_id() == Some(pane)
                    && origin.connection == frame.connection_generation
            })
            .ok_or("The connection changed")?;
        let live = self.empty_draft_pane(origin)?;
        if self.picker.is_some() || self.switcher.is_some() || !self.can_open_window_dialog() {
            return Err("Close the current dialog before composing");
        }
        let line = Self::selected_command(&selection, frame)
            .ok_or("Select one fully visible command of up to 4,096 bytes")?;
        selection.observe(frame);
        let latest = live.session.frames.load();
        if latest.connection_generation != origin.connection {
            return Err("The connection changed");
        }
        if Self::selected_command(&selection, &latest).as_ref() != Some(&line) {
            return Err("The selection changed. Select the command again");
        }
        Ok((origin, line))
    }

    pub(in crate::app) fn empty_draft_pane(
        &self,
        origin: Origin,
    ) -> Result<&LiveTab, &'static str> {
        let live = self
            .draft_pane(origin)
            .filter(|live| live.can_edit_draft())
            .ok_or("Compose requires the original SSH shell or integrated PowerShell.")?;
        if !live.draft.can_seed() {
            return Err("Draft already has text · Esc to exit, then reopen Compose command");
        }
        Ok(live)
    }

    pub(in crate::app) fn open_seeded_draft(
        &mut self,
        origin: Origin,
        line: String,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some()
            || self.empty_draft_pane(origin).is_err()
            || PendingPaste::edit_error(&line).is_some()
        {
            return;
        }
        if let Some(draft) = self.open_draft_editor(origin, ctx) {
            draft.edit(line);
        }
    }

    pub(in crate::app) fn open_path_draft(
        &mut self,
        pane: u64,
        generation: u64,
        args: &str,
        ctx: &ComponentContext<Self>,
    ) -> Result<(), &'static str> {
        let origin = self
            .paste_origin()
            .filter(|origin| origin.pane == pane && origin.connection == generation)
            .ok_or("Reopen Files on the original SSH connection.")?;
        let live = self
            .draft_pane(origin)
            .filter(|live| live.session.is_direct_ssh_shell() && live.can_edit_draft())
            .ok_or("Compose requires the original connected SSH shell.")?;
        let line = live.draft.with_paths(args)?;
        if self.picker.is_some() || !self.can_open_window_dialog() {
            return Err("Close the other dialog first.");
        }
        self.show_path_draft_line(origin, line, ctx)
            .then_some(())
            .ok_or("The SSH connection changed. Reopen Files.")
    }

    pub(in crate::app) fn show_path_draft_line(
        &mut self,
        origin: Origin,
        line: String,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        self.open_draft_editor(origin, ctx)
            .is_some_and(|draft| draft.add_path_line(line))
    }

    fn open_draft_editor(
        &mut self,
        origin: Origin,
        ctx: &ComponentContext<Self>,
    ) -> Option<&mut Draft> {
        self.open_command_draft(Some(origin), ctx);
        let (tab, target) = self.draft_target(&self.picker.as_ref()?.launch)?;
        if target != origin {
            return None;
        }
        let Page::Terminal(live) = &mut self.tabs.get_mut(tab)?.page else {
            return None;
        };
        Some(&mut live.draft)
    }

    fn insert_prompt(&self, origin: Origin) -> Result<PromptToken, &'static str> {
        let live = self.draft_pane(origin).ok_or("The connection changed.")?;
        let draft = &live.draft;
        if draft.sending.is_some() {
            return Err("Inserting…");
        }
        let events = &live.session.events;
        if events.shell_generation() != Some(origin.connection) {
            return Err("This shell has disconnected. Copy your draft before reconnecting.");
        }
        if self.broadcast_typing.is_some() {
            return Err("Turn off broadcast typing before inserting.");
        }
        if live.read_only.get() {
            return Err("This pane is read-only.");
        }
        if !self.can_open_window_dialog()
            || self.switcher.is_some()
            || live.files.awaiting_native_result()
            || live.files.filter_editing()
            || !live.find_available()
            || self
                .outgoing
                .as_ref()
                .is_some_and(|t| t.includes_group(origin.group))
        {
            return Err("Return to the original shell before inserting.");
        }
        if !draft.text.is_empty()
            && let Some(error) = PendingPaste::edit_error(&draft.text)
        {
            return Err(error);
        }
        if live.session.frames.load().alternate || !events.idle_shell(origin.connection) {
            return Err("Waiting for the shell prompt. You can keep editing.");
        }
        let prompt = match events.shell_prompt() {
            Some(ShellPrompt::Ready(token)) => token,
            Some(ShellPrompt::InUse) => {
                return Err("Return to a fresh empty prompt before inserting.");
            }
            _ => return Err("Waiting for an empty prompt from shell integration (OSC 133)."),
        };
        if draft.text.is_empty() {
            return Err("Draft one line here. Insert leaves it at the prompt for review.");
        }
        Ok(prompt)
    }

    pub(in crate::app) fn open_command_draft(
        &mut self,
        origin: Option<Origin>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        if let Some(origin) = origin
            && self.can_compose(Some(origin))
            && self.can_open_window_dialog()
        {
            self.start_picker(Mode::Compose(origin), ctx);
        } else {
            // A keyboard shortcut takes ownership before the overlay mounts.
            self.keyboard.set_picker(None);
        }
    }

    pub(in crate::app) fn hide_command_draft(&mut self, epoch: u64, ctx: &ComponentContext<Self>) {
        if self.keyboard.current_picker(epoch)
            && let Some(picker) = self.picker.as_ref().filter(|picker| picker.composing())
        {
            if picker.draft_save.form.is_some() {
                self.edit_command_draft(
                    Action::Save(picker.launch.clone(), SaveAction::Cancel),
                    ctx,
                );
            } else {
                self.close_picker(ctx);
            }
        }
    }

    // The scratchpad uses a separate SSH channel. A fresh interactive prompt
    // is only required for Insert, never to review a local copy.
    fn draft_review_problem(
        &self,
        origin: Origin,
        draft: &Draft,
        offered: Option<u64>,
    ) -> Option<&'static str> {
        draft.review_problem(offered).or_else(|| {
            if self.saved_command_origin() != Some(origin) {
                return Some("Return to the original writable SSH pane.");
            }
            self.new_checks_problem(origin, 1)
        })
    }

    pub(in crate::app) fn request_draft_review(&self, epoch: u64, ctx: &ComponentContext<Self>) {
        if self.keyboard.current_picker(epoch)
            && let Some(picker) = self.picker.as_ref().filter(|p| p.composing())
            && picker.draft_save.form.is_none()
        {
            ctx.sender()
                .send(Message::Draft(Action::Review(picker.launch.clone(), None)));
        }
    }

    pub(in crate::app) fn request_draft_insert(&self, epoch: u64, ctx: &ComponentContext<Self>) {
        if self.keyboard.current_picker(epoch)
            && let Some(picker) = &self.picker
            && picker.draft_save.form.is_none()
            && let Mode::Compose(origin) = picker.mode
            && let Some(live) = self.draft_pane(origin)
            && let Some(ShellPrompt::Ready(prompt)) = live.session.events.shell_prompt()
        {
            // Process a native TextChanged queued alongside Enter first.
            ctx.sender().send(Message::Draft(Action::Insert(
                picker.launch.clone(),
                prompt,
            )));
        }
    }

    pub(in crate::app) fn edit_command_draft(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::FocusEditor(key) => {
                if let Some(picker) = self
                    .picker
                    .as_mut()
                    .filter(|p| Arc::ptr_eq(&p.launch, &key))
                {
                    picker.focus_editor_tick(key, ctx);
                }
            }
            Action::EditorFocused(key) => {
                if let Some(picker) = self
                    .picker
                    .as_mut()
                    .filter(|p| Arc::ptr_eq(&p.launch, &key))
                {
                    picker.draft_save.focus = None;
                }
            }
            Action::Delivered(tab, key, result) => {
                if let Some(Page::Terminal(live)) = self.tabs.get_mut(tab).map(|t| &mut t.page)
                    && live.draft.delivered(&key, result)
                    && self.tabs.active_id() == Some(tab)
                    && self
                        .picker
                        .as_ref()
                        .is_some_and(|p| Arc::ptr_eq(&p.launch, &key))
                {
                    self.clear_selection();
                    self.close_picker(ctx);
                } else if self.draft_target(&key).is_some() {
                    self.focus_picker_input(0, ctx);
                }
            }
            Action::Edit(key, text) => {
                if let Some((tab, _)) = self.draft_target(&key)
                    && let Some(Page::Terminal(live)) = self.tabs.get_mut(tab).map(|t| &mut t.page)
                {
                    live.draft.edit(text);
                }
            }
            Action::UndoPaths(key, revision) => {
                if let Some((tab, _)) = self.draft_target(&key)
                    && let Some(Page::Terminal(live)) = self.tabs.get_mut(tab).map(|t| &mut t.page)
                    && live.draft.undo_paths(revision)
                {
                    self.focus_picker_input(0, ctx);
                }
            }
            Action::UseSelection(key, offered) => {
                if let Some((tab, origin)) = self.draft_target(&key) {
                    // A queued click must not substitute newer terminal output.
                    let current = self.draft_selection(origin);
                    if let Some(Page::Terminal(live)) = self.tabs.get_mut(tab).map(|t| &mut t.page)
                    {
                        live.draft.use_selection(&offered, current);
                        self.focus_picker_input(0, ctx);
                    }
                }
            }
            Action::Review(key, offered) => {
                let Some((_, origin)) = self.draft_target(&key) else {
                    return;
                };
                let Some(live) = self.draft_pane(origin) else {
                    return;
                };
                if !live.session.is_direct_ssh_shell()
                    || self
                        .draft_review_problem(origin, &live.draft, offered)
                        .is_some()
                {
                    return;
                }
                let line = live.draft.text.clone();
                self.close_picker(ctx);
                self.review_saved_checks(origin, &[line], ctx);
            }
            Action::Save(key, action) => {
                let Some((tab, _)) = self.draft_picker_target(&key) else {
                    return;
                };
                let Some(Page::Terminal(live)) = self.tabs.get_mut(tab).map(|t| &mut t.page) else {
                    return;
                };
                let picker = self.picker.as_mut().unwrap();
                if let Some(commands) = picker.draft_save.update(
                    &mut picker.launch,
                    &key,
                    action,
                    &live.draft,
                    saved_commands::create,
                ) {
                    self.saved_commands = commands;
                    live.draft.error = None;
                }
                if !Arc::ptr_eq(&key, &picker.launch) {
                    picker.input = ElementRef::new();
                    self.keyboard
                        .set_draft_saving(picker.draft_save.form.is_some());
                    picker.focus_replacement_editor(ctx);
                    if picker.draft_save.focus.is_none() {
                        self.focus_picker_input(0, ctx);
                    }
                }
            }
            Action::Insert(key, prompt) => self.insert_draft(key, prompt, ctx),
        }
    }

    fn draft_target(&self, key: &Arc<()>) -> Option<(TabId, Origin)> {
        if self.picker.as_ref()?.draft_save.form.is_some() {
            return None;
        }
        self.draft_picker_target(key)
    }

    fn draft_picker_target(&self, key: &Arc<()>) -> Option<(TabId, Origin)> {
        let picker = self
            .picker
            .as_ref()
            .filter(|p| Arc::ptr_eq(&p.launch, key))?;
        let Mode::Compose(origin) = picker.mode else {
            return None;
        };
        self.draft_pane(origin)?;
        Some((self.tabs.active_id()?, origin))
    }

    fn insert_draft(&mut self, key: Arc<()>, prompt: PromptToken, ctx: &ComponentContext<Self>) {
        let Some((tab, origin)) = self.draft_target(&key) else {
            return;
        };
        let checked = self.insert_prompt(origin).and_then(|p| {
            (p == prompt)
                .then_some(prompt)
                .ok_or("The prompt changed. Check the pane and try again.")
        });
        let Some(Page::Terminal(live)) = self.tabs.get_mut(tab).map(|t| &mut t.page) else {
            return;
        };
        let draft = &mut live.draft;
        if draft.sending.is_some() {
            return;
        }
        let prompt = match checked {
            Ok(prompt) => prompt,
            Err(reason) => {
                draft.error = Some(reason.into());
                return;
            }
        };
        let (reply, ack) = tokio::sync::oneshot::channel();
        let request = ClipboardPaste::InsertDraft {
            text: draft.text.clone(),
            prompt,
        };
        if live
            .session
            .input
            .send(Command::ClipboardPaste(request, reply))
            .is_err()
        {
            draft.error = Some("The shell closed before insertion.".into());
            return;
        }
        draft.sending = Some(key.clone());
        draft.error = None;
        const UNKNOWN: &str = "Check the prompt before retrying. Insertion could not be confirmed.";
        let failed = Message::Draft(Action::Delivered(tab, key.clone(), Err(UNKNOWN.into())));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = match ack.blocking_recv() {
                    Ok(Ok(None)) => Ok(()),
                    Ok(Err(error)) => Err(error),
                    _ => Err(UNKNOWN.into()),
                };
                Message::Draft(Action::Delivered(tab, key, result))
            },
            failed,
        );
    }
}

impl LiveTab {
    pub(in crate::app) fn can_draft_paths(&self) -> bool {
        self.can_edit_draft()
            && self.draft.sending.is_none()
            && (self.session.is_direct_ssh_shell() || self.draft.can_seed())
    }

    pub(in crate::app) fn hint_draft_line(&self, args: &str) -> Result<String, &'static str> {
        if !self.can_edit_draft() {
            return Err("Compose requires a connected SSH shell or integrated PowerShell.");
        }
        if self.session.is_direct_ssh_shell() {
            self.draft.with_paths(args)
        } else {
            self.draft.with_powershell_paths(args)
        }
    }

    // A shell can exit while a draft is hidden. Allow local recovery until
    // the next connection clears it. Insert still requires a live prompt.
    fn can_resume_draft(&self) -> bool {
        self.can_edit_draft() || (self.find_available() && self.draft.close_revision().is_some())
    }

    fn can_edit_draft(&self) -> bool {
        self.find_available()
            && self.session.events.shell_generation() == Some(self.connection_generation)
            && (self.session.is_direct_ssh_shell()
                || w11term::session::integrated_powershell(&self.source))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_review_requires_the_offered_line_and_preserves_path_undo() {
        let mut draft = Draft::default();
        assert!(draft.review_problem(None).is_some());
        draft.test_edit("  cat  ");
        let before = draft.revision;
        assert!(draft.add_path_line("  cat  '/tmp/test file'".into()));
        let current = draft.revision;
        assert!(draft.review_problem(Some(before)).is_some());
        assert_eq!(draft.review_problem(Some(current)), None);
        assert_eq!(draft.review_problem(None), None);
        assert_eq!(draft.text, "  cat  '/tmp/test file'");
        assert!(draft.undo_paths(current));
        assert_eq!(draft.text, "  cat  ");
        assert!(draft.review_problem(Some(current)).is_some());
        draft.sending = Some(Arc::new(()));
        assert!(draft.review_problem(None).is_some());
    }

    #[test]
    fn saving_exact_draft_requires_a_current_form_and_preserves_path_undo() {
        use SaveAction::*;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved-commands.json");
        let create = |entry| Commands::update(&path, None, Some(entry));
        let mut draft = Draft::default();
        draft.test_edit("  cat  ");
        let line = "  cat  '/tmp/a b'";
        assert!(draft.add_path_line(line.into()));
        let revision = draft.revision;
        let mut save = Save::default();
        let mut launch = Arc::new(());
        let editor = launch.clone();
        save.update(&mut launch, &editor, Begin(revision), &draft, create);
        let first = launch.clone();
        assert!(!Arc::ptr_eq(&first, &editor));
        save.update(&mut launch, &first, Name("Old".into()), &draft, create);
        save.update(&mut launch, &first, Cancel, &draft, create);
        assert!(save.form.is_none());
        let reopened = launch.clone();
        assert!(!Arc::ptr_eq(&first, &reopened));
        save.update(&mut launch, &editor, Begin(revision), &draft, create);
        assert!(save.form.is_none());
        save.update(&mut launch, &reopened, Begin(revision), &draft, create);
        let second = launch.clone();
        save.update(&mut launch, &second, Name("Old".into()), &draft, create);
        save.update(&mut launch, &first, Commit("Old".into()), &draft, create);
        save.update(&mut launch, &second, Name("Log".into()), &draft, create);
        save.update(&mut launch, &second, Commit("Old".into()), &draft, create);
        assert!(!path.exists());
        let commands = save
            .update(&mut launch, &second, Commit("Log".into()), &draft, create)
            .unwrap();
        assert_eq!(commands.entries()[0].text, line);
        assert_eq!(commands.entries()[0].name, "Log");
        assert!(save.form.is_none());
        assert!(!Arc::ptr_eq(&second, &launch));
        assert_eq!(draft.close_revision(), Some(revision));
        assert_eq!(draft.text, line);
        assert!(draft.undo_paths(revision));
        assert_eq!(draft.text, "  cat  ");
        assert_eq!(Commands::load(&path).unwrap().entries(), commands.entries());
    }

    #[test]
    fn failed_saves_stay_editable_and_recheck_the_reviewed_line() {
        use SaveAction::*;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved-commands.json");
        let create = |entry| Commands::update(&path, None, Some(entry));
        let mut draft = Draft::default();
        for invalid in ["", "  ", "pwd\nls", "echo \u{202e}x", &"x".repeat(4097)] {
            draft.test_edit(invalid);
            assert!(!draft.can_save(draft.revision));
        }
        draft.test_edit("ls");
        let review = draft.revision;
        draft.sending = Some(Arc::new(()));
        assert!(!draft.can_save(review));
        draft.sending = None;
        let original = create(Entry {
            name: "Status".into(),
            text: "date".into(),
        })
        .unwrap();
        let mut save = Save::default();
        let editor = Arc::new(());
        let mut launch = editor.clone();
        save.update(&mut launch, &editor, Begin(review), &draft, create);
        let form = launch.clone();
        for name in ["status".to_owned(), "n".repeat(81)] {
            save.update(&mut launch, &form, Name(name.clone()), &draft, create);
            assert!(save.form.as_ref().unwrap().error.is_none());
            assert!(
                save.update(&mut launch, &form, Commit(name), &draft, create)
                    .is_none()
            );
            assert!(save.form.as_ref().unwrap().error.is_some());
        }
        save.update(&mut launch, &form, Name("Files".into()), &draft, create);
        draft.test_edit("changed");
        draft.test_edit("ls");
        assert!(
            save.update(&mut launch, &form, Commit("Files".into()), &draft, create)
                .is_none()
        );
        assert!(save.form.as_ref().unwrap().error.is_some());
        assert_eq!(Commands::load(&path).unwrap().entries(), original.entries());
    }

    #[test]
    fn powershell_draft_preserves_literal_arrays_and_never_overwrites_a_line() {
        let mut draft = Draft::default();
        let args = r"'C:\A [1]', 'C:\it''s $env'";
        assert_eq!(
            draft.with_powershell_paths(args).unwrap(),
            format!("Get-Item -LiteralPath {args}")
        );
        assert!(draft.with_powershell_paths(&"a".repeat(4096)).is_err());
        draft.test_edit("Get-Content");
        assert!(draft.with_powershell_paths(args).is_err());
        assert_eq!(draft.text, "Get-Content");
        draft.test_edit("");
        draft.sending = Some(Arc::new(()));
        assert!(draft.with_powershell_paths(args).is_err());
    }

    #[test]
    fn close_revision_tracks_edits_and_protects_a_pending_or_failed_insert() {
        let mut draft = Draft::default();
        assert_eq!(draft.close_revision(), None);
        draft.test_edit("ls");
        let before = draft.close_revision().unwrap();
        draft.test_edit("ls");
        assert_eq!(draft.close_revision(), Some(before));
        draft.test_edit("ls -ld");
        draft.test_edit("ls");
        assert_ne!(draft.close_revision(), Some(before));
        let request = Arc::new(());
        draft.sending = Some(request.clone());
        assert!(draft.insert_pending());
        assert!(draft.close_revision().is_some());
        assert!(!draft.delivered(&request, Err("prompt changed".into())));
        assert!(!draft.insert_pending());
        assert!(draft.close_revision().is_some());
        draft.sending = Some(request.clone());
        assert!(draft.delivered(&request, Ok(())));
        assert!(!draft.insert_pending());
        assert_eq!(draft.close_revision(), None);
        draft.test_edit(" ");
        assert!(draft.close_revision().is_some());
        draft.test_edit("");
        assert!(draft.close_revision().is_none());
    }

    #[test]
    fn paths_start_as_arguments_then_append_without_reinterpreting_quoted_names() {
        let mut draft = Draft::default();
        let path = r"/home/a user's $d ; echo [*] \雪\";
        let quoted = w11term::ssh::posix_shell_path(path).unwrap();
        let line = draft.with_paths(&quoted).unwrap();
        assert_eq!(line, format!("ls -ld -- {quoted}"));
        draft.edit(format!(r#"grep -n "missing text" {quoted}  "#));
        let next = draft.with_paths("/tmp/a '/tmp/b c'").unwrap();
        assert_eq!(
            shlex::split(&next).unwrap(),
            ["grep", "-n", "missing text", path, "/tmp/a", "/tmp/b c"]
        );
        assert!(next.starts_with(&draft.text));
        draft.edit("stat".into());
        assert_eq!(draft.with_paths("/tmp").unwrap(), "stat /tmp");
    }

    #[test]
    fn undo_paths_removes_one_batch_without_reparsing_or_losing_trailing_spaces() {
        let mut draft = Draft::default();
        let original = "grep '雪'  ";
        draft.edit(original.into());
        let first = draft.with_paths("'/a b' /second").unwrap();
        assert!(draft.add_path_line(first.clone()));
        let earlier = draft.revision;
        // A native TextChanged echo of the current value is not an edit.
        draft.edit(first.clone());
        let second = draft.with_paths("/last").unwrap();
        assert!(draft.add_path_line(second.clone()));
        let latest = draft.revision;
        assert!(!draft.undo_paths(earlier));
        assert_eq!(draft.text, second);
        assert!(draft.undo_paths(latest));
        assert_eq!(draft.text, first);
        assert_ne!(draft.close_revision(), Some(earlier));
        assert!(!draft.undo_paths(latest));
        assert!(draft.undo_paths(draft.revision));
        assert_eq!(draft.text, original);
        assert!(draft.close_revision().is_some());
        assert!(!draft.undo_paths(draft.revision));
    }

    #[test]
    fn undo_paths_can_remove_the_default_command_but_never_a_manual_edit() {
        for line in [
            Draft::default().with_paths("/one /two").unwrap(),
            Draft::default()
                .with_powershell_paths(r"'C:\a', 'C:\b'")
                .unwrap(),
        ] {
            let mut draft = Draft::default();
            assert!(draft.add_path_line(line.clone()));
            assert!(draft.undo_paths(draft.revision));
            assert_eq!(draft.close_revision(), None);
            assert!(draft.can_seed());
            assert!(draft.add_path_line(line.clone()));
            let revision = draft.revision;
            draft.edit("changed".into());
            draft.edit(line.clone());
            assert!(!draft.undo_paths(revision));
            assert!(!draft.undo_paths(draft.revision));
            assert_eq!(draft.text, line);
        }
    }

    #[test]
    fn undo_paths_respects_delivery_and_never_replaces_an_unrelated_command() {
        let mut draft = Draft::default();
        draft.edit("cat".into());
        assert!(!draft.add_path_line("ls -l /a".into()));
        assert_eq!(draft.text, "cat");
        let line = draft.with_paths("/a").unwrap();
        assert!(draft.add_path_line(line));
        let key = Arc::new(());
        draft.sending = Some(key.clone());
        assert!(!draft.undo_paths(draft.revision));
        assert!(!draft.delivered(&key, Err("shell closed".into())));
        assert!(draft.undo_paths(draft.revision));
        assert_eq!(draft.text, "cat");
        assert!(draft.error.is_none());
        assert!(draft.add_path_line("cat /b".into()));
        draft.sending = Some(key.clone());
        assert!(draft.delivered(&key, Ok(())));
        assert!(draft.can_seed());
        assert!(!draft.undo_paths(draft.revision));
    }

    #[test]
    fn paths_append_to_a_quoted_process_command_and_undo_to_the_exact_seed() {
        for executable in ["worker", "/opt/a team's tools/worker", "'"] {
            let args = [executable, "--flag", "a'b", "", "$(literal)"];
            let seed = args
                .iter()
                .map(|s| w11term::ssh::posix_shell_argument(s).unwrap())
                .collect::<Vec<_>>()
                .join(" ");
            let mut draft = Draft::default();
            draft.edit(seed.clone());
            let line = draft.with_paths("'/etc/a b'").unwrap();
            assert_eq!(
                shlex::split(&line).unwrap(),
                [executable, "--flag", "a'b", "", "$(literal)", "/etc/a b"]
            );
            assert!(draft.add_path_line(line));
            assert!(draft.undo_paths(draft.revision));
            assert_eq!(draft.text, seed);
            assert!(!draft.undo_paths(draft.revision));
        }
    }

    #[test]
    fn paths_never_clobber_a_pending_incomplete_or_overflowing_draft() {
        let mut draft = Draft::default();
        for prefix in [
            " ",
            "grep 'oops",
            "''",
            "'incomplete",
            "'worker'$(date)",
            "'worker' &&",
            "'worker' 'unfinished",
            "cat \\",
            "echo #",
            "ls;",
            "ls &&",
            "echo $(",
            "cmd \"",
            "cmd \"$(echo hi)\"",
            "cat\nls",
            "cat '\u{202e}'",
        ] {
            draft.edit(prefix.into());
            assert!(draft.with_paths("/tmp").is_err(), "{prefix:?}");
            assert_eq!(draft.text, prefix);
        }
        draft.edit("cat".into());
        let path = format!("/{}", "é".repeat(2045));
        assert_eq!(draft.with_paths(&format!("{path}a")).unwrap().len(), 4096);
        assert!(draft.with_paths(&format!("{path}é")).is_err());
        draft.sending = Some(Arc::new(()));
        assert!(draft.with_paths("/tmp").is_err());
        assert_eq!(draft.text, "cat");
    }

    #[test]
    fn history_cannot_replace_a_hidden_or_pending_draft() {
        let mut draft = Draft::default();
        assert!(draft.can_seed());
        draft.edit(" ".into());
        assert!(!draft.can_seed());
        draft.edit(String::new());
        assert!(draft.can_seed());
        draft.sending = Some(Arc::new(()));
        assert!(!draft.can_seed());
    }

    #[test]
    fn selection_never_overwrites_edits_or_accepts_changed_or_hidden_input() {
        let mut draft = Draft::default();
        draft.use_selection("ls", None);
        draft.use_selection("ls", Some("something else".into()));
        for bad in ["pwd\nls", "echo \u{202e}abc", &"x".repeat(4097)] {
            draft.use_selection(bad, Some(bad.to_owned()));
        }
        assert!(draft.text.is_empty() && draft.error.is_some());
        let line = "printf 'a  b'";
        draft.use_selection(line, Some(line.into()));
        assert_eq!(draft.text, line);
        assert!(draft.error.is_none() && draft.sending.is_none());
        draft.use_selection("pwd", Some("pwd".into()));
        assert_eq!(draft.text, line);
    }

    #[test]
    fn command_draft_waits_for_ack_and_ignores_replies_from_a_previous_login() {
        let mut draft = Draft::default();
        draft.edit("printf 'a  b'".into());
        let request = Arc::new(());
        draft.sending = Some(request.clone());
        draft.edit("late change".into());
        assert!(!draft.delivered(&Arc::new(()), Ok(())));
        assert!(draft.sending.is_some());
        assert!(!draft.delivered(&request, Err("prompt changed".into())));
        assert_eq!(draft.text, "printf 'a  b'");
        assert_eq!(draft.error.as_deref(), Some("prompt changed"));
        draft.edit("ls".into());
        assert!(draft.error.is_none());
        let current = Arc::new(());
        draft.sending = Some(current.clone());
        assert!(!draft.delivered(&request, Ok(())));
        assert_eq!(draft.text, "ls");
        assert!(draft.delivered(&current, Ok(())));
        assert!(draft.text.is_empty());
    }
}
