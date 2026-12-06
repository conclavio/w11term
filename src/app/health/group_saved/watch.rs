use super::{Action, Verdict, WatchDocument, *};
use anyhow::{Context, ensure};
use w11term::ssh::health::group::watch::evidence::comparison::HostRound;

pub(super) mod history;
mod journal;
mod policy;
mod repeat;
pub use history::Action as HistoryAction;
pub use journal::{
    ComparisonAction as JournalComparisonAction, PaneRequest as JournalPaneRequest,
    Request as JournalRequest,
};
pub use policy::Action as PolicyAction;
pub use repeat::Action as RepeatAction;

#[derive(Clone, Copy)]
pub(crate) struct RoundFocus {
    pub round_index: usize,
    pub host_index: Option<usize>,
}

impl From<HostRound> for RoundFocus {
    fn from(target: HostRound) -> Self {
        Self {
            round_index: target.round_index,
            host_index: Some(target.host_index),
        }
    }
}

pub struct Watch {
    document: Arc<WatchDocument>,
    selected: Option<(usize, Verdict)>,
    journal_window: JournalWindow,
    journal_pane: Option<Connection>,
    journal_comparison: journal::ComparisonDraft,
    setup_issue: Option<String>,
    history: Option<history::Selection>,
    repeat_review: Option<Result<repeat::Review, String>>,
    policy_review: Option<policy::Review>,
    comparison_repeat: Option<repeat::ComparisonPolicy>,
}

impl Watch {
    pub(super) fn new(document: Arc<WatchDocument>) -> Self {
        let evidence = document.evidence();
        let selected = evidence.rounds.last().map(|report| {
            (
                evidence.rounds.len() - 1,
                Verdict::from_shared(Arc::clone(report)),
            )
        });
        Self {
            document,
            selected,
            journal_window: JournalWindow::default(),
            journal_pane: None,
            journal_comparison: journal::ComparisonDraft::default(),
            setup_issue: None,
            history: None,
            repeat_review: None,
            policy_review: None,
            comparison_repeat: None,
        }
    }

    pub(super) fn for_comparison_repeat(
        document: Arc<WatchDocument>,
        shared_policy: Option<NamedPolicy>,
    ) -> Self {
        let mut watch = Self::new(document);
        watch.comparison_repeat = Some(shared_policy.map_or(
            repeat::ComparisonPolicy::Recorded,
            repeat::ComparisonPolicy::Shared,
        ));
        watch
    }

    pub(super) fn opens_repeat_review(&self) -> bool {
        self.comparison_repeat.is_some()
    }

    pub(super) fn at_round(
        document: Arc<WatchDocument>,
        target: RoundFocus,
    ) -> anyhow::Result<Self> {
        let report = document
            .evidence()
            .rounds
            .get(target.round_index)
            .context("The original watch is missing the requested round")?;
        let mut verdict = Verdict::from_shared(Arc::clone(report));
        if let Some(host) = target.host_index {
            ensure!(
                host < report.hosts().len(),
                "The original watch round is missing the requested host"
            );
            verdict.show_host_first(host);
        }
        Ok(Self {
            document,
            selected: Some((target.round_index, verdict)),
            journal_window: JournalWindow::default(),
            journal_pane: None,
            journal_comparison: journal::ComparisonDraft::default(),
            setup_issue: None,
            history: None,
            repeat_review: None,
            policy_review: None,
            comparison_repeat: None,
        })
    }

    pub(super) fn apply_comparison_policy(
        &mut self,
        policy: NamedPolicy,
        target: Option<RoundFocus>,
    ) -> anyhow::Result<()> {
        self.policy_review = Some(policy::Review::for_comparison(
            &self.document,
            policy,
            target,
        )?);
        Ok(())
    }

    pub(super) fn select(&mut self, index: usize) {
        if self.policy_review.is_none()
            && self
                .selected
                .as_ref()
                .is_none_or(|(selected, _)| *selected != index)
            && let Some(round) = self.document.evidence().rounds.get(index)
        {
            self.selected = Some((index, Verdict::from_shared(Arc::clone(round))));
            self.journal_comparison.clear_services();
        }
    }

    pub(super) fn select_journal_window(&mut self, window: JournalWindow) {
        if self.journal_window != window {
            self.journal_window = window;
            self.journal_comparison.clear_services();
        }
    }

    pub(super) fn filter(&mut self, index: usize) {
        if let Some(review) = &mut self.policy_review {
            review.filter(index);
        } else if let Some((_, verdict)) = &mut self.selected {
            verdict.filter(index);
        }
    }

    pub(super) fn setup_export(&self) -> Option<(Arc<Report>, NamedPolicy)> {
        let evidence = self.document.evidence();
        Some((
            Arc::clone(evidence.baseline_report()?),
            evidence.rollout_policy(),
        ))
    }

    pub(super) fn prepare_setup_review(&mut self) -> Option<(Arc<Report>, NamedPolicy)> {
        let (baseline, policy) = self.setup_export()?;
        match baseline.rollout_addresses().and_then(|_| policy.validate()) {
            Ok(policy) => {
                self.setup_issue = None;
                self.journal_comparison.cancel_service_scan();
                Some((baseline, policy))
            }
            Err(error) => {
                self.setup_issue = Some(format!("Could not review rollout setup. {error:#}"));
                None
            }
        }
    }

    fn setup_actions(
        &self,
        source: &str,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let policy_visit = visit.clone();
        let check_policy = Button::new()
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(export_idle)
            .on_click(ctx.callback(move |_| policy::message(&policy_visit, PolicyAction::Open)))
            .content("Check with another policy…");
        if self.document.evidence().baseline_report().is_none() {
            return check_policy;
        }
        let review = visit.clone();
        let export = visit.clone();
        let label = source.to_owned();
        let repeat = visit.clone();
        StackPanel::new().spacing(6.0).children((
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .is_enabled(export_idle)
                        .on_click(ctx.callback(move |_| {
                            Message::Health(super::super::Action::GroupSaved(
                                Action::WatchSetupReview(review.clone(), label.clone()),
                            ))
                        }))
                        .content("Review rollout setup…"),
                    Button::new()
                        .is_enabled(export_idle)
                        .on_click(ctx.callback(move |_| {
                            Message::Health(super::super::Action::GroupSaved(
                                Action::WatchSetupExport(export.clone()),
                            ))
                        }))
                        .content("Save rollout setup…"),
                )),
            if let Some(Ok(review)) = &self.repeat_review {
                review.view(visit, export_idle, ctx)
            } else {
                StackPanel::new().spacing(6.0).children((
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            Button::new()
                                .is_enabled(export_idle)
                                .on_click(ctx.callback(move |_| {
                                    repeat::message(&repeat, RepeatAction::Open)
                                }))
                                .content("Repeat watch…"),
                            check_policy,
                        )),
                    self.repeat_review
                        .as_ref()
                        .and_then(|review| review.as_ref().err())
                        .map_or_else(View::empty, |error| caption(&safe_text(error)).into()),
                ))
            },
        ))
    }

    pub(super) fn view(
        &self,
        source: &str,
        visit: &Arc<()>,
        export_idle: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let evidence = self.document.evidence();
        if let Some(history) = self.history_view(visit, ctx) {
            return history;
        }
        if self.opens_repeat_review() {
            let review = match &self.repeat_review {
                Some(Ok(review)) => StackPanel::new().spacing(6.0).children((
                    caption(&format!("Policy · {}", safe_text(&review.policy().name))),
                    caption(&format!("Limits · {}", review.policy().limits_caption())),
                    caption(&format!(
                        "{} rounds · {} s between rounds · {} s round timeout",
                        evidence.summary.samples_requested,
                        evidence.summary.interval_seconds,
                        evidence.summary.timeout_seconds
                    )),
                    review.view(visit, export_idle, ctx),
                )),
                Some(Err(error)) => caption(&safe_text(error)).into(),
                None => View::empty(),
            };
            return StackPanel::new().spacing(8.0).children((
                TextBlock::new()
                    .text("Review repeated watch")
                    .font_size(24.0),
                caption(&safe_text(source)),
                review,
            ));
        }
        if let Some(recheck) = &self.policy_review {
            if let Some(Ok(repeat)) = &self.repeat_review {
                return StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .text("Repeat with revised policy")
                        .font_size(24.0),
                    caption(&safe_text(source)),
                    caption(&format!("Policy · {}", safe_text(&repeat.policy().name))),
                    caption(&format!("Limits · {}", repeat.policy().limits_caption())),
                    repeat.view(visit, export_idle, ctx),
                ));
            }
            return recheck.view(
                source,
                visit,
                export_idle,
                evidence.baseline_report().is_some(),
                self.journal_actions(visit, app, export_idle, ctx),
                ctx,
            );
        }
        let summary = &evidence.summary;
        let state = summary.status.label();
        let round = match &self.selected {
            None => StackPanel::new().spacing(8.0).children((
                caption(&summary.baseline_caption()),
                caption(&format!("Limits · {}", summary.limits_caption())),
                caption("No completed rounds"),
            )),
            Some((index, verdict)) => {
                let expected = visit.clone();
                StackPanel::new().spacing(8.0).children((
                    ComboBox::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name("Saved Health watch round")
                        .items_source(evidence.rounds.iter().enumerate().map(|(index, round)| {
                            format!("Round {} · {}", index + 1, round.outcome.label())
                        }))
                        .selected_index(Some(*index))
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                Message::Health(super::super::Action::GroupSaved(
                                    Action::WatchRound(expected.clone(), index),
                                ))
                            })
                        })),
                    self.journal_actions(visit, app, export_idle, ctx),
                    verdict.watch_view(visit, ctx),
                ))
            }
        };
        StackPanel::new().spacing(8.0).children((
            caption(&safe_text(source)),
            caption(&safe_text(&summary.group)),
            caption(&format!("Policy · {}", safe_text(&summary.policy))),
            caption(&format!(
                "{state} · {} of {} rounds · {}",
                evidence.rounds.len(),
                summary.samples_requested,
                summary.outcome.label()
            )),
            caption(&format!("Saved · {}", summary.captured_caption())),
            caption(&format!(
                "{} s between rounds · {} s round timeout",
                summary.interval_seconds, summary.timeout_seconds
            )),
            summary
                .error
                .as_ref()
                .map_or_else(View::empty, |error| caption(&safe_text(error)).into()),
            self.setup_actions(source, visit, export_idle, ctx),
            self.setup_issue
                .as_ref()
                .map_or_else(View::empty, |error| caption(&safe_text(error)).into()),
            round,
        ))
    }
}
