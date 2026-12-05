use super::*;
use crate::app::host_groups::ReviewedRolloutGroup;

#[derive(Clone, Copy)]
pub(crate) enum ReviewAction {
    Open,
    Select(Option<TabId>),
    Refresh,
    Apply,
    Back,
}

pub(crate) struct Review {
    group: Option<TabId>,
    scope: Option<Result<ReviewedRolloutGroup, String>>,
}

impl Review {
    fn new(app: &TerminalApp, group: Option<TabId>, baseline: &Report) -> Self {
        let scope = group.map(|id| {
            app.review_rollout_group(id, baseline)
                .map_err(|error| format!("{error:#}"))
        });
        Self { group, scope }
    }

    pub(super) fn view(
        &self,
        app: &TerminalApp,
        visit: &Arc<()>,
        policy: &NamedPolicy,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let groups = app.saved_rollout_groups();
        let selected = groups.iter().position(|(id, _)| Some(*id) == self.group);
        let names = groups
            .iter()
            .map(|(_, name)| safe_text(name))
            .collect::<Vec<_>>();
        let picking = visit.clone();
        let selection_changes = self
            .scope
            .as_ref()
            .and_then(|scope| scope.as_ref().ok())
            .and_then(ReviewedRolloutGroup::selection_changes);
        let status = match &self.scope {
            Some(Ok(scope)) if selected.is_some() => {
                let count = scope.host_count();
                let confirmed = if let Some((checked, unchecked, clears_filter)) = selection_changes
                {
                    let noun = if count == 1 { "host" } else { "hosts" };
                    let mut changes = vec![format!("Select {count} setup {noun}")];
                    if checked > 0 {
                        changes.push(format!("Check {checked}"));
                    }
                    if unchecked > 0 {
                        changes.push(format!("Uncheck {unchecked}"));
                    }
                    if clears_filter {
                        changes.push("Clear roster filters".into());
                    }
                    format!("{}.", changes.join(" · "))
                } else if count == 1 {
                    "1 checked SSH address matches the setup.".into()
                } else {
                    format!("{count} checked SSH addresses match the setup.")
                };
                if scope.replacing {
                    format!("{confirmed} Applying replaces the group's current rollout baseline.")
                } else {
                    confirmed
                }
            }
            Some(Err(error)) if selected.is_some() => error.clone(),
            Some(_) => "This SSH group is no longer open.".into(),
            None => "Choose an open SSH group.".into(),
        };
        StackPanel::new().spacing(10.0).children((
            caption(&format!("Policy · {}", policy.name)),
            ComboBox::new()
                .automation_name("SSH group for rollout setup")
                .items_source(names)
                .selected_index(selected)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    message(
                        &picking,
                        ReviewAction::Select(
                            index.and_then(|index| groups.get(index).map(|(id, _)| *id)),
                        ),
                    )
                })),
            caption(&status),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .is_enabled(selected.is_some())
                        .on_click(callback(visit, ReviewAction::Refresh, ctx))
                        .content("Refresh roster review"),
                    Button::new()
                        .is_enabled(
                            selected.is_some() && self.scope.as_ref().is_some_and(Result::is_ok),
                        )
                        .on_click(callback(visit, ReviewAction::Apply, ctx))
                        .content(if selection_changes.is_some() {
                            "Match roster and apply setup"
                        } else {
                            "Apply rollout setup"
                        }),
                )),
        ))
    }
}

fn message(visit: &Arc<()>, action: ReviewAction) -> Message {
    Message::Health(super::super::Action::GroupSaved(Action::RolloutReview(
        visit.clone(),
        action,
    )))
}

pub(super) fn callback(
    visit: &Arc<()>,
    action: ReviewAction,
    ctx: &ViewContext<TerminalApp>,
) -> Callback<()> {
    let visit = visit.clone();
    ctx.callback(move |_| message(&visit, action))
}

impl TerminalApp {
    pub(super) fn review_saved_rollout(
        &mut self,
        expected: &Arc<()>,
        action: ReviewAction,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(ViewState::GroupHealth(State::Ready {
            visit,
            loaded:
                Loaded::RolloutSetup {
                    baseline,
                    policy,
                    review,
                    ..
                },
        })) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(visit, expected) {
            return;
        }
        let next = match action {
            ReviewAction::Open if review.is_none() => {
                let groups = self.saved_rollout_groups();
                let selected = self
                    .tabs
                    .active_id()
                    .filter(|active| groups.iter().any(|(id, _)| id == active))
                    .or_else(|| groups.first().map(|(id, _)| *id));
                Some(Review::new(self, selected, baseline))
            }
            ReviewAction::Select(group)
                if review.as_ref().is_some_and(|review| review.group != group) =>
            {
                Some(Review::new(self, group, baseline))
            }
            ReviewAction::Refresh if let Some(review) = review => {
                Some(Review::new(self, review.group, baseline))
            }
            ReviewAction::Apply
                if let Some(Review {
                    group,
                    scope: Some(Ok(scope)),
                }) = review =>
            {
                let group = *group;
                let scope = scope.clone();
                let baseline = baseline.clone();
                let policy = policy.clone();
                match self.apply_reviewed_rollout(&scope, baseline, policy, ctx) {
                    Ok(()) => return,
                    Err(error) => Some(Review {
                        group,
                        scope: Some(Err(format!("{error:#}"))),
                    }),
                }
            }
            ReviewAction::Back => None,
            _ => return,
        };
        if let Some(ViewState::GroupHealth(State::Ready {
            visit,
            loaded: Loaded::RolloutSetup { review, .. },
        })) = &mut self.health.saved
            && Arc::ptr_eq(visit, expected)
        {
            *review = next;
        }
    }
}
