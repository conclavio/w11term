use super::*;

mod ranked;
pub use ranked::DiskEntry;

pub(super) const TITLE: &str = "Docker disk usage";

#[derive(Clone, Copy)]
pub enum Scope {
    Containers,
    Images,
}

pub enum Edit {
    Open(Scope),
    Filter(String),
    Page(usize),
    Inspect(DiskEntry),
}

pub(super) struct Panel {
    visit: Arc<()>,
    requested: bool,
    scope: Option<Scope>,
    summary: Reading<DockerDiskUsage>,
    containers: ranked::Ranked,
    images: ranked::Ranked,
    image: Option<container_image::Panel>,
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
            scope: None,
            summary: Reading::new(),
            containers: ranked::Ranked::new(Scope::Containers),
            images: ranked::Ranked::new(Scope::Images),
            image: None,
        }
    }

    pub fn title(&self) -> &'static str {
        if let Some(image) = &self.image {
            return image.title();
        }
        match self.scope {
            Some(Scope::Containers) => "Container disk usage",
            Some(Scope::Images) => "Image disk usage",
            None => TITLE,
        }
    }

    pub fn refresh_label(&self) -> &'static str {
        if let Some(image) = &self.image {
            return image.refresh_label();
        }
        match self.scope {
            Some(Scope::Containers) => "Refresh container disk usage",
            Some(Scope::Images) => "Refresh image disk usage",
            None => "Refresh Docker disk usage",
        }
    }

    pub fn back_label(&self) -> &'static str {
        if let Some(image) = &self.image {
            return if image.showing_consumers() {
                "Back to image details"
            } else {
                "Back to image disk usage"
            };
        }
        if self.scope.is_some() {
            "Back to Docker disk usage"
        } else {
            "Back to containers"
        }
    }

    pub fn inspection_back_label(&self) -> &'static str {
        if self
            .image
            .as_ref()
            .is_some_and(container_image::Panel::showing_consumers)
        {
            "Back to image containers"
        } else {
            "Back to container disk usage"
        }
    }

    pub fn has_filter(&self) -> bool {
        if let Some(image) = &self.image {
            return image.has_filter();
        }
        self.scope
            .is_some_and(|scope| self.ranked(scope).reading.snapshot.is_some())
    }

    pub fn close_subview(&mut self) -> bool {
        if let Some(image) = &mut self.image {
            if !image.close_consumers() {
                self.image = None;
            }
        } else if self.scope.take().is_none() {
            return false;
        }
        self.requested = false;
        self.visit = Arc::new(());
        true
    }

    pub fn refresh(&mut self) {
        if let Some(image) = &mut self.image {
            image.refresh();
        } else {
            self.requested = true;
        }
    }

    pub fn next_request(&mut self) -> Option<Request> {
        if let Some(image) = &mut self.image {
            return image.next_request();
        }
        std::mem::take(&mut self.requested).then_some(match self.scope {
            Some(Scope::Containers) => Request::DockerContainerDiskUsage,
            Some(Scope::Images) => Request::DockerImageDiskUsage,
            None => Request::DockerDiskUsage,
        })
    }

    pub fn edit(
        &mut self,
        visit: &Arc<()>,
        edit: Edit,
        pending: bool,
    ) -> Option<(ContainerId, String)> {
        if self.image.is_some() || !Arc::ptr_eq(&self.visit, visit) {
            return None;
        }
        if let Some(scope) = self.scope {
            let (entry, name) = self.ranked_mut(scope).edit(edit, pending)?;
            match entry {
                DiskEntry::Container(id) => return Some((id, name)),
                DiskEntry::Image(id) => {
                    self.image = Some(container_image::Panel::new(id, None, None))
                }
            }
        } else if let Edit::Open(scope) = edit
            && !pending
            && self.summary.snapshot.is_some()
        {
            self.scope = Some(scope);
            self.requested = self.ranked(scope).reading.snapshot.is_none();
            self.visit = Arc::new(());
        }
        None
    }

    pub fn open_image_consumers(&mut self, visit: &Arc<()>) {
        if let Some(image) = &mut self.image {
            image.open_consumers(visit);
        }
    }

    pub fn edit_image_consumers(
        &mut self,
        visit: &Arc<()>,
        edit: container_consumers::Edit,
        can_open: bool,
    ) -> Option<(ContainerId, String)> {
        self.image.as_mut()?.edit_consumers(visit, edit, can_open)
    }

    fn ranked(&self, scope: Scope) -> &ranked::Ranked {
        match scope {
            Scope::Containers => &self.containers,
            Scope::Images => &self.images,
        }
    }

    fn ranked_mut(&mut self, scope: Scope) -> &mut ranked::Ranked {
        match scope {
            Scope::Containers => &mut self.containers,
            Scope::Images => &mut self.images,
        }
    }

    fn error(&mut self) -> &mut Option<String> {
        if let Some(scope) = self.scope {
            &mut self.ranked_mut(scope).reading.error
        } else {
            &mut self.summary.error
        }
    }

    pub fn clear_error(&mut self) {
        if self.image.is_none() {
            *self.error() = None;
        }
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        if let Some(image) = &mut self.image {
            image.finish(request, result);
            return;
        }
        match result {
            Ok(Data::DockerDiskUsage(snapshot)) => self.summary.accept(snapshot),
            Ok(Data::DockerContainerDiskUsage(snapshot)) => self.containers.accept(snapshot.into()),
            Ok(Data::DockerImageDiskUsage(snapshot)) => self.images.accept(snapshot.into()),
            Err(error) => *self.error() = Some(error),
            _ => {}
        }
    }

    pub fn fields(
        &self,
        pending: bool,
        can_navigate: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        if let Some(image) = &self.image {
            return image.fields(pending, can_navigate, ctx);
        }
        let loading = self.requested || pending;
        if let Some(scope) = self.scope {
            return self.ranked(scope).fields(loading, &self.visit, ctx);
        }
        let mut fields = self.summary.status(loading, "Reading Docker disk usage…");
        if let Some(snapshot) = &self.summary.snapshot {
            fields.push(sampled_at(snapshot.sampled));
            fields.extend(snapshot.rows.iter().map(|row| {
                let counts = format!("{} total · {} active", row.total, row.active);
                let size = format!("{} used · {} reclaimable", row.size, row.reclaimable);
                let content = detail(&row.category, &format!("{counts}\n{size}"));
                let scope = match row.category.as_str() {
                    "Containers" => Some((Scope::Containers, "Container writable layers")),
                    "Images" => Some((Scope::Images, "Image disk usage")),
                    _ => None,
                };
                let view = if let Some((scope, label)) = scope {
                    let visit = self.visit.clone();
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .automation_name(label)
                        .is_enabled(!loading)
                        .on_click(ctx.callback(move |_| {
                            message(Action::DockerDiskUsage(visit.clone(), Edit::Open(scope)))
                        }))
                        .content(content)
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
