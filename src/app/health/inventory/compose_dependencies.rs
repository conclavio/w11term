use super::*;

pub enum Edit {
    Filter(String),
    Page(usize),
}

pub(super) struct Panel {
    visit: Arc<()>,
    project: String,
    requested: bool,
    snapshot: Option<ComposeDependencies>,
    error: Option<String>,
    filter: String,
    page: usize,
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
                self.set_page(self.page);
            }
            Err(error) => self.error = Some(error),
            _ => (),
        }
    }

    pub fn edit(&mut self, visit: &Arc<()>, edit: Edit) {
        if !Arc::ptr_eq(visit, &self.visit) {
            return;
        }
        match edit {
            Edit::Filter(filter) if self.filter != filter => {
                self.filter = filter;
                self.page = 0;
            }
            Edit::Page(page) => self.set_page(page),
            _ => (),
        }
    }

    fn matching(&self) -> impl Iterator<Item = (usize, &ComposeDependency)> {
        let query = self.filter.to_ascii_lowercase();
        self.snapshot
            .iter()
            .flat_map(|snapshot| snapshot.relationships.iter().enumerate())
            .filter(move |(_, dependency)| {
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

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matching().count().saturating_sub(1) / PAGE);
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let mut fields = vec![
            KeyedView::new(
                "compose-dependencies-project",
                detail(&self.project, "Compose project"),
            ),
            KeyedView::new(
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
            ),
        ];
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
        let pages = matches.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(Action::ComposeDependencies(visit.clone(), Edit::Page(page)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "compose-dependencies-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(
                            "Previous relationships",
                            self.page > 0,
                            self.page.saturating_sub(1),
                        ),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button("Next relationships", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        fields.extend(matches.into_iter().skip(self.page * PAGE).take(PAGE).map(
            |(index, edge)| {
                let title = format!("{} → {}", edge.source, edge.target);
                let metadata = dependency_metadata(edge, report.services[&edge.source].total);
                let replicas = report
                    .services
                    .get(&edge.target)
                    .map_or_else(|| "No dependency replicas observed".into(), replica_summary);
                KeyedView::new(
                    format!("compose-dependency:{index}"),
                    StackPanel::new().children((detail(&title, &metadata), caption(&replicas))),
                )
            },
        ));
        fields
    }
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

fn dependency_metadata(edge: &ComposeDependency, total: usize) -> String {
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
    format!(
        "{condition} · {restart} · {} of {total} replicas report this",
        edge.reporting_replicas
    )
}

fn replica_summary(replicas: &ComposeReplicaSummary) -> String {
    let mut summary = format!(
        "Dependency: {} of {} running · {} healthy",
        replicas.running, replicas.total, replicas.healthy,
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
