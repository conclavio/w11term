use super::{Action as SavedAction, *};
use crate::app::{
    file_picker,
    health::group_comparison::{Draft, Field},
};
use std::io;
use w11term::ssh::health::group::comparison::SavedCheck;

pub enum Action {
    Open,
    Back,
    Edit(Field, String),
    Load,
    Check,
    ChangeLimits,
    Round(usize),
    Export,
    Finished(Arc<()>, Result<Option<WorkResult>, String>),
}

pub enum WorkResult {
    Loaded(NamedPolicy),
    Checked(Results),
}

pub(super) struct Review {
    recorded_label: String,
    loaded_policy: NamedPolicy,
    draft: Draft,
    working: Option<(Arc<()>, &'static str)>,
    error: Option<String>,
    result: Option<Results>,
}

pub struct Results {
    policy: NamedPolicy,
    caption: String,
    rounds: Vec<Arc<SavedCheck>>,
    selected: Option<(usize, Verdict)>,
}

enum Work {
    Load(usize),
    Check(Arc<WatchDocument>, NamedPolicy),
}

impl Work {
    fn label(&self) -> &'static str {
        match self {
            Self::Load(_) => "Opening Health policy…",
            Self::Check(..) => "Checking recorded rounds…",
        }
    }

    fn run(self) -> anyhow::Result<Option<WorkResult>> {
        match self {
            Self::Load(owner) => {
                let Some(selected) =
                    file_picker::pick(owner, file_picker::Purpose::OpenSshGroupHealthPolicy)?
                else {
                    return Ok(None);
                };
                Ok(Some(WorkResult::Loaded(NamedPolicy::load(&selected.path)?)))
            }
            Self::Check(document, policy) => Ok(Some(WorkResult::Checked(Results::check(
                &document, policy, None,
            )?))),
        }
    }
}

impl Results {
    fn check(
        document: &WatchDocument,
        policy: NamedPolicy,
        target: Option<RoundFocus>,
    ) -> anyhow::Result<Self> {
        let review = document.evidence().check_policy(policy.clone())?;
        let first_breach = review.first_breach_round().map(|round| round - 1);
        let caption = review.caption();
        let rounds: Vec<_> = review.into_rounds().map(Arc::new).collect();
        let mut results = Self {
            policy,
            caption,
            rounds,
            selected: None,
        };
        if let Some(index) = target
            .map(|location| location.round_index)
            .or(first_breach)
            .or_else(|| results.rounds.len().checked_sub(1))
        {
            results.select(index);
        }
        if let Some(host) = target.and_then(|location| location.host_index)
            && let Some((_, verdict)) = &mut results.selected
        {
            verdict.show_host_first(host);
        }
        Ok(results)
    }

    fn select(&mut self, index: usize) {
        if self.selected.as_ref().is_none_or(|(old, _)| *old != index)
            && let Some(report) = self.rounds.get(index)
        {
            self.selected = Some((index, Verdict::from_shared(Arc::clone(report))));
        }
    }
}

impl Review {
    pub(super) fn selected_verdict(&self) -> Option<(usize, &Verdict)> {
        self.result
            .as_ref()?
            .selected
            .as_ref()
            .map(|(round, verdict)| (*round, verdict))
    }

    pub(super) fn history_rounds(&self) -> Option<(&str, &[Arc<SavedCheck>])> {
        let result = self.result.as_ref()?;
        Some((&result.policy.name, &result.rounds))
    }

    pub(super) fn inspect_history_round(&mut self, round: usize, host: usize) {
        if let Some(result) = &mut self.result {
            result.select(round);
            if let Some((_, verdict)) = &mut result.selected {
                verdict.filter(0);
                verdict.show_host_first(host);
            }
        }
    }

    fn new(policy: NamedPolicy) -> Self {
        Self {
            recorded_label: policy.name.clone(),
            draft: Draft::new(policy.limits),
            loaded_policy: policy,
            working: None,
            error: None,
            result: None,
        }
    }

    pub(super) fn for_comparison(
        document: &WatchDocument,
        policy: NamedPolicy,
        target: Option<RoundFocus>,
    ) -> anyhow::Result<Self> {
        let mut state = Self::new(policy.clone());
        state.recorded_label = document.evidence().summary.policy.clone();
        state.result = Some(Results::check(document, policy, target)?);
        Ok(state)
    }

    pub(super) fn filter(&mut self, index: usize) {
        if let Some(result) = &mut self.result
            && let Some((_, verdict)) = &mut result.selected
        {
            verdict.filter(index);
        }
    }

    pub(super) fn checked_policy(&self) -> Option<&NamedPolicy> {
        self.result.as_ref().map(|result| &result.policy)
    }

    pub(super) fn set_repeat_error(&mut self, error: String) {
        self.error = Some(error);
    }

    fn candidate(&self) -> anyhow::Result<NamedPolicy> {
        let limits = self.draft.limits()?;
        let name = if self.loaded_policy.limits == limits {
            self.loaded_policy.name.clone()
        } else {
            "Edited limits".into()
        };
        Ok(NamedPolicy { name, limits })
    }

    fn finish(&mut self, ticket: &Arc<()>, result: Result<Option<WorkResult>, String>) {
        if !self
            .working
            .as_ref()
            .is_some_and(|(active, _)| Arc::ptr_eq(active, ticket))
        {
            return;
        }
        self.working = None;
        match result {
            Ok(Some(WorkResult::Loaded(policy))) => {
                self.draft = Draft::new(policy.limits);
                self.loaded_policy = policy;
            }
            Ok(Some(WorkResult::Checked(result))) => self.result = Some(result),
            Ok(None) => {}
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn view(
        &self,
        source: &str,
        visit: &Arc<()>,
        export_idle: bool,
        can_repeat: bool,
        journal: View,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let click = |action: fn() -> Action| {
            let visit = visit.clone();
            ctx.callback(move |_| message(&visit, action()))
        };
        let back = Button::new()
            .is_enabled(export_idle)
            .on_click(click(|| Action::Back))
            .content("Back to saved watch");
        let body = if let Some(result) = &self.result {
            let expected = visit.clone();
            let repeat_visit = visit.clone();
            let rounds = result
                .selected
                .as_ref()
                .map_or_else(View::empty, |(index, verdict)| {
                    StackPanel::new().spacing(8.0).children((
                        ComboBox::new()
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .automation_name("Rechecked Health watch round")
                            .items_source(result.rounds.iter().enumerate().map(
                                |(index, report)| {
                                    format!("Round {} · {}", index + 1, report.outcome.label())
                                },
                            ))
                            .selected_index(Some(*index))
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index.map_or(Message::ControlIdle, |index| {
                                    message(&expected, Action::Round(index))
                                })
                            })),
                        journal,
                        verdict.watch_view(visit, ctx),
                    ))
                });
            View::fragment((
                caption(&format!(
                    "Checked policy · {}",
                    safe_text(&result.policy.name)
                )),
                caption(&result.caption),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        back,
                        Button::new()
                            .is_enabled(export_idle)
                            .on_click(click(|| Action::ChangeLimits))
                            .content("Change limits"),
                        Button::new()
                            .is_enabled(export_idle)
                            .on_click(click(|| Action::Export))
                            .content("Save recheck report…"),
                    )),
                if can_repeat {
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .is_enabled(export_idle)
                        .on_click(ctx.callback(move |_| {
                            repeat::message(&repeat_visit, repeat::Action::OpenWithCheckedPolicy)
                        }))
                        .content("Repeat with this policy…")
                } else {
                    View::empty()
                },
                self.error
                    .as_ref()
                    .map_or_else(View::empty, |error| caption(&safe_text(error)).into()),
                rounds,
            ))
        } else {
            let busy = !export_idle || self.working.is_some();
            let expected = visit.clone();
            View::fragment((
                caption(&format!(
                    "Limits from · {}",
                    safe_text(&self.loaded_policy.name)
                )),
                caption("Leave a limit blank to skip that metric."),
                StackPanel::new()
                    .spacing(8.0)
                    .max_width(520.0)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .children((self.draft.fields(
                        busy,
                        move |field, value| message(&expected, Action::Edit(field, value)),
                        ctx,
                    ),)),
                self.working
                    .as_ref()
                    .map_or_else(View::empty, |(_, label)| caption(label).into()),
                self.error
                    .as_ref()
                    .map_or_else(View::empty, |error| caption(&safe_text(error)).into()),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        back,
                        Button::new()
                            .is_enabled(!busy)
                            .on_click(click(|| Action::Load))
                            .content("Open policy…"),
                        Button::new()
                            .is_enabled(!busy)
                            .on_click(click(|| Action::Check))
                            .content("Check recorded rounds"),
                    )),
            ))
        };
        StackPanel::new().spacing(8.0).children((
            TextBlock::new()
                .text("Check saved watch policy")
                .font_size(24.0),
            caption(&safe_text(source)),
            caption(&format!(
                "Recorded policy · {}",
                safe_text(&self.recorded_label)
            )),
            body,
        ))
    }
}

pub(super) fn message(visit: &Arc<()>, action: Action) -> Message {
    Message::Health(super::super::super::Action::GroupSaved(
        SavedAction::WatchPolicy(visit.clone(), action),
    ))
}

impl TerminalApp {
    pub(in crate::app::health::group_saved) fn review_saved_watch_policy(
        &mut self,
        visit: &Arc<()>,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let owner = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize);
        let export_idle = self.export.pending.is_none();
        let Some(watch) = self.saved_watch_mut(visit) else {
            return;
        };
        if matches!(watch.repeat_review, Some(Ok(_))) {
            return;
        }
        match action {
            Action::Open if export_idle && watch.policy_review.is_none() => {
                watch.journal_comparison.cancel_service_scan();
                watch.policy_review = Some(Review::new(watch.document.evidence().rollout_policy()));
                return;
            }
            Action::Back if export_idle => {
                watch.journal_comparison.cancel_service_scan();
                watch.policy_review = None;
                return;
            }
            _ => {}
        }
        let Some(review) = &mut watch.policy_review else {
            return;
        };
        let idle = export_idle && review.working.is_none();
        let work = match action {
            Action::Finished(ticket, result) => {
                review.finish(&ticket, result);
                return;
            }
            Action::Edit(field, value) if idle && review.result.is_none() => {
                review.draft.change(field, value);
                review.error = None;
                return;
            }
            Action::ChangeLimits if idle => {
                watch.journal_comparison.cancel_service_scan();
                review.result = None;
                review.error = None;
                return;
            }
            Action::Round(index) => {
                if let Some(result) = &mut review.result
                    && result
                        .selected
                        .as_ref()
                        .is_none_or(|(old, _)| *old != index)
                {
                    result.select(index);
                    watch.journal_comparison.clear_services();
                }
                return;
            }
            Action::Export if idle => {
                if let Some(result) = &review.result {
                    let document = Arc::clone(&watch.document);
                    let policy = result.policy.clone();
                    self.begin_text_export(
                        text_export::Subject::SshGroupHealthWatchPolicyCheck,
                        move |file| {
                            document
                                .evidence()
                                .check_policy(policy)
                                .map_err(|error| io::Error::other(format!("{error:#}")))?
                                .write(file)
                        },
                        ctx,
                    );
                }
                return;
            }
            Action::Load if idle && review.result.is_none() => {
                let Some(owner) = owner else { return };
                Work::Load(owner)
            }
            Action::Check if idle && review.result.is_none() => match review.candidate() {
                Ok(policy) => Work::Check(Arc::clone(&watch.document), policy),
                Err(error) => {
                    review.error = Some(format!("{error:#}"));
                    return;
                }
            },
            _ => return,
        };
        let ticket = Arc::new(());
        review.working = Some((ticket.clone(), work.label()));
        review.error = None;
        let visit = visit.clone();
        let rejected = message(
            &visit,
            Action::Finished(
                ticket.clone(),
                Err("Health policy worker unavailable".into()),
            ),
        );
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    work.run().map_err(|error| format!("{error:#}"))
                };
                message(&visit, Action::Finished(ticket, result))
            },
            rejected,
        );
    }
}
