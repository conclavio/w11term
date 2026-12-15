//! Review a draft on the verified SSH transport while the profile stays open.
use super::*;

// The editor remains interactive beside the preview. Rebuild this snapshot
// before applying so neither a tab switch nor a draft edit can retarget it.
#[derive(PartialEq)]
pub(in crate::app) struct ConnectedReview {
    pub(in crate::app) id: TabId,
    pub(in crate::app) settings: DotfileSync,
    pub(in crate::app) integration: bool,
    starter: bool,
    snapshot: Option<String>,
    preview: Option<String>,
}

impl ConnectedReview {
    fn from_draft(id: TabId, draft: &ProfileDraft, base: &Path) -> Option<Self> {
        let editor = &draft.dotfiles;
        if !editor.expanded
            || !editor.can_open_setup()
            || !editor.preview.can_approve()
            || draft.save_blocker().is_some()
        {
            return None;
        }
        let mut settings = editor.candidate(draft, base).ok()?;
        // The digest covers a bundle's shell fragments. Changing only
        // the account or startup directory cannot drop a checked pin.
        if editor.approved.as_ref().is_none_or(|approved| {
            !profile_field::same_manifest_path(&approved.bundle, &settings.bundle)
                || approved.shell != settings.shell
        }) {
            settings.bundle_sha256 = None;
        }
        Some(Self {
            id,
            settings,
            integration: draft.one_time_setup() && editor.integration,
            starter: editor.integration,
            snapshot: editor.snapshot_digest(base).map(str::to_owned),
            preview: editor.preview.digest(),
        })
    }

    pub(in crate::app) fn check_shell(&self) -> Option<DotfileShell> {
        self.starter.then_some(self.settings.shell)
    }

    pub(in crate::app) fn validate_plan(
        &self,
        home: &str,
        installed: Option<&str>,
        integration: Option<&str>,
    ) -> Result<(), String> {
        if self.integration != integration.is_some() || installed.is_none() {
            return Err("The SSH review does not match this setup. Review it again.".into());
        }
        // A starter pins the local hook. The installer separately binds the
        // merged version and the verified remote baseline to the review.
        self.validate(home, integration.or(installed))
    }

    fn validate(&self, home: &str, digest: Option<&str>) -> Result<(), String> {
        if home != self.settings.home {
            return Err(
                "SFTP home differs from the profile. Check the home directory before applying."
                    .into(),
            );
        }
        let Some(digest) = digest else {
            return Err("The server review did not identify the dotfile version.".into());
        };
        if self
            .settings
            .bundle_sha256
            .as_deref()
            .is_some_and(|pin| pin != digest)
        {
            return Err("The bundle differs from the pinned version. Review and approve the new version in the profile first.".into());
        }
        if self
            .snapshot
            .as_deref()
            .is_some_and(|saved| saved != digest)
        {
            return Err(
                "The saved dotfiles bundle changed. Select the intended bundle again.".into(),
            );
        }
        if self.preview.as_deref().is_some_and(|seen| seen != digest) {
            return Err(
                "The bundle changed since the local preview. Preview the dotfile changes again."
                    .into(),
            );
        }
        Ok(())
    }
}

impl Editor {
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
    pub(super) fn start_connected_review(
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
        let editor = &draft.dotfiles;
        if self.command_reference.can_review_dotfiles(id, target)
            && editor.expanded
            && editor.can_open_setup()
            && editor.preview.can_approve()
            && draft.save_blocker().is_none()
            && (editor.home.trim().is_empty() || editor.fingerprint.trim().is_empty())
            && let Some(offer) = self.dotfile_account(draft)
            && offer.review_pane(editor) == Some(target)
        {
            let needs_home = editor.home.trim().is_empty();
            self.use_dotfile_account(id, offer, ctx);
            if needs_home {
                if let Some(Page::NewProfile(draft)) =
                    self.tabs.get_mut(id).map(|tab| &mut tab.page)
                {
                    draft.dotfiles.review_after_lookup = draft.dotfiles.lookup.clone();
                }
                return;
            }
        }
        self.review_connected_dotfiles(id, target, ctx);
    }

    pub(super) fn finish_connected_lookup(
        &mut self,
        id: TabId,
        ticket: &Arc<()>,
        offered: &account::Account,
        result: Result<String, String>,
        ctx: &ComponentContext<Self>,
    ) {
        // Only a lookup explicitly started by Review may continue. Ordinary
        // account fills and starter setup must never open a remote review.
        let then_review = self.tabs.get_mut(id).and_then(|tab| {
            let Page::NewProfile(draft) = &mut tab.page else {
                return None;
            };
            let editor = &mut draft.dotfiles;
            if !editor.take_review_lookup(ticket) {
                return None;
            }
            offered.review_pane(editor)
        });
        self.finish_profile_account(id, account::Section::Dotfiles, ticket, offered, result);
        if let Some(target) = then_review
            && self.tabs.active_id() == Some(id)
            && let Some(Page::NewProfile(draft)) = self.tabs.active().map(|tab| &tab.page)
            && draft.dotfiles.error.is_none()
            && !draft.dotfiles.home.trim().is_empty()
        {
            self.review_connected_dotfiles(id, target, ctx);
        }
    }

    pub(in crate::app) fn connected_dotfile_draft(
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

    fn review_connected_dotfiles(
        &mut self,
        id: TabId,
        target: ToolPane,
        ctx: &ComponentContext<Self>,
    ) {
        let error = if !self.command_reference.can_review_dotfiles(id, target) {
            "Finish the open Command reference review or edit before starting another."
        } else if let Some((review, _)) = self.connected_dotfile_draft(id, target) {
            if let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) {
                draft.dotfiles.error = None;
            }
            self.open_profile_dotfiles_review(target, review, ctx);
            return;
        } else {
            "Check the draft and its matching writable SSH connection, then review again."
        };
        if let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) {
            draft.dotfiles.error = Some(error.into());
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
        draft.dotfiles.expanded = true;
        draft.dotfiles.bundle = "test.json".into();
        draft.dotfiles.home = "/home/test".into();
        draft
    }

    fn snapshot(draft: &ProfileDraft) -> ConnectedReview {
        ConnectedReview::from_draft(17, draft, Path::new(".")).unwrap()
    }

    #[test]
    fn only_a_built_in_one_time_review_accepts_a_merged_version() {
        let mut draft = profile();
        draft.compact_setup = true;
        draft.setup_source = Some((
            account::Section::Dotfiles,
            ToolPane {
                pane: 7,
                generation: 2,
            },
        ));
        draft.dotfiles.integration = true;
        draft.dotfiles.snapshot_version = Some("script".into());
        let review = snapshot(&draft);
        assert_eq!(review.check_shell(), Some(DotfileShell::Bash));
        let validate = |version, hook| review.validate_plan("/home/test", version, hook);
        assert!(validate(Some("merged"), Some("script")).is_ok());
        assert!(validate(Some("merged"), Some("other")).is_err());
        assert!(validate(None, Some("script")).is_err());
        assert!(validate(Some("script"), None).is_err());
        assert!(
            review
                .validate_plan("/other", Some("merged"), Some("script"))
                .is_err()
        );
        draft.compact_setup = false;
        let full = snapshot(&draft);
        assert!(!full.integration);
        assert_eq!(full.check_shell(), Some(DotfileShell::Bash));
        assert!(
            full.validate_plan("/home/test", Some("merged"), Some("script"))
                .is_err()
        );
        assert!(
            full.validate_plan("/home/test", Some("script"), None)
                .is_ok()
        );
        draft.compact_setup = true;
        draft.dotfiles.select_bundle("my-bundle.json".into());
        assert!(!snapshot(&draft).integration);
        assert_eq!(snapshot(&draft).check_shell(), None);
    }

    #[test]
    fn only_the_one_requested_home_lookup_can_open_the_review() {
        let mut editor = profile().dotfiles;
        let request = Arc::new(());
        editor.lookup = Some(request.clone());
        assert!(!editor.take_review_lookup(&request));
        editor.review_after_lookup = editor.lookup.clone();
        assert!(!editor.take_review_lookup(&Arc::new(())));
        assert!(editor.take_review_lookup(&request));
        assert!(!editor.take_review_lookup(&request));
        editor.review_after_lookup = editor.lookup.clone();
        editor.select_bundle("new.json".into());
        assert!(!editor.take_review_lookup(&request));
        editor.review_after_lookup = editor.lookup.clone();
        editor.lookup = None;
        assert!(!editor.take_review_lookup(&request));
    }

    #[test]
    fn reselecting_a_saved_bundle_keeps_the_source_pin_for_its_own_shell() {
        let mut draft = profile();
        let editor = &mut draft.dotfiles;
        editor.reused_pin = Some((
            DotfileShell::Bash,
            r"C:\fleet\prompt.json".into(),
            "source".into(),
        ));
        editor.select_bundle("other.json".into());
        assert_eq!(editor.snapshot_digest(Path::new(".")), None);
        editor.select_bundle(r" C:\FLEET\subdir\..\PROMPT.json ".into());
        editor.shell = DotfileShell::Zsh;
        assert_eq!(editor.snapshot_digest(Path::new(".")), None);
        editor.shell = DotfileShell::Bash;
        editor.pin_version = false;
        assert_eq!(editor.snapshot_digest(Path::new(".")), Some("source"));
        let review = snapshot(&draft);
        assert!(review.validate("/home/test", Some("changed")).is_err());
        assert!(review.validate("/home/test", Some("source")).is_ok());
    }

    #[test]
    fn connected_review_checks_home_and_all_retained_digests() {
        let mut review = snapshot(&profile());
        let digest = Some("current");
        assert!(review.validate("/other", digest).is_err());
        assert!(review.validate("/home/test", None).is_err());
        review.snapshot = Some("saved".into());
        review.preview = Some("current".into());
        assert!(review.validate("/home/test", digest).is_err());
        review.snapshot = Some("current".into());
        review.preview = Some("old".into());
        assert!(review.validate("/home/test", digest).is_err());
        review.preview = Some("current".into());
        assert!(review.validate("/home/test", digest).is_ok());
    }

    #[test]
    fn changing_zdotdir_keeps_the_version_check_on_the_same_zsh_bundle() {
        let mut draft = profile();
        draft.dotfiles.shell = DotfileShell::Zsh;
        let mut settings = snapshot(&draft).settings;
        settings.bundle_sha256 = Some("approved".into());
        draft.dotfiles.pin_version = true;
        draft.dotfiles.approved = Some(Box::new(settings));
        let original = snapshot(&draft);
        draft.dotfiles.zdotdir = ".config/zsh".into();
        let moved = snapshot(&draft);
        assert!(moved != original);
        assert!(moved.validate("/home/test", Some("replacement")).is_err());
        assert!(moved.validate("/home/test", Some("approved")).is_ok());
        draft.dotfiles.pin_version = false;
        assert!(
            snapshot(&draft)
                .validate("/home/test", Some("replacement"))
                .is_ok()
        );
    }

    #[test]
    fn pin_stays_with_approved_settings_and_edits_invalidate_the_review() {
        let mut draft = profile();
        let mut settings = snapshot(&draft).settings;
        settings.bundle_sha256 = Some("approved".into());
        draft.dotfiles.pin_version = true;
        draft.dotfiles.approved = Some(Box::new(settings));
        let pinned = snapshot(&draft);
        assert!(pinned.validate("/home/test", Some("replacement")).is_err());
        draft.dotfiles.select_bundle("other.json".into());
        let other = snapshot(&draft);
        assert!(other != pinned);
        assert!(other.validate("/home/test", Some("replacement")).is_ok());
        draft.dotfiles.shell = DotfileShell::Fish;
        assert!(snapshot(&draft) != other);
        draft.dotfiles.preview = review::Preview::Failed;
        assert!(ConnectedReview::from_draft(17, &draft, Path::new(".")).is_none());
    }
}
