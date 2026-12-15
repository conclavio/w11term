use super::*;

pub(super) struct LocalDraft {
    pub(super) directory: String,
    name: Option<String>,
    shell: LocalOptions,
}

impl LocalDraft {
    pub(super) fn load(source: &SavedSource) -> anyhow::Result<Self> {
        let SavedSource::Local { name, shell } = source else {
            anyhow::bail!("Choose a local shell pane")
        };
        let directory = match &shell.cwd {
            Some(path) => path.to_str().context("The folder is not valid Unicode")?,
            None => "",
        };
        Ok(Self {
            directory: directory.to_owned(),
            name: name.clone(),
            shell: shell.clone(),
        })
    }

    pub(super) fn changed(&self) -> bool {
        match &self.shell.cwd {
            Some(path) => path.to_str() != Some(self.directory.as_str()),
            None => !self.directory.trim_matches(' ').is_empty(),
        }
    }

    pub(super) fn error(&self) -> Option<String> {
        SavedSource::local_working_directory(&self.directory)
            .err()
            .map(|error| error.to_string())
    }

    pub(super) fn apply(&self) -> anyhow::Result<SavedSource> {
        let directory = SavedSource::local_working_directory(&self.directory)?;
        let mut shell = self.shell.clone();
        shell.cwd = directory.map(Path::to_owned);
        Ok(SavedSource::Local {
            name: self.name.clone(),
            shell,
        })
    }

    pub(super) fn description(&self) -> String {
        let executable = review::visible_text(&self.shell.executable.to_string_lossy());
        if self
            .shell
            .executable
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case("wsl"))
            && self
                .shell
                .args
                .iter()
                .take_while(|arg| !matches!(arg.as_str(), "--" | "-e" | "--exec"))
                .any(|arg| arg == "--cd" || arg.starts_with("--cd="))
        {
            format!(
                "{executable} · WSL --cd still sets the Linux folder. Only the Windows working directory changes."
            )
        } else {
            executable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> SavedSource {
        SavedSource::Local {
            name: Some("Project".into()),
            shell: serde_json::from_value(serde_json::json!({
                "executable": r"Z:\Future\pwsh.exe",
                "args": ["-NoLogo"],
                "cwd": r"C:\Old",
                "powershell_integration": true,
                "font_size": 15
            }))
            .unwrap(),
        }
    }

    #[test]
    fn edits_and_clears_only_the_saved_windows_folder_offline() {
        let mut expected = local();
        let mut draft = LocalDraft::load(&expected).unwrap();
        assert_eq!(draft.directory, r"C:\Old");
        assert!(!draft.changed());
        assert!(draft.description().contains("pwsh.exe"));
        for folder in [r"Z:\Future Project\src", r"D:\", ""] {
            draft.directory = folder.into();
            assert!(draft.changed());
            assert_eq!(draft.error(), None);
            let SavedSource::Local { shell, .. } = &mut expected else {
                unreachable!()
            };
            shell.cwd = (!folder.is_empty()).then(|| folder.into());
            assert_eq!(draft.apply().unwrap(), expected);
        }
        let mut cleared = LocalDraft::load(&expected).unwrap();
        cleared.directory = "   ".into();
        assert!(!cleared.changed());
        assert_eq!(cleared.apply().unwrap(), expected);
    }

    #[test]
    fn rejects_other_sources_and_non_drive_or_invalid_folders() {
        assert!(LocalDraft::load(&SavedSource::Demo).is_err());
        let mut draft = LocalDraft::load(&local()).unwrap();
        for invalid in [
            "relative",
            r"C:relative",
            "/tmp",
            r"\\server\share",
            r"\\.\pipe\name",
            r"C:\CON",
            r"C:\folder:stream",
            r"C:\..\folder",
            "C:\\folder\0",
        ] {
            draft.directory = invalid.into();
            assert!(draft.error().is_some(), "{invalid:?}");
            assert!(draft.apply().is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn wsl_directory_argument_is_explained_and_kept_intact() {
        let mut expected = SavedSource::Local {
            name: None,
            shell: serde_json::from_value(serde_json::json!({
                "executable": "wsl.exe", "args": ["-d", "Ubuntu", "--cd", "/home/project"]
            }))
            .unwrap(),
        };
        let mut draft = LocalDraft::load(&expected).unwrap();
        assert!(draft.description().contains("--cd"));
        draft.directory = r"C:\Projects".into();
        let SavedSource::Local { shell, .. } = &mut expected else {
            unreachable!()
        };
        shell.cwd = Some(draft.directory.clone().into());
        assert_eq!(draft.apply().unwrap(), expected);
    }
}
