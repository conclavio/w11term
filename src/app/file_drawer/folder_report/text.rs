use super::*;
use comparison_archive::Review;
use comparison_export::Format;
use w11term::sftp::{ComparedFolderText, ComparisonArchive};

#[derive(Clone)]
pub enum Action {
    Prepared(Arc<()>, Result<Arc<Review>, String>),
    Inspect(Arc<()>, comparison_view::Action),
    Export(Arc<()>, Format),
    Exported(Arc<()>, Result<Option<PathBuf>, String>),
}

pub(super) struct Preview {
    ticket: Arc<()>,
    pub(super) cancel: TransferCancel,
    relative: String,
    result: Option<Result<Arc<Review>, String>>,
    state: comparison_view::State,
    saving: bool,
    status: Option<String>,
}

impl Preview {
    pub(super) fn new(relative: &str) -> Self {
        Self {
            ticket: Arc::new(()),
            cancel: TransferCancel::default(),
            relative: relative.into(),
            result: None,
            state: comparison_view::State::default(),
            saving: false,
            status: None,
        }
    }

    pub(super) fn finish(&mut self, result: Result<Arc<Review>, String>) {
        if self.result.is_none() {
            self.result = Some(if self.cancel.is_cancelled() {
                Err("File text comparison stopped.".into())
            } else {
                result
            });
        }
    }

    pub(super) fn dialog(
        &self,
        context: &ViewContext<TerminalApp>,
        message: impl Fn(super::Action) -> Message + Copy + 'static,
    ) -> View {
        let label = |text: &str| {
            TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
        };
        let body = match &self.result {
            None => {
                let stopping = self.cancel.is_cancelled();
                StackPanel::new().spacing(6.0).children((
                    label(if stopping {
                        "Stopping text comparison…"
                    } else {
                        "Reading both files for comparison…"
                    }),
                    Button::new()
                        .is_enabled(!stopping)
                        .on_click(context.callback(move |_| {
                            message(super::Action::Verify(verify::Action::Stop))
                        }))
                        .content("Stop text comparison"),
                ))
            }
            Some(Err(error)) => label(&format!("Could not compare file text. {error}")).into(),
            Some(Ok(review)) => {
                let save = |label, format| {
                    let ticket = self.ticket.clone();
                    Button::new()
                        .is_enabled(!self.saving)
                        .on_click(context.callback(move |_| {
                            message(super::Action::Text(Action::Export(ticket.clone(), format)))
                        }))
                        .content(label)
                };
                let view_ticket = self.ticket.clone();
                let inspect = move |action| {
                    message(super::Action::Text(Action::Inspect(
                        view_ticket.clone(),
                        action,
                    )))
                };
                StackPanel::new().spacing(6.0).children((
                    review
                        .difference
                        .toggle(&self.state, !self.saving, inspect.clone(), context),
                    review.contents(
                        "The live file snapshots are identical.",
                        &self.state,
                        None,
                        inspect,
                        context,
                    ),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            save("Save full differences…", Format::TextReport),
                            save("Save reopenable comparison…", Format::Archive),
                        )),
                    self.status
                        .as_ref()
                        .map_or_else(View::empty, |status| label(status).into()),
                ))
            }
        };
        ContentDialog::new()
            .title(format!("Text comparison · {}", self.relative))
            .close_button_text("Close folder comparison")
            .is_open(true)
            .on_closed(context.callback(move |_| message(super::Action::Close)))
            .content(
                StackPanel::new().min_width(290.0).spacing(8.0).children((
                    body,
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .on_click(context.callback(move |_| {
                            message(super::Action::Verify(verify::Action::Back))
                        }))
                        .content("Back to comparison"),
                )),
            )
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn folder_change_field(&self) -> Option<SearchField> {
        let preview = self.folder_report.as_ref()?.verification.text.as_ref()?;
        preview
            .result
            .as_ref()?
            .as_ref()
            .ok()?
            .keyboard_field(&preview.state)
    }

    pub(in crate::app::file_drawer) fn folder_change_key(
        &self,
        pane: u64,
        id: u64,
        forward: bool,
    ) -> Option<FileAction> {
        let panel = self.folder_report.as_ref()?;
        let preview = panel.verification.text.as_ref()?;
        Some(FileAction::FolderReport(
            pane,
            self.generation,
            panel.serial,
            super::Action::Text(Action::Inspect(
                preview.ticket.clone(),
                comparison_view::Action::Step(id, forward),
            )),
        ))
    }

    pub(in crate::app::file_drawer) fn prepare_compared_text(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        reply: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self
            .folder_report
            .as_mut()
            .filter(|panel| panel.serial == serial)
        else {
            return;
        };
        let State::Loaded(Ok(Report::Comparison(report))) = &panel.state else {
            return;
        };
        let Some(preview) = panel.verification.text.as_mut() else {
            return;
        };
        let value = match reply {
            Ok(value) => value,
            Err(error) => {
                preview.finish(Err(error));
                preview.cancel.cancel();
                return;
            }
        };
        let remote = panel
            .window
            .as_ref()
            .map(|window| window.current.destination_label())
            .or_else(|| {
                session
                    .ssh_connection_at(self.generation)
                    .map(|connection| {
                        BookmarkPeer::from_connection(&connection).destination_label()
                    })
            });
        let reference_peer = panel
            .window
            .as_ref()
            .map(|window| window.reference.peer.destination_label());
        let remote_label = |label, root: &str, destination: Option<&str>| {
            let path = format!("{}/{}", root.trim_end_matches('/'), preview.relative);
            match destination {
                Some(peer) => format!("{label}  {peer} · {path}"),
                None => format!("{label}  {path}"),
            }
        };
        let before = match report.reference_origin {
            FolderOrigin::Windows => format!(
                "Windows reference  {}",
                Path::new(&report.reference_root)
                    .join(&preview.relative)
                    .display(),
            ),
            FolderOrigin::Remote => remote_label(
                "Live reference",
                &report.reference_root,
                reference_peer.as_deref().or(remote.as_deref()),
            ),
        };
        let after = remote_label(
            "Current remote file",
            &report.current_root,
            remote.as_deref(),
        );
        let generation = self.generation;
        let ticket = preview.ticket.clone();
        let cancel = preview.cancel.clone();
        let ready = move |result| {
            Message::Files(FileAction::FolderReport(
                pane,
                generation,
                serial,
                super::Action::Text(Action::Prepared(ticket.clone(), result)),
            ))
        };
        let rejected = ready(Err("The comparison worker is unavailable.".into()));
        context.spawn_background_with_rejection(
            move |_| {
                let prepared = (|| -> Result<Arc<Review>> {
                    ensure!(!cancel.is_cancelled(), "File text comparison stopped");
                    let ComparedFolderText { reference, current } = serde_json::from_value(value)?;
                    ComparisonArchive::new((before, reference), (after, current)).map(Review::new)
                })();
                ready(prepared.map_err(|error| format!("{error:#}")))
            },
            rejected,
        );
    }

    pub(in crate::app::file_drawer) fn compared_text_action(
        &mut self,
        pane: u64,
        serial: u64,
        action: Action,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(preview) = self
            .folder_report
            .as_mut()
            .filter(|panel| panel.serial == serial)
            .and_then(|panel| panel.verification.text.as_mut())
        else {
            return;
        };
        match action {
            Action::Prepared(ticket, result) if Arc::ptr_eq(&preview.ticket, &ticket) => {
                preview.finish(result);
            }
            Action::Inspect(ticket, action)
                if Arc::ptr_eq(&preview.ticket, &ticket) && !preview.saving =>
            {
                if let Some(Ok(review)) = &preview.result {
                    review.inspect(&mut preview.state, action);
                }
            }
            Action::Export(ticket, format)
                if Arc::ptr_eq(&preview.ticket, &ticket) && !preview.saving =>
            {
                let Some(Ok(review)) = preview.result.clone() else {
                    return;
                };
                let owner = crate::input::window().map(|window| window.0 as usize);
                preview.saving = true;
                let ignore_endings = preview.state.ignore_endings;
                preview.status = Some("Saving the comparison…".into());
                let generation = self.generation;
                let ready = move |result| {
                    Message::Files(FileAction::FolderReport(
                        pane,
                        generation,
                        serial,
                        super::Action::Text(Action::Exported(ticket.clone(), result)),
                    ))
                };
                let rejected = ready(Err("The comparison writer is unavailable.".into()));
                context.spawn_background_with_rejection(
                    move |_| {
                        let result = owner
                            .context("The window is unavailable")
                            .and_then(|owner| {
                                comparison_export::save_review(
                                    owner,
                                    format,
                                    &review.archive,
                                    ignore_endings,
                                )
                            });
                        ready(result.map_err(|error| format!("{error:#}")))
                    },
                    rejected,
                );
            }
            Action::Exported(ticket, result) if Arc::ptr_eq(&preview.ticket, &ticket) => {
                preview.saving = false;
                preview.status = match result {
                    Ok(Some(path)) => Some(format!("Saved comparison to {}", path.display())),
                    Ok(None) => None,
                    Err(error) => Some(format!("Could not save the comparison. {error}")),
                };
            }
            _ => {}
        }
    }
}
