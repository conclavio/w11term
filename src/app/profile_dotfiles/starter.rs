//! Create a reviewable, version-pinned bundle for the built-in shell hooks.
use super::*;
use anyhow::{Context, ensure};
use w11term::shell_setup::{Mode, Setup};

fn prepare(directory: &Path, shell: DotfileShell) -> anyhow::Result<(String, String)> {
    let mut bundle = DotfileBundle {
        version: 1,
        environment: None,
        bash: None,
        zsh: None,
        fish_environment: None,
        fish: None,
    };
    let prompt = match shell {
        DotfileShell::Bash => &mut bundle.bash,
        DotfileShell::Zsh => &mut bundle.zsh,
        DotfileShell::Fish => &mut bundle.fish,
    };
    *prompt = Some(Setup::for_shell(shell, Mode::Full).insert("")?);
    let digest = bundle.content_version(shell)?;
    let directory = directory.join("shell-integration");
    let path = directory.join(format!("{}-{digest}.json", shell.name()));
    let name = path
        .to_str()
        .context("The local setup path cannot be represented as text")?;
    std::fs::create_dir_all(&directory)?;
    if !path.try_exists()? {
        bundle.save_new(&path)?;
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
    // The same live login must still own this draft after staging the local
    // starter. A late result can never open a review over another tab.
    pub(super) fn can_review_starter(&self, id: TabId, target: ToolPane) -> bool {
        if self.tabs.active_id() != Some(id)
            || !self.command_reference.can_review_dotfiles(id, target)
        {
            return false;
        }
        let Some(Page::NewProfile(draft)) = self.tabs.active().map(|tab| &tab.page) else {
            return false;
        };
        draft.one_time_setup()
            && draft.setup_source == Some((account::Section::Dotfiles, target))
            && draft.save_blocker().is_none()
            && draft.dotfiles.expanded
            && draft.dotfiles.can_open_setup()
            && self
                .dotfile_account(draft)
                .and_then(|account| account.startup_pane(&draft.dotfiles))
                == Some(target)
    }
}

impl Editor {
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
        assert!(!editor.can_prepare());
        editor.select_bundle("chosen.json".into());
        assert!(!editor.finish_setup(&ticket, result()));
        assert_eq!(editor.bundle, "chosen.json");
    }
}
