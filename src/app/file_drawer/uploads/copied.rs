//! Explicit upload from an Explorer selection. Do not open paths or start
//! an SFTP job until the user approves this exact list and destination.
use super::*;
use w11term::{clipboard::PasteContent, diagnostic_text::approval_text};

pub(in crate::app::file_drawer) struct Copied {
    revision: u64,
    paths: Vec<PathBuf>,
}

pub(in crate::app::file_drawer) fn reported_upload_directory(
    session: &Session,
    generation: u64,
    host: &str,
) -> Option<String> {
    let frame = session.frames.load();
    if !session.is_direct_ssh_shell()
        || frame.connection_generation != generation
        || session.ssh_connection_generation() != Some(generation)
    {
        return None;
    }
    let path = shell_directory(frame.reported_directory.as_deref(), host)?;
    let path = w11term::profiles::bookmark_directory(&path)?;
    (approval_text(path) == path).then(|| path.to_owned())
}

/// Snapshot the Explorer selection before SFTP starts. There is no listing
/// revision to bind the review to until the remote directory arrives.
pub(in crate::app::file_drawer) struct PendingCopy {
    serial: u64,
    generation: u64,
    directory: String,
    paths: Vec<PathBuf>,
}

impl PendingCopy {
    pub(in crate::app::file_drawer) fn capture(
        files: &FileDrawer,
        directory: &str,
    ) -> Result<Self> {
        Ok(Self {
            serial: files.dialog_serial,
            generation: files.generation,
            directory: directory.into(),
            paths: Copied::selection(crate::app::clipboard_paste::read_clipboard(true)?)?,
        })
    }

    pub(in crate::app::file_drawer) fn check_directory(&self, canonical: &str) -> Result<()> {
        ensure!(
            w11term::profiles::bookmark_directory(canonical) == Some(self.directory.as_str()),
            "The shell folder resolves to a different directory. Open it in SSH Files and review the destination there."
        );
        Ok(())
    }

    pub(in crate::app::file_drawer) fn show(
        self,
        files: &mut FileDrawer,
        current: Option<&str>,
        can_show: bool,
    ) -> Result<()> {
        if !files.open || files.dialog_serial != self.serial || files.generation != self.generation
        {
            return Ok(());
        }
        ensure!(
            can_show,
            "Upload review canceled because Files lost focus. Review the copied items again."
        );
        ensure!(
            current == Some(self.directory.as_str()),
            "The SSH shell directory changed. Review the copied items again."
        );
        let parent = files
            .directory
            .clone()
            .context("Missing upload directory")?;
        self.check_directory(&parent)?;
        let review = Copied {
            revision: files.listing_revision,
            paths: self.paths,
        };
        files.begin_edit(parent, EditAction::UploadCopied(review))
    }
}

impl Copied {
    fn review(revision: u64, content: PasteContent) -> Result<Self> {
        Ok(Self {
            revision,
            paths: Self::selection(content)?,
        })
    }

    fn selection(content: PasteContent) -> Result<Vec<PathBuf>> {
        let PasteContent::Files(paths) = content else {
            bail!("Copy files or folders in Explorer first. Text paths cannot be uploaded.");
        };
        ensure!(
            (1..=64).contains(&paths.len()),
            "Choose 1 to 64 files or folders in Explorer"
        );
        let mut names = Vec::with_capacity(paths.len());
        for path in &paths {
            // Validate lexically. In particular, never resolve a network or
            // device path from clipboard data to populate a confirmation.
            ensure!(
                path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                    && path.get(1..3) == Some(":\\")
                    && path.len() <= 4096
                    && approval_text(path) == *path,
                "Copy ordinary Windows drive paths, or use the upload picker instead."
            );
            let mut parts = path[3..].split('\\');
            let name = parts.next_back().unwrap_or_default();
            for part in parts {
                validate_download_name(part)?;
            }
            names.push(name);
        }
        w11term::sftp::validate_download_names(names)?;
        Ok(paths.into_iter().map(PathBuf::from).collect())
    }

    pub(in crate::app::file_drawer) fn dialog(
        &self,
        dialog: &EntryDialog,
        pane: u64,
        generation: u64,
        ssh: &SshOptions,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let serial = dialog.serial;
        let count = self.paths.len();
        let items = if count == 1 {
            "1 item".into()
        } else {
            format!("{count} items")
        };
        let line = |text: String| {
            TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
        };
        ContentDialog::new()
            .title("Review copied items")
            .primary_button_text("Upload copied items")
            .close_button_text("Cancel")
            .is_open(true)
            .on_closed(context.callback(move |result| {
                Message::Files(FileAction::FinishEdit(pane, generation, serial, result))
            }))
            .content(StackPanel::new().min_width(300.0).spacing(8.0).children((
                line(approval_text(&format!("{items} to {}@{}:{}", ssh.user, ssh.host, ssh.port))),
                line(approval_text(dialog.parent.as_deref().unwrap_or_default())),
                ScrollViewer::new()
                    .max_height(210.0)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(StackPanel::new().spacing(6.0).keyed_children(
                        self.paths.iter().enumerate().map(|(i,path)| {
                            KeyedView::new(i, line(path.display().to_string()))
                        }),
                    )),
                line("Folders include their contents. Existing files will never be replaced. A conflict stops the remaining uploads.".into()),
            )))
    }

    fn target(&self, files: &FileDrawer, pane: u64, parent: &str) -> Result<DropTarget> {
        ensure!(
            files.listing_revision == self.revision && !files.busy(),
            "The destination changed. Review the copied items again."
        );
        let mut target = DropTarget::new(pane, files, parent);
        ensure!(
            target.current(files),
            "The folder changed. Review the copied items again."
        );
        // Clipboard entries must never inherit a prior overwrite toggle.
        target.overwrite_files = false;
        Ok(target)
    }

    pub(in crate::app::file_drawer) fn upload(
        self,
        files: &mut FileDrawer,
        pane: u64,
        parent: &str,
        session: &Session,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let target = self.target(files, pane, parent)?;
        ensure!(
            session.ssh_connection_generation() == Some(target.generation),
            "The SSH login changed. Review the copied items again."
        );
        files.classify_drop(target, self.paths, session, ctx);
        Ok(())
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn review_copied_items(
        &mut self,
        target: DropTarget,
    ) -> Result<()> {
        if !target.current(self) || self.busy() || self.entry_dialog_open() {
            return Ok(());
        }
        let content = crate::app::clipboard_paste::read_clipboard(true)?;
        let review = Copied::review(target.revision, content)?;
        self.end_filter_edit();
        self.begin_edit(target.parent, EditAction::UploadCopied(review))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_upload_requires_an_unambiguous_explorer_selection() {
        assert!(Copied::review(1, PasteContent::Text(r"C:\private".into())).is_err());
        for value in [
            r"relative",
            r"C:\",
            r"C:local",
            r"\\host\share\file",
            r"\\?\C:\file",
            r"C:\..\outside",
            r"C:\file:stream",
            r"C:\nul.txt",
            "C:\\hidden\u{202e}name",
        ] {
            assert!(
                Copied::review(1, PasteContent::Files(vec![value.into()])).is_err(),
                "{value}"
            );
        }
        assert!(
            Copied::review(
                1,
                PasteContent::Files(vec![r"C:\same".into(), r"D:\same".into()])
            )
            .is_err()
        );
    }

    #[test]
    fn shell_upload_requires_the_original_login_drawer_and_directory() {
        let mut files = FileDrawer {
            open: true,
            generation: 7,
            directory: Some("/dest".into()),
            listing_revision: 9,
            ..Default::default()
        };
        let pending = || PendingCopy {
            serial: 0,
            generation: 7,
            directory: "/dest".into(),
            paths: vec![PathBuf::from(r"C:\tmp\file")],
        };
        assert!(pending().check_directory("/other").is_err());
        assert!(pending().check_directory("/dest/").is_ok());
        assert!(
            pending()
                .show(&mut files, Some("/elsewhere"), true)
                .is_err()
        );
        assert!(pending().show(&mut files, None, true).is_err());
        assert!(
            pending()
                .show(&mut files, Some("/dest"), false)
                .unwrap_err()
                .to_string()
                .contains("review canceled")
        );
        files.generation = 8;
        pending().show(&mut files, Some("/dest"), true).unwrap();
        assert!(!files.entry_dialog_open());
        files.generation = 7;
        files.close();
        files.open = true;
        pending().show(&mut files, Some("/dest"), true).unwrap();
        assert!(!files.entry_dialog_open());
        let request = PendingCopy {
            serial: files.dialog_serial,
            ..pending()
        };
        request.show(&mut files, Some("/dest"), true).unwrap();
        assert!(files.entry_dialog_open());
    }

    #[test]
    fn clipboard_upload_pins_the_listing_and_ignores_replace() {
        let mut files = FileDrawer {
            open: true,
            generation: 7,
            directory: Some("/dest".into()),
            listing_revision: 9,
            replace: true,
            ..Default::default()
        };
        let paths = vec![r"C:\O'Brien\雪.txt".into(), r"D:\my folder".into()];
        let review = Copied::review(9, PasteContent::Files(paths)).unwrap();
        assert_eq!(review.paths[1], PathBuf::from(r"D:\my folder"));
        let target = review.target(&files, 1, "/dest").unwrap();
        assert!(!target.overwrite_files);
        assert!(files.replace);
        assert!(review.target(&files, 1, "/elsewhere").is_err());
        files.listing_revision += 1;
        assert!(review.target(&files, 1, "/dest").is_err());
    }
}
