use super::*;

#[derive(Clone, Eq, PartialEq)]
pub enum DiskEntry {
    Container(ContainerId),
    Image(DockerImageId),
    Volume {
        name: DockerVolumeName,
        driver: String,
    },
}

impl DiskEntry {
    fn id(&self) -> &str {
        match self {
            Self::Container(id) => id.full(),
            Self::Image(id) => id.as_str(),
            Self::Volume { name, .. } => name.as_str(),
        }
    }
}

pub(super) struct Ranked {
    pub(super) reading: Reading<Snapshot>,
    scope: Scope,
    query: String,
    only_unreferenced: bool,
    page: usize,
}

pub(super) struct Snapshot {
    sampled: chrono::DateTime<chrono::Utc>,
    rows: Vec<Row>,
}

struct Row {
    entry: DiskEntry,
    name: String,
    summary: String,
    search: String,
    unreferenced: bool,
}

impl From<DockerContainerDiskUsage> for Snapshot {
    fn from(snapshot: DockerContainerDiskUsage) -> Self {
        Self {
            sampled: snapshot.sampled,
            rows: snapshot
                .rows
                .into_iter()
                .map(|row| {
                    let search = [
                        row.name.as_str(),
                        row.id.full(),
                        &row.image,
                        &row.state,
                        &row.status,
                    ]
                    .join(" ")
                    .to_lowercase();
                    let size = row.size.as_deref().unwrap_or("Unavailable");
                    let status = diagnostics::safe_text(&row.status);
                    let image = diagnostics::safe_text(&row.image);
                    Row {
                        entry: DiskEntry::Container(row.id),
                        name: row.name,
                        summary: format!("Writable layer · {size}\n{status} · {image}"),
                        search,
                        unreferenced: false,
                    }
                })
                .collect(),
        }
    }
}

impl From<DockerImageDiskUsage> for Snapshot {
    fn from(snapshot: DockerImageDiskUsage) -> Self {
        Self {
            sampled: snapshot.sampled,
            rows: snapshot.rows.into_iter().map(|row| {
                let search = format!("{} {}", row.name, row.id.as_str()).to_lowercase();
                let unique = row.unique.as_deref().unwrap_or("Unavailable");
                let shared = row.shared.as_deref().unwrap_or("Unavailable");
                let size = row.size.as_deref().unwrap_or("Unavailable");
                let containers = row.containers.map_or_else(|| "Unavailable".into(), |count| count.to_string());
                Row {
                    entry: DiskEntry::Image(row.id),
                    name: row.name,
                    summary: format!("Unique · {unique}\nShared · {shared} · Total · {size}\nContainers · {containers}"),
                    search,
                    unreferenced: false,
                }
            }).collect(),
        }
    }
}

impl From<DockerVolumeDiskUsage> for Snapshot {
    fn from(snapshot: DockerVolumeDiskUsage) -> Self {
        Self {
            sampled: snapshot.sampled,
            rows: snapshot
                .rows
                .into_iter()
                .map(|row| {
                    let name = row.name.as_str().to_owned();
                    let search = format!("{name} {}", row.driver).to_lowercase();
                    let size = row.size.as_deref().unwrap_or("Unavailable");
                    let references = row
                        .references
                        .map_or_else(|| "Unavailable".into(), |count| count.to_string());
                    let driver = diagnostics::safe_text(&row.driver);
                    Row {
                        entry: DiskEntry::Volume {
                            name: row.name,
                            driver: row.driver,
                        },
                        name,
                        summary: format!(
                            "Size · {size} · References · {references}\nDriver · {driver}"
                        ),
                        search,
                        unreferenced: row.references == Some(0),
                    }
                })
                .collect(),
        }
    }
}

impl Ranked {
    pub fn new(scope: Scope) -> Self {
        Self {
            scope,
            reading: Reading::new(),
            query: String::new(),
            only_unreferenced: false,
            page: 0,
        }
    }

    pub fn accept(&mut self, snapshot: Snapshot) {
        let count = self.matches(&snapshot.rows).len();
        self.page = self.page.min(count.saturating_sub(1) / PAGE);
        self.reading.accept(snapshot);
    }

    pub fn edit(&mut self, edit: Edit, pending: bool) -> Option<(DiskEntry, String)> {
        let snapshot = self.reading.snapshot.as_ref()?;
        match edit {
            Edit::Filter(query) if self.query != query => {
                self.query = query;
                self.page = 0;
            }
            Edit::OnlyUnreferenced(enabled)
                if matches!(self.scope, Scope::Volumes) && self.only_unreferenced != enabled =>
            {
                self.only_unreferenced = enabled;
                self.page = 0;
            }
            Edit::Page(page) => {
                self.page = page.min(self.matches(&snapshot.rows).len().saturating_sub(1) / PAGE);
            }
            Edit::Inspect(entry) if !pending => {
                return self
                    .matches(&snapshot.rows)
                    .into_iter()
                    .skip(self.page * PAGE)
                    .take(PAGE)
                    .find(|row| row.entry == entry)
                    .map(|row| (entry, row.name.clone()));
            }
            _ => {}
        }
        None
    }

    fn matches<'a>(&self, rows: &'a [Row]) -> Vec<&'a Row> {
        let terms: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        rows.iter()
            .filter(|row| {
                (!self.only_unreferenced || row.unreferenced)
                    && terms.iter().all(|term| row.search.contains(term))
            })
            .collect()
    }

    pub fn fields(
        &self,
        loading: bool,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let (loading_text, filter_label, placeholder, noun, ordering) = match self.scope {
            Scope::Containers => (
                "Reading container writable layers…",
                "Filter container disk usage",
                "Filter by container, image, or state",
                "containers",
                "Largest writable layers first",
            ),
            Scope::Images => (
                "Reading image disk usage…",
                "Filter image disk usage",
                "Filter by image tag or ID",
                "images",
                "Largest unique sizes first",
            ),
            Scope::Volumes => (
                "Reading volume disk usage…",
                "Filter volume disk usage",
                "Filter by volume name or driver",
                "volumes",
                "Largest sizes first",
            ),
        };
        let mut fields = self.reading.status(loading, loading_text);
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
                "disk-ranked-filter",
                TextBox::new()
                    .automation_name(filter_label)
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text(placeholder)
                    .text(&self.query)
                    .on_text_changed(ctx.callback(move |query| filter(Edit::Filter(query)))),
            ),
        ]);
        if matches!(self.scope, Scope::Volumes) {
            let toggle = act.clone();
            fields.push(KeyedView::new(
                "disk-ranked-unreferenced",
                CheckBox::new()
                    .automation_name("Unreferenced only")
                    .is_checked(self.only_unreferenced)
                    .on_is_checked_changed(
                        ctx.callback(move |enabled| toggle(Edit::OnlyUnreferenced(enabled))),
                    )
                    .content("Unreferenced only"),
            ));
        }
        fields.push(KeyedView::new(
            "disk-ranked-count",
            caption(&format!(
                "{} of {} {noun} · {ordering}",
                rows.len(),
                snapshot.rows.len()
            )),
        ));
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
                "disk-ranked-pages",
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
                    let (entry, label) = match &row.entry {
                        DiskEntry::Container(id) => (
                            DiskEntry::Container(id.clone()),
                            format!("Inspect container {name}"),
                        ),
                        DiskEntry::Image(id) => (
                            DiskEntry::Image(id.clone()),
                            format!("Inspect image {name}"),
                        ),
                        DiskEntry::Volume { .. } => {
                            (row.entry.clone(), format!("Inspect volume {name}"))
                        }
                    };
                    let act = act.clone();
                    KeyedView::new(
                        row.entry.id(),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .automation_name(label)
                            .is_enabled(!loading)
                            .on_click(ctx.callback(move |_| act(Edit::Inspect(entry.clone()))))
                            .content(detail(&name, &row.summary)),
                    )
                }),
        );
        fields
    }
}
