use super::*;
use crate::app::file_picker;

pub enum Action {
    Choose,
    Clear,
    Loaded(Arc<()>, Result<Option<Arc<WatchComparison>>, String>),
}

enum Work {
    Choose(usize),
    UseRecordedPolicies,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) override_comparison: Option<Arc<WatchComparison>>,
    pub(super) waiting: Option<Arc<()>>,
    pub(super) revision: u64,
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
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((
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
    pub(in crate::app::health::group_saved) fn change_policy(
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
                self.begin_policy_change(Work::Choose(owner), visit, ctx);
                return;
            }
            Action::Clear if idle && self.active_comparison().shared_policy().is_some() => {
                if self.comparison.shared_policy().is_some() {
                    self.begin_policy_change(Work::UseRecordedPolicies, visit, ctx);
                    return;
                }
                self.policy.error = None;
                None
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
                    Ok(Some(updated)) => Some(updated),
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
        self.policy.revision = self.policy.revision.wrapping_add(1);
        self.refresh_rows();
    }

    fn begin_policy_change(
        &mut self,
        work: Work,
        visit: &Arc<()>,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let ticket = Arc::new(());
        self.policy.waiting = Some(ticket.clone());
        self.policy.error = None;
        let source = Arc::clone(&self.comparison);
        let visit = visit.clone();
        let rejected = message(
            &visit,
            Action::Loaded(
                ticket.clone(),
                Err("The shared policy worker is unavailable".into()),
            ),
        );
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let comparison = match work {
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
                            source.recheck(NamedPolicy::load(&selected.path)?)?
                        }
                        Work::UseRecordedPolicies => source.use_recorded_policies()?,
                    };
                    Ok(Some(Arc::new(comparison)))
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
        GroupAction::WatchSharedPolicy(visit.clone(), action),
    ))
}
