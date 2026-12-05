use super::*;
use crate::app::host_groups::ReviewedRolloutGroup;

mod launch;

#[derive(Clone)]
pub(crate) enum ReviewAction {
    Open,
    Select(Option<TabId>),
    Refresh,
    Apply,
    ReviewProfiles,
    Profiles(launch::Action),
    Back,
}

pub(crate) enum Review {
    Existing(Box<GroupReview>),
    NewGroup(Box<launch::Review>),
}

impl Review {
    pub(super) fn view(
        &self,
        app: &TerminalApp,
        visit: &Arc<()>,
        policy: &NamedPolicy,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        match self {
            Self::Existing(review) => review.view(app, visit, policy, ctx),
            Self::NewGroup(review) => review.view(visit, policy, ctx),
        }
    }
}

pub(crate) struct GroupReview {
    group: Option<TabId>,
    scope: Option<Result<ReviewedRolloutGroup, String>>,
}

impl GroupReview {
    fn new(app: &TerminalApp, group: Option<TabId>, baseline: &Report) -> Self {
        let scope = group.map(|id| {
            app.review_rollout_group(id, baseline)
                .map_err(|error| format!("{error:#}"))
        });
        Self { group, scope }
    }

    fn view(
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
    ctx.callback(move |_| message(&visit, action.clone()))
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
                Some(Review::Existing(Box::new(GroupReview::new(
                    self, selected, baseline,
                ))))
            }
            ReviewAction::Select(group) if matches!(review, Some(Review::Existing(current)) if current.group != group) => {
                Some(Review::Existing(Box::new(GroupReview::new(
                    self, group, baseline,
                ))))
            }
            ReviewAction::Refresh if let Some(Review::Existing(review)) = review => Some(
                Review::Existing(Box::new(GroupReview::new(self, review.group, baseline))),
            ),
            ReviewAction::Apply
                if let Some(Review::Existing(review)) = review
                    && let GroupReview {
                        group,
                        scope: Some(Ok(scope)),
                    } = review.as_ref() =>
            {
                let group = *group;
                let scope = scope.clone();
                let baseline = baseline.clone();
                let policy = policy.clone();
                match self.apply_reviewed_rollout(&scope, baseline, policy, ctx) {
                    Ok(()) => return,
                    Err(error) => Some(Review::Existing(Box::new(GroupReview {
                        group,
                        scope: Some(Err(format!("{error:#}"))),
                    }))),
                }
            }
            ReviewAction::ReviewProfiles if review.is_none() => Some(Review::NewGroup(Box::new(
                launch::Review::new(self, baseline),
            ))),
            ReviewAction::Profiles(launch::Action::Refresh)
                if matches!(review, Some(Review::NewGroup(_))) =>
            {
                Some(Review::NewGroup(Box::new(launch::Review::new(
                    self, baseline,
                ))))
            }
            ReviewAction::Profiles(launch::Action::Select(revision, row, choice)) => {
                if let Some(review) = self.rollout_profile_review(expected) {
                    review.select(&revision, row, choice);
                }
                return;
            }
            ReviewAction::Profiles(launch::Action::Open(revision))
                if let Some(Review::NewGroup(review)) = review
                    && let Some(members) = review.members(&revision, self, baseline) =>
            {
                let baseline = baseline.clone();
                let policy = policy.clone();
                if let Err(error) = members.and_then(|members| {
                    self.open_rollout_profile_group(baseline, policy, members, ctx)
                }) && let Some(review) = self.rollout_profile_review(expected)
                {
                    review.fail(error);
                }
                return;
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

    fn rollout_profile_review(&mut self, expected: &Arc<()>) -> Option<&mut launch::Review> {
        let Some(ViewState::GroupHealth(State::Ready {
            visit,
            loaded:
                Loaded::RolloutSetup {
                    review: Some(Review::NewGroup(review)),
                    ..
                },
        })) = &mut self.health.saved
        else {
            return None;
        };
        Arc::ptr_eq(visit, expected).then_some(review)
    }
}
