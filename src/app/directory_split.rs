use super::*;
mod project_folder;
use std::{
    borrow::Cow,
    path::PathBuf,
    time::{Duration, Instant},
};
use w11term::{
    control::SshShellDirectory, options::PlayerOptions, sftp::FilenameMatch, ssh::ConnectionShare,
    workspace::SshStartup,
};

pub(super) const OPEN_FILES_HERE: &str = "Open files here";
pub(super) const OPEN_EXPLORER: &str = "Open current folder in File Explorer";
pub(super) const SHARED_ACTIONS: [KeyAction; 3] = [
    KeyAction::NewTabOnSshConnection,
    KeyAction::SplitRightOnSshConnection,
    KeyAction::SplitBelowOnSshConnection,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SharedSshOrigin {
    pane: u64,
    generation: u64,
}

enum SshLaunch {
    // A request bound to a specific login must never fall back to a new one.
    OnConnection(Option<String>),
    InDirectory(String),
}

pub(super) fn shared_destination(shortcut: Shortcut) -> Option<Destination> {
    match shortcut {
        Shortcut::NewTabOnSshConnection => Some(Destination::Tab),
        Shortcut::SplitOnSshConnection(axis) => Some(Destination::Split(axis)),
        _ => None,
    }
}

pub(super) fn shared_message(destination: Destination, origin: Option<SharedSshOrigin>) -> Message {
    origin.map_or(Message::ControlIdle, |origin| {
        Message::OpenOnSshConnection(destination, origin)
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Directory {
    Ssh(String),
    Local(PathBuf),
    Wsl(String),
}

/// Enough context to interpret a live directory hint across windows without
/// copying credentials or storing a stale path in the window registry.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum DirectorySource {
    Ssh {
        user: String,
        host: String,
        port: u16,
    },
    Local,
    Wsl(String),
}

impl DirectorySource {
    pub(super) fn from_source(source: &Source) -> Option<Self> {
        match source {
            Source::Ssh(ssh) => Some(Self::Ssh {
                user: ssh.user.clone(),
                host: ssh.host.to_ascii_lowercase(),
                port: ssh.port,
            }),
            Source::Local(shell) => Some(
                shell
                    .wsl_distribution()
                    .map_or(Self::Local, |d| Self::Wsl(d.into())),
            ),
            _ => None,
        }
    }

    pub(super) fn decode(&self, report: &str) -> Option<Directory> {
        match self {
            Self::Ssh { host, .. } => {
                file_drawer::shell_directory(Some(report), host).map(Directory::Ssh)
            }
            Self::Local => reported_local_directory(Some(report)).map(Directory::Local),
            Self::Wsl(distribution) => {
                reported_wsl_directory(Some(report), distribution).map(Directory::Wsl)
            }
        }
    }
}

impl Directory {
    pub(super) fn into_local_shell(self, shell: &LocalOptions) -> Option<LocalOptions> {
        match self {
            Directory::Local(cwd) => Some(LocalOptions {
                cwd: Some(cwd),
                ..shell.clone()
            }),
            Directory::Wsl(cwd) => shell.wsl_in_directory(cwd),
            Directory::Ssh(_) => None,
        }
    }

    pub(super) fn reported(source: &Source, report: &str) -> Option<Self> {
        DirectorySource::from_source(source)?.decode(report)
    }

    pub(super) fn display(&self) -> Cow<'_, str> {
        match self {
            Self::Ssh(path) | Self::Wsl(path) => Cow::Borrowed(path),
            Self::Local(path) => path.to_string_lossy(),
        }
    }

    pub(super) fn explorer_location(&self, source: &Source) -> Option<explorer::Location> {
        let Source::Local(shell) = source else {
            return None;
        };
        match self {
            Self::Local(path) => Some(explorer::Location::Drive(path.clone())),
            Self::Wsl(path) if path.starts_with('/') => {
                explorer::Location::wsl(shell.wsl_distribution()?, path)
            }
            Self::Wsl(path) => Some(explorer::Location::Drive(PathBuf::from(path))),
            Self::Ssh(_) => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Origin {
    pane: u64,
    generation: u64,
    directory: Directory,
    drawer: Option<DrawerOrigin>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum DrawerOrigin {
    Listing(u64),
    Search(u64, FilenameMatch),
}

pub(super) struct PendingCopy {
    request: Arc<()>,
    leaf: TabId,
    origin: Origin,
    clipboard_sequence: u32,
    task: ComponentTask,
}

impl Origin {
    pub(super) fn open_folder_label(&self) -> &'static str {
        match self.directory {
            Directory::Ssh(_) => OPEN_FILES_HERE,
            Directory::Local(_) | Directory::Wsl(_) => OPEN_EXPLORER,
        }
    }

    pub(super) fn listing(pane: u64, generation: u64, directory: &str, revision: u64) -> Self {
        Self {
            pane,
            generation,
            directory: Directory::Ssh(directory.into()),
            drawer: Some(DrawerOrigin::Listing(revision)),
        }
    }

    pub(super) fn search(
        pane: u64,
        generation: u64,
        serial: u64,
        hit: &FilenameMatch,
    ) -> Option<Self> {
        let directory = w11term::profiles::bookmark_directory(&hit.parent)?;
        Some(Self {
            pane,
            generation,
            directory: Directory::Ssh(directory.into()),
            drawer: Some(DrawerOrigin::Search(serial, hit.clone())),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Destination {
    Tab,
    Split(Axis),
}

pub(super) fn destination(shortcut: Shortcut) -> Option<Destination> {
    match shortcut {
        Shortcut::NewTabInCurrentDirectory => Some(Destination::Tab),
        Shortcut::SplitRightInCurrentDirectory => Some(Destination::Split(Axis::Columns)),
        Shortcut::SplitBelowInCurrentDirectory => Some(Destination::Split(Axis::Rows)),
        _ => None,
    }
}

pub(super) fn message(destination: Destination, target: Option<&Origin>) -> Message {
    target.cloned().map_or(Message::ControlIdle, |origin| {
        Message::OpenInDirectory(destination, origin)
    })
}

pub(super) fn explorer_message(target: Option<&Origin>) -> Message {
    target
        .cloned()
        .map_or(Message::ControlIdle, Message::OpenExplorer)
}

pub(super) fn copy_message(target: Option<&Origin>) -> Message {
    target
        .cloned()
        .map_or(Message::ControlIdle, Message::CopyCurrentDirectory)
}

fn child_options(
    connection: &SshOptions,
    pane: &SshOptions,
    color_scheme: ColorScheme,
    player: PlayerOptions,
) -> SshOptions {
    // PTYs sharing a transport keep their own terminal and presentation settings.
    SshOptions {
        terminal_type: pane.terminal_type.clone(),
        command_notifications: pane.command_notifications,
        long_command_seconds: pane.long_command_seconds,
        scrollback_lines: pane.scrollback_lines,
        color_scheme,
        local_forwards: pane.local_forwards.clone(),
        dotfiles: pane.dotfiles.clone(),
        tool_bundle: pane.tool_bundle.clone(),
        group_prompt: pane.group_prompt.clone(),
        remote_starting_directory: pane.remote_starting_directory.clone(),
        player,
        ..connection.clone()
    }
}

// A shell opened to try reviewed startup changes must not reinstall the
// source profile's bundles. Copy the authenticated route and presentation
// explicitly so new profile automation stays opt-in.
pub(super) fn fresh_shell_options(
    connection: &SshOptions,
    pane: &SshOptions,
    color_scheme: ColorScheme,
    player: &PlayerOptions,
) -> SshOptions {
    SshOptions {
        host: connection.host.clone(),
        user: connection.user.clone(),
        port: connection.port,
        connect_timeout_seconds: connection.connect_timeout_seconds,
        keepalive: connection.keepalive,
        authentication: connection.authentication.clone(),
        agent_pipe: connection.agent_pipe.clone(),
        host_key: connection.host_key.clone(),
        host_key_alias: connection.host_key_alias.clone(),
        proxy_jump: connection.proxy_jump.clone(),
        terminal_type: pane.terminal_type.clone(),
        command_notifications: pane.command_notifications,
        long_command_seconds: pane.long_command_seconds,
        scrollback_lines: pane.scrollback_lines,
        color_scheme,
        font_size: pane.font_size,
        tab_color: pane.tab_color,
        local_forwards: Vec::new(),
        dotfiles: None,
        tool_bundle: None,
        group_prompt: None,
        remote_starting_directory: String::new(),
        durable: false,
        player: PlayerOptions {
            reconnect: false,
            mute: player.mute,
            bell: player.bell.clone(),
            alternate_scroll: player.alternate_scroll,
            ..Default::default()
        },
    }
}

fn local_directory(report: &str, computer: Option<&str>) -> Option<PathBuf> {
    // Reuse the SSH file-URI decoder for strict percent escapes and authority
    // matching. Build only a Windows drive-letter path, never a UNC/device path.
    let authority = file_authority(report)?;
    let host = if authority.is_empty() || authority.eq_ignore_ascii_case("localhost") {
        "localhost"
    } else {
        computer.filter(|name| !name.is_empty())?
    };
    let path = file_drawer::shell_directory(Some(report), host)?;
    let (drive, tail) = path.strip_prefix('/')?.split_once('/')?;
    if !matches!(drive.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic()) {
        return None;
    }
    let mut cwd = PathBuf::from(format!("{drive}\\"));
    if !tail.is_empty() {
        for name in tail.strip_suffix('/').unwrap_or(tail).split('/') {
            w11term::sftp::validate_download_name(name).ok()?;
            cwd.push(name);
        }
    }
    Some(cwd)
}

pub(super) fn reported_local_directory(report: Option<&str>) -> Option<PathBuf> {
    local_directory(report?, std::env::var("COMPUTERNAME").ok().as_deref())
}

fn file_authority(report: &str) -> Option<&str> {
    Some(report.split_once("://")?.1.split_once('/')?.0)
}

fn wsl_directory(report: &str, distribution: &str, computer: Option<&str>) -> Option<String> {
    let authority = file_authority(report)?;
    if authority.eq_ignore_ascii_case("wsl.localhost") || authority.eq_ignore_ascii_case("wsl$") {
        let path = file_drawer::shell_directory(Some(report), authority)?;
        let path = path.strip_prefix('/')?;
        let (reported_distribution, suffix) = path.split_once('/').unwrap_or((path, ""));
        if reported_distribution.eq_ignore_ascii_case(distribution) && !suffix.starts_with('/') {
            return Some(format!("/{suffix}"));
        }
        return None;
    }
    if let Some(windows) = local_directory(report, computer) {
        // WSL accepts an absolute Windows drive path as its --cd argument.
        return windows.into_os_string().into_string().ok();
    }
    let host = if authority.eq_ignore_ascii_case("localhost") {
        "localhost"
    } else {
        computer.unwrap_or_default()
    };
    let path = file_drawer::shell_directory(Some(report), host)?;
    // A malformed Windows drive report cannot fall back to a Linux path.
    let first = path.strip_prefix('/')?.split('/').next()?;
    if matches!(first.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()) {
        return None;
    }
    Some(path)
}

pub(super) fn reported_wsl_directory(report: Option<&str>, distribution: &str) -> Option<String> {
    wsl_directory(
        report?,
        distribution,
        std::env::var("COMPUTERNAME").ok().as_deref(),
    )
}

impl LiveTab {
    fn split_directory(&self) -> Option<Origin> {
        match self.source {
            Source::Local(_) => self.local_directory_split(),
            _ => self.ssh_directory_split().map(|(origin, _)| origin),
        }
    }

    pub(super) fn copyable_directory(&self) -> Option<Origin> {
        let frame = self.session.frames.load();
        frame.reported_directory.as_ref()?;
        if frame.prompt.is_some() || self.session.prompts.current().is_some() {
            return None;
        }
        self.split_directory()
    }

    fn shared_ssh_login(&self) -> Option<(SharedSshOrigin, ConnectionShare)> {
        let Source::Ssh(options) = &self.source else {
            return None;
        };
        if self.prompt_id.is_some()
            || self.session.prompts.current().is_some()
            || !self.session.is_direct_ssh_shell()
        {
            return None;
        }
        let generation = self.session.ssh_connection_generation()?;
        let connection = self.session.ssh_connection_at(generation)?;
        connection
            .matches(options, Some(&self.session.prompts))
            .then_some((
                SharedSshOrigin {
                    pane: self.session.pane_id,
                    generation,
                },
                connection,
            ))
    }

    fn ssh_directory_split(&self) -> Option<(Origin, ConnectionShare)> {
        if !self.session.is_direct_ssh_shell() {
            return None;
        }
        let frame = self.session.frames.load();
        let report = frame.reported_directory.as_deref()?;
        let generation = frame.connection_generation;
        let connection = self.session.ssh_connection_at(generation)?;
        let directory = file_drawer::shell_directory(Some(report), &connection.options().host)?;
        Some((
            Origin {
                pane: self.session.pane_id,
                generation,
                directory: Directory::Ssh(directory),
                drawer: None,
            },
            connection,
        ))
    }

    fn local_directory_split(&self) -> Option<Origin> {
        let Source::Local(_) = &self.source else {
            return None;
        };
        let frame = self.session.frames.load();
        if !self.can_report_split_directory(frame.connection_generation) {
            return None;
        }
        let report = frame.reported_directory.as_deref()?;
        let directory = Directory::reported(&self.source, report)?;
        Some(Origin {
            pane: self.session.pane_id,
            generation: frame.connection_generation,
            directory,
            drawer: None,
        })
    }

    pub(super) fn can_report_split_directory(&self, generation: u64) -> bool {
        match &self.source {
            Source::Local(shell) => {
                (LocalOptions::supports_powershell_integration(&shell.executable, &shell.args)
                    || shell.wsl_distribution().is_some())
                    && self.session.events.shell_generation() == Some(generation)
            }
            _ => self.session.ssh_connection_at(generation).is_some(),
        }
    }

    fn command_shell_directory(&self, link: w11term::events::CommandLink) -> Option<Directory> {
        let frame = self.session.frames.load();
        let entry = frame.command_for_link(link)?;
        self.shell_at_report(link.generation, entry.reported_directory.as_deref())
    }

    pub(super) fn shell_at_report(
        &self,
        generation: u64,
        report: Option<&str>,
    ) -> Option<Directory> {
        if self.session.frames.load().prompt.is_some()
            || self.prompt_id.is_some()
            || self.session.prompts.current().is_some()
        {
            return None;
        }
        let report = report?;
        match &self.source {
            Source::Ssh(_) => {
                let (origin, connection) = self.shared_ssh_login()?;
                if origin.generation != generation {
                    return None;
                }
                file_drawer::shell_directory(Some(report), &connection.options().host)
                    .map(Directory::Ssh)
            }
            Source::Local(_) if self.can_report_split_directory(generation) => {
                Directory::reported(&self.source, report)
            }
            _ => None,
        }
    }
}

impl TerminalApp {
    pub(super) fn shared_ssh_origin(&self) -> Option<SharedSshOrigin> {
        let Page::Terminal(tab) = &self.tabs.get(self.move_source()?)?.page else {
            return None;
        };
        tab.shared_ssh_login().map(|(origin, _)| origin)
    }

    pub(super) fn open_on_ssh_connection(
        &mut self,
        destination: Destination,
        target: SharedSshOrigin,
        directory: Option<String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(id) = self.move_source() else {
            return;
        };
        match self.shared_ssh_child(id, target, directory.map(SshShellDirectory::Path)) {
            Ok(child) => self.insert_child(id, child, destination, ctx),
            Err(error) => self.window_error = Some(error.to_string()),
        }
    }

    pub(super) fn open_sftp_picker_shell(
        &mut self,
        origin: clipboard_paste::Origin,
        source: &file_drawer::folder_picker::FolderSource,
        path: &str,
        destination: Destination,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        let id = self
            .move_source()
            .context("The source pane is unavailable.")?;
        use file_drawer::folder_picker::FolderSource;
        anyhow::ensure!(
            matches!(
                source,
                FolderSource::Bookmark(_) | FolderSource::Visited { .. }
            ),
            "Choose an SFTP folder."
        );
        self.check_sftp_picker_path(origin, source, path)?;
        let target = SharedSshOrigin {
            pane: origin.pane,
            generation: origin.connection,
        };
        let child =
            self.shared_ssh_child(id, target, Some(SshShellDirectory::Path(path.into())))?;
        self.close_picker(ctx);
        self.insert_child(id, child, destination, ctx);
        Ok(())
    }

    fn shared_ssh_child(
        &self,
        id: TabId,
        target: SharedSshOrigin,
        directory: Option<SshShellDirectory>,
    ) -> anyhow::Result<AppTab> {
        let Some(AppTab {
            label,
            page: Page::Terminal(tab),
        }) = self.tabs.get(id)
        else {
            anyhow::bail!("The source pane is closed.");
        };
        let (origin, connection) = tab
            .shared_ssh_login()
            .context("Choose a connected direct SSH shell with no pending prompts.")?;
        anyhow::ensure!(
            origin == target,
            "The SSH connection changed. Choose the action again."
        );
        let directory = match directory {
            None => None,
            Some(SshShellDirectory::Path(path)) => Some(path),
            Some(SshShellDirectory::Command(id)) => {
                let link = w11term::events::CommandLink {
                    generation: target.generation,
                    id: id.get(),
                };
                let Some(Directory::Ssh(path)) = tab.command_shell_directory(link) else {
                    anyhow::bail!(
                        "Command {id} is no longer retained or has no valid directory for this SSH host."
                    );
                };
                Some(path)
            }
            Some(SshShellDirectory::Current) => {
                let frame = tab.session.frames.load();
                anyhow::ensure!(
                    frame.connection_generation == target.generation,
                    "No directory report for this SSH connection yet."
                );
                Some(
                    file_drawer::shell_directory(
                        frame.reported_directory.as_deref(),
                        &connection.options().host,
                    )
                    .context(
                        "The source shell has not reported a valid directory for this SSH host.",
                    )?,
                )
            }
        };
        self.ssh_child(label, tab, connection, SshLaunch::OnConnection(directory))
            .context("Could not create the SSH shell.")
    }

    pub(super) fn open_fresh_ssh_shell(
        &mut self,
        target: command_reference::ToolPane,
        verify: Option<w11term::sftp::DotfileShell>,
        ctx: &ComponentContext<Self>,
    ) -> Result<(), String> {
        if self.incoming.is_some()
            || self.existing_destination_blocked()
            || !self.can_open_window_dialog()
        {
            return Err("Finish the current window action before opening a fresh shell.".into());
        }
        // The active tab can be the profile editor. Only use the reviewed pane.
        let changed = "The reviewed SSH connection changed. Review the startup files again.";
        let id = self.tab_for_pane(target.pane).ok_or(changed)?;
        let Page::Terminal(tab) = &self.tabs.get(id).ok_or(changed)?.page else {
            return Err(changed.into());
        };
        let Source::Ssh(pane) = &tab.source else {
            return Err(changed.into());
        };
        let (origin, connection) = tab.shared_ssh_login().ok_or(changed)?;
        let frame = tab.session.frames.load();
        if origin.pane != target.pane
            || origin.generation != target.generation
            || frame.connection_generation != target.generation
            || frame.prompt.is_some()
        {
            return Err(changed.into());
        }
        if tab.read_only.get() || tab.device_busy || tab.files.awaiting_native_result() {
            return Err("The reviewed SSH pane is read-only or busy.".into());
        }
        let options = fresh_shell_options(
            connection.options(),
            pane,
            tab.color_scheme,
            &tab.session.player.read().unwrap(),
        );
        let check =
            verify.map(|shell| shell_check::Watch::new(shell, connection.forwarding_identity().1));
        let session = Session::start_ssh_on_connection(
            options.clone(),
            frame.size,
            self.appearance.read().unwrap().pane_preferences(),
            connection,
        );
        // Leave the tab unbound so it cannot acquire the profile's folder grants.
        let source = Source::Ssh(options);
        let mut child = live_tab_for_session(source_label(&source), source, session);
        if let Page::Terminal(live) = &mut child.page {
            live.shell_check = check;
        }
        self.insert_tab(child, ctx);
        Ok(())
    }

    pub(super) fn control_open_ssh_shell(
        &mut self,
        pane: u64,
        generation: u64,
        directory: Option<SshShellDirectory>,
        axis: Option<Axis>,
        activate: bool,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<serde_json::Value> {
        let id = self
            .tab_for_pane(pane)
            .with_context(|| format!("unknown terminal pane {pane}"))?;
        let command = match &directory {
            Some(SshShellDirectory::Command(id)) => Some(*id),
            _ => None,
        };
        let child = self.shared_ssh_child(id, SharedSshOrigin { pane, generation }, directory)?;
        let directory = match &child.page {
            Page::Terminal(tab) => tab
                .startup
                .as_ref()
                .map(|startup| startup.directory.clone()),
            _ => None,
        };
        let new_pane = child.pane_id().expect("new terminal has a pane ID");
        let (tab_id, active) = match axis {
            Some(axis) => (
                self.insert_control_split(id, child, axis, activate, ctx)?,
                activate,
            ),
            None => self.insert_control_tab(child, activate, None, ctx),
        };
        let mut result = serde_json::json!({
            "source_pane": pane,
            "source_connection_generation": generation,
            "pane": new_pane,
            "tab_id": tab_id,
            "window_id": self.registry.window_id(),
            "axis": axis,
            "active": active,
        });
        if let Some(directory) = directory {
            result["directory"] = directory.into();
        }
        if let Some(id) = command {
            result["source_command_id"] = id.get().into();
        }
        Ok(result)
    }

    pub(super) fn directory_split_origin(&self) -> Option<Origin> {
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        tab.split_directory()
    }

    pub(super) fn ssh_folder_profile<'a>(
        &self,
        tab: &'a LiveTab,
        generation: u64,
    ) -> Option<&'a str> {
        let name = tab.profile_name.as_deref()?;
        let saved = self.catalog.profiles.get(name)?;
        let connection = tab.session.ssh_connection_at(generation)?;
        (!saved.durable
            && !saved.player.rustmush
            && connection.matches(saved, Some(&tab.session.prompts)))
        .then_some(name)
    }

    /// Only persist a folder that still belongs to the offered pane,
    /// connection, saved profile and (when applicable) SFTP listing.
    pub(super) fn profile_folder<'a, 'b>(
        &'a self,
        origin: &'b Origin,
    ) -> Option<(&'a str, &'b str)> {
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        let name = tab.profile_name.as_deref()?;
        let current = match origin.drawer {
            Some(DrawerOrigin::Listing(_))
                if self.drawer_shell_eligible(tab, origin.generation) =>
            {
                tab.files.shell_origin(tab.session.pane_id)?
            }
            Some(_) => return None,
            None => tab.copyable_directory()?,
        };
        if &current != origin {
            return None;
        }
        match (&tab.source, &origin.directory) {
            (Source::Ssh(_), Directory::Ssh(path)) => Some((
                self.ssh_folder_profile(tab, origin.generation)?,
                path.as_str(),
            )),
            (Source::Local(shell), Directory::Local(path)) => {
                let saved = self.catalog.local.get(name)?;
                (shell.executable == saved.executable && shell.args == saved.args)
                    .then_some((name, path.to_str()?))
            }
            (Source::Local(shell), Directory::Wsl(path)) => {
                let saved = self.catalog.local.get(name)?;
                (path.starts_with('/') && (shell == saved || shell.matches_wsl_profile(saved)))
                    .then_some((name, path.as_str()))
            }
            _ => None,
        }
    }

    fn folder_copy_draft(&self, origin: Origin) -> anyhow::Result<AppTab> {
        let (name, _) = self
            .profile_folder(&origin)
            .context("The active folder or profile changed.")?;
        let copy = self.catalog.copy_name(name);
        let changed = "The saved profile changed. Review it before making a copy.";
        // Keep the original snapshot intact. Saving the draft will check it again.
        match origin.directory {
            Directory::Ssh(path) => {
                let (_, base) = self.store.inspect_catalog(name)?;
                anyhow::ensure!(
                    self.catalog.profiles.get(name) == Some(&base.options),
                    changed
                );
                SshStartup::new(&base.options, path.clone(), String::new())?;
                Ok(AppTab::ssh_profile_copy(base, copy, Some(path)))
            }
            directory => {
                let base = self.store.inspect_local(name)?;
                anyhow::ensure!(self.catalog.local.get(name) == Some(&base.options), changed);
                let shell = directory
                    .into_local_shell(&base.options)
                    .context("The local shell changed.")?;
                Ok(AppTab::local_profile_copy(base, copy, &shell))
            }
        }
    }

    pub(super) fn duplicate_profile_in_folder(
        &mut self,
        origin: Origin,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.can_use_profile_catalog() {
            return;
        }
        match self.folder_copy_draft(origin) {
            Ok(tab) => {
                self.tabs.insert(tab);
                self.sync_selection(ctx);
                self.activate(ctx);
            }
            Err(error) => {
                self.window_error = Some(format!("Couldn’t duplicate profile. {error:#}"))
            }
        }
    }

    fn explorer_folder(&self, origin: &Origin) -> Option<explorer::Location> {
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        if tab.local_directory_split().as_ref()? != origin {
            return None;
        }
        origin.directory.explorer_location(&tab.source)
    }

    pub(super) fn can_open_explorer(&self, origin: Option<&Origin>) -> bool {
        origin
            .and_then(|origin| self.explorer_folder(origin))
            .is_some()
    }

    pub(super) fn open_explorer(&mut self, origin: Origin, ctx: &ComponentContext<Self>) {
        let Some(folder) = self.explorer_folder(&origin) else {
            return;
        };
        explorer::open_location(folder, ctx);
    }

    pub(super) fn cancel_directory_copy(&mut self) {
        if let Some(copy) = self.pending_directory_copy.take() {
            copy.task.cancel();
        }
    }

    pub(super) fn copy_current_directory(&mut self, origin: Origin, ctx: &ComponentContext<Self>) {
        if let Some(leaf) = self.tabs.active_id() {
            self.copy_listed_directory(leaf, origin, ctx);
        }
    }

    fn listed_directory_is_current(&self, leaf: TabId, origin: &Origin) -> bool {
        let Some(Page::Terminal(live)) = self.tabs.get(leaf).map(|tab| &tab.page) else {
            return false;
        };
        !self.clipboard.is_open() && live.copyable_directory().as_ref() == Some(origin)
    }

    pub(super) fn open_listed_directory(
        &mut self,
        leaf: TabId,
        origin: &Origin,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::Terminal(live)) = self.tabs.get(leaf).map(|tab| &tab.page) else {
            return;
        };
        if !self.can_open_window_dialog()
            || self.selection_pending
            || self.picker.is_some()
            || self.switcher.is_some()
            || self.incoming.is_some()
            || self.outgoing.is_some()
            || live.dialog_open()
            || live.copyable_directory().as_ref() != Some(origin)
        {
            return;
        }

        // Explorer is independent of the selected pane. Files belongs to the
        // reporting SSH pane, even if it is hidden behind a zoomed sibling.
        let Directory::Ssh(path) = &origin.directory else {
            if let Some(folder) = origin.directory.explorer_location(&live.source) {
                explorer::open_location(folder, ctx);
            }
            return;
        };
        if !live.files.can_reveal_path() {
            return;
        }
        if self.tabs.active_id() != Some(leaf) {
            if self.existing_destination_blocked() || !self.tabs.select(leaf) {
                return;
            }
            self.sync_selection(ctx);
            self.activate(ctx);
        }
        // Never let a missing or changed OSC 7 report fall back to the SFTP home.
        if self.tabs.active_id() == Some(leaf) && self.listed_directory_is_current(leaf, origin) {
            self.file_action(
                FileAction::Reveal(origin.pane, origin.generation, path.clone(), None),
                ctx,
            );
        }
    }

    pub(super) fn copy_listed_directory(
        &mut self,
        leaf: TabId,
        origin: Origin,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.listed_directory_is_current(leaf, &origin) {
            return;
        }
        self.cancel_directory_copy();
        let result = match &origin.directory {
            Directory::Ssh(path) => w11term::clipboard::write(path),
            Directory::Local(path) => w11term::clipboard::write(&path.to_string_lossy()),
            Directory::Wsl(path) if path.starts_with('/') => w11term::clipboard::write(path),
            Directory::Wsl(path) => {
                let Some(Page::Terminal(live)) = self.tabs.get(leaf).map(|tab| &tab.page) else {
                    return;
                };
                let Source::Local(shell) = &live.source else {
                    return;
                };
                let Some(distribution) = shell.wsl_distribution().map(str::to_owned) else {
                    return;
                };
                let executable = shell.executable.clone();
                let path = path.clone();
                let request = Arc::new(());
                let result_request = request.clone();
                let clipboard_sequence = w11term::clipboard::sequence();
                let task = ctx.spawn_background_with_rejection(
                    move |cancel| {
                        let result = wsl_path::translate(
                            &executable,
                            &distribution,
                            None,
                            wsl_path::Direction::ToLinux,
                            &path,
                            Instant::now() + Duration::from_secs(8),
                            || cancel.is_cancelled(),
                        );
                        Message::DirectoryCopyReady(
                            result_request,
                            result.map_err(|e| format!("{e:#}")),
                        )
                    },
                    Message::DirectoryCopyReady(
                        request.clone(),
                        Err("The WSL translation could not start.".into()),
                    ),
                );
                self.pending_directory_copy = Some(PendingCopy {
                    request,
                    leaf,
                    origin,
                    clipboard_sequence,
                    task,
                });
                return;
            }
        };
        self.directory_copy_result(result);
    }

    pub(super) fn finish_directory_copy(
        &mut self,
        request: Arc<()>,
        result: Result<String, String>,
    ) {
        if !self
            .pending_directory_copy
            .as_ref()
            .is_some_and(|copy| Arc::ptr_eq(&copy.request, &request))
        {
            return;
        }
        let copy = self.pending_directory_copy.take().unwrap();
        if !self.listed_directory_is_current(copy.leaf, &copy.origin) {
            return;
        }
        self.directory_copy_result(result.map_err(anyhow::Error::msg).and_then(|path| {
            w11term::clipboard::write_if_sequence(&path, copy.clipboard_sequence)
        }));
    }

    fn directory_copy_result(&mut self, result: anyhow::Result<()>) {
        if let Err(error) = result {
            self.window_error = Some(format!("Couldn’t copy the current directory. {error:#}"));
        }
    }

    pub(super) fn open_in_directory(
        &mut self,
        destination: Destination,
        target: Origin,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(child) = self.directory_child(id, target) else {
            return;
        };
        self.insert_child(id, child, destination, ctx);
    }

    fn insert_child(
        &mut self,
        id: TabId,
        child: AppTab,
        destination: Destination,
        ctx: &ComponentContext<Self>,
    ) {
        match destination {
            Destination::Tab => self.insert_tab(child, ctx),
            Destination::Split(axis) => {
                let _ = self.insert_split(id, child, axis, ctx);
            }
        }
    }

    fn directory_child(&self, id: TabId, target: Origin) -> Option<AppTab> {
        let AppTab {
            label,
            page: Page::Terminal(tab),
        } = self.tabs.get(id)?
        else {
            return None;
        };
        if matches!(tab.source, Source::Local(_)) {
            if tab.local_directory_split().as_ref() != Some(&target) {
                return None;
            }
            return self.local_directory_child(label, tab, target.directory);
        }
        let resolved = if let Some(origin) = &target.drawer {
            if !self.drawer_shell_eligible(tab, target.generation) {
                return None;
            }
            let pane = tab.session.pane_id;
            let current = match origin {
                DrawerOrigin::Listing(_) => tab.files.shell_origin(pane),
                DrawerOrigin::Search(serial, hit) => {
                    tab.files.search_shell_origin(pane, *serial, hit)
                }
            };
            current.zip(tab.session.ssh_connection_at(target.generation))
        } else {
            tab.ssh_directory_split()
        };
        let (current, connection) = resolved.filter(|(current, _)| *current == target)?;
        let Directory::Ssh(directory) = current.directory else {
            return None;
        };
        self.ssh_child(label, tab, connection, SshLaunch::InDirectory(directory))
    }

    fn local_directory_child(
        &self,
        label: &str,
        tab: &LiveTab,
        directory: Directory,
    ) -> Option<AppTab> {
        let Source::Local(shell) = &tab.source else {
            return None;
        };
        let mut shell = directory.into_local_shell(shell)?;
        shell.color_scheme = tab.color_scheme;
        // Keep the new directory out of the saved profile.
        Some(
            live_tab(
                label.to_owned(),
                Source::Local(shell),
                self.appearance.read().unwrap().pane_preferences(),
            )
            .with_profile(tab.profile_name.clone()),
        )
    }

    pub(super) fn command_shell_target(
        &self,
        pane: u64,
        link: w11term::events::CommandLink,
    ) -> Option<(TabId, Directory)> {
        let id = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(id)?.page else {
            return None;
        };
        Some((id, live.command_shell_directory(link)?))
    }

    pub(super) fn open_command_shell(
        &mut self,
        pane: u64,
        link: w11term::events::CommandLink,
        destination: Destination,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        // Resolve the command again at click time. The source pane need
        // not be active, and its *current* directory may be unrelated.
        let target = self
            .command_shell_target(pane, link)
            .context("The command directory or original shell is no longer available.")?;
        self.launch_command_shell(pane, link.generation, target, destination, ctx)
    }

    pub(super) fn launch_command_shell(
        &mut self,
        pane: u64,
        generation: u64,
        (id, directory): (TabId, Directory),
        destination: Destination,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        let child = match directory {
            Directory::Ssh(path) => self.shared_ssh_child(
                id,
                SharedSshOrigin { pane, generation },
                Some(SshShellDirectory::Path(path)),
            )?,
            directory => {
                let Some(AppTab {
                    label,
                    page: Page::Terminal(tab),
                }) = self.tabs.get(id)
                else {
                    anyhow::bail!("The source pane is closed.");
                };
                self.local_directory_child(label, tab, directory)
                    .context("Could not open a local shell in this directory.")?
            }
        };
        self.insert_child(id, child, destination, ctx);
        Ok(())
    }

    fn ssh_child(
        &self,
        label: &str,
        tab: &LiveTab,
        connection: ConnectionShare,
        launch: SshLaunch,
    ) -> Option<AppTab> {
        let Source::Ssh(pane) = &tab.source else {
            return None;
        };
        let options = child_options(
            connection.options(),
            pane,
            tab.color_scheme,
            tab.session.player.read().unwrap().clone(),
        );
        // A profile may have been edited to point elsewhere since this login.
        // Keep its name for workspace restore only if it still identifies this connection.
        let profile = tab
            .profile_name
            .as_ref()
            .filter(|name| {
                matches!(self.catalog.source(name), Some(Source::Ssh(ssh))
                if !ssh.durable && connection.matches(&ssh, Some(&tab.session.prompts)))
            })
            .cloned();
        let preferences = self.appearance.read().unwrap().pane_preferences();
        let required = matches!(launch, SshLaunch::OnConnection(_));
        let (session, startup) = if let SshLaunch::InDirectory(directory)
        | SshLaunch::OnConnection(Some(directory)) = launch
        {
            let startup = SshStartup::new(&options, directory, String::new()).ok()?;
            let session = if required {
                Session::start_ssh_on_connection_with_startup(
                    options.clone(),
                    tab.session.frames.load().size,
                    preferences,
                    startup.clone(),
                    connection,
                )
            } else {
                Session::start_ssh_with_startup(
                    options.clone(),
                    TerminalSize::default(),
                    preferences,
                    startup.clone(),
                    Some(connection),
                )
            };
            (session, Some(Box::new(startup)))
        } else {
            let session = Session::start_ssh_on_connection(
                options.clone(),
                tab.session.frames.load().size,
                preferences,
                connection,
            );
            (session, None)
        };
        let source = Source::Ssh(options);
        let label = if tab.profile_name.is_some() && profile.is_none() {
            source_label(&source)
        } else {
            label.to_owned()
        };
        let mut child = live_tab_for_session(label, source, session).with_profile(profile);
        if let Page::Terminal(live) = &mut child.page {
            live.startup = startup;
        }
        Some(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_actions_preserve_the_offered_login_and_require_a_live_origin() {
        let origin = SharedSshOrigin {
            pane: 5,
            generation: 9,
        };
        for (action, expected) in [
            (KeyAction::NewTabOnSshConnection, Destination::Tab),
            (
                KeyAction::SplitRightOnSshConnection,
                Destination::Split(Axis::Columns),
            ),
            (
                KeyAction::SplitBelowOnSshConnection,
                Destination::Split(Axis::Rows),
            ),
        ] {
            let label = format!("{}    F8", action.binding().label);
            let Message::Shortcut(shortcut) = tab_menu_message(label) else {
                panic!("missing shortcut for {action:?}");
            };
            assert_eq!(shortcut, Shortcut::from(action));
            let destination = shared_destination(shortcut).unwrap();
            assert!(matches!(shared_message(destination, Some(origin)),
                Message::OpenOnSshConnection(place, target) if place == expected && target == origin));
            assert!(matches!(
                shared_message(destination, None),
                Message::ControlIdle
            ));
        }
        assert_eq!(shared_destination(Shortcut::NewTabInCurrentDirectory), None);
    }

    #[test]
    fn bash_directory_reports_preserve_encoded_paths_and_clear_an_invalid_location() {
        let (writer, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), writer);
        term.advance_bytes(
            b"\x1b]7;file:///home/tree%20%23100%25%20%5Bpilot%5D%20%27%20%E9%9B%AA\x07",
        );
        let report = term.reported_current_dir().map(AsRef::as_ref);
        assert_eq!(
            file_drawer::shell_directory(report, "node.example").as_deref(),
            Some("/home/tree #100% [pilot] ' 雪")
        );
        term.advance_bytes(b"\x1b]7;file://\x07");
        let report = term.reported_current_dir().map(AsRef::as_ref);
        assert!(file_drawer::shell_directory(report, "node.example").is_none());
    }

    #[test]
    fn local_file_reports_decode_drive_paths_without_filesystem_probes() {
        for (uri, expected) in [
            ("file:///C:/", r"C:\"),
            (
                "file://localhost/C:/work%20dir/100%25%20%23%20%E6%96%87/",
                r"C:\work dir\100% # 文",
            ),
            ("FiLe://DEsK/z:/checkout", r"z:\checkout"),
            ("file:///Z:/literal%252F", r"Z:\literal%2F"),
        ] {
            assert_eq!(
                local_directory(uri, Some("desk")),
                Some(expected.into()),
                "{uri}"
            );
        }
        for invalid in [
            "",
            "file:///C:",
            "file:///C:relative",
            "file://alien/C:/dir",
            "file://host@desk/C:/dir",
            "file://desk:80/C:/dir",
            "file://./C:/dir",
            "file:////server/share",
            "file:////?/C:/a",
            "file:///C:/../a",
            "file:///C:/a//b",
            "file:///C:/a/%2e%2e/b",
            "file:///C:/a%5Cb",
            "file:///C:/a%2Fb",
            "file:///C:/dir?query",
            "file:///C:/dir#fragment",
            "file:///C:/%zz",
            "file:///C:/a:%24DATA",
            "file:///C:/NUL.txt",
            "file:///C:/foo%00bar",
            "file:///C:/%fe",
            "file:///C:/ends.",
            "file:///Env:/path",
        ] {
            assert!(
                local_directory(invalid, Some("desk")).is_none(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn wsl_project_copies_replace_only_the_linux_directory() {
        let shell: LocalOptions = serde_json::from_value(serde_json::json!({
            "executable": "wsl.exe",
            "args": ["-d", "Ubuntu", "--cd", "/old", "-u", "dev"],
            "cwd": "C:\\keep"
        }))
        .unwrap();
        let copy = Directory::Wsl("/home/dev/Pilot's work".into())
            .into_local_shell(&shell)
            .unwrap();
        assert_eq!(
            copy.args,
            [
                "-d",
                "Ubuntu",
                "--cd",
                "/home/dev/Pilot's work",
                "-u",
                "dev"
            ]
        );
        assert_eq!(copy.cwd, shell.cwd);
        assert_eq!(shell.args[3], "/old");
    }

    #[test]
    fn wsl_reports_resolve_only_local_paths_or_the_selected_distribution() {
        for (uri, expected) in [
            ("file:///", "/"),
            (
                "file://desk/home/dev/100%25%20%23%20%E9%9B%AA",
                "/home/dev/100% # 雪",
            ),
            ("file://localhost/mnt/c/work%20tree", "/mnt/c/work tree"),
            ("file://wsl.localhost/qa%20LINUX/home/dev/", "/home/dev/"),
            ("file://wsl$/QA%20Linux", "/"),
            ("file:///C:/work%20tree", r"C:\work tree"),
        ] {
            assert_eq!(
                wsl_directory(uri, "QA Linux", Some("desk")).as_deref(),
                Some(expected),
                "{uri}"
            );
        }
        for uri in [
            "file://host.example/home/dev",
            "file://wsl.localhost/Ubuntu/home/dev",
            "file://wsl.localhost/QA%20Linux//another/share",
            "file://wsl.localhost/QA%20Linux/home/%2e%2e/another",
            "file://wsl.localhost/QA%20Linux%2Fother/home",
            "file:////server/share",
            "file:///C:/bad%2Fchild",
            "file:///C:/NUL.txt",
        ] {
            assert!(
                wsl_directory(uri, "QA Linux", Some("desk")).is_none(),
                "{uri}"
            );
        }
    }

    #[test]
    fn child_inherits_the_originating_ptys_settings_on_a_shared_transport() {
        let connection: SshOptions = serde_json::from_value(serde_json::json!({
            "host":"example.test", "user":"login", "auth":"identity", "identity":"active-key"
        }))
        .unwrap();
        let pane: SshOptions = serde_json::from_value(serde_json::json!({
            "host":"example.test", "user":"login", "auth":"password",
            "terminal_type":"xterm-sixel", "scrollback_lines":18, "color_scheme":"one-half-dark",
            "local_forwards":[{"local_port":8080, "remote_port":8000}]
        }))
        .unwrap();
        let player = PlayerOptions {
            mute: true,
            ..Default::default()
        };
        let child = child_options(
            &connection,
            &pane,
            ColorScheme::OneHalfLight,
            player.clone(),
        );
        assert_eq!(child.authentication, connection.authentication);
        assert_eq!(child.terminal_type, pane.terminal_type);
        assert_eq!(child.scrollback_lines, pane.scrollback_lines);
        assert_eq!(child.color_scheme, ColorScheme::OneHalfLight);
        assert_eq!(child.local_forwards, pane.local_forwards);
        assert_eq!(child.player, player);
    }

    #[test]
    fn fresh_shell_keeps_the_login_and_terminal_without_profile_setup() {
        let connection: SshOptions = serde_json::from_value(serde_json::json!({
            "host":"example.test", "user":"login", "port":2222,
            "auth":"identity", "identity":"active-key", "host_key_alias":"alias.test",
            "remote_starting_directory":"/srv/old", "group_prompt":"old> ",
            "local_forwards":[{"local_port":8080, "remote_port":8000, "start_on_connect":true}],
            "dotfiles":{
                "bundle":"old.json", "shell":"bash", "home":"/home/login",
                "host":"example.test", "user":"login", "port":2222, "fingerprint":"old"
            },
            "tool_bundle":{
                "bundle":"tools.json", "name":"tools", "bin_directory":".local/bin",
                "home":"/home/login", "host":"example.test", "user":"login",
                "port":2222, "fingerprint":"old"
            },
            "player":{"game_mode":true, "sync_assets":true, "device_key":"device"}
        }))
        .unwrap();
        let mut pane = connection.clone();
        pane.terminal_type = String::from("xterm-sixel").try_into().unwrap();
        pane.player.mute = true;
        let child =
            fresh_shell_options(&connection, &pane, ColorScheme::OneHalfLight, &pane.player);
        assert_eq!(child.authentication, connection.authentication);
        assert_eq!(child.host_key_alias, connection.host_key_alias);
        assert_eq!(child.port, connection.port);
        assert_eq!(child.terminal_type, pane.terminal_type);
        assert_eq!(child.color_scheme, ColorScheme::OneHalfLight);
        assert!(child.player.mute);
        assert!(child.profile_startup().unwrap().is_none());
        assert!(child.dotfiles.is_none() && child.tool_bundle.is_none());
        assert!(child.local_forwards.is_empty() && child.group_prompt.is_none());
        assert!(!child.durable && !child.player.reconnect && !child.player.rustmush);
        assert!(!child.player.sync_assets_enabled() && child.player.device_key.is_none());
    }

    #[test]
    fn search_split_keeps_the_containing_directory_and_exact_match() {
        let hit = FilenameMatch {
            parent: "/Pilot's Work/deeper".into(),
            name: "child-witness.txt".into(),
            kind: None,
            mtime: None,
            size: None,
            content_match: None,
        };
        let origin = Origin::search(14, 3, 8, &hit).unwrap();
        assert_eq!(origin.pane, 14);
        assert_eq!(origin.generation, 3);
        assert_eq!(origin.directory, Directory::Ssh(hit.parent.clone()));
        assert_eq!(origin.drawer, Some(DrawerOrigin::Search(8, hit.clone())));
        assert_ne!(Some(origin), Origin::search(14, 4, 8, &hit));
        let invalid = FilenameMatch {
            parent: "/reports/../private".into(),
            ..hit
        };
        assert!(Origin::search(14, 3, 8, &invalid).is_none());
    }

    #[test]
    fn queued_directory_actions_keep_the_parent_and_the_directory_that_was_offered() {
        let origin = Origin {
            pane: 14,
            generation: 3,
            directory: Directory::Ssh("/srv/client v2".into()),
            drawer: None,
        };
        assert_eq!(origin.open_folder_label(), OPEN_FILES_HERE);
        for directory in [
            Directory::Wsl("/srv".into()),
            Directory::Local(r"C:\Projects".into()),
        ] {
            assert_eq!(
                Origin {
                    directory,
                    ..origin.clone()
                }
                .open_folder_label(),
                OPEN_EXPLORER
            );
        }
        for (label, expected) in [
            ("New tab in current directory    F9", Destination::Tab),
            (
                "Split right in current directory    F7",
                Destination::Split(Axis::Columns),
            ),
            (
                "Split below in current directory",
                Destination::Split(Axis::Rows),
            ),
        ] {
            let Message::Shortcut(key) = tab_menu_message(label.into()) else {
                panic!("unrecognized directory action")
            };
            let direction = destination(key).unwrap();
            assert_eq!(direction, expected);
            assert!(matches!(message(direction, None), Message::ControlIdle));
            assert!(
                matches!(message(direction, Some(&origin)), Message::OpenInDirectory(a, target) if a == expected && target == origin)
            );
        }
    }
}
