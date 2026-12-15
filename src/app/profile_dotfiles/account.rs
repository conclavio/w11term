//! Resolve dotfile and tool settings only against the draft's verified SSH destination.
use super::*;
use crate::app::command_reference::{ToolPane, run_pane_sftp_job};
use w11term::sftp::Operation;

#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    fingerprint: String,
    pane: Option<ToolPane>,
    read_only: bool,
    checked_home: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Dotfiles,
    Tools,
}

pub(in crate::app) struct Fields<'a> {
    pub home: &'a mut String,
    pub fingerprint: &'a mut String,
    pub lookup: &'a mut Option<Arc<()>>,
    pub feedback: &'a mut Option<String>,
    pub issue: &'a mut Option<Issue>,
    pub busy: bool,
}

impl Section {
    fn fields(self, draft: &mut ProfileDraft) -> Fields<'_> {
        match self {
            Self::Dotfiles => {
                let editor = &mut draft.dotfiles;
                Fields {
                    home: &mut editor.home,
                    fingerprint: &mut editor.fingerprint,
                    lookup: &mut editor.lookup,
                    feedback: &mut editor.error,
                    issue: &mut editor.issue,
                    busy: editor.checking.is_some()
                        || editor.composer.is_some()
                        || editor.rollout.is_some(),
                }
            }
            Self::Tools => draft.tool_bundle.account_fields(),
        }
    }

    fn use_account(self, id: TabId, offered: Account) -> Message {
        match self {
            Self::Dotfiles => Message::ProfileDotfiles(id, Action::UseAccount(offered)),
            Self::Tools => Message::ProfileTools(id, profile_tools::Action::UseAccount(offered)),
        }
    }

    fn resolved(
        self,
        id: TabId,
        ticket: Arc<()>,
        offered: Account,
        result: Result<String, String>,
    ) -> Message {
        match self {
            Self::Dotfiles => {
                Message::ProfileDotfiles(id, Action::Resolved(ticket, offered, result))
            }
            Self::Tools => {
                Message::ProfileTools(id, profile_tools::Action::Resolved(ticket, offered, result))
            }
        }
    }
}

pub(in crate::app) struct Offer<'a> {
    pub section: Section,
    pub bundle: &'a str,
    pub home: &'a str,
    pub fingerprint: &'a str,
    pub busy: bool,
    pub looking_up: bool,
}

impl Offer<'_> {
    fn setup_login<'a>(
        &self,
        draft: &ProfileDraft,
        account: Option<&'a Account>,
    ) -> Option<&'a Account> {
        let account = account?;
        let pane = account.matching_pane(self.fingerprint)?;
        (draft.setup_source == Some((self.section, pane))).then_some(account)
    }

    fn home_summary(&self) -> String {
        if self.looking_up {
            "Reading the SFTP home…".into()
        } else if self.home.trim().is_empty() {
            "Review on SSH will check the SFTP home on this login.".into()
        } else {
            format!("SFTP home · {}", self.home.trim())
        }
    }

    // Keep the local actions local. When they would fail on an empty field,
    // show a separate, explicit account lookup beside the sync controls.
    fn needs_login(&self, profile_pin: &str, account: Option<&Account>) -> bool {
        let missing_key = self.fingerprint.trim().is_empty() && profile_pin.trim().is_empty();
        if self.home.trim().is_empty() {
            return account
                .is_some_and(|login| login.can_fill_home() && login.accepts(self.fingerprint))
                || missing_key;
        }
        missing_key
    }

    pub(in crate::app) fn show(
        self,
        fields: &mut Vec<KeyedView>,
        draft: &ProfileDraft,
        account: Option<&Account>,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let next = !self.bundle.trim().is_empty() && self.needs_login(&draft.fingerprint, account);
        if draft.one_time_setup() {
            // Show the identity established by SSH even before the first
            // review. Never represent a draft pin as a verified login.
            let login = self.setup_login(draft, account)?;
            fields.push(KeyedView::new(
                "verified-account",
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text("Verified SSH host key"),
                    TextBlock::new()
                        .text(login.fingerprint.clone())
                        .text_wrapping(TextWrapping::Wrap)
                        .is_text_selection_enabled(true),
                    TextBlock::new()
                        .text(self.home_summary())
                        .text_wrapping(TextWrapping::Wrap)
                        .is_text_selection_enabled(true),
                )),
            ));
            // Local tool review needs the destination even without a probe.
            // Dotfile preview reads only the local bundle.
            return if next && self.section == Section::Tools {
                login.offer(&self, true, id, ctx)
            } else {
                None
            };
        }
        let login = account.and_then(|login| login.offer(&self, false, id, ctx));
        let verify = if self.home.trim().is_empty() && !account.is_some_and(Account::can_fill_home)
        {
            self.section.check_button(draft, id, Home::Lookup(()), ctx)
        } else if next && account.is_none() && !self.home.trim().is_empty() {
            self.section
                .check_button(draft, id, Home::Manual(self.home.into()), ctx)
        } else {
            None
        };
        if next {
            // A test verifies the key only. Prefer the home check if both
            // fields are empty and the draft can start its own connection.
            return verify.or(login);
        }
        fields.extend(login);
        fields.extend(verify);
        None
    }
}

impl Account {
    // A history request is tied to its source. Other profile reviews can
    // prefer a writable login without skipping conflicting fingerprints.
    fn prefer(&self, candidate: &Self, source: Option<ToolPane>) -> bool {
        match source {
            Some(source) => candidate.pane == Some(source),
            None => self.read_only && !candidate.read_only,
        }
    }

    pub(in crate::app) fn verified_pane(&self, key: &str) -> Option<ToolPane> {
        self.pane.filter(|_| key == self.fingerprint)
    }

    pub(in crate::app) fn connected(&self) -> bool {
        self.pane.is_some()
    }

    fn can_fill_home(&self) -> bool {
        self.connected() || self.checked_home.is_some()
    }

    pub(in crate::app) fn matching_pane(&self, key: &str) -> Option<ToolPane> {
        self.pane.filter(|_| !self.read_only && self.accepts(key))
    }

    pub(super) fn matches(&self, editor: &Editor) -> bool {
        self.accepts(&editor.fingerprint)
    }

    pub(super) fn review_pane(&self, editor: &Editor) -> Option<ToolPane> {
        self.startup_pane(editor)
            .filter(|_| !editor.bundle.trim().is_empty())
    }

    pub(super) fn startup_pane(&self, editor: &Editor) -> Option<ToolPane> {
        self.matching_pane(&editor.fingerprint).filter(|_| {
            (editor.home.trim().is_empty() || validate_dotfiles_home(editor.home.trim()).is_ok())
                && startup_fields(editor.shell, &editor.zdotdir, &editor.fish_config_dir).is_ok()
        })
    }

    fn accepts(&self, fingerprint: &str) -> bool {
        fingerprint.trim().is_empty() || fingerprint.trim() == self.fingerprint
    }

    fn offer(
        &self,
        fields: &Offer<'_>,
        one_time: bool,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let home = self.can_fill_home() && fields.home.trim().is_empty();
        if !home && !fields.fingerprint.trim().is_empty() {
            return None;
        }
        let offered = self.clone();
        let section = fields.section;
        let label = match (section, home) {
            (Section::Dotfiles, true) if self.checked_home.is_some() => {
                "Reuse verified SSH account"
            }
            (Section::Tools, true) if self.checked_home.is_some() => {
                "Reuse verified SSH account for tools"
            }
            (Section::Dotfiles, true) => "Use connected SSH account",
            (Section::Dotfiles, false) => "Use verified host key",
            (Section::Tools, true) => "Use connected SSH account for tools",
            (Section::Tools, false) => "Use verified host key for tools",
        };
        let matches = self.accepts(fields.fingerprint);
        Some(KeyedView::new("use-verified-account", StackPanel::new().spacing(4.0).children((
            Button::new()
                .automation_name(label)
                .is_enabled(!fields.busy && !fields.looking_up && matches)
                .on_click(ctx.callback(move |_| section.use_account(id, offered.clone())))
                .content(label),
            TextBlock::new()
                .text(if !matches {
                    "The entered host key differs from this connection. Check the server identity before continuing."
                } else if fields.looking_up { "Reading the SFTP home…" }
                else if home && self.checked_home.is_some() { "Fill the key and SFTP home from the account check in this draft. No additional login or file changes." }
                else if one_time { "Use the connected account for a local review. Review on SSH does this automatically." }
                else if home { "Use this login’s server key and SFTP home to check where sync will write. This step changes no files." }
                else { "Use the verified key to restrict sync to this SSH server. This step changes no files." })
                .text_wrapping(TextWrapping::Wrap),
        ))))
    }
}

// Only an explicit lookup can supply an SFTP result. Keep a typed home
// unchanged through sign-in, even when edits arrive during a prompt.
#[derive(Clone)]
pub enum Home<T = ()> {
    Lookup(T),
    Manual(String),
}

impl<T> Home<T> {
    pub(in crate::app) fn matches(&self, home: &str) -> bool {
        match self {
            Self::Lookup(_) => home.trim().is_empty(),
            Self::Manual(expected) => !home.trim().is_empty() && expected == home,
        }
    }
}

pub struct CheckedAccount {
    pub section: Section,
    pub fingerprint: String,
    pub home: Home<Result<String, String>>,
}

impl Section {
    fn can_check<T>(self, draft: &ProfileDraft, home: &Home<T>) -> bool {
        match self {
            Self::Dotfiles => {
                draft.dotfiles.expanded
                    && draft.setup_source.is_none()
                    && draft.dotfiles.can_open_setup()
                    && home.matches(&draft.dotfiles.home)
            }
            Self::Tools => draft.setup_source.is_none() && draft.tool_bundle.can_check_home(home),
        }
    }

    pub(in crate::app) fn check_button(
        self,
        draft: &ProfileDraft,
        id: TabId,
        home: Home,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        if !self.can_check(draft, &home) {
            return None;
        }
        let label = match (self, &home) {
            (Self::Dotfiles, Home::Lookup(_)) => "Verify SSH account and home",
            (Self::Tools, Home::Lookup(_)) => "Verify SSH account and home for tools",
            (Self::Dotfiles, Home::Manual(_)) => "Verify SSH host key",
            (Self::Tools, Home::Manual(_)) => "Verify SSH host key for tools",
        };
        let hint = match &home {
            Home::Lookup(_) => {
                "Sign in once to fill the server key and read the home directory over SFTP. No shell or file changes."
            }
            Home::Manual(_) => {
                "Sign in once to get the server key for sync. Keep the home you entered. No shell or SFTP session will open."
            }
        };
        Some(KeyedView::new(
            "verify-account",
            StackPanel::new().spacing(4.0).children((
                Button::new()
                    .is_enabled(draft.save_blocker().is_none())
                    .on_click(
                        ctx.callback(move |_| Message::CheckSyncAccount(id, self, home.clone())),
                    )
                    .content(label),
                TextBlock::new()
                    .text(hint)
                    .text_wrapping(TextWrapping::Wrap),
            )),
        ))
    }

    pub(in crate::app) fn begin_check(
        self,
        draft: &mut ProfileDraft,
        home: &Home,
    ) -> Option<String> {
        if !self.can_check(draft, home) {
            return None;
        }
        let fields = self.fields(draft);
        *fields.feedback = None;
        Some(fields.fingerprint.clone())
    }
}

impl CheckedAccount {
    // Called only after the original test token has been accepted. Bundle
    // fields can change independently of the login while a prompt is open.
    pub(in crate::app) fn fill(self, draft: &mut ProfileDraft) {
        let Some(Ok(verified)) = draft.test.result.as_ref() else {
            return;
        };
        let peer = &verified.route.destination;
        if !self.section.can_check(draft, &self.home)
            || peer.host_key_alias != draft.host_key_alias()
        {
            return;
        }
        let Ok(key) = profile_fingerprint(
            draft,
            (&peer.host, &peer.user, peer.port, &peer.key_fingerprint),
        ) else {
            return;
        };
        let fields = self.section.fields(draft);
        if *fields.fingerprint != self.fingerprint {
            return;
        }
        if !self.fingerprint.trim().is_empty() && self.fingerprint.trim() != key {
            *fields.feedback = Some("The entered host key differs from this SSH login. Check the server identity before continuing.".into());
            return;
        }
        *fields.issue = None;
        *fields.fingerprint = key;
        match self.home {
            Home::Manual(_) => *fields.feedback = None,
            Home::Lookup(Ok(home)) => {
                fields.home.clone_from(&home);
                *fields.feedback = None;
                if let Some(Ok(verified)) = &mut draft.test.result {
                    verified.sftp_home = Some(home);
                }
            }
            Home::Lookup(Err(error)) => {
                *fields.feedback = Some(format!(
                    "SSH login succeeded. Could not read the SFTP home. Enter it manually. {error}"
                ));
            }
        }
        if matches!(self.section, Section::Tools) {
            draft.tool_bundle.invalidate_review();
        }
    }
}

fn home_path(reply: serde_json::Value) -> Result<String, String> {
    let Some([entry]) = reply["entries"].as_array().map(Vec::as_slice) else {
        return Err("Expected one SFTP home directory".into());
    };
    let path = entry["filename"].as_str().unwrap_or_default();
    validate_dotfiles_home(path).map_err(|e| e.to_string())?;
    if path.trim() != path {
        return Err("The SFTP home ends in whitespace".into());
    }
    Ok(path.into())
}

impl TerminalApp {
    pub(in crate::app) fn connected_profile_session(
        &self,
        draft: &ProfileDraft,
        target: ToolPane,
        fingerprint: &str,
    ) -> Option<&Session> {
        if self.dotfile_account(draft)?.verified_pane(fingerprint) != Some(target) {
            return None;
        }
        let Page::Terminal(live) = &self.tabs.get(self.tab_for_pane(target.pane)?)?.page else {
            return None;
        };
        (!live.read_only.get()).then_some(&live.session)
    }

    pub(in crate::app) fn dotfile_account(&self, draft: &ProfileDraft) -> Option<Account> {
        let alias = draft.host_key_alias();
        let source = draft.setup_source.map(|(_, source)| source);
        let mut matched: Option<Account> = None;
        for tab in self.tabs.entries() {
            let Page::Terminal(live) = &tab.value.page else {
                continue;
            };
            if !live.session.is_direct_ssh_shell() {
                continue;
            }
            let Some(generation) = live.session.ssh_connection_generation() else {
                continue;
            };
            let Some(conn) = live.session.ssh_connection_at(generation) else {
                continue;
            };
            if conn.options().host_key_alias != alias
                || conn.options().proxy_jump != draft.proxy_jump
            {
                continue;
            }
            let Ok(fingerprint) = profile_fingerprint(draft, conn.verified_endpoint()) else {
                continue;
            };
            if matched
                .as_ref()
                .is_some_and(|previous| previous.fingerprint != fingerprint)
            {
                return None;
            }
            let pane = ToolPane {
                pane: live.session.pane_id,
                generation,
            };
            let candidate = Account {
                fingerprint,
                pane: Some(pane),
                read_only: live.read_only.get(),
                checked_home: None,
            };
            if matched
                .as_ref()
                .is_none_or(|old| old.prefer(&candidate, source))
            {
                matched = Some(candidate);
            }
        }
        // Contextual setup belongs to one login. Never substitute another tab
        // or a reconnected shell for its SFTP home lookup.
        if matched
            .as_ref()
            .is_some_and(|account| source.is_none() || account.pane == source)
        {
            return matched;
        }
        let verified = draft.test.result.as_ref()?.as_ref().ok()?;
        let peer = &verified.route.destination;
        if peer.host_key_alias != alias {
            return None;
        }
        let fingerprint = profile_fingerprint(
            draft,
            (&peer.host, &peer.user, peer.port, &peer.key_fingerprint),
        )
        .ok()?;
        Some(Account {
            fingerprint,
            pane: None,
            read_only: false,
            checked_home: verified.sftp_home.clone().filter(|_| source.is_none()),
        })
    }

    pub(super) fn use_dotfile_account(
        &mut self,
        id: TabId,
        offered: Account,
        ctx: &ComponentContext<Self>,
    ) {
        self.use_profile_account(id, Section::Dotfiles, offered, ctx);
    }

    pub(in crate::app) fn use_profile_account(
        &mut self,
        id: TabId,
        section: Section,
        offered: Account,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let current = self.dotfile_account(draft);
        let input = offered.pane.and_then(|target| {
            self.tabs
                .entries()
                .iter()
                .find_map(|tab| match &tab.value.page {
                    Page::Terminal(live) if live.session.pane_id == target.pane => {
                        Some((target, live.session.input.clone()))
                    }
                    _ => None,
                })
        });
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let fields = section.fields(draft);
        if fields.busy || fields.lookup.is_some() {
            return;
        }
        if current.as_ref() != Some(&offered) || !offered.accepts(fields.fingerprint) {
            *fields.feedback =
                Some("The verified account changed. Check the destination and try again.".into());
            return;
        }
        *fields.feedback = None;
        *fields.issue = None;
        fields.fingerprint.clone_from(&offered.fingerprint);
        if fields.home.trim().is_empty()
            && let Some(home) = &offered.checked_home
        {
            fields.home.clone_from(home);
        }
        let input = input.filter(|_| fields.home.trim().is_empty());
        let ticket = Arc::new(());
        *fields.lookup = input.as_ref().map(|_| ticket.clone());
        if matches!(section, Section::Tools) {
            draft.tool_bundle.invalidate_review();
        }
        let Some((target, input)) = input else { return };
        let rejected = section.resolved(
            id,
            ticket.clone(),
            offered.clone(),
            Err("Home lookup unavailable".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = run_pane_sftp_job(
                    input,
                    target,
                    Operation::Realpath { path: ".".into() },
                    Duration::from_secs(12),
                    None,
                )
                .and_then(home_path);
                section.resolved(id, ticket, offered, result)
            },
            rejected,
        );
    }

    pub(in crate::app) fn finish_profile_account(
        &mut self,
        id: TabId,
        section: Section,
        ticket: &Arc<()>,
        offered: &Account,
        result: Result<String, String>,
    ) {
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let current = self.dotfile_account(draft);
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        section.finish(draft, ticket, offered, current.as_ref(), result);
    }
}

impl Section {
    fn finish(
        self,
        draft: &mut ProfileDraft,
        ticket: &Arc<()>,
        offered: &Account,
        current: Option<&Account>,
        result: Result<String, String>,
    ) {
        let one_time = draft.one_time_setup();
        let fields = self.fields(draft);
        if fields
            .lookup
            .take_if(|pending| Arc::ptr_eq(pending, ticket))
            .is_none()
        {
            return;
        }
        if current != Some(offered) || !offered.accepts(fields.fingerprint) {
            *fields.feedback = Some(
                "The SSH connection changed. Check the account and retry the home lookup.".into(),
            );
            return;
        }
        match result {
            Ok(home) if fields.home.trim().is_empty() => *fields.home = home,
            Ok(_) => (),
            Err(error) => {
                let label = match self {
                    Section::Dotfiles => "Remote SFTP home",
                    Section::Tools => "Tool bundle SFTP home",
                };
                let retry = if one_time {
                    "Retry the review or choose Show full profile to enter the home manually."
                } else {
                    "Enter it manually."
                };
                *fields.feedback = Some(format!("Could not read {label}. {retry} {error}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_time_account_details_follow_only_the_verified_source_login() {
        let target = ToolPane {
            pane: 3,
            generation: 7,
        };
        let mut login = Account {
            pane: Some(target),
            fingerprint: "verified".into(),
            checked_home: None,
            read_only: false,
        };
        for section in [Section::Dotfiles, Section::Tools] {
            let mut draft = ProfileDraft {
                setup_source: Some((section, target)),
                compact_setup: true,
                ..Default::default()
            };
            let mut offer = Offer {
                section,
                bundle: "",
                home: "",
                fingerprint: "",
                busy: false,
                looking_up: false,
            };
            assert!(offer.setup_login(&draft, Some(&login)).is_some());
            assert!(offer.setup_login(&draft, None).is_none());
            assert!(offer.home_summary().contains("Review on SSH"));
            offer.looking_up = true;
            assert!(offer.home_summary().starts_with("Reading"));
            offer.looking_up = false;
            offer.home = "/home/operator";
            offer.fingerprint = "verified";
            assert_eq!(offer.home_summary(), "SFTP home · /home/operator");
            assert!(offer.setup_login(&draft, Some(&login)).is_some());
            offer.fingerprint = "other";
            assert!(offer.setup_login(&draft, Some(&login)).is_none());
            offer.fingerprint = "";
            login.read_only = true;
            assert!(offer.setup_login(&draft, Some(&login)).is_none());
            login.read_only = false;
            draft.setup_source = Some((
                section,
                ToolPane {
                    generation: 8,
                    ..target
                },
            ));
            assert!(offer.setup_login(&draft, Some(&login)).is_none());
        }
    }

    #[test]
    fn sync_guides_only_missing_fields_the_login_can_supply() {
        let mut login = Account {
            checked_home: None,
            fingerprint: "key".into(),
            pane: Some(ToolPane {
                pane: 1,
                generation: 2,
            }),
            read_only: false,
        };
        for section in [Section::Dotfiles, Section::Tools] {
            let mut fields = Offer {
                section,
                bundle: "tools.json",
                home: "",
                fingerprint: "",
                busy: false,
                looking_up: false,
            };
            assert!(fields.needs_login("", None));
            assert!(fields.needs_login("key", Some(&login)));
            fields.fingerprint = "other";
            assert!(!fields.needs_login("", Some(&login)));
            fields.fingerprint = "";
            fields.home = "/manual";
            assert!(fields.needs_login("", None));
            assert!(fields.needs_login("", Some(&login)));
            assert!(!fields.needs_login("key", Some(&login)));
            fields.fingerprint = "key";
            assert!(!fields.needs_login("", Some(&login)));
            let tested = Account {
                pane: None,
                ..login.clone()
            };
            fields.home = "";
            assert!(!fields.needs_login("", Some(&tested)));
            let checked = Account {
                checked_home: Some("/home/test".into()),
                ..tested
            };
            assert!(fields.needs_login("", Some(&checked)));
            assert!(!checked.connected());
            assert!(checked.matching_pane("key").is_none());
            fields.fingerprint = "wrong";
            assert!(!fields.needs_login("", Some(&checked)));
            login.read_only = true;
        }
    }

    #[test]
    fn verified_home_respects_the_draft_and_never_grants_approval() {
        const KEY: &str = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let mut draft = ProfileDraft {
            host: "build.test".into(),
            user: "operator".into(),
            port: "2222".into(),
            ..Default::default()
        };
        draft.dotfiles.expanded = true;
        draft.test.result = Some(Ok(crate::app::profile_test::Verified {
            sftp_home: None,
            route: Arc::new(w11term::ssh::VerifiedSshRoute {
                destination: w11term::ssh::VerifiedSshPeer {
                    host: draft.host.clone(),
                    user: draft.user.clone(),
                    port: 2222,
                    key_fingerprint: KEY.into(),
                    authentication: w11term::ssh::VerifiedSshAuthentication::None,
                    host_key_alias: None,
                    initial_algorithms: None,
                },
                jump_hosts: vec![],
            }),
            timings: String::new(),
        }));
        let checked = || CheckedAccount {
            section: Section::Dotfiles,
            fingerprint: String::new(),
            home: Home::Lookup(Ok("/home/operator".into())),
        };
        assert_eq!(
            Section::Dotfiles.begin_check(&mut draft, &Home::Lookup(())),
            Some(String::new())
        );
        draft.user = "edited".into();
        checked().fill(&mut draft);
        assert!(draft.dotfiles.home.is_empty() && draft.dotfiles.fingerprint.is_empty());
        draft.user = "operator".into();
        draft.dotfiles.home = "/manual".into();
        checked().fill(&mut draft);
        assert_eq!(draft.dotfiles.home, "/manual");
        assert!(draft.dotfiles.fingerprint.is_empty());
        CheckedAccount {
            home: Home::Manual("/old".into()),
            ..checked()
        }
        .fill(&mut draft);
        assert!(draft.dotfiles.fingerprint.is_empty());
        CheckedAccount {
            home: Home::Manual("/manual".into()),
            ..checked()
        }
        .fill(&mut draft);
        assert_eq!(draft.dotfiles.fingerprint, KEY);
        assert_eq!(draft.dotfiles.home, "/manual");
        assert!(
            draft
                .test
                .result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .sftp_home
                .is_none()
        );
        assert!(draft.dotfiles.approval().is_none());
        draft.dotfiles.home.clear();
        draft.dotfiles.fingerprint = "keep-this".into();
        checked().fill(&mut draft);
        assert_eq!(draft.dotfiles.fingerprint, "keep-this");
        assert!(draft.dotfiles.home.is_empty());
        CheckedAccount {
            fingerprint: "keep-this".into(),
            ..checked()
        }
        .fill(&mut draft);
        assert!(draft.dotfiles.error.as_deref().unwrap().contains("differs"));
        draft.dotfiles.fingerprint.clear();
        CheckedAccount {
            home: Home::Lookup(Err("missing subsystem".into())),
            ..checked()
        }
        .fill(&mut draft);
        assert_eq!(draft.dotfiles.fingerprint, KEY);
        assert!(draft.dotfiles.home.is_empty());
        assert!(
            draft
                .dotfiles
                .error
                .as_deref()
                .unwrap()
                .contains("missing subsystem")
        );
        CheckedAccount {
            fingerprint: KEY.into(),
            ..checked()
        }
        .fill(&mut draft);
        assert_eq!(draft.dotfiles.home, "/home/operator");
        assert!(draft.dotfiles.error.is_none());
        assert_eq!(
            draft
                .test
                .result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .sftp_home
                .as_deref(),
            Some("/home/operator")
        );
        assert!(draft.dotfiles.approval().is_none());
        assert!(draft.tool_bundle.approval().is_none());
        draft.clear_feedback();
        assert!(draft.test.result.is_none());
    }

    #[test]
    fn uses_one_canonical_absolute_home_only() {
        let resolve = |paths: &[&str]| {
            home_path(
                serde_json::json!({"entries": paths.iter().map(|path| serde_json::json!({"filename":path})).collect::<Vec<_>>()}),
            )
        };
        assert_eq!(resolve(&["/root"]).unwrap(), "/root");
        for bad in [
            &[][..],
            &["."],
            &["/tmp/../home"],
            &["/home "],
            &["/root", "/home"],
        ] {
            assert!(resolve(bad).is_err());
        }
    }

    #[test]
    fn never_replace_a_different_user_entered_host_key() {
        let account = Account {
            checked_home: None,
            fingerprint: "key-A".into(),
            pane: None,
            read_only: false,
        };
        let mut editor = Editor::default();
        assert!(account.matches(&editor));
        editor.fingerprint = "key-B".into();
        assert!(!account.matches(&editor));
    }

    #[test]
    fn connected_review_can_fill_blanks_but_needs_a_live_pane_and_valid_edits() {
        let mut account = Account {
            checked_home: None,
            fingerprint: "key-A".into(),
            pane: None,
            read_only: false,
        };
        let mut editor = Editor {
            bundle: "custom.json".into(),
            ..Default::default()
        };
        assert!(account.review_pane(&editor).is_none());
        account.pane = Some(ToolPane {
            pane: 9,
            generation: 3,
        });
        assert!(account.review_pane(&editor) == account.pane);
        editor.bundle.clear();
        assert!(account.review_pane(&editor).is_none());
        assert!(account.startup_pane(&editor) == account.pane);
        account.read_only = true;
        assert!(account.startup_pane(&editor).is_none());
        account.read_only = false;
        editor.bundle = "custom.json".into();
        editor.fingerprint = "key-B".into();
        assert!(account.review_pane(&editor).is_none());
        assert!(account.startup_pane(&editor).is_none());
        editor.fingerprint = "key-A".into();
        editor.home = "relative".into();
        assert!(account.review_pane(&editor).is_none());
        editor.home = "/home/operator".into();
        assert!(account.review_pane(&editor) == account.pane);
        editor.shell = DotfileShell::Zsh;
        editor.zdotdir = "../other".into();
        assert!(account.review_pane(&editor).is_none());
    }

    #[test]
    fn review_prefers_writable_logins_without_retargeting_history() {
        let first = Account {
            checked_home: None,
            fingerprint: "key-A".into(),
            pane: Some(ToolPane {
                pane: 1,
                generation: 1,
            }),
            read_only: true,
        };
        let second = Account {
            pane: Some(ToolPane {
                pane: 2,
                generation: 1,
            }),
            read_only: false,
            ..first.clone()
        };
        assert!(first.connected());
        assert!(first.matching_pane("key-A").is_none());
        assert!(first.prefer(&second, None));
        assert!(!second.prefer(&first, None));
        assert!(!first.prefer(&second, first.pane));
        assert!(second.prefer(&first, first.pane));
        assert!(second.matching_pane("") == second.pane);
        assert!(second.matching_pane("key-B").is_none());
    }

    #[test]
    fn tool_home_lookup_requires_the_same_request_and_ssh_generation() {
        let mut draft = ProfileDraft::default();
        let account = |generation| Account {
            checked_home: None,
            fingerprint: "key-A".into(),
            read_only: false,
            pane: Some(ToolPane {
                pane: 1,
                generation,
            }),
        };
        let offered = account(3);
        let ticket = Arc::new(());
        let tools = Section::Tools;
        *tools.fields(&mut draft).lookup = Some(ticket.clone());
        let result = || Ok("/home/selected".into());
        tools.finish(
            &mut draft,
            &Arc::new(()),
            &offered,
            Some(&offered),
            result(),
        );
        assert!(tools.fields(&mut draft).lookup.is_some());
        tools.finish(&mut draft, &ticket, &offered, Some(&account(4)), result());
        assert!(tools.fields(&mut draft).lookup.is_none());
        assert!(tools.fields(&mut draft).feedback.is_some());
        assert!(tools.fields(&mut draft).home.is_empty());
        *tools.fields(&mut draft).lookup = Some(ticket.clone());
        *tools.fields(&mut draft).home = "/home/manual".into();
        tools.finish(&mut draft, &ticket, &offered, Some(&offered), result());
        assert_eq!(tools.fields(&mut draft).home.as_str(), "/home/manual");
        assert!(draft.dotfiles.home.is_empty());
        assert!(draft.tool_bundle.approval().is_none());
    }
}
