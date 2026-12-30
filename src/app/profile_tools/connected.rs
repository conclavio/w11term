//! A one-time tool install belongs to the profile editor and one verified login.
use super::*;
use w11term::sftp::validate_dotfiles_home;

#[derive(PartialEq)]
pub(in crate::app) struct ConnectedReview {
    pub(in crate::app) id: TabId,
    pub(in crate::app) settings: ToolSync,
    one_time: bool,
    follow_manifest: bool,
    reused: Option<Arc<profile_field::saved::Saved>>,
    local_digest: Option<String>,
    prepared_pin: Option<String>,
}

impl ConnectedReview {
    pub(super) fn from_draft(id: TabId, draft: &ProfileDraft, base: &Path) -> Option<Self> {
        let editor = &draft.tool_bundle;
        if !editor.can_review(draft) {
            return None;
        }
        let mut settings = editor.candidate(draft, base).ok()?;
        // Account and PATH edits do not remove the pin or relax the approved
        // destination of this file, even if the draft toggles Follow changes.
        if let Some(saved) = editor
            .approved
            .as_ref()
            .filter(|s| profile_field::same_manifest_path(&s.bundle, &settings.bundle))
        {
            settings.manifest_sha256.clone_from(&saved.manifest_sha256);
            settings.name.clone_from(&saved.name);
            settings.bin_directory.clone_from(&saved.bin_directory);
        }
        Some(Self {
            id,
            one_time: draft.one_time_setup(),
            reused: editor.reused_for(&settings.bundle),
            prepared_pin: editor.prepared_pin(&settings.bundle),
            settings,
            follow_manifest: editor.follow_manifest,
            local_digest: editor.reviewed.as_ref().map(|r| r.manifest_sha256.clone()),
        })
    }

    // Only the full local manifest can authorize sync. The SSH plan picks
    // builds for this host and cannot supply the manifest or its digest.
    pub(in crate::app) fn sync_review(
        &self,
        bundle: &UtilityBundle,
        digest: &str,
    ) -> Option<Arc<ReviewedBundle>> {
        if self.one_time || self.local_digest.is_some() {
            return None;
        }
        self.check_manifest(bundle, digest).ok()?;
        Some(ReviewedBundle::from_manifest(
            Box::new(self.settings.clone()),
            bundle.clone(),
            digest.to_owned(),
            self.follow_manifest,
        ))
    }

    pub(in crate::app) fn check_manifest(
        &self,
        bundle: &UtilityBundle,
        digest: &str,
    ) -> Result<(), String> {
        builtins::check_pin(self.prepared_pin.as_deref(), digest)?;
        if let Some(source) = &self.reused {
            source.check_tools(bundle, digest)?;
        }
        let saved = &self.settings;
        if saved
            .manifest_sha256
            .as_deref()
            .is_some_and(|pin| !pin.trim().eq_ignore_ascii_case(digest))
            || (!saved.name.is_empty()
                && (bundle.name != saved.name || bundle.bin_directory != saved.bin_directory))
        {
            return Err("The manifest differs from the approved bundle. Review locally and approve the new settings first.".into());
        }
        if self
            .local_digest
            .as_deref()
            .is_some_and(|seen| seen != digest)
        {
            return Err(
                "The manifest changed since the local review. Review locally again.".into(),
            );
        }
        Ok(())
    }
}

impl Editor {
    fn can_review(&self, draft: &ProfileDraft) -> bool {
        self.expanded && self.idle() && self.local.is_none() && draft.save_blocker().is_none()
    }

    pub(super) fn review_pane(&self, account: &Account) -> Option<ToolPane> {
        self.setup_pane(account)
            .filter(|_| !self.bundle.trim().is_empty())
    }

    // A preset can be reviewed before it has a local manifest path.
    fn setup_pane(&self, account: &Account) -> Option<ToolPane> {
        account.matching_pane(&self.fingerprint).filter(|_| {
            (self.home.trim().is_empty() || validate_dotfiles_home(self.home.trim()).is_ok())
                && self.path_shell.is_none_or(|shell| {
                    profile_field::startup(shell, &self.zdotdir, &self.fish_config_dir).is_ok()
                })
        })
    }

    fn can_review_preset(&self, draft: &ProfileDraft, target: ToolPane) -> bool {
        draft.one_time_setup()
            && draft.setup_source == Some((Section::Tools, target))
            && self.bundle.trim().is_empty()
            && self.can_review(draft)
    }

    pub(super) fn preset_pane(&self, draft: &ProfileDraft, account: &Account) -> Option<ToolPane> {
        self.setup_pane(account)
            .filter(|&target| self.can_review_preset(draft, target))
    }

    fn take_review_lookup(&mut self, ticket: &Arc<()>) -> bool {
        self.review_after_lookup
            .take_if(|pending| Arc::ptr_eq(pending, ticket))
            .is_some()
            && self
                .lookup
                .as_ref()
                .is_some_and(|lookup| Arc::ptr_eq(lookup, ticket))
    }
}

impl TerminalApp {
    // Recheck the same writable login both when the user clicks and after the
    // asynchronous manifest selection, before starting any work on SSH.
    pub(super) fn can_review_tool_preset(&self, id: TabId, target: ToolPane) -> bool {
        if self.tabs.active_id() != Some(id) || !self.command_reference.can_review_tools(id, target)
        {
            return false;
        }
        let Some(Page::NewProfile(draft)) = self.tabs.active().map(|tab| &tab.page) else {
            return false;
        };
        self.dotfile_account(draft)
            .and_then(|account| draft.tool_bundle.preset_pane(draft, &account))
            == Some(target)
    }

    pub(in crate::app) fn connected_tool_draft(
        &self,
        id: TabId,
        target: ToolPane,
    ) -> Option<(ConnectedReview, &Session)> {
        if self.tabs.active_id() != Some(id) {
            return None;
        }
        let Page::NewProfile(draft) = &self.tabs.active()?.page else {
            return None;
        };
        let base = self.store.path().parent().unwrap_or(Path::new("."));
        let review = ConnectedReview::from_draft(id, draft, base)?;
        let session =
            self.connected_profile_session(draft, target, &review.settings.fingerprint)?;
        Some((review, session))
    }

    pub(super) fn review_connected_tools(
        &mut self,
        id: TabId,
        target: ToolPane,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(Page::NewProfile(draft)) = self.tabs.active().map(|tab| &tab.page) else {
            return;
        };
        let editor = &draft.tool_bundle;
        let error = if !self.command_reference.can_review_tools(id, target) {
            "Finish the open Command reference review or edit before starting another."
        } else {
            if editor.can_review(draft)
                && (editor.home.trim().is_empty()
                    || (editor.fingerprint.trim().is_empty() && editor.reviewed.is_none()))
                && let Some(offer) = self.dotfile_account(draft)
                && editor.review_pane(&offer) == Some(target)
            {
                let needs_home = editor.home.trim().is_empty();
                self.use_profile_account(id, Section::Tools, offer, ctx);
                if needs_home {
                    if let Some(Page::NewProfile(draft)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                    {
                        draft.tool_bundle.review_after_lookup = draft.tool_bundle.lookup.clone();
                    }
                    return;
                }
            }
            if let Some((review, _)) = self.connected_tool_draft(id, target) {
                if let Some(Page::NewProfile(draft)) =
                    self.tabs.get_mut(id).map(|tab| &mut tab.page)
                {
                    draft.tool_bundle.feedback = None;
                }
                self.open_profile_tools_review(target, review, ctx);
                return;
            }
            "Check the draft and its matching writable SSH connection, then review again."
        };
        if let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) {
            draft.tool_bundle.feedback = Some(error.into());
        }
    }

    pub(super) fn finish_tool_lookup(
        &mut self,
        id: TabId,
        ticket: &Arc<()>,
        offered: &Account,
        result: Result<String, String>,
        ctx: &ComponentContext<Self>,
    ) {
        let then_review = self.tabs.get_mut(id).and_then(|tab| {
            let Page::NewProfile(draft) = &mut tab.page else {
                return None;
            };
            let editor = &mut draft.tool_bundle;
            if !editor.take_review_lookup(ticket) {
                return None;
            }
            editor.review_pane(offered)
        });
        self.finish_profile_account(id, Section::Tools, ticket, offered, result);
        if let Some(target) = then_review
            && self.tabs.active_id() == Some(id)
            && let Some(Page::NewProfile(draft)) = self.tabs.active().map(|tab| &tab.page)
            && draft.tool_bundle.feedback.is_none()
            && !draft.tool_bundle.home.trim().is_empty()
        {
            self.review_connected_tools(id, target, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> ProfileDraft {
        let mut draft = ProfileDraft {
            host: "example.test".into(),
            user: "test".into(),
            port: "22".into(),
            fingerprint: format!("SHA256:{}", "A".repeat(43)),
            ..Default::default()
        };
        draft.tool_bundle.expanded = true;
        draft.tool_bundle.bundle = "test.json".into();
        draft.tool_bundle.home = "/home/test".into();
        draft
    }

    fn snapshot(draft: &ProfileDraft) -> ConnectedReview {
        ConnectedReview::from_draft(17, draft, Path::new(".")).unwrap()
    }

    #[test]
    fn approval_guidance_identifies_missing_setup_before_asking_for_a_review() {
        let mut draft = profile();
        let hint = |draft: &ProfileDraft| {
            draft
                .tool_bundle
                .approval_hint(draft, Path::new("."), false)
        };
        assert!(hint(&draft).contains("Review on SSH"));
        draft.tool_bundle.home.clear();
        assert!(hint(&draft).contains("SFTP home"));
        draft.fingerprint.clear();
        assert!(hint(&draft).contains("host key"));
        draft.tool_bundle.bundle.clear();
        assert!(hint(&draft).contains("Choose or create"));
    }

    #[test]
    fn ready_ssh_plan_offers_the_full_manifest_without_approving_or_changing_the_plan() {
        let mut draft = profile();
        draft.tool_bundle.path_shell = Some(DotfileShell::Fish);
        draft.tool_bundle.fish_config_dir = "xdg settings/fish".into();
        let original = snapshot(&draft);
        let bundle = w11term::sftp::builtin_tool_bundle("rg").unwrap();
        let digest = "a".repeat(64);
        let offered = original.sync_review(&bundle, &digest).unwrap();
        assert_eq!(offered.tools, bundle.tools);
        assert_eq!(offered.approval.name, bundle.name);
        assert_eq!(offered.approval.bin_directory, bundle.bin_directory);
        assert_eq!(offered.approval.add_to_path, original.settings.add_to_path);
        assert_eq!(offered.manifest_sha256, digest);
        assert_eq!(offered.approval.manifest_sha256.as_ref(), Some(&digest));
        draft.tool_bundle.set_ssh_review(Some(offered.clone()));
        assert!(draft.tool_bundle.approval().is_none());
        assert!(snapshot(&draft) == original);
        assert!(Editor::approve(&mut draft, Path::new("."), &offered));
        assert_eq!(draft.tool_bundle.approved.as_ref(), Some(&offered.approval));
        assert!(draft.tool_bundle.ssh_reviewed.is_none());
        let approved = snapshot(&draft);
        assert!(approved != original);
        assert!(approved.sync_review(&bundle, &"b".repeat(64)).is_none());
    }

    #[test]
    fn stale_or_replaced_plans_cannot_approve_sync_even_for_the_same_manifest() {
        let mut draft = profile();
        draft.tool_bundle.follow_manifest = true;
        let base = Path::new(".");
        let original = snapshot(&draft);
        let bundle = w11term::sftp::builtin_tool_bundle("rg").unwrap();
        let offer = || original.sync_review(&bundle, "seen").unwrap();
        let old = offer();
        draft.tool_bundle.set_ssh_review(Some(old.clone()));
        draft.tool_bundle.set_ssh_review(None);
        assert!(snapshot(&draft) == original);
        assert!(!Editor::approve(&mut draft, base, &old));
        let latest = offer();
        draft.tool_bundle.set_ssh_review(Some(latest.clone()));
        assert!(!Editor::approve(&mut draft, base, &old));
        draft.host = "other.test".into();
        assert!(!Editor::approve(&mut draft, base, &latest));
        draft.host = "example.test".into();
        draft.tool_bundle.work = Some(Arc::new(()));
        assert!(!Editor::approve(&mut draft, base, &latest));
        draft.tool_bundle.work = None;
        assert!(draft.tool_bundle.approval().is_none());
        assert!(Editor::approve(&mut draft, base, &latest));
        assert!(
            draft
                .tool_bundle
                .approval()
                .unwrap()
                .manifest_sha256
                .is_none()
        );
        assert!(!Editor::approve(&mut draft, base, &latest));
    }

    #[test]
    fn compact_setup_and_explicit_local_review_take_precedence_over_ssh() {
        let mut draft = profile();
        let base = Path::new(".");
        let bundle = w11term::sftp::builtin_tool_bundle("rg").unwrap();
        let full = snapshot(&draft);
        let ssh = full.sync_review(&bundle, "seen").unwrap();
        draft.tool_bundle.set_ssh_review(Some(ssh.clone()));
        draft.compact_setup = true;
        draft.setup_source = Some((
            Section::Tools,
            ToolPane {
                pane: 2,
                generation: 1,
            },
        ));
        let compact = snapshot(&draft);
        assert!(compact != full);
        assert!(compact.sync_review(&bundle, "seen").is_none());
        assert!(!Editor::approve(&mut draft, base, &ssh));
        draft.compact_setup = false;
        draft.tool_bundle.edited();
        assert!(draft.tool_bundle.ssh_reviewed.is_none());
        let local = ReviewedBundle::from_manifest(
            Box::new(full.settings),
            bundle.clone(),
            "seen".into(),
            false,
        );
        draft.tool_bundle.reviewed = Some(local.clone());
        let reviewed = snapshot(&draft);
        assert!(reviewed.sync_review(&bundle, "seen").is_none());
        assert!(reviewed.sync_review(&bundle, "changed").is_none());
        draft.tool_bundle.set_ssh_review(Some(ssh.clone()));
        assert!(!Editor::approve(&mut draft, base, &ssh));
        draft.tool_bundle.set_ssh_review(None);
        assert!(snapshot(&draft) == reviewed);
        assert!(Editor::approve(&mut draft, base, &local));
    }

    #[test]
    fn preset_review_needs_the_same_empty_one_time_draft_and_login() {
        let target = ToolPane {
            pane: 2,
            generation: 1,
        };
        let mut draft = profile();
        draft.compact_setup = true;
        draft.setup_source = Some((Section::Tools, target));
        assert!(!draft.tool_bundle.can_review_preset(&draft, target));
        draft.tool_bundle.bundle.clear();
        assert!(draft.tool_bundle.can_review_preset(&draft, target));
        for other in [
            ToolPane { pane: 3, ..target },
            ToolPane {
                generation: 2,
                ..target
            },
        ] {
            assert!(!draft.tool_bundle.can_review_preset(&draft, other));
        }
        draft.tool_bundle.lookup = Some(Arc::new(()));
        assert!(!draft.tool_bundle.can_review_preset(&draft, target));
        draft.tool_bundle.lookup = None;
        draft.generating = true;
        assert!(!draft.tool_bundle.can_review_preset(&draft, target));
        draft.generating = false;
        draft.setup_source = Some((Section::Dotfiles, target));
        assert!(!draft.tool_bundle.can_review_preset(&draft, target));
        draft.setup_source = Some((Section::Tools, target));
        draft.compact_setup = false;
        assert!(!draft.tool_bundle.can_review_preset(&draft, target));
    }

    #[test]
    fn only_the_pending_explicit_review_can_continue_after_home_lookup() {
        let mut editor = profile().tool_bundle;
        let request = Arc::new(());
        editor.lookup = Some(request.clone());
        assert!(!editor.take_review_lookup(&request));
        editor.review_after_lookup = editor.lookup.clone();
        assert!(!editor.take_review_lookup(&Arc::new(())));
        assert!(editor.take_review_lookup(&request));
        assert!(!editor.take_review_lookup(&request));
        editor.review_after_lookup = editor.lookup.clone();
        editor.edited();
        assert!(!editor.take_review_lookup(&request));
    }

    #[test]
    fn prepared_manifest_is_pinned_before_first_connected_review() {
        let mut draft = profile();
        let bundle = w11term::sftp::builtin_tool_bundle("rg").unwrap();
        let path = snapshot(&draft).settings.bundle;
        draft.tool_bundle.prepared = Some((path, "original".into()));
        draft.tool_bundle.follow_manifest = true;
        draft.tool_bundle.bundle = r"sibling\..\TEST.json".into();
        let review = snapshot(&draft);
        assert!(review.check_manifest(&bundle, "original").is_ok());
        assert!(review.check_manifest(&bundle, "modified").is_err());
        draft.tool_bundle.bundle = "other.json".into();
        assert!(snapshot(&draft).check_manifest(&bundle, "modified").is_ok());
    }

    #[test]
    fn account_and_path_edits_cannot_relax_saved_manifest_checks() {
        let mut draft = profile();
        let bundle = w11term::sftp::builtin_tool_bundle("rg").unwrap();
        let mut approved = snapshot(&draft).settings;
        approved.name.clone_from(&bundle.name);
        approved.bin_directory.clone_from(&bundle.bin_directory);
        approved.manifest_sha256 = Some("A".repeat(64));
        draft.tool_bundle.approved = Some(Box::new(approved));
        let original = snapshot(&draft);
        draft.tool_bundle.path_shell = Some(DotfileShell::Fish);
        draft.tool_bundle.home = "/edited".into();
        draft.tool_bundle.follow_manifest = true;
        let edited = snapshot(&draft);
        assert!(original != edited);
        assert!(edited.check_manifest(&bundle, &"a".repeat(64)).is_ok());
        assert!(edited.check_manifest(&bundle, &"b".repeat(64)).is_err());
        draft.tool_bundle.bundle = r"subdir\..\TEST.json".into();
        assert!(
            snapshot(&draft)
                .check_manifest(&bundle, &"b".repeat(64))
                .is_err()
        );
        draft.tool_bundle.approved.as_mut().unwrap().manifest_sha256 = None;
        let mut changed = bundle.clone();
        changed.bin_directory = "different".into();
        assert!(snapshot(&draft).check_manifest(&changed, "new").is_err());
        draft.tool_bundle.bundle = "another.json".into();
        assert!(snapshot(&draft).check_manifest(&changed, "new").is_ok());
    }

    #[test]
    fn reused_manifest_checks_survive_a_path_alias_and_follow_toggle_on_ssh() {
        use profile_field::saved::{Kind, eligible};
        let mut draft = profile();
        let key = draft.fingerprint.clone();
        let bundle = w11term::sftp::builtin_tool_bundle("rg").unwrap();
        let mut catalog = Profiles::default();
        catalog.profile_order.push("East".into());
        catalog.profiles.insert("East".into(), serde_json::from_value(serde_json::json!({
            "host": "east.test", "user": "operator", "auth": "agent", "host_key": key,
            "tool_bundle": {
                "host": "east.test", "user": "operator", "port": 22, "fingerprint": key,
                "home": "/home/operator", "name": bundle.name, "bin_directory": bundle.bin_directory,
                "bundle": r"C:\fleet\tools.json", "manifest_sha256": "a".repeat(64)
            }
        })).unwrap());
        let source = eligible(&catalog, None, Kind::Tools).pop().unwrap();
        draft.tool_bundle.reused = Some(Arc::new(source));
        draft.tool_bundle.bundle = r"C:\FLEET\subdir\..\TOOLS.json".into();
        draft.tool_bundle.follow_manifest = true;
        draft.tool_bundle.path_shell = Some(DotfileShell::Fish);
        draft.tool_bundle.edited();
        let review = snapshot(&draft);
        assert!(review.check_manifest(&bundle, &"a".repeat(64)).is_ok());
        assert!(review.check_manifest(&bundle, &"b".repeat(64)).is_err());
        assert!(draft.tool_bundle.approval().is_none());
        draft.tool_bundle.bundle = "other.json".into();
        assert!(snapshot(&draft).check_manifest(&bundle, "new").is_ok());
    }

    #[test]
    fn following_manifest_still_checks_the_local_review_and_draft() {
        let mut draft = profile();
        draft.tool_bundle.follow_manifest = true;
        let bundle = w11term::sftp::builtin_tool_bundle("rg").unwrap();
        draft.tool_bundle.reviewed = Some(Arc::new(ReviewedBundle {
            approval: Box::new(snapshot(&draft).settings),
            manifest_sha256: "seen".into(),
            tools: bundle.tools.clone(),
        }));
        let original = snapshot(&draft);
        assert!(original.check_manifest(&bundle, "changed").is_err());
        assert!(original.check_manifest(&bundle, "seen").is_ok());
        draft.tool_bundle.invalidate_review();
        assert!(snapshot(&draft) != original);
        assert!(draft.tool_bundle.approval().is_none());
        draft.tool_bundle.expanded = false;
        assert!(ConnectedReview::from_draft(17, &draft, Path::new(".")).is_none());
    }
}
