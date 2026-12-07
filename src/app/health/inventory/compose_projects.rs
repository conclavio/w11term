use super::{Action as BrowserAction, *};
use std::collections::{BTreeMap, BTreeSet};

mod services;

pub enum Action {
    Open,
    Filter(String),
    Page(usize),
    Select(String),
    OpenServices,
    Services(services::Action),
}

pub(super) struct Member {
    pub project: String,
    pub service: Option<String>,
    pub one_off: bool,
    pub running: bool,
    pub needs_attention: bool,
}

#[derive(Default)]
pub(super) struct Projects {
    filter: String,
    page: usize,
    selection: Option<Selection>,
}

struct Selection {
    name: String,
    containers_query: String,
    containers_page: usize,
    services: Option<services::Roster>,
}

impl Projects {
    pub fn project(&self) -> Option<&str> {
        self.selection
            .as_ref()
            .map(|selection| selection.name.as_str())
    }

    pub fn select(&mut self, name: String, containers_query: String, containers_page: usize) {
        self.selection = Some(Selection {
            name,
            containers_query,
            containers_page,
            services: None,
        });
    }

    pub fn service(&self) -> Option<&str> {
        self.selection.as_ref()?.services.as_ref()?.service()
    }

    pub fn shows_services(&self) -> bool {
        self.selection
            .as_ref()
            .is_some_and(|selection| selection.services.is_some())
            && self.service().is_none()
    }

    pub fn includes(&self, member: Option<&Member>) -> bool {
        self.project().is_none_or(|project| {
            member.is_some_and(|member| {
                member.project == project
                    && self
                        .service()
                        .is_none_or(|service| member.is_replica(service))
            })
        })
    }

    pub fn services_fields(
        &self,
        rows: &[Row],
        pending: bool,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let Some(selection) = &self.selection else {
            return Vec::new();
        };
        selection.services.as_ref().map_or_else(Vec::new, |roster| {
            roster.fields(&selection.name, rows, pending, visit, ctx)
        })
    }

    pub fn edit_services(
        &mut self,
        rows: &[Row],
        action: Action,
        query: &mut String,
        page: &mut usize,
        pending: bool,
    ) -> bool {
        let Some(selection) = &mut self.selection else {
            return false;
        };
        match action {
            Action::OpenServices if !pending && selection.services.is_none() => {
                selection.services = Some(services::Roster::default());
                true
            }
            Action::Services(action) => selection.services.as_mut().is_some_and(|roster| {
                roster.edit(&selection.name, rows, action, query, page, pending)
            }),
            _ => false,
        }
    }

    pub fn back(&mut self, query: &mut String, page: &mut usize) -> bool {
        if let Some(selection) = &mut self.selection
            && let Some(roster) = &mut selection.services
        {
            if let Some((project_query, project_page)) = roster.back_to_roster() {
                *query = project_query;
                *page = project_page;
            } else {
                selection.services = None;
            }
            return true;
        }
        let Some(selection) = self.selection.take() else {
            return false;
        };
        *query = selection.containers_query;
        *page = selection.containers_page;
        true
    }

    pub fn edit(&mut self, rows: &[Row], action: Action, pending: bool) -> Option<String> {
        if self.selection.is_some() {
            return None;
        }
        match action {
            Action::Filter(filter) if self.filter != filter => {
                self.filter = filter;
                self.page = 0;
            }
            Action::Page(page) => {
                self.page = self.visible(rows).page(page);
            }
            Action::Select(name) if !pending => {
                let visible = self.visible(rows);
                if visible
                    .on_page(self.page)
                    .iter()
                    .any(|(project, _)| *project == name)
                {
                    return Some(name);
                }
            }
            _ => {}
        }
        None
    }

    fn visible<'a>(&self, rows: &'a [Row]) -> Visible<'a> {
        let mut projects = BTreeMap::<&str, Summary<'_>>::new();
        for member in rows.iter().filter_map(|row| row.compose.as_ref()) {
            let summary = projects.entry(&member.project).or_default();
            summary.containers += 1;
            summary.running += usize::from(member.running);
            summary.attention += usize::from(member.needs_attention);
            if !member.one_off
                && let Some(service) = &member.service
            {
                summary.services.insert(service);
            }
        }
        let total = projects.len();
        let terms: Vec<_> = self
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut projects: Vec<_> = projects
            .into_iter()
            .filter(|(name, summary)| {
                terms.iter().all(|term| {
                    name.contains(term)
                        || summary
                            .services
                            .iter()
                            .any(|service| service.to_lowercase().contains(term))
                })
            })
            .collect();
        projects.sort_unstable_by(|(left_name, left), (right_name, right)| {
            right
                .attention
                .cmp(&left.attention)
                .then_with(|| left_name.cmp(right_name))
        });
        Visible { total, projects }
    }

    pub fn fields(
        &self,
        rows: &[Row],
        pending: bool,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let visible = self.visible(rows);
        let visit = visit.clone();
        let input = visit.clone();
        let mut fields = vec![KeyedView::new(
            "compose-filter",
            TextBox::new()
                .automation_name("Filter Compose projects")
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text("Filter by project or service")
                .text(&self.filter)
                .on_text_changed(ctx.callback(move |query| {
                    message(BrowserAction::ComposeProjects(
                        input.clone(),
                        Action::Filter(query),
                    ))
                })),
        )];
        if visible.total == 0 {
            fields.push(KeyedView::new(
                "compose-empty",
                caption("No Compose projects reported by Docker."),
            ));
            return fields;
        }
        fields.push(KeyedView::new(
            "compose-count",
            caption(&format!(
                "{} of {} projects",
                visible.projects.len(),
                visible.total
            )),
        ));
        let pages = visible.projects.len().div_ceil(PAGE);
        let page = visible.page(self.page);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| {
                        message(BrowserAction::ComposeProjects(
                            visit.clone(),
                            Action::Page(page),
                        ))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "compose-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Previous projects", page > 0, page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", page + 1)),
                        button("Next projects", page + 1 < pages, page + 1),
                    )),
            ));
        }
        fields.extend(visible.on_page(page).iter().map(|(name, summary)| {
            let project = (*name).to_owned();
            let visit = visit.clone();
            let count = format!(
                "{} {} · {} of {} running · {} {} attention",
                summary.services.len(),
                if summary.services.len() == 1 {
                    "service"
                } else {
                    "services"
                },
                summary.running,
                summary.containers,
                summary.attention,
                if summary.attention == 1 {
                    "needs"
                } else {
                    "need"
                },
            );
            KeyedView::new(
                DockerRow::ComposeProject.key(name),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(format!("Open Compose project {name}"))
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .padding(Thickness::xy(5.0, 0.0))
                    .is_enabled(!pending)
                    .on_click(ctx.callback(move |_| {
                        message(BrowserAction::ComposeProjects(
                            visit.clone(),
                            Action::Select(project.clone()),
                        ))
                    }))
                    .content(detail(name, &count)),
            )
        }));
        fields
    }
}

impl Member {
    fn is_replica(&self, service: &str) -> bool {
        !self.one_off && self.service.as_deref() == Some(service)
    }
}

#[derive(Default)]
struct Summary<'a> {
    services: BTreeSet<&'a str>,
    containers: usize,
    running: usize,
    attention: usize,
}

struct Visible<'a> {
    total: usize,
    projects: Vec<(&'a str, Summary<'a>)>,
}

impl<'a> Visible<'a> {
    fn page(&self, desired: usize) -> usize {
        desired.min(self.projects.len().saturating_sub(1) / PAGE)
    }

    fn on_page(&self, page: usize) -> &[(&'a str, Summary<'a>)] {
        let start = self.page(page) * PAGE;
        &self.projects[start..(start + PAGE).min(self.projects.len())]
    }
}
