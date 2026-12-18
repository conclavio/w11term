//! SSH profile editor. Keep the connection essentials and actions independent of
//! the optional sections so changing authentication never replaces the form.
use super::*;

mod paste;
mod setup;
pub use setup::SetupAction;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Section {
    Connection,
    Terminal,
    Device,
    Game,
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Self::Connection => "Connection settings",
            Self::Terminal => "Terminal and appearance",
            Self::Device => "Device key",
            Self::Game => "Game and sound",
        }
    }
}

#[derive(Debug)]
struct Invalid {
    field: Field,
    message: String,
}

impl Field {
    fn section(self) -> Option<Section> {
        match self {
            Self::Name
            | Self::Host
            | Self::User
            | Self::Port
            | Self::Identity
            | Self::Certificate
            | Self::AgentFingerprint => None,
            Self::ScrollbackLines
            | Self::LongCommandSeconds
            | Self::FontSize
            | Self::CustomTerminal => Some(Section::Terminal),
            Self::Bell => Some(Section::Game),
            Self::KeepaliveInterval
            | Self::KeepaliveMax
            | Self::ConnectTimeout
            | Self::RemoteStartingDirectory
            | Self::ReconnectWindow
            | Self::AgentPipe
            | Self::Fingerprint
            | Self::HostKeyAlias
            | Self::GroupPrompt => Some(Section::Connection),
        }
    }

    // Keep shared address and authentication errors readable in Quick Connect
    // and jump editors, without making the profile editor match error text.
    pub(super) fn invalid(self, reason: impl std::fmt::Display) -> anyhow::Error {
        anyhow::Error::msg(Invalid {
            field: self,
            message: format!("{reason:#}"),
        })
    }
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(section) = self.field.section()
            && self.field != Field::RemoteStartingDirectory
        {
            write!(f, "{}: ", section.label())?;
        }
        f.write_str(&self.message)
    }
}

#[derive(Clone)]
pub(super) struct FieldTarget {
    field: Field,
    input: ElementRef<TextBox>,
    token: Arc<()>,
}

#[derive(Clone, Copy)]
pub enum Reveal {
    Focus(u8),
    Scroll,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingEdit {
    Jump(u64),
    Forward(u64),
}

pub(super) enum EditTarget<'a> {
    Field(&'a ElementRef<TextBox>),
    Review(&'a ElementRef<Button>),
}

pub(super) fn schedule_reveal(
    id: TabId,
    token: Arc<()>,
    layout_changed: bool,
    context: &ComponentContext<TerminalApp>,
) {
    context.sender().send(Message::RevealProfileField(
        id,
        token.clone(),
        Reveal::Focus(0),
    ));
    if layout_changed {
        // WinUI may accept focus while an expanding section still clips the input.
        // Once layout settles repeat only the scroll, never the focus change.
        context.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(350));
            Message::RevealProfileField(id, token, Reveal::Scroll)
        });
    }
}

impl ProfileDraft {
    pub(super) fn pending_edit(&self) -> Option<PendingEdit> {
        self.jump_editor
            .pending_edit()
            .map(PendingEdit::Jump)
            .or_else(|| self.forward_editor.pending_edit().map(PendingEdit::Forward))
    }

    pub(super) fn reveal_edit(
        &mut self,
        id: TabId,
        edit: PendingEdit,
        stage: Reveal,
        context: &ComponentContext<TerminalApp>,
    ) {
        if self.pending_edit() != Some(edit) {
            return;
        }
        let (expanded, target) = match edit {
            PendingEdit::Jump(_) => {
                let Some(target) = self.jump_editor.target() else {
                    return;
                };
                target
            }
            PendingEdit::Forward(_) => self.forward_editor.target(),
        };
        if matches!(stage, Reveal::Focus(0)) {
            let opening = !*expanded;
            *expanded = true;
            context
                .sender()
                .send(Message::RevealProfileEdit(id, edit, Reveal::Focus(1)));
            if opening {
                // WinUI clips children until the expansion animation finishes.
                context.spawn_background(move |_| {
                    std::thread::sleep(Duration::from_millis(350));
                    Message::RevealProfileEdit(id, edit, Reveal::Scroll)
                });
            }
            return;
        }
        if !*expanded {
            return;
        }
        if let EditTarget::Field(input) = target {
            let _ = input.request_bring_into_view();
            if let Reveal::Focus(attempt) = stage
                && !input.request_focus()
                && attempt < 4
            {
                context.spawn_background(move |_| {
                    std::thread::sleep(Duration::from_millis(25));
                    Message::RevealProfileEdit(id, edit, Reveal::Focus(attempt + 1))
                });
            }
        } else if let EditTarget::Review(button) = target {
            // Only reveal the review. Do not move keyboard focus onto Apply.
            let _ = button.request_bring_into_view();
        }
    }

    fn target_field(&mut self, field: Field) -> Arc<()> {
        let token = Arc::new(());
        self.reveal = Some(FieldTarget {
            field,
            input: ElementRef::new(),
            token: token.clone(),
        });
        token
    }

    pub(super) fn report_problem(
        &mut self,
        id: TabId,
        error: anyhow::Error,
        context: &ComponentContext<TerminalApp>,
    ) {
        self.error = Some(format!("{error:#}"));
        self.reveal = None;
        if let Some(&Invalid { field, .. }) = error.downcast_ref::<Invalid>() {
            let opening = field
                .section()
                .is_some_and(|section| self.expanded.insert(section));
            let token = self.target_field(field);
            schedule_reveal(id, token, opening, context);
        }
    }

    pub(super) fn cancel_reveal(&mut self, section: Section) {
        if self
            .reveal
            .as_ref()
            .is_some_and(|p| p.field.section() == Some(section))
        {
            self.reveal = None;
        }
    }

    pub(super) fn reveal_field(
        &self,
        id: TabId,
        token: Arc<()>,
        reveal: Reveal,
        context: &ComponentContext<TerminalApp>,
    ) {
        let input = if let Some(target) = self.reveal.as_ref().filter(|p| {
            Arc::ptr_eq(&p.token, &token)
                && p.field.section().is_none_or(|s| self.expanded.contains(&s))
        }) {
            let _ = target.input.request_bring_into_view();
            &target.input
        } else if let Some(input) = self
            .dotfiles
            .reveal_issue(&token)
            .or_else(|| self.tool_bundle.reveal_issue(&token))
            .or_else(|| self.forward_editor.reveal_name(&token))
        {
            input
        } else {
            return;
        };
        // Expanding a section and publishing its native controls can take separate renders.
        let Reveal::Focus(attempt) = reveal else {
            return;
        };
        let sender = context.sender();
        let retry = token.clone();
        let queued = input.request_focus_result(move |result| {
            if attempt < 4 && !result.unwrap_or(false) {
                sender.send(Message::RevealProfileField(
                    id,
                    retry.clone(),
                    Reveal::Focus(attempt + 1),
                ));
            }
        });
        if !queued && attempt < 4 {
            context.spawn_background(move |_| {
                std::thread::sleep(Duration::from_millis(20));
                Message::RevealProfileField(id, token, Reveal::Focus(attempt + 1))
            });
        }
    }

    fn target_input(&self, field: Field) -> Option<&ElementRef<TextBox>> {
        self.reveal
            .as_ref()
            .filter(|p| p.field == field)
            .map(|p| &p.input)
    }

    fn input_for(&self, field: Field) -> TextBox {
        let input = TextBox::new();
        if let Some(reference) = self.target_input(field) {
            input.element_ref(reference)
        } else {
            input
        }
    }

    // Never validate, load a credential or touch the
    // filesystem just to decide whether a half-entered value needs protection.
    pub(super) fn has_changes(&self) -> bool {
        if self.pending_edit().is_some() || self.generating {
            return true;
        }
        let base = match &self.origin {
            DraftOrigin::New => Self::default(),
            DraftOrigin::Copy(_) => return true,
            DraftOrigin::Edit(base) => Self::from_options(base.name.clone(), &base.options),
        };
        if self.dotfiles.differs_from(&base.dotfiles)
            || self.tool_bundle.differs_from(&base.tool_bundle)
        {
            return true;
        }
        // A successful save can normalize text (for example a host alias).
        !self.saved && !self.one_time_setup() && !self.same_profile_fields(&base)
    }

    fn same_profile_fields(&self, base: &Self) -> bool {
        self.name == base.name
            && self.host == base.host
            && self.user == base.user
            && self.port == base.port
            && self.connect_timeout == base.connect_timeout
            && self.remote_starting_directory == base.remote_starting_directory
            && self.keepalive_interval == base.keepalive_interval
            && self.keepalive_max == base.keepalive_max
            && self.reconnect_window == base.reconnect_window
            && self.color_scheme == base.color_scheme
            && self.font_size == base.font_size
            && self.tab_color == base.tab_color
            && self.scrollback_lines == base.scrollback_lines
            && self.command_notifications == base.command_notifications
            && self.long_command_seconds == base.long_command_seconds
            && self.terminal_preset == base.terminal_preset
            && self.custom_terminal == base.custom_terminal
            && self.identity == base.identity
            && self.certificate == base.certificate
            && self.agent_fingerprint == base.agent_fingerprint
            && self.agent_pipe == base.agent_pipe
            && self.fingerprint == base.fingerprint
            && self.host_key_alias == base.host_key_alias
            && self.group_prompt == base.group_prompt
            && self.authentication == base.authentication
            && self.player == base.player
            && self.proxy_jump == base.proxy_jump
            && self.local_forwards == base.local_forwards
            && self.durable == base.durable
            && (self.authentication != WINDOWS_VAULT_AUTH
                || self.credential_ref == base.credential_ref)
    }

    pub(super) fn save_blocker(&self) -> Option<&str> {
        self.busy_reason().or_else(|| {
            self.has_pasted_destination()
                .then_some("Review the SSH destination before continuing.")
        })
    }

    fn busy_reason(&self) -> Option<&str> {
        if let Some(test) = &self.test.running {
            Some(&test.status)
        } else if self.jump_editor.editing() {
            Some("Apply the pending edit in SSH jump hosts or discard it here.")
        } else if let Some(reason) = self.forward_editor.pending_reason(&self.local_forwards) {
            Some(reason)
        } else if self.generating {
            Some("Generating a device key. You can save when it’s ready.")
        } else {
            None
        }
    }
}

impl TerminalApp {
    // Re-read the profile before staging a change from a live SSH pane.
    // An existing editor can be reused only if it still matches the catalog.
    pub(super) fn open_clean_profile_editor(
        &mut self,
        name: &str,
        conflict: &'static str,
        ctx: &ComponentContext<Self>,
    ) -> Result<TabId, &'static str> {
        let (catalog, base) = self
            .store
            .inspect_catalog(name)
            .map_err(|_| "Could not open the saved SSH profile. Check it in Settings.")?;
        if self.catalog.profiles.get(name) != Some(&base.options) {
            return Err("The saved profile changed. Review its SSH destination in Settings.");
        }
        let existing = if let Some((id, draft)) = self.profile_editor(name) {
            if draft.confirm_delete
                || draft.has_changes()
                || draft.save_blocker().is_some()
                || !draft.dotfiles.can_open_setup()
                || !draft.tool_bundle.can_open_setup()
                || draft
                    .origin
                    .editing()
                    .is_none_or(|original| original.options != base.options)
            {
                return Err(conflict);
            }
            Some(id)
        } else {
            None
        };
        self.catalog = catalog;
        self.header.borrow_mut().take();
        let id = if let Some(id) = existing {
            self.tabs.select(id);
            self.sync_selection(ctx);
            self.activate(ctx);
            id
        } else {
            self.insert_profile_editor(base, ctx)
        };
        Ok(id)
    }

    pub(super) fn open_blank_profile(&mut self, from_menu: bool, context: &ComponentContext<Self>) {
        let mut draft = ProfileDraft::default();
        let token = draft.target_field(Field::Name);
        self.open_profile_draft(draft, context);
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let focus = move || Message::RevealProfileField(id, token, Reveal::Focus(0));
        if from_menu {
            // MenuFlyout restores focus to the + button as it closes. Edits,
            // validation and tab changes invalidate this field's token.
            context.spawn_background(move |_| {
                std::thread::sleep(Duration::from_millis(200));
                focus()
            });
        } else {
            context.sender().send(focus());
        }
    }

    pub(super) fn saved_profile_button(
        &self,
        id: TabId,
        editing: Option<&str>,
        context: &ViewContext<Self>,
    ) -> View {
        if self.profile_error.is_some() || self.active_profile_editor() != Some(id) {
            return View::empty();
        }
        let Some(address) = self.active_profile_address() else {
            return View::empty();
        };
        let Some((count, hint)) = profile_query::Login::parse(&address)
            .and_then(|login| login.saved_summary(&self.catalog, editing))
        else {
            return View::empty();
        };
        let unit = if count == 1 { "profile" } else { "profiles" };
        Button::new()
            .grid_column(1)
            .height(32.0)
            .style(ButtonStyle::Subtle)
            .automation_name(format!("Find {count} saved {unit} for {address}"))
            .is_enabled(self.can_open_window_dialog())
            .on_click(context.callback(move |_| Message::BrowseSavedProfiles(id, address.clone())))
            .content(format!("{count} saved"))
            .tooltip_with(title_tools::below(format!(
                "{hint}\nFind profiles for this SSH address"
            )))
    }

    pub(super) fn profile_form(
        &self,
        id: TabId,
        draft: &ProfileDraft,
        context: &ViewContext<Self>,
    ) -> View {
        if draft.one_time_setup()
            && let Some((section, _)) = draft.setup_source
        {
            return self.setup_form(id, draft, section, context);
        }
        let form = Form { id, draft, context };
        let section = |kind, content| form.section(kind, content);
        let directory = self.store.path().parent().unwrap_or(Path::new("."));
        let can_browse = self.identity_picker.is_none();
        let title = match draft.origin {
            DraftOrigin::New => "New Profile",
            DraftOrigin::Copy(_) => "Duplicate Profile",
            DraftOrigin::Edit(_) => "Edit Profile",
        };
        let body = StackPanel::new().spacing(12.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(title)
                        .font_size(26.0)
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    self.saved_profile_button(
                        id,
                        draft.origin.editing().map(|base| base.name.as_str()),
                        context,
                    ),
                )),
            form.destination(),
            form.authentication(can_browse && !draft.generating),
            StackPanel::new().spacing(6.0).children((
                section(Section::Connection, form.connection()),
                section(Section::Terminal, form.terminal()),
                draft
                    .jump_editor
                    .view(id, &draft.proxy_jump, can_browse, context),
                draft
                    .forward_editor
                    .view(id, &draft.local_forwards, context),
                section(Section::Device, form.device_key()),
                section(Section::Game, form.game()),
                draft.dotfiles.view(id, draft, directory, self, context),
                draft.tool_bundle.view(id, draft, directory, self, context),
            )),
            self.profile_management(id, draft, context),
        ));
        Grid::new()
            .max_width(640.0)
            .margin(16.0)
            .rows([GridLength::STAR, GridLength::Auto])
            .row_spacing(12.0)
            // Two consecutive profile tabs can have identical control trees.
            // Do not carry over native scroll offsets or text undo history.
            .keyed_children([
                KeyedView::new(format!("profile-{id}"), ScrollViewer::new().content(body)),
                KeyedView::new(
                    "actions",
                    StackPanel::new().grid_row(1).spacing(8.0).children((
                        form.feedback(),
                        self.resume_ssh_review(id, context),
                        form.actions(),
                    )),
                ),
            ])
    }

    fn profile_management(
        &self,
        id: TabId,
        draft: &ProfileDraft,
        context: &ViewContext<Self>,
    ) -> View {
        let mut fields = Vec::new();
        if let Some(base) = draft.origin.editing() {
            fields.push(KeyedView::new("note", TextBlock::new().text("Connection changes apply to new sessions. Sound and game options update open tabs.").text_wrapping(TextWrapping::Wrap)));
            if let Some(pane) = self.folder_editor_target(draft) {
                fields.push(KeyedView::new(
                    "folders",
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .on_click(context.callback(move |_| {
                            Message::FolderShare(folder_shares::Action::Open(pane))
                        }))
                        .content(folder_shares::LABEL),
                ));
            }
            fields.push(KeyedView::new(
                "revoke",
                self.folder_revoke_view(id, base, &draft.folder_revoke, context),
            ));
            fields.push(KeyedView::new(
                "vault",
                vault_forget::view(id, base, &draft.vault_forget, context),
            ));
            if draft.confirm_delete {
                fields.push(KeyedView::new("delete-warning", TextBlock::new().text(format!("Delete saved profile “{}”? Open sessions stay connected and key files stay on disk.", base.name)).text_wrapping(TextWrapping::Wrap)));
                fields.push(KeyedView::new(
                    "delete-confirm",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(10.0)
                        .children((
                            Button::new()
                                .on_click(
                                    context.callback(move |_| {
                                        Message::ConfirmDeleteProfile(id, false)
                                    }),
                                )
                                .content("Keep profile"),
                            Button::new()
                                .automation_name(format!("Confirm delete {}", base.name))
                                .on_click(
                                    context
                                        .callback(move |_| Message::ConfirmDeleteProfile(id, true)),
                                )
                                .content("Delete saved profile"),
                        )),
                ));
            } else {
                fields.push(KeyedView::new(
                    "manage",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(10.0)
                        .children((
                            Button::new()
                                .is_enabled(!draft.generating && draft.test.running.is_none())
                                .on_click(context.callback(move |_| Message::DuplicateProfile(id)))
                                .content("Duplicate saved profile…"),
                            Button::new()
                                .is_enabled(!draft.generating && draft.test.running.is_none())
                                .on_click(context.callback(move |_| Message::DeleteProfile(id)))
                                .content("Delete profile…"),
                        )),
                ));
            }
        }
        StackPanel::new().spacing(10.0).keyed_children(fields)
    }
}

struct Form<'a> {
    id: TabId,
    draft: &'a ProfileDraft,
    context: &'a ViewContext<TerminalApp>,
}

impl Form<'_> {
    fn section(&self, kind: Section, content: View) -> View {
        let id = self.id;
        Expander::new()
            .automation_name(kind.label())
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.draft.expanded.contains(&kind))
            .on_is_expanded_changed(
                self.context
                    .callback(move |expanded| Message::ProfileSection(id, kind, expanded)),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(kind.label())),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }

    fn field(&self, field: Field, label: &str, text: &str, placeholder: &str) -> View {
        let id = self.id;
        StackPanel::new().spacing(4.0).children((
            TextBlock::new()
                .text(label)
                .text_wrapping(TextWrapping::Wrap),
            self.draft
                .input_for(field)
                .text(text)
                .placeholder_text(placeholder)
                .automation_name(label)
                .on_text_changed(self.context.callback(move |v| Message::Edit(id, field, v))),
        ))
    }

    fn destination(&self) -> View {
        let Self { id, context, draft } = *self;
        let name = self.field(Field::Name, "Profile name", &draft.name, "My server");
        let name = if matches!(draft.origin, DraftOrigin::New) {
            let save = Button::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Bottom)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .automation_name("Save profile without connecting")
                .is_enabled(draft.save_blocker().is_none())
                .on_click(context.callback(move |_| Message::SaveProfileOnly(id)))
                .content(
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            FontIcon::new().glyph("\u{e74e}"),
                            TextBlock::new().text("Save"),
                        )),
                )
                .tooltip_with(title_tools::below("Save profile without connecting"));
            Grid::new()
                .columns([GridLength::STAR, GridLength::Pixel(96.0)])
                .column_spacing(12.0)
                .children((name, save))
        } else {
            name
        };
        StackPanel::new().spacing(10.0).children((
            name,
            Grid::new()
                .columns([GridLength::STAR, GridLength::Pixel(96.0)])
                .column_spacing(12.0)
                .children((
                    self.field(
                        Field::Host,
                        "Host",
                        &draft.host,
                        if matches!(draft.origin, DraftOrigin::New) {
                            "Host, user@host:port or ssh command"
                        } else {
                            "example.com"
                        },
                    ),
                    Border::new().grid_column(1).content(self.field(
                        Field::Port,
                        "Port",
                        &draft.port,
                        "22",
                    )),
                )),
            self.field(Field::User, "User", &draft.user, "root"),
        ))
    }

    fn authentication(&self, can_browse: bool) -> View {
        let Self { id, context, draft } = *self;
        let mut fields = vec![KeyedView::new(
            "method",
            StackPanel::new().spacing(5.0).children((
                TextBlock::new().text("Authentication"),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        ComboBox::new()
                            .automation_name("Authentication")
                            .items_source(SSH_AUTH_LABELS)
                            .selected_index(draft.authentication)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .on_selection_changed(context.callback(move |v| Message::Auth(id, v))),
                        Button::new()
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center)
                            .is_enabled(draft.save_blocker().is_none())
                            .on_click(context.callback(move |_| Message::TestConnection(id)))
                            .content("Test connection"),
                    )),
            )),
        )];
        use identity_picker::{Kind, Target};
        if draft.authentication == WINDOWS_VAULT_AUTH {
            fields.push(KeyedView::new(
                "vault",
                TextBlock::new()
                    .text(WINDOWS_VAULT_HELP)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if draft.authentication == PRIVATE_KEY_AUTH {
            fields.push(KeyedView::new(
                "identity",
                identity_picker::field(
                    draft.input_for(Field::Identity),
                    Target::Endpoint(id, Kind::PrivateKey),
                    &draft.identity,
                    can_browse,
                    context.callback(move |value| Message::Edit(id, Field::Identity, value)),
                    context,
                ),
            ));
        }
        if let Some(kind) = Kind::certificate(draft.authentication) {
            fields.push(KeyedView::new(
                "certificate",
                identity_picker::field(
                    draft.input_for(Field::Certificate),
                    Target::Endpoint(id, kind),
                    &draft.certificate,
                    can_browse,
                    context.callback(move |value| Message::Edit(id, Field::Certificate, value)),
                    context,
                ),
            ));
        }
        if draft.authentication == SPECIFIC_AGENT_KEY_AUTH {
            fields.push(KeyedView::new(
                "agent-key",
                agent_key_picker::field(
                    draft.target_input(Field::AgentFingerprint).cloned(),
                    "SSH agent key fingerprint",
                    &draft.agent_fingerprint,
                    &draft.agent_pipe,
                    context
                        .callback(move |value| Message::Edit(id, Field::AgentFingerprint, value)),
                ),
            ));
        } else if draft.authentication == AGENT_CERTIFICATE_AUTH {
            fields.push(KeyedView::new(
                "agent-pin",
                agent_key_picker::optional_pin(
                    draft.input_for(Field::AgentFingerprint),
                    "Agent key fingerprint (optional)",
                    &draft.agent_fingerprint,
                    context
                        .callback(move |value| Message::Edit(id, Field::AgentFingerprint, value)),
                ),
            ));
        }
        if let Some(details) = draft.test.details_view(id, context) {
            fields.push(KeyedView::new("test-details", details));
        }
        StackPanel::new().spacing(10.0).keyed_children(fields)
    }

    fn connection(&self) -> View {
        let Self { id, context, draft } = *self;
        let mut fields = Vec::new();
        for (field, label, text, placeholder) in [
            (
                Field::RemoteStartingDirectory,
                "Remote starting directory",
                &draft.remote_starting_directory,
                "Absolute path on the server, or blank for the login shell",
            ),
            (
                Field::ConnectTimeout,
                "SSH connection timeout (seconds)",
                &draft.connect_timeout,
                "Default when blank",
            ),
            (
                Field::KeepaliveInterval,
                "SSH keepalive interval (seconds)",
                &draft.keepalive_interval,
                "0 disables keepalives",
            ),
            (
                Field::KeepaliveMax,
                "Unanswered keepalives allowed",
                &draft.keepalive_max,
                "1 or more",
            ),
            (
                Field::HostKeyAlias,
                "Host key alias (optional)",
                &draft.host_key_alias,
                "Name used to verify this server in known_hosts",
            ),
            (
                Field::GroupPrompt,
                "SSH group prompt regex (optional)",
                &draft.group_prompt,
                "Full appliance prompt, for example racadm>>",
            ),
        ] {
            fields.push(KeyedView::new(
                label,
                self.field(field, label, text, placeholder),
            ));
        }
        fields.push(KeyedView::new(
            "fingerprint",
            StackPanel::new().spacing(5.0).children((
                TextBlock::new().text("Host fingerprint (optional)"),
                draft
                    .input_for(Field::Fingerprint)
                    .text(&draft.fingerprint)
                    .placeholder_text("SHA256:… — otherwise use OpenSSH known_hosts")
                    .automation_name("Host fingerprint")
                    .on_text_changed(
                        context.callback(move |v| Message::Edit(id, Field::Fingerprint, v)),
                    ),
            )),
        ));
        fields.push(KeyedView::new(
            "reconnect",
            StackPanel::new().spacing(6.0).children((
                CheckBox::new()
                    .is_checked(draft.player.reconnect)
                    .on_is_checked_changed(
                        context.callback(move |value| {
                            Message::DraftPlayer(id, "reconnect".into(), value)
                        }),
                    )
                    .content("Reconnect after a network interruption"),
                TextBlock::new().text("SSH retry window (seconds)"),
                draft
                    .input_for(Field::ReconnectWindow)
                    .automation_name("SSH retry window (seconds)")
                    .is_enabled(draft.player.reconnect)
                    .text(&draft.reconnect_window)
                    .on_text_changed(
                        context.callback(move |value| {
                            Message::Edit(id, Field::ReconnectWindow, value)
                        }),
                    ),
                CheckBox::new()
                    .is_checked(draft.player.notify_on_disconnect)
                    .on_is_checked_changed(context.callback(move |value| {
                        Message::DraftPlayer(id, "notify_on_disconnect".into(), value)
                    }))
                    .content("Notify when SSH disconnects or reconnects"),
            )),
        ));
        fields.push(KeyedView::new(
            "durable",
            CheckBox::new()
                .is_checked(draft.durable)
                .on_is_checked_changed(
                    context.callback(move |v| {
                        Message::Durability(durable_view::Action::Profile(id, v))
                    }),
                )
                .content("Keep the remote shell running with zmx (Linux)"),
        ));
        if uses_agent_auth(draft.authentication) {
            fields.push(KeyedView::new(
                "pipe",
                agent_key_picker::pipe_input(
                    draft.input_for(Field::AgentPipe),
                    "SSH agent pipe (optional)",
                    &draft.agent_pipe,
                    context.callback(move |value| Message::Edit(id, Field::AgentPipe, value)),
                ),
            ));
        }
        StackPanel::new().spacing(10.0).keyed_children(fields)
    }

    fn terminal(&self) -> View {
        let Self { id, context, draft } = *self;
        let mut fields = vec![
            KeyedView::new(
                "history",
                scrollback_editor(
                    draft.input_for(Field::ScrollbackLines),
                    &draft.scrollback_lines,
                    context.callback(move |v| Message::Edit(id, Field::ScrollbackLines, v)),
                ),
            ),
            KeyedView::new(
                "scheme",
                color_scheme_editor(id, draft.color_scheme, context),
            ),
            KeyedView::new(
                "size",
                profile_font_size_editor(
                    draft.input_for(Field::FontSize),
                    &draft.font_size,
                    context.callback(move |v| Message::Edit(id, Field::FontSize, v)),
                ),
            ),
            KeyedView::new("tab", tab_color_editor(id, draft.tab_color, context)),
            KeyedView::new(
                "command-notifications",
                command_notification_editor(
                    id,
                    draft.command_notifications,
                    draft.durable,
                    context,
                    || {
                        long_command_editor(
                            draft.input_for(Field::LongCommandSeconds),
                            &draft.long_command_seconds,
                            context.callback(move |value| {
                                Message::Edit(id, Field::LongCommandSeconds, value)
                            }),
                        )
                    },
                ),
            ),
            KeyedView::new(
                "term",
                StackPanel::new().spacing(5.0).children((
                    TextBlock::new().text("SSH terminal type (TERM)"),
                    ComboBox::new()
                        .items_source([
                            "xterm-256color (default)",
                            "xterm-sixel (Sixel graphics)",
                            "Custom…",
                        ])
                        .selected_index(draft.terminal_preset)
                        .automation_name("SSH terminal type")
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .on_selection_changed(
                            context.callback(move |v| Message::TerminalPreset(id, v)),
                        ),
                )),
            ),
        ];
        if draft.terminal_preset == 2 {
            fields.push(KeyedView::new(
                "custom",
                draft
                    .input_for(Field::CustomTerminal)
                    .text(&draft.custom_terminal)
                    .placeholder_text("Terminfo name on the remote host")
                    .automation_name("Custom SSH terminal type")
                    .on_text_changed(
                        context.callback(move |v| Message::Edit(id, Field::CustomTerminal, v)),
                    ),
            ));
        }
        StackPanel::new().spacing(10.0).keyed_children(fields)
    }

    fn device_key(&self) -> View {
        let Self { id, context, draft } = *self;
        let mut fields = Vec::new();
        fields.push(KeyedView::new(
            "generate",
            Button::new()
                .is_enabled(!draft.generating)
                .on_click(context.callback(move |_| Message::GenerateKey(id)))
                .content(if draft.generating {
                    "Generating device key…"
                } else {
                    "Generate device key (Ed25519)"
                }),
        ));
        if let Some(device) = &draft.device {
            fields.push(KeyedView::new(
                "identity",
                TextBlock::new()
                    .text(format!(
                        "{} · {}\n{}",
                        device.device,
                        device.fingerprint,
                        device.path.display()
                    ))
                    .text_wrapping(TextWrapping::Wrap),
            ));
            fields.push(KeyedView::new(
                "copy",
                Button::new()
                    .on_click(context.callback(move |_| Message::CopyPublicKey(id)))
                    .content("Copy public key"),
            ));
            fields.push(KeyedView::new("help", TextBlock::new().text("Private key: Windows-user DPAPI encryption and a restricted ACL. For another host, append the copied public line to ~/.ssh/authorized_keys. OpenSSH cannot read the DPAPI file directly.").text_wrapping(TextWrapping::Wrap)));
        }
        StackPanel::new().spacing(10.0).keyed_children(fields)
    }

    fn game(&self) -> View {
        let Self { id, context, draft } = *self;
        let mut fields = Vec::new();
        for (name, label, value) in [
            (
                "rustmush",
                "RustMUSH server (device keys and session resume)",
                draft.player.rustmush,
            ),
            (
                "game_mode",
                "Game mode (suppress held-key repeats)",
                draft.player.game_mode,
            ),
            ("mute", "Mute this profile", draft.player.mute),
            (
                "remote_sounds",
                "Allow remote named sounds (OSC 440)",
                draft.player.remote_sounds_enabled(),
            ),
            (
                "sync_assets",
                "Allow remote asset synchronization over SFTP",
                draft.player.sync_assets_enabled(),
            ),
            (
                "alternate_scroll",
                "Send wheel as arrow keys on the alternate screen",
                draft.player.alternate_scroll_enabled(),
            ),
        ] {
            fields.push(KeyedView::new(
                name,
                CheckBox::new()
                    .is_checked(value)
                    .on_is_checked_changed(
                        context.callback(move |value| Message::DraftPlayer(id, name.into(), value)),
                    )
                    .content(label),
            ));
        }
        fields.push(KeyedView::new(
            "bell-label",
            TextBlock::new().text("Bell sound name (system, off, or a named WAV)"),
        ));
        fields.push(KeyedView::new(
            "bell",
            draft
                .input_for(Field::Bell)
                .automation_name("Bell sound name")
                .text(&draft.player.bell)
                .on_text_changed(context.callback(move |v| Message::Edit(id, Field::Bell, v))),
        ));
        StackPanel::new().spacing(8.0).keyed_children(fields)
    }

    fn feedback(&self) -> View {
        let Self { id, context, draft } = *self;
        let label = TextBlock::new().text_wrapping(TextWrapping::Wrap);
        if let Some(reason) = draft.busy_reason() {
            let reason = label
                .text(reason)
                .vertical_alignment(VerticalAlignment::Center);
            let action = if draft.test.running.is_some() {
                Some(
                    Button::new()
                        .grid_column(1)
                        .on_click(context.callback(move |_| Message::CancelTest(id)))
                        .content("Cancel test"),
                )
            } else if let Some(edit) = draft.pending_edit() {
                let (show, clear) = match edit {
                    PendingEdit::Jump(_) => ("Show jump edit", "Discard jump edit"),
                    PendingEdit::Forward(_) => ("Show forward", "Clear ports"),
                };
                return Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        reason,
                        Button::new()
                            .grid_column(1)
                            .style(ButtonStyle::Subtle)
                            .on_click(context.callback(move |_| {
                                Message::RevealProfileEdit(id, edit, Reveal::Focus(0))
                            }))
                            .content(show),
                        Button::new()
                            .grid_column(2)
                            .on_click(context.callback(move |_| match edit {
                                PendingEdit::Jump(_) => {
                                    Message::ProfileJump(id, profile_jumps::Edit::Cancel)
                                }
                                PendingEdit::Forward(revision) => Message::ProfileForward(
                                    id,
                                    profile_forwards::Edit::Clear(revision),
                                ),
                            }))
                            .content(clear),
                    ));
            } else {
                None
            };
            if let Some(action) = action {
                return Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((reason, action));
            }
            return reason.into();
        }
        if draft.has_pasted_destination() {
            return self.review_destination();
        }
        if let Some(feedback) = draft.test.feedback(draft.error.as_deref()) {
            return feedback;
        }
        if draft.saved {
            return label
                .text("Changes saved.")
                .foreground(Color::rgb(130, 220, 160))
                .into();
        }
        View::empty()
    }

    fn actions(&self) -> View {
        let Self { id, context, draft } = *self;
        let enabled = draft.save_blocker().is_none();
        let is_new = matches!(draft.origin, DraftOrigin::New);
        let button = |label: &str| {
            TextBlock::new()
                .text(label)
                .text_wrapping(TextWrapping::Wrap)
        };
        let connect = Button::new()
            .grid_column(if is_new { 0 } else { 1 })
            .style(is_new.then_some(ButtonStyle::Accent))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name("Save and connect")
            .is_enabled(enabled)
            .on_click(context.callback(move |_| Message::SaveProfile(id)))
            .content(button("Save and connect"));
        let (primary, secondary) = if is_new {
            (
                connect,
                Button::new()
                    .grid_column(1)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_enabled(enabled)
                    .automation_name("Connect without saving")
                    .on_click(context.callback(move |_| Message::ConnectOnce(id)))
                    .content(button("Connect without saving")),
            )
        } else {
            (
                Button::new()
                    .style(ButtonStyle::Accent)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .automation_name("Save profile changes")
                    .is_enabled(enabled)
                    .on_click(context.callback(move |_| Message::SaveProfileOnly(id)))
                    .content(button(if matches!(draft.origin, DraftOrigin::Copy(_)) {
                        "Save copy"
                    } else {
                        "Save changes"
                    })),
                connect,
            )
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                primary,
                secondary,
                Button::new()
                    .grid_column(2)
                    .on_click(context.callback(move |_| Message::CancelConnectionForm(id)))
                    .content(if draft.saved && draft.pending_edit().is_none() {
                        "Close"
                    } else {
                        "Cancel"
                    }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use profile_jumps::Edit;

    #[test]
    fn close_review_ignores_validation_and_layout_but_preserves_unfinished_ssh_fields() {
        let mut form = ProfileDraft::default();
        form.target_field(Field::Host);
        form.error = Some("old feedback".into());
        assert!(!form.has_changes());
        form.edit(Field::Port, "".into());
        assert!(form.has_changes());
        form.edit(Field::Port, "22".into());
        assert!(!form.has_changes());
        form.edit(Field::HostKeyAlias, "Gateway".into());
        assert!(form.has_changes());
        form.saved = true;
        assert!(!form.has_changes());
        form.jump_editor
            .update(&mut form.proxy_jump, profile_jumps::Edit::Add);
        assert!(form.has_changes());
        form.jump_editor
            .update(&mut form.proxy_jump, profile_jumps::Edit::Cancel);
        assert!(!form.has_changes());
        form.forward_editor.update(
            &mut form.local_forwards,
            profile_forwards::Edit::Local("80".into()),
        );
        assert!(form.has_changes());
        form.forward_editor.update(
            &mut form.local_forwards,
            profile_forwards::Edit::Local(String::new()),
        );
        assert!(!form.has_changes());
    }

    #[test]
    fn opening_focus_is_not_an_error_and_yields_to_edits_and_validation() {
        let mut draft = ProfileDraft::default();
        for field in [Field::Name, Field::Host] {
            draft.target_field(Field::Name);
            assert!(draft.error.is_none());
            assert!(draft.target_input(Field::Name).is_some());
            draft.edit(field, "server".to_owned());
            assert!(draft.reveal.is_none());
        }
        let opening = draft.target_field(Field::Name);
        let replacement = draft.target_field(Field::User);
        assert!(!Arc::ptr_eq(&opening, &replacement));
        assert!(draft.target_input(Field::Name).is_none());
        assert!(draft.target_input(Field::User).is_some());
    }

    #[test]
    fn hidden_command_threshold_preserves_a_valid_cutoff_without_blocking_save() {
        let mut draft = ProfileDraft {
            host: "host.test".into(),
            user: "ops".into(),
            command_notifications: CommandNotifications::Long,
            ..Default::default()
        };
        draft.edit(Field::LongCommandSeconds, "45".into());
        draft.command_notifications = CommandNotifications::Failed;
        assert_eq!(
            draft
                .ssh_options()
                .unwrap()
                .long_command_seconds
                .to_string(),
            "45"
        );
        draft.edit(Field::LongCommandSeconds, String::new());
        assert_eq!(
            draft.ssh_options().unwrap().long_command_seconds,
            LongCommandSeconds::default()
        );
        draft.command_notifications = CommandNotifications::Long;
        assert!(draft.ssh_options().is_err());
        assert!(profile_long_command_seconds("", draft.command_notifications, true).is_ok());
    }

    #[test]
    fn invalid_settings_point_to_the_field_in_the_correct_section() {
        let base = ProfileDraft {
            host: "host.test".into(),
            user: "ops".into(),
            ..Default::default()
        };
        base.ssh_options().unwrap();
        for (field, value) in [
            (Field::RemoteStartingDirectory, "relative"),
            (Field::ConnectTimeout, "0"),
            (Field::KeepaliveInterval, "bad"),
            (Field::KeepaliveMax, "0"),
            (Field::GroupPrompt, "("),
            (Field::HostKeyAlias, "*.unsafe"),
            (Field::AgentPipe, "invalid"),
            (Field::ReconnectWindow, "0"),
            (Field::ScrollbackLines, "-1"),
            (Field::LongCommandSeconds, "0"),
            (Field::FontSize, "bad"),
            (Field::CustomTerminal, ""),
            (Field::Bell, "bad/name"),
        ] {
            let mut draft = base.clone();
            draft.player.reconnect = true;
            draft.command_notifications = CommandNotifications::Long;
            draft.terminal_preset = 2;
            draft.custom_terminal = "xterm".into();
            let section = match field {
                Field::ScrollbackLines
                | Field::LongCommandSeconds
                | Field::FontSize
                | Field::CustomTerminal => Section::Terminal,
                Field::Bell => Section::Game,
                _ => Section::Connection,
            };
            draft.edit(field, value.into());
            let error = draft.ssh_options().unwrap_err();
            assert_eq!(
                error.downcast_ref::<Invalid>().map(|e| e.field),
                Some(field),
                "{error:#}"
            );
            assert_eq!(field.section(), Some(section));
            assert_eq!(
                error.to_string().matches(section.label()).count(),
                1,
                "{error:#}"
            );
        }
    }

    #[test]
    fn essential_errors_keep_shared_prompts_and_target_only_the_active_login_method() {
        for (field, value, auth) in [
            (Field::Host, "", 0),
            (Field::Host, "*.example", 0),
            (Field::User, "", 0),
            (Field::User, "not valid", 0),
            (Field::Port, "65536", 0),
            (Field::Identity, "", PRIVATE_KEY_AUTH),
            (Field::Certificate, "", AGENT_CERTIFICATE_AUTH),
            (Field::AgentFingerprint, "broken", AGENT_CERTIFICATE_AUTH),
            (Field::AgentFingerprint, "broken", SPECIFIC_AGENT_KEY_AUTH),
        ] {
            let mut draft = ProfileDraft {
                host: "host.test".into(),
                user: "ops".into(),
                certificate: "user-cert.pub".into(),
                authentication: auth,
                ..Default::default()
            };
            draft.edit(field, value.into());
            let error = draft.ssh_options().unwrap_err();
            let invalid = error.downcast_ref::<Invalid>().unwrap();
            assert_eq!(invalid.field, field, "{error:#}");
            assert_eq!(field.section(), None);
            assert_eq!(error.to_string(), invalid.message);
        }
    }

    #[test]
    fn a_pending_forward_cannot_be_silently_omitted_from_the_connection() {
        use profile_forwards::Edit as Ports;
        let mut draft = ProfileDraft {
            host: "example.com".into(),
            user: "demo".into(),
            ..Default::default()
        };
        let update = |draft: &mut ProfileDraft, action| {
            draft
                .forward_editor
                .update(&mut draft.local_forwards, action)
        };
        update(&mut draft, Ports::Expand(true));
        assert!(draft.ssh_options().is_ok());
        update(&mut draft, Ports::Local("3000".into()));
        let revision = draft.forward_editor.pending_edit().unwrap();
        update(&mut draft, Ports::Expand(false));
        assert!(
            draft
                .ssh_options()
                .unwrap_err()
                .to_string()
                .contains("remote port")
        );
        for value in ["0", "65536", "test"] {
            update(&mut draft, Ports::Remote(value.into()));
            assert!(!update(&mut draft, Ports::Add((3000, 443))));
            assert!(draft.save_blocker().unwrap().contains("remote port"));
        }
        update(&mut draft, Ports::Remote("443".into()));
        update(&mut draft, Ports::Clear(revision));
        assert!(draft.save_blocker().unwrap().contains("Add saved forward"));
        assert!(draft.local_forwards.is_empty());
        assert!(update(&mut draft, Ports::Add((3000, 443))));
        let original = draft.ssh_options().unwrap();
        assert_eq!(original.local_forwards.len(), 1);
        assert!(!original.local_forwards[0].start_on_connect);
        update(&mut draft, Ports::Remote("443".into()));
        assert!(draft.save_blocker().unwrap().contains("Windows port"));
        update(&mut draft, Ports::Local("03000".into()));
        assert!(draft.save_blocker().unwrap().contains("already"));
        assert!(!update(&mut draft, Ports::Add((3000, 443))));
        let revision = draft.forward_editor.pending_edit().unwrap();
        draft.jump_editor.update(&mut draft.proxy_jump, Edit::Add);
        assert!(matches!(draft.pending_edit(), Some(PendingEdit::Jump(_))));
        draft
            .jump_editor
            .update(&mut draft.proxy_jump, Edit::Cancel);
        assert_eq!(draft.pending_edit(), Some(PendingEdit::Forward(revision)));
        update(&mut draft, Ports::Clear(revision));
        assert_eq!(draft.ssh_options().unwrap(), original);
    }

    #[test]
    fn inspecting_sections_is_safe_and_only_unfinished_work_blocks_save() {
        let mut draft = ProfileDraft {
            host: "example.com".into(),
            user: "demo".into(),
            ..Default::default()
        };
        assert!(draft.expanded.is_empty());
        draft
            .jump_editor
            .update(&mut draft.proxy_jump, Edit::Expand(true));
        assert!(draft.save_blocker().is_none());
        let original = draft.ssh_options().unwrap();

        draft.jump_editor.update(&mut draft.proxy_jump, Edit::Add);
        draft
            .jump_editor
            .update(&mut draft.proxy_jump, Edit::Expand(false));
        let reason = draft.save_blocker().unwrap();
        assert!(reason.contains("SSH jump hosts"));
        assert_eq!(draft.ssh_options().unwrap_err().to_string(), reason);
        draft
            .jump_editor
            .update(&mut draft.proxy_jump, Edit::Cancel);
        assert!(draft.save_blocker().is_none());
        assert_eq!(draft.ssh_options().unwrap(), original);

        draft.generating = true;
        let reason = draft.save_blocker().unwrap();
        assert!(reason.contains("device key"));
        assert_eq!(draft.ssh_options().unwrap_err().to_string(), reason);
        draft.generating = false;
        assert!(draft.save_blocker().is_none());
    }
}
