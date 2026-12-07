use super::*;
use w11term::{
    diagnostic_text::safe_text,
    sftp::{DeploymentSettingsVerification, deployment_settings_bundle as bundle},
};

const MAX_VISIBLE_MISSING: usize = 12;
type Verification = Result<Box<DeploymentSettingsVerification>, String>;

pub enum Action {
    Verify,
    PickPackage(PackagePicker),
    PackagePicked(Result<Option<Operation>, String>),
    Finished(Arc<()>, Result<Outcome, String>),
    Cancel,
    Expand(bool),
}

pub enum PackagePicker {
    Save,
    Browse,
    Restore {
        source: PathBuf,
        reviewed: Option<bundle::ReviewedInputs>,
    },
}

pub enum Operation {
    Verify,
    Save(PathBuf),
    Restore {
        source: PathBuf,
        destination: PathBuf,
        reviewed: Option<bundle::ReviewedInputs>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Verify,
    Save,
    Restore,
}

impl Operation {
    fn kind(&self) -> Kind {
        match self {
            Self::Verify => Kind::Verify,
            Self::Save(_) => Kind::Save,
            Self::Restore { .. } => Kind::Restore,
        }
    }

    fn execute(
        self,
        settings: Option<DeploymentCheckInputs>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Outcome> {
        let (check, change) = match self {
            Self::Verify => (
                settings
                    .context("Choose deployment inputs to verify")?
                    .verify(cancel)?,
                Change::None,
            ),
            Self::Save(path) => (
                bundle::pack_inputs(
                    &settings.context("Choose deployment inputs to pack")?,
                    &path,
                    cancel,
                )?,
                Change::Saved(path),
            ),
            Self::Restore {
                source,
                destination,
                reviewed,
            } => {
                let restored = match reviewed {
                    Some(reviewed) => {
                        bundle::unpack_reviewed(&source, &destination, &reviewed, cancel)
                    }
                    None => bundle::unpack(&source, &destination, cancel),
                }?;
                (
                    restored.check,
                    Change::Restored {
                        package: source,
                        path: restored.settings,
                        settings: Box::new(restored.options.into_inputs(false)),
                    },
                )
            }
        };
        Ok(Outcome {
            check: Box::new(check),
            change,
        })
    }
}

pub struct Outcome {
    check: Box<DeploymentSettingsVerification>,
    change: Change,
}

enum Change {
    None,
    Saved(PathBuf),
    Restored {
        package: PathBuf,
        path: PathBuf,
        settings: Box<DeploymentCheckInputs>,
    },
}

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Running(Job),
    Finished {
        kind: Kind,
        result: Verification,
        expanded: bool,
    },
}

pub(super) struct Job {
    kind: Kind,
    ticket: Arc<()>,
    cancel: TransferCancel,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl State {
    pub(super) fn running(&self) -> bool {
        matches!(self, Self::Running(_))
    }

    fn start(&mut self, kind: Kind) -> (Arc<()>, TransferCancel) {
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        *self = Self::Running(Job {
            kind,
            ticket: ticket.clone(),
            cancel: cancel.clone(),
        });
        (ticket, cancel)
    }

    fn cancel(&self) {
        if let Self::Running(job) = self {
            job.cancel.cancel();
        }
    }

    pub(super) fn view(&self, id: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> View {
        match self {
            Self::Idle => View::empty(),
            Self::Running(job) => StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    text(if job.cancel.is_cancelled() {
                        "Stopping…"
                    } else {
                        match job.kind {
                            Kind::Verify => "Verifying local inputs…",
                            Kind::Save => "Saving deployment settings package…",
                            Kind::Restore => "Verifying and restoring deployment settings…",
                        }
                    }),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .is_enabled(!job.cancel.is_cancelled())
                        .on_click(ctx.callback(move |_| dispatch(id, revision, Action::Cancel)))
                        .content(if job.kind == Kind::Verify {
                            "Cancel input verification"
                        } else {
                            "Cancel package operation"
                        }),
                )),
            Self::Finished {
                kind,
                result,
                expanded,
            } => {
                let caption = match (kind, result.as_ref().map(|report| report.ready)) {
                    (Kind::Verify, Ok(true)) => "Local inputs verified",
                    (Kind::Verify, Ok(false)) => "Local inputs need attention",
                    (Kind::Verify, Err(_)) => "Could not verify local inputs",
                    (Kind::Save, Ok(true)) => "Settings package saved",
                    (Kind::Save, Ok(false)) => "Settings package saved · inputs need attention",
                    (Kind::Save, Err(_)) => "Could not save the settings package",
                    (Kind::Restore, Ok(true)) => "Settings package restored",
                    (Kind::Restore, Ok(false)) => {
                        "Settings package restored · inputs need attention"
                    }
                    (Kind::Restore, Err(_)) => "Could not restore the settings package",
                };
                let details = match result {
                    Ok(report) => verification_details(report),
                    Err(error) => text(safe_text(error)),
                };
                Expander::new()
                    .automation_name(caption)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_expanded(*expanded)
                    .on_is_expanded_changed(
                        ctx.callback(move |open| dispatch(id, revision, Action::Expand(open))),
                    )
                    .slots([
                        SlotView::new(ExpanderSlot::Header, text(caption)),
                        SlotView::new(
                            ExpanderSlot::Content,
                            ScrollViewer::new()
                                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                                .max_height(140.0)
                                .content(details),
                        ),
                    ])
            }
        }
    }
}

fn dispatch(id: TabId, revision: u64, action: Action) -> Message {
    message(id, super::Action::Preflight(revision, action))
}

fn pick_package(owner: usize, picker: PackagePicker) -> anyhow::Result<Option<Operation>> {
    let (source, reviewed) = match picker {
        PackagePicker::Save | PackagePicker::Browse => {
            let save = matches!(picker, PackagePicker::Save);
            let Some(file) = file_picker::pick(
                owner,
                file_picker::Purpose::DeploymentSettingsPackage { save },
            )?
            else {
                return Ok(None);
            };
            if save {
                return Ok(Some(Operation::Save(file.path)));
            }
            (file.path, None)
        }
        PackagePicker::Restore { source, reviewed } => (source, reviewed),
    };
    let Some(parent) = file_picker::pick(owner, file_picker::Purpose::DeploymentSettingsParent)?
    else {
        return Ok(None);
    };
    let mut name = source
        .file_stem()
        .context("Choose a named deployment settings package")?
        .to_os_string();
    name.push("-settings");
    Ok(Some(Operation::Restore {
        source,
        destination: parent.path.join(name),
        reviewed,
    }))
}

fn start_operation(
    review: &mut Review,
    id: TabId,
    revision: u64,
    operation: Operation,
    ctx: &ComponentContext<TerminalApp>,
) {
    let kind = operation.kind();
    let settings = if kind == Kind::Restore {
        None
    } else {
        let Some(settings) = review.settings() else {
            return;
        };
        Some(settings)
    };
    let (ticket, cancel) = review.preflight.start(kind);
    let finished = move |result| dispatch(id, revision, Action::Finished(ticket.clone(), result));
    let rejected = finished(Err("The local deployment worker is unavailable.".into()));
    ctx.spawn_background_with_rejection(
        move |_| {
            finished(
                operation
                    .execute(settings, &cancel)
                    .map_err(|error| format!("{error:#}")),
            )
        },
        rejected,
    );
}

fn complete_operation(
    review: &mut Review,
    ticket: &Arc<()>,
    result: Result<Outcome, String>,
) -> Option<PathBuf> {
    let State::Running(job) = &review.preflight else {
        return None;
    };
    if !Arc::ptr_eq(&job.ticket, ticket) {
        return None;
    }
    if job.cancel.is_cancelled() && result.is_err() {
        review.preflight = State::Idle;
        return None;
    }
    let kind = job.kind;
    let mut remembered = None;
    let result = result.map(|outcome| {
        match outcome.change {
            Change::None => {}
            Change::Saved(path) => {
                review.feedback = Some(format!("Saved deployment package  {}", path.display()));
                remembered = Some(path);
            }
            Change::Restored {
                package,
                path,
                settings,
            } => {
                review.apply_picked(PickedInput::Loaded(*settings));
                review.feedback = Some(format!("Restored deployment settings  {}", path.display()));
                remembered = Some(package);
            }
        }
        outcome.check
    });
    review.preflight = State::Finished {
        kind,
        expanded: kind != Kind::Verify && result.is_err(),
        result,
    };
    remembered
}

pub(in crate::app) fn verification_details(report: &DeploymentSettingsVerification) -> View {
    let baseline = &report.baseline;
    let location = match baseline.ssh_destination.as_deref() {
        Some(destination) => format!("{} · {}", safe_text(destination), safe_text(&baseline.path)),
        None => safe_text(&baseline.path),
    };
    let mut rows = vec![KeyedView::new(
        "baseline",
        text(format!("Baseline folder  {location}")),
    )];
    if let Some(earlier) = &report.earlier_comparison {
        rows.extend([
            KeyedView::new(
                "comparison",
                text(format!(
                    "Earlier baseline archive  {} · Policy criteria  {}",
                    earlier.baseline_match.label(),
                    earlier.policy_match.label()
                )),
            ),
            KeyedView::new(
                "coverage",
                text(if earlier.eligible_reports > 0 {
                    format!("Eligible earlier reports  {}", earlier.eligible_reports)
                } else {
                    "No eligible earlier reports for this folder and policy".to_owned()
                }),
            ),
        ]);
    }
    rows.extend(
        report
            .source_issues
            .iter()
            .enumerate()
            .map(|(index, issue)| {
                let label = match (issue.side, issue.field) {
                    ("reference", "path") => "Baseline folder",
                    ("reference", "ssh_destination") => "Baseline SSH destination",
                    ("current", "path") => "Remote folder",
                    _ => issue.field,
                };
                KeyedView::new(
                    format!("source-{index}"),
                    text(format!(
                        "{label}  Expected {} · Recorded {}",
                        safe_text(&issue.expected),
                        issue
                            .recorded
                            .as_deref()
                            .map_or_else(|| "Unavailable".into(), safe_text)
                    )),
                )
            }),
    );
    let missing = &report.missing_baseline_sha256;
    rows.extend(
        missing
            .iter()
            .take(MAX_VISIBLE_MISSING)
            .enumerate()
            .map(|(index, path)| {
                KeyedView::new(
                    format!("digest-{index}"),
                    text(format!("Missing baseline SHA-256  {}", safe_text(path))),
                )
            }),
    );
    if missing.len() > MAX_VISIBLE_MISSING {
        rows.push(KeyedView::new(
            "more",
            text(format!(
                "{} more missing baseline digests",
                missing.len() - MAX_VISIBLE_MISSING
            )),
        ));
    }
    StackPanel::new().spacing(4.0).keyed_children(rows)
}

impl TerminalApp {
    pub(super) fn handle_deployment_preflight(
        &mut self,
        id: TabId,
        revision: u64,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Verify => {
                let Some(review) = self.editable_deployment_review(id, revision) else {
                    return;
                };
                start_operation(review, id, revision, Operation::Verify, ctx);
            }
            Action::PickPackage(picker) => {
                let owner = self.keyboard.hwnd();
                let Some(review) = self.editable_deployment_review(id, revision) else {
                    return;
                };
                if matches!(picker, PackagePicker::Save) && !review.has_inputs() {
                    return;
                }
                let Some(owner) = owner else {
                    review.feedback = Some("The window is unavailable.".into());
                    return;
                };
                review.picking = true;
                let owner = owner.0 as usize;
                let picked = move |result| dispatch(id, revision, Action::PackagePicked(result));
                ctx.spawn_background_with_rejection(
                    move |_| {
                        picked(pick_package(owner, picker).map_err(|error| format!("{error:#}")))
                    },
                    picked(Err("The file picker is unavailable.".into())),
                );
            }
            Action::PackagePicked(result) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && review.picking
                {
                    review.picking = false;
                    match result {
                        Ok(Some(operation)) => {
                            start_operation(review, id, revision, operation, ctx)
                        }
                        Ok(None) => {}
                        Err(error) => review.feedback = Some(error),
                    }
                }
            }
            Action::Finished(ticket, result) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && let Some(path) = complete_operation(review, &ticket, result)
                {
                    self.remember_diagnostic(
                        w11term::diagnostic_history::Kind::DeploymentSettingsPackage,
                        [path],
                        ctx,
                    );
                }
            }
            Action::Cancel => {
                if let Some(review) = self.deployment_review(id, revision) {
                    review.preflight.cancel();
                }
            }
            Action::Expand(open) => {
                if let Some(review) = self.deployment_review(id, revision)
                    && let State::Finished { expanded, .. } = &mut review.preflight
                {
                    *expanded = open;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_package_waits_for_the_worker_and_ignores_an_old_result() {
        let mut review = Review::new(Vec::new());
        let (previous, cancel) = review.preflight.start(Kind::Restore);
        review.preflight.cancel();
        assert!(cancel.is_cancelled());
        assert!(review.preflight.running());
        complete_operation(&mut review, &previous, Err("cancelled".into()));
        assert!(matches!(review.preflight, State::Idle));
        let (current, _) = review.preflight.start(Kind::Verify);
        complete_operation(&mut review, &previous, Err("obsolete".into()));
        assert!(review.preflight.running());
        complete_operation(&mut review, &current, Err("current failure".into()));
        assert!(
            matches!(review.preflight, State::Finished { kind: Kind::Verify, result: Err(error), expanded: false } if error == "current failure")
        );
    }
}
