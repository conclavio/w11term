use super::*;
use std::cell::OnceCell;
use w11term::{options::SshCommand, quick_connect_history::Store, workspace::SshStartup};

pub(super) const LABEL: &str = "Quick connect…";
pub(super) const FROM_SELECTION: &str = "Quick connect from selected address";
const CLEAR_RECENT: &str = "Clear recent addresses";
const FORGET_PREFIX: &str = "Forget ";
const MAX_ADDRESS_BYTES: usize = 2048;
// MenuFlyout restores focus to its owner during its close animation.
const AFTER_MENU_MS: u32 = 200;
const AFTER_LAYOUT_MS: u32 = 40;

struct PendingFocus {
    token: Arc<()>,
    _timer: crate::ui_timer::RetryTimer,
    remaining: u8,
}

#[derive(Default)]
pub(super) struct Draft {
    destination: String,
    directory: String,
    pub(super) authentication: usize,
    pub(super) identity: String,
    pub(super) certificate: String,
    agent_fingerprint: String,
    agent_pipe: String,
    pub(super) error: Option<String>,
    pub(super) test: profile_test::State,
    input: ElementRef<TextBox>,
    focus: Option<PendingFocus>,
    actions: OnceCell<FormActions>,
    pane_watch: OnceCell<Arc<()>>,
    recent: Vec<String>,
    recent_callback: OnceCell<Callback<String>>,
}

impl Draft {
    pub(super) fn has_input(&self) -> bool {
        self.authentication != 0
            || [
                &self.destination,
                &self.directory,
                &self.identity,
                &self.certificate,
                &self.agent_fingerprint,
                &self.agent_pipe,
            ]
            .iter()
            .any(|field| !field.is_empty())
    }

    pub(super) fn edited(&mut self) {
        self.focus = None;
        self.error = None;
        self.test = Default::default();
    }

    pub(super) fn can_submit(&self) -> bool {
        self.test.running.is_none()
            && !self.destination.trim().is_empty()
            && !SshCommand::recognizes(&self.destination)
    }

    // Validate the exact settings that Connect will use. Only Connect
    // submits the startup request or records the destination in history.
    pub(super) fn prepare(
        &self,
        catalog: &Path,
    ) -> anyhow::Result<(SshOptions, Option<SshStartup>)> {
        let mut options = SshOptions::from_destination(&self.destination)?;
        options.authentication = ssh_authentication(
            self.authentication,
            &self.identity,
            &self.certificate,
            &self.agent_fingerprint,
            None,
        )?;
        options.agent_pipe = ssh_agent_pipe(&options.authentication, &self.agent_pipe)?;
        options.prepare_profile_connection(catalog)?;
        let startup = (!self.directory.is_empty())
            .then(|| SshStartup::new(&options, self.directory.clone(), String::new()))
            .transpose()?;
        Ok((options, startup))
    }

    pub(super) fn deactivate(&mut self) {
        self.focus = None;
        self.pane_watch.take();
    }

    pub(super) fn activate(&mut self, id: TabId, context: &ComponentContext<TerminalApp>) {
        if self.focus.is_none() {
            self.schedule_focus(id, AFTER_LAYOUT_MS, context);
        }
    }

    fn schedule_focus(&mut self, id: TabId, delay: u32, context: &ComponentContext<TerminalApp>) {
        let token = Arc::new(());
        let tick = token.clone();
        let sender = context.sender();
        let timer = crate::ui_timer::RetryTimer::with_next_delay(delay, move || {
            sender.send(Message::QuickConnect(Action::Focus(id, tick.clone())));
            AFTER_LAYOUT_MS
        });
        self.focus = timer.ok().map(|timer| PendingFocus {
            token,
            _timer: timer,
            remaining: 5,
        });
        if self.focus.is_none() {
            let _ = self.input.request_focus();
        }
    }

    fn focus_tick(&mut self, id: TabId, token: Arc<()>, context: &ComponentContext<TerminalApp>) {
        let Some(pending) = self
            .focus
            .as_mut()
            .filter(|p| Arc::ptr_eq(&p.token, &token))
        else {
            return;
        };
        pending.remaining -= 1;
        if pending.remaining == 0 {
            self.focus = None;
        }
        let _ = self.input.request_bring_into_view();
        let sender = context.sender();
        let _ = self.input.request_focus_result(move |result| {
            if result.unwrap_or(false) {
                sender.send(Message::QuickConnect(Action::Focused(id, token.clone())));
            }
        });
    }

    pub(super) fn address(&self) -> Option<(String, String, u16)> {
        if self.destination.len() > MAX_ADDRESS_BYTES {
            return None;
        }
        let address = SshOptions::from_destination(&self.destination).ok()?;
        Some((address.host, address.user, address.port))
    }

    fn pane_address(&self) -> Option<String> {
        let (host, user, port) = self.address()?;
        Some(host_groups::ssh_address(&user, &host, port))
    }

    // Copy the editable fields before resolving keys or preparing a connection.
    // The user can still complete authentication in the full editor.
    fn new_profile(&self) -> anyhow::Result<ProfileDraft> {
        let mut profile = self.profile_for(&self.destination)?;
        // Only this direct copy preserves the tested settings. A reviewed
        // command may add a key or jumps after profile_for returns. Never
        // transfer prompt state or use a test as a saved host-key pin.
        if let Some(Ok(report)) = &self.test.result
            && self.test.running.is_none()
            && report.route.jump_hosts.is_empty()
            && let Ok((host, user, port)) =
                parse_ssh_address(&profile.host, &profile.user, &profile.port)
        {
            let peer = &report.route.destination;
            if peer.host == host
                && peer.user == user
                && peer.port == port
                && peer.host_key_alias.is_none()
            {
                profile.test.result = Some(Ok(report.clone()));
                profile.test.expanded = self.test.expanded;
            }
        }
        Ok(profile)
    }

    pub(super) fn profile_for(&self, destination: &str) -> anyhow::Result<ProfileDraft> {
        let address = SshOptions::from_destination(destination)?;
        Ok(ProfileDraft {
            host: address.host,
            user: address.user,
            port: address.port.to_string(),
            remote_starting_directory: self.directory.clone(),
            authentication: self.authentication,
            identity: self.identity.clone(),
            certificate: self.certificate.clone(),
            agent_fingerprint: self.agent_fingerprint.clone(),
            agent_pipe: self.agent_pipe.clone(),
            ..Default::default()
        })
    }
}

struct FormActions {
    address: Callback<String>,
    directory: Callback<String>,
    authentication: Callback<Option<usize>>,
    review: Callback<()>,
    test: Callback<()>,
    cancel_test: Callback<()>,
    profile: Callback<()>,
    connect: Callback<()>,
}

pub enum Action {
    FromSelection(Option<clipboard_paste::Origin>),
    Focus(TabId, Arc<()>),
    Focused(TabId, Arc<()>),
    Address(TabId, String),
    Directory(TabId, String),
    ReviewSshCommand(TabId),
    BrowsePanes(TabId, String),
    Recent(TabId, String),
    Authentication(TabId, Option<usize>),
    Identity(TabId, String),
    Certificate(TabId, String),
    AgentFingerprint(TabId, String),
    AgentPipe(TabId, String),
    NewProfile(TabId),
    Connect(TabId),
}

impl TerminalApp {
    pub(super) fn open_quick_connect(&mut self, context: &ComponentContext<Self>) {
        self.show_quick_connect(None, context);
    }

    fn quick_connect_selection(
        &mut self,
        origin: Option<clipboard_paste::Origin>,
        context: &ComponentContext<Self>,
    ) {
        let Some(origin) = origin.filter(|origin| self.paste_origin() == Some(*origin)) else {
            return;
        };
        let Some(Page::Terminal(tab)) = self.tabs.active().map(|tab| &tab.page) else {
            return;
        };
        let frame = tab.session.frames.load();
        if frame.connection_generation != origin.connection {
            return;
        }
        let Some(selection) = self.terminal_selection(tab, &frame) else {
            return;
        };
        let Some(text) = selection.visible_logical_line(&frame, MAX_ADDRESS_BYTES) else {
            self.window_error = Some(format!(
                "Select one fully visible SSH address of at most {MAX_ADDRESS_BYTES} bytes."
            ));
            return;
        };
        let destination = text.trim();
        if let Err(error) = SshOptions::from_destination(destination) {
            self.window_error = Some(format!("Select one SSH address with a username. {error}"));
            return;
        }
        self.show_quick_connect(Some(destination.to_owned()), context);
    }

    pub(super) fn show_quick_connect(
        &mut self,
        destination: Option<String>,
        context: &ComponentContext<Self>,
    ) {
        let existing = if destination.is_none() {
            self.tabs
                .active_id()
                .filter(|id| {
                    matches!(
                        self.tabs.get(*id).map(|tab| &tab.page),
                        Some(Page::QuickConnect(_))
                    )
                })
                .or_else(|| {
                    self.tabs
                        .entries()
                        .iter()
                        .find(|entry| matches!(entry.value.page, Page::QuickConnect(_)))
                        .map(|entry| entry.id)
                })
        } else {
            None
        };
        let id = match existing {
            Some(id) => {
                self.tabs.select(id);
                id
            }
            None => {
                let label = if destination.is_some() {
                    "Quick connect review"
                } else {
                    "Quick connect"
                };
                let id = self.tabs.insert(AppTab {
                    label: label.into(),
                    page: Page::QuickConnect(Draft {
                        destination: destination.unwrap_or_default(),
                        ..Default::default()
                    }),
                });
                self.sync_selection(context);
                id
            }
        };
        if let Some(Page::QuickConnect(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) {
            draft.recent = match Store::user().and_then(|store| store.list()) {
                Ok(addresses) => addresses,
                Err(error) => {
                    log::warn!("Could not read recent SSH addresses. {error:#}");
                    Vec::new()
                }
            };
            draft.schedule_focus(id, AFTER_MENU_MS, context);
        }
        self.activate(context);
    }

    pub(super) fn edit_quick_connect(&mut self, action: Action, context: &ComponentContext<Self>) {
        let id = match &action {
            Action::FromSelection(origin) => return self.quick_connect_selection(*origin, context),
            Action::Focus(id, _)
            | Action::Focused(id, _)
            | Action::Address(id, _)
            | Action::Directory(id, _)
            | Action::ReviewSshCommand(id)
            | Action::BrowsePanes(id, _)
            | Action::Recent(id, _)
            | Action::Authentication(id, _)
            | Action::Identity(id, _)
            | Action::Certificate(id, _)
            | Action::AgentFingerprint(id, _)
            | Action::AgentPipe(id, _)
            | Action::NewProfile(id)
            | Action::Connect(id) => *id,
        };
        let active = self.tabs.active_id() == Some(id);
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        let Page::QuickConnect(draft) = &mut tab.page else {
            return;
        };
        match action {
            Action::Focus(_, token) => {
                if active
                    && draft.test.running.is_none()
                    && self.picker.is_none()
                    && self.identity_picker.is_none()
                {
                    draft.focus_tick(id, token, context);
                } else {
                    draft.deactivate();
                }
            }
            Action::Focused(_, token) => {
                if draft
                    .focus
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(&p.token, &token))
                {
                    draft.focus = None;
                }
            }
            Action::Address(_, value) if draft.destination != value => {
                draft.pane_watch.take();
                draft.destination = value;
                draft.edited();
            }
            Action::BrowsePanes(_, offered)
                if active
                    && self.picker.is_none()
                    && self.identity_picker.is_none()
                    && draft.pane_address().as_ref() == Some(&offered) =>
            {
                draft.deactivate();
                self.browse_quick_connect_panes(offered, context);
            }
            Action::Directory(_, value) if draft.directory != value => {
                draft.directory = value;
                draft.edited();
            }
            Action::ReviewSshCommand(_) if active && SshCommand::recognizes(&draft.destination) => {
                match SshCommand::parse(&draft.destination) {
                    Ok(command) if !command.proxy_jump.is_empty() => {
                        // Quick Connect has no hop editor. Keep the original command in
                        // place so it cannot turn into a direct connection on return.
                        match draft.profile_for(&command.destination) {
                            Ok(mut profile) => {
                                profile.apply_command_fields(command.identity, command.proxy_jump);
                                draft.error = None;
                                return self.open_profile_draft(profile, context);
                            }
                            Err(error) => draft.error = Some(format!("{error:#}")),
                        }
                    }
                    Ok(command) => {
                        draft.edited();
                        draft.destination = command.destination;
                        if let Some(identity) = command.identity {
                            draft.identity = identity;
                            draft.certificate.clear();
                            draft.authentication = PRIVATE_KEY_AUTH;
                        }
                        draft.error = None;
                    }
                    Err(error) => draft.error = Some(format!("{error:#}")),
                }
                draft.schedule_focus(id, AFTER_LAYOUT_MS, context);
            }
            Action::Recent(_, label)
                if active && label == KeyAction::FindRecentAddress.binding().label =>
            {
                self.open_recent_address_search(context);
            }
            Action::Recent(_, label) if active => {
                let result = Store::user().and_then(|store| {
                    if label == CLEAR_RECENT {
                        store.clear()?;
                        draft.recent.clear();
                    } else if let Some(address) = label.strip_prefix(FORGET_PREFIX) {
                        draft.recent = store.forget(address)?;
                    } else {
                        draft.recent = store.list()?;
                        anyhow::ensure!(
                            draft.recent.contains(&label),
                            "That address is no longer in recent history"
                        );
                        if draft.destination != label {
                            draft.edited();
                            draft.pane_watch.take();
                            draft.destination = label;
                        }
                    }
                    Ok(())
                });
                draft.error = result.err().map(|error| format!("{error:#}"));
                draft.schedule_focus(id, AFTER_MENU_MS, context);
            }
            Action::Authentication(_, Some(index)) if draft.authentication != index => {
                draft.authentication = index;
                draft.edited();
            }
            Action::Identity(_, value) if draft.identity != value => {
                draft.identity = value;
                draft.edited();
            }
            Action::Certificate(_, value) if draft.certificate != value => {
                draft.certificate = value;
                draft.edited();
            }
            Action::AgentFingerprint(_, value) if draft.agent_fingerprint != value => {
                draft.agent_fingerprint = value;
                draft.edited();
            }
            Action::AgentPipe(_, value) if draft.agent_pipe != value => {
                draft.agent_pipe = value;
                draft.edited();
            }
            Action::NewProfile(_) if active && draft.can_submit() => match draft.new_profile() {
                Ok(profile) => {
                    draft.error = None;
                    self.open_profile_draft(profile, context);
                }
                Err(error) => draft.error = Some(format!("{error:#}")),
            },
            Action::Connect(_) if active && draft.can_submit() => {
                match draft.prepare(self.store.path()) {
                    Ok((options, startup)) => {
                        if let Err(error) =
                            Store::user().and_then(|store| store.remember(&draft.destination))
                        {
                            log::warn!("Could not remember the SSH destination. {error:#}");
                        }
                        let policy = self.appearance.read().unwrap().pane_preferences();
                        *tab = if let Some(startup) = startup {
                            let session = Session::start_workspace_ssh(
                                options.clone(),
                                TerminalSize::default(),
                                policy,
                                startup.clone(),
                            );
                            let source = Source::Ssh(options);
                            let mut tab =
                                live_tab_for_session(source_label(&source), source, session);
                            if let Page::Terminal(live) = &mut tab.page {
                                live.startup = Some(Box::new(startup));
                            }
                            tab
                        } else {
                            let source = Source::Ssh(options);
                            live_tab(source_label(&source), source, policy)
                        };
                        self.sync_selection(context);
                        self.activate(context);
                    }
                    Err(error) => draft.error = Some(format!("{error:#}")),
                }
            }
            _ => {}
        }
    }
}

fn open_panes(
    app: &TerminalApp,
    id: TabId,
    draft: &Draft,
    context: &ViewContext<TerminalApp>,
) -> View {
    let Some(address) = draft.pane_address() else {
        return View::empty();
    };
    if app.picker.is_none() {
        app.watch_window_search(
            tab_windows::SearchScope::Panes,
            draft.pane_watch.get_or_init(|| Arc::new(())),
        );
    }
    let count = app.open_ssh_pane_count(&address);
    if count == 0 {
        return View::empty();
    }
    let unit = if count == 1 { "pane" } else { "panes" };
    let display = w11term::diagnostic_text::approval_text_preview(&address, 320);
    Button::new()
        .grid_column(2)
        .style(ButtonStyle::Subtle)
        .automation_name(format!("Find {count} open {unit} for {display}"))
        .on_click(
            context
                .callback(move |_| Message::QuickConnect(Action::BrowsePanes(id, address.clone()))),
        )
        .content(format!("{count} open"))
        .tooltip_with(title_tools::below("Find open panes for this SSH address"))
}

pub(super) fn view(
    app: &TerminalApp,
    id: TabId,
    draft: &Draft,
    context: &ViewContext<TerminalApp>,
) -> View {
    let can_browse = app.identity_picker.is_none();
    // Changing either native edit field can republish the form while the other
    // field's change or a click on Connect is still queued.
    let actions = draft.actions.get_or_init(|| FormActions {
        address: context.callback(move |value| Message::QuickConnect(Action::Address(id, value))),
        directory: context
            .callback(move |value| Message::QuickConnect(Action::Directory(id, value))),
        authentication: context
            .callback(move |value| Message::QuickConnect(Action::Authentication(id, value))),
        review: context.callback(move |_| Message::QuickConnect(Action::ReviewSshCommand(id))),
        test: context.callback(move |_| Message::TestConnection(id)),
        cancel_test: context.callback(move |_| Message::CancelTest(id)),
        profile: context.callback(move |_| Message::QuickConnect(Action::NewProfile(id))),
        connect: context.callback(move |_| Message::QuickConnect(Action::Connect(id))),
    });
    let has_command = SshCommand::recognizes(&draft.destination);
    let can_submit = draft.can_submit();
    let review = if has_command {
        Button::new()
            .on_click(actions.review.clone())
            .content("Review SSH command")
    } else {
        View::empty()
    };
    let recent = if draft.recent.is_empty() {
        View::empty()
    } else {
        let mut items: Vec<_> = draft
            .recent
            .iter()
            .enumerate()
            .map(|(index, address)| MenuItem::item(format!("address-{index}"), address))
            .collect();
        items.push(MenuItem::separator("recent-actions"));
        items.push(MenuItem::item(
            "find-recent",
            KeyAction::FindRecentAddress.binding().label,
        ));
        items.push(MenuItem::submenu(
            "forget-recent",
            "Forget address",
            draft.recent.iter().enumerate().map(|(index, address)| {
                MenuItem::item(
                    format!("forget-{index}"),
                    format!("{FORGET_PREFIX}{address}"),
                )
            }),
        ));
        items.push(MenuItem::item("clear-recent", CLEAR_RECENT));
        Button::new()
            .grid_column(1)
            .content("Recent addresses")
            .menu(Menu::new(
                items,
                draft
                    .recent_callback
                    .get_or_init(|| {
                        context
                            .callback(move |label| Message::QuickConnect(Action::Recent(id, label)))
                    })
                    .clone(),
            ))
    };
    let mut fields = vec![
        KeyedView::new(
            "title",
            Grid::new()
                .min_height(32.0)
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text("Quick connect")
                        .font_size(22.0)
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    app.saved_profile_button(id, None, context),
                    open_panes(app, id, draft, context),
                )),
        ),
        KeyedView::new(
            "destination",
            StackPanel::new().spacing(5.0).children((
                TextBlock::new().text("SSH destination"),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBox::new()
                            .automation_name("SSH destination")
                            .element_ref(&draft.input)
                            .placeholder_text("user@host:port, ssh:// URL, or ssh command")
                            .text(&draft.destination)
                            .on_text_changed(actions.address.clone()),
                        recent,
                    )),
                review,
            )),
        ),
        KeyedView::new(
            "directory",
            StackPanel::new().spacing(5.0).children((
                TextBlock::new().text("Remote starting directory (optional)"),
                TextBox::new()
                    .automation_name("Remote starting directory")
                    .placeholder_text("/home/me/project")
                    .text(&draft.directory)
                    .on_text_changed(actions.directory.clone()),
            )),
        ),
        KeyedView::new(
            "authentication",
            StackPanel::new().spacing(5.0).children((
                TextBlock::new().text("Authentication"),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        ComboBox::new()
                            .automation_name("Authentication")
                            .items_source(SSH_AUTH_LABELS[..WINDOWS_VAULT_AUTH].iter().copied())
                            .selected_index(draft.authentication)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .on_selection_changed(actions.authentication.clone()),
                        if draft.test.running.is_some() {
                            Button::new()
                                .grid_column(1)
                                .on_click(actions.cancel_test.clone())
                                .content("Cancel test")
                        } else {
                            Button::new()
                                .grid_column(1)
                                .is_enabled(can_submit)
                                .on_click(actions.test.clone())
                                .content("Test connection")
                        },
                    )),
            )),
        ),
    ];
    use identity_picker::{Kind, Target};
    if uses_agent_auth(draft.authentication) {
        fields.push(KeyedView::new(
            "agent-pipe",
            agent_key_picker::pipe_field(
                "SSH agent pipe (optional)",
                &draft.agent_pipe,
                context.callback(move |value| Message::QuickConnect(Action::AgentPipe(id, value))),
            ),
        ));
    }
    if draft.authentication == PRIVATE_KEY_AUTH {
        fields.push(KeyedView::new(
            "identity",
            identity_picker::field(
                TextBox::new(),
                Target::Endpoint(id, Kind::PrivateKey),
                &draft.identity,
                can_browse,
                context.callback(move |value| Message::QuickConnect(Action::Identity(id, value))),
                context,
            ),
        ));
    }
    if let Some(kind) = Kind::certificate(draft.authentication) {
        fields.push(KeyedView::new(
            "certificate",
            identity_picker::field(
                TextBox::new(),
                Target::Endpoint(id, kind),
                &draft.certificate,
                can_browse,
                context
                    .callback(move |value| Message::QuickConnect(Action::Certificate(id, value))),
                context,
            ),
        ));
    }
    if draft.authentication == SPECIFIC_AGENT_KEY_AUTH {
        fields.push(KeyedView::new(
            "agent-key",
            agent_key_picker::field(
                None,
                "SSH agent key fingerprint",
                &draft.agent_fingerprint,
                &draft.agent_pipe,
                context.callback(move |value| {
                    Message::QuickConnect(Action::AgentFingerprint(id, value))
                }),
            ),
        ));
    } else if draft.authentication == AGENT_CERTIFICATE_AUTH {
        fields.push(KeyedView::new(
            "agent-certificate-pin",
            agent_key_picker::optional_pin(
                TextBox::new(),
                "Agent key fingerprint (optional)",
                &draft.agent_fingerprint,
                context.callback(move |value| {
                    Message::QuickConnect(Action::AgentFingerprint(id, value))
                }),
            ),
        ));
    }
    if let Some(test) = &draft.test.running {
        fields.push(KeyedView::new(
            "testing",
            TextBlock::new()
                .text(&test.status)
                .text_wrapping(TextWrapping::Wrap),
        ));
    } else if let Some(feedback) = draft.test.feedback(draft.error.as_deref()) {
        fields.push(KeyedView::new("feedback", feedback));
    }
    fields.push(KeyedView::new(
        "actions",
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                Button::new()
                    .style(ButtonStyle::Accent)
                    .is_enabled(can_submit)
                    .on_click(actions.connect.clone())
                    .content("Connect"),
                Button::new()
                    .is_enabled(can_submit)
                    .on_click(actions.profile.clone())
                    .content(NEW_PROFILE)
                    .tooltip_with(title_tools::below(
                        "Copy these details into a new SSH profile",
                    )),
                Button::new()
                    .on_click(context.callback(move |_| Message::CancelConnectionForm(id)))
                    .content("Cancel"),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(
                        context.callback(|_| Message::ImportConfig(config_import::Action::Show)),
                    )
                    .content("OpenSSH aliases…"),
            )),
    ));
    if let Some(details) = draft.test.details_view(id, context) {
        fields.push(KeyedView::new("test-details", details));
    }
    ScrollViewer::new().content(
        StackPanel::new()
            .margin(20.0)
            .spacing(14.0)
            .max_width(520.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .keyed_children(fields),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_review_ignores_history_and_empty_fields_but_keeps_partial_input() {
        let mut draft = Draft {
            recent: vec!["ops@old.example".into()],
            error: Some("invalid".into()),
            ..Default::default()
        };
        assert!(!draft.has_input());
        draft.destination = "ssh -J ".into();
        assert!(draft.has_input());
        draft.destination.clear();
        assert!(!draft.has_input());
        draft.authentication = 1;
        assert!(draft.has_input());
        draft.authentication = 0;
        draft.directory = "/work".into();
        assert!(draft.has_input());
    }

    #[test]
    fn test_and_connect_share_destination_and_startup_validation() {
        let mut draft = Draft::default();
        assert!(!draft.can_submit());
        draft.destination = "ssh -J ops@jump ops@host".into();
        assert!(!draft.can_submit());
        draft.destination = "ssh://ops@[2001:db8::1]:2222".into();
        draft.directory = "relative".into();
        assert!(draft.can_submit());
        let catalog = Path::new("profiles.json");
        assert!(draft.prepare(catalog).is_err());
        draft.directory = "/srv/my project".into();
        let (ssh, startup) = draft.prepare(catalog).unwrap();
        assert_eq!(
            (ssh.user.as_str(), ssh.host.as_str(), ssh.port),
            ("ops", "2001:db8::1", 2222)
        );
        assert!(startup.is_some());
        draft.directory.clear();
        assert!(draft.prepare(catalog).unwrap().1.is_none());
        draft.authentication = PRIVATE_KEY_AUTH;
        assert!(draft.prepare(catalog).is_err());
    }

    #[test]
    fn tab_search_publishes_only_a_complete_quick_connect_address() {
        let mut draft = Draft {
            destination: "ssh://ops@[2001:db8::1]:2222".into(),
            identity: "private key".into(),
            directory: "/secret".into(),
            ..Default::default()
        };
        assert_eq!(
            draft.address(),
            Some(("2001:db8::1".into(), "ops".into(), 2222))
        );
        assert_eq!(
            draft.pane_address().as_deref(),
            Some("ops@[2001:db8::1]:2222")
        );
        draft.destination = "ssh://ops@host/".into();
        assert_eq!(draft.pane_address().as_deref(), Some("ops@host:22"));
        for input in [
            "ops@",
            "ssh://ops:password@example",
            "ssh -i key ops@example",
            "ops@example/path",
        ] {
            draft.destination = input.into();
            assert!(draft.address().is_none());
        }
    }

    #[test]
    fn only_a_matching_direct_success_follows_a_copy_into_new_profile() {
        use w11term::ssh::{VerifiedSshAuthentication, VerifiedSshPeer, VerifiedSshRoute};
        let mut draft = Draft {
            destination: "ssh://ops@[2001:db8::1]:2222".into(),
            directory: "/srv/test".into(),
            authentication: SSH_AUTH_LABELS
                .iter()
                .position(|&label| label == "None (keyless server)")
                .unwrap(),
            ..Default::default()
        };
        let peer = VerifiedSshPeer {
            host: "2001:db8::1".into(),
            user: "ops".into(),
            port: 2222,
            key_fingerprint: "SHA256:example".into(),
            authentication: VerifiedSshAuthentication::None,
            host_key_alias: None,
            initial_algorithms: None,
        };
        let report = profile_test::Verified {
            sftp_home: None,
            route: Arc::new(VerifiedSshRoute {
                destination: peer.clone(),
                jump_hosts: vec![],
            }),
            timings: "SSH setup   24 ms".into(),
        };
        draft.test.result = Some(Ok(report.clone()));
        draft.test.expanded = true;
        let mut profile = draft.new_profile().unwrap();
        assert_eq!(profile.test.result, draft.test.result);
        assert!(profile.test.expanded && profile.test.running.is_none());
        assert!(profile.fingerprint.is_empty());
        profile.clear_feedback();
        assert!(draft.test.expanded && draft.test.result.is_some());
        assert!(
            draft
                .profile_for(&draft.destination)
                .unwrap()
                .test
                .result
                .is_none()
        );
        for destination in [
            "ops@other:2222",
            "bob@[2001:db8::1]:2222",
            "ops@[2001:db8::1]",
        ] {
            draft.destination = destination.into();
            assert!(draft.new_profile().unwrap().test.result.is_none());
        }
        draft.destination = "ops@[2001:db8::1]:2222".into();
        let mut via = report;
        Arc::make_mut(&mut via.route).jump_hosts.push(peer);
        draft.test.result = Some(Ok(via));
        assert!(draft.new_profile().unwrap().test.result.is_none());
        draft.test.result = Some(Err("Login failed".into()));
        assert!(draft.new_profile().unwrap().test.result.is_none());
    }

    #[test]
    fn new_profile_preserves_editable_authentication_and_directory() {
        let mut draft = Draft {
            destination: "ssh://ops@[2001:db8::1]:2222".into(),
            directory: "/srv/Pilot's Work ".into(),
            authentication: AGENT_CERTIFICATE_AUTH,
            certificate: "relative key-cert.pub".into(),
            agent_pipe: r"\\.\pipe\custom-agent".into(),
            agent_fingerprint: "unfinished".into(),
            ..Default::default()
        };
        let mut profile = draft.new_profile().unwrap();
        assert_eq!(profile.host, "2001:db8::1");
        assert_eq!(profile.user, "ops");
        assert_eq!(profile.port, "2222");
        assert_eq!(profile.remote_starting_directory, draft.directory);
        assert_eq!(profile.authentication, AGENT_CERTIFICATE_AUTH);
        assert_eq!(profile.certificate, draft.certificate);
        assert_eq!(profile.agent_pipe, draft.agent_pipe);
        assert_eq!(profile.agent_fingerprint, draft.agent_fingerprint);
        assert!(profile.name.is_empty() && profile.credential_ref.is_none());
        profile.host.clear();
        assert_eq!(draft.new_profile().unwrap().host, "2001:db8::1");

        draft.destination = "ssh ops@example.com uptime".into();
        assert!(draft.new_profile().is_err());
        draft.destination = "ssh://ops@example.com/path".into();
        assert!(draft.new_profile().is_err());
    }
}
