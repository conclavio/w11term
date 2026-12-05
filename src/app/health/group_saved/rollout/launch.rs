use super::*;
use crate::app::host_groups::{RolloutProfilePlan as Plan, RolloutProfileRow as Row};
use anyhow::{Context, Result};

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
}

impl Review {
    pub(super) fn new(app: &TerminalApp, baseline: &Report) -> Self {
        let plan = app
            .store
            .catalog()
            .context("Could not read local SSH profiles")
            .and_then(|catalog| Plan::new(baseline, &catalog));
        Self {
            generation: Arc::new(()),
            plan,
            feedback: None,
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
        baseline: &Report,
    ) -> Option<Result<Vec<(String, SshOptions)>>> {
        if !Arc::ptr_eq(&self.generation, revision) || self.feedback.is_some() {
            return None;
        }
        let plan = self.plan.as_ref().ok().filter(|plan| plan.ready())?;
        Some(
            app.store
                .catalog()
                .context("Could not read local SSH profiles")
                .and_then(|catalog| plan.revalidate(baseline, &catalog))
                .and_then(|_| plan.members()),
        )
    }

    pub(super) fn fail(&mut self, error: anyhow::Error) {
        self.feedback = Some(safe_text(&format!("{error:#}")));
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        policy: &NamedPolicy,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (status, rows) = match &self.plan {
            Ok(plan) => {
                let rows = plan.rows.iter().enumerate().map(|(index, row)| {
                    KeyedView::new(
                        index.to_string(),
                        row.view(visit, &self.generation, index, ctx),
                    )
                });
                (
                    format!(
                        "Review local SSH profiles for {} setup hosts.",
                        plan.rows.len()
                    ),
                    StackPanel::new().spacing(8.0).keyed_children(rows),
                )
            }
            Err(error) => (safe_text(&format!("{error:#}")), View::empty()),
        };
        StackPanel::new().spacing(10.0).children((
            caption(&format!("Policy · {}", safe_text(&policy.name))),
            caption(&status),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .on_click(callback(
                            visit,
                            ReviewAction::Profiles(Action::Refresh),
                            ctx,
                        ))
                        .content("Refresh local profiles"),
                    Button::new()
                        .is_enabled(
                            self.feedback.is_none() && self.plan.as_ref().is_ok_and(Plan::ready),
                        )
                        .on_click(callback(
                            visit,
                            ReviewAction::Profiles(Action::Open(self.generation.clone())),
                            ctx,
                        ))
                        .content("Open group with setup"),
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
        visit: &Arc<()>,
        revision: &Arc<()>,
        index: usize,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let address = safe_text(&self.address);
        match self.profiles.as_slice() {
            [] => caption(&format!("{address} · No matching local SSH profile")).into(),
            [(name, _)] => caption(&format!("{address} · {}", safe_text(name))).into(),
            profiles => {
                let visit = visit.clone();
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
                            message(
                                &visit,
                                ReviewAction::Profiles(Action::Select(
                                    revision.clone(),
                                    index,
                                    choice,
                                )),
                            )
                        })),
                ))
            }
        }
    }
}
