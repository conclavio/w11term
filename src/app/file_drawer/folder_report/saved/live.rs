use super::policy::Selection;
use super::*;
use w11term::{control::Registry, sftp::folder_check::SourcePolicy};

#[derive(Clone)]
pub enum Action {
    ChoosePolicy,
    PolicyLoaded(Result<Option<Arc<Selection>>, String>),
    Run,
    Finished(Result<Arc<Completed>, String>),
    Save,
    Saved(Result<Option<PathBuf>, String>),
}

pub struct Completed {
    pub(super) report: Arc<FolderComparisonReport>,
    pub(super) outcome: Arc<policy::Outcome>,
}

pub(super) struct Panel {
    target: SftpFolderSelection,
    destination: String,
    reference: Arc<FolderInventory>,
    choosing: bool,
    selected: Option<Arc<Selection>>,
    capture: Option<TransferCancel>,
    saving: bool,
    status: Option<String>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(cancel) = &self.capture {
            cancel.cancel();
        }
    }
}

fn message(ticket: u64, action: Action) -> Message {
    Message::SavedFolderComparison(super::Action::Live(ticket, action))
}

fn label(key: &'static str, text: impl Into<String>) -> KeyedView {
    KeyedView::new(
        key,
        TextBlock::new()
            .text(text.into())
            .text_wrapping(TextWrapping::Wrap),
    )
}

impl Panel {
    pub(super) fn ready(&self) -> bool {
        !self.choosing && self.capture.is_none() && !self.saving
    }

    pub(super) fn selection(&self) -> Option<&Selection> {
        self.selected.as_deref()
    }

    pub(super) fn use_selection(&mut self, selection: Arc<Selection>) {
        self.selected = Some(selection);
        self.status = None;
    }

    pub(super) fn sources(&self) -> (SourcePolicy, SourcePolicy) {
        (
            SourcePolicy {
                root: Some(self.reference.root.clone()),
                destination: self
                    .reference
                    .saved_source
                    .as_ref()
                    .and_then(|source| source.endpoint.clone()),
            },
            SourcePolicy {
                root: Some(self.target.path.clone()),
                destination: Some(self.destination.clone()),
            },
        )
    }

    pub(super) fn new(
        target: SftpFolderSelection,
        destination: String,
        reference: Arc<FolderInventory>,
    ) -> Self {
        Self {
            target,
            destination,
            reference,
            choosing: false,
            selected: None,
            capture: None,
            saving: false,
            status: None,
        }
    }

    pub(super) fn review(&self, ticket: u64, context: &ViewContext<TerminalApp>) -> View {
        let busy = self.choosing || self.capture.is_some();
        let mut rows = vec![
            label(
                "reference",
                format!("Saved baseline  {}", self.reference.root),
            ),
            label(
                "current",
                format!(
                    "Current folder  {} · {}",
                    self.destination, self.target.path
                ),
            ),
        ];
        if let Some(source) = &self.reference.saved_source {
            rows.insert(
                1,
                label(
                    "reference-source",
                    archive::provenance(self.reference.origin, source),
                ),
            );
        }
        if let Some(policy) = &self.selected {
            let criteria = &policy.criteria;
            let scope = if criteria.path_prefixes.is_empty() {
                "Whole folder".into()
            } else {
                format!("{} include prefixes", criteria.path_prefixes.len())
            };
            rows.push(label("policy", format!("Policy  {}", policy.name())));
            rows.push(label(
                "limits",
                format!(
                    "{scope} · {} exclusions · Changed path limit {} · {} required SHA-256 checks",
                    criteria.exclude_path_prefixes.len(),
                    criteria.max_changed_paths,
                    criteria.require_matching_sha256.len(),
                ),
            ));
        }
        rows.push(KeyedView::new(
            "actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .is_enabled(!busy)
                        .on_click(context.callback(move |_| message(ticket, Action::ChoosePolicy)))
                        .content("Choose policy…"),
                    super::editor::open_button(ticket, !busy, self.selected.is_some(), context),
                    Button::new()
                        .is_enabled(!busy && self.selected.is_some())
                        .on_click(context.callback(move |_| message(ticket, Action::Run)))
                        .content("Run check"),
                )),
        ));
        if self.capture.is_some() {
            rows.push(label("capture", "Reading the deployment over SFTP…"));
        }
        if let Some(status) = &self.status {
            rows.push(label("status", status));
        }
        StackPanel::new()
            .min_width(290.0)
            .spacing(8.0)
            .keyed_children(rows)
    }

    pub(super) fn export_controls(&self, ticket: u64, context: &ViewContext<TerminalApp>) -> View {
        let mut rows = vec![KeyedView::new(
            "save-evidence",
            Button::new()
                .is_enabled(!self.saving)
                .on_click(context.callback(move |_| message(ticket, Action::Save)))
                .content("Save deployment evidence…"),
        )];
        if let Some(status) = &self.status {
            rows.push(label("evidence-status", status));
        }
        StackPanel::new().spacing(5.0).keyed_children(rows)
    }

    pub(super) fn update(
        &mut self,
        ticket: u64,
        report: Option<&Arc<FolderComparisonReport>>,
        action: Action,
        registry: &Registry,
        context: &ComponentContext<TerminalApp>,
    ) -> Option<Arc<Completed>> {
        match action {
            Action::ChoosePolicy
                if !self.choosing && self.capture.is_none() && report.is_none() =>
            {
                let Some(owner) = crate::input::window().map(|window| window.0 as usize) else {
                    self.status = Some("The window is unavailable.".into());
                    return None;
                };
                self.choosing = true;
                self.status = None;
                let ready = move |result| message(ticket, Action::PolicyLoaded(result));
                context.spawn_background_with_rejection(
                    move |_| {
                        let selected =
                            file_picker::pick(owner, file_picker::Purpose::OpenFolderCheckPolicy)
                                .and_then(|file| {
                                    file.map(|file| policy::select_policy(&file.path).map(Arc::new))
                                        .transpose()
                                });
                        ready(selected.map_err(|error| format!("{error:#}")))
                    },
                    ready(Err("The policy reader is unavailable.".into())),
                );
            }
            Action::PolicyLoaded(result) if self.choosing => {
                self.choosing = false;
                match result {
                    Ok(Some(selected)) => self.selected = Some(selected),
                    Ok(None) => {}
                    Err(error) => {
                        self.selected = None;
                        self.status = Some(format!("Could not load the folder policy. {error}"));
                    }
                }
            }
            Action::Run if !self.choosing && self.capture.is_none() && report.is_none() => {
                let policy = self.selected.clone()?;
                let cancel = TransferCancel::default();
                let reference = self.reference.clone();
                let current = self.target.clone();
                let registry = registry.clone();
                self.capture = Some(cancel.clone());
                self.status = None;
                let ready = move |result| message(ticket, Action::Finished(result));
                context.spawn_background_with_rejection(
                    move |_| {
                        let result = (|| -> Result<Arc<Completed>> {
                            let runtime = tokio::runtime::Builder::new_current_thread()
                                .enable_time()
                                .build()?;
                            let mut report = runtime.block_on(registry.capture_sftp_deployment(
                                reference,
                                &policy.criteria,
                                current,
                                cancel,
                            ))?;
                            report.deployment_policy = Some(policy.as_ref().clone());
                            let outcome = policy::Outcome::evaluate(&report, policy);
                            Ok(Arc::new(Completed {
                                report: Arc::new(report),
                                outcome: Arc::new(outcome),
                            }))
                        })();
                        ready(result.map_err(|error| format!("{error:#}")))
                    },
                    ready(Err("The deployment checker is unavailable.".into())),
                );
            }
            Action::Finished(result) if self.capture.take().is_some() => match result {
                Ok(completed) => return Some(completed),
                Err(error) => {
                    self.status = Some(format!("Could not check the deployment. {error}"))
                }
            },
            Action::Save if !self.saving => {
                let report = report?.clone();
                let Some(owner) = crate::input::window().map(|window| window.0 as usize) else {
                    self.status = Some("The window is unavailable.".into());
                    return None;
                };
                self.saving = true;
                self.status = None;
                let ready = move |result| message(ticket, Action::Saved(result));
                context.spawn_background_with_rejection(
                    move |_| {
                        let saved = comparison_export::save_as(
                            owner,
                            file_picker::Purpose::FolderComparison,
                            |file| report.write(file).map_err(Into::into),
                        );
                        ready(saved.map_err(|error| format!("{error:#}")))
                    },
                    ready(Err("The evidence writer is unavailable.".into())),
                );
            }
            Action::Saved(result) if self.saving => {
                self.saving = false;
                self.status = match result {
                    Ok(Some(path)) => {
                        Some(format!("Saved deployment evidence to {}", path.display()))
                    }
                    Ok(None) => None,
                    Err(error) => Some(format!("Could not save deployment evidence. {error}")),
                };
            }
            _ => {}
        }
        None
    }
}
