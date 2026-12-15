//! A one-time tool install belongs to the profile editor and one verified login.
use super::*;
use w11term::sftp::validate_dotfiles_home;

// Compare Windows spellings without opening a file or resolving a network
// share while the profile editor is rendering.
fn same_manifest_path(left: &Path, right: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

    if left == right {
        return true;
    }
    let (Ok(left), Ok(right)) = (std::path::absolute(left), std::path::absolute(right)) else {
        return false;
    };
    let left: Vec<_> = left.as_os_str().encode_wide().collect();
    let right: Vec<_> = right.as_os_str().encode_wide().collect();
    unsafe { CompareStringOrdinal(&left, &right, true) == CSTR_EQUAL }
}

#[derive(PartialEq)]
pub(in crate::app) struct ConnectedReview {
    pub(in crate::app) id: TabId,
    pub(in crate::app) settings: ToolSync,
    follow_manifest: bool,
    local_digest: Option<String>,
}

impl ConnectedReview {
    fn from_draft(id: TabId, draft: &ProfileDraft, base: &Path) -> Option<Self> {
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
            .filter(|s| same_manifest_path(&s.bundle, &settings.bundle))
        {
            settings.manifest_sha256.clone_from(&saved.manifest_sha256);
            settings.name.clone_from(&saved.name);
            settings.bin_directory.clone_from(&saved.bin_directory);
        }
        Some(Self {
            id,
            settings,
            follow_manifest: editor.follow_manifest,
            local_digest: editor.reviewed.as_ref().map(|r| r.manifest_sha256.clone()),
        })
    }

    pub(in crate::app) fn check_manifest(
        &self,
        bundle: &UtilityBundle,
        digest: &str,
    ) -> Result<(), String> {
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
        account.matching_pane(&self.fingerprint).filter(|_| {
            !self.bundle.trim().is_empty()
                && (self.home.trim().is_empty() || validate_dotfiles_home(self.home.trim()).is_ok())
                && self.path_shell.is_none_or(|shell| {
                    profile_field::startup(shell, &self.zdotdir, &self.fish_config_dir).is_ok()
                })
        })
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
