use super::{Action as ProjectsAction, *};

pub enum Action {
    Filter(String),
    Page(usize),
    Select(String),
}

#[derive(Default)]
pub(super) struct Roster {
    filter: String,
    page: usize,
    selection: Option<Selection>,
}

struct Selection {
    name: String,
    project_query: String,
    project_page: usize,
}

#[derive(Default)]
struct Replicas {
    total: usize,
    running: usize,
    attention: usize,
}

impl Roster {
    pub(super) fn service(&self) -> Option<&str> {
        self.selection
            .as_ref()
            .map(|selection| selection.name.as_str())
    }

    pub(super) fn back_to_roster(&mut self) -> Option<(String, usize)> {
        let selection = self.selection.take()?;
        Some((selection.project_query, selection.project_page))
    }

    pub(super) fn edit(
        &mut self,
        project: &str,
        rows: &[Row],
        action: Action,
        query: &mut String,
        page: &mut usize,
        pending: bool,
    ) -> bool {
        if self.selection.is_some() {
            return false;
        }
        match action {
            Action::Filter(filter) if self.filter != filter => {
                self.filter = filter;
                self.page = 0;
            }
            Action::Page(page) => self.page = page,
            Action::Select(name) if !pending => {
                let visible = self.visible(project, rows);
                if visible
                    .on_page(self.page)
                    .iter()
                    .any(|(service, _)| *service == name)
                {
                    self.selection = Some(Selection {
                        name,
                        project_query: std::mem::take(query),
                        project_page: std::mem::take(page),
                    });
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    fn visible<'a>(&self, project: &str, rows: &'a [Row]) -> Visible<'a> {
        let mut one_off = 0;
        let mut services = BTreeMap::<&str, Replicas>::new();
        for member in rows
            .iter()
            .filter_map(|row| row.compose.as_ref())
            .filter(|member| member.project == project)
        {
            if member.one_off {
                one_off += 1;
            } else if let Some(service) = member.service.as_deref() {
                let replicas = services.entry(service).or_default();
                replicas.total += 1;
                replicas.running += usize::from(member.running);
                replicas.attention += usize::from(member.needs_attention);
            }
        }
        let total = services.len();
        let terms = self.filter.to_lowercase();
        let mut services: Vec<_> = services
            .into_iter()
            .filter(|(service, _)| {
                let name = service.to_lowercase();
                terms.split_whitespace().all(|term| name.contains(term))
            })
            .collect();
        services.sort_unstable_by(|(left_name, left), (right_name, right)| {
            right
                .attention
                .cmp(&left.attention)
                .then_with(|| left_name.cmp(right_name))
        });
        Visible {
            total,
            services,
            one_off,
        }
    }

    pub(super) fn fields(
        &self,
        project: &str,
        rows: &[Row],
        pending: bool,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let visible = self.visible(project, rows);
        let input = visit.clone();
        let dependencies = visit.clone();
        let mut fields = vec![
            KeyedView::new(
                "compose-services-project",
                detail(project, "Compose project"),
            ),
            KeyedView::new(
                "compose-services-filter",
                TextBox::new()
                    .automation_name("Filter Compose services")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by service")
                    .text(&self.filter)
                    .on_text_changed(ctx.callback(move |query| {
                        message(BrowserAction::ComposeProjects(
                            input.clone(),
                            ProjectsAction::Services(Action::Filter(query)),
                        ))
                    })),
            ),
            KeyedView::new(
                "compose-services-count",
                caption(&format!(
                    "{} of {} services",
                    visible.services.len(),
                    visible.total,
                )),
            ),
            KeyedView::new(
                "compose-services-dependencies",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(!pending)
                    .on_click(ctx.callback(move |_| {
                        message(BrowserAction::OpenComposeDependencies(dependencies.clone()))
                    }))
                    .content("Dependencies"),
            ),
        ];
        if visible.one_off > 0 {
            let noun = if visible.one_off == 1 {
                "container"
            } else {
                "containers"
            };
            fields.push(KeyedView::new(
                "compose-services-one-off",
                caption(&format!(
                    "{} one-off {noun} in project containers",
                    visible.one_off,
                )),
            ));
        }
        let pages = visible.services.len().div_ceil(PAGE);
        let page = visible.page(self.page);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(BrowserAction::ComposeProjects(
                            visit.clone(),
                            ProjectsAction::Services(Action::Page(page)),
                        ))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "compose-services-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Previous services", page > 0, page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", page + 1)),
                        button("Next services", page + 1 < pages, page + 1),
                    )),
            ));
        }
        fields.extend(visible.on_page(page).iter().map(|(name, replicas)| {
            let service = (*name).to_owned();
            let label = diagnostics::safe_text(name);
            let visit = visit.clone();
            let attention = if replicas.attention == 1 {
                "needs"
            } else {
                "need"
            };
            let summary = format!(
                "{} of {} replicas running · {} {attention} attention",
                replicas.running, replicas.total, replicas.attention,
            );
            KeyedView::new(
                format!("compose-service:{name}"),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(format!("Open Compose service {label}"))
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .padding(Thickness::xy(5.0, 0.0))
                    .is_enabled(!pending)
                    .on_click(ctx.callback(move |_| {
                        message(BrowserAction::ComposeProjects(
                            visit.clone(),
                            ProjectsAction::Services(Action::Select(service.clone())),
                        ))
                    }))
                    .content(detail(&label, &summary)),
            )
        }));
        fields
    }
}

struct Visible<'a> {
    total: usize,
    services: Vec<(&'a str, Replicas)>,
    one_off: usize,
}

impl<'a> Visible<'a> {
    fn page(&self, desired: usize) -> usize {
        desired.min(self.services.len().saturating_sub(1) / PAGE)
    }

    fn on_page(&self, page: usize) -> &[(&'a str, Replicas)] {
        let start = self.page(page) * PAGE;
        &self.services[start..(start + PAGE).min(self.services.len())]
    }
}
