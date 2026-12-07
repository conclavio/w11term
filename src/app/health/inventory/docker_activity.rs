use super::*;

pub enum Edit {
    Window(ContainerEventsWindow),
    Filter(String),
    Page(usize),
    Inspect(ContainerId),
}

pub(super) struct History {
    visit: Arc<()>,
    requested: bool,
    window: ContainerEventsWindow,
    snapshot: Option<(ContainerEventsWindow, Vec<DockerEvent>)>,
    error: Option<String>,
    filter: String,
    page: usize,
}

impl History {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            window: ContainerEventsWindow::default(),
            snapshot: None,
            error: None,
            filter: String::new(),
            page: 0,
        }
    }

    pub fn refresh(&mut self) {
        self.requested = true;
    }

    pub fn next_request(&mut self) -> Option<Request> {
        std::mem::take(&mut self.requested).then_some(Request::DockerActivity(self.window))
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        let Request::DockerActivity(window) = request else {
            return;
        };
        match result {
            Ok(Data::DockerActivity(events)) => {
                self.snapshot = Some((*window, events));
                self.error = None;
                self.set_page(self.page);
            }
            Err(error) => self.error = Some(error),
            _ => {}
        }
    }

    pub fn edit(
        &mut self,
        visit: &Arc<()>,
        edit: Edit,
        pending: bool,
    ) -> Option<(ContainerId, String)> {
        if !Arc::ptr_eq(visit, &self.visit) {
            return None;
        }
        match edit {
            Edit::Window(window) if !pending && window != self.window => {
                self.window = window;
                self.page = 0;
                self.refresh();
            }
            Edit::Filter(filter) if self.filter != filter => {
                self.filter = filter;
                self.page = 0;
            }
            Edit::Page(page) => self.set_page(page),
            Edit::Inspect(id) if !pending && !self.requested && self.error.is_none() => {
                let row = self
                    .matching()
                    .skip(self.page * PAGE)
                    .take(PAGE)
                    .find(|(_, row)| row.container_id().as_ref() == Some(&id))?;
                return Some((id, object(row.1).to_owned()));
            }
            _ => {}
        }
        None
    }

    fn matching(&self) -> impl Iterator<Item = (usize, &DockerEvent)> {
        let filter = self.filter.to_lowercase();
        self.snapshot
            .iter()
            .flat_map(|(_, events)| events.iter().enumerate())
            .filter(move |(_, row)| {
                let haystack = format!(
                    "{} {} {} {} {}",
                    row.kind,
                    row.event.action,
                    row.name.as_deref().unwrap_or_default(),
                    row.id,
                    row.scope.as_deref().unwrap_or_default(),
                )
                .to_lowercase();
                filter
                    .split_whitespace()
                    .all(|term| haystack.contains(term))
            })
    }

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matching().count().saturating_sub(1) / PAGE);
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let loading = pending || self.requested;
        let window_visit = self.visit.clone();
        let filter_visit = self.visit.clone();
        let mut fields = vec![
            container_events::window_field(
                "Docker activity window",
                self.window,
                loading,
                move |window| Action::DockerActivity(window_visit.clone(), Edit::Window(window)),
                ctx,
            ),
            KeyedView::new(
                "activity-filter",
                TextBox::new()
                    .automation_name("Filter Docker activity")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by type, action, object, ID, or scope")
                    .text(&self.filter)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::DockerActivity(
                            filter_visit.clone(),
                            Edit::Filter(query),
                        ))
                    })),
            ),
        ];
        if loading {
            fields.push(KeyedView::new(
                "activity-loading",
                caption("Reading Docker activity…"),
            ));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "activity-error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        let Some((window, events)) = &self.snapshot else {
            return fields;
        };
        let rows = self.matching().collect::<Vec<_>>();
        let total = rows.len();
        fields.push(KeyedView::new(
            "activity-count",
            caption(&format!(
                "{total} of {} retained events · {}",
                events.len(),
                window.label()
            )),
        ));
        let pages = total.div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::DockerActivity(visit.clone(), Edit::Page(page)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "activity-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Newer events", self.page > 0, self.page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button("Older events", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        fields.extend(
            rows.into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|(index, row)| {
                    let name = diagnostics::safe_text(object(row));
                    let kind = diagnostics::safe_text(&row.kind);
                    let title = if name.is_empty() {
                        kind
                    } else {
                        format!("{kind} · {name}")
                    };
                    let mut line = container_events::event_line(&row.event);
                    if let Some(scope) = &row.scope {
                        line.push_str(" · ");
                        line.push_str(&diagnostics::safe_text(scope));
                    }
                    if row.name.is_some() && !row.id.is_empty() && row.id != object(row) {
                        let id = row.id.get(..12).unwrap_or(&row.id);
                        line.push_str(" · ");
                        line.push_str(&diagnostics::safe_text(id));
                    }
                    let details = detail(&title, &line);
                    let (view_kind, content) = if let Some(id) = row.container_id() {
                        let visit = self.visit.clone();
                        (
                            "link",
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .automation_name(format!("Inspect container {name}"))
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                                .padding(Thickness::xy(5.0, 0.0))
                                .is_enabled(!loading && self.error.is_none())
                                .on_click(ctx.callback(move |_| {
                                    message(Action::DockerActivity(
                                        visit.clone(),
                                        Edit::Inspect(id.clone()),
                                    ))
                                }))
                                .content(details),
                        )
                    } else {
                        ("text", details)
                    };
                    KeyedView::new(format!("docker-event:{index}:{view_kind}"), content)
                }),
        );
        fields
    }
}

fn object(row: &DockerEvent) -> &str {
    row.name.as_deref().unwrap_or(&row.id)
}
