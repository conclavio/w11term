use super::*;
use std::{cell::OnceCell, path::PathBuf};
use w11term::{
    options::JumpHost,
    ssh_config::{ImportReport, ImportedAlias, import_file},
};

mod group;

pub(super) struct ImportPage {
    path: String,
    revision: u64,
    reading: bool,
    picking: Option<u64>,
    report: Option<ImportReport>,
    query: String,
    show_search_help: bool,
    shown: Arc<[usize]>,
    actions: OnceCell<PreviewActions>,
    selected: Option<usize>,
    status: String,
    group: Option<Box<group::Editor>>,
}

struct PreviewActions {
    path: Callback<String>,
    query: Callback<String>,
    browse: Callback<()>,
    preview: Callback<()>,
}

impl Default for ImportPage {
    fn default() -> Self {
        Self {
            path: std::env::home_dir()
                .map(|home| home.join(".ssh").join("config").display().to_string())
                .unwrap_or_default(),
            revision: 0,
            reading: false,
            picking: None,
            report: None,
            query: String::new(),
            show_search_help: false,
            shown: Arc::default(),
            actions: OnceCell::new(),
            selected: None,
            status: String::new(),
            group: None,
        }
    }
}
impl ImportPage {
    fn begin_picker(&mut self) -> Option<u64> {
        if self.picking.is_some() || self.reading {
            return None;
        }
        // A fresh ticket also separates two Browse gestures at the same typed path.
        self.revision += 1;
        self.picking = Some(self.revision);
        self.picking
    }
    fn finish_picker(
        &mut self,
        ticket: u64,
        active: bool,
        result: Result<Option<PathBuf>, String>,
    ) -> Option<PathBuf> {
        if self.picking != Some(ticket) {
            return None;
        }
        self.picking = None;
        if self.revision != ticket || !active {
            return None;
        }
        match result {
            Ok(Some(path)) => {
                if let Some(text) = path.to_str() {
                    self.path = text.to_owned();
                    return Some(path);
                }
                self.status = "The selected path cannot be represented as Unicode.".into();
            }
            Err(error) => self.status = format!("Could not choose a config file: {error}"),
            Ok(None) => {}
        }
        None
    }
    fn reset_preview(&mut self) {
        self.revision += 1;
        self.report = None;
        self.query.clear();
        self.shown = Arc::default();
        self.selected = None;
        self.group = None;
        self.reading = false;
        self.status.clear();
    }
    fn finish(&mut self, revision: u64, result: Result<ImportReport, String>) {
        if revision != self.revision || !self.reading {
            return;
        }
        self.reading = false;
        match result {
            Ok(report) => {
                self.shown = (0..report.aliases.len()).collect();
                self.selected = self.shown.first().copied();
                self.report = Some(report);
            }
            Err(error) => self.status = error,
        }
    }
    fn alias(&self) -> Option<&ImportedAlias> {
        self.report.as_ref()?.aliases.get(self.selected?)
    }
    fn edit_query(&mut self, query: String) {
        let Some(report) = &self.report else { return };
        if query == self.query || self.picking.is_some() || self.group.is_some() {
            return;
        }
        let shown = matching_aliases(report, &query);
        self.selected = self
            .selected
            .filter(|selected| shown.contains(selected))
            .or_else(|| shown.first().copied());
        self.shown = shown.into();
        self.query = query;
        self.status.clear();
        self.revision += 1;
    }
    fn select_alias(&mut self, revision: u64, selected: Option<usize>) {
        if self.revision == revision
            && let Some(index) = selected
            && self.shown.contains(&index)
            && self.selected != selected
        {
            self.selected = selected;
            self.status.clear();
        }
    }
    fn reviewed_alias(&self, revision: u64, selected: usize) -> Option<&ImportedAlias> {
        if self.revision == revision
            && self.selected == Some(selected)
            && self.picking.is_none()
            && self.group.is_none()
        {
            self.alias()
        } else {
            None
        }
    }
    fn profile_draft(
        &self,
        revision: u64,
        selected: usize,
        catalog: &Profiles,
    ) -> Option<ProfileDraft> {
        let alias = self.reviewed_alias(revision, selected)?;
        let options = alias.options.as_ref()?;
        let name = if catalog.profiles.contains_key(&alias.name)
            || catalog.local.contains_key(&alias.name)
        {
            catalog.copy_name(&alias.name)
        } else {
            alias.name.clone()
        };
        // Edit the same snapshot as Connect once, never a same-named saved profile.
        Some(ProfileDraft::from_options(name, options))
    }
    fn preview(&mut self, id: TabId, path: PathBuf, context: &ComponentContext<TerminalApp>) {
        self.reset_preview();
        self.reading = true;
        let revision = self.revision;
        context.spawn_background_with_rejection(
            move |_| {
                Message::ImportConfig(Action::Read(
                    id,
                    revision,
                    import_file(&path).map_err(|e| format!("{e:#}")),
                ))
            },
            Message::ImportConfig(Action::Read(
                id,
                revision,
                Err("Could not start the config preview. Try again.".into()),
            )),
        );
    }
}

fn matching_aliases(report: &ImportReport, query: &str) -> Vec<usize> {
    let pattern = command_palette::query::Query::names_and_details(query);
    if pattern.is_empty() {
        return (0..report.aliases.len()).collect();
    }
    let query = query.trim().to_lowercase();
    let mut ranked: Vec<_> = report
        .aliases
        .iter()
        .enumerate()
        .filter_map(|(index, alias)| {
            let host = alias
                .options
                .as_ref()
                .map_or("", |options| options.host.as_str());
            let address = alias
                .options
                .as_ref()
                .map_or_else(String::new, profile_query::address);
            let name = alias.name.to_lowercase();
            let rank = pattern.rank_fields([
                (&alias.name, &name, true),
                (host, &host.to_lowercase(), true),
                (&address, &address.to_lowercase(), false),
            ])?;
            Some((rank, name != query, !name.starts_with(&query), index))
        })
        .collect();
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, _, _, index)| index).collect()
}

pub enum Action {
    Show,
    Path(TabId, String),
    Browse(TabId),
    Picked(TabId, u64, Result<Option<PathBuf>, String>),
    Preview(TabId),
    Read(TabId, u64, Result<ImportReport, String>),
    Filter(TabId, String),
    ToggleSearchHelp(TabId),
    Select(TabId, u64, Option<usize>),
    Connect(TabId, u64, usize),
    Edit(TabId, u64, usize),
    Save(TabId, u64, usize),
    OpenGroup(TabId, u64),
    Group(TabId, u64, group::Change),
}

fn alias_search_field(field: TextBox, show_help: bool, toggle: Callback<()>) -> View {
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .children((
            field,
            command_palette::search_help_button("OpenSSH alias", show_help, false, toggle),
        ))
}

fn alias_search_help() -> View {
    command_palette::search_guide(
        118.0,
        "OpenSSH alias search syntax",
        [
            "prdweb matches production-web by letters in order.",
            "^web matches the start of an alias. ^pilot@ :2222$ matches an SSH user and port.",
            "'prod' matches a whole word. !staging excludes a term.",
            "web | gateway accepts either term.",
            r"Use \ to escape a space or operator. ^web$ matches the exact name web.",
        ],
    )
}

pub(super) fn endpoint(
    host: &str,
    port: u16,
    user: &str,
    auth: &Authentication,
    host_key_alias: Option<&str>,
    agent_pipe: Option<&AgentPipe>,
) -> String {
    let mut auth = match auth {
        Authentication::None => "none".to_owned(),
        Authentication::Agent => "SSH agent".to_owned(),
        Authentication::AgentKey { agent_fingerprint } => {
            format!("SSH agent key {}", agent_fingerprint.as_str())
        }
        Authentication::AgentCertificate {
            certificate,
            agent_fingerprint,
        } => {
            let mut label = format!("SSH agent with user certificate {}", certificate.display());
            if let Some(fingerprint) = agent_fingerprint {
                use std::fmt::Write;
                let _ = write!(label, " for key {}", fingerprint.as_str());
            }
            label
        }
        Authentication::Identity {
            identity,
            certificate,
        } => match certificate {
            Some(path) => format!(
                "key file {} with user certificate {}",
                identity.display(),
                path.display()
            ),
            None => format!("key file {}", identity.display()),
        },
        Authentication::Password => "password".to_owned(),
        Authentication::WindowsVault { .. } => "Windows vault password".to_owned(),
        Authentication::KeyboardInteractive => "keyboard-interactive".to_owned(),
    };
    if let Some(pipe) = agent_pipe {
        use std::fmt::Write;
        let _ = write!(auth, " via {}", pipe.as_str());
    }
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    match host_key_alias {
        Some(alias) => format!("{user}@{host}:{port} ({auth}, host key alias {alias})"),
        None => format!("{user}@{host}:{port} ({auth})"),
    }
}

pub(super) fn jump_summary(hops: &[JumpHost]) -> String {
    let mut text = String::from("ProxyJump route");
    for hop in hops {
        text.push('\n');
        text.push_str(&endpoint(
            &hop.host,
            hop.port,
            &hop.user,
            &hop.authentication,
            hop.host_key_alias.as_deref(),
            hop.agent_pipe.as_ref(),
        ));
        if let Some(pin) = &hop.host_key {
            text.push_str(&format!("\n  Host key · {pin}"));
        }
        if hop.keepalive != SshKeepalive::default() {
            text.push_str("\n  ");
            text.push_str(&keepalive_summary(hop.keepalive));
        }
        if let Some(seconds) = hop.connect_timeout_seconds {
            text.push_str(&format!("\n  SSH connection timeout · {seconds} s"));
        }
    }
    text
}

fn keepalive_summary(keepalive: SshKeepalive) -> String {
    if keepalive.interval_seconds == 0 {
        "SSH keepalives disabled".into()
    } else {
        format!(
            "SSH keepalive every {} s · {} unanswered allowed",
            keepalive.interval_seconds, keepalive.max_unanswered
        )
    }
}

impl TerminalApp {
    fn import_page_mut(&mut self, id: TabId) -> Option<&mut ImportPage> {
        match &mut self.tabs.get_mut(id)?.page {
            Page::ImportConfig(page) => Some(page),
            _ => None,
        }
    }
    pub(super) fn import_action(&mut self, action: Action, context: &ComponentContext<Self>) {
        match action {
            Action::Show => {
                if let Some(id) = self
                    .tabs
                    .entries()
                    .iter()
                    .find(|tab| matches!(tab.value.page, Page::ImportConfig(_)))
                    .map(|tab| tab.id)
                {
                    self.tabs.select(id);
                } else {
                    self.tabs.insert(AppTab {
                        label: "Import OpenSSH config".into(),
                        page: Page::ImportConfig(ImportPage::default()),
                    });
                    self.sync_selection(context);
                }
                self.activate(context);
            }
            Action::Path(id, path) => {
                if let Some(page) = self.import_page_mut(id)
                    && page.path != path
                {
                    page.reset_preview();
                    page.path = path;
                }
            }
            Action::Browse(id) => {
                if self.tabs.active_id() != Some(id) {
                    return;
                }
                let owner = self.keyboard.hwnd();
                let Some(page) = self.import_page_mut(id) else {
                    return;
                };
                let Some(owner) = owner else {
                    page.status = "The window is unavailable.".into();
                    return;
                };
                let Some(ticket) = page.begin_picker() else {
                    return;
                };
                let current = PathBuf::from(page.path.trim());
                let owner = owner.0 as usize;
                context.spawn_background_with_rejection(
                    move |cancel| {
                        let result = if cancel.is_cancelled() {
                            Ok(None)
                        } else {
                            file_picker::pick(owner, file_picker::Purpose::SshConfig(current))
                                .map(|chosen| chosen.map(|file| file.path))
                                .map_err(|e| format!("{e:#}"))
                        };
                        Message::ImportConfig(Action::Picked(id, ticket, result))
                    },
                    Message::ImportConfig(Action::Picked(
                        id,
                        ticket,
                        Err("File picker unavailable".into()),
                    )),
                );
            }
            Action::Picked(id, ticket, result) => {
                let active = self.tabs.active_id() == Some(id);
                if let Some(page) = self.import_page_mut(id)
                    && let Some(path) = page.finish_picker(ticket, active, result)
                {
                    page.preview(id, path, context);
                }
            }
            Action::Preview(id) => {
                let Some(page) = self.import_page_mut(id) else {
                    return;
                };
                if page.reading || page.picking.is_some() || page.path.trim().is_empty() {
                    return;
                }
                page.preview(id, PathBuf::from(page.path.trim()), context);
            }
            Action::Read(id, revision, result) => {
                if let Some(page) = self.import_page_mut(id) {
                    page.finish(revision, result);
                }
            }
            Action::OpenGroup(id, revision) => {
                if self.tabs.active_id() == Some(id)
                    && let Some(page) = self.import_page_mut(id)
                    && page.revision == revision
                    && page.picking.is_none()
                    && page.group.is_none()
                    && let Some(report) = &page.report
                    && !report.aliases.is_empty()
                {
                    page.revision += 1;
                    page.group = Some(Box::new(group::Editor::new(report, &page.query)));
                }
            }
            Action::Group(id, revision, change) => self.edit_config_group(id, revision, change),
            Action::Filter(id, query) => {
                if let Some(page) = self.import_page_mut(id) {
                    page.edit_query(query);
                }
            }
            Action::ToggleSearchHelp(id) => {
                if self.tabs.active_id() == Some(id)
                    && let Some(page) = self.import_page_mut(id)
                {
                    page.show_search_help = !page.show_search_help;
                }
            }
            Action::Select(id, revision, selected) => {
                if let Some(page) = self.import_page_mut(id) {
                    page.select_alias(revision, selected);
                }
            }
            Action::Connect(id, revision, selected) => {
                if self.tabs.active_id() != Some(id) {
                    return;
                }
                let Some(page) = self.import_page_mut(id) else {
                    return;
                };
                let Some(alias) = page.reviewed_alias(revision, selected) else {
                    return;
                };
                let Some(mut options) = alias.options.clone() else {
                    return;
                };
                let label = format!("{} · OpenSSH", alias.name);
                if let Err(error) = options.prepare_profile_connection(self.store.path()) {
                    self.import_page_mut(id).unwrap().status = format!("{error:#}");
                    return;
                }
                self.import_page_mut(id).unwrap().status.clear();
                self.tabs.insert(live_tab(
                    label,
                    Source::Ssh(options),
                    self.appearance.read().unwrap().pane_preferences(),
                ));
                self.sync_selection(context);
                self.activate(context);
            }
            Action::Edit(id, revision, selected) => {
                if self.tabs.active_id() == Some(id)
                    && let Some(Page::ImportConfig(page)) = self.tabs.get(id).map(|tab| &tab.page)
                    && let Some(draft) = page.profile_draft(revision, selected, &self.catalog)
                {
                    self.tabs.insert(AppTab {
                        label: format!("New profile · {}", draft.name),
                        page: Page::NewProfile(Box::new(draft)),
                    });
                    self.sync_selection(context);
                    self.activate(context);
                }
            }
            Action::Save(id, revision, selected) => {
                let Some(page) = self.import_page_mut(id) else {
                    return;
                };
                let Some(alias) = page.reviewed_alias(revision, selected) else {
                    return;
                };
                let Some(options) = alias.options.clone() else {
                    return;
                };
                let name = alias.name.clone();
                let feedback = match self
                    .store
                    .add(&name, &options)
                    .and_then(|_| self.store.catalog())
                {
                    Ok(catalog) => {
                        self.catalog = catalog;
                        format!("Saved profile {name}")
                    }
                    Err(error) => format!("{error:#}"),
                };
                self.import_page_mut(id).unwrap().status = feedback;
            }
        }
    }

    pub(super) fn import_view(
        &self,
        id: TabId,
        page: &ImportPage,
        context: &ViewContext<Self>,
    ) -> View {
        let revision = page.revision;
        if let Some(group) = &page.group
            && let Some(report) = &page.report
        {
            return group.view(
                id,
                revision,
                report,
                &self.catalog,
                page.show_search_help,
                context,
            );
        }
        let actions = page.actions.get_or_init(|| PreviewActions {
            path: context.callback(move |path| Message::ImportConfig(Action::Path(id, path))),
            query: context.callback(move |query| Message::ImportConfig(Action::Filter(id, query))),
            browse: context.callback(move |_| Message::ImportConfig(Action::Browse(id))),
            preview: context.callback(move |_| Message::ImportConfig(Action::Preview(id))),
        });
        let mut fields = vec![
            KeyedView::new(
                "title",
                TextBlock::new()
                    .font_size(26.0)
                    .text("Import OpenSSH config"),
            ),
            KeyedView::new("path-label", TextBlock::new().text("Config file")),
            KeyedView::new(
                "path",
                Grid::new()
                    .column_spacing(8.0)
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .children((
                        TextBox::new()
                            .automation_name("OpenSSH config path")
                            .text(&page.path)
                            .on_text_changed(actions.path.clone()),
                        Button::new()
                            .grid_column(1)
                            .is_enabled(!page.reading && page.picking.is_none())
                            .on_click(actions.browse.clone())
                            .content("Browse…"),
                    )),
            ),
            KeyedView::new(
                "preview",
                Button::new()
                    .is_enabled(
                        !page.reading && page.picking.is_none() && !page.path.trim().is_empty(),
                    )
                    .on_click(actions.preview.clone())
                    .content(if page.reading {
                        "Reading config…"
                    } else {
                        "Preview hosts"
                    }),
            ),
        ];
        let text = |key: &str, value: String| {
            KeyedView::new(
                key,
                TextBlock::new()
                    .text(value)
                    .text_wrapping(TextWrapping::Wrap),
            )
        };
        if let Some(report) = &page.report {
            if !report.warnings.is_empty() {
                fields.push(text("config-warnings", report.warnings.join("\n")));
            }
            if !report.aliases.is_empty() {
                fields.push(KeyedView::new(
                    "create-group",
                    Button::new()
                        .is_enabled(page.picking.is_none())
                        .on_click(context.callback(move |_| {
                            Message::ImportConfig(Action::OpenGroup(id, revision))
                        }))
                        .content("Create SSH group from aliases…"),
                ));
                fields.push(text("host-label", "Host alias".into()));
                fields.push(KeyedView::new(
                    "alias-filter",
                    alias_search_field(
                        TextBox::new()
                            .automation_name("Search OpenSSH aliases")
                            .placeholder_text("Search by alias, host, user or port")
                            .text(&page.query)
                            .on_text_changed(actions.query.clone()),
                        page.show_search_help,
                        context
                            .callback(move |_| Message::ImportConfig(Action::ToggleSearchHelp(id))),
                    ),
                ));
                if page.show_search_help {
                    fields.push(KeyedView::new("alias-search-help", alias_search_help()));
                }
                if page.shown.is_empty() {
                    fields.push(text("no-matches", "No matching OpenSSH aliases".into()));
                } else {
                    let selected = page
                        .shown
                        .iter()
                        .position(|index| Some(*index) == page.selected);
                    let shown = page.shown.clone();
                    // Replacing ItemsSource can reset WinUI's selected index even if
                    // the new result has the same index. Mount the new result set together.
                    fields.push(KeyedView::new(
                        format!("hosts-{revision}"),
                        ComboBox::new()
                            .automation_name("Host alias")
                            .items_source(
                                page.shown
                                    .iter()
                                    .map(|&index| report.aliases[index].name.clone()),
                            )
                            .selected_index(selected)
                            .on_selection_changed(context.callback(move |index: Option<usize>| {
                                let selected = index.and_then(|index| shown.get(index).copied());
                                Message::ImportConfig(Action::Select(id, revision, selected))
                            })),
                    ));
                }
            }
        }
        if let Some(alias) = page.alias() {
            if let Some(options) = &alias.options {
                fields.push(text(
                    "destination",
                    format!(
                        "Destination\n{}",
                        endpoint(
                            &options.host,
                            options.port,
                            &options.user,
                            &options.authentication,
                            options.host_key_alias.as_deref(),
                            options.agent_pipe.as_ref(),
                        )
                    ),
                ));
                if options.keepalive != SshKeepalive::default() {
                    fields.push(text("keepalive", keepalive_summary(options.keepalive)));
                }
                if let Some(seconds) = options.connect_timeout_seconds {
                    fields.push(text(
                        "connect-timeout",
                        format!("SSH connection timeout · {seconds} s"),
                    ));
                }
                if !options.proxy_jump.is_empty() {
                    fields.push(text("hops", jump_summary(&options.proxy_jump)));
                }
                if !options.local_forwards.is_empty() {
                    fields.push(text("forwards", "Local forwarding presets".into()));
                    for (index, preset) in options.local_forwards.iter().enumerate() {
                        fields.push(text(
                            &format!("forward-{index}"),
                            local_forwards::preset_label(preset),
                        ));
                    }
                }
            } else {
                fields.push(text("unsupported", format!("Cannot import {}", alias.name)));
            }
            if !alias.warnings.is_empty() {
                fields.push(text("host-warnings", alias.warnings.join("\n")));
            }
            let selected = page.selected.unwrap();
            let exists = self.catalog.profiles.contains_key(&alias.name)
                || self.catalog.local.contains_key(&alias.name);
            fields.push(KeyedView::new(
                "alias-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .style(ButtonStyle::Accent)
                            .is_enabled(alias.options.is_some() && page.picking.is_none())
                            .on_click(context.callback(move |_| {
                                Message::ImportConfig(Action::Connect(id, revision, selected))
                            }))
                            .content("Connect once"),
                        Button::new()
                            .is_enabled(alias.options.is_some() && page.picking.is_none())
                            .on_click(context.callback(move |_| {
                                Message::ImportConfig(Action::Edit(id, revision, selected))
                            }))
                            .content("Edit and test…"),
                        Button::new()
                            .is_enabled(
                                alias.options.is_some() && !exists && page.picking.is_none(),
                            )
                            .on_click(context.callback(move |_| {
                                Message::ImportConfig(Action::Save(id, revision, selected))
                            }))
                            .content(if exists {
                                "Profile already exists"
                            } else {
                                "Save profile"
                            }),
                    )),
            ));
        }
        if !page.status.is_empty() {
            fields.push(text("status", page.status.clone()));
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .spacing(12.0)
                .margin(32.0)
                .width(550.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .keyed_children(fields),
        )
    }
}

#[cfg(feature = "ui-smoke")]
impl TerminalApp {
    pub(super) fn import_smoke_step(&mut self, step: u8, context: &ComponentContext<Self>) {
        use std::path::{Path, PathBuf};
        let mut next = step + 1;
        match step {
            0 => {
                self.utility(true, context);
                self.update(Message::ImportConfig(Action::Show), context);
                let id = self.tabs.active_id().unwrap();
                let fixture = PathBuf::from(std::env::var_os("W11TERM_IMPORT_SMOKE").unwrap());
                let page = self.import_page_mut(id).unwrap();
                assert!(std::path::Path::new(&page.path).ends_with(".ssh/config"));
                let previous = fixture
                    .with_file_name("previous.conf")
                    .display()
                    .to_string();
                self.update(Message::ImportConfig(Action::Path(id, previous)), context);
                self.update(Message::ImportConfig(Action::Preview(id)), context);
            }
            1 => {
                let id = self.tabs.active_id().unwrap();
                let page = self.import_page_mut(id).unwrap();
                // The desktop fixture cancels Browse once, then selects the extensionless
                // config. Continue with the ordinary save/edit checks after its preview.
                if page.reading
                    || Path::new(&page.path)
                        .file_name()
                        .is_none_or(|n| n != "config")
                {
                    next = step;
                } else {
                    let report = page.report.as_ref().expect("could not parse fixture");
                    let unusable = report
                        .aliases
                        .iter()
                        .position(|alias| alias.name == "blocked")
                        .unwrap();
                    let via = report
                        .aliases
                        .iter()
                        .position(|alias| alias.name == "via")
                        .unwrap();
                    let revision = page.revision;
                    self.update(
                        Message::ImportConfig(Action::Select(id, revision, Some(unusable))),
                        context,
                    );
                    let alias = self.import_page_mut(id).unwrap().alias().unwrap();
                    assert!(alias.options.is_none());
                    assert!(
                        alias.warnings.iter().any(|warning| {
                            warning.contains("30-blocked.conf:3")
                                && warning.to_lowercase().contains("proxycommand")
                        }),
                        "Missing fragment and line for refused route: {:?}",
                        alias.warnings
                    );
                    self.update(
                        Message::ImportConfig(Action::Save(id, revision, unusable)),
                        context,
                    );
                    assert!(!self.catalog.profiles.contains_key("blocked"));
                    self.update(
                        Message::ImportConfig(Action::Select(id, revision, Some(via))),
                        context,
                    );
                }
            }
            2 => {
                let id = self.tabs.active_id().unwrap();
                let page = self.import_page_mut(id).unwrap();
                let selected = page.selected.unwrap();
                let revision = page.revision;
                let alias = page.alias().unwrap();
                assert_eq!(alias.name, "via");
                let options = alias.options.as_ref().unwrap();
                assert_eq!(options.host, "target.test");
                assert_eq!(options.user, "pilot");
                assert_eq!(options.port, 2222);
                assert_eq!(options.proxy_jump[0].host, "gateway.test");
                assert_eq!(options.keepalive.interval_seconds, 15);
                assert_eq!(options.keepalive.max_unanswered.get(), 3);
                assert_eq!(options.proxy_jump[0].keepalive.interval_seconds, 0);
                self.update(
                    Message::ImportConfig(Action::Save(id, revision, selected)),
                    context,
                );
                assert_eq!(
                    self.import_page_mut(id).unwrap().status,
                    "Saved profile via"
                );
                self.update(
                    Message::ImportConfig(Action::Save(id, revision, selected)),
                    context,
                );
                assert!(
                    self.import_page_mut(id)
                        .unwrap()
                        .status
                        .contains("already exists")
                );
                let terminals = self
                    .tabs
                    .entries()
                    .iter()
                    .filter(|entry| matches!(entry.value.page, Page::Terminal(_)))
                    .count();
                assert_eq!(terminals, 1);
                self.edit_profile("via".into(), context);
            }
            3 => {
                let id = self.tabs.active_id().unwrap();
                let Page::NewProfile(draft) = &self.tabs.get(id).unwrap().page else {
                    panic!("expected imported profile in the editor")
                };
                let hops = draft.proxy_jump.clone();
                assert_eq!(hops.len(), 1);
                assert_eq!(draft.keepalive_interval, "15");
                assert_eq!(draft.keepalive_max, "3");
                self.update(Message::TerminalPreset(id, Some(1)), context);
                self.save_profile_action(id, false, context);
                let saved = self.store.load().unwrap();
                assert_eq!(saved.len(), 1);
                assert_eq!(saved["via"].proxy_jump, hops);
                assert_eq!(saved["via"].keepalive.interval_seconds, 15);
                assert_eq!(saved["via"].keepalive.max_unanswered.get(), 3);
                assert_eq!(saved["via"].terminal_type.as_str(), TerminalType::SIXEL);
                eprintln!("OpenSSH import UI smoke passed");
                self.update(Message::CloseWindow, context);
                return;
            }
            _ => panic!("unexpected import smoke step"),
        }
        context.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(400));
            Message::Smoke(next)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn previewed_page() -> ImportPage {
        ImportPage {
            path: "previous config".into(),
            report: Some(ImportReport {
                aliases: vec![ImportedAlias {
                    name: "previous".into(),
                    options: None,
                    warnings: vec![],
                }],
                warnings: vec!["preview warning".into()],
            }),
            shown: Arc::from([0]),
            selected: Some(0),
            status: "previous status".into(),
            ..ImportPage::default()
        }
    }

    #[test]
    fn editable_alias_uses_the_reviewed_route_and_an_unused_name() {
        let mut page = previewed_page();
        let mut catalog = Profiles::default();
        assert!(page.profile_draft(0, 0, &catalog).is_none());
        let options: SshOptions = serde_json::from_value(serde_json::json!({
            "host": "server.test", "port": 2222, "user": "ops", "auth": "agent",
            "host_key_alias": "server.key",
            "proxy_jump": [{"host":"gateway.test", "user":"gateway", "port":2200,
                "host_key_alias":"gateway.key", "auth":"agent"}]
        }))
        .unwrap();
        page.report.as_mut().unwrap().aliases[0].options = Some(options.clone());
        assert_eq!(page.profile_draft(0, 0, &catalog).unwrap().name, "previous");
        for name in ["previous", "previous copy"] {
            catalog.profiles.insert(
                name.into(),
                SshOptions::from_destination("other@other.test").unwrap(),
            );
        }
        let draft = page.profile_draft(0, 0, &catalog).unwrap();
        assert!(matches!(draft.origin, DraftOrigin::New));
        assert_eq!(draft.name, "previous copy 2");
        assert_eq!(draft.ssh_options().unwrap(), options);
        page.edit_query("server".into());
        assert!(page.profile_draft(0, 0, &catalog).is_none());
        assert!(page.profile_draft(page.revision, 1, &catalog).is_none());
        page.begin_picker().unwrap();
        assert!(page.profile_draft(page.revision, 0, &catalog).is_none());
    }

    #[test]
    fn alias_search_ranks_exact_and_fuzzy_names_and_combines_address_terms() {
        let mut page = previewed_page();
        let report = page.report.as_mut().unwrap();
        report.aliases[0].name = "production-web".into();
        report.aliases.extend([
            ImportedAlias {
                name: "prd".into(),
                options: None,
                warnings: vec![],
            },
            ImportedAlias {
                name: "web-edge".into(),
                options: Some(SshOptions::from_destination("pilot@[fe80::1]:2222").unwrap()),
                warnings: vec![],
            },
        ]);
        assert_eq!(matching_aliases(report, "PRD"), [1, 0]);
        assert_eq!(matching_aliases(report, "WE pilot :2222"), [2]);
        assert_eq!(matching_aliases(report, "^prd$ | ^web-edge$"), [1, 2]);
        assert_eq!(matching_aliases(report, "'web' !^production"), [2]);
        assert_eq!(matching_aliases(report, "^fe80::1$ ^pilot@ :2222$"), [2]);
        assert_eq!(matching_aliases(report, "^pilot@[fe80::1]:2222$"), [2]);
        assert!(matching_aliases(report, "^pilot@ :2222$ !edge").is_empty());
        assert!(matching_aliases(report, "pilot :22x").is_empty());
        page.edit_query("WE ^pilot@ :2222$ !production".into());
        let filtered = page.revision;
        assert_eq!(page.alias().unwrap().name, "web-edge");
        assert!(page.reviewed_alias(filtered, 2).is_some());
        page.select_alias(filtered, Some(1));
        assert_eq!(page.selected, Some(2));

        page.edit_query("edge".into());
        assert_eq!(page.selected, Some(2));
        assert!(page.reviewed_alias(filtered, 2).is_none());
        page.edit_query("production".into());
        assert_eq!(page.selected, Some(0));
        page.select_alias(filtered, Some(2));
        assert_eq!(page.selected, Some(0));
        assert!(page.reviewed_alias(filtered, 2).is_none());
        page.edit_query("missing-host".into());
        assert!(page.alias().is_none());
        page.edit_query(String::new());
        assert_eq!(&*page.shown, [0, 1, 2]);
    }

    #[test]
    fn cancel_keeps_the_path_selection_and_preview_and_cannot_complete_a_later_picker() {
        let mut page = previewed_page();
        let first = page.begin_picker().unwrap();
        assert!(page.begin_picker().is_none());
        assert!(page.finish_picker(first, true, Ok(None)).is_none());
        assert_eq!(page.path, "previous config");
        assert_eq!(page.alias().unwrap().name, "previous");
        assert_eq!(page.report.as_ref().unwrap().warnings, ["preview warning"]);
        assert_eq!(page.status, "previous status");

        let second = page.begin_picker().unwrap();
        assert!(
            page.finish_picker(first, true, Ok(Some("obsolete".into())))
                .is_none()
        );
        assert_eq!(page.picking, Some(second));
        let picked = PathBuf::from(r"C:\fixture\config");
        assert_eq!(
            page.finish_picker(second, true, Ok(Some(picked.clone()))),
            Some(picked.clone())
        );
        assert_eq!(page.path, picked.to_str().unwrap());
        assert!(page.picking.is_none());
    }

    #[test]
    fn a_picker_finishing_after_a_path_edit_or_tab_switch_cannot_replace_the_path() {
        let mut page = previewed_page();
        let first = page.begin_picker().unwrap();
        page.reset_preview();
        page.path = "typed while choosing".into();
        assert!(
            page.finish_picker(first, true, Ok(Some("stale file".into())))
                .is_none()
        );
        assert_eq!(page.path, "typed while choosing");
        assert!(page.report.is_none());

        let second = page.begin_picker().unwrap();
        assert!(
            page.finish_picker(second, false, Ok(Some("another file".into())))
                .is_none()
        );
        assert_eq!(page.path, "typed while choosing");
        assert!(page.begin_picker().is_some());
    }

    #[test]
    fn stale_import_cannot_replace_a_newer_preview_or_revive_a_changed_path() {
        let mut page = ImportPage::default();
        page.reset_preview();
        let first = page.revision;
        page.reading = true;
        page.reset_preview();
        page.finish(first, Err("old error".into()));
        assert!(page.status.is_empty());
        page.reading = true;
        let report = ImportReport {
            aliases: vec![],
            warnings: vec!["second file".into()],
        };
        page.finish(first, Ok(report.clone()));
        assert!(page.reading && page.report.is_none());
        page.finish(page.revision, Ok(report));
        assert_eq!(page.report.as_ref().unwrap().warnings, ["second file"]);
        assert!(!page.reading);
        page.finish(page.revision, Err("late duplicate reply".into()));
        assert!(page.status.is_empty());
    }
}
