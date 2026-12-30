use super::*;
use crate::app::directory_split::Directory;
use crate::app::pane_picker::ClosedItem;
use anyhow::{Result, bail, ensure};
use w11term::tabs::{TabLayoutRecipe, TabTitle};

const CLOSED_HISTORY_LIMIT: usize = 10;

fn remember_recent<T>(history: &mut VecDeque<T>, item: T) {
    if history.len() == CLOSED_HISTORY_LIMIT {
        history.pop_front();
    }
    history.push_back(item);
}

/// Duplicating or reopening a tab starts ordinary shells. Keep this check cheap enough for
/// disabled menu/palette state; filesystem preflight happens on invocation.
fn eligible(source: &Source, discovery: bool, startup: Option<&SshStartup>) -> Result<()> {
    if let Some(startup) = startup {
        ensure!(
            startup.command.is_empty(),
            "This tab contains an SSH workspace startup command"
        );
        let Source::Ssh(options) = source else {
            bail!("A remote starting directory requires an SSH pane")
        };
        startup.check_target(options)?;
    }
    if discovery {
        bail!("This tab contains a remote session browser or viewer");
    }
    match source {
        Source::Ssh(ssh) if ssh.durable => bail!("This tab contains a durable SSH session"),
        Source::Ssh(ssh) if ssh.player.rustmush => {
            bail!("This tab contains a RustMUSH player session")
        }
        Source::Ssh(_) => Ok(()),
        Source::Local(shell) if interactive_local(shell) => Ok(()),
        Source::Local(_) => bail!("This tab contains a local command or unsupported shell launch"),
        Source::Demo
        | Source::Replay(_)
        | Source::ViewRecording(_)
        | Source::TimedReplay(_)
        | Source::PausedReplay(_)
        | Source::WorkspaceRecording(_) => {
            bail!("Only tabs containing interactive SSH and local shells can be duplicated")
        }
    }
}

fn interactive_local(shell: &LocalOptions) -> bool {
    if LocalOptions::supports_powershell_integration(&shell.executable, &shell.args)
        || shell.wsl_distribution().is_some()
    {
        return true;
    }
    let Some(name) = shell.executable.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    shell.args.is_empty()
        && matches!(
            name.strip_suffix(".exe").unwrap_or(&name),
            "cmd" | "wsl" | "bash" | "sh" | "zsh" | "fish" | "nu" | "elvish" | "ksh"
        )
}

fn eligible_pane(tab: &AppTab) -> Result<&LiveTab> {
    let Page::Terminal(live) = &tab.page else {
        bail!("Select a terminal tab to open its layout")
    };
    eligible(
        &live.source,
        live.discovery.is_some(),
        live.startup.as_deref(),
    )?;
    Ok(live)
}

fn current_folder(tab: &AppTab, live: &LiveTab) -> Result<Directory> {
    let frame = live.session.frames.load();
    live.shell_at_report(frame.connection_generation, frame.reported_directory.as_deref())
        .with_context(|| {
            let name = live.pane_name.as_ref().map_or(tab.label.as_str(), TabTitle::as_str);
            format!("No current folder reported by {name}. Check shell integration or use Duplicate tab layout.")
        })
}

pub(in crate::app) struct ClosedTab {
    pub(in crate::app) group: TabId,
    pub(in crate::app) title: String,
    search_fields: Vec<(String, bool)>,
    layout: w11term::tabs::TabLayoutRecipe<NewShell>,
    opening: Option<Arc<()>>,
}

impl ClosedTab {
    pub(in crate::app) fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    pub(in crate::app) fn search_fields(&self) -> impl Iterator<Item = (&str, bool)> {
        std::iter::once((self.title.as_str(), true)).chain(
            self.search_fields
                .iter()
                .map(|(text, name)| (text.as_str(), *name)),
        )
    }

    pub(in crate::app) fn position(&self) -> String {
        format!("Tab {}", self.layout.original_index() + 1)
    }

    pub(in crate::app) fn detail(&self) -> String {
        let count = self.layout.panes().len();
        let unit = if count == 1 { "pane" } else { "panes" };
        format!("{count} {unit} · {}", self.position())
    }
}

pub(in crate::app) struct ClosedPane {
    pub(in crate::app) id: TabId,
    tab: String,
    location: w11term::tabs::ClosedPaneLocation,
    shell: NewShell,
}

impl ClosedPane {
    pub(in crate::app) fn can_restore_split(&self, tabs: &Tabs<AppTab>) -> bool {
        tabs.can_reopen_in_place(&self.location)
    }

    pub(in crate::app) fn name(&self) -> &str {
        self.shell
            .pane_name
            .as_ref()
            .map_or(self.shell.label.as_str(), TabTitle::as_str)
    }

    pub(in crate::app) fn detail(&self) -> String {
        let side = match self.location.side() {
            Direction::Left => "Left",
            Direction::Right => "Right",
            Direction::Up => "Top",
            Direction::Down => "Bottom",
        };
        let mut parts = Vec::new();
        if self.shell.label != self.name() && self.shell.label != self.tab {
            parts.push(self.shell.label.as_str());
        }
        if self.tab != self.name() {
            parts.push(&self.tab);
        }
        parts.push(side);
        parts.join(" · ")
    }

    pub(in crate::app) fn search_fields(&self) -> Vec<(String, bool)> {
        let mut fields = vec![(self.tab.clone(), true), (self.detail(), false)];
        self.shell.append_search_fields(&mut fields);
        fields
    }
}

pub(in crate::app) struct PreparedTabLayout(TabLayoutRecipe<NewShell>);

pub(in crate::app) struct ClosedTabWindow {
    group: TabId,
    token: Arc<()>,
    source: LocalSender<Message>,
    published: Cell<bool>,
}

impl ClosedTabWindow {
    pub(in crate::app) fn published(&self) {
        self.published.set(true);
        self.source.send(Message::ClosedTabWindowFinished(
            self.group,
            self.token.clone(),
            true,
        ));
    }
}

impl Drop for ClosedTabWindow {
    fn drop(&mut self) {
        if !self.published.get() {
            self.source.send(Message::ClosedTabWindowFinished(
                self.group,
                self.token.clone(),
                false,
            ));
        }
    }
}

#[derive(Clone)]
struct NewShell {
    source: Source,
    label: String,
    pane_name: Option<TabTitle>,
    profile: Option<String>,
    size: TerminalSize,
    pane_font_size: Option<f32>,
    read_only: bool,
    startup: Option<Box<SshStartup>>,
    // Only recently closed layouts retain a report. It belongs to this
    // exact captured launch recipe, never a later profile lookup.
    last_folder: Option<Directory>,
}

#[derive(Clone, Copy)]
enum Folders {
    Configured,
    Reported,
}

impl NewShell {
    fn folder_label(&self) -> String {
        use w11term::diagnostic_text::{approval_text, path_preview};
        let name = self
            .pane_name
            .as_ref()
            .map_or(self.label.as_str(), TabTitle::as_str);
        let path = self.last_folder.as_ref().map_or_else(
            || "No folder reported".to_owned(),
            |folder| path_preview(&folder.display(), 480),
        );
        format!("{} · {path}", approval_text(name))
    }

    fn append_search_fields(&self, fields: &mut Vec<(String, bool)>) {
        fields.extend(
            [
                Some(self.label.as_str()),
                self.pane_name.as_ref().map(TabTitle::as_str),
                self.profile.as_deref(),
            ]
            .into_iter()
            .flatten()
            .map(|name| (name.to_owned(), true)),
        );
        fields.push((source_label(&self.source), false));
        if let Some(folder) = &self.last_folder {
            fields.push((folder.display().into_owned(), false));
        }
    }

    fn capture(tab: &AppTab) -> Result<Self> {
        let live = eligible_pane(tab)?;
        let mut shell = Self::capture_shell(tab, live)?;
        shell.last_folder = current_folder(tab, live).ok();
        Ok(shell)
    }

    fn capture_shell(tab: &AppTab, live: &LiveTab) -> Result<Self> {
        let mut source = live.source.clone();
        if let Source::Ssh(ssh) = &mut source {
            ssh.player = live.session.player.read().unwrap().clone();
            ensure!(
                !ssh.player.rustmush,
                "This tab contains a RustMUSH player session"
            );
        }
        Ok(Self {
            source,
            profile: live.profile_name.clone(),
            label: tab.label.clone(),
            pane_name: live.pane_name.clone(),
            size: live.last_size.get().unwrap_or_default(),
            pane_font_size: live.pane_font_size.get(),
            read_only: live.read_only.get(),
            startup: live.startup.clone(),
            last_folder: None,
        })
    }

    fn prepare_reopen(&self, catalog: Option<&Profiles>, folders: Folders) -> Result<Self> {
        let mut shell = self.clone();
        let folder = match folders {
            Folders::Configured => None,
            Folders::Reported => Some(
                shell
                    .last_folder
                    .take()
                    .context("No folder recorded for this pane")?,
            ),
        };
        shell.prepare_in(catalog, folder)
    }

    fn prepare(self, catalog: Option<&Profiles>) -> Result<Self> {
        self.prepare_in(catalog, None)
    }

    fn prepare_in(mut self, catalog: Option<&Profiles>, folder: Option<Directory>) -> Result<Self> {
        // Check the captured profile before applying a per-launch override.
        // Only the final local working directory has to exist.
        self.profile =
            catalog.and_then(|c| matching_profile(c, self.profile.as_deref(), &self.source));
        if let Some(folder) = folder {
            match (&mut self.source, folder) {
                (Source::Ssh(options), Directory::Ssh(path)) => {
                    self.startup = Some(Box::new(SshStartup::new(options, path, String::new())?));
                }
                (Source::Local(shell), folder) => {
                    *shell = folder
                        .into_local_shell(shell)
                        .context("Incompatible local folder")?;
                }
                _ => bail!("The folder does not belong to this shell"),
            }
        }
        if let Source::Local(shell) = &self.source {
            shell
                .check_launch_paths()
                .with_context(|| format!("Cannot open {}", self.label))?;
        }
        self.label = self
            .profile
            .clone()
            .unwrap_or_else(|| source_label(&self.source));
        Ok(self)
    }

    fn launch(self, preferences: impl Into<PanePreferences> + Copy) -> AppTab {
        let mut tab = if let (Some(startup), Source::Ssh(options)) = (self.startup, &self.source) {
            // A directory-only recipe opens an interactive shell. Its directory
            // was bound to this endpoint when the user saved it in w11term.
            let session = Session::start_workspace_ssh(
                options.clone(),
                self.size,
                preferences,
                (*startup).clone(),
            );
            let mut tab = live_tab_for_session(self.label, self.source, session);
            if let Page::Terminal(live) = &mut tab.page {
                live.startup = Some(startup);
            }
            tab
        } else {
            live_tab_sized(self.label, self.source, self.size, preferences, None, None)
        }
        .with_profile(self.profile);
        if let Page::Terminal(live) = &mut tab.page {
            live.pane_name = self.pane_name;
            live.pane_font_size.set(self.pane_font_size);
            KeyboardBridge::set_read_only(&live.session.input, &live.read_only, self.read_only);
        }
        tab
    }
}

impl TerminalApp {
    fn closed_shells(&self, item: ClosedItem) -> Option<&[NewShell]> {
        match item {
            ClosedItem::Tab(group) => self
                .closed_tabs
                .iter()
                .find(|tab| tab.group == group && !tab.is_opening())
                .map(|tab| tab.layout.panes()),
            ClosedItem::Pane(id) => self
                .closed_panes
                .iter()
                .find(|pane| pane.id == id)
                .map(|pane| std::slice::from_ref(&pane.shell)),
        }
    }

    pub(in crate::app) fn closed_folders(&self, item: ClosedItem) -> Option<(Vec<String>, bool)> {
        let shells = self.closed_shells(item)?;
        Some((
            shells.iter().map(NewShell::folder_label).collect(),
            shells.iter().all(|shell| shell.last_folder.is_some()),
        ))
    }

    pub(in crate::app) fn reopen_in_folders(
        &mut self,
        item: ClosedItem,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.as_ref().and_then(|p| p.selected_closed_item()) != Some(item)
            || !self
                .closed_shells(item)
                .is_some_and(|shells| shells.iter().all(|shell| shell.last_folder.is_some()))
        {
            return;
        }
        self.close_picker(ctx);
        let result = match item {
            ClosedItem::Tab(group) => self.try_reopen_closed_tab(group, Folders::Reported, ctx),
            ClosedItem::Pane(id) => self.try_reopen_closed_pane(id, false, Folders::Reported, ctx),
        };
        self.window_error = result
            .err()
            .map(|error| format!("Couldn’t reopen in the last folder. {error:#}"));
    }

    pub(in crate::app) fn remember_closed_pane(&mut self, id: TabId) {
        if let Some(location) = self.tabs.closed_pane_location(id)
            && let Some(tab) = self.tabs.get(id)
            && let Ok(shell) = NewShell::capture(tab)
        {
            let tab = self.tabs.title_for(id).map_or_else(
                || {
                    let group = self.tabs.group_id(id);
                    self.tabs
                        .headers()
                        .iter()
                        .position(|header| group == Some(header.group_id()))
                        .map_or_else(String::new, |index| format!("Tab {}", index + 1))
                },
                |title| title.as_str().to_owned(),
            );
            remember_recent(
                &mut self.closed_panes,
                ClosedPane {
                    id,
                    tab,
                    location,
                    shell,
                },
            );
        }
    }

    pub(in crate::app) fn reopen_closed_pane(
        &mut self,
        id: TabId,
        new_tab: bool,
        context: &ComponentContext<Self>,
    ) {
        self.window_error = self
            .try_reopen_closed_pane(id, new_tab, Folders::Configured, context)
            .err()
            .map(|error| format!("Couldn’t reopen pane. {error:#}"));
    }

    fn try_reopen_closed_pane(
        &mut self,
        id: TabId,
        new_tab: bool,
        folders: Folders,
        context: &ComponentContext<Self>,
    ) -> Result<()> {
        let Some(index) = self.closed_panes.iter().position(|closed| closed.id == id) else {
            return Ok(());
        };
        let closed = &self.closed_panes[index];
        let catalog = self.store.catalog().ok();
        let shell = closed.shell.prepare_reopen(catalog.as_ref(), folders)?;
        let preferences = self.appearance.read().unwrap().pane_preferences();
        let pane = shell.launch(preferences);
        let reopened = if new_tab {
            self.tabs.insert(pane)
        } else {
            self.tabs.reopen_pane(&closed.location, pane)
        };
        self.closed_panes.remove(index);
        for earlier in &mut self.closed_panes {
            earlier.location.replace_sibling(id, reopened);
        }
        self.sync_selection(context);
        self.activate(context);
        Ok(())
    }

    pub(in crate::app) fn close_tab_with_history(
        &mut self,
        id: TabId,
        context: &ComponentContext<Self>,
    ) {
        let Some(group) = self.tabs.group_id(id) else {
            return;
        };
        if self.tabs.group_is_pinned(group) {
            return;
        }
        self.remember_closed_tab(group);
        self.close_tab(id, context);
    }

    pub(in crate::app) fn remember_closed_tab(&mut self, group: TabId) {
        let Ok(Some(layout)) = self.tabs.capture_group(group, NewShell::capture) else {
            return;
        };
        let Some(focused) = tab_title::switcher_leaf(&self.tabs.headers(), group) else {
            return;
        };
        let follow_titles = self
            .appearance
            .read()
            .unwrap()
            .interaction
            .application_tab_titles;
        let title = self.tab_label(focused, follow_titles).into_owned();
        let mut search_fields = Vec::new();
        for shell in layout.panes() {
            shell.append_search_fields(&mut search_fields);
        }
        remember_recent(
            &mut self.closed_tabs,
            ClosedTab {
                group,
                title,
                search_fields,
                layout,
                opening: None,
            },
        );
    }

    pub(in crate::app) fn reopen_closed_tab(
        &mut self,
        group: TabId,
        context: &ComponentContext<Self>,
    ) {
        self.window_error = self
            .try_reopen_closed_tab(group, Folders::Configured, context)
            .err()
            .map(|error| format!("Couldn’t reopen tab layout. {error:#}"));
    }

    fn try_reopen_closed_tab(
        &mut self,
        group: TabId,
        folders: Folders,
        context: &ComponentContext<Self>,
    ) -> Result<()> {
        let Some(index) = self
            .closed_tabs
            .iter()
            .position(|closed| closed.group == group && !closed.is_opening())
        else {
            return Ok(());
        };
        let catalog = self.store.catalog().ok();
        let preferences = self.appearance.read().unwrap().pane_preferences();
        let reopened = self.tabs.reopen_group_with_locations(
            &self.closed_tabs[index].layout,
            self.closed_panes.iter_mut().map(|pane| &mut pane.location),
            |recipe| recipe.prepare_reopen(catalog.as_ref(), folders),
            |shell| shell.launch(preferences),
        )?;
        self.closed_tabs.remove(index);
        for closed in &mut self.closed_tabs {
            closed.layout.replace_neighbor(group, reopened);
        }
        self.sync_selection(context);
        self.activate(context);
        Ok(())
    }

    pub(in crate::app) fn reopen_closed_tab_in_window(
        &mut self,
        group: TabId,
        context: &ComponentContext<Self>,
    ) {
        self.window_error = self
            .try_reopen_closed_tab_in_window(group, context)
            .err()
            .map(|error| format!("Couldn’t reopen tab layout in a new window. {error:#}"));
    }

    fn try_reopen_closed_tab_in_window(
        &mut self,
        group: TabId,
        context: &ComponentContext<Self>,
    ) -> Result<()> {
        let Some(index) = self
            .closed_tabs
            .iter()
            .position(|closed| closed.group == group && !closed.is_opening())
        else {
            return Ok(());
        };
        let catalog = self.store.catalog().ok();
        let layout = self.closed_tabs[index]
            .layout
            .try_map_panes(|shell| shell.clone().prepare(catalog.as_ref()))?;
        let token = Arc::new(());
        self.open_child_window(
            tab_windows::ChildLaunch::Tab {
                layout: Box::new(PreparedTabLayout(layout)),
                reopening: Some(Rc::new(ClosedTabWindow {
                    group,
                    token: token.clone(),
                    source: context.sender(),
                    published: Cell::new(false),
                })),
            },
            context,
        )?;
        self.closed_tabs[index].opening = Some(token);
        Ok(())
    }

    pub(in crate::app) fn finish_closed_tab_window(
        &mut self,
        group: TabId,
        token: &Arc<()>,
        opened: bool,
    ) {
        if let Some(index) = self.closed_tabs.iter().position(|closed| {
            closed.group == group
                && closed
                    .opening
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, token))
        }) {
            if opened {
                self.closed_tabs.remove(index);
            } else {
                self.closed_tabs[index].opening = None;
                self.window_error = Some("The new window could not be opened. The layout is still in Recently closed tabs.".into());
            }
            self.refresh_open_commands();
        }
    }

    pub(in crate::app) fn can_duplicate_tab_layout(
        &self,
        group: TabId,
        destination: DuplicateTabDestination,
    ) -> Result<()> {
        let layout = self
            .tabs
            .group_layout(group)
            .context("The original tab was closed")?;
        for id in layout.leaves() {
            let tab = self.tabs.get(id).context("The original pane was closed")?;
            let live = eligible_pane(tab)?;
            if let Source::Ssh(_) = &live.source
                && live.session.player.read().unwrap().rustmush
            {
                bail!("This tab contains a RustMUSH player session");
            }
            if matches!(destination, DuplicateTabDestination::CurrentFolders) {
                current_folder(tab, live)?;
            }
        }
        Ok(())
    }

    pub(in crate::app) fn duplicate_tab_layout(
        &mut self,
        group: TabId,
        destination: DuplicateTabDestination,
        context: &ComponentContext<Self>,
    ) -> Result<()> {
        self.can_duplicate_tab_layout(group, destination)?;
        // Only keep a profile association if the on-disk catalog still agrees.
        // A moved/deleted catalog cannot change a live pane's launch recipe.
        let catalog = self.store.catalog().ok();
        let prepare = |tab: &AppTab| {
            let live = eligible_pane(tab)?;
            let shell = NewShell::capture_shell(tab, live)?;
            if matches!(destination, DuplicateTabDestination::CurrentFolders) {
                let folder = current_folder(tab, live)?;
                shell.prepare_in(catalog.as_ref(), Some(folder))
            } else {
                shell.prepare(catalog.as_ref())
            }
        };
        match destination {
            DuplicateTabDestination::Tab | DuplicateTabDestination::CurrentFolders => {
                let preferences = self.appearance.read().unwrap().pane_preferences();
                self.tabs
                    .duplicate_group(group, prepare, |recipe| recipe.launch(preferences))?;
                self.sync_selection(context);
                self.activate(context);
            }
            DuplicateTabDestination::Window => {
                let layout = self
                    .tabs
                    .capture_group(group, prepare)?
                    .context("The original tab was closed")?;
                self.open_child_window(
                    tab_windows::ChildLaunch::Tab {
                        layout: Box::new(PreparedTabLayout(layout)),
                        reopening: None,
                    },
                    context,
                )?;
            }
        }
        Ok(())
    }

    pub(in crate::app) fn start_prepared_tab(
        &mut self,
        layout: &PreparedTabLayout,
        context: &ComponentContext<Self>,
    ) {
        // All launch paths were checked in the source before allocating the new window.
        let preferences = self.appearance.read().unwrap().pane_preferences();
        self.tabs
            .reopen_group(
                &layout.0,
                |recipe| Ok::<_, std::convert::Infallible>(recipe.clone()),
                |recipe| recipe.launch(preferences),
            )
            .unwrap_or_else(|never| match never {});
        self.sync_selection(context);
        self.activate(context);
    }
}

fn matching_profile(catalog: &Profiles, name: Option<&str>, source: &Source) -> Option<String> {
    let name = name?;
    let matches = match source {
        Source::Ssh(ssh) => catalog.profiles.get(name) == Some(ssh),
        Source::Local(shell) => catalog.local.get(name).is_some_and(|saved| {
            // A prior current-folder launch can already have changed the
            // working directory. Match all other shell settings exactly.
            saved == shell
                || shell.matches_wsl_profile(saved)
                || (shell.cwd.is_some()
                    && LocalOptions::supports_powershell_integration(
                        &shell.executable,
                        &shell.args,
                    )
                    && *shell
                        == LocalOptions {
                            cwd: shell.cwd.clone(),
                            ..saved.clone()
                        })
        }),
        _ => false,
    };
    matches.then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::clipboard::RemoteClipboardPolicy;

    fn ssh() -> SshOptions {
        serde_json::from_value(
            serde_json::json!({"user":"dev", "host":"build.example", "auth":"none"}),
        )
        .unwrap()
    }

    fn local(executable: &str, args: &[&str]) -> Source {
        Source::Local(LocalOptions {
            executable: executable.into(),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            cwd: None,
            powershell_integration: false,
            command_notifications: Default::default(),
            long_command_seconds: Default::default(),
            scrollback_lines: Default::default(),
            color_scheme: Default::default(),
            font_size: None,
            tab_color: Default::default(),
        })
    }

    #[test]
    fn closed_pane_includes_names_and_literal_ssh_address_in_search() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(());
        let id = tabs.split(left, (), Axis::Columns).unwrap();
        let pane = ClosedPane {
            id,
            tab: "Operations".into(),
            location: tabs.closed_pane_location(id).unwrap(),
            shell: NewShell {
                source: Source::Ssh(ssh()),
                profile: Some("Build host".into()),
                label: "Build host".into(),
                last_folder: Some(Directory::Ssh("/srv/Pilot's work".into())),
                pane_name: Some("Logs".to_owned().try_into().unwrap()),
                size: TerminalSize::default(),
                pane_font_size: None,
                read_only: false,
                startup: None,
            },
        };
        assert_eq!(pane.name(), "Logs");
        assert_eq!(pane.detail(), "Build host · Operations · Right");
        let fields = pane.search_fields();
        for name in ["Operations", "Build host", "Logs"] {
            assert!(fields.contains(&(name.into(), true)));
        }
        assert!(fields.contains(&("dev@build.example:22".into(), false)));
        assert!(fields.contains(&("/srv/Pilot's work".into(), false)));
        let configured = pane
            .shell
            .prepare_reopen(None, Folders::Configured)
            .unwrap();
        assert!(configured.startup.is_none());
        let reported = pane.shell.prepare_reopen(None, Folders::Reported).unwrap();
        assert_eq!(reported.startup.unwrap().directory, "/srv/Pilot's work");
        assert!(pane.shell.last_folder.is_some());
        let mut shell = pane.shell;
        assert_eq!(shell.folder_label(), "Logs · /srv/Pilot's work");
        shell.last_folder = Some(Directory::Local(r"C:\source".into()));
        assert_eq!(shell.folder_label(), r"Logs · C:\source");
        shell.last_folder = None;
        assert_eq!(shell.folder_label(), "Logs · No folder reported");
    }

    #[test]
    fn closed_history_discards_the_oldest_and_reopens_newest_first() {
        let mut history = VecDeque::new();
        for id in 1..=12 {
            remember_recent(&mut history, id);
        }
        assert_eq!(
            history.into_iter().rev().collect::<Vec<_>>(),
            (3..=12).rev().collect::<Vec<_>>()
        );
    }

    #[test]
    fn duplicate_accepts_ordinary_shells_and_refuses_startup_or_attachment_replay() {
        let standard = Source::Ssh(ssh());
        assert!(eligible(&standard, false, None).is_ok());
        let directory =
            SshStartup::new(&ssh(), "/srv/crew's project".into(), String::new()).unwrap();
        assert!(eligible(&standard, false, Some(&directory)).is_ok());
        let mut changed = ssh();
        changed.host = "different.test".into();
        assert!(eligible(&Source::Ssh(changed), false, Some(&directory)).is_err());
        let command = SshStartup::new(&ssh(), String::new(), "echo hello".into()).unwrap();
        assert!(
            eligible(&standard, true, None)
                .unwrap_err()
                .to_string()
                .contains("viewer")
        );
        assert!(
            eligible(&standard, false, Some(&command))
                .unwrap_err()
                .to_string()
                .contains("workspace startup")
        );
        let mut durable = ssh();
        durable.durable = true;
        assert!(
            eligible(&Source::Ssh(durable), false, None)
                .unwrap_err()
                .to_string()
                .contains("durable")
        );
        let mut game = ssh();
        game.player.rustmush = true;
        assert!(
            eligible(&Source::Ssh(game), false, None)
                .unwrap_err()
                .to_string()
                .contains("RustMUSH")
        );
        for source in [
            local("PowerShell.exe", &["-NoProfile"]),
            local("pwsh", &[]),
            local("cmd.exe", &[]),
            local("wsl.exe", &[]),
            local("wsl.exe", &["-d", "Build Linux", "--cd", "/work"]),
        ] {
            assert!(eligible(&source, false, None).is_ok(), "{source:?}");
        }
        for source in [
            Source::Demo,
            Source::Replay("last.vt".into()),
            local("cmd.exe", &["/c", "echo ran"]),
            local("pwsh.exe", &["-File", "job.ps1"]),
            local("maintenance.cmd", &[]),
            local("wsl.exe", &["--exec", "make"]),
            local(
                "wsl.exe",
                &["--distribution", "Build Linux", "--exec", "make"],
            ),
        ] {
            assert!(eligible(&source, false, None).is_err(), "{source:?}");
        }
    }

    #[test]
    fn duplicated_and_reopened_panes_keep_display_names_and_text_size() {
        let mut tabs = Tabs::default();
        let shell = local("powershell.exe", &["-NoProfile"]);
        let original = tabs.insert(live_tab(source_label(&shell), shell, false));
        let name: TabTitle = "Deploy 雪".to_owned().try_into().unwrap();
        let Page::Terminal(pane) = &mut tabs.get_mut(original).unwrap().page else {
            unreachable!()
        };
        pane.pane_name = Some(name.clone());
        pane.pane_font_size.set(Some(18.5));
        let group = tabs.group_id(original).unwrap();
        let closed_recipe = tabs
            .capture_group(group, NewShell::capture)
            .unwrap()
            .unwrap();
        tabs.duplicate_active_group(
            |tab| NewShell::capture(tab)?.prepare(None),
            |recipe| recipe.launch(RemoteClipboardPolicy::Disabled),
        )
        .unwrap();
        let duplicate = tabs.active_id().unwrap();
        assert_ne!(original, duplicate);
        let Page::Terminal(pane) = &mut tabs.get_mut(duplicate).unwrap().page else {
            unreachable!()
        };
        assert_eq!(pane.pane_name.take().as_ref(), Some(&name));
        assert_eq!(pane.pane_font_size.replace(None), Some(18.5));
        assert_eq!(tabs.get(original).unwrap().pane_name(), Some(&name));
        assert!(tabs.remove_group(original));
        tabs.reopen_group(
            &closed_recipe,
            |recipe| recipe.clone().prepare(None),
            |recipe| recipe.launch(RemoteClipboardPolicy::Disabled),
        )
        .unwrap();
        let reopened = tabs.active_id().unwrap();
        assert_ne!(reopened, original);
        assert_eq!(tabs.get(reopened).unwrap().pane_name(), Some(&name));
        let Some(Page::Terminal(pane)) = tabs.get(reopened).map(|tab| &tab.page) else {
            unreachable!()
        };
        assert_eq!(pane.pane_font_size.get(), Some(18.5));
        assert!(tabs.get(duplicate).unwrap().pane_name().is_none());
    }

    #[test]
    fn reopen_checks_the_current_directory_without_retargeting_a_saved_shell() {
        let mut catalog = Profiles::default();
        let mut changed = ssh();
        changed.host = "another.example".into();
        catalog.profiles.insert("test".into(), changed);
        let mut recipe = NewShell {
            source: Source::Ssh(ssh()),
            last_folder: None,
            profile: Some("test".into()),
            label: "test".into(),
            pane_name: Some("Deploy console".to_owned().try_into().unwrap()),
            size: TerminalSize::default(),
            pane_font_size: Some(18.5),
            read_only: true,
            startup: None,
        };
        assert!(
            recipe
                .prepare_reopen(Some(&catalog), Folders::Reported)
                .is_err()
        );
        let prepared = recipe.clone().prepare(Some(&catalog)).unwrap();
        assert!(prepared.profile.is_none());
        assert_eq!(prepared.pane_name, recipe.pane_name);
        assert_eq!(prepared.pane_font_size, recipe.pane_font_size);
        assert_eq!(prepared.label, source_label(&prepared.source));
        assert!(matches!(prepared.source, Source::Ssh(ref options) if options == &ssh()));
        assert!(prepared.read_only);

        let folder = tempfile::tempdir().unwrap();
        let Source::Local(mut shell) = local("powershell.exe", &[]) else {
            unreachable!()
        };
        shell.cwd = Some(folder.path().join("build"));
        recipe.source = Source::Local(shell);
        assert!(recipe.clone().prepare(None).is_err());
        std::fs::create_dir(folder.path().join("build")).unwrap();
        assert!(recipe.prepare(None).is_ok());
    }

    #[test]
    fn current_folders_override_configured_paths_only_for_the_fresh_shell() {
        let mut catalog = Profiles::default();
        let mut options = ssh();
        options.remote_starting_directory = "/configured".into();
        catalog.profiles.insert("build".into(), options.clone());
        let mut recipe = NewShell {
            source: Source::Ssh(options.clone()),
            last_folder: None,
            profile: Some("build".into()),
            label: "build".into(),
            pane_name: None,
            size: TerminalSize::default(),
            pane_font_size: None,
            read_only: false,
            startup: Some(Box::new(
                SshStartup::new(&options, "/previous".into(), String::new()).unwrap(),
            )),
        };
        let dir = "/srv/Dev's $(project) 雪";
        let copy = recipe
            .clone()
            .prepare_in(Some(&catalog), Some(Directory::Ssh(dir.into())))
            .unwrap();
        assert_eq!(copy.profile.as_deref(), Some("build"));
        let launch = copy.startup.unwrap();
        launch.check_target(&options).unwrap();
        assert_eq!(launch.directory, dir);
        assert!(!launch.has_command());
        assert!(!launch.exec_request().contains(dir));
        assert_eq!(recipe.startup.as_ref().unwrap().directory, "/previous");
        assert_eq!(
            catalog.profiles["build"].remote_starting_directory,
            "/configured"
        );
        assert!(
            recipe
                .clone()
                .prepare_in(None, Some(Directory::Ssh("relative".into())))
                .is_err()
        );
        assert!(
            recipe
                .clone()
                .prepare_in(None, Some(Directory::Wsl("/tmp".into())))
                .is_err()
        );

        let root = tempfile::tempdir().unwrap();
        let Source::Local(mut ps) = local("pwsh.exe", &["-NoProfile"]) else {
            unreachable!()
        };
        ps.cwd = Some(root.path().join("old"));
        catalog.local.insert("build".into(), ps.clone());
        recipe.source = Source::Local(ps.clone());
        recipe.startup = None;
        assert!(recipe.clone().prepare(Some(&catalog)).is_err());
        let cwd = root.path().to_path_buf();
        let copy = recipe
            .clone()
            .prepare_in(Some(&catalog), Some(Directory::Local(cwd.clone())))
            .unwrap();
        assert_eq!(copy.profile.as_deref(), Some("build"));
        assert_eq!(
            matching_profile(&catalog, Some("build"), &copy.source).as_deref(),
            Some("build")
        );
        catalog
            .local
            .get_mut("build")
            .unwrap()
            .args
            .push("-NoLogo".into());
        assert_eq!(
            matching_profile(&catalog, Some("build"), &copy.source),
            None
        );
        assert!(matches!(copy.source, Source::Local(shell) if shell.cwd.as_ref() == Some(&cwd)));
        assert_eq!(catalog.local["build"].cwd, ps.cwd);
        assert!(
            recipe
                .clone()
                .prepare_in(None, Some(Directory::Local(cwd.join("missing"))))
                .is_err()
        );

        recipe.source = local("wsl.exe", &["-d", "Ubuntu", "-u", "dev", "--cd", "/old"]);
        let copy = recipe
            .prepare_in(None, Some(Directory::Wsl(dir.into())))
            .unwrap();
        let Source::Local(wsl) = copy.source else {
            unreachable!()
        };
        assert_eq!(wsl.args, ["-d", "Ubuntu", "-u", "dev", "--cd", dir]);
    }

    #[test]
    fn duplicate_binds_profile_features_only_to_the_same_live_launch_options() {
        let mut catalog = Profiles::default();
        let original = Source::Ssh(ssh());
        catalog.profiles.insert("renamed".into(), ssh());
        assert_eq!(
            matching_profile(&catalog, Some("renamed"), &original).as_deref(),
            Some("renamed")
        );
        assert_eq!(matching_profile(&catalog, Some("deleted"), &original), None);
        catalog.profiles.get_mut("renamed").unwrap().host = "other.example".into();
        assert_eq!(matching_profile(&catalog, Some("renamed"), &original), None);
        let original = local("pwsh.exe", &["-NoProfile"]);
        let Source::Local(changed) = local("pwsh.exe", &["-File", "job.ps1"]) else {
            unreachable!()
        };
        catalog.local.insert("local".into(), changed);
        assert_eq!(matching_profile(&catalog, Some("local"), &original), None);
    }
}
