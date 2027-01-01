use super::*;
use std::path::Path;
use w11term::sftp::validate_download_names;

pub(super) struct DownloadTarget<'a> {
    pub(super) remote: String,
    pub(super) name: &'a str,
    pub(super) directory: bool,
}

impl DownloadTarget<'_> {
    pub(super) fn purpose(&self) -> Result<file_picker::Purpose> {
        if self.directory {
            validate_download_name(self.name)?;
            Ok(file_picker::Purpose::DownloadFolder)
        } else {
            Ok(file_picker::Purpose::Save(
                dialog_filename(&self.remote).into(),
            ))
        }
    }

    pub(super) fn operation(
        self,
        destination: PathBuf,
        overwrite: bool,
        preserve_mtime: bool,
        verification: Option<DownloadVerification>,
    ) -> Result<(Operation, TransferFile)> {
        ensure!(
            destination.is_absolute(),
            "Choose an absolute download destination"
        );
        let local = if self.directory {
            ensure!(verification.is_none(), "Choose a file to verify");
            validate_download_name(self.name)?;
            destination.join(self.name)
        } else {
            destination
        };
        Ok(download_to(
            self.remote,
            local,
            self.directory,
            overwrite,
            preserve_mtime,
            verification,
        ))
    }
}

impl Entry {
    pub(super) fn can_mark_for_download(&self) -> bool {
        supports_batch_download(self.kind)
    }
}

fn supports_batch_download(kind: ListedKind) -> bool {
    matches!(
        kind,
        ListedKind::Known(EntryKind::File | EntryKind::Directory)
    )
}

impl FileDrawer {
    pub(super) fn listing_mark_summary(&self, marked: &BTreeSet<String>) -> (bool, usize) {
        let mut can_add = false;
        let mut marked_matches = 0;
        for entry in self
            .matching_entries()
            .filter(|entry| entry.can_mark_for_download())
        {
            if marked.contains(&entry.name) {
                marked_matches += 1;
            } else {
                can_add = true;
            }
        }
        (can_add, marked.len().saturating_sub(marked_matches))
    }

    pub(super) fn bulk_listing_marks(&mut self, filter_revision: u64, change: SelectionChange) {
        if !self.open
            || self.busy()
            || self.directory.is_none()
            || filter_revision != self.filter_revision
        {
            return;
        }
        let Some(mut marked) = self.marked_downloads.take() else {
            return;
        };
        match change {
            SelectionChange::MarkAll => {
                for entry in self
                    .matching_entries()
                    .filter(|entry| entry.can_mark_for_download())
                {
                    if !marked.contains(&entry.name) {
                        marked.insert(entry.name.clone());
                    }
                }
            }
            SelectionChange::Clear => marked.clear(),
        }
        self.marked_downloads = Some(marked);
        self.marks_revision = self.marks_revision.wrapping_add(1);
    }

    pub(super) fn set_download_mark(&mut self, entry: ListedEntry, checked: bool) {
        if !self.open
            || self.busy()
            || !supports_batch_download(entry.kind)
            || !self.has_entry(&entry)
        {
            return;
        }
        if let Some(marked) = &mut self.marked_downloads {
            self.marks_revision = self.marks_revision.wrapping_add(1);
            if checked {
                marked.insert(entry.name);
            } else {
                marked.remove(&entry.name);
            }
        }
    }

    // Work from the same checked listing as batch transfers, without applying
    // Windows destination filename rules to paths that never leave Linux.
    pub(super) fn marked_arguments(&self, parent: &str, marks: u64) -> Result<(usize, String)> {
        ensure!(
            marks == self.marks_revision,
            "The marks changed. Reopen the path menu."
        );
        let entries = self.marked_listing_entries()?;
        let mut args = String::new();
        for entry in &entries {
            let path = remote_child(parent, &entry.name)?;
            let quoted = w11term::ssh::posix_shell_path(&path)?;
            if !args.is_empty() {
                args.push(' ');
            }
            ensure!(
                args.len() + quoted.len() <= w11term::clipboard::MAX_TEXT,
                "The paths exceed the clipboard limit. Mark fewer entries."
            );
            args.push_str(&quoted);
        }
        Ok((entries.len(), args))
    }

    pub(super) fn marked_entries(&self) -> Result<Vec<&Entry>> {
        let entries = self.marked_listing_entries()?;
        validate_download_names(entries.iter().map(|entry| entry.name.as_str()))?;
        Ok(entries)
    }

    pub(super) fn marked_listing_entries(&self) -> Result<Vec<&Entry>> {
        let marks = self
            .marked_downloads
            .as_ref()
            .filter(|marked| !marked.is_empty())
            .context("Mark at least one file or folder")?;
        let entries: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| marks.contains(&entry.name) && entry.can_mark_for_download())
            .collect();
        ensure!(
            entries.len() == marks.len(),
            "The remote listing changed. Mark the files again."
        );
        Ok(entries)
    }

    pub(super) fn download_queue(&self, parent: &Path, id: TransferId) -> Result<TransferQueue> {
        ensure!(parent.is_absolute(), "Choose an absolute local folder");
        let remote_folder = self.directory.as_deref().context("Missing remote folder")?;
        let entries = self.marked_entries()?;
        let total = entries.len();
        let remaining = entries
            .into_iter()
            .map(|entry| {
                let remote = remote_child(remote_folder, &entry.name)?;
                Ok(download_to(
                    remote,
                    parent.join(&entry.name),
                    entry.kind == ListedKind::Known(EntryKind::Directory),
                    false,
                    self.preserve_mtime,
                    None,
                ))
            })
            .collect::<Result<_>>()?;
        Ok(TransferQueue {
            remaining,
            batch_id: Some(id),
            total,
            download_folder: Some(Arc::from(parent)),
            ..TransferQueue::default()
        })
    }
}

pub(super) fn download_to(
    remote: String,
    local: PathBuf,
    directory: bool,
    overwrite: bool,
    preserve_mtime: bool,
    verification: Option<DownloadVerification>,
) -> (Operation, TransferFile) {
    if directory {
        (
            Operation::GetDir {
                remote: remote.clone(),
                local: local.clone(),
                preserve_mtime,
            },
            TransferFile::DownloadFolder {
                remote,
                local,
                selected: false,
            },
        )
    } else {
        let resume = verification.as_ref().is_some_and(|options| options.resume);
        (
            Operation::Get {
                local: local.clone(),
                remote: remote.clone(),
                overwrite,
                max_bytes: None,
                expected_sha256: verification.map(|options| options.sha256),
                resume,
                preserve_mtime,
            },
            TransferFile::Download {
                remote,
                resume,
                local,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: impl Into<String>, kind: EntryKind) -> Entry {
        Entry {
            name: name.into(),
            kind: ListedKind::Known(kind),
            mtime: None,
            size: None,
        }
    }

    fn listed(drawer: &FileDrawer, row: &Entry) -> ListedEntry {
        ListedEntry {
            parent: drawer.directory.clone().unwrap(),
            revision: drawer.listing_revision,
            name: row.name.clone(),
            kind: row.kind,
        }
    }

    #[test]
    fn marked_arguments_include_hidden_marks_in_listing_order_and_reject_stale_menus() {
        let mut files = FileDrawer {
            open: true,
            ..Default::default()
        };
        let dir = "/remote dir";
        files.accept_listing(
            None,
            dir.into(),
            vec![
                entry("Z's [docs]", EntryKind::Directory),
                entry("CON", EntryKind::File),
                entry("$literal *.txt", EntryKind::File),
                entry("unmarked-link", EntryKind::Symlink),
            ],
        );
        files.marked_downloads = Some(BTreeSet::new());
        files.bulk_listing_marks(files.filter_revision, SelectionChange::MarkAll);
        let original = files.marks_revision;
        files.set_filter("CON".into());
        let (count, text) = files.marked_arguments(dir, original).unwrap();
        let marks = DraftPaths::Marked(original);
        assert_eq!(
            files
                .draft_arguments(files.listing_revision, &marks)
                .unwrap(),
            text
        );
        assert_eq!(count, 3);
        let expected: Vec<_> = files
            .entries
            .iter()
            .filter(|e| e.can_mark_for_download())
            .map(|e| format!("{dir}/{}", e.name))
            .collect();
        assert_eq!(shlex::split(&text).unwrap(), expected);
        let row = listed(&files, files.page_entries().next().unwrap());
        files.set_download_mark(row.clone(), false);
        files.set_download_mark(row, true);
        assert!(files.marked_arguments(dir, original).is_err());
        assert!(
            files
                .draft_arguments(files.listing_revision, &marks)
                .is_err()
        );
        assert!(files.marked_arguments(dir, files.marks_revision).is_ok());
        files.bulk_listing_marks(files.filter_revision, SelectionChange::Clear);
        assert!(files.marked_arguments(dir, files.marks_revision).is_err());
    }

    #[test]
    fn shell_copy_rejects_the_entire_batch_if_unsafe_or_oversized() {
        let mut files = FileDrawer {
            open: true,
            ..Default::default()
        };
        files.accept_listing(
            None,
            "/".into(),
            vec![
                entry("good", EntryKind::File),
                entry("name\u{202e}hidden", EntryKind::File),
            ],
        );
        files.marked_downloads = Some(BTreeSet::new());
        files.bulk_listing_marks(files.filter_revision, SelectionChange::MarkAll);
        assert!(files.marked_arguments("/", files.marks_revision).is_err());
        files
            .marked_downloads
            .as_mut()
            .unwrap()
            .remove("name\u{202e}hidden");
        let long = format!("/{}", "z".repeat(w11term::clipboard::MAX_TEXT));
        assert!(files.marked_arguments(&long, files.marks_revision).is_err());
    }

    #[test]
    fn mark_all_respects_the_filter_and_keeps_marks_outside_it() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 1,
            ..FileDrawer::default()
        };
        let mut entries: Vec<_> = (0..PAGE_SIZE + 2)
            .map(|i| entry(format!("match-{i:02}.log"), EntryKind::File))
            .collect();
        entries.extend([
            entry("match-folder", EntryKind::Directory),
            entry("match-link", EntryKind::Symlink),
            entry("outside", EntryKind::File),
            entry("also-outside", EntryKind::File),
        ]);
        drawer.accept_listing(None, "/logs".into(), entries);
        drawer.bulk_listing_marks(drawer.filter_revision, SelectionChange::MarkAll);
        assert!(drawer.marked_downloads.is_none());
        drawer.set_filter("match-".into());
        drawer.marked_downloads = Some(BTreeSet::from(["outside".into()]));
        assert_eq!(
            drawer.listing_mark_summary(drawer.marked_downloads.as_ref().unwrap()),
            (true, 1)
        );
        drawer.bulk_listing_marks(drawer.filter_revision, SelectionChange::MarkAll);
        let marked = drawer.marked_downloads.as_ref().unwrap();
        assert_eq!(marked.len(), PAGE_SIZE + 4);
        assert!(marked.contains(&format!("match-{}.log", PAGE_SIZE + 1)));
        assert!(marked.contains("match-folder"));
        assert!(marked.contains("outside"));
        assert!(!marked.contains("match-link"));
        assert!(!marked.contains("also-outside"));
        assert_eq!(drawer.listing_mark_summary(marked), (false, 1));
        drawer.bulk_listing_marks(drawer.filter_revision, SelectionChange::Clear);
        assert_eq!(drawer.marked_downloads, Some(BTreeSet::new()));
        assert_eq!(drawer.filter, "match-");
    }

    #[test]
    fn marks_span_pages_and_filters_but_are_scoped_to_the_original_listing() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 1,
            replace: true,
            ..FileDrawer::default()
        };
        let mut entries = vec![entry("folder", EntryKind::Directory)];
        entries.extend((0..PAGE_SIZE).map(|i| entry(format!("{i:02}.log"), EntryKind::File)));
        drawer.accept_listing(None, "/logs".into(), entries.clone());
        drawer.marked_downloads = Some(BTreeSet::new());
        let folder = listed(&drawer, &entries[0]);
        drawer.set_download_mark(folder.clone(), true);
        drawer.set_page(1);
        let file = listed(&drawer, drawer.page_entries().next().unwrap());
        drawer.set_download_mark(file, true);
        drawer.set_filter("folder".into());
        let id = drawer.transfer_id(1);
        let queue = drawer
            .download_queue(Path::new(r"C:\download"), id)
            .unwrap();
        assert_eq!(queue.total, 2);
        assert!(queue.batch_id == Some(id));
        let mut work = queue.remaining.into_iter().map(|(operation, _)| operation);
        assert!(
            matches!(work.next(), Some(Operation::GetDir { remote, local, .. })
            if remote == "/logs/folder" && local == Path::new(r"C:\download\folder"))
        );
        assert!(
            matches!(work.next(), Some(Operation::Get { remote, local, overwrite: false, .. })
            if remote == format!("/logs/{:02}.log", PAGE_SIZE - 1)
                && local == Path::new(r"C:\download").join(format!("{:02}.log", PAGE_SIZE - 1)))
        );

        drawer.accept_listing(None, "/logs".into(), entries);
        assert!(drawer.marked_downloads.is_none());
        drawer.marked_downloads = Some(BTreeSet::new());
        drawer.set_download_mark(folder, true);
        assert!(drawer.marked_entries().is_err());
    }

    #[test]
    fn a_bulk_mark_callback_cannot_select_a_new_fuzzy_filter_scope() {
        let mut drawer = FileDrawer {
            open: true,
            ..FileDrawer::default()
        };
        drawer.accept_listing(
            None,
            "/logs".into(),
            vec![
                entry("build-1.log", EntryKind::File),
                entry("build-old.log", EntryKind::File),
                entry("outside.txt", EntryKind::File),
            ],
        );
        drawer.marked_downloads = Some(BTreeSet::from(["outside.txt".into()]));
        drawer.set_filter("bld ^build .log$ !old".into());
        let literal_scope = drawer.filter_revision;
        assert_eq!(drawer.matching_entries().len(), 0);
        drawer.set_filter_fuzzy(true);
        assert_eq!(drawer.matching_entries().len(), 1);
        drawer.bulk_listing_marks(literal_scope, SelectionChange::MarkAll);
        assert_eq!(drawer.marked_downloads.as_ref().unwrap().len(), 1);

        let fuzzy_scope = drawer.filter_revision;
        drawer.bulk_listing_marks(fuzzy_scope, SelectionChange::MarkAll);
        assert_eq!(
            drawer.marked_downloads.as_ref().unwrap(),
            &BTreeSet::from(["build-1.log".into(), "outside.txt".into()]),
        );
        drawer.set_filter("build-old".into());
        drawer.bulk_listing_marks(fuzzy_scope, SelectionChange::MarkAll);
        assert!(
            !drawer
                .marked_downloads
                .as_ref()
                .unwrap()
                .contains("build-old.log")
        );
    }

    #[test]
    fn rejects_windows_name_conflicts_and_reserved_names_before_starting_the_batch() {
        for names in [["Readme.txt", "README.txt"], ["report.txt", "NUL.txt"]] {
            let files = names.map(|name| entry(name, EntryKind::File));
            let drawer = FileDrawer {
                directory: Some("/logs".into()),
                entries: files.into(),
                marked_downloads: Some(names.into_iter().map(String::from).collect()),
                ..FileDrawer::default()
            };
            assert!(TransferPicker::DownloadMarked.purpose(&drawer).is_err());
        }
    }

    #[test]
    fn interrupted_batch_keeps_only_the_destination_of_confirmed_downloads() {
        let destination = Arc::from(Path::new(r"C:\downloads"));
        let (_, item) = download_to(
            "/logs/second".into(),
            PathBuf::from(r"C:\downloads\second"),
            false,
            false,
            false,
            None,
        );
        for completed in [0, 1] {
            let mut queue = TransferQueue {
                download_folder: Some(Arc::clone(&destination)),
                total: 2,
                ..TransferQueue::default()
            };
            if completed > 0 {
                queue.settle_item(&item, TransferOutcome::Completed, None);
            }
            let (sender, mut reply) = oneshot::channel();
            sender
                .send(Ok(serde_json::json!({"cancelled": true})))
                .unwrap();
            let (status, saved, outcome) = item.reconnect_status(&mut reply, 0, &mut queue);
            assert_eq!(outcome, TransferOutcome::Cancelled);
            assert!(status.ends_with(&format!("{completed} of 2 items completed.")));
            assert_eq!(
                saved.saved,
                (completed > 0).then(|| SavedDownload::BatchFolder(destination.clone()))
            );
        }
    }
}
