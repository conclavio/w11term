use super::{docker_usage_poll::Poll, *};
use chrono::Local;
use w11term::ssh::health::saved::docker_usage::{Scope, Sort, format_memory_usage};

mod export;

pub(super) const TITLE: &str = "Docker container usage";

pub(super) struct Panel {
    subjects: Vec<(ContainerId, String)>,
    requested: bool,
    poll: Poll,
    snapshot: Option<ContainerUsageSnapshot>,
    error: Option<String>,
    sort: usize,
}

impl Panel {
    pub fn new(subjects: Vec<(ContainerId, String)>) -> Self {
        Self {
            requested: (1..=CONTAINER_USAGE_LIMIT).contains(&subjects.len()),
            subjects,
            poll: Poll::default(),
            snapshot: None,
            error: None,
            sort: 0,
        }
    }

    pub fn refresh(&mut self) {
        self.requested = (1..=CONTAINER_USAGE_LIMIT).contains(&self.subjects.len());
    }

    pub(super) fn prepare_for_sibling(&mut self, pending: Option<&Request>) -> bool {
        if self.snapshot.is_none() || self.requested {
            return false;
        }
        match pending {
            None => {}
            Some(Request::ContainerUsageSnapshot(ids))
                if ids.iter().eq(self.subjects.iter().map(|(id, _)| id)) =>
            {
                // The old channel is being canceled. Allow a full interval
                // before another live read, without starting a paused poll.
                self.poll.finished(Instant::now());
            }
            _ => return false,
        }
        true
    }

    pub fn monitor(&mut self, enabled: bool) {
        let enabled = enabled && (1..=CONTAINER_USAGE_LIMIT).contains(&self.subjects.len());
        self.poll.set_enabled(enabled, Instant::now());
        if !enabled {
            self.requested = false;
        }
    }

    pub(super) fn next_request(&mut self) -> Option<Request> {
        (std::mem::take(&mut self.requested) || self.poll.due(Instant::now())).then(|| {
            Request::ContainerUsageSnapshot(
                self.subjects.iter().map(|(id, _)| id.clone()).collect(),
            )
        })
    }

    pub(super) fn finish(&mut self, result: Result<Data, String>) {
        self.poll.finished(Instant::now());
        match result {
            Ok(Data::ContainerUsageSnapshot(snapshot)) => {
                self.snapshot = Some(snapshot);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
            _ => {}
        }
    }

    pub fn set_sort(&mut self, index: usize) {
        if index < Sort::OPTIONS.len() {
            self.sort = index;
        }
    }

    fn recording_sort(&self) -> Option<Sort> {
        (1..=CONTAINER_USAGE_LIMIT)
            .contains(&self.subjects.len())
            .then_some(Sort::OPTIONS[self.sort].0)
    }

    pub fn name(&self, id: &ContainerId) -> Option<&str> {
        self.snapshot.as_ref()?;
        self.subjects
            .iter()
            .find_map(|(candidate, name)| (candidate == id).then_some(name.as_str()))
    }

    fn ranked_rows(&self, snapshot: &ContainerUsageSnapshot) -> Vec<&(ContainerId, String)> {
        let metric = Sort::OPTIONS[self.sort].0;
        let mut rows: Vec<_> = self.subjects.iter().collect();
        rows.sort_unstable_by(|(left_id, left_name), (right_id, right_name)| {
            snapshot.compare_subjects(metric, (left_id, left_name), (right_id, right_name))
        });
        rows
    }

    pub fn fields(
        &self,
        browser: &Browser,
        can_save: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        if self.subjects.len() > CONTAINER_USAGE_LIMIT {
            return vec![KeyedView::new(
                "limit",
                caption(&format!(
                    "Filter the container list to {CONTAINER_USAGE_LIMIT} or fewer containers to compare usage."
                )),
            )];
        }
        let mut fields = Vec::new();
        let visit = browser.visit.clone();
        let live = self.poll.enabled();
        let (label, action) = if live {
            ("Pause live", "Pause live Docker comparison")
        } else {
            ("Start live", "Start live Docker comparison")
        };
        let monitor = Button::new()
            .style(ButtonStyle::Subtle)
            .grid_column(1)
            .horizontal_alignment(HorizontalAlignment::Left)
            .automation_name(action)
            .on_click(
                ctx.callback(move |_| message(Action::MonitorDockerUsage(visit.clone(), !live))),
            )
            .content(label);
        let sort: View = if self.snapshot.is_some() {
            let visit = browser.visit.clone();
            ComboBox::new()
                .automation_name("Sort Docker usage")
                .horizontal_alignment(HorizontalAlignment::Left)
                .items_source(Sort::OPTIONS.map(|(_, label)| label))
                .selected_index(Some(self.sort))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(Action::SortDockerUsage(visit.clone(), index))
                    })
                }))
                .into()
        } else {
            View::empty()
        };
        let save = if self.snapshot.is_some() {
            const LABEL: &str = "Save Docker usage snapshot";
            let visit = browser.visit.clone();
            title_tools::button(LABEL)
                .grid_column(2)
                .width(32.0)
                .is_enabled(can_save)
                .on_click(
                    ctx.callback(move |_| message(Action::SaveDockerUsageSnapshot(visit.clone()))),
                )
                .content(
                    FontIcon::new()
                        .glyph("\u{e81c}")
                        .tooltip_with(title_tools::below(LABEL)),
                )
        } else {
            View::empty()
        };
        fields.push(KeyedView::new(
            "controls",
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto, GridLength::Auto])
                .column_spacing(6.0)
                .children((sort, monitor, save)),
        ));
        if self.requested || browser.pending() {
            fields.push(KeyedView::new("loading", caption("Reading Docker usage…")));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let text = if self.snapshot.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            fields.push(KeyedView::new("error", caption(&text)));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        fields.push(KeyedView::new(
            "coverage",
            caption(&format!(
                "Usage reported for {} of {} containers · {}",
                snapshot.readings.len(),
                self.subjects.len(),
                snapshot
                    .sampled_at
                    .with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S %:z"),
            )),
        ));
        fields.extend(self.ranked_rows(snapshot).into_iter().map(|(id, name)| {
            let name = diagnostics::safe_text(name);
            let summary = snapshot.readings.get(id).map_or_else(
                || "No usage reported".into(),
                |reading| {
                    let memory = format_memory_usage(
                        &reading.memory_display(),
                        reading.memory_basis_points(),
                    );
                    format!(
                        "CPU {} · Memory {}",
                        diagnostics::safe_text(reading.cpu_display()),
                        diagnostics::safe_text(&memory),
                    )
                },
            );
            KeyedView::new(
                id.full(),
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        detail(&name, &summary),
                        browser.inspect_button(
                            &InventoryTarget::Container(id.clone()),
                            &name,
                            true,
                            ctx,
                        ),
                    )),
            )
        }));
        fields
    }
}

impl Browser {
    fn docker_usage_scope(&self) -> Scope {
        Scope {
            compose_project: self.compose_project().map(str::to_owned),
            compose_service: self.compose_service().map(str::to_owned),
            filter: self.query.clone(),
        }
    }

    fn docker_recording_sort(&self) -> Option<Sort> {
        self.docker_usage_ranking
            .as_ref()
            .filter(|_| self.inspection.is_none())?
            .recording_sort()
    }

    pub(in crate::app::health) fn docker_recording_scope(
        &self,
        visit: &Arc<()>,
    ) -> Option<(Scope, Sort)> {
        if !Arc::ptr_eq(&self.visit, visit) {
            return None;
        }
        Some((self.docker_usage_scope(), self.docker_recording_sort()?))
    }

    pub(in crate::app::health) fn docker_recording_button(
        &self,
        state: &recording::State,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        self.docker_recording_sort()?;
        Some(state.docker_button(&self.visit, ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comparison(id: &ContainerId) -> Panel {
        let mut panel = Panel::new(vec![(id.clone(), "web".into())]);
        let request = panel.next_request().unwrap();
        assert!(!panel.prepare_for_sibling(Some(&request)));
        panel.finish(Ok(Data::ContainerUsageSnapshot(ContainerUsageSnapshot {
            sampled_at: Local::now().to_utc(),
            readings: Default::default(),
        })));
        panel
    }

    #[test]
    fn only_the_current_subjects_can_retire_a_live_read() {
        let id = ContainerId::parse("a".repeat(64)).unwrap();
        let other = ContainerId::parse("b".repeat(64)).unwrap();
        let mut panel = comparison(&id);
        panel.monitor(true);
        let pending = panel.next_request().unwrap();
        assert!(!panel.prepare_for_sibling(Some(&Request::ContainerUsageSnapshot(vec![other]))));
        assert!(!panel.prepare_for_sibling(Some(&Request::ContainerUsage(id))));
        assert!(panel.prepare_for_sibling(Some(&pending)));
        assert!(panel.poll.enabled());
        assert!(panel.next_request().is_none());
        panel.monitor(false);
        assert!(panel.prepare_for_sibling(None));
        assert!(!panel.poll.enabled());
    }

    #[test]
    fn sibling_recordings_keep_the_compose_filter_with_a_fresh_visit() {
        let id = ContainerId::parse("a".repeat(64)).unwrap();
        let mut browser = Browser::new(Kind::Docker);
        browser.compose_projects.get_or_insert_default().select(
            "edge-prod".into(),
            "prod".into(),
            1,
        );
        browser.query = "web".into();
        browser.page = 2;
        let mut panel = comparison(&id);
        panel.set_sort(1);
        browser.docker_usage_ranking = Some(panel);
        let old = browser.visit.clone();
        let expected = browser.docker_recording_scope(&old).unwrap();
        let mut sibling = Browser::new(Kind::Docker);
        sibling.restore_shared_view(browser.take_shared_view().unwrap());
        assert!(sibling.docker_recording_scope(&old).is_none());
        assert_eq!(
            sibling.docker_recording_scope(&sibling.visit).unwrap(),
            expected
        );
        assert_eq!(sibling.compose_project(), Some("edge-prod"));
        assert_eq!(sibling.query, "web");
        assert_eq!(sibling.page, 2);
        assert!(sibling.next_request().is_none());
        sibling.docker_usage_ranking = None;
        assert!(matches!(
            sibling.next_request(),
            Some(Request::Inventory(Kind::Docker))
        ));
    }
}
