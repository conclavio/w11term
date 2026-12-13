//! Open a one-off local project tab from any pane, including an SSH shell.
use super::*;

fn project_shell(folder: PathBuf) -> anyhow::Result<LocalOptions> {
    let mut shell =
        LocalOptions::windows_powershell().context("Windows PowerShell is unavailable")?;
    shell.cwd = Some(folder);
    shell.check_launch_paths()?;
    Ok(shell)
}

impl TerminalApp {
    pub(in crate::app) fn can_choose_powershell_folder(&self) -> bool {
        self.can_open_window_dialog()
            && self.incoming.is_none()
            && !self.existing_destination_blocked()
    }

    pub(in crate::app) fn choose_powershell_folder(&mut self, ctx: &ComponentContext<Self>) {
        if !self.can_choose_powershell_folder() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let initial = self
            .directory_split_origin()
            .and_then(|origin| match origin.directory {
                Directory::Local(path) => Some(path),
                _ => None,
            });
        self.choosing_powershell_folder = true;
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = file_picker::pick_paths_from_folder(
                    owner,
                    file_picker::Purpose::PowerShellFolder,
                    initial,
                )
                .and_then(|mut paths| {
                    paths
                        .pop()
                        .filter(|_| !scope.is_cancelled())
                        .map(|path| project_shell(path).map(Box::new))
                        .transpose()
                });
                Message::PowerShellFolderPicked(result.map_err(|error| format!("{error:#}")))
            },
            Message::PowerShellFolderPicked(Err("The folder picker is unavailable.".into())),
        );
    }

    pub(in crate::app) fn open_powershell_folder(
        &mut self,
        result: Result<Option<Box<LocalOptions>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        self.choosing_powershell_folder = false;
        match result {
            Ok(Some(shell)) if self.can_choose_powershell_folder() => {
                let label = shell
                    .cwd
                    .as_deref()
                    .map(|path| {
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                            .into_owned()
                    })
                    .unwrap_or_else(|| "Windows PowerShell".into());
                self.open(label, Source::Local(*shell), None, ctx);
            }
            Ok(Some(_)) => {
                self.window_error =
                    Some("The window is busy. Choose the folder again when ready.".into())
            }
            Ok(None) => {}
            Err(error) => {
                self.window_error = Some(format!("Couldn’t open the PowerShell folder. {error}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_folder_is_a_working_directory_and_never_a_shell_command() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("Ops [east]; # 100% 雪");
        assert!(project_shell(path.clone()).is_err());
        std::fs::create_dir(&path).unwrap();
        let shell = project_shell(path.clone()).unwrap();
        assert!(shell.executable.is_absolute() && shell.executable.ends_with("powershell.exe"));
        assert!(shell.args.is_empty());
        assert_eq!(shell.cwd.as_deref(), Some(path.as_path()));
    }
}
