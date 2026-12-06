use super::{Action as BrowserAction, *};
use std::collections::{BTreeMap, BTreeSet};

pub enum Action {
    Open,
    Filter(String),
    Page(usize),
    Select(String),
}

pub(super) struct Member {
    pub project: String,
    pub service: Option<String>,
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
        });
    }

    pub fn back_to_index(&mut self) -> Option<(String, usize)> {
        let selection = self.selection.take()?;
        Some((selection.containers_query, selection.containers_page))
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
            if let Some(service) = &member.service {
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
                *name,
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
