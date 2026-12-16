//! Show the two ways to start recording commands before there is anything to search.
use super::*;
use crate::app::command_reference::ToolPane;
use crate::app::profile_dotfiles::account::Section;
use w11term::events::ShellMarkerStatus;
mod script;
pub use script::Request;
pub(super) use script::Review;

fn guidance(status: Option<ShellMarkerStatus>) -> (&'static str, &'static str) {
    use ShellMarkerStatus::*;
    match status {
        None => (
            "Waiting for a shell",
            "Open a live shell to record commands. History is specific to each connection.",
        ),
        Some(Absent) => (
            "No command markers yet",
            "Copy the setup for your shell, return to its prompt, paste and press Enter. Run echo marker-test to check that new commands appear here.",
        ),
        Some(Reset) => (
            "Command history reset",
            "Run echo marker-test at the next prompt. If no markers appear, copy and paste the shell setup again.",
        ),
        Some(RegexOnly) => (
            "Prompt matched by pattern",
            "A prompt pattern helps SSH host groups detect when a shell is ready. To capture commands and their output, paste the shell integration at the prompt and press Enter.",
        ),
        Some(Partial) => (
            "Incomplete command markers",
            "The shell sent part of an OSC 133 or 633 sequence. Run echo marker-test. If it does not appear here, check the prompt integration after your theme loads.",
        ),
        Some(Prompt) => (
            "Prompt markers received",
            "Return to the pane and run echo marker-test. History starts with the first completed command.",
        ),
        Some(Command) => (
            "Command start received",
            "The shell marked the start of output. If the command has finished, check that the shell also sends a completion marker.",
        ),
    }
}

impl TerminalApp {
    pub(in crate::app) fn has_shell_setup(&self, pane: u64) -> bool {
        self.tab_for_pane(pane).and_then(|id| self.tabs.get(id)).is_some_and(|source| {
            matches!(&source.page, Page::Terminal(live) if live.session.is_direct_ssh_shell()
                || matches!(&live.source, Source::Local(shell) if shell.wsl_distribution().is_some()))
        })
    }

    pub(in crate::app) fn open_history_for_setup(
        &mut self,
        pane: u64,
        target: openrouter_assistance::ConversationTarget,
        ctx: &ComponentContext<Self>,
    ) {
        self.choose_history_output(pane, ctx);
        if let Some(id) = self.tabs.active_id()
            && let Some(Page::CommandHistory(page)) = self.tabs.get_mut(id).map(|tab| &mut tab.page)
            && page.pane == pane
            && page.window_search.is_none()
            && page.save.is_none()
        {
            page.setup_return = Some(target);
        }
    }

    pub(super) fn history_setup_view(
        &self,
        page: &HistoryPage,
        frame: &Snapshot,
        ctx: &ViewContext<Self>,
    ) -> Option<View> {
        if !frame.command_history.is_empty()
            || page.save.is_some()
            || !self.has_shell_setup(page.pane)
        {
            return None;
        }
        let pane = page.pane;
        let generation = frame.connection_generation;
        let source = self.tabs.get(self.tab_for_pane(pane)?)?;
        let Page::Terminal(live) = &source.page else {
            return None;
        };
        let (heading, advice) = guidance(live.session.events.shell_marker_status(generation));
        let persistent = if let Some(account) = self.setup_account(ToolPane { pane, generation }) {
            let (detail, action) = match &account {
                SetupAccount::Saved(profile) => {
                    let login = live.session.events.dotfile_sync(generation);
                    let detail = login.as_deref().map_or_else(
                        || format!("Choose a shell for {profile}. Review its startup files before syncing on reconnect."),
                        |report| format!("{}\nReview the bundle for {profile} and check that its shell sends OSC 133 markers.",
                            command_reference::dotfiles::login_summary(report))
                    );
                    (detail, "Set up for this SSH profile…")
                }
                SetupAccount::OneTime => (
                    "Choose your shell and review startup changes on this login. You can install once without saving a profile.".to_owned(),
                    "Set up on this SSH account…"
                ),
            };
            StackPanel::new().spacing(6.0).children((
                TextBlock::new().font_size(18.0).text("Future SSH sessions"),
                TextBlock::new()
                    .text(detail)
                    .text_wrapping(TextWrapping::Wrap),
                Button::new()
                    .on_click(ctx.callback(move |_| {
                        Message::History(Action::InPane(
                            pane,
                            HistoryAction::Setup(generation, account.clone()),
                        ))
                    }))
                    .content(action),
            ))
        } else {
            View::empty()
        };
        let menu = page.setup_menu.get_or_init(|| {
            Menu::new(
                shell_setup::Setup::INTEGRATIONS
                    .map(|setup| MenuItem::item(setup.label(), setup.label())),
                ctx.callback(tab_menu_message),
            )
        });
        Some(
            ScrollViewer::new().grid_row(1).grid_column_span(2).content(
                StackPanel::new()
                    .spacing(16.0)
                    .max_width(620.0)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .children((
                        StackPanel::new().spacing(6.0).children((
                            TextBlock::new().text(heading).font_size(18.0),
                            TextBlock::new()
                                .text(advice)
                                .text_wrapping(TextWrapping::Wrap),
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(8.0)
                                .children((
                                    Button::new()
                                        .content("Copy shell integration")
                                        .menu(menu.clone()),
                                    Button::new()
                                        .automation_name("Review shell integration")
                                        .on_click(ctx.callback(move |_| {
                                            Message::History(Action::InPane(
                                                pane,
                                                HistoryAction::Script(Request::Open(generation)),
                                            ))
                                        }))
                                        .content("Review script…"),
                                )),
                        )),
                        persistent,
                        TextBlock::new()
                            .text(&page.feedback)
                            .text_wrapping(TextWrapping::Wrap),
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((
                                Button::new()
                                    .on_click(ctx.callback(move |_| {
                                        Message::History(Action::InPane(
                                            pane,
                                            HistoryAction::Return,
                                        ))
                                    }))
                                    .content("Return to pane"),
                                Button::new()
                                    .on_click(ctx.callback(move |_| {
                                        Message::History(Action::InPane(
                                            pane,
                                            HistoryAction::Refresh,
                                        ))
                                    }))
                                    .content("Refresh history"),
                            )),
                    )),
            ),
        )
    }

    pub(super) fn history_shell_setup(
        &mut self,
        pane: u64,
        generation: u64,
        account: &SetupAccount,
        ctx: &ComponentContext<Self>,
    ) -> Result<(), &'static str> {
        let changed = "The SSH session changed. Reopen Command history from the connected pane.";
        let source = self
            .tab_for_pane(pane)
            .and_then(|id| self.tabs.get(id))
            .ok_or(changed)?;
        let Page::Terminal(live) = &source.page else {
            return Err(changed);
        };
        let frame = live.session.frames.load();
        if !live.session.is_direct_ssh_shell()
            || frame.connection_generation != generation
            || !frame.command_history.is_empty()
        {
            return Err(changed);
        }
        self.open_live_profile_setup(
            account,
            ToolPane { pane, generation },
            Section::Dotfiles,
            ctx,
        )
    }

    pub(in crate::app) fn setup_account(&self, target: ToolPane) -> Option<SetupAccount> {
        let source = self.tabs.get(self.tab_for_pane(target.pane)?)?;
        let Page::Terminal(live) = &source.page else {
            return None;
        };
        let Source::Ssh(options) = &live.source else {
            return None;
        };
        let connection = live.session.ssh_connection_at(target.generation)?;
        let frame = live.session.frames.load();
        if !live.session.is_direct_ssh_shell()
            || live.read_only.get()
            || frame.connection_generation != target.generation
            || frame.prompt.is_some()
            || live.session.prompts.current().is_some()
            || live.prompt_id.is_some()
        {
            return None;
        }
        match source.ssh_profile_name() {
            Some(name) => same_route(self.catalog.profiles.get(name)?, connection.options())
                .then(|| SetupAccount::Saved(name.to_owned())),
            None => same_route(options, connection.options()).then_some(SetupAccount::OneTime),
        }
    }

    pub(in crate::app) fn open_live_profile_setup(
        &mut self,
        account: &SetupAccount,
        target: ToolPane,
        section: Section,
        ctx: &ComponentContext<Self>,
    ) -> Result<(), &'static str> {
        let changed = "The SSH session changed. Reopen setup from the connected pane.";
        if self.setup_account(target).as_ref() != Some(account) {
            return Err(changed);
        }
        let profile = match account {
            SetupAccount::Saved(name) => Some(name.as_str()),
            SetupAccount::OneTime => None,
        };
        self.open_setup_editor(profile, target, section, ctx)
            .map(|_| ())
    }

    // Callers have already matched the live session and its original account.
    // The script viewer can request an unnamed one-time draft for a saved
    // login too, leaving its saved profile and any unfinished edits alone.
    fn open_setup_editor(
        &mut self,
        profile: Option<&str>,
        target: ToolPane,
        section: Section,
        ctx: &ComponentContext<Self>,
    ) -> Result<TabId, &'static str> {
        let changed = "The SSH session changed. Reopen setup from the connected pane.";
        let id = match profile {
            Some(name) => self.saved_setup_editor(name, section, ctx)?,
            None => {
                let source = self
                    .tab_for_pane(target.pane)
                    .and_then(|id| self.tabs.get(id))
                    .ok_or(changed)?;
                let Page::Terminal(live) = &source.page else {
                    return Err(changed);
                };
                let Source::Ssh(options) = &live.source else {
                    return Err(changed);
                };
                let connection = live
                    .session
                    .ssh_connection_at(target.generation)
                    .ok_or(changed)?;
                // An unnamed draft must not inherit sync approvals or forwards,
                // even if this login happens to match a saved profile.
                let clean = directory_split::fresh_shell_options(
                    connection.options(),
                    options,
                    live.color_scheme,
                    &live.session.player.read().unwrap(),
                );
                let options = live_profile::profile_options(&Source::Ssh(clean), None)
                    .map_err(|_| "Could not prepare this SSH connection for setup.")?;
                let mut draft = ProfileDraft::from_options(String::new(), &options);
                draft.setup_source = Some((section, target));
                draft.compact_setup = true;
                self.open_profile_draft(draft, ctx);
                self.tabs.active_id().ok_or(changed)?
            }
        };
        let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return Err(changed);
        };
        draft.setup_source = Some((section, target));
        match section {
            Section::Dotfiles => draft.dotfiles.open_setup(id, target, ctx),
            Section::Tools => draft.tool_bundle.open_setup(id, target, ctx),
        }
        Ok(id)
    }

    fn saved_setup_editor(
        &mut self,
        name: &str,
        section: Section,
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
            if draft.has_changes()
                || draft.save_blocker().is_some()
                || !draft.dotfiles.can_open_setup()
                || !draft.tool_bundle.can_open_setup()
                || draft
                    .origin
                    .editing()
                    .is_none_or(|original| original.options != base.options)
            {
                return Err(match section {
                    Section::Dotfiles => {
                        "This profile has unsaved changes. Finish editing it before starting shell setup."
                    }
                    Section::Tools => {
                        "This profile has unsaved changes. Finish editing it before starting tool setup."
                    }
                });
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
}

fn same_route(saved: &SshOptions, connected: &SshOptions) -> bool {
    !saved.durable
        && !saved.player.rustmush
        && saved.host == connected.host
        && saved.user == connected.user
        && saved.port == connected.port
        && saved.host_key_alias == connected.host_key_alias
        && saved.host_key == connected.host_key
        && saved.proxy_jump == connected.proxy_jump
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_setup_rejects_a_retargeted_connection() {
        let connected: SshOptions =
            serde_json::from_str(r#"{"host":"example.test","user":"alice","auth":"agent"}"#)
                .unwrap();
        assert!(same_route(&connected, &connected));
        for change in [
            serde_json::json!({"user":"bob"}),
            serde_json::json!({"host":"other.test"}),
            serde_json::json!({"port":2222}),
            serde_json::json!({"host_key_alias":"elsewhere"}),
            serde_json::json!({"durable":true}),
        ] {
            let mut profile = serde_json::to_value(&connected).unwrap();
            profile
                .as_object_mut()
                .unwrap()
                .extend(change.as_object().unwrap().clone());
            let saved = serde_json::from_value(profile).unwrap();
            assert!(!same_route(&saved, &connected), "{change}");
        }
    }
}
