use super::*;

pub(super) struct Layers {
    pub(super) reading: Reading<DockerContainerDiskUsage>,
    query: String,
    page: usize,
}

impl Layers {
    pub fn new() -> Self {
        Self {
            reading: Reading::new(),
            query: String::new(),
            page: 0,
        }
    }

    pub fn accept(&mut self, snapshot: DockerContainerDiskUsage) {
        let count = self.matches(&snapshot.rows).len();
        self.page = self.page.min(count.saturating_sub(1) / PAGE);
        self.reading.accept(snapshot);
    }

    pub fn edit(&mut self, edit: Edit, pending: bool) -> Option<(ContainerId, String)> {
        let snapshot = self.reading.snapshot.as_ref()?;
        match edit {
            Edit::Filter(query) if self.query != query => {
                self.query = query;
                self.page = 0;
            }
            Edit::Page(page) => {
                self.page = page.min(self.matches(&snapshot.rows).len().saturating_sub(1) / PAGE);
            }
            Edit::Inspect(id) if !pending => {
                return self
                    .matches(&snapshot.rows)
                    .into_iter()
                    .skip(self.page * PAGE)
                    .take(PAGE)
                    .find(|row| row.id == id)
                    .map(|row| (id, row.name.clone()));
            }
            _ => {}
        }
        None
    }

    fn matches<'a>(&self, rows: &'a [ContainerDiskRow]) -> Vec<&'a ContainerDiskRow> {
        let terms: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        rows.iter()
            .filter(|row| {
                if terms.is_empty() {
                    return true;
                }
                let text = [
                    row.name.as_str(),
                    row.id.full(),
                    &row.image,
                    &row.state,
                    &row.status,
                ]
                .join(" ")
                .to_lowercase();
                terms.iter().all(|term| text.contains(term))
            })
            .collect()
    }

    pub fn fields(
        &self,
        loading: bool,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = self
            .reading
            .status(loading, "Reading container writable layers…");
        let Some(snapshot) = &self.reading.snapshot else {
            return fields;
        };
        let visit = visit.clone();
        let act = move |edit| message(Action::DockerDiskUsage(visit.clone(), edit));
        let filter = act.clone();
        let rows = self.matches(&snapshot.rows);
        fields.extend([
            sampled_at(snapshot.sampled),
            KeyedView::new(
                "container-disk-filter",
                TextBox::new()
                    .automation_name("Filter container disk usage")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by container, image, or state")
                    .text(&self.query)
                    .on_text_changed(ctx.callback(move |query| filter(Edit::Filter(query)))),
            ),
            KeyedView::new(
                "container-disk-count",
                caption(&format!(
                    "{} of {} containers · Largest writable layers first",
                    rows.len(),
                    snapshot.rows.len()
                )),
            ),
        ]);
        let pages = rows.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let act = act.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| act(Edit::Page(page))))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "container-disk-pages",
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
                    let name = diagnostics::safe_text(&row.name);
                    let status = diagnostics::safe_text(&row.status);
                    let image = diagnostics::safe_text(&row.image);
                    let size = row.size.as_deref().unwrap_or("Unavailable");
                    let id = row.id.clone();
                    let act = act.clone();
                    let value = format!("Writable layer · {size}\n{status} · {image}");
                    KeyedView::new(
                        row.id.full(),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .automation_name(format!("Inspect container {name}"))
                            .is_enabled(!loading)
                            .on_click(ctx.callback(move |_| act(Edit::Inspect(id.clone()))))
                            .content(detail(&name, &value)),
                    )
                }),
        );
        fields
    }
}
