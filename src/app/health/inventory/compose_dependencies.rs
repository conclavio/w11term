use super::*;

pub enum Edit {
    Filter(String),
    Page(usize),
    Open(ComposeDependency),
    Inspect(ContainerId),
}

pub(super) struct Panel {
    visit: Arc<()>,
    project: String,
    requested: bool,
    snapshot: Option<ComposeDependencies>,
    error: Option<String>,
    filter: String,
    page: usize,
    selection: Option<Selection>,
}

struct Selection {
    edge: ComposeDependency,
    page: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReplicaRole {
    Dependency,
    Reporting,
}

impl ReplicaRole {
    fn label(self) -> &'static str {
        match self {
            Self::Dependency => "Dependency replica",
            Self::Reporting => "Reporting replica",
        }
    }

    fn inspect_label(self) -> &'static str {
        match self {
            Self::Dependency => "Inspect dependency replica",
            Self::Reporting => "Inspect reporting replica",
        }
    }
}

impl Panel {
    pub fn new(project: String) -> Self {
        Self {
            visit: Arc::new(()),
            project,
            requested: true,
            snapshot: None,
            error: None,
            filter: String::new(),
            page: 0,
            selection: None,
        }
    }

    pub fn refresh(&mut self) {
        self.requested = true;
    }

    pub fn next_request(&mut self) -> Option<Request> {
        std::mem::take(&mut self.requested)
            .then(|| Request::ComposeDependencies(self.project.clone()))
    }

    pub fn finish(&mut self, result: Result<Data, String>) {
        match result {
            Ok(Data::ComposeDependencies(snapshot)) => {
                self.snapshot = Some(snapshot);
                self.error = None;
                self.page = limit_page(self.page, self.matching().count());
                let replica_count = self.selected_replicas().len();
                if let Some(selection) = &mut self.selection {
                    selection.page = limit_page(selection.page, replica_count);
                }
            }
            Err(error) => self.error = Some(error),
            _ => (),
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
        let can_open = !pending && !self.requested;
        match edit {
            Edit::Filter(filter) if self.selection.is_none() && self.filter != filter => {
                self.filter = filter;
                self.page = 0;
            }
            Edit::Page(page) => {
                let replica_count = self.selected_replicas().len();
                if let Some(selection) = &mut self.selection {
                    selection.page = limit_page(page, replica_count);
                } else {
                    self.page = limit_page(page, self.matching().count());
                }
            }
            Edit::Open(edge)
                if can_open
                    && self.selection.is_none()
                    && self
                        .matching()
                        .skip(self.page * PAGE)
                        .take(PAGE)
                        .any(|(_, shown, _)| shown == &edge) =>
            {
                self.selection = Some(Selection { edge, page: 0 });
                self.visit = Arc::new(());
            }
            Edit::Inspect(id) if can_open => {
                let page = self.selection.as_ref()?.page;
                let (_, replica) = self
                    .selected_replicas()
                    .into_iter()
                    .skip(page * PAGE)
                    .take(PAGE)
                    .find(|(_, replica)| replica.id == id)?;
                return Some((id, replica.name.clone()));
            }
            _ => (),
        }
        None
    }

    pub fn title(&self) -> &'static str {
        if self.selection.is_some() {
            "Dependency replicas"
        } else {
            "Compose dependencies"
        }
    }

    pub fn back_label(&self) -> &'static str {
        if self.selection.is_some() {
            "Back to Compose dependencies"
        } else {
            "Back to Compose services"
        }
    }

    pub fn close_replicas(&mut self) -> bool {
        if self.selection.take().is_none() {
            return false;
        }
        self.visit = Arc::new(());
        true
    }

    fn matching(&self) -> impl Iterator<Item = (usize, &ComposeDependency, &[ContainerId])> {
        let query = self.filter.to_ascii_lowercase();
        self.snapshot
            .iter()
            .flat_map(|snapshot| snapshot.relationships.iter().enumerate())
            .map(|(index, (edge, reporters))| (index, edge, reporters.as_slice()))
            .filter(move |(_, dependency, _)| {
                if query.is_empty() {
                    return true;
                }
                let source = dependency.source.to_ascii_lowercase();
                let target = dependency.target.to_ascii_lowercase();
                let condition = dependency
                    .condition
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                query.split_whitespace().all(|term| {
                    source.contains(term) || target.contains(term) || condition.contains(term)
                })
            })
    }

    fn selected_replicas(&self) -> Vec<(ReplicaRole, &ComposeDependencyReplica)> {
        let Some(report) = &self.snapshot else {
            return Vec::new();
        };
        let Some(selection) = &self.selection else {
            return Vec::new();
        };
        let Some(reporters) = report.relationships.get(&selection.edge) else {
            return Vec::new();
        };
        let dependency = report
            .services
            .get(&selection.edge.target)
            .into_iter()
            .flat_map(|service| &service.replicas)
            .map(|replica| (ReplicaRole::Dependency, replica));
        let reporting = report
            .services
            .get(&selection.edge.source)
            .into_iter()
            .flat_map(|service| &service.replicas)
            .filter(|replica| reporters.contains(&replica.id))
            .map(|replica| (ReplicaRole::Reporting, replica));
        dependency.chain(reporting).collect()
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let mut fields = vec![KeyedView::new(
            "compose-dependencies-project",
            detail(&self.project, "Compose project"),
        )];
        if self.selection.is_none() {
            let visit = self.visit.clone();
            fields.push(KeyedView::new(
                "compose-dependencies-filter",
                TextBox::new()
                    .automation_name("Filter Compose dependencies")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by service, dependency, or condition")
                    .text(&self.filter)
                    .on_text_changed(ctx.callback(move |query| {
                        message(Action::ComposeDependencies(
                            visit.clone(),
                            Edit::Filter(query),
                        ))
                    })),
            ));
        }
        if self.requested || pending {
            fields.push(KeyedView::new(
                "compose-dependencies-loading",
                caption("Reading Compose dependencies…"),
            ));
        }
        if let Some(error) = &self.error {
            let prefix = if self.snapshot.is_some() {
                "Previous result · "
            } else {
                ""
            };
            fields.push(KeyedView::new(
                "compose-dependencies-error",
                caption(&format!("{prefix}{}", triage::display_output(error))),
            ));
        }
        let Some(report) = &self.snapshot else {
            return fields;
        };
        if let Some(selection) = &self.selection {
            fields.extend(self.replica_fields(report, selection, self.requested || pending, ctx));
            return fields;
        }
        for (key, line) in coverage(report) {
            fields.push(KeyedView::new(key, caption(&line)));
        }
        let matches = self.matching().collect::<Vec<_>>();
        fields.push(KeyedView::new(
            "compose-dependencies-count",
            caption(&format!(
                "{} of {} relationships",
                matches.len(),
                report.relationships.len()
            )),
        ));
        fields.extend(self.page_controls(self.page, matches.len(), "relationships", ctx));
        fields.extend(matches.into_iter().skip(self.page * PAGE).take(PAGE).map(
            |(index, edge, reporters)| {
                let title = relationship_title(edge);
                let metadata = dependency_metadata(
                    edge,
                    reporters.len(),
                    report.services[&edge.source].replicas.len(),
                );
                let replicas = report
                    .services
                    .get(&edge.target)
                    .map_or_else(|| "No dependency replicas observed".into(), replica_summary);
                let label = format!("Inspect dependency {} to {}", edge.source, edge.target);
                let visit = self.visit.clone();
                let edge = edge.clone();
                KeyedView::new(
                    format!("compose-dependency:{index}"),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(label)
                        .automation_item_status(metadata.clone())
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .is_enabled(!self.requested && !pending)
                        .on_click(ctx.callback(move |_| {
                            message(Action::ComposeDependencies(
                                visit.clone(),
                                Edit::Open(edge.clone()),
                            ))
                        }))
                        .content(
                            StackPanel::new()
                                .children((detail(&title, &metadata), caption(&replicas))),
                        ),
                )
            },
        ));
        fields
    }

    fn replica_fields(
        &self,
        report: &ComposeDependencies,
        selection: &Selection,
        pending: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let edge = &selection.edge;
        let title = relationship_title(edge);
        let Some(reporters) = report.relationships.get(edge) else {
            return vec![KeyedView::new(
                "compose-replica-selection",
                detail(
                    &title,
                    "Relationship absent from the latest snapshot.",
                ),
            )];
        };
        let rows = self.selected_replicas();
        let dependency_count = rows
            .iter()
            .take_while(|(role, _)| *role == ReplicaRole::Dependency)
            .count();
        let metadata = dependency_metadata(
            edge,
            reporters.len(),
            report.services[&edge.source].replicas.len(),
        );
        let observed = if dependency_count == 0 {
            "No dependency replicas observed".into()
        } else {
            format!("Dependency replicas · {dependency_count}")
        };
        let mut fields = vec![
            KeyedView::new("compose-replica-selection", detail(&title, &metadata)),
            KeyedView::new("compose-replica-observed", caption(&observed)),
            KeyedView::new(
                "compose-replica-reporting",
                caption(&format!("Reporting replicas · {}", reporters.len())),
            ),
        ];
        fields.extend(self.page_controls(selection.page, rows.len(), "replicas", ctx));
        fields.extend(rows.into_iter().skip(selection.page * PAGE).take(PAGE).map(
            |(role, replica)| {
                let name = diagnostics::safe_text(&replica.name);
                let mut metadata = format!(
                    "{} · {}",
                    role.label(),
                    diagnostics::safe_text(&replica.state)
                );
                if let Some(health) = &replica.health {
                    metadata.push_str(&format!(" · {}", diagnostics::safe_text(health)));
                }
                if replica.state == "exited"
                    && let Some(code) = replica.exit_code
                {
                    metadata.push_str(&format!(" · Exit {code}"));
                }
                let id = replica.id.clone();
                let visit = self.visit.clone();
                KeyedView::new(
                    format!("{}:{}", role.label(), replica.id.full()),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(format!("{} {name}", role.inspect_label()))
                        .automation_item_status(metadata.clone())
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .is_enabled(!pending)
                        .on_click(ctx.callback(move |_| {
                            message(Action::ComposeDependencies(
                                visit.clone(),
                                Edit::Inspect(id.clone()),
                            ))
                        }))
                        .content(detail(&name, &metadata)),
                )
            },
        ));
        fields
    }

    fn page_controls(
        &self,
        page: usize,
        count: usize,
        noun: &'static str,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let pages = count.div_ceil(PAGE);
        if pages < 2 {
            return None;
        }
        let button = |label, enabled, page| {
            let visit = self.visit.clone();
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| {
                    message(Action::ComposeDependencies(visit.clone(), Edit::Page(page)))
                }))
                .content(label)
        };
        Some(KeyedView::new(
            "compose-dependencies-pages",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button(format!("Previous {noun}"), page > 0, page.saturating_sub(1)),
                    caption(&format!("{} / {pages}", page + 1)),
                    button(format!("Next {noun}"), page + 1 < pages, page + 1),
                )),
        ))
    }
}

fn limit_page(page: usize, count: usize) -> usize {
    page.min(count.saturating_sub(1) / PAGE)
}

fn relationship_title(edge: &ComposeDependency) -> String {
    format!("{} → {}", edge.source, edge.target)
}

fn coverage(report: &ComposeDependencies) -> Vec<(&'static str, String)> {
    let mut fields = vec![(
        "compose-dependencies-coverage",
        format!(
            "{} of {} project containers inspected",
            report.inspected, report.candidates
        ),
    )];
    for (key, count, label) in [
        ("compose-dependencies-one-off", report.one_off, "one-off"),
        (
            "compose-dependencies-moved",
            report.moved,
            "outside project",
        ),
        (
            "compose-dependencies-without-service",
            report.without_service,
            "without a service name",
        ),
        (
            "compose-dependencies-missing",
            report.missing_label,
            "with no dependency label",
        ),
        (
            "compose-dependencies-invalid",
            report.invalid_label,
            "with unreadable dependency labels",
        ),
    ] {
        if count > 0 {
            let plural = if count == 1 {
                "container"
            } else {
                "containers"
            };
            fields.push((key, format!("{count} {plural} {label}")));
        }
    }
    fields
}

fn dependency_metadata(edge: &ComposeDependency, reporters: usize, total: usize) -> String {
    let condition = match edge.condition.as_deref() {
        Some("service_started") => "Waits for start".into(),
        Some("service_healthy") => "Waits for healthy".into(),
        Some("service_completed_successfully") => "Waits for successful completion".into(),
        Some("running_or_healthy") => "Waits for running or healthy".into(),
        Some(condition) => format!("Condition {condition}"),
        None => "Condition unreported".into(),
    };
    let restart = match edge.restart {
        Some(true) => "Restart on Compose update",
        Some(false) => "Compose restart disabled",
        None => "Compose restart unreported",
    };
    format!("{condition} · {restart} · {reporters} of {total} replicas report this")
}

fn replica_summary(replicas: &ComposeReplicaSummary) -> String {
    let mut summary = format!(
        "Dependency: {} of {} running · {} healthy",
        replicas.running,
        replicas.replicas.len(),
        replicas.healthy,
    );
    if replicas.completed > 0 {
        summary.push_str(&format!(" · {} completed successfully", replicas.completed));
    }
    if replicas.needs_attention > 0 {
        let verb = if replicas.needs_attention == 1 {
            "needs"
        } else {
            "need"
        };
        summary.push_str(&format!(" · {} {verb} attention", replicas.needs_attention));
    }
    summary
}
