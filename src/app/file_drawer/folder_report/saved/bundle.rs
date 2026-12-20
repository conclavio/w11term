use super::{Action as SavedAction, Panel as SavedPanel, *};
use std::{num::NonZeroU64, path::PathBuf};
use w11term::{
    diagnostic_text::safe_text,
    sftp::{
        TransferCancel,
        deployment_evidence::{DeploymentEvidence, OpenedDeploymentEvidence},
        folder_check::Status,
    },
};

#[derive(Clone)]
pub enum Action {
    Picked(u64, Result<Option<PathBuf>, String>),
    Opened(u64, PathBuf, Result<Arc<OpenedDeploymentEvidence>, String>),
    Report(u64, NonZeroU64),
    Back(u64),
}

enum State {
    Picking,
    Verifying(TransferCancel),
    Open(Arc<OpenedDeploymentEvidence>),
    Failed(String),
}

pub(super) struct Panel {
    state: State,
    offer: analysis::Offer,
    pub(super) report_open: bool,
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let State::Verifying(cancel) = &self.state {
            cancel.cancel();
        }
    }
}

impl Panel {
    pub(super) fn choose_analysis(
        &mut self,
        revision: &Arc<()>,
        choice: ReviewChoice,
        current: Option<openrouter_assistance::QuoteTarget>,
        available: bool,
    ) -> Option<(Option<openrouter_assistance::QuoteTarget>, String)> {
        let State::Open(bundle) = &self.state else {
            return None;
        };
        if self.report_open {
            return None;
        }
        self.offer.choose(revision, choice, current, available, || {
            Some(deployment_review::evidence(bundle.evidence()))
        })
    }

    pub(super) fn summary(&self, ticket: u64, context: &ViewContext<TerminalApp>) -> Option<View> {
        match &self.state {
            State::Picking => None,
            State::Verifying(_) => Some(text("Verifying deployment evidence…")),
            State::Open(bundle) => Some(summary(bundle.evidence(), &self.offer, ticket, context)),
            State::Failed(error) => Some(text(format!(
                "Could not open deployment evidence. {}",
                safe_text(error)
            ))),
        }
    }
}

fn message(action: Action) -> Message {
    Message::SavedFolderComparison(SavedAction::Bundle(action))
}

fn text(value: impl Into<String>) -> View {
    TextBlock::new()
        .text(value.into())
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

fn outcome(status: Status) -> &'static str {
    match status {
        Status::Passed => "Passed",
        Status::Exceeded => "Policy exceeded",
        Status::Inconclusive => "Inconclusive",
    }
}

fn summary(
    evidence: &DeploymentEvidence,
    offer: &analysis::Offer,
    ticket: u64,
    context: &ViewContext<TerminalApp>,
) -> View {
    let rows = evidence.targets.iter().enumerate().map(|(index, target)| {
        let pane = target.pane;
        let label = target
            .check
            .as_ref()
            .map_or("Could not check", |check| outcome(check.status));
        let address = target.ssh_destination.as_deref().map_or_else(
            || safe_text(&target.path),
            |address| format!("{} · {}", safe_text(address), safe_text(&target.path)),
        );
        KeyedView::new(
            pane.to_string(),
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    StackPanel::new().spacing(3.0).children((
                        text(format!("Pane {pane} · {label}")),
                        text(format!("Target {} · {address}", index + 1)),
                        target.check.as_ref().map_or_else(View::empty, |check| {
                            text(format!("Changed paths  {}", check.changed_path_count))
                        }),
                        target
                            .error
                            .as_deref()
                            .map_or_else(View::empty, |error| text(safe_text(error))),
                    )),
                    if target.has_report() {
                        Button::new()
                            .grid_column(1)
                            .style(ButtonStyle::Subtle)
                            .automation_name(format!("Open deployment report for pane {pane}"))
                            .on_click(
                                context.callback(move |_| message(Action::Report(ticket, pane))),
                            )
                            .content("Open report")
                    } else {
                        View::empty()
                    },
                )),
        )
    });
    let time = local_time(evidence.completed_unix_seconds);
    let reference = evidence.reference.ssh_destination.as_deref().map_or_else(
        || safe_text(&evidence.reference.path),
        |address| {
            format!(
                "{} · {}",
                safe_text(address),
                safe_text(&evidence.reference.path)
            )
        },
    );
    StackPanel::new().min_width(330.0).spacing(8.0).children((
        text(format!(
            "{} · {}",
            outcome(evidence.status),
            safe_text(&evidence.policy)
        )),
        evidence
            .roster
            .as_deref()
            .map_or_else(View::empty, |roster| text(safe_text(roster))),
        text(format!("Baseline  {reference}")),
        time.map_or_else(View::empty, |time| text(format!("Completed  {time}"))),
        offer.actions(
            "Analyze deployment…",
            move |revision, choice| {
                Message::SavedFolderComparison(SavedAction::Analyze(ticket, revision, choice))
            },
            context,
        ),
        ScrollViewer::new()
            .max_height(330.0)
            .content(StackPanel::new().spacing(10.0).keyed_children(rows)),
    ))
}

pub(super) fn local_time(unix_seconds: u64) -> Option<String> {
    let seconds = i64::try_from(unix_seconds).ok()?;
    Some(
        chrono::DateTime::from_timestamp(seconds, 0)?
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S %:z")
            .to_string(),
    )
}

pub(super) fn with_back(
    ticket: u64,
    enabled: bool,
    body: View,
    context: &ViewContext<TerminalApp>,
) -> View {
    StackPanel::new().spacing(8.0).children((
        Button::new()
            .is_enabled(enabled)
            .on_click(context.callback(move |_| message(Action::Back(ticket))))
            .content("Back to deployment evidence"),
        body,
    ))
}

impl TerminalApp {
    fn begin_deployment_bundle(&mut self, context: &ComponentContext<Self>) -> Option<u64> {
        if !self.can_open_window_dialog() {
            return None;
        }
        let mut panel = SavedPanel::new(context);
        let ticket = panel.ticket;
        panel.bundle = Some(Panel {
            state: State::Picking,
            offer: analysis::Offer::default(),
            report_open: false,
        });
        self.saved_folder_comparison = Some(panel);
        self.keyboard.set_modal(true);
        Some(ticket)
    }

    pub(in crate::app) fn open_deployment_bundle_from_path(
        &mut self,
        path: PathBuf,
        context: &ComponentContext<Self>,
    ) -> bool {
        let Some(ticket) = self.begin_deployment_bundle(context) else {
            return false;
        };
        self.deployment_bundle_action(Action::Picked(ticket, Ok(Some(path))), context);
        true
    }

    pub(super) fn open_deployment_bundle(&mut self, context: &ComponentContext<Self>) {
        let Some(ticket) = self.begin_deployment_bundle(context) else {
            return;
        };
        let owner = crate::input::window().map(|window| window.0 as usize);
        let ready = move |result| message(Action::Picked(ticket, result));
        context.spawn_background_with_rejection(
            move |_| {
                let result = owner
                    .context("The window is unavailable")
                    .and_then(|owner| {
                        file_picker::pick(owner, file_picker::Purpose::OpenDeploymentEvidence)
                            .map(|picked| picked.map(|file| file.path))
                    });
                ready(result.map_err(|error| format!("{error:#}")))
            },
            ready(Err("The evidence picker is unavailable.".into())),
        );
    }

    pub(super) fn deployment_bundle_action(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        let ticket = match &action {
            Action::Picked(ticket, _)
            | Action::Opened(ticket, _, _)
            | Action::Report(ticket, _)
            | Action::Back(ticket) => *ticket,
        };
        let Some(panel) = self
            .saved_folder_comparison
            .as_mut()
            .filter(|panel| panel.ticket == ticket)
        else {
            return;
        };
        let Some(bundle) = &mut panel.bundle else {
            return;
        };
        match action {
            Action::Picked(_, result) if matches!(bundle.state, State::Picking) => match result {
                Ok(Some(path)) => {
                    let cancel = TransferCancel::default();
                    bundle.state = State::Verifying(cancel.clone());
                    panel.diagnostic_ticket = Some(Arc::new(()));
                    let opened_path = path.clone();
                    let ready =
                        move |result| message(Action::Opened(ticket, opened_path.clone(), result));
                    let rejected = ready(Err("The evidence reader is unavailable.".into()));
                    context.spawn_background_with_rejection(
                        move |_| {
                            ready(
                                OpenedDeploymentEvidence::open(&path, &cancel)
                                    .map(Arc::new)
                                    .map_err(|error| format!("{error:#}")),
                            )
                        },
                        rejected,
                    );
                }
                Ok(None) => self.close_saved_folder_comparison(context),
                Err(error) => bundle.state = State::Failed(error),
            },
            Action::Opened(_, path, result) if matches!(bundle.state, State::Verifying(_)) => {
                if let Some(ticket) = panel.diagnostic_ticket.take() {
                    self.diagnostic_control
                        .finish(&ticket, &result.as_ref().map(Some).map_err(Clone::clone));
                }
                let verified = result.is_ok();
                bundle.state = match result {
                    Ok(opened) => State::Open(opened),
                    Err(error) => State::Failed(error),
                };
                if verified {
                    self.remember_diagnostic(
                        w11term::diagnostic_history::Kind::DeploymentEvidence,
                        [path],
                        context,
                    );
                }
            }
            Action::Report(_, pane) if !bundle.report_open => {
                let State::Open(opened) = &bundle.state else {
                    return;
                };
                if !opened
                    .evidence()
                    .targets
                    .iter()
                    .any(|target| target.pane == pane && target.has_report())
                {
                    return;
                }
                let opened = opened.clone();
                bundle.offer.reset();
                bundle.report_open = true;
                panel.open_captured_report(move || opened.report(pane), context);
            }
            Action::Back(_)
                if bundle.report_open
                    && panel.editor.as_ref().is_none_or(|editor| !editor.saving()) =>
            {
                bundle.report_open = false;
                panel.reset_report();
            }
            _ => {}
        }
    }
}
