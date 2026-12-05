use super::*;
use anyhow::{Context, Result, ensure};
use w11term::{diagnostic_text::ssh_endpoint, ssh::Endpoint};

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

struct Plan {
    rows: Vec<Row>,
}

struct Row {
    address: String,
    profiles: Vec<(String, SshOptions)>,
    selected: Option<usize>,
}

impl Plan {
    fn new(report: &Report, catalog: &Profiles) -> Result<Self> {
        let mut by_address = BTreeMap::<Endpoint, Vec<_>>::new();
        for name in catalog.profiles.keys() {
            if let Some(ssh) = catalog.ssh_host_group_member(name) {
                by_address
                    .entry(Endpoint::from(ssh))
                    .or_default()
                    .push((name, ssh));
            }
        }
        let rows = report
            .rollout_addresses()?
            .into_iter()
            .map(|endpoint| {
                let profiles = by_address
                    .remove(&endpoint)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(name, ssh)| (name.clone(), ssh.clone()))
                    .collect::<Vec<_>>();
                Row {
                    address: safe_text(&ssh_endpoint(
                        &endpoint.user,
                        &endpoint.host,
                        endpoint.port,
                    )),
                    selected: (profiles.len() == 1).then_some(0),
                    profiles,
                }
            })
            .collect();
        Ok(Self { rows })
    }

    fn ready(&self) -> bool {
        !self.rows.is_empty() && self.rows.iter().all(|row| row.selected.is_some())
    }

    fn select(&mut self, row: usize, choice: Option<usize>) {
        if let Some(row) = self.rows.get_mut(row)
            && row.profiles.len() > 1
        {
            row.selected = choice.filter(|index| *index < row.profiles.len());
        }
    }

    fn members(&self, report: &Report, catalog: &Profiles) -> Result<Vec<(String, SshOptions)>> {
        let current = Self::new(report, catalog)?;
        ensure!(
            self.rows.len() == current.rows.len()
                && self
                    .rows
                    .iter()
                    .zip(current.rows)
                    .all(|(reviewed, current)| {
                        reviewed.address == current.address && reviewed.profiles == current.profiles
                    }),
            "Matching SSH profiles changed. Refresh the review before opening the group."
        );
        ensure!(
            self.ready(),
            "Choose a local SSH profile for every setup address."
        );
        Ok(self
            .rows
            .iter()
            .filter_map(|row| {
                row.selected
                    .and_then(|index| row.profiles.get(index))
                    .cloned()
            })
            .collect())
    }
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
                .and_then(|catalog| plan.members(baseline, &catalog)),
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
        match self.profiles.as_slice() {
            [] => caption(&format!("{} · No matching local SSH profile", self.address)).into(),
            [(name, _)] => caption(&format!("{} · {}", self.address, safe_text(name))).into(),
            profiles => {
                let visit = visit.clone();
                let revision = revision.clone();
                StackPanel::new().spacing(3.0).children((
                    caption(&self.address),
                    ComboBox::new()
                        .automation_name(format!("SSH profile for {}", self.address))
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

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::group::report::{Host, Sort};

    #[test]
    fn profile_review_matches_normalized_endpoints_and_checks_options_again() {
        let now = chrono::Local::now().fixed_offset();
        let report = Report::new(
            "Fleet",
            now,
            now,
            Sort::Roster,
            vec![
                Host::new(1, "Lab", None, "dev@[2001:0db8::1]:22", Err("no probe")),
                Host::new(2, "Web", None, "Admin@WEB.example:2222", Err("no probe")),
            ],
        );
        let profile = |user, host, port| {
            serde_json::from_value(serde_json::json!({
                "user": user, "host": host, "port": port, "auth": "none"
            }))
            .unwrap()
        };
        let mut catalog = Profiles::default();
        let mut durable: SshOptions = profile("dev", "2001:db8::1", 22);
        durable.durable = true;
        catalog.profiles = BTreeMap::from([
            ("Web default".into(), profile("Admin", "web.example", 2222)),
            ("Web other".into(), profile("Admin", "WEB.example", 2222)),
            ("Different port".into(), profile("Admin", "web.example", 22)),
            (
                "Different user".into(),
                profile("admin", "web.example", 2222),
            ),
            ("Durable Lab".into(), durable),
        ]);
        let missing = Plan::new(&report, &catalog).unwrap();
        assert_eq!(missing.rows[0].address, "dev@[2001:db8::1]:22");
        assert!(missing.rows[0].profiles.is_empty());
        assert_eq!(missing.rows[1].profiles.len(), 2);
        assert!(!missing.ready());

        catalog
            .profiles
            .insert("Lab".into(), profile("dev", "2001:db8::1", 22));
        let mut plan = Plan::new(&report, &catalog).unwrap();
        assert!(!plan.ready());
        plan.select(1, Some(1));
        let members = plan.members(&report, &catalog).unwrap();
        assert_eq!(
            [members[0].0.as_str(), members[1].0.as_str()],
            ["Lab", "Web other"]
        );

        catalog
            .profiles
            .get_mut("Web other")
            .unwrap()
            .host_key_alias = Some("changed".into());
        assert!(plan.members(&report, &catalog).is_err());
    }
}
