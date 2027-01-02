use super::*;
use w11term::diagnostic_text::approval_text;
use w11term::session::{FolderComparisonSide, copy_missing_folder_file};
use w11term::sftp::{FolderEntry, valid_folder_comparison_root};

#[derive(Clone)]
pub enum Action {
    Review(u64, comparison::Row),
    Copy(Arc<()>),
    Cancel(Arc<()>),
}

pub(super) struct Review {
    visit: Arc<()>,
    plan: Plan,
    folders: Vec<String>,
    state: Phase,
}

enum Phase {
    Checking,
    Ready,
    Copying,
    Failed(String),
}

#[derive(PartialEq)]
struct Plan {
    revision: u64,
    row: comparison::Row,
    path: String,
    entry: FolderEntry,
    source: String,
    destination: String,
}

impl Review {
    pub(super) fn dialog(
        &self,
        context: &ViewContext<TerminalApp>,
        message: impl Fn(super::Action) -> Message + Copy + 'static,
        canceled: bool,
    ) -> View {
        let button = |label: &'static str, action: Action| {
            Button::new()
                .on_click(
                    context.callback(move |_| message(super::Action::Missing(action.clone()))),
                )
                .content(label)
        };
        let text = |value: String| {
            TextBlock::new()
                .text(value)
                .text_wrapping(TextWrapping::Wrap)
        };
        let plan = &self.plan;
        let cancel = Action::Cancel(self.visit.clone());
        let create = !self.folders.is_empty();
        let folders = if create {
            ScrollViewer::new()
                .max_height(154.0)
                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                .content(
                    StackPanel::new()
                        .spacing(4.)
                        .keyed_children(self.folders.iter().map(|folder| {
                            KeyedView::new(
                                folder.as_str(),
                                text(format!("Create folder · {}", approval_text(folder))),
                            )
                        })),
                )
        } else {
            View::empty()
        };
        let (status, actions) = match &self.state {
            Phase::Checking => (
                "Checking destination folders…".into(),
                button("Cancel copy", cancel),
            ),
            Phase::Ready => (
                if create {
                    "Create these private folders under the destination root and copy only this file. Stopping can leave created folders in place.".into()
                } else {
                    "Read the live source and create a private file through SFTP. Existing files will never be replaced.".into()
                },
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        button(
                            if create {
                                "Create folders and copy"
                            } else {
                                "Copy file"
                            },
                            Action::Copy(self.visit.clone()),
                        ),
                        button("Cancel copy", cancel),
                    )),
            ),
            Phase::Copying if canceled => ("Stopping copy…".into(), View::empty()),
            Phase::Copying => ("Copying through SFTP…".into(), button("Stop copy", cancel)),
            Phase::Failed(reason) => (
                format!("Copy failed · {reason}"),
                button("Back to comparison", cancel),
            ),
        };
        ContentDialog::new()
            .title("Copy missing file")
            .close_button_text("Close folder comparison")
            .is_open(true)
            .on_closed(context.callback(move |_| message(super::Action::Close)))
            .content(StackPanel::new().spacing(8.0).children((
                text(format!("From  {}", approval_text(&plan.source))),
                text(format!("To  {}", approval_text(&plan.destination))),
                text(format!("{} bytes", plan.entry.size.unwrap_or_default())),
                folders,
                text(status),
                actions,
            )))
    }
}

impl Panel {
    fn copy_plan(
        &self,
        revision: u64,
        row: comparison::Row,
        peer: &BookmarkPeer,
        local: Option<&Arc<FolderInventory>>,
    ) -> Option<Plan> {
        let State::Loaded(Ok(Report::Comparison(report))) = &self.state else {
            return None;
        };
        if self.revision != revision
            || self.reveal.checking()
            || self.verification.open
            || self.digest_archive.is_some()
            || self.directory != report.current_root
            || !valid_folder_comparison_root(&self.directory)
            || !valid_folder_comparison_root(&report.reference_root)
            || !self.comparison.page_rows().contains(&row)
        {
            return None;
        }
        let (source, inventory) = if let Some(window) = &self.window {
            if &window.current != peer || !window.reference_is_live() {
                return None;
            }
            (&window.reference.peer, &window.reference.inventory)
        } else {
            (peer, local?)
        };
        let item = row.get(report)?;
        let entry = item.missing_source(report)?;
        if inventory.root != report.reference_root
            || inventory.origin != FolderOrigin::Remote
            || inventory.saved_source.is_some()
            || inventory.entries.get(item.path) != Some(&entry)
        {
            return None;
        }
        let label = |endpoint: &BookmarkPeer, root: &str| {
            format!(
                "{} · {}/{}",
                endpoint.destination_label(),
                root.trim_end_matches('/'),
                item.path
            )
        };
        Some(Plan {
            revision,
            row,
            path: item.path.into(),
            entry,
            source: label(source, &inventory.root),
            destination: label(peer, &self.directory),
        })
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn closed_copy_result(
        &mut self,
        result: Result<Value, String>,
    ) -> Option<String> {
        // Closing Files keeps its listing. Refresh confirmed copies in that
        // cache too, or reopening it would show success without the new file.
        let refresh = self.open || result.is_ok();
        self.status = match result {
            Ok(reply) => format!(
                "Copied {}",
                approval_text(reply["path"].as_str().unwrap_or("file"))
            ),
            Err(error) => format!("Copy failed · {}", approval_text(&error)),
        };
        // Even a lost rename reply can mean the file is present.
        self.directory.clone().filter(|_| refresh)
    }

    pub(in crate::app::file_drawer) fn reviewing_missing_file(&self) -> bool {
        self.folder_report
            .as_ref()
            .is_some_and(|panel| panel.missing.is_some())
    }

    pub(in crate::app::file_drawer) fn copied_folder_listing(&self, serial: u64) -> Option<String> {
        let panel = self.folder_report.as_ref()?;
        (self.open
            && panel.serial == serial
            && (panel.copied.is_some() || panel.copy_may_have_created_folders)
            && self.directory.as_ref() == Some(&panel.directory))
        .then(|| panel.directory.clone())
    }

    pub(in crate::app::file_drawer) fn missing_file_action(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        action: Action,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self.folder_report.as_mut().filter(|p| p.serial == serial) else {
            return;
        };
        if let Action::Cancel(visit) = &action {
            if let Some(review) = &panel.missing
                && Arc::ptr_eq(&review.visit, visit)
            {
                match review.state {
                    Phase::Checking => {
                        panel.cancel.cancel();
                        panel.cancel = TransferCancel::default();
                        panel.missing = None;
                        if matches!(self.pending.as_ref().map(|p| &p.step), Some(Step::CheckMissingFolders(id)) if *id == serial)
                        {
                            self.pending.take();
                        }
                    }
                    Phase::Copying => panel.cancel.cancel(),
                    _ => {
                        let refresh =
                            matches!(review.state, Phase::Failed(_)) && !review.folders.is_empty();
                        panel.missing = None;
                        if refresh {
                            self.refresh_after_copy(pane, session, serial, context);
                        }
                    }
                }
            }
            return;
        }
        if !self.open || self.pending.is_some() || self.directory.as_ref() != Some(&panel.directory)
        {
            return;
        }
        let Some(current) = session.ssh_connection_at(self.generation) else {
            return;
        };
        let peer = BookmarkPeer::from_connection(&current);
        let plan =
            |revision, row| panel.copy_plan(revision, row, &peer, self.folder_reference.as_ref());
        match action {
            Action::Review(revision, row) if panel.missing.is_none() => {
                if let Some(plan) = plan(revision, row) {
                    let check = plan
                        .path
                        .contains('/')
                        .then(|| Operation::CheckMissingFolders {
                            root: panel.directory.clone(),
                            relative: plan.path.clone(),
                        });
                    panel.missing = Some(Review {
                        visit: Arc::new(()),
                        plan,
                        folders: Vec::new(),
                        state: if check.is_some() {
                            Phase::Checking
                        } else {
                            Phase::Ready
                        },
                    });
                    if let Some(operation) = check {
                        panel.cancel = TransferCancel::default();
                        if let Err(error) = self.job(
                            pane,
                            session,
                            operation,
                            Step::CheckMissingFolders(serial),
                            context,
                        ) {
                            self.finish_missing_check(serial, Err(format!("{error:#}")));
                        }
                    }
                } else {
                    panel.reveal = reveal::State::Failed(
                        "The source is no longer available. Compare the folders again.".into(),
                    );
                }
            }
            Action::Copy(visit) => {
                let Some(review) = panel
                    .missing
                    .as_ref()
                    .filter(|r| Arc::ptr_eq(&r.visit, &visit) && matches!(r.state, Phase::Ready))
                else {
                    return;
                };
                let approved = &review.plan;
                let cancel = TransferCancel::default();
                let start = || -> Result<Pending> {
                    ensure!(
                        plan(approved.revision, approved.row).as_ref() == Some(approved),
                        "The source or destination changed. Compare the folders again."
                    );
                    let (input, generation, changed, root) = if let Some(window) = &panel.window {
                        let reference = &window.reference;
                        (
                            reference
                                .live_input()
                                .context("The reference pane closed")?,
                            reference.generation,
                            reference.changed.clone(),
                            reference.root().to_owned(),
                        )
                    } else {
                        (
                            session.input.clone(),
                            self.generation,
                            session.ssh_connection_changes(),
                            self.folder_reference
                                .as_ref()
                                .context("The reference expired")?
                                .root
                                .clone(),
                        )
                    };
                    let reply = copy_missing_folder_file(
                        FolderComparisonSide {
                            input: &input,
                            generation,
                            root,
                        },
                        FolderComparisonSide {
                            input: &session.input,
                            generation: self.generation,
                            root: panel.directory.clone(),
                        },
                        approved.path.clone(),
                        approved.entry,
                        review.folders.clone(),
                        changed,
                        cancel.clone(),
                    )?;
                    Pending::new(pane, Step::CopyMissing(serial), reply, None, None, context)
                };
                let result = start();
                let review = panel.missing.as_mut().unwrap();
                match result {
                    Ok(pending) => {
                        panel.copy_may_have_created_folders |= !review.folders.is_empty();
                        panel.cancel = cancel;
                        review.state = Phase::Copying;
                        self.pending = Some(pending);
                    }
                    Err(error) => {
                        cancel.cancel();
                        review.state = Phase::Failed(format!("{error:#}"));
                    }
                }
            }
            _ => {}
        }
    }

    pub(in crate::app::file_drawer) fn finish_missing_check(
        &mut self,
        serial: u64,
        result: Result<Value, String>,
    ) {
        let Some(review) = self
            .folder_report
            .as_mut()
            .filter(|p| p.serial == serial)
            .and_then(|p| p.missing.as_mut())
            .filter(|r| matches!(r.state, Phase::Checking))
        else {
            return;
        };
        match result.and_then(|mut value| {
            serde_json::from_value::<Vec<String>>(value["folders"].take())
                .map_err(|_| "Invalid destination folder list".to_string())
        }) {
            Ok(folders) => {
                review.folders = folders;
                review.state = Phase::Ready;
            }
            Err(error) => review.state = Phase::Failed(error),
        }
    }

    pub(in crate::app::file_drawer) fn finish_missing_copy(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        result: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self.folder_report.as_mut().filter(|p| p.serial == serial) else {
            return;
        };
        let Some(review) = panel
            .missing
            .as_mut()
            .filter(|r| matches!(r.state, Phase::Copying))
        else {
            return;
        };
        if let Err(error) = result {
            review.state = Phase::Failed(error);
            return;
        }
        panel.copied = Some(review.plan.path.clone());
        panel.missing = None;
        self.refresh_after_copy(pane, session, serial, context);
    }

    fn refresh_after_copy(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        context: &ComponentContext<TerminalApp>,
    ) {
        if let Some(operation) = self.refresh_folder_report(serial)
            && let Err(error) = self.job(
                pane,
                session,
                operation,
                Step::FolderReport(serial),
                context,
            )
        {
            self.finish_folder_report(
                serial,
                Err(format!("Could not refresh the comparison. {error:#}")),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::sftp::{FolderChange, FolderDifference, MISSING_FILE_MAX_BYTES};

    #[test]
    fn closing_mid_copy_keeps_the_outcome_and_refreshes_confirmed_copies() {
        let mut files = FileDrawer {
            open: true,
            directory: Some("/to".into()),
            ..Default::default()
        };
        let result = Ok(serde_json::json!({"path":"/to/file"}));
        assert_eq!(files.closed_copy_result(result).as_deref(), Some("/to"));
        assert_eq!(files.status, "Copied /to/file");
        assert_eq!(
            files
                .closed_copy_result(Err("publication unknown".into()))
                .as_deref(),
            Some("/to")
        );
        assert!(files.status.contains("publication unknown"));
        files.close();
        assert!(files.closed_copy_result(Err("cancelled".into())).is_none());
        let result = Ok(serde_json::json!({"path":"/to/file"}));
        assert_eq!(files.closed_copy_result(result).as_deref(), Some("/to"));
        assert_eq!(files.status, "Copied /to/file");
    }

    #[test]
    fn review_requires_a_visible_missing_file_from_the_original_live_inventory() {
        let peer: BookmarkPeer = serde_json::from_value(serde_json::json!({
            "host": "example.org", "port": 22, "user": "alice", "fingerprint": "SHA256:key"
        }))
        .unwrap();
        let row = comparison::Row::Difference(0);
        let mut files = FileDrawer::default();
        files.begin_folder_report(Kind::Comparison, "/new".into());
        let panel = files.folder_report.as_mut().unwrap();
        let path = "nested/image.bin";
        let entry = FolderEntry::measured_file(MISSING_FILE_MAX_BYTES);
        let mut reference: FolderInventory =
            serde_json::from_value(serde_json::json!({"root":"/old","entries":{}})).unwrap();
        reference.entries.insert(path.into(), entry);
        let mut reference = Arc::new(reference);
        let report = FolderComparison {
            reference_root: "/old".into(),
            current_root: "/new".into(),
            reference_only: 1,
            differences: vec![FolderDifference {
                path: path.into(),
                change: FolderChange::ReferenceOnly,
                reference: Some(entry),
                current: None,
            }],
            ..Default::default()
        };
        panel.comparison.index(&report, &panel.verification.checks);
        panel.state = State::Loaded(Ok(Report::Comparison(Arc::new(report))));
        let plan = panel.copy_plan(0, row, &peer, Some(&reference)).unwrap();
        assert!(plan.source.ends_with("/old/nested/image.bin"));
        assert!(plan.destination.ends_with("/new/nested/image.bin"));
        assert!(panel.copy_plan(1, row, &peer, Some(&reference)).is_none());
        assert!(panel.copy_plan(0, row, &peer, None).is_none());
        Arc::make_mut(&mut reference).origin = FolderOrigin::Windows;
        assert!(panel.copy_plan(0, row, &peer, Some(&reference)).is_none());
        Arc::make_mut(&mut reference).origin = FolderOrigin::Remote;
        panel.comparison = comparison::Browser::default();
        assert!(panel.copy_plan(0, row, &peer, Some(&reference)).is_none());
    }

    #[test]
    fn copy_is_unavailable_for_unsafe_missing_rows_and_replacements() {
        for (path, size, destination) in [
            ("../outside", 1, None),
            ("oversize", MISSING_FILE_MAX_BYTES + 1, None),
            ("present", 2, Some(FolderEntry::measured_file(1))),
        ] {
            let report = FolderComparison {
                differences: vec![FolderDifference {
                    path: path.into(),
                    change: FolderChange::ReferenceOnly,
                    reference: Some(FolderEntry::measured_file(size)),
                    current: destination,
                }],
                ..Default::default()
            };
            let item = comparison::Row::Difference(0).get(&report).unwrap();
            assert!(item.missing_source(&report).is_none());
        }
    }
}
