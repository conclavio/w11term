//! Explicit upload from an Explorer selection. Do not open paths or start
//! an SFTP job until the user approves this exact list and destination.
use super::*;
use w11term::{clipboard::PasteContent, diagnostic_text::approval_text};

pub(in crate::app::file_drawer) struct Copied {
    revision: u64,
    paths: Vec<PathBuf>,
}

impl Copied {
    fn review(revision: u64, content: PasteContent) -> Result<Self> {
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
        Ok(Self {
            revision,
            paths: paths.into_iter().map(PathBuf::from).collect(),
        })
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
