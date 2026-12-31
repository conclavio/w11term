//! Keep the next line local until the user explicitly inserts it at a
//! fresh prompt. The picker owns focus. The draft belongs to the login.
use super::*;
use clipboard_paste::Origin;
use w11term::{
    events::{PromptToken, ShellPrompt},
    session::{ClipboardPaste, PendingPaste},
};

#[derive(Default)]
pub(in crate::app) struct Draft {
    text: String,
    sending: Option<Arc<()>>,
    error: Option<String>,
}

pub enum Action {
    Edit(Arc<()>, String),
    Insert(Arc<()>, PromptToken),
    Delivered(TabId, Arc<()>, Result<(), String>),
}

impl Draft {
    fn edit(&mut self, text: String) {
        if self.sending.is_none() && self.text != text {
            self.text = text;
            self.error = None;
        }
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
        self.text.clear();
        true
    }
}

impl Picker {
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
        let edit = self.launch.clone();
        let insert = self.launch.clone();
        let prompt = app.insert_prompt(origin);
        let notice = match &prompt {
            Err(reason) => *reason,
            Ok(_) => "Enter inserts without running. Press Enter again in the terminal to run.",
        };
        let ready = prompt.ok();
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
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(10.)
                    .children((
                        TextBlock::new()
                            .text(draft.error.as_deref().unwrap_or(notice))
                            .text_wrapping(TextWrapping::Wrap)
                            .vertical_alignment(VerticalAlignment::Center),
                        Button::new()
                            .grid_column(1)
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
        if live.draft.text.is_empty() || live.draft.sending.is_some() || !live.can_edit_draft() {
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
            self.focus_picker_leaf(id, ctx);
            self.open_command_draft(Some(origin), ctx);
        } else {
            self.refresh_open_commands();
            self.focus_picker_input(0, ctx);
        }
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
            .is_some_and(LiveTab::can_edit_draft)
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

    pub(in crate::app) fn hide_command_draft(&mut self, ctx: &ComponentContext<Self>) {
        if self.picker.as_ref().is_some_and(Picker::composing) {
            self.close_picker(ctx);
        }
    }

    pub(in crate::app) fn request_draft_insert(&self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &self.picker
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
            Action::Insert(key, prompt) => self.insert_draft(key, prompt, ctx),
        }
    }

    fn draft_target(&self, key: &Arc<()>) -> Option<(TabId, Origin)> {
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
