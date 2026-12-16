use super::*;
use crate::app::profile_dotfiles::ConnectedReview;
use serde::Deserialize;
use std::path::PathBuf;
use w11term::events::DotfileSyncStatus;
use w11term::options::DotfileSync;
use w11term::sftp::{DotfileBundle, DotfileShell, ExportedDotfileBundle};

pub(in crate::app) mod comparison;
mod history;
use comparison::{Comparison, code_details, diff_text};

pub enum Action {
    Open(ToolPane),
    Browse,
    Picked(Arc<()>, Result<Option<PathBuf>, String>),
    Shell(Option<usize>),
    StartupDirectory(DotfileShell, String),
    Preview,
    PreviewHooks,
    Previewed(Arc<()>, Result<Box<Review>, String>),
    Apply(Arc<()>),
    Applied(Arc<()>, Result<Applied, String>),
    SaveInstalled(Arc<()>),
    SavedInstalled(Arc<()>, Result<Option<ExportedDotfileBundle>, String>),
    FreshShell(Arc<()>),
    History(history::Action),
    Close,
}

#[derive(Deserialize)]
pub struct Review {
    #[serde(skip)]
    ticket: Arc<()>,
    home: String,
    #[serde(default)]
    operation: ReviewOperation,
    bundle_sha256: Option<String>,
    integration_sha256: Option<String>,
    active_bundle_sha256: Option<String>,
    #[serde(default)]
    directories_to_create: Vec<String>,
    files: Vec<Edit>,
    supports_atomic_replace: bool,
    fragment_changes: Option<Comparison>,
    review: String,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum ReviewOperation {
    #[default]
    Install,
    RepairDotfileHooks,
}

#[derive(Deserialize)]
struct Edit {
    path: String,
    action: String,
    before_sha256: Option<String>,
    after_sha256: Option<String>,
    hook: Option<String>,
    replaced_hook: Option<String>,
    #[serde(skip)]
    hook_diff: Option<String>,
    #[serde(default)]
    add_newline_before_hook: bool,
}

impl Edit {
    fn blocker(&self, atomic_replace: bool) -> Option<&'static str> {
        if self.after_sha256.is_none() && self.action != "unchanged" {
            Some(match self.action.as_str() {
                "hook-conflict" => "Startup hook conflict",
                "payload-conflict" => "Managed fragment conflict",
                "selector-conflict" => "Active bundle selector conflict",
                _ => "File conflict",
            })
        } else if self.before_sha256.is_some()
            && self.before_sha256 != self.after_sha256
            && !atomic_replace
        {
            Some("Server cannot atomically replace")
        } else {
            None
        }
    }

    fn label(&self, atomic_replace: bool) -> &str {
        self.blocker(atomic_replace)
            .unwrap_or(match self.action.as_str() {
                "create" => "Create",
                "append-hook" => "Add startup hook",
                "replace-hook" => "Replace managed startup hook",
                "unchanged" => "Already current",
                "replace" => "Switch active bundle",
                action => action,
            })
    }
}

impl Review {
    fn prepare(&mut self) {
        for edit in &mut self.files {
            if let (Some(before), Some(hook)) = (edit.replaced_hook.take(), &edit.hook) {
                edit.hook_diff = diff_text(&before, hook, false);
            }
        }
    }

    fn ready(&self) -> bool {
        self.files
            .iter()
            .all(|edit| edit.blocker(self.supports_atomic_replace).is_none())
    }

    fn describe(&self, fields: &mut Vec<KeyedView>) {
        fields.push(detail("home", format!("SFTP home {}", self.home)));
        if self.integration_sha256.is_some() {
            let scope = if self.active_bundle_sha256.is_some() {
                "This keeps the active managed environment and prompt and updates shell integration. Your local starter stays unchanged."
            } else {
                "This adds command history and directory tracking for new shells on this account."
            };
            fields.push(detail("integration-scope", scope.into()));
        }
        if let Some(active) = &self.active_bundle_sha256 {
            fields.push(detail("active", format!("Active version {active}")));
        }
        if let Some(id) = &self.bundle_sha256 {
            fields.push(detail("reviewed-version", format!("Reviewed version {id}")));
        }
        if self.operation == ReviewOperation::RepairDotfileHooks {
            fields.push(detail(
                "hook-scope",
                "Repair updates the startup hooks for new shells and keeps the selected bundle."
                    .into(),
            ));
        }
        if !self.ready() {
            fields.push(detail(
                "blocked",
                "Resolve the listed conflicts before applying".into(),
            ));
        }
        for (index, path) in self.directories_to_create.iter().enumerate() {
            fields.push(detail(
                format!("directory-{index}"),
                format!("Create directory · {path}"),
            ));
        }
        for (index, edit) in self.files.iter().enumerate() {
            fields.push(detail(
                format!("file-{index}"),
                format!(
                    "{} · {}",
                    edit.label(self.supports_atomic_replace),
                    edit.path
                ),
            ));
            if matches!(edit.action.as_str(), "create" | "append-hook")
                && let Some(hook) = &edit.hook
            {
                if edit.add_newline_before_hook {
                    fields.push(detail(
                        format!("hook-newline-{index}"),
                        format!("A newline will be added before the hook in {}", edit.path),
                    ));
                }
                fields.push(code_details(
                    format!("startup-hook-{index}"),
                    &format!("Startup hook · {}", edit.path),
                    hook,
                ));
            }
            if let Some(diff) = &edit.hook_diff {
                fields.push(code_details(
                    format!("startup-hook-{index}"),
                    &format!("Startup hook changes · {}", edit.path),
                    diff,
                ));
            }
        }
        if let Some(comparison) = &self.fragment_changes {
            comparison.describe(fields);
        }
    }
}

#[derive(Deserialize)]
pub struct Applied {
    changed_files: Vec<String>,
    integration_sha256: Option<String>,
    bundle_sha256: Option<String>,
}

// Keep the exact installed digest, never the remote scripts. The history
// exporter re-reads and verifies that version only on an explicit Save.
struct Installation {
    ticket: Arc<()>,
    check_shell: Option<DotfileShell>,
    merged: Option<String>,
}

impl Applied {
    fn merged_version(&self) -> Option<String> {
        let starter = self.integration_sha256.as_ref()?;
        self.bundle_sha256
            .as_ref()
            .filter(|id| *id != starter)
            .cloned()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Browse,
    Preview,
    PreviewHooks,
    Apply,
    ApplyHooks,
    ListVersions,
    SaveVersion,
    ReviewSwitch,
    SwitchVersion,
}

pub(super) struct Installer {
    target: ToolPane,
    draft: Option<Box<ConnectedReview>>,
    installation: Option<Installation>,
    account: String,
    profile: Option<String>,
    bundle: Option<PathBuf>,
    shell: DotfileShell,
    zdotdir: String,
    fish_config_dir: String,
    pending: Option<(Arc<()>, Work)>,
    review: Option<Box<Review>>,
    status: Option<String>,
    history: Option<history::Panel>,
}

fn message(action: Action) -> Message {
    Message::CommandReference(super::Action::Dotfiles(action))
}

fn detail(key: impl Into<String>, text: String) -> KeyedView {
    KeyedView::new(
        key.into(),
        TextBlock::new()
            .text(text)
            .text_wrapping(TextWrapping::Wrap),
    )
}

pub(in crate::app) fn login_summary(report: &DotfileSyncReport) -> String {
    let shell = report.shell.label();
    let outcome = match report.status {
        DotfileSyncStatus::Updated => "Updated",
        DotfileSyncStatus::Current => "Already current",
        DotfileSyncStatus::Held => "Paused by manual selection",
        DotfileSyncStatus::Skipped => "Skipped",
        DotfileSyncStatus::Unconfirmed => "Unconfirmed",
        DotfileSyncStatus::NotRun => "Skipped for this session",
    };
    format!("Dotfiles at login · {shell} · {outcome}")
}

impl Installer {
    fn new(
        target: ToolPane,
        account: String,
        profile: Option<String>,
        settings: Option<&DotfileSync>,
    ) -> Self {
        Self {
            target,
            account,
            profile,
            draft: None,
            installation: None,
            bundle: settings.map(|settings| settings.bundle.clone()),
            shell: settings.map_or(DotfileShell::Bash, |settings| settings.shell),
            zdotdir: settings.and_then(|s| s.zdotdir.clone()).unwrap_or_default(),
            fish_config_dir: settings
                .and_then(|s| s.fish_config_dir.clone())
                .unwrap_or_default(),
            pending: None,
            review: None,
            status: None,
            history: None,
        }
    }

    pub(super) fn draft_target(&self) -> Option<(ToolPane, &ConnectedReview)> {
        Some((self.target, self.draft.as_deref()?))
    }

    pub(super) fn can_return_to_profile(&self) -> bool {
        self.draft.is_some() && !self.applying()
    }

    fn reviewed_work(&self, ticket: &Arc<()>) -> Option<Work> {
        // A queued click on a previous preview cannot authorize a new
        // plan, even when the user chose the same bundle twice.
        let review = self
            .review
            .as_ref()
            .filter(|plan| Arc::ptr_eq(&plan.ticket, ticket))?;
        match review.operation {
            ReviewOperation::Install => Some(Work::Apply),
            ReviewOperation::RepairDotfileHooks if self.draft.is_none() => Some(Work::ApplyHooks),
            _ => None,
        }
    }

    pub(super) fn can_refresh(&self, id: TabId, target: ToolPane) -> bool {
        self.target == target
            && self.draft.as_ref().is_some_and(|draft| draft.id == id)
            && self.pending.is_none()
    }

    fn begin(&mut self, work: Work) -> Arc<()> {
        let ticket = Arc::new(());
        if work != Work::SaveVersion {
            self.installation = None;
        }
        self.pending = Some((ticket.clone(), work));
        self.status = None;
        ticket
    }

    fn finish(&mut self, ticket: &Arc<()>, work: Work) -> bool {
        self.pending
            .take_if(|(pending, kind)| *kind == work && Arc::ptr_eq(pending, ticket))
            .is_some()
    }

    fn applying(&self) -> bool {
        self.pending.as_ref().is_some_and(|(_, work)| {
            matches!(
                work,
                Work::Apply | Work::ApplyHooks | Work::SaveVersion | Work::SwitchVersion
            )
        })
    }

    fn startup_directories(&self) -> Result<(Option<String>, Option<String>), String> {
        profile_dotfiles::startup_fields(self.shell, &self.zdotdir, &self.fish_config_dir)
            .map_err(|error| format!("{error:#}"))
    }

    pub(super) fn view(
        &self,
        current: Option<ToolPane>,
        login_sync: Option<&DotfileSyncReport>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let connected = current == Some(self.target);
        if let Some(history) = &self.history {
            return history.view(self, connected, ctx);
        }
        let ready = connected && self.pending.is_none();
        let button = |label: &str, enabled, action: fn() -> Action| {
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| message(action())))
                .content(label)
        };
        let mut fields = vec![
            KeyedView::new(
                "heading",
                TextBlock::new().text("Apply SSH dotfiles").font_size(18.0),
            ),
            detail("account", self.account.clone()),
        ];
        if let Some(draft) = &self.draft {
            let shell = self.shell.label();
            let location = draft
                .settings
                .zdotdir
                .as_ref()
                .or(draft.settings.fish_config_dir.as_ref());
            fields.push(detail(
                "source",
                format!("{shell} · {}", draft.settings.bundle.display()),
            ));
            if let Some(path) = location {
                fields.push(detail("startup", format!("Startup directory · {path}")));
            }
            fields.push(detail("scope", "Apply updates startup files for new shells. Your current shell and saved login settings stay unchanged.".into()));
            if self.pending.is_none() && self.review.is_none() && connected {
                fields.push(KeyedView::new(
                    "retry",
                    button("Review again", ready, || Action::Preview),
                ));
            }
        } else {
            if let Some(report) = login_sync.filter(|_| connected) {
                fields.push(detail("login-sync", login_summary(report)));
                if let Some(reason) = &report.detail {
                    fields.push(detail("login-sync-detail", reason.clone()));
                }
            }
            fields.extend([
                detail(
                    "source",
                    self.bundle.as_ref().map_or_else(
                        || "Choose a local dotfiles bundle".into(),
                        |path| path.display().to_string(),
                    ),
                ),
                KeyedView::new(
                    "browse",
                    button("Browse for dotfiles bundle", ready, || Action::Browse),
                ),
                KeyedView::new(
                    "shell",
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new().text("Target shell"),
                        ComboBox::new()
                            .automation_name("Target dotfiles shell")
                            .items_source(DotfileShell::ALL.map(DotfileShell::label))
                            .selected_index(self.shell.menu_index())
                            .is_enabled(ready)
                            .on_selection_changed(
                                ctx.callback(|index| message(Action::Shell(index))),
                            ),
                    )),
                ),
            ]);
            if self.shell != DotfileShell::Bash {
                let shell = self.shell;
                let (title, name, directory) = if shell == DotfileShell::Zsh {
                    (
                        "Zsh startup directory (optional)",
                        "Dotfiles Zsh startup directory",
                        &self.zdotdir,
                    )
                } else {
                    (
                        "Fish configuration directory (optional)",
                        "Dotfiles Fish configuration directory",
                        &self.fish_config_dir,
                    )
                };
                fields.push(KeyedView::new(
                    name,
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new().text(title),
                        TextBox::new()
                            .automation_name(name)
                            .placeholder_text("Relative to the SFTP home")
                            .text(directory)
                            .is_enabled(ready)
                            .on_text_changed(ctx.callback(move |text| {
                                message(Action::StartupDirectory(shell, text))
                            })),
                    )),
                ));
            }
            fields.push(KeyedView::new(
                "versions",
                button("Dotfile versions", ready, || {
                    Action::History(history::Action::Open)
                }),
            ));
            fields.push(KeyedView::new(
                "preview",
                button(
                    "Review dotfiles changes",
                    ready && self.bundle.is_some(),
                    || Action::Preview,
                ),
            ));
            fields.push(KeyedView::new(
                "preview-hooks",
                button("Review startup hook repair", ready, || Action::PreviewHooks),
            ));
        }
        let mut footer = Vec::with_capacity(2);
        if let Some(review) = &self.review {
            review.describe(&mut fields);
            let ticket = review.ticket.clone();
            let label = if review.operation == ReviewOperation::RepairDotfileHooks {
                "Repair reviewed startup hooks"
            } else {
                "Apply reviewed dotfiles"
            };
            footer.push(KeyedView::new(
                "apply",
                Button::new()
                    .is_enabled(ready && review.ready())
                    .on_click(ctx.callback(move |_| message(Action::Apply(ticket.clone()))))
                    .content(label),
            ));
        }
        if !connected {
            fields.push(detail(
                "connection",
                if self.draft.is_some() {
                    "The profile or SSH session changed. Choose Review on SSH again for this login, or go back to the profile."
                } else {
                    "Return to the original SSH connection, or reopen this panel after reconnecting"
                }
                .into(),
            ));
        }
        if let Some(status) = self.status.clone().or_else(|| {
            self.pending.as_ref().map(|(_, work)| {
                match work {
                    Work::Browse => "Selecting a local dotfiles bundle…",
                    Work::Preview => "Reading remote dotfiles…",
                    Work::PreviewHooks => "Reviewing startup hooks…",
                    Work::Apply => "Applying reviewed dotfiles…",
                    Work::ApplyHooks => "Repairing reviewed startup hooks…",
                    Work::SaveVersion => "Saving the verified installed bundle…",
                    Work::ListVersions | Work::ReviewSwitch | Work::SwitchVersion => {
                        unreachable!("the history view handles version operations")
                    }
                }
                .to_owned()
            })
        }) {
            fields.push(detail("status", status));
        }
        if let Some(installed) = self.installation.as_ref().filter(|_| ready) {
            if installed.merged.is_some() {
                let ticket = installed.ticket.clone();
                fields.push(detail(
                    "save-installed-scope",
                    "Keep this prompt for future sync? Save the managed environment and prompt as a new Windows JSON file. It may contain secrets in plain text. This selects the file without enabling sync.".into(),
                ));
                fields.push(KeyedView::new(
                    "save-installed",
                    Button::new()
                        .on_click(
                            ctx.callback(move |_| message(Action::SaveInstalled(ticket.clone()))),
                        )
                        .content("Save installed bundle…"),
                ));
            }
            let ticket = installed.ticket.clone();
            fields.push(detail(
                "fresh-shell-scope",
                "Try the account’s default shell in a new tab on this SSH login. It skips profile sync and leaves your original pane open.".into(),
            ));
            footer.push(KeyedView::new(
                "fresh-shell",
                Button::new()
                    .on_click(ctx.callback(move |_| message(Action::FreshShell(ticket.clone()))))
                    .content("Open fresh SSH shell"),
            ));
        }
        footer.push(KeyedView::new(
            "back",
            button(
                if self.draft.is_some() {
                    "Back to profile"
                } else {
                    "Back to command reference"
                },
                !self.applying(),
                || Action::Close,
            ),
        ));
        Grid::new()
            .rows([GridLength::Star(1.0), GridLength::Auto])
            .keyed_children([
                KeyedView::new(
                    "review",
                    ScrollViewer::new().grid_row(0).content(
                        StackPanel::new()
                            .margin(12.0)
                            .spacing(8.0)
                            .keyed_children(fields),
                    ),
                ),
                KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .grid_row(1)
                        .margin(12.0)
                        .spacing(8.0)
                        .keyed_children(footer),
                ),
            ])
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_profile_dotfiles_review(
        &mut self,
        target: ToolPane,
        draft: ConnectedReview,
        ctx: &ComponentContext<Self>,
    ) {
        let settings = &draft.settings;
        let mut installer = Installer::new(
            target,
            format!("{}@{}:{}", settings.user, settings.host, settings.port),
            None,
            Some(settings),
        );
        installer.draft = Some(Box::new(draft));
        self.set_diagnostics_drawer(None);
        self.command_reference.cancel_control_lookup();
        self.command_reference.open = true;
        self.command_reference.dotfiles = Some(installer);
        self.reference_dotfiles_action(Action::Preview, ctx);
    }

    pub(super) fn reference_dotfiles_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let current = self
            .reference_tool_target()
            .map(|(target, session)| (target, session.input.clone()));
        if self
            .command_reference
            .dotfiles
            .as_ref()
            .is_some_and(|i| i.draft.is_some())
            && !matches!(
                action,
                Action::Preview
                    | Action::Previewed(..)
                    | Action::Apply(_)
                    | Action::Applied(..)
                    | Action::SaveInstalled(_)
                    | Action::SavedInstalled(..)
                    | Action::FreshShell(_)
                    | Action::Close
            )
        {
            return;
        }
        if let Action::History(action) = action {
            self.dotfile_history_action(action, current, ctx);
            return;
        }
        if let Action::Open(target) = action {
            if current.as_ref().is_none_or(|(pane, _)| *pane != target)
                || !self.command_reference.open
                || self.command_reference.subpanel_open()
            {
                return;
            }
            let Some(Page::Terminal(live)) = self.tabs.active().map(|tab| &tab.page) else {
                return;
            };
            let Source::Ssh(ssh) = &live.source else {
                return;
            };
            self.command_reference.draft = None;
            self.command_reference.dotfiles = Some(Installer::new(
                target,
                format!("{}@{}:{}", ssh.user, ssh.host, ssh.port),
                live.profile_name.clone(),
                ssh.dotfiles.as_deref(),
            ));
            return;
        }
        let owner = self.keyboard.hwnd().map(|window| window.0 as usize);
        let panel = &mut self.command_reference;
        let Some(installer) = &mut panel.dotfiles else {
            return;
        };
        if installer.history.is_some() {
            return;
        }
        let target = installer.target;
        let connected = current.as_ref().is_some_and(|(pane, _)| *pane == target);
        let idle = connected && panel.open && installer.pending.is_none();
        match action {
            Action::Browse if idle => {
                let Some(owner) = owner else { return };
                let path = installer
                    .bundle
                    .clone()
                    .unwrap_or_else(|| self.store.path().to_owned());
                let ticket = installer.begin(Work::Browse);
                let rejected = message(Action::Picked(
                    ticket.clone(),
                    Err("File picker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |scope| {
                        let result = if scope.is_cancelled() {
                            Ok(None)
                        } else {
                            file_picker::pick(owner, file_picker::Purpose::DotfilesBundle(path))
                                .map(|selected| selected.map(|file| file.path))
                                .map_err(|error| format!("{error:#}"))
                        };
                        message(Action::Picked(ticket, result))
                    },
                    rejected,
                );
            }
            Action::Picked(ticket, result) => {
                if installer.finish(&ticket, Work::Browse) {
                    match result {
                        Ok(Some(path)) => {
                            installer.bundle = Some(path);
                            installer.review = None;
                        }
                        Ok(None) => {}
                        Err(error) => installer.status = Some(error),
                    }
                }
            }
            Action::Shell(index) if idle => {
                if let Some(shell) = index.and_then(|index| DotfileShell::ALL.get(index).copied())
                    && installer.shell != shell
                {
                    installer.shell = shell;
                    installer.review = None;
                    installer.status = None;
                }
            }
            Action::StartupDirectory(shell, text) if idle && installer.shell == shell => {
                let directory = match shell {
                    DotfileShell::Zsh => &mut installer.zdotdir,
                    DotfileShell::Fish => &mut installer.fish_config_dir,
                    DotfileShell::Bash => return,
                };
                if *directory != text {
                    *directory = text;
                    installer.review = None;
                    installer.status = None;
                }
            }
            Action::Preview | Action::PreviewHooks | Action::Apply(_) if idle => {
                let Some((_, input)) = current else { return };
                let work = match action {
                    Action::PreviewHooks => Work::PreviewHooks,
                    Action::Apply(ticket) => {
                        let Some(work) = installer.reviewed_work(&ticket) else {
                            return;
                        };
                        work
                    }
                    _ => Work::Preview,
                };
                let apply = matches!(work, Work::Apply | Work::ApplyHooks);
                let repairing = matches!(work, Work::PreviewHooks | Work::ApplyHooks);
                let integration = installer
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.integration);
                let path = if repairing {
                    None
                } else {
                    let Some(path) = installer.bundle.clone() else {
                        return;
                    };
                    Some(path)
                };
                let review = if apply {
                    let Some(plan) = installer.review.take_if(|plan| {
                        plan.ready()
                            && (plan.operation == ReviewOperation::RepairDotfileHooks) == repairing
                    }) else {
                        return;
                    };
                    Some(plan.review)
                } else {
                    installer.review = None;
                    None
                };
                let shell = installer.shell;
                let (zdotdir, fish_config_dir) = match installer.startup_directories() {
                    Ok(path) => path,
                    Err(error) => {
                        installer.status = Some(error);
                        return;
                    }
                };
                let ticket = installer.begin(work);
                let rejected = if apply {
                    message(Action::Applied(
                        ticket.clone(),
                        Err("Dotfiles worker unavailable. Review again before applying.".into()),
                    ))
                } else {
                    message(Action::Previewed(
                        ticket.clone(),
                        Err("Dotfiles review worker unavailable".into()),
                    ))
                };
                ctx.spawn_background_with_rejection(
                    move |scope| {
                        let result = (|| {
                            if scope.is_cancelled() {
                                return Err("Dotfiles operation cancelled".into());
                            }
                            let operation = if let Some(path) = path {
                                let bundle = DotfileBundle::load(&path).map_err(|error| {
                                    format!("Reading dotfiles bundle: {error:#}")
                                })?;
                                match (integration, review) {
                                    (true, review) => {
                                        // Check the entire local file again on both Review and
                                        // Apply. The SSH worker only uses the built-in script.
                                        check_integration(&bundle, shell)?;
                                        Operation::IntegrateShell {
                                            shell,
                                            zdotdir,
                                            fish_config_dir,
                                            review,
                                        }
                                    }
                                    (false, Some(review)) => Operation::ApplyDotfiles {
                                        bundle,
                                        shell,
                                        zdotdir,
                                        fish_config_dir,
                                        review,
                                    },
                                    (false, None) => Operation::PreviewDotfiles {
                                        bundle,
                                        shell,
                                        zdotdir,
                                        fish_config_dir,
                                    },
                                }
                            } else {
                                Operation::RepairDotfileHooks {
                                    shell,
                                    zdotdir,
                                    fish_config_dir,
                                    review,
                                }
                            };
                            let timeout = Duration::from_secs(if apply { 120 } else { 30 });
                            run_pane_sftp_job(input, target, operation, timeout, None)
                        })();
                        if apply {
                            message(Action::Applied(ticket, decode(result)))
                        } else {
                            let prepared = decode(result).map(|mut review: Box<Review>| {
                                review.prepare();
                                review
                            });
                            message(Action::Previewed(ticket, prepared))
                        }
                    },
                    rejected,
                );
            }
            Action::Previewed(ticket, result) => {
                if installer.finish(&ticket, Work::Preview)
                    || installer.finish(&ticket, Work::PreviewHooks)
                {
                    match result.and_then(|review| {
                        if let Some(draft) = &installer.draft {
                            draft.validate_plan(
                                &review.home,
                                review.bundle_sha256.as_deref(),
                                review.integration_sha256.as_deref(),
                            )?;
                        }
                        Ok(review)
                    }) {
                        Ok(review) => installer.review = Some(review),
                        Err(error) => installer.status = Some(error),
                    }
                }
            }
            Action::Applied(ticket, result) => {
                let repairing = installer.finish(&ticket, Work::ApplyHooks);
                if repairing || installer.finish(&ticket, Work::Apply) {
                    if !repairing && let (Some(draft), Ok(applied)) = (&installer.draft, &result) {
                        installer.installation = Some(Installation {
                            ticket,
                            check_shell: draft.check_shell(),
                            merged: if draft.integration {
                                applied.merged_version()
                            } else {
                                None
                            },
                        });
                    }
                    installer.status = Some(match result {
                        Ok(applied) if repairing => match applied.changed_files.len() {
                            0 => "Startup hooks are already current".into(),
                            1 => "Startup hooks repaired · 1 file changed".into(),
                            count => format!("Startup hooks repaired · {count} files changed"),
                        },
                        Ok(applied) if applied.changed_files.is_empty() => {
                            "Dotfiles are already current".into()
                        }
                        Ok(applied) => format!(
                            "Dotfiles applied · {} files changed",
                            applied.changed_files.len()
                        ),
                        Err(error) => error,
                    });
                }
            }
            Action::SaveInstalled(ticket) if idle => {
                let Some(installed) = installer
                    .installation
                    .as_ref()
                    .filter(|offer| Arc::ptr_eq(&offer.ticket, &ticket))
                else {
                    return;
                };
                let (Some(id), Some(owner), Some((_, input)), Some(path)) = (
                    installed.merged.clone(),
                    owner,
                    current,
                    installer.bundle.clone(),
                ) else {
                    return;
                };
                installer.save_dotfile_version(owner, path, id, input, ctx);
            }
            Action::SavedInstalled(ticket, result) if installer.draft.is_some() => {
                if !installer.finish(&ticket, Work::SaveVersion) {
                    return;
                }
                let Some(installed) = &mut installer.installation else {
                    return;
                };
                // Retire queued clicks even if the file picker was cancelled.
                installed.ticket = Arc::new(());
                let saved = match result {
                    Ok(Some(saved)) => saved,
                    Ok(None) => return,
                    Err(error) => {
                        installer.status = Some(error);
                        return;
                    }
                };
                let Some(id) = installed.merged.as_deref() else {
                    return;
                };
                let Some(review) = installer.draft.as_mut() else {
                    return;
                };
                // reference_tool_target compared the live draft and the verified
                // SSH generation again after the picker and SFTP job completed.
                let next = if panel.open
                    && connected
                    && let Some(Page::NewProfile(draft)) =
                        self.tabs.get_mut(review.id).map(|tab| &mut tab.page)
                {
                    let base = self
                        .store
                        .path()
                        .parent()
                        .unwrap_or(std::path::Path::new("."));
                    review.stage_installed(draft, base, id, saved)
                } else {
                    Err("The setup or login changed.".into())
                };
                installer.status = Some(match next {
                    Ok(next) => {
                        installer.bundle = Some(next.settings.bundle.clone());
                        **review = next;
                        installed.merged = None;
                        "Saved the installed bundle and selected it in setup. Sync is still off."
                            .into()
                    }
                    Err(reason) => format!("Saved the bundle without selecting it. {reason}"),
                });
            }
            Action::FreshShell(ticket) if idle => {
                let Some(mut installed) = installer
                    .installation
                    .take_if(|offer| Arc::ptr_eq(&offer.ticket, &ticket))
                else {
                    return;
                };
                match self.open_fresh_ssh_shell(target, installed.check_shell, ctx) {
                    Ok(()) => self.command_reference.close(),
                    Err(error) => {
                        if let Some(installer) = &mut self.command_reference.dotfiles {
                            installer.status = Some(error);
                            installed.ticket = Arc::new(());
                            installer.installation = Some(installed);
                        }
                    }
                }
            }
            Action::Close if !installer.applying() => {
                let origin = installer.draft.as_ref().map(|draft| draft.id);
                panel.dotfiles = None;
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
            _ => {}
        }
    }
}

fn check_integration(bundle: &DotfileBundle, shell: DotfileShell) -> Result<(), String> {
    let expected = DotfileBundle::shell_integration(shell).map_err(|error| error.to_string())?;
    if *bundle != expected {
        return Err(
            "The local integration file changed. Check the file before reviewing again.".into(),
        );
    }
    Ok(())
}

fn decode<T: serde::de::DeserializeOwned>(
    result: Result<serde_json::Value, String>,
) -> Result<T, String> {
    serde_json::from_value(result?).map_err(|error| format!("Reading the dotfiles report: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_installation_that_kept_extra_content_needs_an_export() {
        let mut applied: Applied = decode(Ok(serde_json::json!({
            "changed_files": [], "bundle_sha256": "combined"
        })))
        .unwrap();
        assert_eq!(applied.merged_version(), None);
        applied.integration_sha256 = Some("script".into());
        // An idempotent Apply still offers a copy of the combined version.
        assert_eq!(applied.merged_version().as_deref(), Some("combined"));
        applied.bundle_sha256 = Some("script".into());
        assert_eq!(applied.merged_version(), None);
        applied.bundle_sha256 = None;
        assert_eq!(applied.merged_version(), None);
    }

    #[test]
    fn saving_keeps_the_shell_check_until_another_review_starts() {
        let target = ToolPane {
            pane: 1,
            generation: 3,
        };
        let mut installer = Installer::new(target, "alice@host".into(), None, None);
        installer.installation = Some(Installation {
            ticket: Arc::new(()),
            check_shell: Some(DotfileShell::Zsh),
            merged: Some("combined".into()),
        });
        let save = installer.begin(Work::SaveVersion);
        assert!(installer.applying());
        assert!(!installer.finish(&Arc::new(()), Work::SaveVersion));
        assert!(installer.finish(&save, Work::SaveVersion));
        assert_eq!(
            installer.installation.as_ref().unwrap().check_shell,
            Some(DotfileShell::Zsh)
        );
        installer.begin(Work::Preview);
        assert!(installer.installation.is_none());
    }

    #[test]
    fn integration_rechecks_the_whole_script_including_other_shells() {
        let mut bundle = DotfileBundle::shell_integration(DotfileShell::Bash).unwrap();
        assert!(check_integration(&bundle, DotfileShell::Bash).is_ok());
        assert!(check_integration(&bundle, DotfileShell::Zsh).is_err());
        bundle.fish = Some("echo extra".into());
        assert!(check_integration(&bundle, DotfileShell::Bash).is_err());
    }

    #[test]
    fn replacing_a_preview_retires_its_apply_button_even_for_an_identical_plan() {
        let plan = || {
            decode::<Box<Review>>(Ok(serde_json::json!({
            "home": "/home/alice", "files": [], "supports_atomic_replace": true, "review": "same"
        }))).unwrap()
        };
        let target = ToolPane {
            pane: 1,
            generation: 3,
        };
        let mut installer = Installer::new(target, "alice@host".into(), None, None);
        assert!(!installer.can_refresh(2, target));
        let first = plan();
        let ticket = first.ticket.clone();
        installer.review = Some(first);
        assert!(installer.reviewed_work(&ticket) == Some(Work::Apply));
        installer.review = Some(plan());
        assert!(installer.reviewed_work(&ticket).is_none());
    }
}
