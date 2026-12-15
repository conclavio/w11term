use super::*;
use russh::keys::ssh_key::Fingerprint;
use std::path::PathBuf;
use w11term::{
    options::DotfileSync,
    sftp::{
        DotfileBundle, DotfileShell, ExportedDotfileBundle, select_startup_directory,
        validate_dotfiles_home,
    },
};

use super::command_reference::ToolPane;
pub use super::profile_field::Field;
use super::profile_field::{Issue, Problem};
pub(super) mod account;
mod bundle;
mod connected;
pub(super) use connected::ConnectedReview;
mod login_shell;
mod review;
mod rollout;
mod starter;

const TITLE: &str = "SSH dotfiles";

pub(super) fn startup_fields(
    shell: DotfileShell,
    zdotdir: &str,
    fish_config_dir: &str,
) -> anyhow::Result<(Option<String>, Option<String>)> {
    let zdotdir = zdotdir.trim();
    let fish_config_dir = fish_config_dir.trim();
    let zdotdir = (shell == DotfileShell::Zsh && !zdotdir.is_empty()).then_some(zdotdir);
    let fish_config_dir =
        (shell == DotfileShell::Fish && !fish_config_dir.is_empty()).then_some(fish_config_dir);
    select_startup_directory(shell, zdotdir, fish_config_dir)?;
    Ok((
        zdotdir.map(str::to_owned),
        fish_config_dir.map(str::to_owned),
    ))
}

pub(super) fn approved_fingerprint(entered: &str, profile_pin: &str) -> anyhow::Result<String> {
    let profile_pin = profile_pin.trim();
    let entered = entered.trim();
    let fingerprint = if entered.is_empty() {
        profile_pin
    } else {
        entered
    };
    let Ok(fingerprint @ Fingerprint::Sha256(_)) = fingerprint.parse() else {
        anyhow::bail!("Enter the verified SHA256 host-key fingerprint for this account");
    };
    if let Ok(pin) = profile_pin.parse::<Fingerprint>() {
        anyhow::ensure!(
            pin == fingerprint,
            "The fingerprint must match the profile's host-key pin"
        );
    }
    Ok(fingerprint.to_string())
}

pub(super) fn snapshot_fingerprint(
    draft: &ProfileDraft,
    home: &str,
    endpoint: (&str, &str, u16, &str),
) -> anyhow::Result<String> {
    let fingerprint = profile_fingerprint(draft, endpoint)?;
    validate_dotfiles_home(home)?;
    Ok(fingerprint)
}

fn profile_fingerprint(
    draft: &ProfileDraft,
    (host, user, port, fingerprint): (&str, &str, u16, &str),
) -> anyhow::Result<String> {
    let account = parse_ssh_address(&draft.host, &draft.user, &draft.port)?;
    anyhow::ensure!(
        (account.0.as_str(), account.1.as_str(), account.2) == (host, user, port),
        "This profile's SSH account differs from the verified connection"
    );
    approved_fingerprint(fingerprint, &draft.fingerprint)
}

#[derive(Clone)]
pub enum Starter {
    Local(Option<account::Account>),
    Review(ToolPane),
}

#[derive(Clone)]
pub enum Action {
    RevealSetup(ToolPane),
    CheckShell(ToolPane),
    ShellChecked(Arc<()>, ToolPane, Result<Option<DotfileShell>, ()>),
    Prepare(DotfileShell, Starter),
    Prepared(Arc<()>, Starter, Result<(String, String), String>),
    UseAccount(account::Account),
    Resolved(Arc<()>, account::Account, Result<String, String>),
    Expand(bool),
    Text(Field, String),
    Shell(Option<usize>),
    PinVersion(bool),
    Reuse(Arc<profile_field::saved::Saved>),
    Browse,
    Picked(Arc<()>, Result<Option<PathBuf>, String>),
    Preview,
    ReviewConnected(ToolPane),
    Previewed(Arc<()>, Result<Arc<review::Report>, String>),
    Approve(Option<Arc<DotfileSync>>),
    CancelReplacement,
    Reviewed(Arc<()>, Box<DotfileSync>, Result<Option<String>, String>),
    Bundle(bundle::Action),
    Rollout(rollout::Action),
    Disable,
}

#[derive(Clone, Default)]
pub(super) struct Editor {
    expanded: bool,
    setup_anchor: ElementRef<Grid>,
    bundle: String,
    home: String,
    fingerprint: String,
    zdotdir: String,
    fish_config_dir: String,
    shell: DotfileShell,
    approved: Option<Box<DotfileSync>>,
    login_shell: login_shell::Hint,
    pin_version: bool,
    snapshot_version: Option<String>,
    // Only the built-in action asks for an additive installation. Browsing
    // to a manifest (even the same one) explicitly selects a full bundle.
    integration: bool,
    replacement: Option<Arc<DotfileSync>>,
    reused_pin: Option<(DotfileShell, String, String)>,
    checking: Option<Arc<()>>,
    lookup: Option<Arc<()>>,
    review_after_lookup: Option<Arc<()>>,
    preview: review::Preview,
    browsing: Option<Arc<()>>,
    composer: Option<bundle::Editor>,
    rollout: Option<Box<rollout::Panel>>,
    error: Option<String>,
    issue: Option<Issue>,
}

impl Editor {
    pub(super) fn can_open_setup(&self) -> bool {
        self.can_compose() && self.composer.is_none() && self.rollout.is_none()
    }

    pub(super) fn open_setup(
        &mut self,
        id: TabId,
        source: ToolPane,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        self.expanded = true;
        let reveal = move || Message::ProfileDotfiles(id, Action::RevealSetup(source));
        ctx.sender().send(reveal());
        // The editor and expansion animation can finish in separate layout passes.
        ctx.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(350));
            reveal()
        });
    }

    pub(super) fn reveal_issue(&self, token: &Arc<()>) -> Option<&ElementRef<TextBox>> {
        if !self.expanded || self.composer.is_some() || self.rollout.is_some() {
            return None;
        }
        self.issue.as_ref()?.target(token)
    }

    pub(super) fn differs_from(&self, base: &Self) -> bool {
        self.composer.is_some()
            || self.bundle != base.bundle
            || self.home != base.home
            || self.fingerprint != base.fingerprint
            || self.zdotdir != base.zdotdir
            || self.fish_config_dir != base.fish_config_dir
            || self.shell != base.shell
            || self.approved != base.approved
            || self.pin_version != base.pin_version
            || self.snapshot_version != base.snapshot_version
            || self.reused_pin != base.reused_pin
    }

    pub(super) fn new(approved: Option<Box<DotfileSync>>) -> Self {
        let Some(settings) = &approved else {
            return Self::default();
        };
        Self {
            bundle: settings.bundle.to_string_lossy().into_owned(),
            home: settings.home.clone(),
            fingerprint: settings.fingerprint.clone(),
            zdotdir: settings.zdotdir.clone().unwrap_or_default(),
            fish_config_dir: settings.fish_config_dir.clone().unwrap_or_default(),
            shell: settings.shell,
            pin_version: settings.bundle_sha256.is_some(),
            approved,
            ..Default::default()
        }
    }

    pub(super) fn approval(&self) -> Option<Box<DotfileSync>> {
        self.approved.clone()
    }

    // A text edit or a file picker round trip can spell the same Windows
    // path differently. Keep the source pin for its original shell and file.
    fn snapshot_digest(&self, base: &Path) -> Option<&str> {
        if let Some((shell, path, pin)) = &self.reused_pin
            && *shell == self.shell
            && profile_field::same_manifest_path(Path::new(path), &base.join(self.bundle.trim()))
        {
            return Some(pin);
        }
        self.snapshot_version.as_deref()
    }

    fn select_bundle(&mut self, path: String) {
        self.bundle = path;
        self.reset_bundle_review();
    }

    fn select_shell(&mut self, shell: DotfileShell) {
        if self.shell != shell {
            self.shell = shell;
            // A generated starter is single-shell. Never let switching away
            // and back turn it into an ordinary replacement manifest.
            if self.integration {
                self.bundle.clear();
            }
            self.reset_bundle_review();
        }
    }

    fn reset_bundle_review(&mut self) {
        self.replacement = None;
        self.login_shell = Default::default();
        self.review_after_lookup = None;
        self.snapshot_version = None;
        self.integration = false;
        self.checking = None;
        self.preview = review::Preview::Closed;
        self.issue = None;
        self.error = None;
    }

    fn stage_snapshot(
        draft: &mut ProfileDraft,
        saved: ExportedDotfileBundle,
        zdotdir: Option<String>,
        fish_config_dir: Option<String>,
        endpoint: (&str, &str, u16, &str),
    ) -> anyhow::Result<()> {
        let fingerprint = snapshot_fingerprint(draft, &saved.home, endpoint)?;
        select_startup_directory(saved.shell, zdotdir.as_deref(), fish_config_dir.as_deref())?;
        let path = saved
            .local
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow::anyhow!("The saved path cannot be represented as text"))?;
        let editor = &mut draft.dotfiles;
        anyhow::ensure!(
            editor.checking.is_none() && editor.browsing.is_none() && editor.composer.is_none(),
            "Finish the open dotfiles edit before selecting the saved bundle"
        );
        editor.select_bundle(path);
        editor.reused_pin = None;
        editor.expanded = true;
        editor.home = saved.home;
        editor.fingerprint = fingerprint;
        editor.shell = saved.shell;
        editor.zdotdir = zdotdir.unwrap_or_default();
        editor.fish_config_dir = fish_config_dir.unwrap_or_default();
        editor.pin_version = true;
        editor.snapshot_version = Some(saved.bundle_sha256);
        Ok(())
    }

    fn candidate(&self, draft: &ProfileDraft, base: &Path) -> Result<DotfileSync, Problem> {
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
            "Choose a dotfiles bundle",
            &self.home,
        )?;
        let shell = self.shell;
        let (zdotdir, fish_config_dir) =
            profile_field::startup(shell, &self.zdotdir, &self.fish_config_dir)?;
        Ok(DotfileSync {
            bundle: base.join(self.bundle.trim()),
            shell,
            bundle_sha256: self
                .approved
                .as_ref()
                .filter(|_| self.pin_version)
                .and_then(|approval| approval.bundle_sha256.clone()),
            zdotdir,
            fish_config_dir,
            host,
            user,
            port,
            fingerprint,
            home,
        })
    }

    fn can_compose(&self) -> bool {
        self.browsing.is_none()
            && !self.login_shell.pending()
            && self.checking.is_none()
            && self.lookup.is_none()
            && !self.preview.loading()
    }

    pub(super) fn view(
        &self,
        id: TabId,
        draft: &ProfileDraft,
        base: &Path,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let send =
            |action: Action| ctx.callback(move |_| Message::ProfileDotfiles(id, action.clone()));
        let field = |which: Field, label: &str, value: &str, placeholder: &str| {
            profile_field::row(
                &self.issue,
                which,
                label,
                value,
                placeholder,
                ctx.callback(move |text| Message::ProfileDotfiles(id, Action::Text(which, text))),
            )
        };
        let one_time = draft.one_time_setup();
        let approval = self.approved.as_deref().filter(|_| !one_time);
        let current = approval.is_some_and(|approved| {
            self.pin_version == approved.bundle_sha256.is_some()
                && self
                    .candidate(draft, base)
                    .is_ok_and(|candidate| candidate == *approved)
        });
        let (header, status) = match approval {
            Some(settings) if current => (
                "SSH dotfiles · approved",
                Some(format!(
                    "Approved for {}@{}:{} · {}",
                    settings.user, settings.host, settings.port, settings.home
                )),
            ),
            Some(_) => (
                "SSH dotfiles · review changes",
                Some("Approve the edited dotfiles settings to update the saved approval".into()),
            ),
            None if one_time => (TITLE, None),
            None => (TITLE, Some("Sync off".into())),
        };
        if let Some(composer) = &self.composer {
            return self.section(id, header, composer.view(id, ctx), ctx);
        }
        if let Some(rollout) = &self.rollout {
            return self.section(id, header, rollout.view(id, ctx), ctx);
        }
        let can_compose = self.can_compose();
        let account = self.expanded.then(|| app.dotfile_account(draft)).flatten();
        let offered = account
            .as_ref()
            .filter(|offer| {
                offer.matches(self)
                    && (self.home.trim().is_empty() || self.fingerprint.trim().is_empty())
            })
            .cloned();
        let starter = self.can_prepare();
        let review_target = account
            .as_ref()
            .and_then(|offer| offer.startup_pane(self))
            .filter(|target| {
                draft.setup_source == Some((account::Section::Dotfiles, *target))
                    && draft.save_blocker().is_none()
                    && app.command_reference.can_review_dotfiles(id, *target)
            });
        let mut content = vec![
            KeyedView::new(
                "shell",
                Grid::new().element_ref(&self.setup_anchor).children((StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text("Dotfiles shell"),
                    StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                        ComboBox::new()
                            .automation_name("Dotfiles shell")
                            .items_source(DotfileShell::ALL.map(DotfileShell::label))
                            .selected_index(self.shell.menu_index())
                            .on_selection_changed(ctx.callback(move |index| {
                                Message::ProfileDotfiles(id, Action::Shell(index))
                            })),
                        if starter && one_time {
                            let shell = self.shell;
                            Button::new()
                                .is_enabled(can_compose && review_target.is_some())
                                .on_click(ctx.callback(move |_| match review_target {
                                    Some(target) => Message::ProfileDotfiles(id, Action::Prepare(shell, Starter::Review(target))),
                                    None => Message::ControlIdle,
                                }))
                                .content(format!("Review {} integration…", shell.label()))
                        } else if starter {
                            Button::new().is_enabled(can_compose)
                                .on_click(send(Action::Prepare(self.shell, Starter::Local(offered.clone()))))
                                .content(format!("Set up {} integration", self.shell.label()))
                        } else { View::empty() },
                    )),
                    if starter && one_time {
                        self.login_shell.view(id, review_target, can_compose, ctx)
                    } else { View::empty() },
                    if starter {
                        TextBlock::new().text(if self.checking.is_some() {
                            "Preparing the local shell integration…"
                        } else if one_time && review_target.is_none() {
                            "Check this login, the server key and any custom paths. Finish any open review first."
                        } else if one_time {
                            "Prepare command history and directory tracking locally, then review the startup files on this SSH account. Only Apply writes to the server."
                        } else if offered.is_some() {
                            "Create a local bundle for command history and directory tracking. Fill missing settings from the verified SSH account. Review before enabling sync."
                        } else {
                            "Create a local bundle for command history and directory tracking, or choose your own bundle below."
                        }).text_wrapping(TextWrapping::Wrap).into()
                    } else if self.snapshot_digest(base).is_some() {
                        TextBlock::new().text(if one_time {
                            "Local bundle selected. Choose Review on SSH to check the changes before installing."
                        } else {
                            "Local bundle selected. Review on SSH to install once, or approve sync and save for future connections."
                        })
                            .text_wrapping(TextWrapping::Wrap).into()
                    } else { View::empty() },
                )),)),
            ),
            KeyedView::new(
                "bundle",
                field(
                    Field::Bundle,
                    "Dotfiles bundle",
                    &self.bundle,
                    "Path to a dotfiles JSON bundle",
                ),
            ),
            KeyedView::new("bundle-actions", self.bundle_toolbar(id, app, one_time, ctx)),
        ];
        if !one_time {
            content.push(KeyedView::new(
                "home",
                field(
                    Field::Home,
                    "Remote SFTP home",
                    &self.home,
                    "/home/operator",
                ),
            ));
        }
        if self.shell == DotfileShell::Zsh {
            content.push(KeyedView::new(
                "zdotdir",
                field(
                    Field::Zdotdir,
                    "Zsh startup directory (optional)",
                    &self.zdotdir,
                    "Relative to the remote home",
                ),
            ));
        } else if self.shell == DotfileShell::Fish {
            content.push(KeyedView::new(
                "fish-config-dir",
                field(
                    Field::FishConfigDir,
                    "Fish configuration directory (optional)",
                    &self.fish_config_dir,
                    "Relative to the remote home",
                ),
            ));
        }
        if !one_time {
            content.push(KeyedView::new(
                "fingerprint",
                field(
                    Field::Fingerprint,
                    "Dotfiles host-key fingerprint",
                    &self.fingerprint,
                    "SHA256:… or leave blank to use a pinned profile key",
                ),
            ));
        }
        let login = account::Offer {
            section: account::Section::Dotfiles,
            bundle: &self.bundle,
            home: &self.home,
            fingerprint: &self.fingerprint,
            busy: !can_compose,
            looking_up: self.lookup.is_some(),
        }
        .show(&mut content, draft, account.as_ref(), id, ctx);
        content.push(KeyedView::new(
            "key-help",
            TextBlock::new().text(if self.integration && one_time {
                "On SSH, integration keeps the active managed environment and prompt. Local preview shows only the built-in script."
            } else if self.integration {
                "Review on SSH keeps your managed environment and prompt. To sync them together with this script, apply the changes and choose Save installed bundle."
            } else if one_time {
                "Startup files can run commands at login. Review changes before installing them on this SSH account."
            } else if offered.as_ref().is_some_and(|a| a.connected()) && !self.bundle.trim().is_empty() {
                "Review on SSH can fill the missing key and home from this login. Check the changes before applying. Startup files can run commands."
            } else {
                "Startup files can run commands at login. The host key makes sure sync writes only to the server you approved."
            })
                .text_wrapping(TextWrapping::Wrap),
        ));
        if let Some(version) = self.snapshot_digest(base) {
            content.push(KeyedView::new(
                "snapshot-version",
                TextBlock::new()
                    .text(format!("Saved dotfile version {version}"))
                    .text_wrapping(TextWrapping::Wrap),
            ));
        } else if let Some(version) = self
            .approved
            .as_deref()
            .filter(|_| current)
            .and_then(|settings| settings.bundle_sha256.as_deref())
        {
            content.push(KeyedView::new(
                "pinned-version",
                TextBlock::new()
                    .text(format!("Pinned dotfile version {version}"))
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let mut previews = vec![KeyedView::new(
            "local",
            Button::new()
                .is_enabled(can_compose && !self.bundle.trim().is_empty())
                .on_click(send(Action::Preview))
                .automation_name("Preview dotfile changes")
                .content("Preview locally"),
        )];
        if let Some(target) = account
            .as_ref()
            .and_then(|account| account.review_pane(self))
        {
            previews.push(KeyedView::new(
                "connected",
                Button::new()
                    .automation_name("Review on connected SSH")
                    .is_enabled(
                        can_compose && self.preview.can_approve() && draft.save_blocker().is_none(),
                    )
                    .on_click(send(Action::ReviewConnected(target)))
                    .content("Review on SSH…"),
            ));
        }
        content.push(KeyedView::new(
            "preview-button",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .keyed_children(previews),
        ));
        self.preview.describe(&mut content);
        if !one_time
            && let Ok((host, user, port)) = parse_ssh_address(&draft.host, &draft.user, &draft.port)
        {
            content.push(KeyedView::new(
                "destination",
                TextBlock::new()
                    .text(format!("Upload on connect to {user}@{host}:{port}"))
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let needs_login = login.is_some();
        content.extend(login);
        if !one_time {
            let reviewing = self.integration && app.command_reference.reviewing_dotfiles(id);
            let can_approve =
                !needs_login && !reviewing && self.can_open_setup() && self.preview.can_approve();
            let replacement = self.replacement.as_ref().filter(|planned| {
                self.integration
                    && can_approve
                    && self
                        .candidate(draft, base)
                        .is_ok_and(|current| &current == planned.as_ref())
            });
            if reviewing {
                content.push(KeyedView::new(
                    "reviewing-starter",
                    TextBlock::new()
                        .text("Finish the SSH review before approving sync. Choose Save installed bundle if offered to keep existing settings.")
                        .text_wrapping(TextWrapping::Wrap),
                ));
            } else if let Some(settings) = replacement {
                content.push(KeyedView::new(
                    "replace-warning",
                    TextBlock::new()
                        .text(format!("This file contains only the {} integration script. After you save the profile, the next login will replace the managed environment and prompt for {}@{}:{}.", settings.shell.label(), settings.user, settings.host, settings.port))
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            content.extend([
                KeyedView::new(
                    "pin-version",
                    CheckBox::new()
                        .automation_name("Pin approved dotfile version")
                        .is_checked(self.pin_version)
                        .on_is_checked_changed(ctx.callback(move |pin| {
                            Message::ProfileDotfiles(id, Action::PinVersion(pin))
                        }))
                        .content("Pin approved dotfile version"),
                ),
                KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children(if let Some(settings) = replacement {
                            (
                                Button::new()
                                    .on_click(send(Action::CancelReplacement))
                                    .content("Cancel replacement"),
                                Button::new()
                                    .on_click(send(Action::Approve(Some(settings.clone()))))
                                    .content("Replace settings on login"),
                            )
                        } else {
                            (
                                Button::new()
                                    .is_enabled(can_approve)
                                    .on_click(send(Action::Approve(None)))
                                    .content("Approve dotfiles sync"),
                                Button::new()
                                    .is_enabled(self.approved.is_some())
                                    .on_click(send(Action::Disable))
                                    .automation_name("Disable dotfiles sync")
                                    .content("Disable sync"),
                            )
                        }),
                ),
            ]);
        }
        if let Some(text) = self.error.as_deref().or(status.as_deref()) {
            content.push(KeyedView::new(
                "status",
                TextBlock::new()
                    .text(text)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        self.section(
            id,
            header,
            StackPanel::new().spacing(8.0).keyed_children(content),
            ctx,
        )
    }

    fn bundle_toolbar(
        &self,
        id: TabId,
        app: &TerminalApp,
        one_time: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let can_edit = self.can_compose();
        let selected = can_edit && !self.bundle.trim().is_empty();
        let reuse = if self.expanded && self.bundle.trim().is_empty() {
            profile_field::reuse_menu(
                app,
                id,
                profile_field::saved::Kind::Dotfiles(self.shell),
                can_edit,
                ctx,
            )
        } else {
            None
        };
        let button = |name: &'static str,
                      caption: &'static str,
                      glyph: &'static str,
                      enabled: bool,
                      action: Action| {
            let click = ctx.callback(move |_| Message::ProfileDotfiles(id, action.clone()));
            profile_field::bundle_button(app, name, caption, glyph, enabled, click)
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(
                            "Browse for dotfiles bundle",
                            "Browse…",
                            "\u{e8e5}",
                            can_edit,
                            Action::Browse,
                        ),
                        button(
                            "Create dotfiles bundle",
                            "Create…",
                            "\u{e710}",
                            can_edit,
                            Action::Bundle(bundle::Action::Create),
                        ),
                        profile_field::revise_or_reuse(reuse, || {
                            button(
                                "Revise selected dotfiles bundle",
                                "Revise…",
                                "\u{e70f}",
                                selected,
                                Action::Bundle(bundle::Action::Revise),
                            )
                        }),
                    )),
                if one_time {
                    View::empty()
                } else {
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .spacing(4.0)
                        .children((
                            button(
                                "Roll out to saved profiles",
                                "",
                                "\u{e72d}",
                                selected,
                                Action::Rollout(rollout::Action::Open),
                            ),
                            button(
                                "Review rollout receipt",
                                "",
                                "\u{e81c}",
                                can_edit,
                                Action::Rollout(rollout::Action::OpenReceipt),
                            ),
                        ))
                },
            ))
    }

    fn section(
        &self,
        id: TabId,
        header: &str,
        content: View,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                ctx.callback(move |expanded| {
                    Message::ProfileDotfiles(id, Action::Expand(expanded))
                }),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(header)),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }
}

impl TerminalApp {
    pub(super) fn open_profile_for_snapshot(
        &mut self,
        profile: &str,
        ctx: &ComponentContext<Self>,
    ) -> Option<(TabId, &mut ProfileDraft)> {
        self.command_reference.close();
        self.edit_profile(profile.to_owned(), ctx);
        let id = self.tabs.active_id()?;
        let Page::NewProfile(draft) = &mut self.tabs.get_mut(id)?.page else {
            return None;
        };
        draft
            .origin
            .editing()
            .is_some_and(|base| base.name == profile)
            .then_some((id, draft))
    }

    pub(super) fn open_dotfile_snapshot_profile(
        &mut self,
        profile: &str,
        saved: ExportedDotfileBundle,
        zdotdir: Option<String>,
        fish_config_dir: Option<String>,
        connection: &w11term::ssh::ConnectionShare,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((_, draft)) = self.open_profile_for_snapshot(profile, ctx) else {
            return;
        };
        if let Err(error) = Editor::stage_snapshot(
            draft,
            saved,
            zdotdir,
            fish_config_dir,
            connection.verified_endpoint(),
        ) {
            draft.error = Some(format!("{error:#}"));
        }
    }

    pub(super) fn open_profile_dotfile_excerpt(
        &mut self,
        profile: &str,
        endpoint: (&str, &str, u16, &str),
        path: String,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((_, draft)) = self.open_profile_for_snapshot(profile, ctx) else {
            return;
        };
        let (host, user, port, _) = endpoint;
        if let Err(error) = profile_fingerprint(draft, endpoint).and_then(|_| {
            draft
                .dotfiles
                .stage_remote_excerpt(&format!("{user}@{host}:{port}"), path, text)
        }) {
            draft.error = Some(format!("{error:#}"));
        }
    }

    pub(super) fn edit_profile_dotfiles(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if matches!(
            action,
            Action::Approve(_) | Action::Disable | Action::PinVersion(_) | Action::Rollout(_)
        ) && matches!(self.tabs.get(id).map(|tab| &tab.page), Some(Page::NewProfile(draft)) if draft.one_time_setup())
        {
            return;
        }
        if let Action::CheckShell(target) = action {
            return self.check_login_shell(id, target, ctx);
        }
        if let Action::ShellChecked(ticket, target, result) = action {
            return self.login_shell_checked(id, target, &ticket, result);
        }
        if let Action::ReviewConnected(target) = action {
            if let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) {
                draft.dotfiles.replacement = None;
            }
            return self.start_connected_review(id, target, ctx);
        }
        if let Action::Prepare(_, Starter::Review(target)) = &action
            && !self.can_review_starter(id, *target)
        {
            return;
        }
        if let Action::UseAccount(offered) = action {
            return self.use_dotfile_account(id, offered, ctx);
        }
        if let Action::Resolved(ticket, offered, result) = action {
            return self.finish_connected_lookup(id, &ticket, &offered, result, ctx);
        }
        if let Action::Rollout(action) = action {
            self.edit_profile_rollout(id, action, ctx);
            return;
        }
        let owner = self.keyboard.hwnd();
        let active = self.tabs.active_id() == Some(id);
        let base = self.store.path().parent().unwrap_or(Path::new("."));
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        match action {
            Action::RevealSetup(source) => {
                let editor = &draft.dotfiles;
                if active
                    && editor.expanded
                    && editor.can_open_setup()
                    && draft.setup_source == Some((account::Section::Dotfiles, source))
                {
                    let _ = editor.setup_anchor.request_bring_into_view();
                }
            }
            Action::Prepare(shell, starter) => {
                if matches!(starter, Starter::Review(_)) == draft.one_time_setup() {
                    draft.dotfiles.prepare_setup(id, base, shell, starter, ctx);
                }
            }
            Action::Prepared(ticket, starter, result) => {
                if draft.dotfiles.finish_setup(&ticket, result) {
                    match starter {
                        Starter::Review(target) if self.can_review_starter(id, target) => {
                            self.start_connected_review(id, target, ctx);
                        }
                        Starter::Local(Some(account)) => self.use_dotfile_account(id, account, ctx),
                        _ => (),
                    }
                }
            }
            Action::Rollout(_)
            | Action::CheckShell(_)
            | Action::ShellChecked(..)
            | Action::UseAccount(_)
            | Action::Resolved(..)
            | Action::ReviewConnected(_) => {
                unreachable!("dispatched before borrowing the editor")
            }
            Action::Bundle(action) => draft.dotfiles.edit_bundle(
                id,
                action,
                owner.map(|window| window.0 as usize),
                self.store.path(),
                ctx,
            ),
            Action::Preview => {
                let editor = &mut draft.dotfiles;
                if editor.checking.is_some()
                    || editor.preview.loading()
                    || editor.browsing.is_some()
                    || editor.composer.is_some()
                    || editor.bundle.trim().is_empty()
                {
                    return;
                }
                let path = base.join(editor.bundle.trim());
                let shell = editor.shell;
                let snapshot = editor.snapshot_digest(base).map(str::to_owned);
                let approved = editor.approved.clone().map(|mut settings| {
                    settings.bundle = base.join(&settings.bundle);
                    settings
                });
                let request = Arc::new(());
                editor.preview = review::Preview::Loading(request.clone());
                editor.error = None;
                let rejected = Message::ProfileDotfiles(
                    id,
                    Action::Previewed(request.clone(), Err("Bundle preview unavailable".into())),
                );
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let result = review::Report::read(
                            &path,
                            shell,
                            snapshot.as_deref(),
                            approved.as_deref(),
                        )
                        .map(Arc::new)
                        .map_err(|err| format!("Previewing dotfile changes: {err:#}"));
                        Message::ProfileDotfiles(id, Action::Previewed(request, result))
                    },
                    rejected,
                );
            }
            Action::Previewed(request, result) => {
                let editor = &mut draft.dotfiles;
                if !matches!(&editor.preview, review::Preview::Loading(current) if Arc::ptr_eq(current, &request))
                {
                    return;
                }
                editor.preview = match result {
                    Ok(report) => review::Preview::Ready(report),
                    Err(error) => {
                        editor.error = Some(error);
                        review::Preview::Failed
                    }
                };
            }
            Action::CancelReplacement => draft.dotfiles.replacement = None,
            Action::Approve(confirmation) => {
                if !active
                    || !draft.dotfiles.expanded
                    || !draft.dotfiles.can_open_setup()
                    || (draft.dotfiles.integration && self.command_reference.reviewing_dotfiles(id))
                    || !draft.dotfiles.preview.can_approve()
                {
                    return;
                }
                draft.dotfiles.issue = None;
                draft.dotfiles.error = None;
                let settings = match draft.dotfiles.candidate(draft, base) {
                    Ok(settings) => Box::new(settings),
                    Err(Problem::Address(error)) => {
                        draft.report_problem(id, error, ctx);
                        return;
                    }
                    Err(Problem::Input(field, reason)) => {
                        let issue = Issue::new(field, reason);
                        let token = issue.token.clone();
                        draft.dotfiles.issue = Some(issue);
                        if active && draft.dotfiles.expanded {
                            profile_form::schedule_reveal(id, token, true, ctx);
                        }
                        return;
                    }
                };
                if !draft.dotfiles.confirm_sync(&settings, confirmation) {
                    return;
                }
                let request = Arc::new(());
                let snapshot_version = draft.dotfiles.snapshot_digest(base).map(str::to_owned);
                let preview_version = draft.dotfiles.preview.digest();
                let pin_version = draft.dotfiles.pin_version;
                draft.dotfiles.checking = Some(request.clone());
                let rejected = Message::ProfileDotfiles(
                    id,
                    Action::Reviewed(
                        request.clone(),
                        settings.clone(),
                        Err("Bundle validation unavailable".into()),
                    ),
                );
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let result = DotfileBundle::load(&settings.bundle)
                            .and_then(|bundle| {
                                if let Some(version) = preview_version {
                                    use anyhow::Context;
                                    bundle.verify_version(settings.shell, &version).context(
                                        "The bundle changed since the preview. Preview it again",
                                    )?;
                                    return Ok(pin_version.then_some(version));
                                }
                                match (snapshot_version, pin_version) {
                                    (Some(version), pin) => {
                                        bundle.verify_version(settings.shell, &version)?;
                                        Ok(pin.then_some(version))
                                    }
                                    (None, true) => {
                                        bundle.content_version(settings.shell).map(Some)
                                    }
                                    (None, false) => bundle.validate(settings.shell).map(|()| None),
                                }
                            })
                            .map_err(|err| format!("Checking the dotfiles bundle: {err:#}"));
                        Message::ProfileDotfiles(id, Action::Reviewed(request, settings, result))
                    },
                    rejected,
                );
            }
            Action::Reviewed(request, mut settings, result) => {
                if draft
                    .dotfiles
                    .checking
                    .take_if(|current| Arc::ptr_eq(current, &request))
                    .is_none()
                {
                    return;
                }
                if !draft
                    .dotfiles
                    .candidate(draft, base)
                    .is_ok_and(|current| current == *settings)
                {
                    return;
                }
                match result {
                    Ok(version) => {
                        settings.bundle_sha256 = version;
                        draft.dotfiles.approved = Some(settings);
                        draft.dotfiles.reused_pin = None;
                        draft.dotfiles.snapshot_version = None;
                        draft.dotfiles.integration = false;
                        draft.dotfiles.preview = review::Preview::Closed;
                        draft.dotfiles.error = None;
                        draft.saved = false;
                    }
                    Err(error) => draft.dotfiles.error = Some(error),
                }
            }
            Action::Reuse(item) => {
                if !active
                    || !draft.dotfiles.expanded
                    || !draft.dotfiles.can_open_setup()
                    || !draft.dotfiles.bundle.trim().is_empty()
                {
                    return;
                }
                let kind = profile_field::saved::Kind::Dotfiles(draft.dotfiles.shell);
                if let Err(error) = item.recheck(&self.store, draft, kind) {
                    draft.dotfiles.error = Some(error);
                    return;
                }
                let editor = &mut draft.dotfiles;
                editor.select_bundle(item.path.clone());
                editor.reused_pin = item
                    .digest
                    .clone()
                    .map(|pin| (editor.shell, item.path.clone(), pin));
                editor.pin_version = true;
            }
            Action::Browse => {
                if draft.dotfiles.browsing.is_some() {
                    return;
                }
                let Some(owner) = owner else {
                    return;
                };
                let current = if draft.dotfiles.bundle.trim().is_empty() {
                    self.store.path().to_owned()
                } else {
                    base.join(draft.dotfiles.bundle.trim())
                };
                let owner = owner.0 as usize;
                let request = Arc::new(());
                draft.dotfiles.browsing = Some(request.clone());
                let rejected = Message::ProfileDotfiles(
                    id,
                    Action::Picked(request.clone(), Err("File picker unavailable".into())),
                );
                ctx.spawn_background_with_rejection(
                    move |cancel| {
                        let result = if cancel.is_cancelled() {
                            Ok(None)
                        } else {
                            file_picker::pick(owner, file_picker::Purpose::DotfilesBundle(current))
                                .map(|chosen| chosen.map(|file| file.path))
                                .map_err(|error| format!("{error:#}"))
                        };
                        Message::ProfileDotfiles(id, Action::Picked(request, result))
                    },
                    rejected,
                );
            }
            Action::Picked(request, result) => {
                if draft
                    .dotfiles
                    .browsing
                    .take_if(|current| Arc::ptr_eq(current, &request))
                    .is_none()
                {
                    return;
                }
                match result {
                    Ok(Some(path)) => match path.into_os_string().into_string() {
                        Ok(path) => {
                            draft.dotfiles.select_bundle(path);
                        }
                        Err(_) => {
                            draft.dotfiles.error =
                                Some("The selected path cannot be represented as text".into())
                        }
                    },
                    Ok(None) => {}
                    Err(error) => draft.dotfiles.error = Some(error),
                }
            }
            Action::Expand(expanded) => {
                draft.dotfiles.expanded = expanded;
                if !expanded {
                    draft.dotfiles.login_shell = Default::default();
                    draft.dotfiles.replacement = None;
                    draft.dotfiles.review_after_lookup = None;
                    if draft.one_time_setup() {
                        draft.dotfiles.checking = None;
                    }
                }
            }
            Action::Text(field, text) => {
                let editor = &mut draft.dotfiles;
                let target = match field {
                    Field::Bundle => &mut editor.bundle,
                    Field::Home => &mut editor.home,
                    Field::Fingerprint => &mut editor.fingerprint,
                    Field::Zdotdir => &mut editor.zdotdir,
                    Field::FishConfigDir => &mut editor.fish_config_dir,
                };
                if *target != text {
                    *target = text;
                    editor.login_shell = Default::default();
                    editor.replacement = None;
                    editor.review_after_lookup = None;
                    if editor
                        .issue
                        .as_ref()
                        .is_some_and(|issue| issue.field == field)
                    {
                        editor.issue = None;
                    }
                    if matches!(field, Field::Home | Field::Fingerprint) {
                        editor.lookup = None;
                    }
                    if matches!(field, Field::Bundle) {
                        editor.browsing = None;
                        editor.snapshot_version = None;
                        editor.integration = false;
                        editor.preview = review::Preview::Closed;
                    }
                    editor.checking = None;
                    editor.error = None;
                }
            }
            Action::Shell(index) => {
                if let Some(shell) = index.and_then(|index| DotfileShell::ALL.get(index).copied()) {
                    draft.dotfiles.select_shell(shell);
                }
            }
            Action::PinVersion(pin) => {
                if draft.dotfiles.pin_version != pin {
                    draft.dotfiles.pin_version = pin;
                    draft.dotfiles.replacement = None;
                    draft.dotfiles.review_after_lookup = None;
                    draft.dotfiles.checking = None;
                    draft.dotfiles.error = None;
                }
            }
            Action::Disable => {
                draft.dotfiles.approved = None;
                draft.dotfiles.issue = None;
                draft.dotfiles.lookup = None;
                draft.dotfiles.review_after_lookup = None;
                draft.dotfiles.checking = None;
                draft.dotfiles.preview = review::Preview::Closed;
                draft.dotfiles.error = None;
                draft.saved = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_reveals_the_specific_invalid_setting() {
        let mut draft = ProfileDraft {
            host: "example.test".into(),
            user: "test".into(),
            port: "22".into(),
            ..Default::default()
        };
        let invalid = |draft: &ProfileDraft| match draft.dotfiles.candidate(draft, Path::new(".")) {
            Err(Problem::Input(field, _)) => field,
            _ => panic!("Expected a dotfiles field error"),
        };
        assert_eq!(invalid(&draft), Field::Fingerprint);
        draft.fingerprint = format!("SHA256:{}", "A".repeat(43));
        assert_eq!(invalid(&draft), Field::Bundle);
        draft.dotfiles.bundle = "bundle.json".into();
        assert_eq!(invalid(&draft), Field::Home);
        draft.dotfiles.home = "/home/test".into();
        draft.dotfiles.shell = DotfileShell::Zsh;
        draft.dotfiles.zdotdir = "../other".into();
        assert_eq!(invalid(&draft), Field::Zdotdir);
        draft.dotfiles.shell = DotfileShell::Fish;
        draft.dotfiles.fish_config_dir = "/etc/fish".into();
        assert_eq!(invalid(&draft), Field::FishConfigDir);
        draft.dotfiles.fish_config_dir.clear();
        assert!(draft.dotfiles.candidate(&draft, Path::new(".")).is_ok());
        draft.dotfiles.fingerprint = "invalid".into();
        assert_eq!(invalid(&draft), Field::Fingerprint);
        draft.host.clear();
        assert!(matches!(
            draft.dotfiles.candidate(&draft, Path::new(".")),
            Err(Problem::Address(_))
        ));
    }

    #[test]
    fn protect_unapproved_dotfile_fields_but_ignore_the_expander() {
        let mut draft = ProfileDraft::default();
        draft.dotfiles.expanded = true;
        assert!(!draft.has_changes());
        draft.dotfiles.home = "/srv/user".into();
        assert!(draft.has_changes());
        draft.dotfiles.home.clear();
        assert!(!draft.has_changes());
    }
}
