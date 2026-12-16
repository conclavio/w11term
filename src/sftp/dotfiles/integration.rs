//! One-time shell integration keeps a verified account's other managed fragments.
use super::*;
use crate::shell_setup::{Mode, Setup};

impl DotfileBundle {
    /// The same standalone integration as the local profile starter.
    pub fn shell_integration(shell: DotfileShell) -> Result<Self> {
        Self {
            version: 1,
            environment: None,
            bash: None,
            zsh: None,
            fish_environment: None,
            fish: None,
        }
        .with_integration(shell)
    }

    fn with_integration(mut self, shell: DotfileShell) -> Result<Self> {
        let prompt = match shell {
            DotfileShell::Bash => &mut self.bash,
            DotfileShell::Zsh => &mut self.zsh,
            DotfileShell::Fish => &mut self.fish,
        };
        let setup = Setup::for_shell(shell, Mode::Full);
        *prompt = Some(setup.insert(prompt.as_deref().unwrap_or_default())?);
        self.validate(shell)?;
        Ok(self)
    }
}

// An explicitly disabled, pending or manually selected version must never
// return to automatic sync as a side effect of installing shell integration.
fn active_version(selector: Option<&str>) -> Result<Option<&str>> {
    let Some(text) = selector else {
        return Ok(None);
    };
    let id = text
        .strip_suffix('\n')
        .filter(|line| valid_bundle_id(line))
        .context("The dotfiles selector is paused, disabled, awaiting sync or invalid. Check Dotfile versions first.")?;
    Ok(Some(id))
}

impl Engine {
    async fn integration_selector(
        &self,
        home: &str,
        shell: DotfileShell,
    ) -> Result<Option<String>> {
        for relative in PARENTS {
            if !self
                .dotfile_directory_exists(&under_home(home, relative))
                .await?
            {
                return Ok(None);
            }
        }
        self.dotfile_text(&selector_path(home, shell)).await
    }

    pub(in crate::sftp) async fn integrate_shell(
        &self,
        shell: DotfileShell,
        startup_directory: Option<&str>,
        review: Option<&str>,
        stage: &mut JobStage,
    ) -> Result<Value> {
        let starter = DotfileBundle::shell_integration(shell)?;
        let integration_sha256 = starter.content_version(shell)?;
        let home = self.dotfile_home().await?;
        let selector = self.integration_selector(&home, shell).await?;
        let bundle = match active_version(selector.as_deref())? {
            None => starter,
            Some(id) => self
                .retained_dotfile_bundle(&home, shell, id)
                .await?
                .with_integration(shell)?,
        };
        let plan = self
            .dotfiles_plan_at(home, &bundle, shell, startup_directory)
            .await?;
        ensure!(
            plan.selector.before == selector,
            "The active dotfiles selector changed during setup. Review again."
        );
        let (mut report, baseline) = self.review_dotfile_install(&plan, &bundle).await?;
        ensure!(
            selector.is_none() || baseline == FragmentBaseline::Verified,
            "The active dotfile fragments changed during setup. Review again."
        );
        // Bind the starter as well as the merged version to this SFTP review.
        // A normal dotfiles install token cannot authorize this operation.
        report["integration_sha256"] = json!(integration_sha256);
        let Some(review) = review else {
            report["review"] = json!(self.dotfiles_review(&report)?);
            return Ok(report);
        };
        self.check_dotfiles_review(review, &report)?;
        let changed = self
            .install_dotfiles(&plan, &bundle, startup_directory, Some(baseline), stage)
            .await?;
        Ok(json!({
            "shell": shell,
            "home": plan.home,
            "integration_sha256": integration_sha256,
            "bundle_sha256": plan.id,
            "changed_files": changed,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_setup_is_only_the_selected_shell_prompt() {
        for shell in DotfileShell::ALL {
            let starter = DotfileBundle::shell_integration(shell).unwrap();
            let expected = Setup::for_shell(shell, Mode::Full).insert("").unwrap();
            assert_eq!(
                starter.selected_fragments(shell),
                [None, Some(expected.as_str())]
            );
            assert_eq!(
                starter.content_versions().unwrap(),
                [(shell, starter.content_version(shell).unwrap())]
            );
        }
    }

    #[test]
    fn merge_keeps_environment_and_prompt_text_around_the_exact_setup() {
        for shell in DotfileShell::ALL {
            let old = Setup::for_shell(shell, Mode::Directory)
                .insert("# before")
                .unwrap();
            let mut bundle = DotfileBundle::shell_integration(shell).unwrap();
            let prompt = Some(format!("{old}\n# after\n"));
            let environment = Some("# environment\n".to_owned());
            match shell {
                DotfileShell::Bash => (bundle.environment, bundle.bash) = (environment, prompt),
                DotfileShell::Zsh => (bundle.environment, bundle.zsh) = (environment, prompt),
                DotfileShell::Fish => {
                    (bundle.fish_environment, bundle.fish) = (environment, prompt)
                }
            }
            let merged = bundle.with_integration(shell).unwrap();
            let [environment, prompt] = merged.normalized_fragments(shell).unwrap();
            assert_eq!(environment, "# environment\n");
            let expected = Setup::for_shell(shell, Mode::Full)
                .insert("# before")
                .unwrap();
            assert_eq!(prompt, format!("{expected}\n# after\n"));
            assert_eq!(merged.clone().with_integration(shell).unwrap(), merged);
        }
    }

    #[test]
    fn merge_rejects_an_edited_setup_or_a_prompt_that_would_exceed_the_limit() {
        let shell = DotfileShell::Bash;
        let mut bundle = DotfileBundle::shell_integration(shell).unwrap();
        let prompt = bundle.bash.as_mut().unwrap();
        let start = prompt.find('\n').unwrap() + 1;
        prompt.insert_str(start, "# edited\n");
        assert!(bundle.clone().with_integration(shell).is_err());
        bundle.bash = Some("x".repeat(MAX_FRAGMENT_BYTES));
        assert!(bundle.with_integration(shell).is_err());
    }

    #[test]
    fn only_an_absent_or_plain_active_selector_allows_integration() {
        let id = "a".repeat(64);
        let active = format!("{id}\n");
        let held = format!("{active}{MANUAL}");
        assert_eq!(active_version(None).unwrap(), None);
        assert_eq!(active_version(Some(&active)).unwrap(), Some(id.as_str()));
        for invalid in [DISABLED, AUTOMATIC, &held, &id, "", "invalid\n"] {
            assert!(active_version(Some(invalid)).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn shell_integration_is_not_a_control_pipe_operation() {
        let request = Operation::IntegrateShell {
            shell: DotfileShell::Bash,
            zdotdir: None,
            fish_config_dir: None,
            review: None,
        };
        assert!(serde_json::to_value(request).is_err());
        assert!(
            serde_json::from_value::<Operation>(json!({
                "op":"integrate-shell", "shell":"bash"
            }))
            .is_err()
        );
    }
}
