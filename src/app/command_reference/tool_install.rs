use super::*;
use crate::app::profile_tools::{ConnectedReview, ReviewedBundle};
use crate::app::tool_download;
use serde::Deserialize;
use std::path::PathBuf;
use w11term::sftp::{
    UtilityArchitecture, UtilityBundle, UtilityDownload, builtin_tool_bundle, builtin_tool_names,
    fetch_tool_bundle_with_progress,
};

mod download;
mod history;
mod path_repair;

pub enum Action {
    Open(ToolPane, Option<String>),
    Browse,
    Picked(Arc<()>, Result<Option<PathBuf>, String>),
    Preview,
    Download(Arc<()>),
    CancelDownload(Arc<()>),
    Previewed(Arc<()>, Result<Box<Review>, String>),
    Apply(Arc<()>),
    Applied(Arc<()>, Result<Installation, String>),
    FreshShell(Arc<()>),
    History(history::Action),
    Path(path_repair::Action),
    Close,
}

#[derive(Deserialize)]
pub struct Review {
    #[serde(skip)]
    ticket: Arc<()>,
    #[serde(skip)]
    manifest_sha256: Option<String>,
    // Constructed from the local manifest bytes, never from the SSH reply.
    #[serde(skip)]
    sync_review: Option<Arc<ReviewedBundle>>,
    bundle: String,
    bundle_sha256: Option<String>,
    host: Host,
    bin_directory: String,
    path_status: String,
    ready: bool,
    review: Option<String>,
    tools: Vec<Tool>,
    current: Current,
    bin_directory_plan: Directory,
    managed_directory_plan: Directory,
    bin_matches_active: bool,
    supports_atomic_replace: bool,
    #[serde(default)]
    automatic_sync_paused: bool,
    #[serde(default)]
    repairs: Vec<ReviewedRepair>,
}

#[derive(Deserialize)]
struct ReviewedRepair {
    pin: RepairPin,
    reason: String,
}

#[derive(Deserialize)]
struct RepairPin {
    name: String,
    sha256: String,
}

#[derive(Deserialize)]
struct Host {
    architecture: UtilityArchitecture,
    home: String,
}

#[derive(Deserialize)]
struct Current {
    conflict: bool,
    version: Option<String>,
}

#[derive(Deserialize)]
struct Directory {
    blocked_at: Option<String>,
}

#[derive(Deserialize)]
struct Tool {
    name: String,
    destination: String,
    launcher: String,
    earlier_executable: Option<String>,
    selected_build: Option<usize>,
    builds: Vec<Build>,
    retained: Option<Retained>,
}

#[derive(Deserialize)]
struct Build {
    architecture: UtilityArchitecture,
    status: String,
    release: Option<String>,
    sha256: String,
    download: Option<UtilityDownload>,
    #[serde(default)]
    download_needed: bool,
    reason: Option<String>,
}

#[derive(Deserialize)]
struct Retained {
    sha256: String,
}

#[derive(Deserialize)]
pub struct Installation {
    bundle: String,
    bundle_sha256: String,
    changed: bool,
    launchers_created: usize,
    #[serde(default)]
    automatic_sync_paused: bool,
    #[serde(default)]
    repaired_tools: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Browse,
    Preview,
    Download,
    Apply,
    PathReview,
    PathApply,
}

impl Work {
    fn writing(self) -> bool {
        matches!(self, Self::Apply | Self::PathApply)
    }
}

#[derive(Clone)]
enum BundleSource {
    Manifest(Option<PathBuf>),
    BuiltIn(String),
}

impl BundleSource {
    fn command(&self) -> Option<&str> {
        match self {
            Self::BuiltIn(name) => Some(name),
            Self::Manifest(_) => None,
        }
    }
}

pub(super) struct Installer {
    target: ToolPane,
    draft: Option<Arc<ConnectedReview>>,
    account: String,
    profile: Option<String>,
    source: BundleSource,
    review: Option<Box<Review>>,
    pending: Option<(Arc<()>, Work)>,
    transfer: Option<tool_download::Running>,
    status: Option<String>,
    history: Option<history::Panel>,
    path_review: Option<Box<path_repair::Review>>,
    path_setup: Option<path_repair::Setup>,
    fresh_shell: Option<Arc<()>>,
}

fn message(action: Action) -> Message {
    Message::CommandReference(super::Action::ToolInstall(action))
}

impl Installer {
    pub(super) fn cancel_download(&mut self, ticket: Option<&Arc<()>>) {
        if self
            .pending
            .take_if(|(current, kind)| {
                *kind == Work::Download
                    && ticket.is_none_or(|clicked| Arc::ptr_eq(clicked, current))
            })
            .is_none()
        {
            return;
        }
        if let Some(transfer) = self.transfer.take() {
            transfer.cancel();
        }
        self.status = Some("Download cancelled. Verified builds stay in the Windows cache.".into());
    }

    pub(super) fn draft_target(&self) -> Option<(ToolPane, &ConnectedReview)> {
        Some((self.target, self.draft.as_deref()?))
    }

    pub(super) fn can_refresh(&self, id: TabId, target: ToolPane) -> bool {
        self.pending.is_none()
            && !self.path_setup.as_ref().is_some_and(|setup| setup.open)
            && self.target == target
            && self.draft.as_ref().is_some_and(|draft| draft.id == id)
    }

    pub(super) fn can_return_to_profile(&self) -> bool {
        self.draft.is_some()
            && !self
                .pending
                .as_ref()
                .is_some_and(|(_, work)| work.writing())
    }

    pub(super) fn back_message(&self) -> Option<Message> {
        if self.path_setup.as_ref().is_some_and(|setup| setup.open) {
            return self
                .pending
                .is_none()
                .then(|| message(Action::Path(path_repair::Action::Back)));
        }
        self.can_return_to_profile().then(|| message(Action::Close))
    }

    fn begin(&mut self, work: Work) -> Arc<()> {
        if matches!(
            work,
            Work::Browse | Work::Preview | Work::Download | Work::Apply
        ) {
            self.fresh_shell = None;
        }
        let ticket = Arc::new(());
        self.pending = Some((ticket.clone(), work));
        self.status = None;
        ticket
    }

    fn finish(&mut self, ticket: &Arc<()>, work: Work) -> bool {
        self.pending
            .take_if(|(pending, kind)| *kind == work && Arc::ptr_eq(pending, ticket))
            .is_some()
    }

    pub(super) fn view(
        &self,
        active: Option<ToolPane>,
        tool_sync: Option<&ToolBundleSyncReport>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if let Some(history) = &self.history {
            return history.view(
                &self.account,
                self.profile.is_some(),
                active == Some(self.target),
                ctx,
            );
        }
        if let Some(setup) = self.path_setup.as_ref().filter(|setup| setup.open) {
            return setup.view(self, active == Some(self.target), ctx);
        }
        let available = active == Some(self.target) && self.pending.is_none();
        let command = self.source.command();
        let applying = self
            .pending
            .as_ref()
            .is_some_and(|(_, kind)| kind.writing());
        let button = |label: &str, enabled, action: fn() -> Action| {
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| message(action())))
                .content(label)
        };
        let mut fields = vec![
            KeyedView::new(
                "heading",
                TextBlock::new()
                    .text(command.map_or_else(
                        || "Install SSH tools".into(),
                        |name| format!("Install {name}"),
                    ))
                    .font_size(18.0),
            ),
            KeyedView::new(
                "account",
                TextBlock::new()
                    .text(&self.account)
                    .text_wrapping(TextWrapping::Wrap),
            ),
        ];
        if self.draft.is_some() {
            fields.push(KeyedView::new(
                "one-time",
                TextBlock::new()
                    .text("Install once on this account. This can replace the active release. Your profile, login sync settings and shell startup files stay unchanged.")
                    .text_wrapping(TextWrapping::Wrap),
            ));
        } else if active == Some(self.target)
            && let Some(report) = tool_sync
        {
            fields.push(KeyedView::new(
                "tool-login-sync",
                TextBlock::new()
                    .text(tool_sync_summary(report))
                    .text_wrapping(TextWrapping::Wrap),
            ));
            if let Some(path) = report.path {
                let status = match path {
                    ToolPathSyncStatus::Updated => "Managed PATH updated",
                    ToolPathSyncStatus::Current => "Managed PATH already current",
                    ToolPathSyncStatus::Skipped => "Managed PATH skipped",
                };
                fields.push(KeyedView::new(
                    "tool-login-path",
                    TextBlock::new().text(status),
                ));
            }
            if let Some(detail) = &report.detail {
                fields.push(KeyedView::new(
                    "tool-login-detail",
                    TextBlock::new()
                        .text(detail)
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            if report.path == Some(ToolPathSyncStatus::Skipped) {
                fields.push(KeyedView::new(
                    "review-path",
                    button("Review PATH repair", available, || {
                        Action::Path(path_repair::Action::Preview)
                    }),
                ));
            }
        }
        if active == Some(self.target)
            && let Some(review) = &self.path_review
        {
            review.describe(&mut fields, false);
            if review.ready {
                fields.push(KeyedView::new(
                    "apply-path",
                    review.apply_button("Apply reviewed PATH repair", available, ctx),
                ));
            }
        }
        if self.draft.is_none() {
            fields.push(KeyedView::new(
                "history",
                button("Bundle versions", available, || {
                    Action::History(history::Action::Open)
                }),
            ));
        }
        if let BundleSource::Manifest(manifest) = &self.source {
            fields.push(KeyedView::new(
                "manifest",
                TextBlock::new()
                    .automation_id("ssh-tool-install-manifest")
                    .text(manifest.as_deref().map_or_else(
                        || "Choose a bundle manifest".into(),
                        |path| path.display().to_string(),
                    ))
                    .text_wrapping(TextWrapping::Wrap),
            ));
            if self.draft.is_none() {
                fields.push(KeyedView::new(
                    "choose-and-review",
                    StackPanel::new().spacing(8.0).children((
                        button("Browse for tool bundle", available, || Action::Browse),
                        button("Review bundle", available && manifest.is_some(), || {
                            Action::Preview
                        }),
                    )),
                ));
            }
        } else {
            fields.push(KeyedView::new(
                "review-command",
                button("Review tool again", available, || Action::Preview),
            ));
        }
        let status = if let Some((_, work)) = &self.pending {
            Some(match work {
                Work::Browse => "Choosing a manifest…",
                Work::Preview => "Reviewing tool bundle…",
                Work::Download => "Verifying Linux downloads and reviewing again on SSH…",
                Work::Apply => "Installing reviewed tool bundle…",
                Work::PathReview => "Reviewing tool PATH…",
                Work::PathApply => "Updating shell startup files…",
            })
        } else if active != Some(self.target) && self.draft.is_some() {
            Some("Return to the profile and review again if the draft or connection changed.")
        } else if active != Some(self.target) {
            Some("Return to the original SSH pane or open a new review")
        } else {
            self.status.as_deref()
        };
        if let Some(transfer) = &self.transfer
            && let Some((ticket, Work::Download)) = &self.pending
        {
            let ticket = ticket.clone();
            fields.push(KeyedView::new("transfer", transfer.view()));
            fields.push(KeyedView::new(
                "cancel-download",
                Button::new()
                    .on_click(
                        ctx.callback(move |_| message(Action::CancelDownload(ticket.clone()))),
                    )
                    .content("Cancel tool download"),
            ));
        } else if let Some(status) = status {
            fields.push(KeyedView::new(
                "status",
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if self.path_setup.is_some() {
            fields.push(KeyedView::new(
                "setup-tool-path",
                button("Manage PATH for new shells", available, || {
                    Action::Path(path_repair::Action::OpenSetup)
                }),
            ));
        }
        if let Some(ticket) = self.fresh_shell.clone().filter(|_| available) {
            fields.push(KeyedView::new(
                "fresh-shell",
                Button::new()
                    .on_click(ctx.callback(move |_| message(Action::FreshShell(ticket.clone()))))
                    .content("Open fresh SSH shell")
                    .tooltip_with(title_tools::below("Start a new tab on this login to pick up startup changes. The current shell stays open.")),
            ));
        }
        if let Some(review) = &self.review {
            let download = review.downloads(command, &review.ticket);
            review.describe(&mut fields, command, download.as_ref());
            if download.is_some() {
                let ticket = review.ticket.clone();
                fields.push(KeyedView::new(
                    "download-build",
                    Button::new()
                        .is_enabled(available)
                        .on_click(ctx.callback(move |_| message(Action::Download(ticket.clone()))))
                        .content(if command.is_some() {
                            "Download pinned Linux build"
                        } else {
                            "Download missing Linux builds"
                        }),
                ));
            }
        }
        let install = if self
            .review
            .as_ref()
            .is_some_and(|review| !review.repairs.is_empty())
        {
            "Repair from reviewed bundle".into()
        } else {
            command.map_or_else(
                || "Install reviewed bundle".into(),
                |name| format!("Install reviewed {name}"),
            )
        };
        if let Some(review) = &self.review {
            let ticket = review.ticket.clone();
            fields.push(KeyedView::new(
                "install",
                Button::new()
                    .is_enabled(available && review.ready && review.review.is_some())
                    .on_click(ctx.callback(move |_| message(Action::Apply(ticket.clone()))))
                    .content(install),
            ));
        }
        let back = if self.draft.is_some() {
            "Back to profile"
        } else {
            "Back to command reference"
        };
        fields.push(KeyedView::new(
            "back",
            button(back, !applying, || Action::Close),
        ));
        Border::new().padding(12.0).content(
            ScrollViewer::new().content(StackPanel::new().spacing(8.0).keyed_children(fields)),
        )
    }
}

impl Review {
    fn approved_token(&self, ticket: &Arc<()>) -> Option<&str> {
        if !self.ready || !Arc::ptr_eq(&self.ticket, ticket) {
            return None;
        }
        self.review.as_deref()
    }

    fn describe(
        &self,
        fields: &mut Vec<KeyedView>,
        command: Option<&str>,
        download: Option<&download::Downloads>,
    ) {
        let detail = |key: &str, text: String| {
            KeyedView::new(
                key.to_owned(),
                TextBlock::new()
                    .text(text)
                    .text_wrapping(TextWrapping::Wrap),
            )
        };
        let architecture = match self.host.architecture {
            UtilityArchitecture::X86_64 => "x86_64",
            UtilityArchitecture::Aarch64 => "aarch64",
        };
        fields.push(detail(
            "destination",
            format!(
                "{} · Linux {} · Home {}\nLaunchers will be in {}",
                self.bundle, architecture, self.host.home, self.bin_directory
            ),
        ));
        let path_status = match self.path_status.as_str() {
            "present" => "Launcher directory is in the probed PATH",
            "present-precedence-partial" => {
                "Launcher directory is in PATH. Relative entries can affect which command runs."
            }
            _ => "Launcher directory is missing from the probed PATH",
        };
        fields.push(detail("path", path_status.to_owned()));
        if let Some(download) = download {
            download.describe(fields, command, architecture);
        } else if !self.ready {
            fields.push(detail(
                "blocked",
                "Resolve the conflicts before installing".into(),
            ));
        }
        if self.automatic_sync_paused {
            fields.push(detail(
                "sync-hold",
                if command.is_none() {
                    "Automatic sync stays paused for this bundle."
                } else {
                    "Automatic sync will be paused for this bundle after installation."
                }
                .into(),
            ));
        }
        for repair in &self.repairs {
            let action = match repair.reason.as_str() {
                "missing" => "Restore missing executable",
                "permissions-changed" => "Restore executable permissions",
                _ => "Replace changed executable",
            };
            fields.push(detail(
                &format!("repair-{}", repair.pin.name),
                format!(
                    "{} · {}\nPinned SHA-256 {}",
                    action, repair.pin.name, repair.pin.sha256
                ),
            ));
        }
        if !self.repairs.is_empty() && self.current.version != self.bundle_sha256 {
            fields.push(detail(
                "activate-repaired-release",
                "The repaired release will become active.".into(),
            ));
        }
        for (key, directory) in [
            ("bin-conflict", &self.bin_directory_plan),
            ("storage-conflict", &self.managed_directory_plan),
        ] {
            if let Some(path) = &directory.blocked_at {
                fields.push(detail(key, format!("Blocked by {path}")));
            }
        }
        if self.current.conflict || !self.bin_matches_active {
            fields.push(detail(
                "active-conflict",
                "The active tool bundle has a conflicting selector or launcher directory".into(),
            ));
        } else if !self.ready && self.current.version.is_some() && !self.supports_atomic_replace {
            fields.push(detail(
                "atomic-replace",
                if self.repairs.iter().any(|repair| repair.reason != "missing") {
                    "Replacing an executable requires the server's atomic rename extension"
                } else {
                    "Switching an active release requires the server's atomic rename extension"
                }
                .into(),
            ));
        }
        for tool in &self.tools {
            let mut text = match tool.launcher.as_str() {
                "conflict" => format!("{} · Existing entry at {}", tool.name, tool.destination),
                "managed" if tool.retained.is_some() => {
                    format!("{} · Keep {}", tool.name, tool.destination)
                }
                "managed" => format!("{} · Reuse {}", tool.name, tool.destination),
                _ => format!("{} · Create {}", tool.name, tool.destination),
            };
            if let Some(path) = &tool.earlier_executable {
                text.push_str(&format!("\nEarlier executable in PATH is {path}"));
            }
            if let Some(retained) = &tool.retained {
                text.push_str(&format!(
                    "\nKeep installed binary · SHA-256 {}",
                    retained.sha256
                ));
            } else if let Some(build) = tool.selected_build.and_then(|index| tool.builds.get(index))
            {
                if command.is_none() {
                    fields.push(detail(&format!("tool-{}", tool.name), text));
                    fields.push(detail(
                        &format!("build-{}", tool.name),
                        format!("SHA-256 {}", build.sha256),
                    ));
                    continue;
                } else if command == Some(tool.name.as_str()) {
                    if let Some(release) = &build.release {
                        text.push_str(&format!("\n{release}"));
                    }
                    text.push_str(&format!("\nSHA-256 {}", build.sha256));
                }
            } else if download.is_none() {
                let reason = tool
                    .builds
                    .iter()
                    .find_map(|build| build.reason.as_deref())
                    .unwrap_or("No compatible Linux build in the manifest");
                text.push_str(&format!("\n{reason}"));
            }
            fields.push(detail(&format!("tool-{}", tool.name), text));
        }
    }
}

// The SFTP review token protects the host-specific install plan. Keep a
// separate hash for the exact file, including builds for other architectures.
fn read_manifest(
    path: &Path,
    draft: Option<&ConnectedReview>,
    expected: Option<&str>,
) -> Result<(UtilityBundle, String), String> {
    let (bundle, digest) = UtilityBundle::load_with_manifest_sha256(path)
        .map_err(|error| format!("Reading the tool bundle: {error:#}"))?;
    if expected.is_some_and(|pin| pin != digest) {
        return Err("The tool manifest changed since review. Review the bundle again.".into());
    }
    if let Some(draft) = draft {
        draft.check_manifest(&bundle, &digest)?;
    }
    Ok((bundle, digest))
}

impl Panel {
    // Approving the identical local manifest should not strand the open
    // installer. Keep its original SSH target, review token and file digest.
    pub(in crate::app) fn refresh_tool_approval(
        &mut self,
        before: &ConnectedReview,
        after: ConnectedReview,
    ) {
        if let Some(installer) = &mut self.tool_install
            && installer.draft.as_deref() == Some(before)
        {
            installer.draft = Some(Arc::new(after));
        }
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_profile_tools_review(
        &mut self,
        target: ToolPane,
        draft: ConnectedReview,
        ctx: &ComponentContext<Self>,
    ) {
        let settings = &draft.settings;
        let installer = Installer {
            target,
            account: format!("{}@{}:{}", settings.user, settings.host, settings.port),
            profile: None,
            source: BundleSource::Manifest(Some(settings.bundle.clone())),
            draft: Some(Arc::new(draft)),
            transfer: None,
            fresh_shell: None,
            review: None,
            pending: None,
            status: None,
            history: None,
            path_review: None,
            path_setup: None,
        };
        self.set_diagnostics_drawer(None);
        self.command_reference.cancel_control_lookup();
        self.command_reference.open = true;
        self.command_reference.tool_install = Some(installer);
        self.tool_install_action(Action::Preview, ctx);
    }

    pub(super) fn tool_install_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if self
            .command_reference
            .tool_install
            .as_ref()
            .is_some_and(|i| i.draft.is_some())
            && !matches!(
                action,
                Action::Preview
                    | Action::Download(_)
                    | Action::CancelDownload(_)
                    | Action::Previewed(..)
                    | Action::Apply(_)
                    | Action::Applied(..)
                    | Action::FreshShell(_)
                    | Action::Path(_)
                    | Action::Close
            )
        {
            return;
        }
        if let Action::History(action) = action {
            self.tool_bundle_history(action, ctx);
            return;
        }
        if let Action::Path(action) = action {
            self.repair_tool_path(action, ctx);
            return;
        }
        let current = self
            .reference_tool_target()
            .map(|(target, session)| (target, session.input.clone()));
        let action = match action {
            Action::Open(target, command) => {
                if current.as_ref().is_none_or(|(pane, _)| *pane != target)
                    || !self.command_reference.open
                    || self.command_reference.subpanel_open()
                    || command
                        .as_ref()
                        .is_some_and(|name| !builtin_tool_names().contains(name))
                {
                    return;
                }
                let Some(Page::Terminal(live)) = self.tabs.active().map(|tab| &tab.page) else {
                    return;
                };
                let Source::Ssh(ssh) = &live.source else {
                    return;
                };
                let source = command.map_or_else(
                    || {
                        BundleSource::Manifest(
                            ssh.tool_bundle.as_ref().map(|tools| tools.bundle.clone()),
                        )
                    },
                    BundleSource::BuiltIn,
                );
                let review_now = source.command().is_some();
                self.command_reference.draft = None;
                self.command_reference.tool_install = Some(Installer {
                    target,
                    draft: None,
                    transfer: None,
                    fresh_shell: None,
                    account: format!("{}@{}:{}", ssh.user, ssh.host, ssh.port),
                    profile: live.profile_name.clone(),
                    source,
                    review: None,
                    pending: None,
                    status: None,
                    history: None,
                    path_review: None,
                    path_setup: None,
                });
                if !review_now {
                    return;
                }
                Action::Preview
            }
            action => action,
        };

        let owner = self.keyboard.hwnd().map(|window| window.0 as usize);
        let catalog_path = self.store.path().to_path_buf();
        let panel = &mut self.command_reference;
        let Some(installer) = &mut panel.tool_install else {
            return;
        };
        if installer.history.is_some() {
            return;
        }
        let target = installer.target;
        match action {
            Action::Open(..) => unreachable!("opening handled above"),
            Action::History(_) => unreachable!("history handled above"),
            Action::Path(_) => unreachable!("PATH repair handled above"),
            Action::FreshShell(ticket) => {
                if !panel.open
                    || installer.pending.is_some()
                    || current.as_ref().is_none_or(|(pane, _)| *pane != target)
                    || installer.draft.is_none()
                    || installer.path_setup.as_ref().is_none_or(|setup| setup.open)
                    || installer
                        .fresh_shell
                        .take_if(|pending| Arc::ptr_eq(pending, &ticket))
                        .is_none()
                {
                    return;
                }
                match self.open_fresh_ssh_shell(target, None, ctx) {
                    Ok(()) => self.command_reference.close(),
                    Err(error) => {
                        if let Some(installer) = &mut self.command_reference.tool_install {
                            installer.fresh_shell = Some(Arc::new(()));
                            installer.status = Some(error);
                        }
                    }
                }
            }
            Action::CancelDownload(ticket) => installer.cancel_download(Some(&ticket)),
            Action::Close => {
                if !installer
                    .pending
                    .as_ref()
                    .is_some_and(|(_, work)| work.writing())
                {
                    let origin = installer.draft.as_ref().map(|draft| draft.id);
                    panel.tool_install = None;
                    if let Some(id) = origin {
                        panel.close();
                        if self.tabs.active_id() != Some(id) && self.tabs.select(id) {
                            self.sync_selection(ctx);
                            self.activate(ctx);
                        }
                    } else {
                        panel.request_focus();
                    }
                }
            }
            Action::Browse => {
                if installer.pending.is_some()
                    || current.as_ref().is_none_or(|(pane, _)| *pane != target)
                {
                    return;
                }
                let BundleSource::Manifest(manifest) = &installer.source else {
                    return;
                };
                let Some(owner) = owner else { return };
                let path = manifest.clone().unwrap_or(catalog_path);
                let ticket = installer.begin(Work::Browse);
                let rejected = message(Action::Picked(
                    ticket.clone(),
                    Err("File picker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let result =
                            file_picker::pick(owner, file_picker::Purpose::ToolBundle(path))
                                .map(|selected| selected.map(|file| file.path))
                                .map_err(|error| format!("{error:#}"));
                        message(Action::Picked(ticket, result))
                    },
                    rejected,
                );
            }
            Action::Picked(ticket, result) => {
                if !installer.finish(&ticket, Work::Browse) {
                    return;
                }
                match result {
                    Ok(Some(path)) => {
                        installer.source = BundleSource::Manifest(Some(path));
                        installer.review = None;
                        installer.path_review = None;
                        installer.path_setup = None;
                    }
                    Ok(None) => (),
                    Err(error) => installer.status = Some(error),
                }
            }
            Action::Preview | Action::Download(_) | Action::Apply(_) => {
                let Some((_, input)) = current.filter(|(pane, _)| *pane == target) else {
                    return;
                };
                if installer.pending.is_some()
                    || !panel.open
                    || installer
                        .path_setup
                        .as_ref()
                        .is_some_and(|setup| setup.open)
                {
                    return;
                }
                let source = installer.source.clone();
                if matches!(source, BundleSource::Manifest(None)) {
                    return;
                }
                let manual_review = matches!(&source, BundleSource::Manifest(_));
                let draft = installer.draft.clone();
                let (work, token, expected, download) = match action {
                    Action::Apply(ticket) => {
                        let Some(review) = installer.review.as_ref() else {
                            return;
                        };
                        let Some(token) = review.approved_token(&ticket) else {
                            return;
                        };
                        if manual_review && review.manifest_sha256.is_none() {
                            return;
                        }
                        (
                            Work::Apply,
                            Some(token.to_owned()),
                            review.manifest_sha256.clone(),
                            None,
                        )
                    }
                    Action::Download(ticket) => {
                        let Some(review) = installer.review.as_ref() else {
                            return;
                        };
                        let Some(download) = review.downloads(source.command(), &ticket) else {
                            return;
                        };
                        (
                            Work::Download,
                            None,
                            review.manifest_sha256.clone(),
                            Some(download),
                        )
                    }
                    _ => (Work::Preview, None, None, None),
                };
                let apply = work == Work::Apply;
                if !apply
                    && let Some(origin) = &draft
                    && let Some(Page::NewProfile(profile)) =
                        self.tabs.get_mut(origin.id).map(|tab| &mut tab.page)
                {
                    profile.tool_bundle.set_ssh_review(None);
                }
                installer.review = None;
                installer.path_review = None;
                installer.path_setup = None;
                let ticket = installer.begin(work);
                let rejected = if apply {
                    message(Action::Applied(
                        ticket.clone(),
                        Err("Installation worker unavailable. Review the bundle again.".into()),
                    ))
                } else {
                    message(Action::Previewed(
                        ticket.clone(),
                        Err("Review worker unavailable".into()),
                    ))
                };
                let progress = download
                    .as_ref()
                    .map(|_| tool_download::Progress::default());
                let download = download.zip(progress.clone());
                let refresh = progress.clone();
                let task = ctx.spawn_background_with_rejection(
                    move |scope| {
                        let mut manifest_sha256 = None;
                        let mut sync_review = None;
                        let result = (|| -> Result<serde_json::Value, String> {
                            let operation = match source {
                                BundleSource::Manifest(Some(path)) => {
                                    let load = || read_manifest(&path, draft.as_deref(), expected.as_deref());
                                    if let Some((download, reporter)) = download {
                                        let (source, _) = load()?;
                                        download.fetch(&source, &reporter, || scope.is_cancelled())?;
                                    }
                                    let (bundle, digest) = load()?;
                                    if !apply && let Some(origin) = &draft {
                                        sync_review = origin.sync_review(&bundle, &digest);
                                    }
                                    manifest_sha256 = Some(digest);
                                    match token {
                                        Some(review) => {
                                            Operation::ApplyToolBundle { bundle, review }
                                        }
                                        None => Operation::PreviewToolBundle { bundle },
                                    }
                                }
                                BundleSource::BuiltIn(name) => {
                                    let bundle = builtin_tool_bundle(&name).map_err(|error| {
                                        format!("Reading the built-in command: {error:#}")
                                    })?;
                                    if let Some((download, reporter)) = download {
                                        download.fetch(&bundle, &reporter, || scope.is_cancelled())?;
                                    }
                                    Operation::AddToToolBundle {
                                        bundle,
                                        review: token,
                                    }
                                }
                                BundleSource::Manifest(None) => {
                                    unreachable!("a manifest is selected")
                                }
                            };
                            if scope.is_cancelled() {
                                return Err("Tool bundle operation cancelled".into());
                            }
                            let timeout =
                                Duration::from_secs(if apply || manual_review { 600 } else { 30 });
                            let cancel = refresh.map(|progress| {
                                progress.set("Checking the full bundle on SSH…".into());
                                progress.cancel
                            });
                            run_pane_sftp_job(input, target, operation, timeout, cancel)
                        })();
                        if apply {
                            message(Action::Applied(ticket, decode(result)))
                        } else {
                            let review = decode::<Box<Review>>(result).and_then(|mut review| {
                                if let Some(draft) = draft && review.host.home != draft.settings.home {
                                    return Err(format!("SFTP home does not match the profile. The server reports {}. Check the home and review again.", review.host.home));
                                }
                                review.manifest_sha256 = manifest_sha256;
                                if review.approved_token(&review.ticket).is_some() {
                                    review.sync_review = sync_review;
                                }
                                Ok(review)
                            });
                            message(Action::Previewed(ticket, review))
                        }
                    },
                    rejected,
                );
                installer.transfer =
                    progress.map(|progress| tool_download::Running::new(task, progress));
            }
            Action::Previewed(ticket, result) => {
                if installer.finish(&ticket, Work::Preview)
                    || installer.finish(&ticket, Work::Download)
                {
                    installer.transfer = None;
                    match result {
                        Ok(mut review) => {
                            // reference_tool_target rechecked the whole draft and
                            // verified connection generation at message delivery.
                            if let Some(ready) = review.sync_review.take()
                                && panel.open
                                && current.as_ref().is_some_and(|(pane, _)| *pane == target)
                                && let Some(origin) = &installer.draft
                                && let Some(Page::NewProfile(profile)) =
                                    self.tabs.get_mut(origin.id).map(|tab| &mut tab.page)
                            {
                                profile.tool_bundle.set_ssh_review(Some(ready));
                            }
                            if let Some(command) = installer.source.command()
                                && let Some(id) = &review.current.version
                                && !review.current.conflict
                                && review
                                    .tools
                                    .iter()
                                    .any(|tool| tool.name == command && tool.retained.is_some())
                            {
                                installer.path_setup = Some(path_repair::Setup::new(
                                    review.bundle.clone(),
                                    id.clone(),
                                    None,
                                ));
                            }
                            installer.review = Some(review);
                        }
                        Err(error) => installer.status = Some(error),
                    }
                }
            }
            Action::Applied(ticket, result) => {
                if installer.finish(&ticket, Work::Apply) {
                    if result.is_err()
                        && let Some(origin) = &installer.draft
                        && let Some(Page::NewProfile(profile)) =
                            self.tabs.get_mut(origin.id).map(|tab| &mut tab.page)
                    {
                        profile.tool_bundle.set_ssh_review(None);
                    }
                    installer.status = Some(match result {
                        Ok(installation) => {
                            panel.tools = None;
                            if installer.draft.is_some() {
                                installer.fresh_shell = Some(ticket);
                            }
                            installer.path_setup = Some(path_repair::Setup::new(
                                installation.bundle.clone(),
                                installation.bundle_sha256,
                                installer
                                    .draft
                                    .as_ref()
                                    .and_then(|draft| draft.settings.add_to_path.as_ref()),
                            ));
                            let changed =
                                installation.changed || installation.launchers_created != 0;
                            if !installation.repaired_tools.is_empty() {
                                let mut status = format!(
                                    "Repaired tool bundle {} · {}",
                                    installation.bundle,
                                    installation.repaired_tools.join(", ")
                                );
                                if installation.automatic_sync_paused {
                                    status.push_str("\nAutomatic bundle sync is paused.");
                                }
                                status
                            } else if let Some(name) = installer.source.command() {
                                let mut status = if changed {
                                    format!("Installed {name}")
                                } else {
                                    format!("{name} is already installed")
                                };
                                if installation.automatic_sync_paused {
                                    status.push_str("\nAutomatic bundle sync is paused.");
                                }
                                status
                            } else if changed {
                                format!("Installed tool bundle {}", installation.bundle)
                            } else {
                                format!("Tool bundle {} is already active", installation.bundle)
                            }
                        }
                        Err(error) => error,
                    });
                }
            }
        }
    }
}

fn decode<T: serde::de::DeserializeOwned>(
    value: Result<serde_json::Value, String>,
) -> Result<T, String> {
    serde_json::from_value(value?)
        .map_err(|error| format!("Reading the tool bundle report: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_cancel_and_queued_reply_cannot_affect_a_new_review_or_install() {
        let mut installer = Installer {
            target: ToolPane {
                pane: 1,
                generation: 1,
            },
            account: "test".into(),
            draft: None,
            profile: None,
            source: BundleSource::Manifest(None),
            review: None,
            pending: None,
            transfer: None,
            status: None,
            history: None,
            path_review: None,
            path_setup: None,
            fresh_shell: None,
        };
        let first = installer.begin(Work::Download);
        installer.cancel_download(Some(&first));
        assert!(!installer.finish(&first, Work::Download));
        let next = installer.begin(Work::Download);
        installer.cancel_download(Some(&first));
        assert!(installer.finish(&next, Work::Download));
        for work in [Work::Apply, Work::PathApply, Work::Preview] {
            let active = installer.begin(work);
            installer.cancel_download(None);
            assert!(installer.finish(&active, work));
        }
    }

    #[test]
    fn stale_install_click_cannot_apply_a_new_plan() {
        let review = || {
            serde_json::from_value::<Review>(serde_json::json!({
                "bundle": "portable", "host": {"architecture": "x86_64", "home": "/"},
                "bin_directory": "/.local/bin", "path_status": "present",
                "ready": true, "review": "plan", "tools": [], "current": {"conflict": false},
                "bin_directory_plan": {}, "managed_directory_plan": {},
                "bin_matches_active": true, "supports_atomic_replace": true
            }))
            .unwrap()
        };
        let mut first = review();
        let ticket = first.ticket.clone();
        assert_eq!(first.approved_token(&ticket), Some("plan"));
        assert_eq!(review().approved_token(&ticket), None);
        first.ready = false;
        assert_eq!(first.approved_token(&ticket), None);
    }

    #[test]
    fn same_parsed_manifest_with_new_bytes_requires_another_review() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("tools.json");
        let bundle = builtin_tool_bundle("rg").unwrap();
        let mut bytes = serde_json::to_vec(&bundle).unwrap();
        std::fs::write(&manifest, &bytes).unwrap();
        let (_, pin) = read_manifest(&manifest, None, None).unwrap();
        assert!(read_manifest(&manifest, None, Some(&pin)).is_ok());
        bytes.push(b' ');
        std::fs::write(&manifest, bytes).unwrap();
        assert!(read_manifest(&manifest, None, Some(&pin)).is_err());
    }
}
