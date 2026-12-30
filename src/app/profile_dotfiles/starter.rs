//! Create a reviewable, version-pinned bundle for the built-in shell hooks.
use super::*;
use anyhow::{Context, ensure};

fn prepare(directory: &Path, shell: DotfileShell) -> anyhow::Result<(String, String)> {
    let bundle = DotfileBundle::shell_integration(shell)?;
    let digest = bundle.content_version(shell)?;
    let directory = directory.join("shell-integration");
    let path = directory.join(format!("{}-{digest}.json", shell.name()));
    let name = path
        .to_str()
        .context("The local setup path cannot be represented as text")?;
    std::fs::create_dir_all(&directory)?;
    // Another window can publish the same starter between lookup and
    // persist_noclobber. Still compare the entire winning file below.
    if !path.try_exists()?
        && let Err(error) = bundle.save_new(&path)
        && !error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists)
    {
        return Err(error);
    }
    // Never adopt a modified file, even if only a different shell was edited.
    ensure!(
        DotfileBundle::load(&path)? == bundle,
        "The integration file at {} has changed. Choose another bundle or review the local file.",
        path.display()
    );
    Ok((name.to_owned(), digest))
}

impl TerminalApp {
    // A completed profile connection test can supply account fields, but
    // only a live, matching SSH login can run a shell check.
    pub(super) fn starter_login(
        &self,
        id: TabId,
        draft: &ProfileDraft,
        account: Option<&account::Account>,
    ) -> Option<ToolPane> {
        let target = account?.startup_pane(&draft.dotfiles)?;
        if (draft.one_time_setup()
            && draft.setup_source != Some((account::Section::Dotfiles, target)))
            || draft.save_blocker().is_some()
            || !self.command_reference.can_review_dotfiles(id, target)
        {
            return None;
        }
        Some(target)
    }

    pub(super) fn can_use_starter_login(&self, id: TabId, target: ToolPane) -> bool {
        self.tabs.active_id() == Some(id) && self.matches_starter_login(id, target)
    }

    // A read-only probe can complete in the background, but its result
    // still belongs exclusively to the initiating draft and SSH generation.
    pub(super) fn matches_starter_login(&self, id: TabId, target: ToolPane) -> bool {
        let Some(Page::NewProfile(draft)) = self.tabs.get(id).map(|tab| &tab.page) else {
            return false;
        };
        draft.dotfiles.expanded
            && draft.dotfiles.can_open_setup()
            && self.starter_login(id, draft, self.dotfile_account(draft).as_ref()) == Some(target)
    }

    // Only the one-time editor can chain preparation into a live review.
    pub(super) fn can_review_starter(&self, id: TabId, target: ToolPane) -> bool {
        matches!(self.tabs.active().map(|tab| &tab.page), Some(Page::NewProfile(draft)) if draft.one_time_setup())
            && self.can_use_starter_login(id, target)
    }
}

impl Editor {
    // A connected install can merge the starter, but login sync always
    // sends the selected file. Bind an explicit replacement to this account
    // and file, independent of the installer's one-time Apply ticket.
    pub(super) fn confirm_sync(
        &mut self,
        settings: &DotfileSync,
        confirmation: Option<Arc<DotfileSync>>,
    ) -> bool {
        match (self.integration, confirmation) {
            (false, None) => true,
            (false, Some(_)) => false,
            (true, None) => {
                self.replacement = Some(Arc::new(settings.clone()));
                false
            }
            (true, Some(ticket)) => {
                self.replacement
                    .take_if(|r| Arc::ptr_eq(r, &ticket))
                    .is_some()
                    && ticket.as_ref() == settings
            }
        }
    }

    pub(super) fn can_prepare(&self) -> bool {
        self.approved.is_none()
            && self.bundle.trim().is_empty()
            && self.composer.is_none()
            && self.rollout.is_none()
    }

    pub(super) fn prepare_setup(
        &mut self,
        id: TabId,
        base: &Path,
        shell: DotfileShell,
        starter: Starter,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if !self.can_prepare() || self.shell != shell || !self.can_compose() {
            return;
        }
        let ticket = Arc::new(());
        self.checking = Some(ticket.clone());
        self.error = None;
        self.issue = None;
        let directory = base.to_owned();
        let reply = move |result| {
            Message::ProfileDotfiles(
                id,
                Action::Prepared(ticket.clone(), starter.clone(), result),
            )
        };
        let rejected = reply(Err("Shell integration setup unavailable".into()));
        ctx.spawn_background_with_rejection(
            move |_| {
                reply(
                    prepare(&directory, shell)
                        .map_err(|e| format!("Creating shell integration: {e:#}")),
                )
            },
            rejected,
        );
    }

    pub(super) fn finish_setup(
        &mut self,
        ticket: &Arc<()>,
        result: Result<(String, String), String>,
    ) -> bool {
        if self
            .checking
            .take_if(|pending| Arc::ptr_eq(pending, ticket))
            .is_none()
            || !self.can_prepare()
        {
            return false;
        }
        match result {
            Ok((path, digest)) => {
                self.select_bundle(path);
                self.snapshot_version = Some(digest);
                self.integration = true;
                self.pin_version = true;
                true
            }
            Err(error) => {
                self.issue = Some(Issue::new(Field::Bundle, error));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_first_time_setup_reuses_the_same_verified_starter() {
        let state = tempfile::tempdir().unwrap();
        let ready = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            let workers = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        ready.wait();
                        prepare(state.path(), DotfileShell::Bash).unwrap()
                    })
                })
                .collect::<Vec<_>>();
            let mut setups = workers.into_iter().map(|worker| worker.join().unwrap());
            let first = setups.next().unwrap();
            assert!(setups.all(|setup| setup == first));
        });
    }

    #[test]
    fn starter_reuses_only_the_exact_built_in_setup_for_each_shell() {
        let state = tempfile::tempdir().unwrap();
        for shell in DotfileShell::ALL {
            let (path, digest) = prepare(state.path(), shell).unwrap();
            let bundle = DotfileBundle::load(Path::new(&path)).unwrap();
            assert_eq!(
                bundle.content_versions().unwrap(),
                [(shell, digest.clone())]
            );
            let [env, prompt] = bundle.normalized_fragments(shell).unwrap();
            assert!(env.trim().is_empty());
            assert!(prompt.contains("133;"));
            assert_eq!(
                prepare(state.path(), shell).unwrap(),
                (path.clone(), digest)
            );
            let mut changed = bundle;
            changed.environment = Some("export OTHER=1".into());
            let data = serde_json::to_vec(&changed).unwrap();
            std::fs::write(&path, &data).unwrap();
            assert!(prepare(state.path(), shell).is_err());
            assert_eq!(std::fs::read(path).unwrap(), data);
        }
    }

    #[test]
    fn switching_shells_discards_only_the_generated_starter() {
        let mut editor = Editor {
            shell: DotfileShell::Bash,
            home: "/home/operator".into(),
            bundle: "bash.json".into(),
            snapshot_version: Some("script".into()),
            integration: true,
            ..Default::default()
        };
        editor.select_shell(DotfileShell::Bash);
        assert!(editor.integration);
        editor.select_shell(DotfileShell::Zsh);
        assert!(!editor.integration && editor.snapshot_version.is_none());
        assert!(editor.can_prepare());
        editor.select_shell(DotfileShell::Bash);
        assert!(editor.bundle.is_empty());
        assert_eq!(editor.home, "/home/operator");
        editor.select_bundle("custom.json".into());
        editor.select_shell(DotfileShell::Fish);
        assert_eq!(editor.bundle, "custom.json");
        assert!(!editor.integration);
    }

    #[test]
    fn setup_only_stages_a_pinned_draft_and_ignores_late_results() {
        let ticket = Arc::new(());
        let mut editor = Editor {
            checking: Some(ticket.clone()),
            ..Default::default()
        };
        let result = || Ok(("setup.json".into(), "version".into()));
        assert!(!editor.finish_setup(&Arc::new(()), result()));
        assert!(editor.finish_setup(&ticket, result()));
        assert!(editor.pin_version && editor.approved.is_none());
        assert_eq!(editor.snapshot_version.as_deref(), Some("version"));
        assert!(editor.integration);
        assert!(!editor.can_prepare());
        editor.select_bundle("chosen.json".into());
        assert!(!editor.integration);
        assert!(!editor.finish_setup(&ticket, result()));
        assert_eq!(editor.bundle, "chosen.json");
    }
}
