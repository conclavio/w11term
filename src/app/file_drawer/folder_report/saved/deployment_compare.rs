use super::{Action as SavedAction, Panel as SavedPanel, *};
use std::{num::NonZeroU64, path::PathBuf};
use w11term::{
    diagnostic_history::Kind,
    diagnostic_text::safe_text,
    sftp::{
        TransferCancel,
        deployment_evidence::compare::{
            Observation, OpenedComparison, Run, Side, archive, status_label,
        },
    },
};

#[derive(Clone)]
pub enum Action {
    Picked(u64, Result<Option<Input>, String>),
    Loaded(u64, Input, Result<Arc<CapturedComparison>, String>),
    ChangesOnly(u64, bool),
    Report(u64, Side, NonZeroU64),
    Back(u64),
    Save(u64, Export),
    Saved(u64, Result<Option<PathBuf>, String>),
}

#[derive(Clone)]
pub enum Input {
    Pair([PathBuf; 2]),
    Bundle(PathBuf),
}

const BEFORE_ZIP: &str = "Save before evidence ZIP…";
const AFTER_ZIP: &str = "Save after evidence ZIP…";

#[derive(Clone, Copy)]
pub enum Export {
    Bundle,
    Zip(Side),
}

impl Export {
    fn label(self) -> &'static str {
        match self {
            Self::Bundle => "comparison bundle",
            Self::Zip(_) => "evidence ZIP",
        }
    }

    fn purpose(self) -> file_picker::Purpose {
        match self {
            Self::Bundle => file_picker::Purpose::DeploymentComparisonBundle { save: true },
            Self::Zip(_) => file_picker::Purpose::SaveDeploymentEvidence,
        }
    }
}

struct Saving {
    export: Export,
    cancel: TransferCancel,
}

enum State {
    Picking,
    Verifying(TransferCancel),
    Ready(Arc<CapturedComparison>),
    Failed(String),
}

pub(super) struct Panel {
    state: State,
    changes_only: bool,
    offer: analysis::Offer,
    pub(super) report_open: bool,
    saving: Option<Saving>,
    feedback: Option<String>,
}

pub struct CapturedComparison {
    pub opened: OpenedComparison,
    names: [String; 2],
}

impl CapturedComparison {
    pub(in crate::app) fn new(
        opened: OpenedComparison,
        before: &Path,
        after: Option<&Path>,
    ) -> Self {
        let label = |path: &Path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        };
        Self {
            opened,
            names: [
                label(before),
                after.map_or_else(|| "Current roster check".into(), label),
            ],
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let State::Verifying(cancel) = &self.state {
            cancel.cancel();
        }
        if let Some(saving) = &self.saving {
            saving.cancel.cancel();
        }
    }
}

impl Panel {
    pub(super) fn can_leave_report(&self) -> bool {
        self.report_open && self.saving.is_none()
    }

    pub(super) fn choose_analysis(
        &mut self,
        revision: &Arc<()>,
        choice: ReviewChoice,
        current: Option<openrouter_assistance::QuoteTarget>,
        available: bool,
    ) -> Option<(Option<openrouter_assistance::QuoteTarget>, String)> {
        let State::Ready(source) = &self.state else {
            return None;
        };
        if self.report_open || self.saving.is_some() {
            return None;
        }
        self.offer.choose(revision, choice, current, available, || {
            Some(deployment_review::comparison(
                &source.opened.comparison,
                self.changes_only,
            ))
        })
    }

    pub(super) fn view(&self, ticket: u64, context: &ViewContext<TerminalApp>) -> Option<View> {
        let source = match &self.state {
            State::Picking => return None,
            State::Verifying(_) => return Some(text("Verifying both deployment archives…")),
            State::Ready(source) => source,
            State::Failed(error) => {
                return Some(text(format!(
                    "Could not compare deployments. {}",
                    safe_text(error)
                )));
            }
        };
        let comparison = &source.opened.comparison;
        let mut rows = Vec::new();
        for (index, row) in comparison.rows.iter().enumerate() {
            if !deployment_review::visible(row.change, self.changes_only) {
                continue;
            }
            rows.push(KeyedView::new(
                format!("target-{index}"),
                StackPanel::new().spacing(4.0).children((
                    text(format!(
                        "{} · {}",
                        row.change.label(),
                        safe_text(&row.ssh_destination)
                    )),
                    text(format!("Target {} · {}", index + 1, safe_text(&row.path))),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::STAR])
                        .column_spacing(12.0)
                        .children((
                            observations(Side::Before, &row.before, ticket, context),
                            observations(Side::After, &row.after, ticket, context),
                        )),
                )),
            ));
        }
        let mut number = comparison.rows.len();
        for (side, observations) in [
            (Side::Before, &comparison.unidentified.before),
            (Side::After, &comparison.unidentified.after),
        ] {
            for observation in observations {
                let pane = observation.pane;
                number += 1;
                rows.push(KeyedView::new(
                    format!("{}-unidentified-{pane}", side.label()),
                    StackPanel::new().spacing(4.0).children((
                        text(format!(
                            "{} pane {pane} · Destination unavailable",
                            side.label()
                        )),
                        text(format!(
                            "Target {number} · {}",
                            safe_text(&observation.path)
                        )),
                        observation_view(side, observation, ticket, context),
                    )),
                ));
            }
        }
        if rows.is_empty() {
            rows.push(KeyedView::new("empty", text("No changed results")));
        }
        let can_export = self.saving.is_none();
        let summarize =
            |side, name: &str, run: &Run| run_summary(side, name, run, ticket, can_export, context);
        let analyze = if can_export {
            self.offer.actions(
                "Analyze comparison…",
                move |revision, choice| {
                    Message::SavedFolderComparison(SavedAction::Analyze(ticket, revision, choice))
                },
                context,
            )
        } else {
            View::empty()
        };
        Some(
            StackPanel::new().min_width(360.0).spacing(9.0).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::STAR])
                    .column_spacing(12.0)
                    .children((
                        summarize(Side::Before, &source.names[0], &comparison.before),
                        summarize(Side::After, &source.names[1], &comparison.after),
                    )),
                text(format!(
                    "Baseline archive  {} · Policy criteria  {}",
                    comparison.baseline_match.label(),
                    comparison.policy_match.label(),
                )),
                text(comparison.regression_gate.to_string()),
                StackPanel::new()
                    .orientation(if self.offer.has_feedback() {
                        Orientation::Vertical
                    } else {
                        Orientation::Horizontal
                    })
                    .spacing(8.0)
                    .children((
                        CheckBox::new()
                            .automation_name("Changes only")
                            .is_checked(self.changes_only)
                            .on_is_checked_changed(context.callback(move |checked| {
                                message(Action::ChangesOnly(ticket, checked))
                            }))
                            .content("Changes only"),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .is_enabled(can_export)
                            .on_click(
                                context.callback(move |_| {
                                    message(Action::Save(ticket, Export::Bundle))
                                }),
                            )
                            .content("Save comparison bundle…"),
                        analyze,
                    )),
                if let Some(saving) = &self.saving {
                    text(format!("Saving {}…", saving.export.label()))
                } else {
                    self.feedback.as_deref().map_or_else(View::empty, text)
                },
                ScrollViewer::new()
                    .max_height(330.0)
                    .content(StackPanel::new().spacing(12.0).keyed_children(rows)),
            )),
        )
    }
}

fn message(action: Action) -> Message {
    Message::SavedFolderComparison(SavedAction::Compare(action))
}

fn text(value: impl Into<String>) -> View {
    TextBlock::new()
        .text(value.into())
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

fn column(side: Side) -> i32 {
    i32::from(side == Side::After)
}

fn run_summary(
    side: Side,
    filename: &str,
    run: &Run,
    ticket: u64,
    can_export: bool,
    context: &ViewContext<TerminalApp>,
) -> View {
    let save_label = match side {
        Side::Before => BEFORE_ZIP,
        Side::After => AFTER_ZIP,
    };
    StackPanel::new()
        .grid_column(column(side))
        .spacing(3.0)
        .children((
            text(format!("{} · {}", side.label(), safe_text(filename))),
            text(format!(
                "{} · {}",
                status_label(Some(run.status)),
                safe_text(&run.policy)
            )),
            bundle::local_time(run.completed_unix_seconds).map_or_else(View::empty, text),
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name(save_label)
                .is_enabled(can_export)
                .on_click(
                    context.callback(move |_| message(Action::Save(ticket, Export::Zip(side)))),
                )
                .content("Save ZIP…"),
        ))
}

fn observations(
    side: Side,
    observations: &[Observation],
    ticket: u64,
    context: &ViewContext<TerminalApp>,
) -> View {
    let rows = std::iter::once(KeyedView::new("side", text(side.label()))).chain(
        observations.iter().map(|observation| {
            KeyedView::new(
                observation.pane.to_string(),
                observation_view(side, observation, ticket, context),
            )
        }),
    );
    StackPanel::new()
        .grid_column(column(side))
        .spacing(3.0)
        .children((
            StackPanel::new().spacing(3.0).keyed_children(rows),
            if observations.is_empty() {
                text("No result")
            } else {
                View::empty()
            },
        ))
}

fn observation_view(
    side: Side,
    observation: &Observation,
    ticket: u64,
    context: &ViewContext<TerminalApp>,
) -> View {
    let pane = observation.pane;
    let status = status_label(observation.status);
    let detail = observation.changed_path_count.map_or_else(
        || format!("Pane {pane} · {status}"),
        |count| format!("Pane {pane} · {status} · Changed paths  {count}"),
    );
    StackPanel::new().spacing(2.0).children((
        text(detail),
        observation
            .error
            .as_deref()
            .map_or_else(View::empty, |error| text(safe_text(error))),
        if observation.report_verified {
            Button::new()
                .style(ButtonStyle::Subtle)
                .automation_name(format!(
                    "Open {} deployment report for pane {pane}",
                    side.label().to_ascii_lowercase(),
                ))
                .on_click(context.callback(move |_| message(Action::Report(ticket, side, pane))))
                .content("Open report")
        } else {
            View::empty()
        },
    ))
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
            .content("Back to deployment comparison"),
        body,
    ))
}

fn pick_pair(owner: usize) -> Result<Option<[PathBuf; 2]>> {
    let pick = |after| {
        file_picker::pick(
            owner,
            file_picker::Purpose::OpenDeploymentComparison { after },
        )
    };
    let Some(before) = pick(false)? else {
        return Ok(None);
    };
    Ok(pick(true)?.map(|after| [before.path, after.path]))
}

fn pick_input(owner: usize, bundle: bool) -> Result<Option<Input>> {
    if bundle {
        file_picker::pick(
            owner,
            file_picker::Purpose::DeploymentComparisonBundle { save: false },
        )
        .map(|picked| picked.map(|file| Input::Bundle(file.path)))
    } else {
        pick_pair(owner).map(|picked| picked.map(Input::Pair))
    }
}

fn open_input(input: &Input, cancel: &TransferCancel) -> Result<CapturedComparison> {
    match input {
        Input::Pair([before, after]) => OpenedComparison::open(before, after, cancel)
            .map(|opened| CapturedComparison::new(opened, before, Some(after))),
        Input::Bundle(path) => {
            archive::open(path, cancel).map(|(opened, names)| CapturedComparison { opened, names })
        }
    }
}

impl TerminalApp {
    fn show_deployment_comparison(
        &mut self,
        state: State,
        context: &ComponentContext<Self>,
    ) -> Option<u64> {
        if !self.can_open_window_dialog() {
            return None;
        }
        let mut panel = SavedPanel::new(context);
        let ticket = panel.ticket;
        panel.deployment_comparison = Some(Panel {
            state,
            changes_only: true,
            offer: analysis::Offer::default(),
            report_open: false,
            saving: None,
            feedback: None,
        });
        self.saved_folder_comparison = Some(panel);
        self.keyboard.set_modal(true);
        Some(ticket)
    }

    pub(in crate::app) fn open_captured_deployment_comparison(
        &mut self,
        source: Arc<CapturedComparison>,
        context: &ComponentContext<Self>,
    ) {
        self.show_deployment_comparison(State::Ready(source), context);
    }

    pub(in crate::app) fn open_deployment_comparison_input(
        &mut self,
        input: Input,
        context: &ComponentContext<Self>,
    ) -> bool {
        let Some(ticket) = self.show_deployment_comparison(State::Picking, context) else {
            return false;
        };
        self.deployment_comparison_action(Action::Picked(ticket, Ok(Some(input))), context);
        true
    }

    pub(super) fn open_deployment_comparison(
        &mut self,
        bundle: bool,
        context: &ComponentContext<Self>,
    ) {
        let Some(ticket) = self.show_deployment_comparison(State::Picking, context) else {
            return;
        };
        let owner = crate::input::window().map(|window| window.0 as usize);
        let ready = move |result| message(Action::Picked(ticket, result));
        context.spawn_background_with_rejection(
            move |_| {
                ready(
                    owner
                        .context("The window is unavailable")
                        .and_then(|owner| pick_input(owner, bundle))
                        .map_err(|error| format!("{error:#}")),
                )
            },
            ready(Err("The evidence picker is unavailable.".into())),
        );
    }

    pub(super) fn deployment_comparison_action(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        let ticket = match &action {
            Action::Picked(ticket, _)
            | Action::Loaded(ticket, _, _)
            | Action::ChangesOnly(ticket, _)
            | Action::Report(ticket, _, _)
            | Action::Back(ticket)
            | Action::Save(ticket, _)
            | Action::Saved(ticket, _) => *ticket,
        };
        let export_result = matches!(action, Action::Saved(..));
        let Some(panel) = self.saved_folder_comparison.as_mut().filter(|panel| {
            if export_result {
                panel.close_ticket == ticket
            } else {
                panel.ticket == ticket
            }
        }) else {
            return;
        };
        let Some(comparison) = &mut panel.deployment_comparison else {
            return;
        };
        match action {
            Action::Picked(_, result) if matches!(comparison.state, State::Picking) => match result
            {
                Ok(Some(input)) => {
                    let cancel = TransferCancel::default();
                    comparison.state = State::Verifying(cancel.clone());
                    panel.diagnostic_ticket = Some(Arc::new(()));
                    let opened_input = input.clone();
                    let ready =
                        move |result| message(Action::Loaded(ticket, opened_input.clone(), result));
                    let rejected =
                        ready(Err("The deployment archive reader is unavailable.".into()));
                    context.spawn_background_with_rejection(
                        move |_| {
                            ready(
                                open_input(&input, &cancel)
                                    .map(Arc::new)
                                    .map_err(|error| format!("{error:#}")),
                            )
                        },
                        rejected,
                    );
                }
                Ok(None) => self.close_saved_folder_comparison(context),
                Err(error) => comparison.state = State::Failed(error),
            },
            Action::Loaded(_, input, result) if matches!(comparison.state, State::Verifying(_)) => {
                if let Some(ticket) = panel.diagnostic_ticket.take() {
                    self.diagnostic_control
                        .finish(&ticket, &result.as_ref().map(Some).map_err(Clone::clone));
                }
                let verified = result.is_ok();
                comparison.state = match result {
                    Ok(source) => State::Ready(source),
                    Err(error) => State::Failed(error),
                };
                if verified {
                    match input {
                        Input::Bundle(path) => self.remember_diagnostic(
                            Kind::DeploymentComparisonBundle,
                            [path],
                            context,
                        ),
                        Input::Pair(paths) => {
                            self.remember_diagnostic_comparison(
                                Kind::DeploymentEvidence,
                                paths.each_ref().map(|path| vec![path.clone()]),
                                context,
                            );
                            for path in paths {
                                self.remember_diagnostic(Kind::DeploymentEvidence, [path], context);
                            }
                        }
                    }
                }
            }
            Action::ChangesOnly(_, checked)
                if !comparison.report_open && checked != comparison.changes_only =>
            {
                comparison.changes_only = checked;
                comparison.offer.reset();
            }
            Action::Save(_, export) if !comparison.report_open && comparison.saving.is_none() => {
                let State::Ready(source) = &comparison.state else {
                    return;
                };
                let source = source.clone();
                let Some(owner) = crate::input::window() else {
                    comparison.feedback = Some("The window is unavailable.".into());
                    return;
                };
                comparison.offer.reset();
                let owner = owner.0 as usize;
                let cancel = TransferCancel::default();
                comparison.saving = Some(Saving {
                    export,
                    cancel: cancel.clone(),
                });
                comparison.feedback = None;
                let close_ticket = panel.close_ticket;
                let ready = move |result| message(Action::Saved(close_ticket, result));
                context.spawn_background_with_rejection(
                    move |_| {
                        let result = (|| -> Result<Option<PathBuf>> {
                            let Some(file) = file_picker::pick(owner, export.purpose())? else {
                                return Ok(None);
                            };
                            match export {
                                Export::Bundle => archive::save(
                                    &source.opened,
                                    source.names.each_ref().map(String::as_str),
                                    &file.path,
                                    &cancel,
                                ),
                                Export::Zip(side) => {
                                    archive::save_run(&source.opened, side, &file.path, &cancel)
                                }
                            }?;
                            Ok(Some(file.path))
                        })();
                        ready(result.map_err(|error| format!("{error:#}")))
                    },
                    ready(Err("The deployment evidence writer is unavailable.".into())),
                );
            }
            Action::Saved(_, result) => {
                let Some(saving) = comparison.saving.take() else {
                    return;
                };
                let label = saving.export.label();
                let saved_path = result.as_ref().ok().and_then(Option::as_ref).cloned();
                comparison.feedback = match result {
                    Ok(None) => None,
                    Ok(Some(path)) => Some(format!("Saved {label}  {}", path.display())),
                    Err(error) => {
                        Some(format!("Could not save the {label}. {}", safe_text(&error)))
                    }
                };
                if let Some(path) = saved_path {
                    let kind = match saving.export {
                        Export::Bundle => Kind::DeploymentComparisonBundle,
                        Export::Zip(_) => Kind::DeploymentEvidence,
                    };
                    self.remember_diagnostic(kind, [path], context);
                }
            }
            Action::Report(_, side, pane) if !comparison.report_open => {
                let State::Ready(source) = &comparison.state else {
                    return;
                };
                let source = source.clone();
                comparison.offer.reset();
                comparison.report_open = true;
                panel.open_captured_report(move || source.opened.report(side, pane), context);
            }
            Action::Back(_)
                if comparison.report_open
                    && panel.editor.as_ref().is_none_or(|editor| !editor.saving()) =>
            {
                comparison.report_open = false;
                panel.reset_report();
            }
            _ => {}
        }
    }
}
