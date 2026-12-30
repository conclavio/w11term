use super::*;
use w11term::workspace::{
    SavedLayout, SavedPane, SavedSource, SshStartup, Workspace, WorkspaceIdentity, WorkspaceLaunch,
    WorkspaceSelection, WorkspaceStore,
};

mod duplicate;
mod import_profiles;
mod manage;
mod review;
mod save;
pub(super) mod search;
mod startup_commands;
mod transfer;
pub(super) use duplicate::{ClosedPane, ClosedTab, ClosedTabWindow, PreparedTabLayout};
#[cfg(feature = "ui-smoke")]
pub(super) use save::Action as SaveWorkspaceAction;

impl TerminalApp {
    pub(super) fn review_workspace_file(
        &mut self,
        path: std::path::PathBuf,
        context: &ComponentContext<Self>,
    ) {
        self.workspace_action(WorkspaceAction::Show, context);
        if let Some(id) = self.tabs.active_id() {
            if let Some(page) = self.workspace_page_mut(id)
                && page.keep_tab_changes()
            {
                return;
            }
            self.workspace_transfer(id, transfer::Action::ImportFile(path), context);
        }
    }

    pub(super) fn control_repair_workspace(
        &mut self,
        name: &str,
        replacements: &BTreeMap<String, String>,
    ) -> anyhow::Result<serde_json::Value> {
        let store = WorkspaceStore::open()?;
        let expected = store.entry(name)?;
        let profiles = self.store.load()?;
        let updated_panes = store.repair_profiles(name, &expected, replacements, &profiles)?;
        if let Some(page) = self.saved_workspaces_page_mut() {
            match store.entry(name) {
                Ok(entry) => {
                    page.workspaces.insert(
                        name.to_owned(),
                        search::Metadata::new(entry.identity, &entry.layout),
                    );
                }
                Err(error) => page.status = format!("{error:#}"),
            }
        }
        Ok(serde_json::json!({
            "name": name, "window_id": self.registry.window_id(), "replacements": replacements,
            "updated_panes": updated_panes,
        }))
    }

    pub(super) fn control_save_workspace(
        &mut self,
        name: &str,
    ) -> anyhow::Result<serde_json::Value> {
        anyhow::ensure!(
            self.incoming.is_none() && self.outgoing.is_none(),
            "This window is busy moving a tab or pane"
        );
        let workspace = self.capture_workspace()?;
        let window_id = self.registry.window_id();
        let identity = crate::workspace_window::save(
            name,
            self.store.path(),
            &workspace,
            None,
            &self._control,
            window_id,
        )?;
        if let Some(page) = self.saved_workspaces_page_mut() {
            page.workspaces
                .insert(name.to_owned(), search::Metadata::new(identity, &workspace));
        }
        Ok(serde_json::json!({
            "name": name,
            "window_id": window_id,
            "tab_count": workspace.tabs.len(),
            "pane_count": workspace.pane_count(),
        }))
    }

    pub(super) fn control_open_workspace(
        &mut self,
        name: &str,
        selection: WorkspaceSelection,
        activate: bool,
        context: &ComponentContext<Self>,
    ) -> anyhow::Result<serde_json::Value> {
        let launch = selection.resolve(
            WorkspaceStore::open()?.entry(name)?.layout,
            self.store.path(),
        )?;
        let preferences = self.appearance.read().unwrap().pane_preferences();
        let previous = self.tabs.active_id();
        let groups =
            append_resolved_workspace(&mut self.tabs, &launch.layout, launch.sources, preferences);
        let active = activate || previous.is_none();
        let result = self.workspace_opened(name, groups, active);
        if !activate && let Some(previous) = previous {
            self.tabs.select(previous);
        }
        self.sync_selection(context);
        if active {
            self.activate(context);
        } else {
            self.publish_panes();
        }
        Ok(result)
    }

    pub(super) fn control_open_workspace_window(
        &self,
        name: String,
        selection: WorkspaceSelection,
        window_name: Option<w11term::tabs::TabTitle>,
        reply: tab_windows::WindowReply,
        context: &ComponentContext<Self>,
    ) {
        let opening = match crate::workspace_window::prepare_selected_copy(
            &name,
            self.store.path(),
            selection,
        ) {
            Ok(opening) => opening,
            Err(error) => {
                let _ = reply.send(Err(format!("{error:#}")));
                return;
            }
        };
        self.open_control_child_window(
            tab_windows::ChildLaunch::Workspace { opening, name },
            window_name,
            reply,
            context,
        );
    }

    pub(super) fn workspace_opened(
        &self,
        name: &str,
        groups: Vec<TabId>,
        active: bool,
    ) -> serde_json::Value {
        let workspace_active_pane = self.tabs.active().and_then(AppTab::pane_id);
        let tabs: Vec<_> = groups
            .into_iter()
            .map(|tab_id| {
                let panes: Vec<_> = self
                    .tabs
                    .group_layout(tab_id)
                    .expect("restored tab has a layout")
                    .leaves()
                    .into_iter()
                    .filter_map(|id| self.tabs.get(id).and_then(AppTab::pane_id))
                    .collect();
                serde_json::json!({ "tab_id": tab_id, "panes": panes })
            })
            .collect();
        serde_json::json!({
            "name": name,
            "window_id": self.registry.window_id(),
            "tabs": tabs,
            "workspace_active_pane": workspace_active_pane,
            "active": active,
        })
    }
}

#[derive(Default)]
pub(super) struct WorkspacePage {
    name: String,
    query: String,
    search_help: bool,
    switching: bool,
    workspaces: search::Index,
    status: String,
    startup: Option<StartupEditor>,
    editor: Option<manage::Panel>,
    replacement: Option<save::Replacement>,
    transfer: transfer::State,
}

impl WorkspacePage {
    fn reload_workspaces(&mut self) {
        match search::load() {
            Ok(index) => {
                self.workspaces = index;
                self.status.clear();
            }
            Err(error) => self.status = format!("{error:#}"),
        }
    }
}

struct StartupEditor {
    pane: TabId,
    token: Arc<()>,
    picker: Option<startup_commands::Picker>,
    destination: String,
    fields: Rc<RefCell<StartupFields>>,
    directory_changed: Callback<String>,
    command_changed: Callback<String>,
    apply: Callback<()>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StartupFolder {
    pane: TabId,
    generation: u64,
    transport: u64,
    directory: String,
}

impl StartupFolder {
    fn reported(
        pane: TabId,
        generation: u64,
        transport: u64,
        host: &str,
        report: Option<&str>,
    ) -> Option<Self> {
        let directory = file_drawer::shell_directory(report, host)?;
        // Do not put invisible formatting or direction overrides from terminal
        // output into an editable recipe that may later be saved or exported.
        if w11term::diagnostic_text::approval_text(&directory) != directory {
            return None;
        }
        Some(Self {
            pane,
            generation,
            transport,
            directory,
        })
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
struct StartupFields {
    directory: String,
    command: String,
}

impl StartupFields {
    fn use_folder(
        &mut self,
        offered: &StartupFolder,
        current: Option<&StartupFolder>,
        previous: &str,
    ) -> Result<(), &'static str> {
        if current != Some(offered) {
            return Err(
                "The SSH folder changed or is no longer available. Check the directory and try again.",
            );
        }
        if self.directory != previous {
            return Err(
                "The starting directory was edited. Choose the current folder again to replace it.",
            );
        }
        self.directory.clone_from(&offered.directory);
        Ok(())
    }

    fn description(&self) -> String {
        match (self.directory.is_empty(), self.command.is_empty()) {
            (true, true) => "Open the profile’s default shell".into(),
            (false, true) => format!("Open an interactive shell in {}", self.directory),
            (true, false) => format!("Run {}", self.command),
            (false, false) => format!("Run {} in {}", self.command, self.directory),
        }
    }
}

impl StartupEditor {
    fn new(pane: TabId, destination: String, fields: StartupFields, apply: Callback<()>) -> Self {
        let fields = Rc::new(RefCell::new(fields));
        let directory = Rc::clone(&fields);
        let command = Rc::clone(&fields);
        // Keep both subscriptions alive throughout the edit. Rebuilding them after
        // one change can retire the adjacent field's queued native TextChanged.
        Self {
            pane,
            token: Arc::new(()),
            picker: None,
            destination,
            directory_changed: Callback::new(move |value| directory.borrow_mut().directory = value),
            command_changed: Callback::new(move |value| command.borrow_mut().command = value),
            fields,
            apply,
        }
    }
}

pub enum WorkspaceAction {
    Show,
    ConfigureStartup,
    StartupCommand(TabId, Arc<()>, startup_commands::Action),
    BrowsePaneFolder(TabId, Arc<()>),
    UseStartupFolder(TabId, Arc<()>, Arc<StartupFolder>, String),
    ApplyStartup(TabId),
    CancelStartup(TabId),
    Name(TabId, String),
    Search(TabId, String),
    ToggleSearchHelp(TabId),
    Switch(TabId, String),
    Switched(TabId, Result<(), String>),
    Save(TabId, save::Action),
    Open(TabId, String),
    OpenInWindow(TabId, String),
    Manage(TabId, manage::Action),
    SetPin(TabId, WorkspaceIdentity, bool),
    SetStartup(TabId, bool),
    Transfer(TabId, transfer::Action),
}

impl TerminalApp {
    fn startup_login(&self, pane: TabId) -> Option<(&str, u64, Arc<w11term::terminal::Snapshot>)> {
        let Page::Terminal(live) = &self.tabs.get(pane)?.page else {
            return None;
        };
        let Source::Ssh(ssh) = &live.source else {
            return None;
        };
        if ssh.durable
            || ssh.player.rustmush
            || !live.session.is_direct_ssh_shell()
            || live.prompt_id.is_some()
            || live.session.prompts.current().is_some()
        {
            return None;
        }
        let frame = live.session.frames.load();
        let generation = frame.connection_generation;
        let connection = live.session.ssh_connection_at(generation)?;
        if frame.prompt.is_some() || !connection.matches(ssh, Some(&live.session.prompts)) {
            return None;
        }
        Some((&ssh.host, connection.forwarding_identity().1, frame))
    }

    fn startup_folder(&self, pane: TabId) -> Option<StartupFolder> {
        let (host, transport, frame) = self.startup_login(pane)?;
        StartupFolder::reported(
            pane,
            frame.connection_generation,
            transport,
            host,
            frame.reported_directory.as_deref(),
        )
    }

    pub(super) fn workspace_action(
        &mut self,
        action: WorkspaceAction,
        context: &ComponentContext<Self>,
    ) {
        match action {
            WorkspaceAction::ConfigureStartup => {
                let Some(pane) = self.tabs.active_id() else {
                    return;
                };
                let Some(AppTab {
                    page: Page::Terminal(live),
                    ..
                }) = self.tabs.get(pane)
                else {
                    return;
                };
                if !matches!(&live.source, Source::Ssh(ssh) if !ssh.durable && !ssh.player.rustmush)
                {
                    return;
                }
                let destination = source_label(&live.source);
                let fields = live
                    .startup
                    .as_ref()
                    .map(|s| StartupFields {
                        directory: s.directory.clone(),
                        command: s.command.clone(),
                    })
                    .unwrap_or_default();
                self.workspace_action(WorkspaceAction::Show, context);
                if let Some(id) = self.tabs.active_id()
                    && let Some(page) = self.workspace_page_mut(id)
                {
                    if page.keep_tab_changes() {
                        return;
                    }
                    let apply = context
                        .sender()
                        .callback(move |_| Message::Workspace(WorkspaceAction::ApplyStartup(id)));
                    page.status.clear();
                    page.startup = Some(StartupEditor::new(pane, destination, fields, apply));
                }
            }
            WorkspaceAction::StartupCommand(id, token, request) => {
                self.startup_command_action(id, &token, request);
            }
            WorkspaceAction::UseStartupFolder(id, token, offered, previous) => {
                let current = self.startup_folder(offered.pane);
                if self.tabs.active_id() == Some(id)
                    && let Some(page) = self.workspace_page_mut(id)
                    && let Some(editor) = &page.startup
                    && Arc::ptr_eq(&editor.token, &token)
                    && editor.picker.is_none()
                    && editor.pane == offered.pane
                {
                    page.status = editor
                        .fields
                        .borrow_mut()
                        .use_folder(&offered, current.as_ref(), &previous)
                        .err()
                        .unwrap_or_default()
                        .to_owned();
                }
            }
            WorkspaceAction::CancelStartup(id) => {
                if let Some(page) = self.workspace_page_mut(id) {
                    page.startup = None;
                    page.status.clear();
                }
            }
            WorkspaceAction::ApplyStartup(id) => {
                let Some(draft) = self
                    .workspace_page_mut(id)
                    .and_then(|p| p.startup.take_if(|editor| editor.picker.is_none()))
                else {
                    return;
                };
                let result = (|| -> anyhow::Result<()> {
                    let Some(AppTab {
                        page: Page::Terminal(live),
                        ..
                    }) = self.tabs.get_mut(draft.pane)
                    else {
                        anyhow::bail!("The SSH pane was closed")
                    };
                    let Source::Ssh(ssh) = &live.source else {
                        anyhow::bail!("The pane requires SSH")
                    };
                    let fields = draft.fields.borrow();
                    live.startup = if fields.directory.is_empty() && fields.command.is_empty() {
                        None
                    } else {
                        Some(Box::new(SshStartup::new(
                            ssh,
                            fields.directory.clone(),
                            fields.command.clone(),
                        )?))
                    };
                    Ok(())
                })();
                if let Some(page) = self.workspace_page_mut(id) {
                    match result {
                        Ok(()) => {
                            page.status = format!(
                                "On reopen · {}. Save or update the workspace to keep this setting.",
                                draft.fields.borrow().description()
                            );
                        }
                        Err(error) => {
                            page.status = error.to_string();
                            page.startup = Some(draft);
                        }
                    }
                }
            }
            WorkspaceAction::Show => {
                self.refresh_profiles();
                let page = self
                    .tabs
                    .entries()
                    .iter()
                    .find(|tab| matches!(tab.value.page, Page::Workspaces(_)))
                    .map(|tab| tab.id);
                let id = if let Some(id) = page {
                    self.tabs.select(id);
                    id
                } else {
                    let id = self.tabs.insert(AppTab {
                        label: "Workspaces".into(),
                        page: Page::Workspaces(WorkspacePage::default()),
                    });
                    self.sync_selection(context);
                    id
                };
                if let Some(page) = self.workspace_page_mut(id)
                    && !page.keep_tab_changes()
                {
                    page.startup = None;
                    page.editor = None;
                    page.replacement = None;
                    page.transfer.review = None;
                    page.reload_workspaces();
                }
                self.activate(context);
            }
            WorkspaceAction::Name(id, value) => {
                if let Some(page) = self.workspace_page_mut(id)
                    && page.replacement.is_none()
                {
                    page.name = value;
                }
            }
            WorkspaceAction::Search(id, query) => {
                if let Some(page) = self.workspace_page_mut(id) {
                    page.query = query;
                }
            }
            WorkspaceAction::ToggleSearchHelp(id) => {
                if let Some(page) = self.workspace_page_mut(id) {
                    page.search_help = !page.search_help;
                }
            }
            WorkspaceAction::Switch(id, name) => {
                let Some(page) = self.workspace_page_mut(id) else {
                    return;
                };
                if page.switching || page.editor.is_some() {
                    return;
                }
                page.switching = true;
                page.status = format!("Switching to {name}…");
                let profiles = self.store.path().to_owned();
                let window_id = self.registry.window_id();
                context.spawn_background(move |_| {
                    let result = crate::workspace_window::switch(&name, &profiles, window_id)
                        .map_err(|error| format!("{error:#}"));
                    Message::Workspace(WorkspaceAction::Switched(id, result))
                });
            }
            WorkspaceAction::Switched(id, result) => {
                let Some(page) = self.workspace_page_mut(id) else {
                    return;
                };
                page.switching = false;
                page.status.clear();
                match result {
                    Ok(_) if self.tabs.headers().len() > 1 => self.close_tab(id, context),
                    Ok(_) => {}
                    Err(error) => self.workspace_page_mut(id).unwrap().status = error,
                }
            }
            WorkspaceAction::Save(id, action) => self.save_workspace(id, action),
            WorkspaceAction::Open(id, name) => {
                if self.workspace_page_mut(id).is_none() {
                    return;
                }
                self.refresh_profiles();
                let result = WorkspaceStore::open().and_then(|store| {
                    let workspace = store
                        .load()?
                        .remove(&name)
                        .with_context(|| format!("Workspace {name} was removed"))?;
                    let preferences = self.appearance.read().unwrap().pane_preferences();
                    append_workspace(
                        &mut self.tabs,
                        &workspace,
                        &self.catalog.profiles,
                        preferences,
                    )
                });
                match result {
                    Ok(()) => {
                        self.sync_selection(context);
                        self.activate(context);
                    }
                    Err(error) => {
                        if let Some(page) = self.workspace_page_mut(id) {
                            page.status = format!("{error:#}");
                        }
                    }
                }
            }
            WorkspaceAction::OpenInWindow(id, name) => {
                if self.workspace_page_mut(id).is_none() {
                    return;
                }
                let result = crate::workspace_window::prepare_copy(&name, self.store.path())
                    .and_then(|opening| {
                        self.open_child_window(
                            tab_windows::ChildLaunch::Workspace { opening, name },
                            context,
                        )
                    });
                if let Some(page) = self.workspace_page_mut(id) {
                    page.status = result
                        .err()
                        .map_or_else(String::new, |error| format!("{error:#}"));
                }
            }
            WorkspaceAction::BrowsePaneFolder(id, token) => {
                self.browse_workspace_folder(id, token, context);
            }
            WorkspaceAction::Manage(id, manage::Action::OpenTab(token)) => {
                self.open_saved_workspace_tab(id, &token, context)
            }
            WorkspaceAction::Manage(id, action) => {
                let profiles = self.store.path().to_owned();
                let counts = match &action {
                    manage::Action::New => self.profile_pane_counts(),
                    manage::Action::EditTabs(command) if command.opens_picker() => {
                        self.profile_pane_counts()
                    }
                    _ => BTreeMap::new(),
                };
                if let Some(page) = self.workspace_page_mut(id) {
                    page.manage(action, &profiles, counts);
                }
            }
            WorkspaceAction::SetPin(id, identity, pinned) => {
                self.set_workspace_pin_from_page(id, &identity, pinned)
            }
            WorkspaceAction::SetStartup(id, enabled) => {
                self.set_workspace_startup_from_page(id, enabled)
            }
            WorkspaceAction::Transfer(id, action) => self.workspace_transfer(id, action, context),
        }
    }

    fn set_workspace_pin_from_page(
        &mut self,
        id: TabId,
        identity: &WorkspaceIdentity,
        pinned: bool,
    ) {
        let Some(name) = self
            .workspace_page_mut(id)
            .and_then(|page| page.editor.as_ref()?.saved_workspace())
            .filter(|(_, editing)| *editing == identity)
            .map(|(name, _)| name.to_owned())
        else {
            return;
        };
        let result = (|| -> anyhow::Result<Profiles> {
            let entry = WorkspaceStore::open()?.entry(&name)?;
            anyhow::ensure!(
                entry.identity == *identity,
                "Workspace {name} changed. Open its settings again."
            );
            self.store.set_workspace_pin(identity, pinned)
        })();
        let status = match result {
            Ok(catalog) => {
                self.catalog = catalog;
                self.profile_error = None;
                self.profile_action_error = None;
                if pinned {
                    format!("Pinned workspace {name}")
                } else {
                    format!("Unpinned workspace {name}")
                }
            }
            Err(error) => {
                self.refresh_profiles();
                format!("{error:#}")
            }
        };
        if let Some(page) = self.workspace_page_mut(id) {
            page.status = status;
        }
    }

    fn set_workspace_startup_from_page(&mut self, id: TabId, enabled: bool) {
        let Some((name, identity)) = self
            .workspace_page_mut(id)
            .and_then(|page| page.editor.as_ref()?.saved_workspace())
            .map(|(name, identity)| (name.to_owned(), identity.clone()))
        else {
            return;
        };
        let result = (|| -> anyhow::Result<String> {
            if enabled {
                let entry = WorkspaceStore::open()?.entry(&name)?;
                anyhow::ensure!(
                    entry.identity == identity,
                    "Workspace {name} changed. Open its settings again."
                );
                WorkspaceLaunch::resolve(entry.layout, self.store.path())?;
                self.set_startup_workspace_preference(Some(identity))?;
                Ok(format!("Will open {name} at startup"))
            } else {
                anyhow::ensure!(
                    self.catalog.startup_workspace.as_ref() == Some(&identity),
                    "The startup workspace changed. Choose again."
                );
                self.set_startup_workspace_preference(None)?;
                Ok(format!("{name} was cleared from startup"))
            }
        })();
        if let Some(page) = self.workspace_page_mut(id) {
            page.status = result.unwrap_or_else(|error| format!("{error:#}"));
        }
    }

    pub(super) fn set_startup_workspace_preference(
        &mut self,
        workspace: Option<WorkspaceIdentity>,
    ) -> anyhow::Result<()> {
        match self
            .store
            .set_startup_workspace(workspace, self.catalog.startup_workspace.as_ref())
        {
            Ok(catalog) => {
                self.catalog = catalog;
                self.profile_error = None;
                self.profile_action_error = None;
                Ok(())
            }
            Err(error) => {
                self.refresh_profiles();
                Err(error)
            }
        }
    }

    fn saved_workspaces_page_mut(&mut self) -> Option<&mut WorkspacePage> {
        let id = self
            .tabs
            .entries()
            .iter()
            .find(|tab| matches!(tab.value.page, Page::Workspaces(_)))?
            .id;
        self.workspace_page_mut(id)
    }

    fn workspace_page_mut(&mut self, id: TabId) -> Option<&mut WorkspacePage> {
        match &mut self.tabs.get_mut(id)?.page {
            Page::Workspaces(page) => Some(page),
            _ => None,
        }
    }

    fn capture_workspace(&self) -> anyhow::Result<Workspace> {
        self.capture_workspace_with(|_, _| Ok(()))
    }

    fn capture_workspace_with(
        &self,
        mut configure: impl FnMut(&LiveTab, &mut SavedSource) -> anyhow::Result<()>,
    ) -> anyhow::Result<Workspace> {
        let headers: Vec<_> = self
            .tabs
            .headers()
            .into_iter()
            .filter(|tab| matches!(tab.value.page, Page::Terminal(_)))
            .collect();
        // When a utility tab is selected, remember the last terminal group.
        let active_tab = self
            .active_terminal_group()
            .into_iter()
            .chain(self.mru_groups.iter().copied())
            .find_map(|group| {
                headers
                    .iter()
                    .position(|h| self.tabs.group_id(h.id) == Some(group))
            })
            .unwrap_or_default();
        let layouts = headers.iter().map(|header| {
            (
                self.tabs
                    .layout_for(header.id)
                    .expect("terminal tab has a layout"),
                header.id,
            )
        });
        let mut workspace = Workspace::capture_panes(layouts, active_tab, |id| {
            let tab = self.tabs.get(id).context("Workspace pane was closed")?;
            let Page::Terminal(live) = &tab.page else {
                anyhow::bail!("Expected a terminal pane")
            };
            let source = if live.discovery.is_some() {
                let name = live
                    .profile_name
                    .clone()
                    .context("Missing discovery profile")?;
                if live
                    .session
                    .durable_state()
                    .is_some_and(|state| state.herdr_browser)
                {
                    SavedSource::HerdrDiscovery(name)
                } else {
                    SavedSource::Discovery(name)
                }
            } else {
                SavedSource::capture(&live.source, live.profile_name.as_deref())?
            };
            let mut source = if let Some(launch) = live.startup.as_deref() {
                SavedSource::Startup {
                    connection: Box::new(source),
                    launch: launch.clone(),
                }
            } else {
                source.with_session(
                    live.session
                        .durable_state()
                        .and_then(|state| state.reference),
                )?
            };
            configure(live, &mut source)?;
            Ok((source, live.pane_name.clone(), live.pane_font_size.get()))
        })?;
        for (tab, header) in workspace.tabs.iter_mut().zip(headers) {
            tab.title = self.tabs.title_for(header.id).cloned();
            tab.tab_color = self.tabs.group_color(header.group_id());
            tab.pinned = self.tabs.group_is_pinned(header.group_id());
        }
        Ok(workspace)
    }

    pub(super) fn workspace_view(
        &self,
        id: TabId,
        page: &WorkspacePage,
        context: &ViewContext<Self>,
    ) -> View {
        if let Some(draft) = &page.transfer.review {
            return transfer::view(id, draft, &page.status, context);
        }
        if let Some(replacement) = &page.replacement {
            return save::view(id, replacement, context);
        }
        if let Some(editor) = &page.editor {
            return manage::view(id, page, editor, &self.catalog, context);
        }
        if let Some(editor) = &page.startup {
            if let Some(picker) = &editor.picker {
                return self.startup_command_view(id, editor, picker, &page.status, context);
            }
            let fields = editor.fields.borrow();
            let directory = TextBox::new()
                .automation_name("Remote starting directory")
                .text(&fields.directory)
                .placeholder_text("/home/me/project")
                .on_text_changed(editor.directory_changed.clone());
            let use_folder = if let Some(folder) = self.startup_folder(editor.pane) {
                let token = editor.token.clone();
                let previous = fields.directory.clone();
                let offered = Arc::new(folder);
                let hint = format!("Use current SSH folder · {}", offered.directory);
                Button::new()
                    .automation_name("Use current SSH folder")
                    .is_enabled(previous != offered.directory)
                    .on_click(context.callback(move |_| {
                        Message::Workspace(WorkspaceAction::UseStartupFolder(
                            id,
                            token.clone(),
                            offered.clone(),
                            previous.clone(),
                        ))
                    }))
                    .content("Use current folder")
                    .tooltip_with(title_tools::below(hint))
            } else {
                View::empty()
            };
            let directory = Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((directory, Border::new().grid_column(1).content(use_folder)));
            let command = TextBox::new()
                .automation_name("Remote startup command")
                .text(&fields.command)
                .placeholder_text("tail -f build.log")
                .on_text_changed(editor.command_changed.clone());
            let token = editor.token.clone();
            let choose = Button::new()
                .automation_name("Choose a workspace startup command")
                .on_click(context.callback(move |_| {
                    Message::Workspace(WorkspaceAction::StartupCommand(
                        id,
                        token.clone(),
                        startup_commands::Action::Open,
                    ))
                }))
                .content("Choose…")
                .tooltip_with(title_tools::below(
                    "Choose from saved commands or this pane’s history",
                ));
            let command = Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((command, Border::new().grid_column(1).content(choose)));
            let buttons = StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .on_click(editor.apply.clone())
                        .content("Apply to pane"),
                    Button::new()
                        .on_click(context.callback(move |_| {
                            Message::Workspace(WorkspaceAction::CancelStartup(id))
                        }))
                        .content("Cancel"),
                ));
            let instructions = "These values apply when you next open this pane from a saved workspace. Leave both empty for the default shell.";
            let panel = StackPanel::new()
                .margin(32.0)
                .spacing(10.0)
                .max_width(600.0)
                .children((
                    TextBlock::new()
                        .text(format!("Workspace startup · {}", editor.destination))
                        .font_size(22.0),
                    TextBlock::new()
                        .text(instructions)
                        .text_wrapping(TextWrapping::Wrap),
                    TextBlock::new().text("Remote starting directory"),
                    directory,
                    TextBlock::new().text("Remote command"),
                    command,
                    TextBlock::new()
                        .text(format!("On reopen · {}", fields.description()))
                        .text_wrapping(TextWrapping::Wrap),
                    buttons,
                    TextBlock::new()
                        .text(&page.status)
                        .text_wrapping(TextWrapping::Wrap),
                ));
            return ScrollViewer::new().content(panel);
        }
        let name = page.name.trim();
        let existing = page.workspaces.contains_key(name);
        let save_label = if existing {
            "Update saved workspace"
        } else {
            "Save workspace"
        };
        let save_name = name.to_owned();
        let save_click = context.callback(move |_| {
            let action = if existing {
                save::Action::Review(save_name.clone())
            } else {
                save::Action::Create(save_name.clone())
            };
            Message::Workspace(WorkspaceAction::Save(id, action))
        });
        let can_save = !page.switching
            && !page.transfer.pending()
            && !name.is_empty()
            && self
                .tabs
                .entries()
                .iter()
                .any(|tab| matches!(tab.value.page, Page::Terminal(_)));
        let folder_name = name.to_owned();
        let folder_click = context.callback(move |_| {
            Message::Workspace(WorkspaceAction::Save(
                id,
                save::Action::ReviewFolders {
                    name: folder_name.clone(),
                    existing,
                },
            ))
        });
        let mut children = vec![
            KeyedView::new("title", TextBlock::new().text("Workspaces").font_size(26.0)),
            KeyedView::new(
                "name",
                TextBox::new()
                    .automation_name("Workspace name")
                    .placeholder_text("Workspace name")
                    .text(&page.name)
                    .on_text_changed(
                        context.callback(move |name| {
                            Message::Workspace(WorkspaceAction::Name(id, name))
                        }),
                    ),
            ),
            KeyedView::new(
                "save",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(can_save)
                            .on_click(save_click)
                            .content(save_label),
                        title_tools::toolbar_button(
                            "Save workspace with current folders…",
                            "\u{e8b7}",
                            can_save,
                            folder_click,
                        ),
                    )),
            ),
            KeyedView::new(
                "create",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(!page.switching && !page.transfer.pending())
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Manage(id, manage::Action::New))
                            }))
                            .content("New from profile…"),
                        Button::new()
                            .is_enabled(!page.switching && !page.transfer.pending())
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Transfer(
                                    id,
                                    transfer::Action::Import,
                                ))
                            }))
                            .content("Import workspace…"),
                    )),
            ),
            KeyedView::new(
                "status",
                TextBlock::new()
                    .text(&page.status)
                    .text_wrapping(TextWrapping::Wrap),
            ),
        ];
        if !page.workspaces.is_empty() {
            children.push(KeyedView::new(
                "list",
                TextBlock::new().text("Switch workspace").font_size(18.0),
            ));
            children.push(KeyedView::new(
                "filter",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        TextBox::new()
                            .automation_name("Find workspace")
                            .placeholder_text("Name, tab, pane, profile or SSH host")
                            .text(&page.query)
                            .on_text_changed(context.callback(move |query| {
                                Message::Workspace(WorkspaceAction::Search(id, query))
                            })),
                        command_palette::search_help_button(
                            "saved workspace",
                            page.search_help,
                            false,
                            context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::ToggleSearchHelp(id))
                            }),
                        ),
                    )),
            ));
            if page.search_help {
                children.push(KeyedView::new(
                    "filter-help",
                    command_palette::search_help(156.0, command_palette::Search::Workspaces),
                ));
            }
        }
        let matches = search::matching_names(&page.workspaces, &self.catalog, &page.query);
        if !page.workspaces.is_empty() && matches.is_empty() {
            children.push(KeyedView::new(
                "no-matches",
                TextBlock::new().text("No matching workspaces"),
            ));
        }
        for name in matches {
            let switch = name.to_owned();
            let saved = name.to_owned();
            let window = name.to_owned();
            let manage = name.to_owned();
            let label = if page.workspaces[name].is_pinned(&self.catalog) {
                format!("{name} · Pinned")
            } else {
                name.to_owned()
            };
            children.push(KeyedView::new(
                format!("workspace-{name}"),
                Grid::new()
                    .columns([
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .column_spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(!page.switching)
                            .automation_name(format!("Switch to workspace {label}"))
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Switch(id, switch.clone()))
                            }))
                            .horizontal_content_alignment(HorizontalAlignment::Left)
                            .content(
                                TextBlock::new()
                                    .text(label)
                                    .text_trimming(TextTrimming::CharacterEllipsis),
                            ),
                        Button::new()
                            .grid_column(1)
                            .automation_name(format!("Open workspace {name} in new tabs"))
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Open(id, saved.clone()))
                            }))
                            .content("Append in this window"),
                        Button::new()
                            .grid_column(2)
                            .automation_name(format!("Open workspace {name} in new window"))
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::OpenInWindow(
                                    id,
                                    window.clone(),
                                ))
                            }))
                            .content("Open in new window"),
                        Button::new()
                            .grid_column(3)
                            .is_enabled(!page.switching)
                            .automation_name(format!("Manage workspace {name}"))
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Manage(
                                    id,
                                    manage::Action::Open(manage.clone()),
                                ))
                            }))
                            .content("Manage…"),
                    )),
            ));
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .spacing(12.0)
                .margin(24.0)
                .width(574.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .keyed_children(children),
        )
    }
}

/// Resolve every source before starting connections, including when opening a workspace at launch.
pub(super) fn append_workspace(
    tabs: &mut Tabs<AppTab>,
    workspace: &Workspace,
    profiles: &BTreeMap<String, SshOptions>,
    preferences: impl Into<PanePreferences> + Copy,
) -> anyhow::Result<()> {
    let sources = workspace.resolve_sources(profiles)?;
    append_resolved_workspace(tabs, workspace, sources, preferences);
    Ok(())
}

pub(super) fn append_resolved_workspace(
    tabs: &mut Tabs<AppTab>,
    workspace: &Workspace,
    mut sources: BTreeMap<u64, Source>,
    preferences: impl Into<PanePreferences> + Copy,
) -> Vec<TabId> {
    restore_tabs(tabs, workspace, |pane| {
        let source = sources
            .remove(&pane.slot)
            .expect("validated workspace slot");
        let saved = &pane.source;
        let profile_name = saved.profile_name().map(str::to_owned);
        let label = profile_name
            .clone()
            .unwrap_or_else(|| source_label(&source));
        let mut tab = if let (true, Source::Ssh(options)) = (saved.is_discovery(), &source) {
            session_browser::discovery_tab(
                label,
                options.clone(),
                preferences,
                saved.session().cloned(),
                saved.is_herdr_browser(),
            )
        } else if let (SavedSource::Startup { launch, .. }, Source::Ssh(options)) = (saved, &source)
        {
            let session = Session::start_workspace_ssh(
                options.clone(),
                TerminalSize::default(),
                preferences,
                launch.clone(),
            );
            let mut tab = live_tab_for_session(label, source, session).with_profile(profile_name);
            if let Page::Terminal(live) = &mut tab.page {
                live.startup = Some(Box::new(launch.clone()));
            }
            tab
        } else {
            live_tab_sized(
                label,
                source,
                TerminalSize::default(),
                preferences,
                None,
                saved.session().cloned(),
            )
            .with_profile(profile_name)
        };
        if let Page::Terminal(live) = &mut tab.page {
            live.pane_name = pane.pane_name.clone();
            live.pane_font_size.set(pane.font_size);
        }
        tab
    })
}

fn first_leaf(mut layout: &SavedLayout) -> &SavedPane {
    loop {
        match layout {
            SavedLayout::Leaf(pane) => return pane,
            SavedLayout::Split { first, .. } => layout = first,
        }
    }
}

/// Every subtree starts with its first leaf already inserted. Split off the second child
/// and visit both children, restoring each divider at its original path.
fn restore_tabs<T>(
    tabs: &mut Tabs<T>,
    workspace: &Workspace,
    mut create: impl FnMut(&SavedPane) -> T,
) -> Vec<TabId> {
    fn restore_split<T>(
        tabs: &mut Tabs<T>,
        layout: &SavedLayout,
        entry: TabId,
        path: &mut Vec<bool>,
        ids: &mut BTreeMap<u64, TabId>,
        create: &mut impl FnMut(&SavedPane) -> T,
    ) {
        match layout {
            SavedLayout::Leaf(pane) => {
                ids.insert(pane.slot, entry);
            }
            SavedLayout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let sibling = tabs
                    .split(entry, create(first_leaf(second)), *axis)
                    .expect("restore parent exists");
                let set = tabs.initialize_ratio(path, *ratio);
                debug_assert!(set, "validated workspace divider");
                path.push(false);
                restore_split(tabs, first, entry, path, ids, create);
                *path.last_mut().unwrap() = true;
                restore_split(tabs, second, sibling, path, ids, create);
                path.pop();
            }
        }
    }
    let mut active = None;
    let mut groups = Vec::with_capacity(workspace.tabs.len());
    for (index, tab) in workspace.tabs.iter().enumerate() {
        let entry = tabs.insert(create(first_leaf(&tab.layout)));
        groups.push(tabs.group_id(entry).expect("new tab has a group"));
        tabs.set_group_title(entry, tab.title.clone());
        tabs.set_group_color(entry, tab.tab_color);
        tabs.set_group_pinned(entry, tab.pinned);
        let mut ids = BTreeMap::new();
        restore_split(tabs, &tab.layout, entry, &mut vec![], &mut ids, &mut create);
        let focused = ids[&tab.focused];
        tabs.select(focused);
        if index == workspace.active_tab {
            active = Some(focused);
        }
    }
    tabs.select(active.expect("validated workspace has an active tab"));
    groups
}

#[cfg(feature = "ui-smoke")]
impl TerminalApp {
    /// Exercise the same workspace actions that the native buttons dispatch.
    pub(super) fn workspace_smoke_step(&mut self, step: u8, context: &ComponentContext<Self>) {
        const NAME: &str = "saved-by-smoke";
        eprintln!("Workspace UI smoke step {step}");
        match step {
            0 => {
                assert_eq!(self.tabs.headers().len(), 1);
                self.update(Message::SplitPane(Axis::Rows, None), context);
            }
            1 => {
                self.update(Message::Shortcut(Shortcut::RenameTab), context);
                assert!(self.title_editor.is_some(), "tab rename dialog");
                let serial = self.name_edit_serial;
                self.edit_tab_title(
                    tab_title::Action::Edit(serial, "Operations".into()),
                    context,
                );
                self.edit_tab_title(
                    tab_title::Action::Finish(serial, ContentDialogResult::Primary),
                    context,
                );
                let epoch = self.watch_epoch;
                self.update(Message::DividerPress(epoch, vec![], 3.0), context);
                self.update(Message::PaneRatio(epoch, vec![], 0.6), context);
                self.update(Message::DividerEnd(epoch, vec![]), context);
                self.open("Second lab".into(), Source::Demo, None, context);
                self.update(Message::Shortcut(Shortcut::Select(0)), context);
                self.update(Message::Workspace(WorkspaceAction::Show), context);
            }
            2 => {
                let id = self.tabs.active_id().expect("workspace page");
                self.update(
                    Message::Workspace(WorkspaceAction::Name(id, NAME.into())),
                    context,
                );
                self.update(
                    Message::Workspace(WorkspaceAction::Save(
                        id,
                        save::Action::Create(NAME.into()),
                    )),
                    context,
                );
                let page = self.workspace_page_mut(id).expect("workspace page");
                assert_eq!(page.status, format!("Saved {NAME}"));
                assert!(page.workspaces.contains_key(NAME));
                let workspace = WorkspaceStore::open()
                    .unwrap()
                    .load()
                    .unwrap()
                    .remove(NAME)
                    .unwrap();
                assert_eq!(workspace.active_tab, 0);
                assert_eq!(workspace.tabs.len(), 2);
                let saved = &workspace.tabs[0];
                assert_eq!(saved.title.as_ref().unwrap().as_str(), "Operations");
                assert!(workspace.tabs[1].title.is_none());
                let SavedLayout::Split {
                    axis: Axis::Rows,
                    ratio,
                    second,
                    ..
                } = &saved.layout
                else {
                    panic!("expected vertical stack")
                };
                assert!((*ratio - 0.6).abs() < 0.001);
                assert_eq!(saved.focused, first_leaf(second).slot);
                self.update(
                    Message::Workspace(WorkspaceAction::Open(id, NAME.into())),
                    context,
                );
            }
            3 => {
                assert_eq!(
                    self.tabs.headers().len(),
                    5,
                    "two restored groups appended to three existing tabs"
                );
                assert_eq!(self.tabs.active_index(), Some(3));
                let original = self.tabs.headers()[0].id;
                let opened = self.tabs.active_id().unwrap();
                assert_ne!(opened, original);
                let restored = self.tabs.active_layout().unwrap().leaves();
                assert_eq!(restored.len(), 2);
                assert_eq!(restored[1], opened);
                for id in restored {
                    assert_eq!(self.tab_label(id, true), "Operations");
                    let Page::Terminal(tab) = &self.tabs.get(id).unwrap().page else {
                        panic!("expected terminal")
                    };
                    let size = tab.surface.metrics.get();
                    assert!(tab.surface.area.get().is_some());
                    assert_eq!(tab.session.frames.load().size.cols, size.cols);
                    assert_eq!(tab.session.frames.load().size.rows, size.rows);
                }
                let ids: Vec<_> = self.tabs.headers().into_iter().map(|tab| tab.id).collect();
                for id in ids {
                    self.close_tab(id, context);
                }
                eprintln!("Workspace UI smoke passed");
                return;
            }
            _ => panic!("unexpected workspace smoke step"),
        }
        context.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(600));
            Message::Smoke(step + 1)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::clipboard::RemoteClipboardPolicy;
    use w11term::pane_layout::{Axis, Layout};
    use w11term::tabs::TabTitle;
    use w11term::workspace::WorkspaceTab;

    #[test]
    fn startup_folder_requires_a_safe_report_for_the_ssh_host() {
        let parse = |report| StartupFolder::reported(7, 2, 3, "host.example", report);
        assert_eq!(
            parse(Some("file://HOST.example/srv/crew%27s%20project"))
                .unwrap()
                .directory,
            "/srv/crew's project"
        );
        assert_eq!(parse(Some("file:///")).unwrap().directory, "/");
        assert!(parse(None).is_none());
        for url in [
            "file://other.example/srv",
            "file://user@host.example/srv",
            "file:///srv/../tmp",
            "file:///srv/%2fetc",
            "file:///srv/%0aother",
            "file:///srv/%E2%80%AEother",
            "https://host.example/srv",
        ] {
            assert!(parse(Some(url)).is_none(), "{url}");
        }
    }

    #[test]
    fn using_a_startup_folder_preserves_commands_and_rechecks_the_offer_and_manual_text() {
        let folder = |pane, generation, transport, report| {
            StartupFolder::reported(pane, generation, transport, "host", Some(report)).unwrap()
        };
        let offered = folder(7, 2, 3, "file:///current");
        let mut fields = StartupFields {
            directory: "/typed".into(),
            command: "tail -f log".into(),
        };
        for current in [
            None,
            Some(folder(8, 2, 3, "file:///current")),
            Some(folder(7, 3, 3, "file:///current")),
            Some(folder(7, 2, 4, "file:///current")),
            Some(folder(7, 2, 3, "file:///changed")),
        ] {
            assert!(
                fields
                    .use_folder(&offered, current.as_ref(), "/typed")
                    .is_err()
            );
            assert_eq!(fields.directory, "/typed");
        }
        assert!(fields.use_folder(&offered, Some(&offered), "/old").is_err());
        assert_eq!(fields.directory, "/typed");
        fields
            .use_folder(&offered, Some(&offered), "/typed")
            .unwrap();
        assert_eq!(fields.directory, "/current");
        assert_eq!(fields.command, "tail -f log");
    }

    fn demo(slot: u64) -> SavedLayout {
        SavedLayout::Leaf(SavedPane {
            slot,
            source: SavedSource::Demo,
            pane_name: None,
            font_size: None,
        })
    }

    fn nested() -> Workspace {
        Workspace {
            active_tab: 0,
            tabs: vec![
                WorkspaceTab {
                    title: Some("Servers".to_owned().try_into().unwrap()),
                    tab_color: None,
                    pinned: false,
                    focused: 12,
                    layout: SavedLayout::Split {
                        axis: Axis::Columns,
                        ratio: 0.6,
                        first: Box::new(SavedLayout::Split {
                            axis: Axis::Rows,
                            ratio: 0.3,
                            first: Box::new(demo(11)),
                            second: Box::new(demo(12)),
                        }),
                        second: Box::new(demo(13)),
                    },
                },
                WorkspaceTab {
                    title: None,
                    tab_color: None,
                    pinned: false,
                    focused: 14,
                    layout: demo(14),
                },
            ],
        }
    }

    #[test]
    fn workspace_restores_fixed_and_hidden_tab_colors() {
        let mut workspace = nested();
        let defaults = serde_json::to_value(&workspace).unwrap();
        assert!(defaults["tabs"][0].get("tab_color").is_none());
        workspace.tabs[0].tab_color = Some(TabColor::Blue);
        workspace.tabs[1].tab_color = Some(TabColor::None);
        let encoded = serde_json::to_value(workspace).unwrap();
        assert_eq!(encoded["tabs"][0]["tab_color"], "blue");
        assert_eq!(encoded["tabs"][1]["tab_color"], "none");
        let workspace: Workspace = serde_json::from_value(encoded).unwrap();
        let mut tabs = Tabs::default();
        restore_tabs(&mut tabs, &workspace, |pane| pane.slot);
        let headers = tabs.headers();
        assert_eq!(
            tabs.group_color(headers[0].group_id()),
            Some(TabColor::Blue)
        );
        assert_eq!(
            tabs.group_color(headers[1].group_id()),
            Some(TabColor::None)
        );
        assert_eq!(tabs.active(), Some(&12));
    }

    #[test]
    fn workspace_restores_saved_pins_before_unpinned_tabs_and_keeps_saved_focus() {
        let mut workspace = nested();
        workspace.tabs[1].pinned = true;
        let encoded = serde_json::to_value(&workspace).unwrap();
        assert!(encoded["tabs"][0].get("pinned").is_none());
        assert_eq!(encoded["tabs"][1]["pinned"], true);
        let workspace: Workspace = serde_json::from_value(encoded).unwrap();
        let mut tabs = Tabs::default();
        tabs.insert(0);
        restore_tabs(&mut tabs, &workspace, |pane| pane.slot);
        let headers = tabs.headers();
        assert_eq!(
            headers.iter().map(|tab| tab.value).collect::<Vec<_>>(),
            [14, 0, 12]
        );
        assert!(tabs.group_is_pinned(headers[0].group_id()));
        assert!(!tabs.group_is_pinned(headers[2].group_id()));
        assert_eq!(tabs.active(), Some(&12));
    }

    #[test]
    fn workspace_restore_appends_fresh_groups_and_preserves_dividers_and_focus() {
        let workspace = nested();
        workspace.validate().unwrap();
        let mut tabs = Tabs::default();
        let existing = tabs.insert(0);
        restore_tabs(&mut tabs, &workspace, |pane| pane.slot);
        assert_eq!(tabs.get(existing), Some(&0));
        assert_eq!(
            tabs.headers()
                .iter()
                .map(|tab| tab.value)
                .collect::<Vec<_>>(),
            [0, 12, 14]
        );
        assert_eq!(tabs.active_index(), Some(1));
        let entry = |slot| {
            tabs.entries()
                .iter()
                .find(|entry| entry.value == slot)
                .unwrap()
                .id
        };
        let left_top = entry(11);
        let left_bottom = entry(12);
        let right = entry(13);
        assert_eq!(tabs.active_id(), Some(left_bottom));
        for id in [left_top, left_bottom, right] {
            assert_eq!(tabs.title_for(id).unwrap().as_str(), "Servers");
        }
        assert!(tabs.title_for(existing).is_none());
        assert_eq!(
            tabs.active_layout(),
            Some(&Layout::Split {
                axis: Axis::Columns,
                ratio: 0.6,
                first: Box::new(Layout::Split {
                    axis: Axis::Rows,
                    ratio: 0.3,
                    first: Box::new(Layout::Leaf(left_top)),
                    second: Box::new(Layout::Leaf(left_bottom)),
                }),
                second: Box::new(Layout::Leaf(right)),
            })
        );
        restore_tabs(&mut tabs, &workspace, |pane| pane.slot);
        assert_eq!(tabs.active_index(), Some(3));
        assert_ne!(tabs.active_id(), Some(left_bottom));
        assert_eq!(tabs.get(left_bottom), Some(&12));
        assert_eq!(tabs.headers().len(), 5);
    }

    #[test]
    fn restored_pane_names_and_text_size_follow_live_panes_through_move_and_detach() {
        let mut split = Layout::Leaf(51);
        split.split(51, 96, Axis::Rows);
        let name: TabTitle = "Live metrics".to_owned().try_into().unwrap();
        let mut workspace = Workspace::capture_panes([(&split, 51)], 0, |id| {
            Ok((
                SavedSource::Demo,
                (id == 51).then(|| name.clone()),
                (id == 51).then_some(18.5),
            ))
        })
        .unwrap();
        workspace.tabs[0].title = Some("Dashboard".to_owned().try_into().unwrap());

        let mut tabs = Tabs::default();
        append_workspace(
            &mut tabs,
            &workspace,
            &BTreeMap::new(),
            RemoteClipboardPolicy::Disabled,
        )
        .unwrap();
        let named = tabs.active_id().unwrap();
        let sibling = tabs.active_layout().unwrap().leaves()[1];
        let live = |tabs: &Tabs<AppTab>, id| {
            let AppTab {
                label,
                page: Page::Terminal(pane),
            } = tabs.get(id).unwrap()
            else {
                panic!("expected live terminal")
            };
            assert_eq!(*label, source_label(&Source::Demo));
            (
                pane.pane_name.clone(),
                pane.pane_font_size.get(),
                pane.session.pane_id,
            )
        };
        let original = live(&tabs, named);
        assert_eq!(original.0.as_ref(), Some(&name));
        assert_eq!(original.1, Some(18.5));
        assert!(live(&tabs, sibling).0.is_none());
        assert!(live(&tabs, sibling).1.is_none());
        assert!(tabs.move_active_to_new_tab());
        assert_eq!(tabs.title_for(sibling).unwrap().as_str(), "Dashboard");
        assert!(tabs.title_for(named).is_none());

        let detached = tabs.take_group(tabs.group_id(named).unwrap()).unwrap();
        let mut window = Tabs::default();
        window.restore_group(detached, 0, true);
        assert_eq!(live(&window, named), original);
        assert!(live(&tabs, sibling).0.is_none());
    }

    #[test]
    fn missing_profile_in_last_tab_leaves_existing_tabs_and_focus_intact() {
        let mut workspace = nested();
        workspace.tabs[1].layout = SavedLayout::Leaf(SavedPane {
            slot: 14,
            source: SavedSource::SavedProfile("missing".into()),
            pane_name: None,
            font_size: None,
        });
        let mut tabs = Tabs::default();
        let existing = tabs.insert(AppTab {
            label: "Settings".into(),
            page: Page::Settings(None),
        });
        let error = append_workspace(
            &mut tabs,
            &workspace,
            &BTreeMap::new(),
            RemoteClipboardPolicy::Disabled,
        )
        .unwrap_err();
        assert!(error.to_string().contains("missing"));
        assert_eq!(tabs.active_id(), Some(existing));
        assert_eq!(tabs.entries().len(), 1);
    }
}
