use super::*;
use crate::app::host_groups::{RolloutProfilePlan as Plan, RolloutProfileRow as Row};
use anyhow::{Context, Result};
use w11term::ssh::health::group::report::RolloutRoster;

#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    Setup(&'a Report),
    Watch(&'a RolloutRoster),
}

impl Source<'_> {
    fn plan(self, catalog: &Profiles) -> Result<Plan> {
        match self {
            Self::Setup(baseline) => Plan::new(baseline, catalog),
            Self::Watch(roster) => Ok(Plan::for_addresses(roster.addresses(), catalog)),
        }
    }
}

#[derive(Clone)]
pub(crate) enum Action {
    Refresh,
    Select(Arc<()>, usize, Option<usize>),
    Open(Arc<()>),
}

pub(crate) struct Review {
    generation: Arc<()>,
    plan: Result<Plan>,
    feedback: Option<String>,
    purpose: &'static str,
    open_label: &'static str,
}

impl Review {
    pub(super) fn new(app: &TerminalApp, source: Source<'_>) -> Self {
        let plan = app
            .store
            .catalog()
            .context("Could not read local SSH profiles")
            .and_then(|catalog| source.plan(&catalog));
        let (purpose, open_label) = match source {
            Source::Setup(_) => ("setup", "Open group with setup"),
            Source::Watch(_) => ("watch", "Open group and repeat"),
        };
        Self {
            generation: Arc::new(()),
            plan,
            feedback: None,
            purpose,
            open_label,
        }
    }

    pub(super) fn select(&mut self, revision: &Arc<()>, row: usize, choice: Option<usize>) {
        if Arc::ptr_eq(&self.generation, revision)
            && let Ok(plan) = &mut self.plan
        {
            plan.select(row, choice);
        }
    }

    pub(super) fn members(
        &self,
        revision: &Arc<()>,
        app: &TerminalApp,
        source: Source<'_>,
    ) -> Option<Result<Vec<(String, SshOptions)>>> {
        if !Arc::ptr_eq(&self.generation, revision) || self.feedback.is_some() {
            return None;
        }
        let plan = self.plan.as_ref().ok().filter(|plan| plan.ready())?;
        Some(
            app.store
                .catalog()
                .context("Could not read local SSH profiles")
                .and_then(|catalog| source.plan(&catalog))
                .and_then(|current| plan.revalidate(current))
                .and_then(|_| plan.members()),
        )
    }

    pub(super) fn fail(&mut self, error: anyhow::Error) {
        self.feedback = Some(safe_text(&format!("{error:#}")));
    }

    pub(super) fn view(
        &self,
        policy: &NamedPolicy,
        can_open: bool,
        send: impl Fn(Action) -> Message + Clone + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (status, rows) = match &self.plan {
            Ok(plan) => {
                let rows = plan.rows.iter().enumerate().map(|(index, row)| {
                    KeyedView::new(
                        index.to_string(),
                        row.view(&self.generation, index, send.clone(), ctx),
                    )
                });
                (
                    format!(
                        "Review local SSH profiles for {} {} {}.",
                        plan.rows.len(),
                        self.purpose,
                        if plan.rows.len() == 1 {
                            "host"
                        } else {
                            "hosts"
                        },
                    ),
                    StackPanel::new().spacing(8.0).keyed_children(rows),
                )
            }
            Err(error) => (safe_text(&format!("{error:#}")), View::empty()),
        };
        let refresh = send.clone();
        let generation = self.generation.clone();
        StackPanel::new().spacing(10.0).children((
            caption(&format!("Policy · {}", safe_text(&policy.name))),
            caption(&status),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .on_click(ctx.callback(move |_| refresh(Action::Refresh)))
                        .content("Refresh local profiles"),
                    Button::new()
                        .is_enabled(
                            can_open
                                && self.feedback.is_none()
                                && self.plan.as_ref().is_ok_and(Plan::ready),
                        )
                        .on_click(ctx.callback(move |_| send(Action::Open(generation.clone()))))
                        .content(self.open_label),
                )),
            self.feedback
                .as_deref()
                .map_or_else(View::empty, |text| caption(text).into()),
            rows,
        ))
    }
}

impl Row {
    fn view(
        &self,
        revision: &Arc<()>,
        index: usize,
        send: impl Fn(Action) -> Message + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let address = safe_text(&self.address);
        match self.profiles.as_slice() {
            [] => caption(&format!("{address} · No matching local SSH profile")).into(),
            [(name, _)] => caption(&format!("{address} · {}", safe_text(name))).into(),
            profiles => {
                let revision = revision.clone();
                StackPanel::new().spacing(3.0).children((
                    caption(&address),
                    ComboBox::new()
                        .automation_name(format!("SSH profile for {address}"))
                        .placeholder_text("Choose a local SSH profile")
                        .items_source(
                            profiles
                                .iter()
                                .map(|(name, _)| safe_text(name))
                                .collect::<Vec<_>>(),
                        )
                        .selected_index(self.selected)
                        .on_selection_changed(ctx.callback(move |choice: Option<usize>| {
                            send(Action::Select(revision.clone(), index, choice))
                        })),
                ))
            }
        }
    }
}
