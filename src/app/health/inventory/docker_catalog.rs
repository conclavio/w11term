use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Network,
    Volume,
    Image,
}

impl Kind {
    fn singular(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Volume => "volume",
            Self::Image => "image",
        }
    }

    fn plural(self) -> &'static str {
        match self {
            Self::Network => "networks",
            Self::Volume => "volumes",
            Self::Image => "images",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Id {
    Network(DockerNetworkId),
    Volume(DockerVolumeName),
    Image(DockerImageId),
}

impl Id {
    fn as_str(&self) -> &str {
        match self {
            Self::Network(id) => id.full(),
            Self::Volume(name) => name.as_str(),
            Self::Image(id) => id.as_str(),
        }
    }
}

pub enum Edit {
    Filter(String),
    ResourceKind(Kind),
    UntaggedOnly(bool),
    Page(usize),
    Open(Id),
}

enum Row {
    Network(DockerNetworkRow),
    Volume(DockerVolumeRow),
    Image(DockerImageRow),
}

impl Row {
    fn kind(&self) -> Kind {
        match self {
            Self::Network(_) => Kind::Network,
            Self::Volume(_) => Kind::Volume,
            Self::Image(_) => Kind::Image,
        }
    }

    fn id(&self) -> Id {
        match self {
            Self::Network(row) => Id::Network(row.id.clone()),
            Self::Volume(row) => Id::Volume(row.name.clone()),
            Self::Image(row) => Id::Image(row.id.clone()),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Network(row) if !row.name.is_empty() => &row.name,
            Self::Network(row) => row.id.full(),
            Self::Volume(row) => row.name.as_str(),
            Self::Image(row) => row.references().next().unwrap_or(row.id.as_str()),
        }
    }

    fn display_name(&self, query: &str) -> String {
        if let Self::Image(row) = self {
            let selected = row.references().find(|reference| {
                let reference = reference.to_lowercase();
                query
                    .split_whitespace()
                    .any(|term| reference.contains(term))
            });
            return selected.or_else(|| row.references().next()).map_or_else(
                || format!("Untagged image · {}", short_image_id(&row.id)),
                diagnostics::safe_text,
            );
        }
        diagnostics::safe_text(self.name())
    }

    fn fields(&self) -> [&str; 6] {
        match self {
            Self::Network(row) => [
                self.name(),
                row.id.full(),
                &row.driver,
                &row.scope,
                &row.compose_project,
                &row.compose_network,
            ],
            Self::Volume(row) => [
                self.name(),
                "",
                &row.driver,
                &row.scope,
                &row.compose_project,
                &row.compose_volume,
            ],
            Self::Image(row) => [self.name(), row.id.as_str(), "", "", "", ""],
        }
    }

    fn matches(&self, mut terms: std::str::SplitWhitespace<'_>) -> bool {
        if terms.clone().next().is_none() {
            return true;
        }
        if let Self::Image(row) = self {
            return terms.all(|term| {
                row.id.as_str().contains(term)
                    || row
                        .references()
                        .any(|reference| reference.to_lowercase().contains(term))
            });
        }
        let haystack = self.fields().join(" ").to_lowercase();
        terms.all(|term| haystack.contains(term))
    }

    fn subtitle(&self) -> String {
        if let Self::Image(row) = self {
            let tags = row.tags.len();
            let digests = row.digests.len();
            let tag_label = match tags {
                0 => "Untagged".to_owned(),
                1 => "1 tag".to_owned(),
                _ => format!("{tags} tags"),
            };
            let digest_label = if digests == 1 { "digest" } else { "digests" };
            return format!(
                "{} · {tag_label} · {digests} {digest_label}",
                short_image_id(&row.id)
            );
        }
        let [_, id, driver, scope, project, alias] = self.fields();
        if matches!(self, Self::Network(_)) {
            let short_id = id.get(..12).unwrap_or(id);
            let mut summary = format!("{driver} · {scope} · {short_id}");
            if !project.is_empty() {
                summary.push_str(" · Compose ");
                summary.push_str(project);
            }
            if !alias.is_empty() {
                summary.push_str(" · Network ");
                summary.push_str(alias);
            }
            return summary;
        }
        let mut parts = Vec::new();
        if !driver.is_empty() {
            parts.push(format!("Driver {driver}"));
        }
        if !scope.is_empty() {
            parts.push(format!("Scope {scope}"));
        }
        if !project.is_empty() {
            parts.push(format!("Compose {project}"));
        }
        if !alias.is_empty() {
            parts.push(format!("Volume {alias}"));
        }
        parts.join(" · ")
    }

    fn open(&self) -> Detail {
        match self {
            Self::Network(row) => Detail::Network(container_network::Panel::new(
                row.id.clone(),
                row.name.clone(),
                None,
            )),
            Self::Volume(row) => Detail::Volume(container_volume::Panel::from_catalog(row)),
            Self::Image(row) => {
                Detail::Image(container_image::Panel::new(row.id.clone(), None, None))
            }
        }
    }
}

fn short_image_id(id: &DockerImageId) -> &str {
    &id.as_str()[.."sha256:".len() + 12]
}

enum Detail {
    Network(container_network::Panel),
    Volume(container_volume::Panel),
    Image(container_image::Panel),
}

enum Origin {
    Containers,
    ActivityDetails,
    ActivityVolume(DockerVolumeName),
    ComposeProject(String),
}

struct ComposeReport {
    checked: usize,
    candidates: usize,
    moved: usize,
    unresolved: usize,
    usage: HashMap<Id, ComposeResourceUse>,
}

impl ComposeReport {
    fn separate(resources: ComposeResources) -> (Vec<Row>, Self) {
        let rows_with_usage = resources
            .networks
            .into_iter()
            .map(|(row, usage)| (Row::Network(row), usage))
            .chain(
                resources
                    .volumes
                    .into_iter()
                    .map(|(row, usage)| (Row::Volume(row), usage)),
            );
        let mut rows = Vec::new();
        let mut usage = HashMap::new();
        for (row, links) in rows_with_usage {
            usage.insert(row.id(), links);
            rows.push(row);
        }
        (
            rows,
            Self {
                checked: resources.checked,
                candidates: resources.candidates,
                moved: resources.moved,
                unresolved: resources.unresolved,
                usage,
            },
        )
    }

    fn caption(&self) -> String {
        let mut text = format!(
            "{} of {} project containers checked",
            self.checked, self.candidates
        );
        if self.moved > 0 {
            text.push_str(&format!(" · {} with a changed project label", self.moved));
        }
        if self.unresolved > 0 {
            let noun = if self.unresolved == 1 {
                "attachment"
            } else {
                "attachments"
            };
            text.push_str(&format!(" · {} unresolved {noun}", self.unresolved));
        }
        text
    }
}

pub(super) struct Panel {
    kind: Kind,
    origin: Origin,
    visit: Arc<()>,
    requested: bool,
    snapshot: Option<Vec<Row>>,
    compose_report: Option<ComposeReport>,
    error: Option<String>,
    query: String,
    untagged_only: bool,
    page: usize,
    detail: Option<Detail>,
}

impl Panel {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            origin: Origin::Containers,
            visit: Arc::new(()),
            requested: true,
            snapshot: None,
            compose_report: None,
            error: None,
            query: String::new(),
            untagged_only: false,
            page: 0,
            detail: None,
        }
    }

    pub fn from_compose_project(project: String) -> Self {
        Self {
            origin: Origin::ComposeProject(project),
            ..Self::new(Kind::Network)
        }
    }

    pub fn from_activity(id: Id, name: String) -> Self {
        let (kind, origin, detail) = match id {
            Id::Network(id) => (
                Kind::Network,
                Origin::ActivityDetails,
                Some(Detail::Network(container_network::Panel::new(
                    id, name, None,
                ))),
            ),
            Id::Image(id) => (
                Kind::Image,
                Origin::ActivityDetails,
                Some(Detail::Image(container_image::Panel::new(id, None, None))),
            ),
            Id::Volume(name) => (Kind::Volume, Origin::ActivityVolume(name), None),
        };
        Self {
            origin,
            detail,
            ..Self::new(kind)
        }
    }

    pub fn title(&self) -> &'static str {
        match (self.kind, &self.detail) {
            (_, Some(Detail::Network(_))) => "Docker network details",
            (_, Some(Detail::Volume(_))) => "Docker volume details",
            (_, Some(Detail::Image(image))) => image.title(),
            (_, None) if matches!(self.origin, Origin::ActivityVolume(_)) => {
                "Current Docker volume"
            }
            (_, None) if matches!(self.origin, Origin::ComposeProject(_)) => {
                "Compose project resources"
            }
            (Kind::Network, None) => "Docker networks",
            (Kind::Volume, None) => "Docker volumes",
            (Kind::Image, None) => "Docker images",
        }
    }

    pub fn refresh_label(&self) -> &'static str {
        match (self.kind, &self.detail) {
            (_, Some(Detail::Network(_))) => "Refresh Docker network",
            (_, Some(Detail::Volume(_))) => "Refresh Docker volume",
            (_, Some(Detail::Image(image))) => image.refresh_label(),
            (_, None) if matches!(self.origin, Origin::ComposeProject(_)) => {
                "Refresh Compose resources"
            }
            (Kind::Network, None) => "Refresh Docker networks",
            (Kind::Volume, None) => "Refresh Docker volumes",
            (Kind::Image, None) => "Refresh Docker images",
        }
    }

    pub fn back_label(&self) -> &'static str {
        match (&self.origin, &self.detail) {
            (_, Some(Detail::Image(image))) if image.showing_consumers() => "Back to image details",
            (Origin::ActivityDetails, _) | (Origin::ActivityVolume(_), None) => {
                "Back to Docker activity"
            }
            (Origin::ActivityVolume(_), Some(_)) => "Back to volume lookup",
            (Origin::ComposeProject(_), None) => "Back to project containers",
            (Origin::ComposeProject(_), Some(_)) => "Back to Compose resources",
            (_, Some(Detail::Network(_))) => "Back to Docker networks",
            (_, Some(Detail::Volume(_))) => "Back to Docker volumes",
            (_, Some(Detail::Image(_))) => "Back to Docker images",
            (_, None) => "Back to containers",
        }
    }

    pub fn inspection_back_label(&self) -> &'static str {
        match self.kind {
            Kind::Network => "Back to network details",
            Kind::Volume => "Back to volume details",
            Kind::Image => "Back to image containers",
        }
    }

    pub fn has_filter(&self) -> bool {
        match &self.detail {
            Some(Detail::Network(detail)) => detail.has_filter(),
            Some(Detail::Volume(detail)) => detail.has_filter(),
            Some(Detail::Image(detail)) => detail.has_filter(),
            None => !matches!(self.origin, Origin::ActivityVolume(_)),
        }
    }

    pub fn close_details(&mut self) -> bool {
        if let Some(Detail::Image(image)) = &mut self.detail
            && image.close_consumers()
        {
            return true;
        }
        !matches!(self.origin, Origin::ActivityDetails) && self.detail.take().is_some()
    }

    pub fn open_image_consumers(&mut self, visit: &Arc<()>) {
        if let Some(Detail::Image(image)) = &mut self.detail {
            image.open_consumers(visit);
        }
    }

    pub fn network(&mut self, visit: &Arc<()>) -> Option<&mut container_network::Panel> {
        match &mut self.detail {
            Some(Detail::Network(panel)) if Arc::ptr_eq(&panel.visit, visit) => Some(panel),
            _ => None,
        }
    }

    pub fn edit_consumers(
        &mut self,
        visit: &Arc<()>,
        edit: container_consumers::Edit,
        can_open: bool,
    ) -> Option<(ContainerId, String)> {
        match &mut self.detail {
            Some(Detail::Volume(volume)) => volume.edit_consumers(visit, edit, can_open),
            Some(Detail::Image(image)) => image.edit_consumers(visit, edit, can_open),
            _ => None,
        }
    }

    pub fn refresh(&mut self) {
        match &mut self.detail {
            Some(Detail::Network(detail)) => detail.requested = true,
            Some(Detail::Volume(detail)) => detail.refresh(),
            Some(Detail::Image(detail)) => detail.refresh(),
            None => self.requested = true,
        }
    }

    pub fn next_request(&mut self) -> Option<Request> {
        match &mut self.detail {
            Some(Detail::Network(detail)) => std::mem::take(&mut detail.requested)
                .then(|| Request::ContainerNetwork(detail.id.clone())),
            Some(Detail::Volume(detail)) => detail.next_request(),
            Some(Detail::Image(detail)) => detail.next_request(),
            None => std::mem::take(&mut self.requested).then(|| {
                if let Origin::ComposeProject(project) = &self.origin {
                    Request::ComposeResources(project.clone())
                } else {
                    match self.kind {
                        Kind::Network => Request::DockerNetworks,
                        Kind::Volume => Request::DockerVolumes,
                        Kind::Image => Request::DockerImages,
                    }
                }
            }),
        }
    }

    pub fn finish(&mut self, request: &Request, result: Result<Data, String>) {
        if let Some(detail) = &mut self.detail {
            match detail {
                Detail::Network(detail) if matches!(request, Request::ContainerNetwork(id) if id == &detail.id) => {
                    match result {
                        Ok(Data::ContainerNetwork(snapshot)) => detail.finish(Ok(*snapshot)),
                        Err(error) => detail.finish(Err(error)),
                        _ => {}
                    }
                }
                Detail::Volume(detail) => detail.finish(request, result),
                Detail::Image(detail) => detail.finish(request, result),
                _ => {}
            }
            return;
        }
        if let Origin::ComposeProject(project) = &self.origin {
            if matches!(request, Request::ComposeResources(requested) if requested == project) {
                match result {
                    Ok(Data::ComposeResources(resources)) => {
                        let (rows, report) = ComposeReport::separate(resources);
                        self.compose_report = Some(report);
                        self.set_rows(rows);
                    }
                    Err(error) => self.error = Some(error),
                    _ => {}
                }
            }
            return;
        }
        let rows = match (self.kind, request, result) {
            (Kind::Network, Request::DockerNetworks, Ok(Data::DockerNetworks(rows))) => {
                rows.into_iter().map(Row::Network).collect()
            }
            (Kind::Volume, Request::DockerVolumes, Ok(Data::DockerVolumes(rows))) => {
                rows.into_iter().map(Row::Volume).collect()
            }
            (Kind::Image, Request::DockerImages, Ok(Data::DockerImages(rows))) => {
                rows.into_iter().map(Row::Image).collect()
            }
            (Kind::Network, Request::DockerNetworks, Err(error))
            | (Kind::Volume, Request::DockerVolumes, Err(error))
            | (Kind::Image, Request::DockerImages, Err(error)) => {
                self.error = Some(error);
                return;
            }
            _ => return,
        };
        self.set_rows(rows);
    }

    fn set_rows(&mut self, rows: Vec<Row>) {
        self.snapshot = Some(rows);
        self.error = None;
        self.set_page(self.page);
    }

    pub fn edit(&mut self, visit: &Arc<()>, edit: Edit, pending: bool) {
        if !Arc::ptr_eq(visit, &self.visit) || self.detail.is_some() {
            return;
        }
        match edit {
            Edit::Filter(query) if self.query != query => {
                self.query = query;
                self.page = 0;
            }
            Edit::ResourceKind(kind)
                if matches!(self.origin, Origin::ComposeProject(_))
                    && matches!(kind, Kind::Network | Kind::Volume)
                    && !pending
                    && self.kind != kind =>
            {
                self.kind = kind;
                self.page = 0;
            }
            Edit::UntaggedOnly(checked)
                if matches!(self.kind, Kind::Image) && self.untagged_only != checked =>
            {
                self.untagged_only = checked;
                self.page = 0;
            }
            Edit::Page(page) => self.set_page(page),
            Edit::Open(id) if !pending && !self.requested && self.error.is_none() => {
                let detail = self
                    .matches()
                    .skip(self.page * PAGE)
                    .take(PAGE)
                    .find(|row| row.id() == id)
                    .map(Row::open);
                if let Some(detail) = detail {
                    self.detail = Some(detail);
                    self.visit = Arc::new(());
                }
            }
            _ => {}
        }
    }

    fn matches(&self) -> impl Iterator<Item = &Row> {
        let query = self.query.to_lowercase();
        self.snapshot.iter().flatten().filter(move |row| {
            if row.kind() != self.kind {
                return false;
            }
            if let Origin::ActivityVolume(name) = &self.origin {
                return matches!(row, Row::Volume(row) if &row.name == name);
            }
            (!self.untagged_only || matches!(row, Row::Image(image) if image.tags.is_empty()))
                && row.matches(query.split_whitespace())
        })
    }

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matches().count().saturating_sub(1) / PAGE);
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        match &self.detail {
            Some(Detail::Network(detail)) => return detail.fields(pending, true, ctx),
            Some(Detail::Volume(detail)) => return detail.fields(pending, true, ctx),
            Some(Detail::Image(detail)) => return detail.fields(pending, true, ctx),
            None => {}
        }
        let singular = self.kind.singular();
        let plural = self.kind.plural();
        let busy = pending || self.requested;
        let search = self.visit.clone();
        let lookup = match &self.origin {
            Origin::ActivityVolume(name) => Some(name),
            _ => None,
        };
        let mut fields = vec![if let Some(name) = lookup {
            KeyedView::new(
                "docker-volume-lookup",
                detail(name.as_str(), "Current volume lookup"),
            )
        } else {
            KeyedView::new(
                "docker-catalog-filter",
                TextBox::new()
                    .automation_name(format!("Filter Docker {plural}"))
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text(match self.kind {
                        Kind::Network => "Filter by name, ID, driver, scope, or project",
                        Kind::Volume => "Filter by name, driver, scope, or Compose labels",
                        Kind::Image => "Filter by repository, tag, digest, or image ID",
                    })
                    .text(&self.query)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::DockerCatalog(search.clone(), Edit::Filter(query)))
                    })),
            )
        }];
        if let Origin::ComposeProject(project) = &self.origin {
            let visit = self.visit.clone();
            fields.insert(
                0,
                KeyedView::new(
                    "compose-resource-project",
                    detail(project, "Compose project"),
                ),
            );
            fields.insert(
                1,
                KeyedView::new(
                    "compose-resource-type",
                    ComboBox::new()
                        .automation_name("Compose resource type")
                        .items_source(["Networks", "Volumes"])
                        .selected_index(Some(usize::from(self.kind == Kind::Volume)))
                        .is_enabled(!busy)
                        .on_selection_changed(ctx.callback(move |index| {
                            let kind = match index {
                                Some(0) => Kind::Network,
                                Some(1) => Kind::Volume,
                                _ => return Message::ControlIdle,
                            };
                            message(Action::DockerCatalog(
                                visit.clone(),
                                Edit::ResourceKind(kind),
                            ))
                        })),
                ),
            );
            if let Some(report) = &self.compose_report {
                fields.push(KeyedView::new(
                    "compose-resources-coverage",
                    caption(&report.caption()),
                ));
            }
        }
        if matches!(self.kind, Kind::Image) {
            let visit = self.visit.clone();
            fields.push(KeyedView::new(
                "docker-catalog-untagged",
                CheckBox::new()
                    .automation_name("Untagged only")
                    .is_checked(self.untagged_only)
                    .on_is_checked_changed(ctx.callback(move |enabled| {
                        message(Action::DockerCatalog(
                            visit.clone(),
                            Edit::UntaggedOnly(enabled),
                        ))
                    }))
                    .content("Untagged only"),
            ));
        }
        if busy {
            fields.push(KeyedView::new(
                "loading",
                caption(&if matches!(self.origin, Origin::ComposeProject(_)) {
                    "Reading Compose resources…".to_owned()
                } else {
                    format!("Reading Docker {plural}…")
                }),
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
        let rows = self.matches().collect::<Vec<_>>();
        if lookup.is_some() && rows.is_empty() {
            fields.push(KeyedView::new(
                "docker-volume-lookup-empty",
                caption("No current volume found with that name."),
            ));
            return fields;
        }
        fields.push(KeyedView::new(
            "docker-catalog-count",
            caption(&format!(
                "{} of {} {plural}",
                rows.len(),
                snapshot
                    .iter()
                    .filter(|row| row.kind() == self.kind)
                    .count()
            )),
        ));
        let pages = rows.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::DockerCatalog(visit.clone(), Edit::Page(page)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "docker-catalog-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(
                            format!("Previous {plural}"),
                            self.page > 0,
                            self.page.saturating_sub(1),
                        ),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button(
                            format!("Next {plural}"),
                            self.page + 1 < pages,
                            self.page + 1,
                        ),
                    )),
            ));
        }
        let query = self.query.to_lowercase();
        fields.extend(
            rows.into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|row| {
                    let visit = self.visit.clone();
                    let id = row.id();
                    let name = row.display_name(&query);
                    let mut subtitle = row.subtitle();
                    if let Some(usage) = self
                        .compose_report
                        .as_ref()
                        .and_then(|report| report.usage.get(&id))
                    {
                        if usage.project_label {
                            subtitle.push_str(" · Project label");
                        } else {
                            subtitle.push_str(" · From container attachments");
                        }
                        let noun = if usage.containers == 1 {
                            "container"
                        } else {
                            "containers"
                        };
                        subtitle
                            .push_str(&format!(" · {} project {noun} attached", usage.containers));
                    }
                    KeyedView::new(
                        format!("docker-catalog-{singular}:{}", id.as_str()),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .automation_name(format!("Inspect Docker {singular} {name}"))
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .padding(Thickness::xy(5.0, 0.0))
                            .is_enabled(!busy && self.error.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::DockerCatalog(
                                    visit.clone(),
                                    Edit::Open(id.clone()),
                                ))
                            }))
                            .content(detail(&name, &diagnostics::safe_text(&subtitle))),
                    )
                }),
        );
        fields
    }
}
