use super::*;
use crate::app::file_picker;

pub enum Action {
    Choose,
    Clear,
    Loaded(Arc<()>, Result<Option<Arc<WatchComparison>>, String>),
}

#[derive(Default)]
pub(super) struct State {
    pub(super) checked: Option<Arc<WatchComparison>>,
    pub(super) waiting: Option<Arc<()>>,
    pub(super) revision: u64,
    error: Option<String>,
}

impl State {
    pub(super) fn buttons(
        &self,
        visit: &Arc<()>,
        enabled: bool,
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
                if self.checked.is_some() {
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
            caption("Checking both watches with the selected policy…").into()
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
        let checked = match action {
            Action::Choose if idle => {
                let Some(owner) = owner else { return };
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
                            let policy = NamedPolicy::load(&selected.path)?;
                            Ok(Some(Arc::new(source.recheck(policy)?)))
                        };
                        let result = if scope.is_cancelled() {
                            Ok(None)
                        } else {
                            load()
                                .map_err(|error| format!("Could not check both watches. {error:#}"))
                        };
                        message(&visit, Action::Loaded(ticket, result))
                    },
                    rejected,
                );
                return;
            }
            Action::Clear if idle => {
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
                    Ok(Some(checked)) => Some(checked),
                    Ok(None) => return,
                    Err(error) => {
                        self.policy.error = Some(error);
                        return;
                    }
                }
            }
            _ => return,
        };
        self.policy.checked = checked;
        self.policy.revision = self.policy.revision.wrapping_add(1);
        self.refresh_rows();
    }
}

fn message(visit: &Arc<()>, action: Action) -> Message {
    Message::Health(super::super::super::Action::GroupSaved(
        GroupAction::WatchSharedPolicy(visit.clone(), action),
    ))
}
