use super::*;
use std::{
    collections::BTreeMap,
    time::{SystemTime, UNIX_EPOCH},
};
pub(super) use w11term::sftp::FolderFileCheck as CompletedCheck;
use w11term::sftp::{FILE_VERIFICATION_LIMIT, VerifiedFolderFile, valid_comparison_file_path};

mod batch;

#[derive(Clone)]
pub enum Action {
    Open,
    Row {
        revision: u64,
        row: comparison::Row,
    },
    Page {
        revision: u64,
        viewport_revision: u64,
    },
    Path(String),
    Start,
    StartText,
    StartPage,
    Stop,
    Back,
}

#[derive(Default)]
pub(super) struct Verification {
    pub(super) open: bool,
    path: String,
    result: Option<Result<VerifiedFolderFile, String>>,
    cancel: Option<TransferCancel>,
    batch: Option<batch::Batch>,
    pub(super) text: Option<text::Preview>,
    pub(super) checks: Arc<Checks>,
}

pub(super) type Checks = BTreeMap<String, CompletedCheck>;

impl Drop for Verification {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
    }
}

impl Verification {
    pub(super) fn dialog(
        &self,
        context: &ViewContext<TerminalApp>,
        message: impl Fn(super::Action) -> Message + Copy + 'static,
        saved_reference: bool,
    ) -> View {
        if let Some(text) = &self.text {
            return text.dialog(context, message);
        }
        if let Some(batch) = &self.batch {
            let stopping = self
                .cancel
                .as_ref()
                .is_some_and(TransferCancel::is_cancelled);
            return batch.dialog(context, message, stopping, saved_reference);
        }
        let event = move |action| message(super::Action::Verify(action));
        let busy = self.cancel.is_some();
        let limit = FILE_VERIFICATION_LIMIT / (1024 * 1024);
        let scope = if saved_reference {
            format!(
                "Compare a saved SHA-256 digest with up to {limit} MiB from the current regular file."
            )
        } else {
            format!(
                "Text comparison reads UTF-8 files up to 256 KiB. SHA-256 compares files up to {limit} MiB."
            )
        };
        let button = |label: &'static str, enabled, action: Action| {
            Button::new()
                .is_enabled(enabled)
                .on_click(context.callback(move |_| event(action.clone())))
                .content(label)
        };
        let path: View = if saved_reference {
            TextBlock::new()
                .text(&self.path)
                .text_wrapping(TextWrapping::Wrap)
                .into()
        } else {
            TextBox::new()
                .automation_name("Relative file path")
                .placeholder_text("Relative file path")
                .text(&self.path)
                .is_enabled(!busy)
                .on_text_changed(context.callback(move |path| event(Action::Path(path))))
                .into()
        };
        let mut fields = vec![
            KeyedView::new(
                "scope",
                TextBlock::new()
                    .text(scope)
                    .text_wrapping(TextWrapping::Wrap),
            ),
            KeyedView::new("path", path),
            KeyedView::new(
                "verify",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        if saved_reference {
                            View::empty()
                        } else {
                            button(
                                "Compare text",
                                !busy && !self.path.is_empty(),
                                Action::StartText,
                            )
                        },
                        button(
                            if saved_reference {
                                "Verify saved SHA-256"
                            } else {
                                "Compare SHA-256"
                            },
                            !busy && !self.path.is_empty(),
                            Action::Start,
                        ),
                    )),
            ),
        ];
        if let Some(cancel) = &self.cancel {
            fields.push(KeyedView::new(
                "progress",
                TextBlock::new().text(if cancel.is_cancelled() {
                    "Stopping file comparison…"
                } else {
                    "Calculating SHA-256…"
                }),
            ));
            fields.push(KeyedView::new(
                "stop",
                button("Stop verification", !cancel.is_cancelled(), Action::Stop),
            ));
        }
        match &self.result {
            Some(Ok(result)) => {
                let status = if result.contents_match() {
                    "File contents match"
                } else {
                    "File contents differ"
                };
                fields.push(KeyedView::new("result", TextBlock::new().text(status)));
                for (key, label, digest) in [
                    (
                        "reference-digest",
                        "Reference SHA-256",
                        &result.reference_sha256,
                    ),
                    ("current-digest", "Current SHA-256", &result.current_sha256),
                ] {
                    fields.push(KeyedView::new(
                        key,
                        TextBlock::new()
                            .text(format!("{label}  {digest}"))
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
            }
            Some(Err(error)) => fields.push(KeyedView::new(
                "error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap),
            )),
            None => {}
        }
        fields.push(KeyedView::new(
            "back",
            button("Back to comparison", true, Action::Back),
        ));
        ContentDialog::new()
            .title(if saved_reference {
                "Verify saved SHA-256"
            } else {
                "Compare file contents"
            })
            .close_button_text("Close folder comparison")
            .is_open(true)
            .on_closed(context.callback(move |_| message(super::Action::Close)))
            .content(
                StackPanel::new()
                    .min_width(290.0)
                    .spacing(8.0)
                    .keyed_children(fields),
            )
    }

    fn next_batch_operation(&mut self, report: &FolderComparison) -> Option<Operation> {
        let path = self.batch.as_ref()?.current()?;
        let operation = compared_operation(report, path)?;
        self.cancel = Some(TransferCancel::default());
        Some(operation)
    }

    fn record(&mut self, path: String, digests: &VerifiedFolderFile) {
        Arc::make_mut(&mut self.checks).insert(
            path,
            CompletedCheck {
                completed_at_unix_seconds: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|elapsed| elapsed.as_secs()),
                digests: digests.clone(),
            },
        );
    }
}

pub(super) fn supports_checks(report: &FolderComparison) -> bool {
    report.reference_saved_source.is_none() || !report.reference_sha256.is_empty()
}

fn compared_operation(report: &FolderComparison, path: &str) -> Option<Operation> {
    if report.reference_saved_source.is_some() {
        let reference_sha256 = report.reference_sha256.get(path)?.clone();
        let expected_current = report
            .differences
            .binary_search_by(|row| row.path.as_str().cmp(path))
            .ok()
            .and_then(|index| report.differences[index].current)
            .or_else(|| {
                report
                    .matching_files
                    .binary_search_by(|row| row.path.as_str().cmp(path))
                    .ok()
                    .map(|index| report.matching_files[index].current)
            })
            .filter(|entry| entry.is_file())?;
        return Some(Operation::VerifySavedComparedFile {
            current_root: report.current_root.clone(),
            relative: path.into(),
            reference_sha256,
            expected_current,
        });
    }
    Some(Operation::VerifyComparedFile {
        reference_root: report.reference_root.clone(),
        reference_origin: report.reference_origin,
        current_root: report.current_root.clone(),
        relative: path.into(),
    })
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn comparison_verification_cancel(
        &self,
    ) -> Option<TransferCancel> {
        let view = &self.folder_report.as_ref()?.verification;
        view.text
            .as_ref()
            .map(|text| text.cancel.clone())
            .or_else(|| view.cancel.clone())
    }

    pub(in crate::app::file_drawer) fn comparison_verification_action(
        &mut self,
        serial: u64,
        action: Action,
    ) -> Option<Operation> {
        let panel = self
            .folder_report
            .as_mut()
            .filter(|panel| panel.serial == serial)?;
        let super::State::Loaded(Ok(Report::Comparison(report))) = &panel.state else {
            return None;
        };
        if !supports_checks(report) {
            return None;
        }
        let view = &mut panel.verification;
        let action = match action {
            Action::Open => {
                if report.reference_saved_source.is_none()
                    && self.pending.is_none()
                    && !panel.reveal.checking()
                {
                    view.open = true;
                }
                return None;
            }
            Action::Row { revision, row } => {
                if panel.revision != revision
                    || self.pending.is_some()
                    || panel.reveal.checking()
                    || view.open
                {
                    return None;
                }
                let row = row.get(report).filter(|row| row.can_verify_in(report))?;
                view.path = row.path.into();
                view.result = None;
                view.open = true;
                return None;
            }
            Action::Page {
                revision,
                viewport_revision,
            } => {
                if panel.revision == revision
                    && self.pending.is_none()
                    && !panel.reveal.checking()
                    && !view.open
                {
                    let paths = panel
                        .comparison
                        .verification_paths(report, viewport_revision);
                    if !paths.is_empty() {
                        view.batch = Some(batch::Batch::new(paths));
                        view.open = true;
                    }
                }
                return None;
            }
            action => action,
        };
        if !view.open {
            return None;
        }
        if view.text.is_some() && !matches!(&action, Action::Stop | Action::Back) {
            return None;
        }
        match action {
            Action::Path(path)
                if report.reference_saved_source.is_none()
                    && view.cancel.is_none()
                    && view.path != path =>
            {
                view.path = path;
                view.result = None;
            }
            Action::Stop => {
                if let Some(text) = &view.text {
                    text.cancel.cancel();
                } else if let Some(cancel) = &view.cancel {
                    cancel.cancel();
                }
            }
            Action::Back => {
                if let Some(cancel) = view.cancel.take() {
                    cancel.cancel();
                }
                view.open = false;
                view.batch = None;
                view.text = None;
                panel
                    .comparison
                    .refresh_verification_filter(report, &view.checks);
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|job| matches!(job.step, Step::VerifyCompared(id) | Step::ReadComparedText(id) if id == serial))
                {
                    self.pending.take();
                }
            }
            Action::Start | Action::StartText
                if view.batch.is_none()
                    && view.cancel.is_none()
                    && self.pending.is_none()
                    && self.open
                    && self.directory.as_ref() == Some(&report.current_root) =>
            {
                if report.reference_saved_source.is_some() {
                    if matches!(action, Action::StartText) {
                        return None;
                    }
                    let Some(operation) = compared_operation(report, &view.path) else {
                        view.result = Some(Err(
                            "Choose a paired regular file with a saved SHA-256 digest.".into(),
                        ));
                        return None;
                    };
                    view.result = None;
                    view.cancel = Some(TransferCancel::default());
                    return Some(operation);
                }
                let reference = panel
                    .window
                    .as_ref()
                    .map(|window| &window.reference.inventory)
                    .or(self.folder_reference.as_ref())
                    .filter(|reference| {
                        reference.root == report.reference_root
                            && reference.origin == report.reference_origin
                    })?;
                if !valid_comparison_file_path(&view.path)
                    || !reference
                        .entries
                        .get(&view.path)
                        .is_some_and(|entry| entry.is_file())
                {
                    view.result = Some(Err(
                        "Enter the exact relative path of a regular file in the reference.".into(),
                    ));
                    return None;
                }
                view.result = None;
                if matches!(action, Action::StartText) {
                    view.text = Some(text::Preview::new(&view.path));
                    return Some(Operation::ReadComparedFolderText {
                        reference_root: report.reference_root.clone(),
                        reference_origin: report.reference_origin,
                        current_root: report.current_root.clone(),
                        relative: view.path.clone(),
                    });
                }
                view.cancel = Some(TransferCancel::default());
                return compared_operation(report, &view.path);
            }
            Action::StartPage
                if view.cancel.is_none()
                    && self.pending.is_none()
                    && self.open
                    && self.directory.as_ref() == Some(&report.current_root) =>
            {
                view.batch.as_mut()?.start();
                return view.next_batch_operation(report);
            }
            _ => {}
        }
        None
    }

    pub(in crate::app::file_drawer) fn finish_compared_verification(
        &mut self,
        serial: u64,
        reply: Result<Value, String>,
    ) -> Option<Operation> {
        let panel = self
            .folder_report
            .as_mut()
            .filter(|panel| panel.serial == serial)?;
        let super::State::Loaded(Ok(Report::Comparison(report))) = &panel.state else {
            return None;
        };
        let view = &mut panel.verification;
        let cancel = view.cancel.take()?;
        let stopped = cancel.is_cancelled();
        cancel.cancel();
        let result = if stopped {
            Err("File comparison cancelled".into())
        } else {
            reply
                .and_then(|value| {
                    serde_json::from_value::<VerifiedFolderFile>(value)
                        .map_err(|error| error.to_string())
                })
                .map_err(|error| format!("Could not compare file contents. {error}"))
        };
        if let Some(batch) = &mut view.batch {
            if stopped {
                batch.stop();
                return None;
            }
            let path = batch.current()?.to_owned();
            batch.finish_file(result.as_ref().map_err(String::as_str));
            if let Ok(digests) = &result {
                view.record(path, digests);
            }
            return view.next_batch_operation(report);
        }
        if let Ok(digests) = &result {
            view.record(view.path.clone(), digests);
        }
        view.result = Some(result);
        None
    }

    pub(in crate::app::file_drawer) fn queue_compared_verification(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        operation: Operation,
        context: &ComponentContext<TerminalApp>,
    ) {
        let step = if matches!(operation, Operation::ReadComparedFolderText { .. }) {
            Step::ReadComparedText(serial)
        } else {
            Step::VerifyCompared(serial)
        };
        let window = self
            .folder_report
            .as_ref()
            .is_some_and(|panel| panel.serial == serial && panel.window.is_some());
        let queued = if window {
            self.read_window_folder_pair(pane, session, serial, operation, step, context)
        } else {
            self.job(pane, session, operation, step, context)
        };
        if let Err(error) = queued
            && let Some(panel) = self
                .folder_report
                .as_mut()
                .filter(|panel| panel.serial == serial)
        {
            let view = &mut panel.verification;
            if let Some(text) = &mut view.text {
                text.finish(Err(format!(
                    "Could not start the text comparison. {error:#}"
                )));
                text.cancel.cancel();
                return;
            }
            if let Some(cancel) = view.cancel.take() {
                cancel.cancel();
            }
            let error = format!("Could not start file verification. {error:#}");
            if let Some(batch) = &mut view.batch {
                batch.finish_file(Err(&error));
                batch.stop();
            } else {
                view.result = Some(Err(error));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_folder_metadata_cannot_start_a_contents_check() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 7,
            directory: Some("/live".into()),
            ..Default::default()
        };
        let serial = drawer.begin_folder_report(Kind::Comparison, "/live".into());
        let panel = drawer.folder_report.as_mut().unwrap();
        panel.state =
            super::super::State::Loaded(Ok(Report::Comparison(Arc::new(FolderComparison {
                current_root: "/live".into(),
                reference_saved_source: Some(w11term::sftp::FolderReferenceSource {
                    endpoint: Some("test@host:22".into()),
                    saved_unix_seconds: 100,
                }),
                ..Default::default()
            }))));
        drawer.comparison_verification_action(serial, Action::Open);
        let verification = &mut drawer.folder_report.as_mut().unwrap().verification;
        assert!(!verification.open);
        verification.open = true;
        verification.batch = Some(batch::Batch::new(vec!["a.txt".into()]));
        assert!(
            drawer
                .comparison_verification_action(serial, Action::StartPage)
                .is_none()
        );
    }

    #[test]
    fn page_verification_advances_after_errors_and_stops_without_losing_results() {
        let mut drawer = FileDrawer {
            open: true,
            generation: 7,
            directory: Some("/live".into()),
            ..Default::default()
        };
        let serial = drawer.begin_folder_report(Kind::Comparison, "/live".into());
        let panel = drawer.folder_report.as_mut().unwrap();
        panel.state =
            super::super::State::Loaded(Ok(Report::Comparison(Arc::new(FolderComparison {
                current_root: "/live".into(),
                ..Default::default()
            }))));
        panel.verification.open = true;
        panel.verification.batch = Some(batch::Batch::new(
            ["a.txt", "b.txt", "c.txt", "d.txt"]
                .map(String::from)
                .to_vec(),
        ));
        assert!(matches!(
            drawer.comparison_verification_action(serial, Action::StartPage),
            Some(Operation::VerifyComparedFile { relative, .. }) if relative == "a.txt"
        ));
        let result = json!({"reference_sha256":"a", "current_sha256":"b"});
        assert!(matches!(
            drawer.finish_compared_verification(serial, Ok(result.clone())),
            Some(Operation::VerifyComparedFile { relative, .. }) if relative == "b.txt"
        ));
        assert!(matches!(
            drawer.finish_compared_verification(serial, Err("Missing file".into())),
            Some(Operation::VerifyComparedFile { relative, .. }) if relative == "c.txt"
        ));
        drawer.comparison_verification_action(serial, Action::Stop);
        assert!(
            drawer
                .finish_compared_verification(serial, Ok(result))
                .is_none()
        );
        let verification = &drawer.folder_report.as_ref().unwrap().verification;
        assert_eq!(verification.checks.len(), 1);
        assert!(verification.checks.contains_key("a.txt"));
        assert!(verification.batch.as_ref().unwrap().current().is_none());
    }

    #[test]
    fn only_completed_checks_replace_results_and_refresh_starts_a_new_history() {
        let reference = Arc::new(FolderInventory {
            root: "/reference".into(),
            origin: FolderOrigin::Remote,
            entries: Default::default(),
            saved_source: None,
            sha256: Default::default(),
            inventory_scope: None,
        });
        let mut drawer = FileDrawer {
            open: true,
            generation: 7,
            directory: Some("/live".into()),
            folder_reference: Some(reference),
            ..Default::default()
        };
        let serial = drawer.begin_folder_report(Kind::Comparison, "/live".into());
        let panel = drawer.folder_report.as_mut().unwrap();
        panel.state = super::super::State::Loaded(Ok(Report::Comparison(Arc::new(
            FolderComparison::default(),
        ))));
        panel.verification.path = "test.txt".into();
        panel.verification.cancel = Some(TransferCancel::default());
        let first = json!({"reference_sha256":"a", "current_sha256":"b"});
        let second = json!({"reference_sha256":"a", "current_sha256":"a"});
        drawer.finish_compared_verification(serial, Ok(first));
        let saved = drawer
            .folder_report
            .as_ref()
            .unwrap()
            .verification
            .checks
            .clone();
        assert!(!saved["test.txt"].digests.contents_match());

        let cancel = TransferCancel::default();
        cancel.cancel();
        drawer.folder_report.as_mut().unwrap().verification.cancel = Some(cancel);
        drawer.finish_compared_verification(serial, Ok(second.clone()));
        let active = &drawer.folder_report.as_ref().unwrap().verification.checks;
        assert!(Arc::ptr_eq(active, &saved));

        drawer.folder_report.as_mut().unwrap().verification.cancel =
            Some(TransferCancel::default());
        drawer.finish_compared_verification(serial, Ok(second));
        assert!(
            drawer.folder_report.as_ref().unwrap().verification.checks["test.txt"]
                .digests
                .contents_match()
        );
        assert!(!saved["test.txt"].digests.contents_match());
        assert!(drawer.refresh_folder_report(serial).is_some());
        assert!(
            drawer
                .folder_report
                .as_ref()
                .unwrap()
                .verification
                .checks
                .is_empty()
        );
    }
}
