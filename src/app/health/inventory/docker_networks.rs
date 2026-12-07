use super::*;

pub enum Edit {
    Filter(String),
    Page(usize),
    Open(DockerNetworkId),
}

pub(super) struct Panel {
    visit: Arc<()>,
    requested: bool,
    snapshot: Option<Vec<DockerNetworkRow>>,
    error: Option<String>,
    query: String,
    page: usize,
    detail: Option<container_network::Panel>,
}

impl Panel {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            snapshot: None,
            error: None,
            query: String::new(),
            page: 0,
            detail: None,
        }
    }

    pub fn showing_network(&self) -> bool {
        self.detail.is_some()
    }

    pub fn has_filter(&self) -> bool {
        self.detail
            .as_ref()
            .is_none_or(container_network::Panel::has_filter)
    }

    pub fn close_details(&mut self) -> bool {
        self.detail.take().is_some()
    }

    pub fn network(&mut self, visit: &Arc<()>) -> Option<&mut container_network::Panel> {
        self.detail
            .as_mut()
            .filter(|panel| Arc::ptr_eq(&panel.visit, visit))
    }

    pub fn refresh(&mut self) {
        if let Some(detail) = &mut self.detail {
            detail.requested = true;
        } else {
            self.requested = true;
        }
    }

    pub fn next_request(&mut self) -> Option<Request> {
        if let Some(detail) = &mut self.detail {
            std::mem::take(&mut detail.requested)
                .then(|| Request::ContainerNetwork(detail.id.clone()))
        } else {
            std::mem::take(&mut self.requested).then_some(Request::DockerNetworks)
        }
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        if let Some(detail) = &mut self.detail {
            if matches!(request, Request::ContainerNetwork(id) if id == &detail.id) {
                match result {
                    Ok(Data::ContainerNetwork(snapshot)) => detail.finish(Ok(*snapshot)),
                    Err(error) => detail.finish(Err(error)),
                    _ => {}
                }
            }
        } else if matches!(request, Request::DockerNetworks) {
            match result {
                Ok(Data::DockerNetworks(rows)) => {
                    self.snapshot = Some(rows);
                    self.error = None;
                    self.set_page(self.page);
                }
                Err(error) => self.error = Some(error),
                _ => {}
            }
        }
    }

    pub fn edit(&mut self, visit: &Arc<()>, edit: Edit, pending: bool) {
        if !Arc::ptr_eq(visit, &self.visit) || self.showing_network() {
            return;
        }
        match edit {
            Edit::Filter(query) if self.query != query => {
                self.query = query;
                self.page = 0;
            }
            Edit::Page(page) => self.set_page(page),
            Edit::Open(id) if !pending && !self.requested && self.error.is_none() => {
                if let Some(network) = self
                    .matches()
                    .into_iter()
                    .skip(self.page * PAGE)
                    .take(PAGE)
                    .find(|row| row.id == id)
                {
                    self.detail = Some(container_network::Panel::new(
                        id,
                        network.name.clone(),
                        None,
                    ));
                    self.visit = Arc::new(());
                }
            }
            _ => {}
        }
    }

    fn matches(&self) -> Vec<&DockerNetworkRow> {
        let query = self.query.to_lowercase();
        self.snapshot
            .iter()
            .flatten()
            .filter(|row| {
                let haystack = format!(
                    "{} {} {} {} {}",
                    row.name,
                    row.id.full(),
                    row.driver,
                    row.scope,
                    row.compose_project
                )
                .to_lowercase();
                query.split_whitespace().all(|term| haystack.contains(term))
            })
            .collect()
    }

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matches().len().saturating_sub(1) / PAGE);
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        if let Some(detail) = &self.detail {
            return detail.fields(pending, true, ctx);
        }
        let search = self.visit.clone();
        let mut fields = vec![KeyedView::new(
            "docker-networks-filter",
            TextBox::new()
                .automation_name("Filter Docker networks")
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text("Filter by name, ID, driver, scope, or project")
                .text(&self.query)
                .on_text_changed(ctx.callback(move |query| {
                    message(Action::DockerNetworks(search.clone(), Edit::Filter(query)))
                })),
        )];
        let busy = pending || self.requested;
        if busy {
            fields.push(KeyedView::new(
                "loading",
                caption("Reading Docker networks…"),
            ));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        let rows = self.matches();
        fields.push(KeyedView::new(
            "docker-networks-count",
            caption(&format!("{} of {} networks", rows.len(), snapshot.len())),
        ));
        let pages = rows.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::DockerNetworks(visit.clone(), Edit::Page(page)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "docker-networks-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(
                            "Previous networks",
                            self.page > 0,
                            self.page.saturating_sub(1),
                        ),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button("Next networks", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        fields.extend(
            rows.into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|row| {
                    let visit = self.visit.clone();
                    let id = row.id.clone();
                    let name = diagnostics::safe_text(&row.name);
                    let name = if name.is_empty() {
                        row.id.full()
                    } else {
                        &name
                    };
                    let short_id = row.id.full().get(..12).unwrap_or(row.id.full());
                    let mut summary = format!("{} · {} · {short_id}", row.driver, row.scope);
                    if !row.compose_project.is_empty() {
                        summary.push_str(" · Compose ");
                        summary.push_str(&row.compose_project);
                    }
                    KeyedView::new(
                        format!("docker-network:{}", row.id.full()),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .automation_name(format!("Inspect Docker network {name}"))
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .padding(Thickness::xy(5.0, 0.0))
                            .is_enabled(!busy && self.error.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::DockerNetworks(
                                    visit.clone(),
                                    Edit::Open(id.clone()),
                                ))
                            }))
                            .content(detail(name, &diagnostics::safe_text(&summary))),
                    )
                }),
        );
        fields
    }
}
