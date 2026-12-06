use super::{Action as SavedAction, *};
use crate::app::health::group_comparison::ArchivedWatchRepeat;
use crate::app::host_groups::ReviewedRolloutGroup;

#[derive(Clone)]
pub enum Action {
    Open,
    OpenWithCheckedPolicy,
    OpenFromComparison,
    Select(Option<TabId>),
    Refresh,
    Start(Arc<()>),
    ReviewProfiles,
    Profiles(launch::Action),
    BackToGroups,
    Close,
}

pub(super) enum ComparisonPolicy {
    Recorded,
    Shared(NamedPolicy),
}

pub(super) struct Review {
    repeat: ArchivedWatchRepeat,
    groups: Vec<(TabId, String)>,
    group: Option<TabId>,
    roster: Option<Result<ReviewedRolloutGroup, String>>,
    revision: Arc<()>,
    profiles: Option<launch::Review>,
}

impl Review {
    fn new(repeat: ArchivedWatchRepeat, app: &TerminalApp) -> Self {
        let groups = app.saved_rollout_groups();
        let group = app
            .tabs
            .active_id()
            .filter(|id| groups.iter().any(|(group, _)| group == id))
            .or_else(|| groups.first().map(|(id, _)| *id));
        let mut review = Self {
            repeat,
            groups,
            group,
            roster: None,
            revision: Arc::new(()),
            profiles: None,
        };
        review.select(group, app);
        review
    }

    fn select(&mut self, group: Option<TabId>, app: &TerminalApp) {
        self.group = group;
        self.revision = Arc::new(());
        self.roster = group.map(|id| {
            app.review_saved_health_roster(id, &self.repeat.plan.roster)
                .map_err(|error| format!("{error:#}"))
        });
    }

    pub(super) fn policy(&self) -> &NamedPolicy {
        &self.repeat.plan.policy
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let click = |action: Action| {
            let visit = visit.clone();
            ctx.callback(move |_| message(&visit, action.clone()))
        };
        if let Some(profiles) = &self.profiles {
            let visit = visit.clone();
            return StackPanel::new().spacing(6.0).children((
                profiles.view(
                    &self.repeat.plan.policy,
                    export_idle,
                    move |action| message(&visit, Action::Profiles(action)),
                    ctx,
                ),
                Button::new()
                    .on_click(click(Action::BackToGroups))
                    .content("Back to repeat review"),
            ));
        }
        let selected = self
            .groups
            .iter()
            .position(|(id, _)| Some(*id) == self.group);
        let changes = self
            .roster
            .as_ref()
            .and_then(|result| result.as_ref().ok()?.selection_caption("watch"));
        let needs_match = changes.is_some();
        let status = match &self.roster {
            Some(Ok(scope)) => changes.unwrap_or_else(|| match scope.host_count() {
                1 => "1 checked SSH address matches the archived watch.".into(),
                count => format!("{count} checked SSH addresses match the archived watch."),
            }),
            Some(Err(error)) => error.clone(),
            None if self.groups.is_empty() => {
                "Choose local profiles to open the archived watch group.".into()
            }
            None => "Choose an open SSH group.".into(),
        };
        let groups = self.groups.clone();
        let selection = visit.clone();
        StackPanel::new().spacing(6.0).children((
            ComboBox::new()
                .automation_name("SSH group for repeated watch")
                .items_source(self.groups.iter().map(|(_, title)| safe_text(title)))
                .selected_index(selected)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    message(
                        &selection,
                        Action::Select(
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
                        .is_enabled(export_idle && self.roster.as_ref().is_some_and(Result::is_ok))
                        .on_click(click(Action::Start(self.revision.clone())))
                        .content(if needs_match {
                            "Match roster and repeat"
                        } else {
                            "Start repeated watch"
                        }),
                    Button::new()
                        .is_enabled(export_idle)
                        .on_click(click(Action::ReviewProfiles))
                        .content("Open new watch group…"),
                )),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .on_click(click(Action::Refresh))
                        .content("Refresh watch review"),
                    Button::new()
                        .on_click(click(Action::Close))
                        .content("Close watch review"),
                )),
        ))
    }
}

pub(super) fn message(visit: &Arc<()>, action: Action) -> Message {
    Message::Health(super::super::super::Action::GroupSaved(
        SavedAction::WatchRepeat(visit.clone(), action),
    ))
}

impl TerminalApp {
    pub(in crate::app::health::group_saved) fn review_archived_watch(
        &mut self,
        visit: &Arc<()>,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let export_idle = self.export.pending.is_none();
        let Some(watch) = self.saved_watch_mut(visit) else {
            return;
        };
        if matches!(action, Action::Close) && watch.opens_repeat_review() {
            self.group_saved_action(
                SavedAction::WatchInspect(super::super::WatchInspect::Back(visit.clone())),
                ctx,
            );
            return;
        }
        let next = match action {
            Action::Open | Action::OpenWithCheckedPolicy | Action::OpenFromComparison
                if (export_idle || matches!(action, Action::OpenFromComparison))
                    && !matches!(watch.repeat_review, Some(Ok(_))) =>
            {
                let revised = matches!(action, Action::OpenWithCheckedPolicy);
                let from_comparison = matches!(action, Action::OpenFromComparison);
                let (policy, keep_shared_policy) = if from_comparison {
                    match &watch.comparison_repeat {
                        Some(ComparisonPolicy::Recorded) => (None, false),
                        Some(ComparisonPolicy::Shared(policy)) => (Some(policy.clone()), true),
                        None => return,
                    }
                } else {
                    match (&watch.policy_review, revised) {
                        (Some(review), true) => {
                            let Some(policy) = review.checked_policy() else {
                                return;
                            };
                            (Some(policy.clone()), false)
                        }
                        (None, false) => (None, false),
                        _ => return,
                    }
                };
                let original = Arc::clone(&watch.document);
                watch.journal_comparison.cancel_service_scan();
                match ArchivedWatchRepeat::from_document(original, policy, keep_shared_policy) {
                    Ok(repeat) => Some(Ok(Review::new(repeat, self))),
                    Err(error) if revised => {
                        if let Some(review) = &mut watch.policy_review {
                            review.set_repeat_error(format!(
                                "Could not prepare the repeat. {error:#}"
                            ));
                        }
                        return;
                    }
                    Err(error) => Some(Err(format!("{error:#}"))),
                }
            }
            Action::Close => None,
            action => {
                let Some(Ok(mut review)) = watch.repeat_review.take() else {
                    return;
                };
                match action {
                    Action::Select(group) if review.profiles.is_none() && review.group != group => {
                        review.select(group, self)
                    }
                    Action::Refresh if review.profiles.is_none() => {
                        review.groups = self.saved_rollout_groups();
                        let group = review
                            .group
                            .filter(|id| review.groups.iter().any(|(group, _)| group == id));
                        review.select(group, self);
                    }
                    Action::Start(revision)
                        if Arc::ptr_eq(&review.revision, &revision)
                            && review.profiles.is_none()
                            && self.export.pending.is_none() =>
                    {
                        if let Some(Ok(roster)) = &review.roster {
                            match self.repeat_group_health_watch(roster, review.repeat.clone(), ctx)
                            {
                                Ok(()) => return,
                                Err(error) => review.roster = Some(Err(format!("{error:#}"))),
                            }
                        }
                    }
                    Action::ReviewProfiles | Action::Profiles(launch::Action::Refresh) => {
                        review.profiles = Some(launch::Review::new(
                            self,
                            launch::Source::Watch(&review.repeat.plan.roster),
                        ));
                    }
                    Action::Profiles(launch::Action::Select(revision, row, choice)) => {
                        if let Some(profiles) = &mut review.profiles {
                            profiles.select(&revision, row, choice);
                        }
                    }
                    Action::Profiles(launch::Action::Open(revision))
                        if self.export.pending.is_none() =>
                    {
                        if let Some(profiles) = &mut review.profiles
                            && let Some(members) = profiles.members(
                                &revision,
                                self,
                                launch::Source::Watch(&review.repeat.plan.roster),
                            )
                        {
                            match members.and_then(|members| {
                                self.open_group_for_repeated_watch(
                                    review.repeat.clone(),
                                    members,
                                    ctx,
                                )
                            }) {
                                Ok(()) => return,
                                Err(error) => profiles.fail(error),
                            }
                        }
                    }
                    Action::BackToGroups => review.profiles = None,
                    _ => {}
                }
                Some(Ok(review))
            }
        };
        if let Some(watch) = self.saved_watch_mut(visit) {
            watch.repeat_review = next;
        }
    }
}
