use super::*;
use crate::app::directory_split::Directory;
use anyhow::{Result, ensure};
use std::collections::BTreeSet;

pub(super) struct Review {
    pub(super) summary: String,
    slots: BTreeSet<u64>,
}

impl Review {
    // Validate only the recipes we changed. Opening unrelated recordings or
    // checking other skipped panes is work for the eventual workspace launch.
    pub(super) fn validate(&self, layout: &Workspace, store: &ProfileStore) -> Result<()> {
        let changed: Vec<_> = layout
            .tabs
            .iter()
            .flat_map(|tab| tab.layout.panes())
            .filter(|pane| self.slots.contains(&pane.slot))
            .collect();
        let profiles = if changed.iter().any(|pane| {
            matches!(pane.source, SavedSource::Startup { .. })
                && pane.source.profile_name().is_some()
        }) {
            store.load()?
        } else {
            BTreeMap::new()
        };
        for pane in changed {
            pane.source
                .resolve(&profiles)
                .with_context(|| format!("Check pane {}", pane.slot))?;
        }
        Ok(())
    }
}

impl TerminalApp {
    pub(super) fn capture_workspace_folders(&self) -> Result<(Workspace, Review)> {
        let mut rows = Vec::new();
        let mut slots = BTreeSet::new();
        // capture_panes assigns one-based pane slots in this same traversal order.
        let layout = self.capture_workspace_with(|live, saved| {
            let frame = live.session.frames.load();
            let report = live.shell_at_report(
                frame.connection_generation,
                frame.reported_directory.as_deref(),
            );
            let label = review::visible_text(&source_label(&live.source));
            let name = live
                .pane_name
                .as_ref()
                .map(|name| name.as_str())
                .or_else(|| saved.profile_name())
                .map_or_else(String::new, |name| {
                    format!(" · {}", review::visible_text(name))
                });
            let detail = match use_folder(&live.source, saved, report)? {
                Folder::Captured(path) => {
                    slots.insert(rows.len() as u64 + 1);
                    path
                }
                Folder::Skip(reason) => format!("Keep launch settings · {reason}"),
            };
            rows.push(format!("Pane {}{name} · {label}\n{detail}", rows.len() + 1));
            Ok(())
        })?;
        ensure!(
            !slots.is_empty(),
            "No eligible shell reported a usable folder. Check shell integration or use the regular save button."
        );
        Ok((
            layout,
            Review {
                summary: rows.join("\n\n"),
                slots,
            },
        ))
    }
}

enum Folder {
    Captured(String),
    Skip(&'static str),
}

// Only the optional directory changes. A command can depend on its original
// directory, so preserve that entire recipe, including the command itself.
fn use_folder(
    source: &Source,
    saved: &mut SavedSource,
    report: Option<Directory>,
) -> Result<Folder> {
    if matches!(saved, SavedSource::Startup { launch, .. } if launch.has_command()) {
        return Ok(Folder::Skip("Startup command"));
    }
    if !matches!(source, Source::Local(_))
        && !matches!(source, Source::Ssh(ssh) if !ssh.durable && !ssh.player.rustmush)
    {
        return Ok(Folder::Skip("Unsupported session"));
    }
    let Some(folder) = report else {
        return Ok(Folder::Skip("No current folder report"));
    };
    let path = folder.display().into_owned();
    if review::visible_text(&path) != path {
        return Ok(Folder::Skip("Hidden formatting in path"));
    }
    match (source, folder) {
        (Source::Ssh(ssh), Directory::Ssh(directory)) => {
            let startup = SshStartup::new(ssh, directory, String::new())?;
            match saved {
                SavedSource::Startup { launch, .. } => *launch = startup,
                SavedSource::SavedProfile(_) | SavedSource::Ssh(_) => {
                    *saved = SavedSource::Startup {
                        connection: Box::new(saved.clone()),
                        launch: startup,
                    };
                }
                _ => return Ok(Folder::Skip("Unsupported SSH session")),
            }
        }
        (Source::Local(_), folder) => {
            let SavedSource::Local { shell, .. } = saved else {
                anyhow::bail!("Expected a local workspace pane");
            };
            *shell = folder
                .into_local_shell(shell)
                .context("Unsupported local folder")?;
        }
        _ => anyhow::bail!("Folder does not match the workspace shell"),
    }
    Ok(Folder::Captured(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn remote() -> Source {
        Source::Ssh(
            serde_json::from_value(json!({
                "user": "dev", "host": "build.example", "auth": "none"
            }))
            .unwrap(),
        )
    }

    #[test]
    fn folder_save_keeps_profile_and_replaces_only_directory_startups() {
        let live = remote();
        let mut saved = SavedSource::SavedProfile("build".into());
        for path in ["/work", "/srv/Pilot's 100%2F;#雪"] {
            let result = use_folder(&live, &mut saved, Some(Directory::Ssh(path.into()))).unwrap();
            assert!(matches!(result, Folder::Captured(p) if p == path));
            let SavedSource::Startup { connection, launch } = &saved else {
                panic!()
            };
            assert_eq!(**connection, SavedSource::SavedProfile("build".into()));
            assert_eq!(launch.directory, path);
            assert!(!launch.has_command());
        }
        let Source::Ssh(mut ssh) = live else {
            unreachable!()
        };
        assert!(
            saved
                .resolve(&BTreeMap::from([("build".into(), ssh.clone())]))
                .is_ok()
        );
        ssh.user = "different".into();
        assert!(
            saved
                .resolve(&BTreeMap::from([("build".into(), ssh)]))
                .is_err()
        );
    }

    #[test]
    fn folder_save_preserves_commands_and_ignores_missing_or_hidden_paths() {
        let live = remote();
        let Source::Ssh(ssh) = &live else {
            unreachable!()
        };
        let mut saved = SavedSource::Ssh(Box::new(ssh.clone()));
        for folder in [None, Some(Directory::Ssh("/srv/bad\u{202e}path".into()))] {
            let original = saved.clone();
            assert!(matches!(
                use_folder(&live, &mut saved, folder).unwrap(),
                Folder::Skip(_)
            ));
            assert_eq!(saved, original);
        }
        let mut configured = SavedSource::Startup {
            connection: Box::new(saved),
            launch: SshStartup::new(ssh, "/work".into(), "./build".into()).unwrap(),
        };
        let original = configured.clone();
        assert!(matches!(
            use_folder(&live, &mut configured, Some(Directory::Ssh("/tmp".into()))).unwrap(),
            Folder::Skip(_)
        ));
        assert_eq!(configured, original);
        let mut demo = SavedSource::Demo;
        assert!(matches!(
            use_folder(&Source::Demo, &mut demo, None).unwrap(),
            Folder::Skip(_)
        ));
    }

    #[test]
    fn reviewing_a_local_folder_leaves_skipped_recordings_alone() {
        use w11term::pane_layout::Layout;

        let root = tempfile::tempdir().unwrap();
        let profiles = ProfileStore::new(root.path().join("profiles.json")).unwrap();
        let cwd = tempfile::tempdir_in(root.path()).unwrap();
        let local = Source::Local(
            serde_json::from_value(json!({
                "executable": "powershell.exe", "cwd": cwd.path()
            }))
            .unwrap(),
        );
        let layout = Workspace::capture(
            [(&Layout::Leaf(15), 15), (&Layout::Leaf(22), 22)],
            0,
            |id| {
                if id == 15 {
                    Ok(SavedSource::Replay(root.path().join("missing.vt")))
                } else {
                    SavedSource::capture(&local, Some("Dev"))
                }
            },
        )
        .unwrap();
        let review = Review {
            summary: String::new(),
            slots: BTreeSet::from([2]),
        };
        review.validate(&layout, &profiles).unwrap();
        drop(cwd);
        let error = review.validate(&layout, &profiles).unwrap_err();
        assert!(format!("{error:#}").contains("Local working directory is unavailable"));
    }

    #[test]
    fn folder_save_changes_only_the_powershell_or_wsl_launch_directory() {
        for (executable, args, folder) in [
            (
                "powershell.exe",
                vec!["-NoProfile"],
                Directory::Local(r"C:\Projects\My Project".into()),
            ),
            (
                "wsl.exe",
                vec!["-d", "Ubuntu", "-u", "dev", "--cd", "/old"],
                Directory::Wsl("/home/dev/code".into()),
            ),
        ] {
            let live = Source::Local(
                serde_json::from_value(json!({"executable": executable, "args": args})).unwrap(),
            );
            let mut saved = SavedSource::capture(&live, Some("Dev")).unwrap();
            assert!(matches!(
                use_folder(&live, &mut saved, Some(folder)).unwrap(),
                Folder::Captured(_)
            ));
            let SavedSource::Local { name, shell } = saved else {
                panic!()
            };
            assert_eq!(name.as_deref(), Some("Dev"));
            if executable == "wsl.exe" {
                assert_eq!(
                    shell.args,
                    ["-d", "Ubuntu", "-u", "dev", "--cd", "/home/dev/code"]
                );
                assert!(shell.cwd.is_none());
            } else {
                assert_eq!(shell.args, args);
                assert_eq!(
                    shell.cwd.unwrap(),
                    std::path::Path::new(r"C:\Projects\My Project")
                );
            }
        }
    }
}
