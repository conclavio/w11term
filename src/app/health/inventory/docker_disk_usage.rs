use super::*;

mod container_layers;

pub(super) const TITLE: &str = "Docker disk usage";
pub(super) const CONTAINERS_TITLE: &str = "Container disk usage";

pub enum Edit {
    OpenContainers,
    Filter(String),
    Page(usize),
    Inspect(ContainerId),
}

pub(super) struct Panel {
    visit: Arc<()>,
    requested: bool,
    showing_containers: bool,
    summary: Reading<DockerDiskUsage>,
    containers: container_layers::Layers,
}

struct Reading<T> {
    snapshot: Option<T>,
    error: Option<String>,
}

impl<T> Reading<T> {
    fn new() -> Self {
        Self {
            snapshot: None,
            error: None,
        }
    }

    fn accept(&mut self, snapshot: T) {
        self.snapshot = Some(snapshot);
        self.error = None;
    }

    fn status(&self, loading: bool, label: &str) -> Vec<KeyedView> {
        let mut fields = Vec::new();
        if loading {
            fields.push(KeyedView::new("docker-disk-loading", caption(label)));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "docker-disk-error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        fields
    }
}

impl Panel {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            showing_containers: false,
            summary: Reading::new(),
            containers: container_layers::Layers::new(),
        }
    }

    pub fn showing_containers(&self) -> bool {
        self.showing_containers
    }

    pub fn has_filter(&self) -> bool {
        self.showing_containers && self.containers.reading.snapshot.is_some()
    }

    pub fn close_containers(&mut self) -> bool {
        if !self.showing_containers {
            return false;
        }
        self.showing_containers = false;
        self.requested = false;
        self.visit = Arc::new(());
        true
    }

    pub fn refresh(&mut self) {
        self.requested = true;
    }

    pub fn next_request(&mut self) -> Option<Request> {
        std::mem::take(&mut self.requested).then_some(if self.showing_containers {
            Request::DockerContainerDiskUsage
        } else {
            Request::DockerDiskUsage
        })
    }

    pub fn edit(
        &mut self,
        visit: &Arc<()>,
        edit: Edit,
        pending: bool,
    ) -> Option<(ContainerId, String)> {
        if !Arc::ptr_eq(&self.visit, visit) {
            return None;
        }
        if self.showing_containers {
            return self.containers.edit(edit, pending);
        }
        if matches!(edit, Edit::OpenContainers) && !pending && self.summary.snapshot.is_some() {
            self.showing_containers = true;
            self.requested = self.containers.reading.snapshot.is_none();
            self.visit = Arc::new(());
        }
        None
    }

    fn error(&mut self) -> &mut Option<String> {
        if self.showing_containers {
            &mut self.containers.reading.error
        } else {
            &mut self.summary.error
        }
    }

    pub fn clear_error(&mut self) {
        *self.error() = None;
    }

    pub fn finish(&mut self, result: Result<Data, String>) {
        match result {
            Ok(Data::DockerDiskUsage(snapshot)) => self.summary.accept(snapshot),
            Ok(Data::DockerContainerDiskUsage(snapshot)) => self.containers.accept(snapshot),
            Err(error) => *self.error() = Some(error),
            _ => {}
        }
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let loading = self.requested || pending;
        if self.showing_containers {
            return self.containers.fields(loading, &self.visit, ctx);
        }
        let mut fields = self.summary.status(loading, "Reading Docker disk usage…");
        if let Some(snapshot) = &self.summary.snapshot {
            fields.push(sampled_at(snapshot.sampled));
            fields.extend(snapshot.rows.iter().map(|row| {
                let counts = format!("{} total · {} active", row.total, row.active);
                let size = format!("{} used · {} reclaimable", row.size, row.reclaimable);
                let content = detail(&row.category, &format!("{counts}\n{size}"));
                let view = if row.category == "Containers" {
                    let visit = self.visit.clone();
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .automation_name("Container writable layers")
                        .is_enabled(!loading)
                        .on_click(ctx.callback(move |_| {
                            message(Action::DockerDiskUsage(visit.clone(), Edit::OpenContainers))
                        }))
                        .content(content)
                        .tooltip_with(title_tools::below("View container writable layers"))
                } else {
                    content
                };
                KeyedView::new(row.category.as_str(), view)
            }));
        }
        fields
    }
}

fn sampled_at(sampled: chrono::DateTime<chrono::Utc>) -> KeyedView {
    KeyedView::new(
        "docker-disk-time",
        caption(&format!("Sampled · {}", inspection::local_time(sampled))),
    )
}
