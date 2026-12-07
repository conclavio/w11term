use super::*;

pub enum Edit {
    Filter(String),
    Page(usize),
    Inspect(ContainerId),
}

pub(super) struct Labels {
    pub filter: &'static str,
    pub rows: &'static str,
}

pub(super) struct List {
    current: Option<ContainerId>,
    query: String,
    page: usize,
}

impl List {
    pub fn new(current: Option<ContainerId>) -> Self {
        Self {
            current,
            query: String::new(),
            page: 0,
        }
    }

    pub fn set_filter(&mut self, query: String) {
        if self.query != query {
            self.query = query;
            self.page = 0;
        }
    }

    pub fn set_page(&mut self, page: usize, rows: &[Container]) {
        self.page = page.min(self.matches(rows).len().saturating_sub(1) / PAGE);
    }

    pub fn clamp_page(&mut self, rows: &[Container]) {
        self.set_page(self.page, rows);
    }

    pub fn peer_name(&self, rows: &[Container], id: &ContainerId) -> Option<String> {
        if Some(id) == self.current.as_ref() {
            return None;
        }
        self.matches(rows)
            .into_iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .find(|row| &row.id == id)
            .map(|row| row.name.clone())
    }

    fn matches<'a>(&self, rows: &'a [Container]) -> Vec<&'a Container> {
        let terms: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        rows.iter()
            .filter(|row| {
                terms.is_empty() || {
                    let mut fields = vec![
                        row.name.as_str(),
                        row.id.full(),
                        &row.state,
                        &row.status,
                        &row.image,
                    ];
                    if let Some(compose) = &row.compose {
                        fields.push(&compose.project);
                        fields.extend(compose.service.as_deref());
                    }
                    let haystack = fields.join(" ").to_lowercase();
                    terms.iter().all(|term| haystack.contains(term))
                }
            })
            .collect()
    }

    pub fn fields(
        &self,
        containers: &[Container],
        can_open: bool,
        labels: Labels,
        edit: impl Fn(Edit) -> Action + Clone + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let search = edit.clone();
        let rows = self.matches(containers);
        let mut fields = vec![
            KeyedView::new(
                "consumer-filter",
                TextBox::new()
                    .automation_name(labels.filter)
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by container, status, image, or project")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |query| message(search(Edit::Filter(query)))),
                    ),
            ),
            KeyedView::new(
                "consumer-total",
                caption(&format!(
                    "{} of {} {}",
                    rows.len(),
                    containers.len(),
                    labels.rows
                )),
            ),
        ];
        let pages = rows.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let edit = edit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| message(edit(Edit::Page(page)))))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "consumer-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Previous", self.page > 0, self.page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button("Next", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        fields.extend(
            rows.into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|row| {
                    let current = Some(&row.id) == self.current.as_ref();
                    let name = diagnostics::safe_text(&row.name);
                    let mut parts = vec![row.status.as_str(), row.image.as_str()];
                    if current {
                        parts.push("Current container");
                    }
                    if let Some(compose) = &row.compose {
                        parts.push(&compose.project);
                        parts.extend(compose.service.as_deref());
                    }
                    let content = detail(&name, &diagnostics::safe_text(&parts.join(" · ")));
                    let view = if current {
                        content
                    } else {
                        let edit = edit.clone();
                        let id = row.id.clone();
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .is_enabled(can_open)
                            .automation_name(format!("Inspect container {name}"))
                            .on_click(
                                ctx.callback(move |_| message(edit(Edit::Inspect(id.clone())))),
                            )
                            .content(content)
                    };
                    KeyedView::new(row.id.full(), view)
                }),
        );
        fields
    }
}
