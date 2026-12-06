use super::*;
use std::collections::BTreeMap;

pub enum Edit {
    Filter(String),
    Page(usize),
    Inspect(ContainerId),
}

pub(super) fn picker(
    details: &ContainerDetails,
    visit: &Arc<()>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Option<KeyedView> {
    let choices: BTreeMap<_, _> = details
        .mounts
        .iter()
        .filter_map(|mount| {
            let name = mount.volume_name()?;
            Some((name.as_str().to_owned(), name))
        })
        .collect();
    let visit = visit.clone();
    container_details::attachment_picker(
        "inspect-volume",
        "Inspect volume",
        choices.into_iter().collect(),
        enabled,
        move |name| Action::OpenContainerVolume(visit.clone(), name),
        ctx,
    )
}

pub(super) struct Panel {
    pub visit: Arc<()>,
    pub target: DockerVolumeTarget,
    pub requested: bool,
    bindings: Vec<String>,
    snapshot: Option<DockerVolumeDetails>,
    error: Option<String>,
    query: String,
    page: usize,
}

impl Panel {
    pub fn new(
        name: DockerVolumeName,
        container: ContainerId,
        details: &ContainerDetails,
    ) -> Option<Self> {
        let matching = details
            .mounts
            .iter()
            .filter(|mount| mount.volume_name().as_ref() == Some(&name));
        let driver = matching.clone().find_map(|mount| mount.driver.as_deref());
        let bindings: Vec<_> = matching
            .map(|mount| {
                format!(
                    "{} · {}",
                    mount.destination,
                    container_details::mount_mode(mount.read_write)
                )
            })
            .collect();
        if bindings.is_empty() {
            return None;
        }
        Some(Self {
            visit: Arc::new(()),
            target: DockerVolumeTarget::new(name, container, driver),
            requested: true,
            bindings,
            snapshot: None,
            error: None,
            query: String::new(),
            page: 0,
        })
    }

    pub fn finish(&mut self, result: Result<DockerVolumeDetails, String>) {
        match result {
            Ok(snapshot) => {
                self.target.remember(&snapshot);
                self.snapshot = Some(snapshot);
                self.error = None;
                self.set_page(self.page);
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn has_filter(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn set_filter(&mut self, query: String) {
        if self.query != query {
            self.query = query;
            self.page = 0;
        }
    }

    pub fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matches().len().saturating_sub(1) / PAGE);
    }

    pub fn peer_name(&self, id: &ContainerId) -> Option<String> {
        if id == &self.target.container || self.error.is_some() {
            return None;
        }
        self.matches()
            .into_iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .find(|row| &row.id == id)
            .map(|row| row.name.clone())
    }

    fn matches(&self) -> Vec<&Container> {
        let terms: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.containers)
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
        pending: bool,
        can_navigate: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = vec![
            KeyedView::new(
                "volume-name",
                detail(self.target.name.as_str(), "Docker volume"),
            ),
            inspection::group("docker-volume", "Attached here", self.bindings.clone(), ""),
        ];
        if self.requested || pending {
            fields.push(KeyedView::new(
                "volume-loading",
                caption("Reading Docker volume…"),
            ));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "volume-error",
                caption(&format!("{prefix}{}", triage::display_output(error),)),
            ));
        }
        let Some(snapshot) = &self.snapshot else {
            return fields;
        };
        let mut configuration = vec![format!("Driver · {}", snapshot.driver)];
        for (label, value) in [
            ("Scope", &snapshot.scope),
            ("Mountpoint", &snapshot.mountpoint),
        ] {
            if let Some(value) = value.as_deref().filter(|value| !value.is_empty()) {
                configuration.push(format!("{label} · {value}"));
            }
        }
        if let Some(created) = snapshot.created_at() {
            configuration.push(format!("Created · {}", inspection::local_time(created)));
        }
        let visit = self.visit.clone();
        let rows = self.matches();
        fields.extend([
            inspection::group("docker-volume", "Configuration", configuration, ""),
            KeyedView::new(
                "volume-consumer-filter",
                TextBox::new()
                    .automation_name("Filter Docker volume consumers")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by container, status, image, or project")
                    .text(&self.query)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::ContainerVolume(visit.clone(), Edit::Filter(query)))
                    })),
            ),
            KeyedView::new(
                "volume-consumer-total",
                caption(&format!(
                    "{} of {} attached containers",
                    rows.len(),
                    snapshot.containers.len()
                )),
            ),
        ]);
        let pages = rows.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::ContainerVolume(visit.clone(), Edit::Page(page)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "volume-consumer-pages",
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
                    let current = row.id == self.target.container;
                    let name = diagnostics::safe_text(&row.name);
                    let mut parts = vec![row.status.as_str(), row.image.as_str()];
                    if current {
                        parts.push("Current container");
                    }
                    if let Some(compose) = &row.compose {
                        parts.push(&compose.project);
                        parts.extend(compose.service.as_deref());
                    }
                    let summary = diagnostics::safe_text(&parts.join(" · "));
                    let content = detail(&name, &summary);
                    let view = if current {
                        content
                    } else {
                        let visit = self.visit.clone();
                        let id = row.id.clone();
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .is_enabled(can_navigate && !pending && self.error.is_none())
                            .automation_name(format!("Inspect container {name}"))
                            .on_click(ctx.callback(move |_| {
                                message(Action::ContainerVolume(
                                    visit.clone(),
                                    Edit::Inspect(id.clone()),
                                ))
                            }))
                            .content(content)
                    };
                    KeyedView::new(row.id.full(), view)
                }),
        );
        fields
    }
}
