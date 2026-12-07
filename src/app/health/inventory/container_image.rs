use super::{
    container_consumers::{Labels, List},
    *,
};

pub(super) fn picker(
    details: &ContainerDetails,
    visit: &Arc<()>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Option<KeyedView> {
    let image = details.pinned_image()?;
    let visit = visit.clone();
    Some(KeyedView::new(
        "inspect-image",
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| {
                message(Action::OpenContainerImage(visit.clone(), image.clone()))
            }))
            .content("Inspect image"),
    ))
}

pub(super) struct Panel {
    visit: Arc<()>,
    id: DockerImageId,
    reference: Option<String>,
    requested: bool,
    show_consumers: bool,
    snapshot: Option<DockerImageDetails>,
    error: Option<String>,
    consumers: Option<DockerImageConsumers>,
    consumers_error: Option<String>,
    list: List,
}

impl Panel {
    pub fn new(id: DockerImageId, container: Option<ContainerId>, reference: Option<&str>) -> Self {
        Self {
            visit: Arc::new(()),
            id,
            reference: reference
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            requested: true,
            show_consumers: false,
            snapshot: None,
            error: None,
            consumers: None,
            consumers_error: None,
            list: List::new(container),
        }
    }

    pub fn title(&self) -> &'static str {
        if self.show_consumers {
            "Containers using this image"
        } else {
            "Docker image details"
        }
    }

    pub fn refresh_label(&self) -> &'static str {
        if self.show_consumers {
            "Refresh image containers"
        } else {
            "Refresh Docker image"
        }
    }

    pub fn showing_consumers(&self) -> bool {
        self.show_consumers
    }

    pub fn open_consumers(&mut self, visit: &Arc<()>) {
        if Arc::ptr_eq(&self.visit, visit)
            && !self.show_consumers
            && self.snapshot.is_some()
            && self.error.is_none()
        {
            self.show_consumers = true;
            self.requested = self.consumers.is_none();
        }
    }

    pub fn close_consumers(&mut self) -> bool {
        if !self.show_consumers {
            return false;
        }
        self.show_consumers = false;
        self.requested = false;
        true
    }

    pub fn refresh(&mut self) {
        self.requested = true;
    }

    pub fn next_request(&mut self) -> Option<Request> {
        std::mem::take(&mut self.requested).then(|| {
            if self.show_consumers {
                Request::ImageConsumers(self.id.clone())
            } else {
                Request::ContainerImage(self.id.clone())
            }
        })
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        match (request, result) {
            (Request::ContainerImage(id), Ok(Data::ContainerImage(snapshot)))
                if id == &self.id && !self.show_consumers =>
            {
                self.snapshot = Some(*snapshot);
                self.error = None;
            }
            (Request::ContainerImage(id), Err(error)) if id == &self.id && !self.show_consumers => {
                self.error = Some(error);
            }
            (Request::ImageConsumers(id), Ok(Data::ImageConsumers(snapshot)))
                if id == &self.id && self.show_consumers =>
            {
                self.list.clamp_page(&snapshot.rows);
                self.consumers = Some(*snapshot);
                self.consumers_error = None;
            }
            (Request::ImageConsumers(id), Err(error)) if id == &self.id && self.show_consumers => {
                self.consumers_error = Some(error);
            }
            _ => {}
        }
    }

    pub fn has_filter(&self) -> bool {
        self.show_consumers && self.consumers.is_some()
    }

    pub fn edit_consumers(
        &mut self,
        visit: &Arc<()>,
        edit: container_consumers::Edit,
        can_open: bool,
    ) -> Option<(ContainerId, String)> {
        let consumers = self.consumers.as_ref()?;
        if !self.show_consumers || !Arc::ptr_eq(&self.visit, visit) {
            return None;
        }
        use container_consumers::Edit;
        match edit {
            Edit::Filter(query) => self.list.set_filter(query),
            Edit::Page(page) => self.list.set_page(page, &consumers.rows),
            Edit::Inspect(id) if can_open && self.consumers_error.is_none() => {
                return self
                    .list
                    .peer_name(&consumers.rows, &id)
                    .map(|name| (id, name));
            }
            Edit::Inspect(_) => {}
        }
        None
    }

    pub fn fields(
        &self,
        pending: bool,
        can_navigate: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut fields = vec![KeyedView::new(
            "image-id",
            caption(&format!("Image ID · {}", self.id.as_str())).is_text_selection_enabled(true),
        )];
        if self.show_consumers {
            self.consumer_fields(&mut fields, pending, can_navigate, ctx);
        } else {
            self.details_fields(&mut fields, pending, ctx);
        }
        fields
    }

    fn details_fields(
        &self,
        fields: &mut Vec<KeyedView>,
        pending: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        if self.requested || pending {
            fields.push(KeyedView::new(
                "image-loading",
                caption("Reading Docker image…"),
            ));
        }
        if let Some(error) = &self.error {
            fields.push(error_field(error, self.snapshot.is_some()));
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let mut metadata = Vec::new();
        if let Some(reference) = &self.reference {
            metadata.push(format!("Requested reference · {reference}"));
        }
        let platform = [
            snapshot.os.as_deref(),
            snapshot.architecture.as_deref(),
            snapshot.variant.as_deref(),
        ]
        .into_iter()
        .flatten()
        .filter(|field| !field.is_empty())
        .collect::<Vec<_>>()
        .join("/");
        if !platform.is_empty() {
            metadata.push(format!("Platform · {platform}"));
        }
        if let Some(size) = snapshot.size_bytes() {
            metadata.push(format!("Image size · {}", bytes(size)));
        }
        if let Some(created) = snapshot.created_at() {
            metadata.push(format!("Created · {}", inspection::local_time(created)));
        }
        if let Some(layers) = &snapshot.layers {
            metadata.push(format!("Filesystem layers · {}", layers.len()));
        }
        fields.extend([
            inspection::group(
                "docker-image",
                "Metadata",
                metadata,
                "No image metadata reported",
            ),
            inspection::group(
                "docker-image",
                "Local tags",
                names(&snapshot.tags),
                "No local tags reported",
            ),
            inspection::group(
                "docker-image",
                "Registry digests",
                names(&snapshot.digests),
                "No registry digests reported",
            ),
        ]);
        if let Some(layers) = snapshot.layers.as_ref().filter(|layers| !layers.is_empty()) {
            let lines = layers
                .iter()
                .enumerate()
                .map(|(index, digest)| {
                    format!("{} · {}", index + 1, diagnostics::safe_text(digest))
                })
                .collect::<Vec<_>>()
                .join("\n");
            fields.push(KeyedView::new(
                "filesystem-layers",
                Expander::new()
                    .automation_name("Filesystem layer IDs")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .slots([
                        SlotView::new(ExpanderSlot::Header, caption("Filesystem layer IDs")),
                        SlotView::new(
                            ExpanderSlot::Content,
                            caption(&lines).is_text_selection_enabled(true),
                        ),
                    ]),
            ));
        }
        let visit = self.visit.clone();
        fields.push(KeyedView::new(
            "image-consumers",
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!pending && self.error.is_none())
                .on_click(ctx.callback(move |_| message(Action::OpenImageConsumers(visit.clone()))))
                .content("Containers using this image"),
        ));
    }

    fn consumer_fields(
        &self,
        fields: &mut Vec<KeyedView>,
        pending: bool,
        can_navigate: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        if self.requested || pending {
            fields.push(KeyedView::new(
                "image-consumers-loading",
                caption("Verifying container image IDs…"),
            ));
        }
        if let Some(error) = &self.consumers_error {
            fields.push(error_field(error, self.consumers.is_some()));
        }
        let Some(consumers) = &self.consumers else {
            return;
        };
        if consumers.checked < consumers.candidates {
            fields.push(KeyedView::new(
                "image-consumer-coverage",
                caption(&format!(
                    "Checked {} of {} candidate containers",
                    consumers.checked, consumers.candidates
                )),
            ));
        }
        let visit = self.visit.clone();
        fields.extend(self.list.fields(
            &consumers.rows,
            can_navigate && !pending && self.consumers_error.is_none(),
            Labels {
                filter: "Filter Docker image containers",
                rows: "containers using this image",
            },
            move |edit| Action::ContainerConsumers(visit.clone(), edit),
            ctx,
        ));
    }
}

fn names(values: &Option<Vec<String>>) -> Vec<String> {
    let mut lines: Vec<_> = values
        .iter()
        .flatten()
        .filter(|value| !value.is_empty())
        .cloned()
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

fn error_field(error: &str, previous: bool) -> KeyedView {
    let prefix = if previous { "Previous result · " } else { "" };
    KeyedView::new(
        "image-error",
        caption(&format!("{prefix}{}", triage::display_output(error))),
    )
}
