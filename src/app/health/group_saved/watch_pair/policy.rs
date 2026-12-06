use super::*;
use crate::app::file_picker;

pub enum Action {
    Choose,
    Clear,
    Swap,
    Loaded(Arc<()>, Result<Option<Update>, String>),
}

pub enum Update {
    Policy(Arc<WatchComparison>),
    Swapped {
        original: Arc<WatchComparison>,
        policy_override: Option<Arc<WatchComparison>>,
    },
}

enum Work {
    Choose(usize),
    UseRecordedPolicies,
    Swap(Option<Arc<WatchComparison>>),
}

#[derive(Default)]
pub(super) struct State {
    pub(super) override_comparison: Option<Arc<WatchComparison>>,
    pub(super) waiting: Option<Arc<()>>,
    error: Option<String>,
}

impl State {
    pub(super) fn buttons(
        &self,
        visit: &Arc<()>,
        enabled: bool,
        has_shared_policy: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let choose = visit.clone();
        let clear = visit.clone();
        let swap = visit.clone();
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((
                super::super::super::saved::comparison_button(
                    "Swap Before and After watches",
                    "\u{e8ab}",
                    enabled,
                    ctx.callback(move |_| message(&swap, Action::Swap)),
                ),
                super::super::super::saved::comparison_button(
                    "Choose shared policy…",
                    "\u{e713}",
                    enabled,
                    ctx.callback(move |_| message(&choose, Action::Choose)),
                ),
                if has_shared_policy {
                    super::super::super::saved::comparison_button(
                        "Use recorded policies",
                        "\u{e72c}",
                        enabled,
                        ctx.callback(move |_| message(&clear, Action::Clear)),
                    )
                } else {
                    View::empty()
                },
            ))
    }

    pub(super) fn status(&self) -> View {
        if self.waiting.is_some() {
            caption("Updating the watch comparison…").into()
        } else {
            self.error
                .as_deref()
                .map_or_else(View::empty, |error| caption(&safe_text(error)).into())
        }
    }
}

impl WatchPair {
    pub(in crate::app::health::group_saved) fn update_comparison(
        &mut self,
        action: Action,
        visit: &Arc<()>,
        owner: Option<usize>,
        export_idle: bool,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let idle = export_idle && self.inspection.can_open() && self.policy.waiting.is_none();
        let updated = match action {
            Action::Choose if idle => {
                let Some(owner) = owner else { return };
                self.begin_update(Work::Choose(owner), visit, ctx);
                return;
            }
            Action::Clear if idle && self.active_comparison().shared_policy().is_some() => {
                if self.comparison.shared_policy().is_some() {
                    self.begin_update(Work::UseRecordedPolicies, visit, ctx);
                    return;
                }
                self.policy.error = None;
                None
            }
            Action::Swap if idle => {
                self.begin_update(
                    Work::Swap(self.policy.override_comparison.clone()),
                    visit,
                    ctx,
                );
                return;
            }
            Action::Loaded(ticket, result)
                if self
                    .policy
                    .waiting
                    .as_ref()
                    .is_some_and(|waiting| Arc::ptr_eq(waiting, &ticket)) =>
            {
                self.policy.waiting = None;
                match result {
                    Ok(Some(Update::Policy(updated))) => Some(updated),
                    Ok(Some(Update::Swapped {
                        original,
                        policy_override,
                    })) => {
                        self.comparison = original;
                        policy_override
                    }
                    Ok(None) => return,
                    Err(error) => {
                        self.policy.error = Some(error);
                        return;
                    }
                }
            }
            _ => return,
        };
        self.policy.override_comparison = updated;
        self.refresh_rows();
    }

    fn begin_update(&mut self, work: Work, visit: &Arc<()>, ctx: &ComponentContext<TerminalApp>) {
        let ticket = Arc::new(());
        self.policy.waiting = Some(ticket.clone());
        self.policy.error = None;
        let source = Arc::clone(&self.comparison);
        let visit = visit.clone();
        let rejected = message(
            &visit,
            Action::Loaded(
                ticket.clone(),
                Err("The watch comparison worker is unavailable".into()),
            ),
        );
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let updated = match work {
                        Work::Choose(owner) => {
                            let Some(selected) = file_picker::pick(
                                owner,
                                file_picker::Purpose::OpenSshGroupHealthPolicy,
                            )?
                            else {
                                return Ok(None);
                            };
                            if scope.is_cancelled() {
                                return Ok(None);
                            }
                            let comparison = source.recheck(NamedPolicy::load(&selected.path)?)?;
                            Update::Policy(Arc::new(comparison))
                        }
                        Work::UseRecordedPolicies => {
                            Update::Policy(Arc::new(source.use_recorded_policies()?))
                        }
                        Work::Swap(policy_override) => {
                            let original = Arc::new(source.swapped()?);
                            let policy_override = policy_override
                                .map(|comparison| comparison.swapped().map(Arc::new))
                                .transpose()?;
                            Update::Swapped {
                                original,
                                policy_override,
                            }
                        }
                    };
                    Ok(Some(updated))
                };
                let result =
                    load().map_err(|error| format!("Could not update the comparison. {error:#}"));
                message(&visit, Action::Loaded(ticket, result))
            },
            rejected,
        );
    }
}

fn message(visit: &Arc<()>, action: Action) -> Message {
    Message::Health(super::super::super::Action::GroupSaved(
        GroupAction::WatchComparisonUpdate(visit.clone(), action),
    ))
}
