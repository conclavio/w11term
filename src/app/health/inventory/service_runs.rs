use super::*;

pub(super) struct Picker {
    pub visit: Arc<()>,
    pub unit: ServiceUnit,
    pub requested: bool,
    pub error: Option<String>,
    pub severity: JournalSeverity,
    current: Option<InvocationId>,
    list: Option<ServiceRunList>,
    selected: [Option<InvocationId>; 2],
}

pub enum Change {
    Run(usize, InvocationId),
    Severity(JournalSeverity),
}

impl Picker {
    pub fn new(unit: ServiceUnit, current: Option<InvocationId>) -> Self {
        Self {
            visit: Arc::new(()),
            unit,
            current,
            requested: true,
            error: None,
            severity: JournalSeverity::default(),
            list: None,
            selected: [None, None],
        }
    }

    pub fn loaded(&mut self, list: ServiceRunList) {
        if self.list.as_ref().is_none_or(|old| old.runs.len() < 2)
            && let [latest, previous, ..] = list.runs.as_slice()
        {
            self.selected = [Some(previous.id.clone()), Some(latest.id.clone())];
        }
        self.list = Some(list);
        self.selected = self
            .selected
            .each_ref()
            .map(|id| id.as_ref().filter(|id| self.contains(id)).cloned());
        self.error = None;
    }

    pub fn contains(&self, id: &InvocationId) -> bool {
        self.list
            .as_ref()
            .is_some_and(|list| list.runs.iter().any(|run| run.id == *id))
    }

    pub fn change(&mut self, change: Change) {
        if self.requested {
            return;
        }
        match change {
            Change::Run(side, id) if self.contains(&id) => {
                if let Some(selected) = self.selected.get_mut(side) {
                    *selected = Some(id);
                }
            }
            Change::Severity(severity) => self.severity = severity,
            Change::Run(..) => {}
        }
    }

    pub fn comparison(&self) -> Option<[InvocationId; 2]> {
        let [Some(before), Some(after)] = &self.selected else {
            return None;
        };
        (!self.requested && before != after && self.contains(before) && self.contains(after))
            .then(|| [before.clone(), after.clone()])
    }

    pub fn fields(
        &self,
        visit: &Arc<()>,
        pending: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut body = Vec::new();
        let loading = self.requested || pending;
        if loading {
            body.push(KeyedView::new("loading", caption("Reading service runs…")));
        }
        if let Some(error) = &self.error {
            let error = diagnostics::safe_text(error);
            let label = if self.list.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            body.push(KeyedView::new("error", caption(&label)));
        }
        let Some(list) = &self.list else { return body };
        if let Some(records) = list.scanned_records {
            body.push(KeyedView::new(
                "record-scope",
                caption(&format!(
                    "Times observed in the latest {records} journal records"
                )),
            ));
        }
        if list.limited {
            body.push(KeyedView::new(
                "limited",
                caption("Earlier service runs may be available in the journal"),
            ));
        }
        if list.runs.is_empty() {
            body.push(KeyedView::new(
                "empty",
                caption("No recorded service runs found"),
            ));
        }
        if list.runs.len() >= 2 {
            body.push(KeyedView::new(
                "compare-runs",
                self.comparison_controls(list, loading, ctx),
            ));
        }
        body.extend(list.runs.iter().map(|run| {
            let first = inspection::local_time(run.first);
            let last = inspection::local_time(run.last);
            let span = if first == last {
                first
            } else {
                format!("{first} → {last}")
            };
            let id = run.id.clone();
            let label = if self.current.as_ref() == Some(&id) {
                format!("{} · Last reported invocation", id.as_str())
            } else {
                id.as_str().to_owned()
            };
            let visit = visit.clone();
            KeyedView::new(
                run.id.as_str(),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .automation_name(format!("Journal for invocation {}", run.id.as_str()))
                    .is_enabled(!loading)
                    .on_click(ctx.callback(move |_| {
                        message(Action::OpenInvocation(visit.clone(), id.clone()))
                    }))
                    .content(detail(&label, &span)),
            )
        }));
        body
    }

    fn comparison_controls(
        &self,
        list: &ServiceRunList,
        loading: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let [before, after] = [(0, "Before"), (1, "After")].map(|(side, label)| {
            let ids: Vec<_> = list.runs.iter().map(|run| run.id.clone()).collect();
            let selected = ids
                .iter()
                .position(|id| self.selected[side].as_ref() == Some(id));
            let labels = list
                .runs
                .iter()
                .map(|run| format!("{} · {}", inspection::local_time(run.last), run.id.as_str()));
            let visit = self.visit.clone();
            StackPanel::new().spacing(3.0).children((
                caption(label),
                ComboBox::new()
                    .automation_name(format!("{label} service run"))
                    .items_source(labels)
                    .selected_index(selected)
                    .placeholder_text("Choose a service run")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_enabled(!loading)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|index| ids.get(index))
                            .map_or(Message::ControlIdle, |id| {
                                message(Action::EditServiceRunComparison(
                                    visit.clone(),
                                    Change::Run(side, id.clone()),
                                ))
                            })
                    })),
            ))
        });
        let visit = self.visit.clone();
        let severity_visit = self.visit.clone();
        StackPanel::new().spacing(4.0).children((
            before,
            after,
            journal_severity_combo(self.severity)
                .automation_name("Service run severity")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(!loading)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| JournalSeverity::OPTIONS.get(index).copied())
                        .map_or(Message::ControlIdle, |severity| {
                            message(Action::EditServiceRunComparison(
                                severity_visit.clone(),
                                Change::Severity(severity),
                            ))
                        })
                })),
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!loading && self.comparison().is_some())
                .on_click(ctx.callback(move |_| message(Action::CompareServiceRuns(visit.clone()))))
                .content("Compare run journals"),
        ))
    }
}
