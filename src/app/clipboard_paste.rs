use super::*;
use w11term::{
    clipboard::PasteContent,
    interaction::PasteWarning,
    session::{ClipboardPaste, PendingPaste},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pub(super) pane: u64,
    pub(super) group: TabId,
    pub(super) connection: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    serial: u64,
    origin: Origin,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Normal,
    Raw,
    OneLine,
}

impl Mode {
    pub(super) fn standard(raw: bool) -> Self {
        if raw { Self::Raw } else { Self::Normal }
    }

    pub(super) fn start(self, origin: Option<Origin>) -> Message {
        Message::Clipboard(Action::Start(origin, self))
    }
}

pub enum Action {
    Start(Option<Origin>, Mode),
    Reply(Ticket, Result<Option<PendingPaste>, String>),
    Join(Ticket, bool),
    Edit(Ticket),
    Text(Ticket, Arc<()>, String),
    Restore(Ticket, Arc<()>),
    Closed(Ticket, ContentDialogResult),
}

struct LineEdit {
    id: Arc<()>,
    input: ElementRef<TextBox>,
    text: String,
}

struct Review {
    pending: PendingPaste,
    edit: Option<LineEdit>,
}

impl Review {
    fn editor(&self) -> Option<&LineEdit> {
        self.edit
            .as_ref()
            .filter(|_| self.pending.warning == PasteWarning::OneLine)
    }

    fn confirm(self) -> ClipboardPaste {
        if self.pending.warning == PasteWarning::OneLine
            && let Some(edit) = self.edit
        {
            ClipboardPaste::ConfirmEdited(self.pending, edit.text)
        } else {
            ClipboardPaste::Confirm(self.pending)
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) input_origin: Rc<Cell<Option<Origin>>>,
    serial: u64,
    ticket: Option<Ticket>,
    dialog: Option<Review>,
}

impl State {
    fn start(&mut self, origin: Origin) -> Ticket {
        self.serial += 1;
        let ticket = Ticket {
            serial: self.serial,
            origin,
        };
        self.ticket = Some(ticket);
        ticket
    }

    pub(super) fn clear(&mut self) {
        self.ticket = None;
        self.dialog = None;
    }

    pub(super) fn pending(&self) -> bool {
        self.ticket.is_some()
    }

    pub(super) fn is_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn connection_changed(&mut self, pane: u64, generation: u64, blocked: bool) {
        if self.ticket.is_some_and(|t| {
            t.origin.pane == pane && (t.origin.connection != generation || blocked)
        }) {
            self.clear();
        }
    }
}

pub(super) fn read_clipboard(allow_files: bool) -> anyhow::Result<PasteContent> {
    #[cfg(feature = "ui-smoke")]
    if let Some(path) = std::env::var_os("W11TERM_TEST_PASTE_FILE") {
        return std::fs::read_to_string(path)
            .map(PasteContent::Text)
            .context("Reading the clipboard test fixture");
    }
    #[cfg(feature = "ui-smoke")]
    if let Some(path) = std::env::var_os("W11TERM_TEST_PASTE_FILE_LIST") {
        return if allow_files {
            Ok(PasteContent::Files(serde_json::from_slice(
                &std::fs::read(path)?,
            )?))
        } else {
            Ok(PasteContent::Text(String::new()))
        };
    }
    w11term::clipboard::read_for_paste(allow_files)
}

fn send(
    sender: &tokio::sync::mpsc::UnboundedSender<Command>,
    ticket: Ticket,
    request: ClipboardPaste,
    ctx: &ComponentContext<TerminalApp>,
) {
    let (reply, receive) = tokio::sync::oneshot::channel();
    if sender
        .send(Command::ClipboardPaste(request, reply))
        .is_err()
    {
        ctx.sender().send(Message::Clipboard(Action::Reply(
            ticket,
            Err("The pane closed before it could paste.".into()),
        )));
        return;
    }
    ctx.spawn_background_with_rejection(
        move |_| {
            let result = receive.blocking_recv().unwrap_or_else(|_| {
                Err("The connection closed before acknowledging paste.".into())
            });
            Message::Clipboard(Action::Reply(ticket, result))
        },
        Message::Clipboard(Action::Reply(
            ticket,
            Err("Unable to receive the paste result.".into()),
        )),
    );
}

impl TerminalApp {
    pub(super) fn clipboard_menu(&self) -> MenuItem {
        let can_paste = matches!(
            self.tabs.active().map(|tab| &tab.page),
            Some(Page::Terminal(live)) if !live.read_only.get()
        );
        let can_copy = self.active_selection();
        MenuItem::submenu(
            "clipboard",
            "Clipboard",
            [
                command_menu_item("paste", "Paste", can_paste),
                self.binding_menu_enabled(
                    "paste-line",
                    KeyAction::PasteOneLine.binding().label,
                    KeyAction::PasteOneLine,
                    can_paste,
                ),
                command_menu_item("paste-raw", "Paste raw (no bracketed paste)", can_paste),
                MenuItem::separator("clipboard-selection"),
                command_menu_item("copy-selection", "Copy selection    Ctrl+Shift+C", can_copy),
                self.binding_menu_enabled(
                    "copy-selection-line",
                    KeyAction::CopyOneLine.binding().label,
                    KeyAction::CopyOneLine,
                    can_copy,
                ),
                self.binding_menu_enabled(
                    "copy-selection-markdown",
                    KeyAction::CopySelectionMarkdown.binding().label,
                    KeyAction::CopySelectionMarkdown,
                    can_copy,
                ),
                self.binding_menu_enabled(
                    "select-all",
                    KeyAction::SelectAll.binding().label,
                    KeyAction::SelectAll,
                    self.copy_mode_target().is_some(),
                ),
            ],
        )
    }

    pub(super) fn paste_origin(&self) -> Option<Origin> {
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        Some(Origin {
            pane: tab.session.pane_id,
            group: self.tabs.active_group_id()?,
            connection: tab.session.frames.load().connection_generation,
        })
    }

    // Each native invocation is scoped to one window, group, pane and connection.
    // Re-check them before presenting the dialog and before consuming its payload.
    fn paste_target(&self, origin: Origin) -> Option<&LiveTab> {
        self.pane_paste_target(self.tabs.active_id()?, origin)
    }

    pub(super) fn pane_paste_target(&self, id: TabId, origin: Origin) -> Option<&LiveTab> {
        if self.tabs.active_group_id() != Some(origin.group)
            || self.tabs.group_id(id) != Some(origin.group)
            || !self.tabs.visible(id)
            || self
                .outgoing
                .as_ref()
                .is_some_and(|transfer| transfer.includes_group(origin.group))
            || self.title_editor.is_some()
            || self.close_review.is_some()
            || self.offline_copies.is_some()
            || self.export.pending.is_some()
            || self.picker.is_some()
            || self.switcher.is_some()
        {
            return None;
        }
        let Page::Terminal(tab) = &self.tabs.get(id)?.page else {
            return None;
        };
        let frame = tab.session.frames.load();
        (tab.session.pane_id == origin.pane
            && frame.connection_generation == origin.connection
            && frame.prompt.is_none()
            && !tab.read_only.get()
            && !tab.files.awaiting_native_result()
            && !tab.files.filter_editing()
            && !tab.device_busy
            && !tab.browsing_sessions())
        .then_some(tab)
    }

    pub(super) fn paste_window_is_foreground(&self) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetForegroundWindow};
        self.keyboard.hwnd().is_some_and(|hwnd| unsafe {
            let foreground = GetForegroundWindow();
            foreground == hwnd
                || (!foreground.is_invalid() && GetAncestor(foreground, GA_ROOT) == hwnd)
        })
    }

    pub(super) fn discard_inactive_paste(&mut self) {
        if self
            .clipboard
            .ticket
            .is_some_and(|ticket| self.paste_target(ticket.origin).is_none())
        {
            self.cancel_clipboard_request();
        }
    }

    fn cancel_clipboard_request(&mut self) {
        let was_open = self.clipboard.is_open();
        self.clipboard.clear();
        if was_open {
            let other_modal = self.title_editor.is_some() || self.close_review.is_some() || self.offline_copies.is_some() || self.tabs.active().is_some_and(|tab| matches!(
                &tab.page, Page::Terminal(live) if live.session.frames.load().prompt.is_some() || live.files.entry_dialog_open() || live.files.filter_editing()));
            self.keyboard.set_modal(other_modal);
        }
    }

    pub(super) fn paste(&mut self, raw: bool, ctx: &ComponentContext<Self>) {
        self.paste_from(self.paste_origin(), Mode::standard(raw), None, ctx);
    }

    pub(super) fn paste_saved_text(
        &mut self,
        origin: Origin,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.paste_from(Some(origin), Mode::Normal, Some(text), ctx);
    }

    fn begin_paste(
        &mut self,
        origin: Origin,
    ) -> Option<(tokio::sync::mpsc::UnboundedSender<Command>, Ticket)> {
        if self.clipboard.is_open() {
            return None;
        }
        let sender = self.paste_target(origin)?.session.input.clone();
        Some((sender, self.clipboard.start(origin)))
    }

    fn insert_shell_text(
        &mut self,
        origin: Origin,
        request: ClipboardPaste,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((sender, ticket)) = self.begin_paste(origin) else {
            return;
        };
        send(&sender, ticket, request, ctx);
        self.clear_selection();
    }

    pub(super) fn insert_hint_arguments(
        &mut self,
        origin: Origin,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.insert_shell_text(
            origin,
            ClipboardPaste::InsertArguments {
                text,
                connection: origin.connection,
            },
            ctx,
        );
    }

    pub(super) fn paste_history_text(
        &mut self,
        origin: Origin,
        command: u64,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.insert_shell_text(
            origin,
            ClipboardPaste::InsertHistory {
                text,
                connection: origin.connection,
                command,
            },
            ctx,
        );
    }

    pub(super) fn recall_history_text(
        &mut self,
        origin: Origin,
        source: w11term::terminal::FrameStore,
        link: w11term::events::CommandLink,
        edited: Option<String>,
        ctx: &ComponentContext<Self>,
    ) {
        self.insert_shell_text(
            origin,
            ClipboardPaste::RecallHistory {
                source,
                link,
                connection: origin.connection,
                edited,
            },
            ctx,
        );
    }

    fn paste_from(
        &mut self,
        origin: Option<Origin>,
        mode: Mode,
        saved_text: Option<String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(origin) = origin else { return };
        let Some((sender, ticket)) = self.begin_paste(origin) else {
            return;
        };
        let preserve_text = saved_text.is_some();
        self.pane_drop.cancel();
        let files = if mode == Mode::Normal && !preserve_text {
            self.tabs
                .active_id()
                .and_then(|id| self.pane_drop_target(id, self.pane_paste_target(id, origin)?))
        } else {
            None
        };
        let content = saved_text.map_or_else(
            || read_clipboard(files.is_some()),
            |text| Ok(PasteContent::Text(text)),
        );
        let text = match content {
            Ok(PasteContent::Text(text)) => text,
            Ok(PasteContent::Files(paths)) => {
                self.clipboard.clear();
                if let Some(target) = files {
                    self.pane_drop_action(pane_drop::Action::Drop(target, paths), ctx);
                }
                return;
            }
            Err(error) => {
                self.clipboard.clear();
                self.window_error = Some(format!("Couldn’t read the clipboard. {error:#}"));
                return;
            }
        };
        let connection = origin.connection;
        let request = if mode == Mode::OneLine {
            ClipboardPaste::OneLine { text, connection }
        } else {
            let mut preferences = self.appearance.read().unwrap().interaction.clone();
            if preserve_text {
                preferences.trim_paste = false;
            }
            ClipboardPaste::New {
                text,
                raw: mode == Mode::Raw,
                connection,
                preferences,
            }
        };
        send(&sender, ticket, request, ctx);
    }

    pub(super) fn clipboard_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let ticket = match &action {
            Action::Start(origin, mode) => return self.paste_from(*origin, *mode, None, ctx),
            Action::Reply(t, _)
            | Action::Join(t, _)
            | Action::Closed(t, _)
            | Action::Edit(t)
            | Action::Text(t, ..)
            | Action::Restore(t, _) => *t,
        };
        if self.clipboard.ticket != Some(ticket) {
            return;
        }
        let Some(tab) = self.paste_target(ticket.origin) else {
            self.cancel_clipboard_request();
            return;
        };
        let sender = tab.session.input.clone();
        match action {
            Action::Start(..) => unreachable!("handled before worker replies"),
            Action::Join(_, checked) => {
                if let Some(review) = self.clipboard.dialog.as_mut() {
                    review.pending.set_joined(checked);
                }
            }
            Action::Edit(_) => {
                if let Some(review) = self.clipboard.dialog.as_mut()
                    && review.edit.is_none()
                    && let Some(text) = review.pending.editable_line()
                {
                    review.edit = Some(LineEdit {
                        id: Arc::new(()),
                        input: ElementRef::new(),
                        text: text.into(),
                    });
                }
            }
            Action::Text(_, id, text) => {
                if let Some(review) = self.clipboard.dialog.as_mut()
                    && review.pending.warning == PasteWarning::OneLine
                    && let Some(edit) = &mut review.edit
                    && Arc::ptr_eq(&id, &edit.id)
                {
                    edit.text = text;
                }
            }
            Action::Restore(_, id) => {
                if let Some(review) = self.clipboard.dialog.as_mut()
                    && review
                        .editor()
                        .is_some_and(|edit| Arc::ptr_eq(&id, &edit.id))
                {
                    review.edit = None;
                }
            }
            Action::Reply(_, Ok(Some(p)))
                if p.connection() == ticket.origin.connection
                    && self.paste_window_is_foreground() =>
            {
                self.clipboard.dialog = Some(Review {
                    pending: p,
                    edit: None,
                });
                self.keyboard.set_modal(true);
            }
            Action::Reply(_, result) => {
                self.clipboard.clear();
                if let Err(error) = result {
                    self.window_error = Some(error);
                }
            }
            Action::Closed(_, result) => {
                let Some(p) = self.clipboard.dialog.take() else {
                    return;
                };
                self.keyboard.set_modal(false);
                if result == ContentDialogResult::Primary && self.paste_window_is_foreground() {
                    send(&sender, ticket, p.confirm(), ctx);
                } else {
                    self.clipboard.clear();
                }
            }
        }
    }

    pub(super) fn paste_dialog(&self, ctx: &mut ViewContext<Self>) -> Option<KeyedView> {
        let ticket = self.clipboard.ticket?;
        let review = self.clipboard.dialog.as_ref()?;
        let pending = &review.pending;
        let edit = review.editor();
        let error = edit.and_then(|edit| PendingPaste::edit_error(&edit.text));
        let tab = self.paste_target(ticket.origin)?;
        let reason = match pending.warning {
            PasteWarning::OneLine if edit.is_some() => "Edit the text to send. No Enter is added.",
            PasteWarning::OneLine => {
                "Review the joined text. Line breaks and tabs become spaces. No Enter is added."
            }
            PasteWarning::MultiLine => "The clipboard contains multiple lines.",
            PasteWarning::Large => "The clipboard exceeds 5,120 UTF-16 code units.",
            PasteWarning::LargeMultiLine => {
                "The clipboard contains multiple lines and exceeds 5,120 UTF-16 code units."
            }
            PasteWarning::ControlCharacters => {
                "The clipboard contains control or escape characters."
            }
        };
        let destination = format!(
            "Paste into {} (pane {}).",
            source_label(&tab.source),
            ticket.origin.pane
        );
        let join = if pending.can_toggle_join() {
            CheckBox::new()
                .automation_name("Join as one line")
                .is_checked(pending.warning == PasteWarning::OneLine)
                .on_is_checked_changed(
                    ctx.callback(move |checked| Message::Clipboard(Action::Join(ticket, checked))),
                )
                .content("Join as one line")
        } else {
            View::empty()
        };
        let (heading, button, content) = if let Some(edit) = edit {
            let id = edit.id.clone();
            let input = edit.input.clone();
            ctx.use_effect(
                "focus one-line paste editor",
                (ticket.serial, Arc::as_ptr(&id)),
                move || {
                    let _ = input.request_focus();
                    None
                },
            );
            let restore = id.clone();
            // Reactor does not support attaching a tooltip inside a ContentDialog.
            let button = Button::new()
                .grid_column(1)
                .on_click(ctx.callback(move |_| {
                    Message::Clipboard(Action::Restore(ticket, restore.clone()))
                }))
                .content("Restore joined text");
            let status = error.map_or_else(
                || format!("{} / 4,096 UTF-8 bytes", edit.text.len()),
                str::to_owned,
            );
            let content = StackPanel::new().spacing(6.0).children((
                TextBox::new()
                    .automation_name("One-line paste text")
                    .element_ref(&edit.input)
                    // Keep pasted line breaks visible so validation can reject them.
                    .accepts_return(true)
                    .text_wrapping(TextWrapping::Wrap)
                    .min_height(68.0)
                    .max_height(156.0)
                    .text(&edit.text)
                    .on_text_changed(ctx.callback(move |text| {
                        Message::Clipboard(Action::Text(ticket, id.clone(), text))
                    })),
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
            ("Edit one line", button, content)
        } else {
            let button = if pending.editable_line().is_some() {
                Button::new()
                    .grid_column(1)
                    .automation_name("Edit one-line paste")
                    .on_click(ctx.callback(move |_| Message::Clipboard(Action::Edit(ticket))))
                    .content("Edit")
            } else {
                View::empty()
            };
            ("Clipboard preview", button, paste_preview(pending))
        };
        Some(KeyedView::new(
            format!("confirm-paste-{}", ticket.serial),
            ContentDialog::new()
                .title("Confirm paste")
                .is_primary_button_enabled(error.is_none())
                .primary_button_text(if edit.is_some() {
                    "Paste edited line"
                } else if pending.warning == PasteWarning::OneLine {
                    "Paste one line"
                } else if pending.is_raw() {
                    "Paste raw"
                } else {
                    "Paste"
                })
                .close_button_text("Cancel")
                .is_open(true)
                .on_closed(ctx.callback(move |r| Message::Clipboard(Action::Closed(ticket, r))))
                .content(
                    StackPanel::new().spacing(8.0).children((
                        TextBlock::new()
                            .text(destination)
                            .text_wrapping(TextWrapping::Wrap),
                        TextBlock::new()
                            .text(reason)
                            .text_wrapping(TextWrapping::Wrap),
                        join,
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .children((
                                TextBlock::new()
                                    .text(heading)
                                    .vertical_alignment(VerticalAlignment::Center),
                                button,
                            )),
                        content,
                    )),
                ),
        ))
    }
}

fn paste_preview(pending: &PendingPaste) -> View {
    let preview = pending.preview();
    let lines = if preview.lines == 1 { "line" } else { "lines" };
    let bytes = if preview.bytes == 1 { "byte" } else { "bytes" };
    let summary = format!(
        "{} {lines} · {} UTF-8 {bytes}",
        preview.lines, preview.bytes
    );
    let excerpt = |text: &str| {
        TextBlock::new()
            .text(text)
            .text_wrapping(TextWrapping::Wrap)
    };
    let tail = if preview.omitted_bytes == 0 {
        View::empty()
    } else {
        StackPanel::new().spacing(4.0).children((
            TextBlock::new().text(format!(
                "Preview omits {} UTF-8 bytes",
                preview.omitted_bytes
            )),
            excerpt(&preview.tail),
        ))
    };
    StackPanel::new().spacing(8.0).children((
        TextBlock::new().text(summary),
        ScrollViewer::new().max_height(200.0).content(
            StackPanel::new()
                .spacing(4.0)
                .children((excerpt(&preview.text), tail)),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_clipboard_reply_cannot_claim_a_new_request_on_the_same_connection() {
        let mut state = State::default();
        let origin = Origin {
            pane: 3,
            group: 5,
            connection: 7,
        };
        let old = state.start(origin);
        state.clear();
        let current = state.start(origin);
        assert_ne!(old, current);
        assert_eq!(state.ticket, Some(current));
        state.connection_changed(4, 8, true);
        assert_eq!(state.ticket, Some(current));
        state.connection_changed(3, 7, false);
        assert_eq!(state.ticket, Some(current));
        state.connection_changed(3, 8, false);
        assert!(state.ticket.is_none());
        state.start(Origin {
            connection: 8,
            ..origin
        });
        state.connection_changed(3, 8, true);
        assert!(state.ticket.is_none());
    }
}
