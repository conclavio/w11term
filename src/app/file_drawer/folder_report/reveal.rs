use super::*;

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Checking,
    Failed(String),
}

impl State {
    pub(super) fn checking(&self) -> bool {
        matches!(self, Self::Checking)
    }

    pub(super) fn text(&self) -> Option<&str> {
        match self {
            Self::Idle => None,
            Self::Checking => Some("Checking the remote entry…"),
            Self::Failed(error) => Some(error),
        }
    }
}

#[derive(Clone)]
pub struct Listing {
    directory: String,
    selected: String,
    entries: Vec<Entry>,
}

impl Listing {
    fn from_reply(reply: Value, order: SortOrder) -> Result<Self> {
        let directory = reply["directory"]
            .as_str()
            .context("Missing containing folder")?;
        let selected = reply["selected"].as_str().context("Missing remote entry")?;
        let entries = directory_entries(&reply, order)?;
        ensure!(
            entries.iter().any(|entry| entry.name == selected),
            "The remote entry is no longer in its folder. Run the scan again"
        );
        Ok(Self {
            directory: directory.into(),
            selected: selected.into(),
            entries,
        })
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn begin_compared_reveal(
        &mut self,
        serial: u64,
        revision: u64,
        row: RevealRow,
    ) -> Option<Operation> {
        let panel = self.folder_report.as_mut()?;
        if !self.open
            || self.pending.is_some()
            || panel.serial != serial
            || panel.revision != revision
            || panel.reveal.checking()
            || panel.verification.open
        {
            return None;
        }
        let super::State::Loaded(Ok(report)) = &panel.state else {
            return None;
        };
        let (root, relative, expected) = match (report, row) {
            (Report::Comparison(report), RevealRow::Comparison(row)) => {
                let item = row.get(report)?;
                (&report.current_root, item.path, item.current?)
            }
            (Report::Contents(counts, _), RevealRow::Measured(index)) => {
                let file = counts.largest_files.get(index)?;
                (
                    &panel.directory,
                    file.path.as_str(),
                    w11term::sftp::FolderEntry::measured_file(file.size),
                )
            }
            _ => return None,
        };
        if self.directory.as_ref() != Some(root)
            || !w11term::sftp::valid_folder_comparison_root(root)
            || !w11term::sftp::valid_comparison_file_path(relative)
        {
            return None;
        }
        let path = format!("{}/{relative}", root.trim_end_matches('/'));
        // A stopped measurement still has usable rows. The lookup is a new request.
        panel.cancel = TransferCancel::default();
        panel.reveal = State::Checking;
        Some(Operation::RevealComparedEntry { path, expected })
    }

    pub(in crate::app::file_drawer) fn parse_compared_listing(
        &mut self,
        pane: u64,
        serial: u64,
        revision: u64,
        reply: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let reply = match reply {
            Ok(reply) => reply,
            Err(error) => {
                self.finish_compared_reveal(serial, revision, Err(error));
                return;
            }
        };
        let generation = self.generation;
        let order = self.sort_order;
        let message = move |reply| {
            Message::Files(FileAction::ComparedEntryListed(
                pane, generation, serial, revision, reply,
            ))
        };
        context.spawn_background_with_rejection(
            move |_| {
                message(Listing::from_reply(reply, order).map_err(|error| format!("{error:#}")))
            },
            message(Err("Unable to display the containing folder".into())),
        );
    }

    pub(in crate::app::file_drawer) fn finish_compared_reveal(
        &mut self,
        serial: u64,
        revision: u64,
        reply: Result<Listing, String>,
    ) {
        let Some(panel) = self.folder_report.as_mut().filter(|panel| {
            panel.serial == serial && panel.revision == revision && panel.reveal.checking()
        }) else {
            return;
        };
        let listing = match reply {
            Ok(listing) => listing,
            Err(error) => {
                panel.reveal = State::Failed(format!("Could not show remote entry. {error}"));
                return;
            }
        };
        self.close_folder_report(serial);
        self.following = false;
        self.status.clear();
        self.reveal = Some(RevealTarget::Existing(listing.selected));
        self.accept_listing(None, listing.directory, listing.entries);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use w11term::sftp::{FolderChange, FolderDifference, FolderEntry};

    #[test]
    fn measured_reveal_rechecks_the_report_and_uses_a_fresh_request_after_stop() {
        let mut files = FileDrawer {
            open: true,
            generation: 7,
            directory: Some("/".into()),
            ..Default::default()
        };
        let serial = files.begin_folder_report(Kind::Contents, "/".into());
        let result = |path: &str| {
            Ok(json!({
                "logical_bytes": "12", "files": 1, "files_without_size": 0, "links": 0,
                "unclassified_entries": 0, "scanned_directories": 2, "skipped_directories": 0,
                "truncated": false, "cancelled": true,
                "largest_files": [{"path": path, "size": 12}]
            }))
        };
        let row = RevealRow::Measured(0);
        for path in [
            "/etc/file",
            "data/../file",
            "empty//file",
            "dir\\file",
            "a\nb",
        ] {
            files.finish_folder_report(serial, result(path));
            assert!(files.begin_compared_reveal(serial, 0, row).is_none());
        }
        files.refresh_folder_report(serial).unwrap();
        files.stop_folder_report(serial);
        files.finish_folder_report(serial, result("logs/雪 file"));
        assert!(files.folder_report.as_ref().unwrap().cancel.is_cancelled());
        assert!(files.begin_compared_reveal(serial, 0, row).is_none());
        assert!(
            files
                .begin_compared_reveal(serial, 1, RevealRow::Measured(1))
                .is_none()
        );
        assert!(matches!(
            files.begin_compared_reveal(serial, 1, row),
            Some(Operation::RevealComparedEntry { path, expected })
                if path == "/logs/雪 file" && expected.is_file() && expected.size == Some(12)
        ));
        assert!(!files.folder_report.as_ref().unwrap().cancel.is_cancelled());
        assert!(files.refresh_folder_report(serial).is_none());
        files.finish_compared_reveal(serial, 1, Err("Missing file".into()));
        assert_eq!(files.directory.as_deref(), Some("/"));
        assert!(files.begin_compared_reveal(serial, 1, row).is_some());
    }

    #[test]
    fn reveal_uses_the_current_side_and_discards_previous_report_callbacks() {
        let mut files = FileDrawer {
            open: true,
            generation: 7,
            directory: Some("/current".into()),
            ..Default::default()
        };
        let serial = files.begin_folder_report(Kind::Comparison, "/current".into());
        let file: FolderEntry = serde_json::from_value(json!({
            "kind": 0o100000, "size": 12, "mtime": null,
        }))
        .unwrap();
        files.folder_report.as_mut().unwrap().state =
            super::super::State::Loaded(Ok(Report::Comparison(Arc::new(FolderComparison {
                current_root: "/current".into(),
                differences: vec![
                    FolderDifference {
                        path: "gone.txt".into(),
                        change: FolderChange::ReferenceOnly,
                        reference: Some(file),
                        current: None,
                    },
                    FolderDifference {
                        path: "nested/live.txt".into(),
                        change: FolderChange::Metadata,
                        reference: Some(file),
                        current: Some(file),
                    },
                ],
                ..Default::default()
            }))));
        assert!(
            files
                .begin_compared_reveal(
                    serial,
                    0,
                    RevealRow::Comparison(comparison::Row::Difference(0))
                )
                .is_none()
        );
        assert!(
            files
                .begin_compared_reveal(
                    serial,
                    1,
                    RevealRow::Comparison(comparison::Row::Difference(1))
                )
                .is_none()
        );
        assert!(matches!(
            files.begin_compared_reveal(serial, 0, RevealRow::Comparison(comparison::Row::Difference(1))),
            Some(Operation::RevealComparedEntry { path, expected })
                if path == "/current/nested/live.txt" && expected == file
        ));
        let listing = Listing::from_reply(
            json!({
                "directory": "/current/nested",
                "selected": "live.txt",
                "entries": [{"filename":"live.txt", "attrs":{"permissions":0o100644}}]
            }),
            files.sort_order,
        )
        .unwrap();
        files.close_folder_report(serial);
        files.finish_compared_reveal(serial, 0, Ok(listing));
        assert_eq!(files.directory.as_deref(), Some("/current"));
        assert!(files.selected.is_none());
    }
}
