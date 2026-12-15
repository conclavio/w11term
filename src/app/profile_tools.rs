use super::command_reference::ToolPane;
use super::profile_dotfiles::account::{self, Account, Section};
pub use super::profile_field::Field;
use super::profile_field::{Issue, Problem};
use super::*;
use std::path::PathBuf;
use w11term::{
    options::{ToolPath, ToolSync},
    sftp::{
        BuiltinPreparation, DotfileShell, ToolBundlePreset, UtilityArchitecture, UtilityBundle,
        UtilityTool, builtin_tool_names, prepare_builtin_selection_with_progress,
    },
};

mod builtins;
mod connected;
pub(super) use connected::ConnectedReview;
mod local_bundle;
mod review;

pub(super) fn architecture_label(architecture: UtilityArchitecture) -> &'static str {
    match architecture {
        UtilityArchitecture::X86_64 => "x86-64",
        UtilityArchitecture::Aarch64 => "ARM64",
    }
}

const TITLE: &str = "SSH tools";
const PATH_MODES: [&str; 4] = [
    "Manual PATH setup",
    "Manage Bash PATH",
    "Manage Zsh PATH",
    "Manage Fish PATH",
];

#[derive(Clone)]
pub enum Action {
    UseAccount(Account),
    Resolved(Arc<()>, Account, Result<String, String>),
    Expanded(bool),
    RevealSetup(ToolPane),
    Text(Field, String),
    PathMode(Option<usize>),
    FollowManifest(bool),
    Reuse(Arc<profile_field::saved::Saved>),
    Browse,
    Picked(Arc<()>, Result<Option<String>, String>),
    Preset(Option<usize>),
    Tool(&'static str, bool),
    Starter(ToolBundlePreset, BuiltinPreparation),
    ReviewPreset(ToolBundlePreset, ToolPane),
    CancelStarter(Arc<()>),
    StarterFinished(Arc<()>, Result<(String, String), String>),
    Local(local_bundle::Action),
    Review,
    ReviewConnected(ToolPane),
    Reviewed(Arc<()>, Result<Arc<ReviewedBundle>, String>),
    Approve(Arc<ReviewedBundle>),
    Disable,
}

pub struct ReviewedBundle {
    approval: Box<ToolSync>,
    manifest_sha256: String,
    tools: Vec<UtilityTool>,
}

impl ReviewedBundle {
    fn from_manifest(
        mut settings: Box<ToolSync>,
        bundle: UtilityBundle,
        digest: String,
        follow_manifest: bool,
    ) -> Arc<Self> {
        settings.manifest_sha256 = (!follow_manifest).then(|| digest.clone());
        settings.name = bundle.name;
        settings.bin_directory = bundle.bin_directory;
        Arc::new(Self {
            approval: settings,
            manifest_sha256: digest,
            tools: bundle.tools,
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct Editor {
    expanded: bool,
    setup_anchor: ElementRef<Grid>,
    bundle: String,
    reused: Option<Arc<profile_field::saved::Saved>>,
    home: String,
    fingerprint: String,
    zdotdir: String,
    fish_config_dir: String,
    path_shell: Option<DotfileShell>,
    follow_manifest: bool,
    approved: Option<Box<ToolSync>>,
    reviewed: Option<Arc<ReviewedBundle>>,
    // An SSH plan can offer the local manifest for approval without becoming
    // a local review pin or changing the installer snapshot it came from.
    ssh_reviewed: Option<Arc<ReviewedBundle>>,
    work: Option<Arc<()>>,
    preset: ToolBundlePreset,
    starter: Option<builtins::Pending>,
    prepared: Option<(PathBuf, String)>,
    local: Option<local_bundle::Editor>,
    feedback: Option<String>,
    issue: Option<Issue>,
    lookup: Option<Arc<()>>,
    review_after_lookup: Option<Arc<()>>,
}

impl Editor {
    pub(super) fn can_open_setup(&self) -> bool {
        self.idle() && self.local.is_none()
    }

    pub(super) fn open_setup(
        &mut self,
        id: TabId,
        source: ToolPane,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        self.expanded = true;
        let reveal = move || Message::ProfileTools(id, Action::RevealSetup(source));
        ctx.sender().send(reveal());
        ctx.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(350));
            reveal()
        });
    }

    pub(super) fn account_fields(&mut self) -> account::Fields<'_> {
        account::Fields {
            home: &mut self.home,
            fingerprint: &mut self.fingerprint,
            lookup: &mut self.lookup,
            feedback: &mut self.feedback,
            issue: &mut self.issue,
            busy: self.work.is_some() || self.starter.is_some() || self.local.is_some(),
        }
    }

    pub(super) fn invalidate_review(&mut self) {
        self.reviewed = None;
        self.ssh_reviewed = None;
    }

    pub(in crate::app) fn set_ssh_review(&mut self, review: Option<Arc<ReviewedBundle>>) {
        self.ssh_reviewed = review.filter(|_| self.reviewed.is_none());
    }

    pub(super) fn can_check_home<T>(&self, home: &account::Home<T>) -> bool {
        self.expanded && self.can_open_setup() && home.matches(&self.home)
    }

    pub(super) fn reveal_issue(&self, token: &Arc<()>) -> Option<&ElementRef<TextBox>> {
        if !self.expanded || self.local.is_some() {
            return None;
        }
        self.issue.as_ref()?.target(token)
    }

    fn idle(&self) -> bool {
        self.work.is_none() && self.starter.is_none() && self.lookup.is_none()
    }

    pub(super) fn differs_from(&self, base: &Self) -> bool {
        self.local.is_some()
            || self.starter.is_some()
            || self.bundle != base.bundle
            || self.reused != base.reused
            || self.home != base.home
            || self.fingerprint != base.fingerprint
            || self.zdotdir != base.zdotdir
            || self.fish_config_dir != base.fish_config_dir
            || self.path_shell != base.path_shell
            || self.follow_manifest != base.follow_manifest
            || self.approved != base.approved
            || self.preset != base.preset
    }

    pub(super) fn new(approved: Option<Box<ToolSync>>) -> Self {
        let Some(settings) = approved.as_ref() else {
            return Self::default();
        };
        let path = settings.add_to_path.as_ref();
        Self {
            bundle: settings.bundle.to_string_lossy().into_owned(),
            preset: ToolBundlePreset::from_managed_path(&settings.bundle).unwrap_or_default(),
            home: settings.home.clone(),
            fingerprint: settings.fingerprint.clone(),
            zdotdir: path
                .and_then(|path| path.zdotdir.clone())
                .unwrap_or_default(),
            fish_config_dir: path
                .and_then(|path| path.fish_config_dir.clone())
                .unwrap_or_default(),
            path_shell: path.map(|path| path.shell),
            follow_manifest: settings.manifest_sha256.is_none(),
            approved,
            ..Self::default()
        }
    }

    pub(super) fn approval(&self) -> Option<Box<ToolSync>> {
        self.approved.clone()
    }

    pub(super) fn adopt_rollout(&mut self, before: &ToolSync, after: &ToolSync, base: &Path) {
        if self.approved.as_deref() != Some(before) {
            return;
        }
        self.approved = Some(Box::new(after.clone()));
        if base.join(self.bundle.trim()) == before.bundle
            && self.starter.is_none()
            && self.local.is_none()
        {
            if self.preset
                == ToolBundlePreset::from_managed_path(&before.bundle).unwrap_or_default()
            {
                self.preset =
                    ToolBundlePreset::from_managed_path(&after.bundle).unwrap_or_default();
            }
            self.bundle = after.bundle.to_string_lossy().into_owned();
            self.edited();
        }
    }

    fn candidate(&self, draft: &ProfileDraft, base: &Path) -> Result<ToolSync, Problem> {
        let profile_field::Destination {
            host,
            user,
            port,
            fingerprint,
            home,
        } = profile_field::destination(
            draft,
            &self.fingerprint,
            &self.bundle,
            "Choose an SSH tool bundle",
            &self.home,
        )?;
        let add_to_path = self
            .path_shell
            .map(|shell| -> Result<_, Problem> {
                let (zdotdir, fish_config_dir) =
                    profile_field::startup(shell, &self.zdotdir, &self.fish_config_dir)?;
                Ok(ToolPath {
                    shell,
                    zdotdir,
                    fish_config_dir,
                })
            })
            .transpose()?;
        Ok(ToolSync {
            bundle: base.join(self.bundle.trim()),
            manifest_sha256: None,
            name: String::new(),
            bin_directory: String::new(),
            host,
            user,
            port,
            fingerprint,
            home,
            add_to_path,
        })
    }

    fn agrees(&self, scope: &ToolSync, draft: &ProfileDraft, base: &Path) -> bool {
        if self.follow_manifest != scope.manifest_sha256.is_none() {
            return false;
        }
        self.candidate(draft, base).is_ok_and(|mut current| {
            current.manifest_sha256.clone_from(&scope.manifest_sha256);
            current.name.clone_from(&scope.name);
            current.bin_directory.clone_from(&scope.bin_directory);
            current == *scope
        })
    }

    fn matching_review(&self, draft: &ProfileDraft, base: &Path) -> Option<&Arc<ReviewedBundle>> {
        self.reviewed
            .as_ref()
            .or_else(|| {
                self.ssh_reviewed
                    .as_ref()
                    .filter(|_| !draft.one_time_setup())
            })
            .filter(|review| self.agrees(&review.approval, draft, base))
    }

    fn approve(draft: &mut ProfileDraft, base: &Path, offered: &Arc<ReviewedBundle>) -> bool {
        let editor = &draft.tool_bundle;
        if draft.one_time_setup()
            || !editor.expanded
            || !editor.can_open_setup()
            || !editor
                .matching_review(draft, base)
                .is_some_and(|current| Arc::ptr_eq(current, offered))
        {
            return false;
        }
        let editor = &mut draft.tool_bundle;
        editor.approved = Some(offered.approval.clone());
        editor.invalidate_review();
        editor.reused = None;
        editor.feedback = None;
        draft.saved = false;
        true
    }

    fn approval_hint(&self, draft: &ProfileDraft, base: &Path, approved: bool) -> &'static str {
        if self.lookup.is_some() {
            return "Wait for the SFTP home check to finish.";
        }
        if self.work.is_some() || self.starter.is_some() {
            return "Finish selecting or checking the tool manifest before approving sync.";
        }
        if self.bundle.trim().is_empty() {
            return "Choose or create a tool manifest before reviewing it for sync.";
        }
        if approved {
            return "Tool sync is approved. Review the manifest again to update the approval.";
        }
        match self.candidate(draft, base) {
            Err(Problem::Address(_)) => {
                "Check the SSH host, user and port before reviewing tool sync."
            }
            Err(Problem::Input(Field::Fingerprint, _)) => {
                "Verify the account’s SSH host key before reviewing tool sync."
            }
            Err(Problem::Input(Field::Home, _)) => {
                "Check the account’s SFTP home before reviewing tool sync."
            }
            Err(Problem::Input(_, _)) => {
                "Check the shell startup directory before reviewing tool sync."
            }
            Ok(_) => {
                "Choose Review locally to check the manifest for sync, or finish a ready plan with Review on SSH."
            }
        }
    }

    fn reused_for(&self, path: &Path) -> Option<Arc<profile_field::saved::Saved>> {
        self.reused
            .as_ref()
            .filter(|source| profile_field::same_manifest_path(Path::new(&source.path), path))
            .cloned()
    }

    fn edited(&mut self) {
        self.cancel_preset_review();
        self.invalidate_review();
        self.work = None;
        self.lookup = None;
        self.review_after_lookup = None;
        self.issue = None;
        self.feedback = None;
    }

    fn stage_snapshot(
        draft: &mut ProfileDraft,
        manifest: &Path,
        home: &str,
        endpoint: (&str, &str, u16, &str),
    ) -> anyhow::Result<()> {
        let fingerprint = profile_dotfiles::snapshot_fingerprint(draft, home, endpoint)?;
        let editor = &mut draft.tool_bundle;
        anyhow::ensure!(
            editor.idle() && editor.local.is_none(),
            "Finish the open SSH tool edit before selecting the saved bundle"
        );
        editor.edited();
        editor.expanded = true;
        editor.reused = None;
        editor.bundle = manifest.to_string_lossy().into_owned();
        editor.home = home.into();
        editor.fingerprint = fingerprint;
        Ok(())
    }

    pub(super) fn view(
        &self,
        id: TabId,
        draft: &ProfileDraft,
        base: &Path,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if let Some(local) = &self.local {
            return self.expander(id, local.view(id, ctx), ctx);
        }
        let send =
            |action: Action| ctx.callback(move |_| Message::ProfileTools(id, action.clone()));
        let field = |which, label: &str, value: &str, hint: &str| {
            profile_field::row(
                &self.issue,
                which,
                label,
                value,
                hint,
                ctx.callback(move |text| Message::ProfileTools(id, Action::Text(which, text))),
            )
        };
        let one_time = draft.one_time_setup();
        let reviewed = self.matching_review(draft, base);
        let approved = self
            .approved
            .as_ref()
            .filter(|settings| !one_time && self.agrees(settings, draft, base));
        let status = if let Some(starter) = &self.starter {
            starter.status()
        } else if let Some(feedback) = &self.feedback {
            feedback.clone()
        } else if let Some(review) = reviewed {
            let settings = &review.approval;
            format!(
                "{} → {}@{}:{} · {}/{}",
                settings.name,
                settings.user,
                settings.host,
                settings.port,
                settings.home.trim_end_matches('/'),
                settings.bin_directory
            )
        } else if one_time {
            String::new()
        } else if let Some(settings) = approved {
            format!("Approved tool bundle: {}", settings.name)
        } else if self.approved.is_some() {
            "Review the edited settings before approving them".into()
        } else {
            "Tool sync off".into()
        };
        let idle = self.idle();
        let pin_status = match (reviewed.map(|review| &review.approval), approved) {
            (Some(settings), _) => settings
                .manifest_sha256
                .as_ref()
                .map(|digest| format!("Reviewed manifest SHA-256 {digest}")),
            (None, Some(settings)) => Some(settings.manifest_sha256.as_ref().map_or_else(
                || "Tool sync follows changes to the manifest file.".into(),
                |digest| format!("Pinned manifest SHA-256 {digest}"),
            )),
            (None, None) => None,
        };
        let custom = match &self.preset {
            ToolBundlePreset::Custom(names) => Some(names),
            _ => None,
        };
        let account = self.expanded.then(|| app.dotfile_account(draft)).flatten();
        let presets = self.show_presets(one_time);
        let reuse = if self.expanded && self.bundle.trim().is_empty() {
            profile_field::reuse_menu(app, id, profile_field::saved::Kind::Tools, idle, ctx)
        } else {
            None
        };
        let mut fields = vec![
            KeyedView::new(
                "bundle",
                Grid::new().element_ref(&self.setup_anchor).children((field(
                    Field::Bundle,
                    "Tool bundle manifest",
                    &self.bundle,
                    "Windows path to a bundle JSON file",
                ),)),
            ),
            KeyedView::new(
                "bundle-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        profile_field::bundle_button(
                            app,
                            "Browse for tool bundle",
                            "Browse…",
                            "\u{e8e5}",
                            idle,
                            send(Action::Browse),
                        ),
                        profile_field::bundle_button(
                            app,
                            "Create bundle from local tools",
                            "Create…",
                            "\u{e710}",
                            idle,
                            send(Action::Local(local_bundle::Action::Open)),
                        ),
                        profile_field::revise_or_reuse(reuse, || {
                            profile_field::bundle_button(
                                app,
                                "Revise selected tool bundle",
                                "Revise…",
                                "\u{e70f}",
                                idle && !self.bundle.trim().is_empty(),
                                send(Action::Local(local_bundle::Action::Revise)),
                            )
                        }),
                    )),
            ),
        ];
        if presets {
            let target = account
                .as_ref()
                .and_then(|login| self.preset_pane(draft, login))
                .filter(|&target| app.command_reference.can_review_tools(id, target));
            fields.push(KeyedView::new(
                "builtin",
                self.preset_row(id, one_time, target, ctx),
            ));
        } else {
            fields.push(KeyedView::new(
                "selected-manifest",
                TextBlock::new()
                    .text("Clear the manifest path to choose a built-in preset.")
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if let Some(work) = &self.starter
            && work.preparation != BuiltinPreparation::ManifestOnly
        {
            fields.push(KeyedView::new("preset-progress", work.task.view()));
        }
        if let Some(selected) = custom.filter(|_| presets) {
            let names = builtin_tool_names();
            let columns = 3;
            fields.push(KeyedView::new(
                "custom-tools",
                Grid::new()
                    .columns(vec![GridLength::Star(1.0); columns])
                    .rows(vec![GridLength::Auto; names.len().div_ceil(columns)])
                    .column_spacing(8.0)
                    .keyed_children(names.iter().enumerate().map(|(index, name)| {
                        let name = name.as_str();
                        KeyedView::new(
                            name,
                            CheckBox::new()
                                .grid_row((index / columns) as i32)
                                .grid_column((index % columns) as i32)
                                .automation_name(format!("Include {name}"))
                                .is_enabled(idle)
                                .is_checked(selected.contains(name))
                                .on_is_checked_changed(ctx.callback(move |value| {
                                    Message::ProfileTools(id, Action::Tool(name, value))
                                }))
                                .content(name),
                        )
                    })),
            ));
        }
        if !one_time {
            fields.extend([
                KeyedView::new(
                    "home",
                    field(
                        Field::Home,
                        "Tool bundle SFTP home",
                        &self.home,
                        "/home/operator",
                    ),
                ),
                KeyedView::new(
                    "fingerprint",
                    field(
                        Field::Fingerprint,
                        "Tool bundle host-key fingerprint",
                        &self.fingerprint,
                        "Uses the profile host fingerprint when blank",
                    ),
                ),
            ]);
        }
        let login = account::Offer {
            section: Section::Tools,
            bundle: &self.bundle,
            home: &self.home,
            fingerprint: &self.fingerprint,
            busy: !idle,
            looking_up: self.lookup.is_some(),
        }
        .show(&mut fields, draft, account.as_ref(), id, ctx);
        fields.push(KeyedView::new(
            "path",
            StackPanel::new().spacing(4.0).children((
                TextBlock::new().text("Shell PATH"),
                ComboBox::new()
                    .automation_name("Tool bundle shell PATH")
                    .items_source(PATH_MODES)
                    .selected_index(self.path_shell.map_or(0, |shell| shell.menu_index() + 1))
                    .on_selection_changed(
                        ctx.callback(move |index| {
                            Message::ProfileTools(id, Action::PathMode(index))
                        }),
                    ),
            )),
        ));
        if self.path_shell == Some(DotfileShell::Zsh) {
            fields.push(KeyedView::new(
                "zdotdir",
                field(
                    Field::Zdotdir,
                    "Tool PATH Zsh startup directory",
                    &self.zdotdir,
                    "Relative to the remote home",
                ),
            ));
        } else if self.path_shell == Some(DotfileShell::Fish) {
            fields.push(KeyedView::new(
                "fish-config-dir",
                field(
                    Field::FishConfigDir,
                    "Tool PATH Fish configuration directory",
                    &self.fish_config_dir,
                    "Relative to the remote home",
                ),
            ));
        }
        let mut previews = vec![KeyedView::new(
            "local",
            Button::new()
                .automation_name("Review tool bundle")
                .is_enabled(
                    idle && login.is_none()
                        && (!one_time
                            || (!self.bundle.trim().is_empty()
                                && !self.home.trim().is_empty()
                                && !self.fingerprint.trim().is_empty())),
                )
                .on_click(send(Action::Review))
                .content("Review locally"),
        )];
        if let Some(target) = account.as_ref().and_then(|offer| self.review_pane(offer)) {
            previews.push(KeyedView::new(
                "connected",
                Button::new()
                    .automation_name("Review tools on connected SSH")
                    .is_enabled(idle && draft.save_blocker().is_none())
                    .on_click(send(Action::ReviewConnected(target)))
                    .content("Review on SSH…"),
            ));
            fields.push(KeyedView::new(
                "connected-help",
                TextBlock::new()
                    .text(if one_time {
                        "Review on SSH checks which builds can run on this host and where they will be installed."
                    } else {
                        "A ready SSH plan lets you install once or approve the same manifest for sync."
                    })
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        fields.extend(login);
        fields.push(KeyedView::new(
            "review",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .keyed_children(previews),
        ));
        if !one_time {
            let mut approve = Button::new().is_enabled(idle && reviewed.is_some());
            if idle && let Some(review) = reviewed {
                approve = approve.on_click(send(Action::Approve(review.clone())));
            } else {
                fields.push(KeyedView::new(
                    "approval-hint",
                    TextBlock::new()
                        .text(self.approval_hint(draft, base, approved.is_some()))
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            fields.extend([
                KeyedView::new(
                    "follow-manifest",
                    CheckBox::new()
                        .automation_name("Follow changes to the tool manifest")
                        .is_checked(self.follow_manifest)
                        .is_enabled(idle)
                        .on_is_checked_changed(ctx.callback(move |follow| {
                            Message::ProfileTools(id, Action::FollowManifest(follow))
                        }))
                        .content("Follow changes to the tool manifest"),
                ),
                KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            approve.content("Approve tool sync"),
                            Button::new()
                                .is_enabled(self.approved.is_some())
                                .on_click(send(Action::Disable))
                                .content("Disable tool sync"),
                        )),
                ),
            ]);
        }
        if !status.is_empty() {
            fields.push(KeyedView::new(
                "status",
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if let Some(pin_status) = pin_status {
            fields.push(KeyedView::new(
                "manifest-pin-status",
                TextBlock::new()
                    .text(pin_status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if let Some(review) = reviewed {
            fields.extend(review.tools.iter().map(review::tool_view));
        }
        self.expander(
            id,
            StackPanel::new().spacing(8.0).keyed_children(fields),
            ctx,
        )
    }

    fn expander(&self, id: TabId, content: View, ctx: &ViewContext<TerminalApp>) -> View {
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                ctx.callback(move |expanded| Message::ProfileTools(id, Action::Expanded(expanded))),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(TITLE)),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }
}

impl TerminalApp {
    pub(super) fn open_tool_snapshot_profile(
        &mut self,
        profile: String,
        manifest: &Path,
        home: &str,
        connection: &w11term::ssh::ConnectionShare,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((id, draft)) = self.open_profile_for_snapshot(&profile, ctx) else {
            return;
        };
        match Editor::stage_snapshot(draft, manifest, home, connection.verified_endpoint()) {
            Ok(()) => self.edit_profile_tools(id, Action::Review, ctx),
            Err(error) => draft.error = Some(format!("{error:#}")),
        }
    }

    pub(super) fn edit_profile_tools(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if let Action::UseAccount(offered) = action {
            return self.use_profile_account(id, Section::Tools, offered, ctx);
        }
        if let Action::Resolved(ticket, offered, result) = action {
            return self.finish_tool_lookup(id, &ticket, &offered, result, ctx);
        }
        if let Action::ReviewConnected(target) = action {
            return self.review_connected_tools(id, target, ctx);
        }
        if let Action::StarterFinished(ticket, result) = action {
            return self.finish_tool_preset(id, &ticket, result, ctx);
        }
        let (action, review) = match action {
            Action::ReviewPreset(preset, target) => {
                if !self.can_review_tool_preset(id, target) {
                    return;
                }
                (
                    Action::Starter(preset.clone(), BuiltinPreparation::ManifestOnly),
                    Some((preset, target)),
                )
            }
            action => (action, None),
        };
        let active = self.tabs.active_id() == Some(id);
        let owner = self.keyboard.hwnd().map(|handle| handle.0 as usize);
        let catalog = self.store.path();
        let base = catalog.parent().unwrap_or(Path::new("."));
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let one_time = draft.one_time_setup();
        if one_time
            && matches!(
                action,
                Action::FollowManifest(_) | Action::Approve(_) | Action::Disable
            )
        {
            return;
        }
        if let Action::Local(action) = action {
            if draft.tool_bundle.lookup.is_some() {
                return;
            }
            let saving = one_time
                && draft.tool_bundle.local.is_some()
                && matches!(action, local_bundle::Action::Saved(..));
            draft
                .tool_bundle
                .edit_local_bundle(id, action, owner, catalog, ctx);
            if saving && draft.tool_bundle.local.is_none() {
                draft.tool_bundle.feedback =
                    Some("Bundle saved. Choose Review on SSH to check it on this host.".into());
            }
            return;
        }
        if draft.tool_bundle.local.is_some() && !matches!(action, Action::Expanded(_)) {
            return;
        }
        match action {
            Action::Local(_)
            | Action::UseAccount(_)
            | Action::Resolved(..)
            | Action::ReviewPreset(..)
            | Action::StarterFinished(..)
            | Action::ReviewConnected(_) => {
                unreachable!("handled above")
            }
            Action::Expanded(expanded) => {
                if !expanded {
                    draft.tool_bundle.cancel_preset_review();
                }
                draft.tool_bundle.expanded = expanded;
            }
            Action::RevealSetup(source) => {
                let editor = &draft.tool_bundle;
                if active
                    && editor.expanded
                    && editor.can_open_setup()
                    && draft.setup_source == Some((Section::Tools, source))
                {
                    let _ = editor.setup_anchor.request_bring_into_view();
                }
            }
            Action::FollowManifest(follow) => {
                let editor = &mut draft.tool_bundle;
                if editor.follow_manifest != follow {
                    editor.follow_manifest = follow;
                    editor.edited();
                }
            }
            Action::PathMode(Some(index)) if index < PATH_MODES.len() => {
                let shell = index.checked_sub(1).map(|index| DotfileShell::ALL[index]);
                if draft.tool_bundle.path_shell != shell {
                    draft.tool_bundle.path_shell = shell;
                    draft.tool_bundle.edited();
                }
            }
            Action::PathMode(_) => (),
            Action::Preset(Some(index))
                if draft.tool_bundle.idle() && draft.tool_bundle.show_presets(one_time) =>
            {
                let editor = &mut draft.tool_bundle;
                if index == editor.preset.index() {
                    return;
                }
                editor.preset = match index {
                    0 => ToolBundlePreset::Essentials,
                    1 => ToolBundlePreset::Admin,
                    2 => match ToolBundlePreset::from_managed_path(Path::new(&editor.bundle)) {
                        Some(preset @ ToolBundlePreset::Custom(_)) => preset,
                        _ => ToolBundlePreset::Custom(Default::default()),
                    },
                    _ => return,
                };
                editor.edited();
            }
            Action::Preset(_) => (),
            Action::Tool(name, checked) => {
                let editor = &mut draft.tool_bundle;
                if editor.idle()
                    && editor.show_presets(one_time)
                    && let ToolBundlePreset::Custom(names) = &mut editor.preset
                {
                    let changed = if checked {
                        names.insert(name.to_owned())
                    } else {
                        names.remove(name)
                    };
                    if changed {
                        editor.edited();
                    }
                }
            }
            Action::Text(field, value) => {
                let editor = &mut draft.tool_bundle;
                let slot = match field {
                    Field::Bundle => &mut editor.bundle,
                    Field::Home => &mut editor.home,
                    Field::Fingerprint => &mut editor.fingerprint,
                    Field::Zdotdir => &mut editor.zdotdir,
                    Field::FishConfigDir => &mut editor.fish_config_dir,
                };
                if *slot != value {
                    *slot = value;
                    editor.edited();
                    if matches!(field, Field::Bundle)
                        && let Some(work) = editor.starter.take()
                    {
                        work.task.cancel();
                    }
                }
            }
            Action::Reuse(item) => {
                if !active
                    || !draft.tool_bundle.expanded
                    || !draft.tool_bundle.can_open_setup()
                    || !draft.tool_bundle.bundle.trim().is_empty()
                {
                    return;
                }
                if let Err(error) =
                    item.recheck(&self.store, draft, profile_field::saved::Kind::Tools)
                {
                    draft.tool_bundle.feedback = Some(error);
                    return;
                }
                let editor = &mut draft.tool_bundle;
                editor.edited();
                editor.bundle.clone_from(&item.path);
                editor.preset =
                    ToolBundlePreset::from_managed_path(Path::new(&item.path)).unwrap_or_default();
                editor.follow_manifest = false;
                editor.reused = Some(item);
            }
            Action::Browse if draft.tool_bundle.idle() => {
                let Some(owner) = owner else { return };
                let text = draft.tool_bundle.bundle.trim();
                let current: PathBuf = if text.is_empty() {
                    catalog.into()
                } else {
                    base.join(text)
                };
                let request = Arc::new(());
                draft.tool_bundle.work = Some(request.clone());
                let rejected = Message::ProfileTools(
                    id,
                    Action::Picked(request.clone(), Err("File picker unavailable".into())),
                );
                ctx.spawn_background_with_rejection(
                    move |cancel| {
                        let result = (|| -> anyhow::Result<Option<String>> {
                            if cancel.is_cancelled() {
                                return Ok(None);
                            }
                            let selected = file_picker::pick(
                                owner,
                                file_picker::Purpose::ToolBundle(current),
                            )?;
                            selected
                                .map(|file| {
                                    file.path.into_os_string().into_string().map_err(|_| {
                                        anyhow::anyhow!(
                                            "The selected path cannot be represented as text"
                                        )
                                    })
                                })
                                .transpose()
                        })()
                        .map_err(|error| format!("{error:#}"));
                        Message::ProfileTools(id, Action::Picked(request, result))
                    },
                    rejected,
                );
            }
            Action::CancelStarter(ticket) => {
                let editor = &mut draft.tool_bundle;
                if let Some(work) = editor
                    .starter
                    .take_if(|work| Arc::ptr_eq(&work.ticket, &ticket))
                {
                    work.task.cancel();
                    editor.feedback = Some(if work.review.is_some() {
                        "Preset review cancelled".into()
                    } else {
                        "Tool download cancelled".into()
                    });
                }
            }
            Action::Starter(preset, preparation)
                if active && draft.tool_bundle.can_start_preset(one_time, &preset) =>
            {
                let editor = &mut draft.tool_bundle;
                editor.feedback = None;
                let request = Arc::new(());
                let rejected = Message::ProfileTools(
                    id,
                    Action::StarterFinished(
                        request.clone(),
                        Err(if review.is_some() {
                            "Preset review unavailable".into()
                        } else {
                            "Tool download unavailable".into()
                        }),
                    ),
                );
                let work_request = request.clone();
                let progress = tool_download::Progress::default();
                let reporter = progress.clone();
                let task = ctx.spawn_background_with_rejection(
                    move |cancel| {
                        let result = prepare_builtin_selection_with_progress(
                            &preset,
                            preparation,
                            || cancel.is_cancelled() || reporter.cancel.is_cancelled(),
                            |current, total, name, arch| {
                                reporter.preparing(current, total, name, arch)
                            },
                        )
                        .and_then(|(path, digest)| {
                            path.into_os_string()
                                .into_string()
                                .map(|path| (path, digest))
                                .map_err(|_| {
                                    anyhow::anyhow!(
                                        "The starter manifest path cannot be represented as text"
                                    )
                                })
                        })
                        .map_err(|error| format!("{error:#}"));
                        Message::ProfileTools(id, Action::StarterFinished(work_request, result))
                    },
                    rejected,
                );
                editor.starter = Some(builtins::Pending {
                    ticket: request,
                    task: Arc::new(tool_download::Running::new(task, progress)),
                    preparation,
                    review,
                });
            }
            Action::Review if draft.tool_bundle.idle() => {
                draft.tool_bundle.edited();
                let settings = match draft.tool_bundle.candidate(draft, base) {
                    Ok(settings) => Box::new(settings),
                    Err(Problem::Address(error)) => {
                        draft.report_problem(id, error, ctx);
                        return;
                    }
                    Err(Problem::Input(field, reason)) => {
                        let issue = Issue::new(field, reason);
                        let token = issue.token.clone();
                        draft.tool_bundle.issue = Some(issue);
                        if active && draft.tool_bundle.expanded {
                            profile_form::schedule_reveal(id, token, true, ctx);
                        }
                        return;
                    }
                };
                let request = Arc::new(());
                draft.tool_bundle.work = Some(request.clone());
                let follow_manifest = draft.tool_bundle.follow_manifest;
                let reused = draft.tool_bundle.reused_for(&settings.bundle);
                let prepared = draft.tool_bundle.prepared_pin(&settings.bundle);
                let rejected = Message::ProfileTools(
                    id,
                    Action::Reviewed(request.clone(), Err("Bundle review unavailable".into())),
                );
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let result = UtilityBundle::load_with_manifest_sha256(&settings.bundle)
                            .map_err(|error| format!("{error:#}"))
                            .and_then(move |(bundle, digest)| {
                                builtins::check_pin(prepared.as_deref(), &digest)?;
                                if let Some(source) = reused {
                                    source.check_tools(&bundle, &digest)?;
                                }
                                Ok(ReviewedBundle::from_manifest(
                                    settings,
                                    bundle,
                                    digest,
                                    follow_manifest,
                                ))
                            });
                        Message::ProfileTools(id, Action::Reviewed(request, result))
                    },
                    rejected,
                );
            }
            Action::Picked(request, result) => {
                let editor = &mut draft.tool_bundle;
                if editor
                    .work
                    .take_if(|current| Arc::ptr_eq(current, &request))
                    .is_none()
                {
                    return;
                }
                match result {
                    Ok(Some(path)) => {
                        editor.bundle = path;
                        editor.edited();
                    }
                    Ok(None) => (),
                    Err(error) => editor.feedback = Some(error),
                }
            }
            Action::Reviewed(request, result) => {
                if draft
                    .tool_bundle
                    .work
                    .take_if(|current| Arc::ptr_eq(current, &request))
                    .is_none()
                {
                    return;
                }
                match result {
                    Ok(review) if draft.tool_bundle.agrees(&review.approval, draft, base) => {
                        draft.tool_bundle.reviewed = Some(review)
                    }
                    Ok(_) => (),
                    Err(error) => draft.tool_bundle.feedback = Some(error),
                }
            }
            Action::Approve(review) if active => {
                let before = ConnectedReview::from_draft(id, draft, base);
                if Editor::approve(draft, base, &review)
                    && let Some(before) = before
                    && let Some(after) = ConnectedReview::from_draft(id, draft, base)
                {
                    self.command_reference.refresh_tool_approval(&before, after);
                }
            }
            Action::Disable => {
                draft.tool_bundle.edited();
                draft.tool_bundle.approved = None;
                draft.saved = false;
            }
            Action::Browse | Action::Review | Action::Starter(..) | Action::Approve(_) => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_points_to_the_missing_tool_setting_and_edits_cancel_lookup() {
        let mut draft = ProfileDraft {
            host: "ssh.example.test".into(),
            user: "operator".into(),
            port: "22".into(),
            ..Default::default()
        };
        let invalid =
            |draft: &ProfileDraft| match draft.tool_bundle.candidate(draft, Path::new(".")) {
                Err(Problem::Input(field, _)) => field,
                _ => panic!("expected an invalid tool setting"),
            };
        assert_eq!(invalid(&draft), Field::Fingerprint);
        draft.fingerprint = format!("SHA256:{}", "A".repeat(43));
        assert_eq!(invalid(&draft), Field::Bundle);
        draft.tool_bundle.bundle = "tools.json".into();
        assert_eq!(invalid(&draft), Field::Home);
        draft.tool_bundle.home = "/home/operator".into();
        draft.tool_bundle.path_shell = Some(DotfileShell::Fish);
        draft.tool_bundle.fish_config_dir = "/etc".into();
        assert_eq!(invalid(&draft), Field::FishConfigDir);
        draft.tool_bundle.path_shell = Some(DotfileShell::Zsh);
        draft.tool_bundle.zdotdir = "..".into();
        assert_eq!(invalid(&draft), Field::Zdotdir);
        draft.tool_bundle.path_shell = None;
        assert!(draft.tool_bundle.candidate(&draft, Path::new(".")).is_ok());
        draft.tool_bundle.lookup = Some(Arc::new(()));
        assert!(!draft.tool_bundle.idle());
        draft.tool_bundle.edited();
        assert!(draft.tool_bundle.idle());
    }

    #[test]
    fn protect_unapproved_tool_fields_but_ignore_review_feedback() {
        let mut draft = ProfileDraft::default();
        draft.tool_bundle.feedback = Some("review failed".into());
        assert!(!draft.has_changes());
        draft.tool_bundle.bundle = "local-manifest.json".into();
        assert!(draft.has_changes());
        draft.tool_bundle.bundle.clear();
        assert!(!draft.has_changes());
    }

    #[test]
    fn saved_bundle_review_requires_the_same_account_and_host_key() {
        const KEY: &str = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        const OTHER_KEY: &str = "SHA256:BAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let mut draft = ProfileDraft {
            host: "ssh.example.test".into(),
            user: "operator".into(),
            port: "2222".into(),
            fingerprint: KEY.into(),
            ..ProfileDraft::default()
        };
        let manifest = Path::new("snapshot.json");
        let home = "/home/operator";
        for endpoint in [
            ("ssh.example.test", "someone-else", 2222, KEY),
            ("ssh.example.test", "operator", 2223, KEY),
            ("ssh.example.test", "operator", 2222, OTHER_KEY),
        ] {
            assert!(Editor::stage_snapshot(&mut draft, manifest, home, endpoint).is_err());
            assert!(draft.tool_bundle.bundle.is_empty());
        }
        Editor::stage_snapshot(
            &mut draft,
            manifest,
            home,
            ("ssh.example.test", "operator", 2222, KEY),
        )
        .unwrap();
        assert_eq!(draft.tool_bundle.bundle, "snapshot.json");
        assert_eq!(draft.tool_bundle.home, home);
        assert_eq!(draft.tool_bundle.fingerprint, KEY);
        assert!(draft.tool_bundle.expanded);
        assert!(draft.tool_bundle.approved.is_none());
    }
}
