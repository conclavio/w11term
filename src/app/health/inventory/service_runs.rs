use super::*;

pub(super) struct Picker {
    pub unit: ServiceUnit,
    pub requested: bool,
    pub error: Option<String>,
    current: Option<InvocationId>,
    list: Option<ServiceRunList>,
}

impl Picker {
    pub fn new(unit: ServiceUnit, current: Option<InvocationId>) -> Self {
        Self {
            unit,
            current,
            requested: true,
            error: None,
            list: None,
        }
    }

    pub fn loaded(&mut self, list: ServiceRunList) {
        self.list = Some(list);
        self.error = None;
    }

    pub fn contains(&self, id: &InvocationId) -> bool {
        self.list
            .as_ref()
            .is_some_and(|list| list.runs.iter().any(|run| run.id == *id))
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
}
