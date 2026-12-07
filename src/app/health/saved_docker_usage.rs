use super::*;
use chrono::{DateTime, FixedOffset, Local};
use std::path::PathBuf;
use w11term::{
    diagnostic_history::Kind,
    ssh::health::saved::docker_usage::{Report, Row, Sort, format_percent},
};

pub(super) const TITLE: &str = "Saved Docker usage snapshot";

pub struct Loaded {
    path: PathBuf,
    sampled_at: DateTime<FixedOffset>,
    report: Report,
}

pub enum Action {
    Loaded(Arc<()>, Result<Option<Box<Loaded>>, String>),
    Filter(Arc<()>, String),
    Sort(Arc<()>, usize),
}

pub(super) enum State {
    Loading(Arc<()>),
    Ready {
        visit: Arc<()>,
        loaded: Box<Loaded>,
        query: String,
        sort: Sort,
    },
    Failed(String),
}

impl State {
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket) => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let body = match self {
            Self::Loading(_) => caption("Opening saved Docker usage…").into(),
            Self::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready {
                visit,
                loaded,
                query,
                sort,
            } => report_view(visit, loaded, query, *sort, ctx),
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new().margin(10.0).content(diagnostics::header(
                    TITLE,
                    "Close saved Docker usage",
                    ctx.callback(|_| Message::Health(super::Action::Close)),
                    ctx,
                )),
                Border::new()
                    .grid_row(1)
                    .padding(10.0)
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::SavedDockerUsage(action))
}

fn matching_rows<'a>(report: &'a Report, query: &str, sort: Sort) -> Vec<&'a Row> {
    let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut rows: Vec<_> = report
        .containers
        .iter()
        .filter(|row| {
            let name = row.name.to_lowercase();
            terms
                .iter()
                .all(|term| name.contains(term) || row.id.contains(term))
        })
        .collect();
    // Opening the report preserves its exported ordering, including ties.
    if sort != report.sort {
        let value = |row: &Row| {
            row.usage
                .as_ref()
                .and_then(|reading| sort.saved_value(reading))
        };
        rows.sort_unstable_by(|left, right| {
            value(right)
                .cmp(&value(left))
                .then_with(|| left.name.cmp(&right.name))
                .then_with(|| left.id.cmp(&right.id))
        });
    }
    rows
}

fn report_view(
    visit: &Arc<()>,
    loaded: &Loaded,
    query: &str,
    sort: Sort,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let report = &loaded.report;
    let endpoint = &report.endpoint;
    let captured = loaded
        .sampled_at
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z");
    let sample_label = if report.stale {
        "Stale sample"
    } else {
        "Sampled"
    };
    let filter_visit = visit.clone();
    let sort_visit = visit.clone();
    let mut fields = vec![
        KeyedView::new(
            "source",
            detail(
                &diagnostics::safe_text(&diagnostics::ssh_endpoint(
                    &endpoint.user,
                    &endpoint.host,
                    endpoint.port,
                )),
                &diagnostics::safe_text(&loaded.path.to_string_lossy()),
            ),
        ),
        KeyedView::new("time", caption(&format!("{sample_label} · {captured}"))),
        KeyedView::new(
            "coverage",
            caption(&format!(
                "Usage reported for {} of {} containers",
                report.reported_containers,
                report.containers.len()
            )),
        ),
    ];
    if let Some(project) = &report.scope.compose_project {
        let scope = report.scope.compose_service.as_ref().map_or_else(
            || project.clone(),
            |service| format!("{project} / {service}"),
        );
        fields.push(KeyedView::new(
            "scope",
            detail("Compose", &diagnostics::safe_text(&scope)),
        ));
    }
    if !report.scope.filter.is_empty() {
        fields.push(KeyedView::new(
            "original-filter",
            detail(
                "Capture filter",
                &diagnostics::safe_text(&report.scope.filter),
            ),
        ));
    }
    fields.extend([
        KeyedView::new(
            "filter",
            TextBox::new()
                .automation_name("Filter saved Docker containers")
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text("Filter by container name or ID")
                .text(query)
                .on_text_changed(
                    ctx.callback(move |query| message(Action::Filter(filter_visit.clone(), query))),
                ),
        ),
        KeyedView::new(
            "sort",
            ComboBox::new()
                .automation_name("Sort saved Docker usage")
                .horizontal_alignment(HorizontalAlignment::Left)
                .items_source(Sort::OPTIONS.map(|(_, label)| label))
                .selected_index(Sort::OPTIONS.iter().position(|(option, _)| *option == sort))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(Action::Sort(sort_visit.clone(), index))
                    })
                })),
        ),
    ]);
    let rows = matching_rows(report, query, sort);
    if rows.is_empty() {
        fields.push(KeyedView::new("empty", caption("No matching containers")));
    }
    fields.extend(rows.into_iter().map(|row| {
        let summary = row.usage.as_ref().map_or_else(
            || "No usage reported".into(),
            |reading| {
                let cpu = reading.cpu_basis_points.map_or_else(|| "Unavailable".into(), format_percent);
                let memory = reading.memory_limit_basis_points.map_or_else(|| "Unavailable".into(), format_percent);
                format!("CPU {cpu} · Memory {} ({memory})", diagnostics::safe_text(&reading.memory_display))
            },
        );
        let io = row.usage.as_ref().map_or_else(View::empty, |reading| {
            let tasks = reading.tasks.map_or_else(|| "Unavailable".into(), |tasks| tasks.to_string());
            caption(&format!(
                "Network received / sent · {}\nBlock I/O read / written · {}\nProcesses and threads · {tasks}",
                diagnostics::safe_text(&reading.network_display),
                diagnostics::safe_text(&reading.block_io_display),
            )).into()
        });
        KeyedView::new(
            row.id.as_str(),
            StackPanel::new().spacing(2.0).children((
                detail(&diagnostics::safe_text(&row.name), &summary),
                caption(&format!("ID {}", row.id)).is_text_selection_enabled(true),
                io,
            )),
        )
    }));
    StackPanel::new().spacing(8.0).keyed_children(fields).into()
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_docker_usage(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::DockerUsage(State::Loading(
            ticket.clone(),
        )));
        let rejected = message(Action::Loaded(
            ticket.clone(),
            Err("Docker usage reader is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    Report::open(&path)
                        .and_then(|report| {
                            let sampled_at = report.sampled_at()?;
                            Ok(Some(Box::new(Loaded {
                                path,
                                sampled_at,
                                report,
                            })))
                        })
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn saved_docker_usage_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Loaded(ticket, result) => {
                self.diagnostic_control.finish(&ticket, &result);
                let Some(saved::ViewState::DockerUsage(State::Loading(pending))) =
                    &self.health.saved
                else {
                    return;
                };
                if !Arc::ptr_eq(pending, &ticket) {
                    return;
                }
                self.health.saved = match result {
                    Ok(Some(loaded)) => {
                        self.remember_diagnostic(
                            Kind::DockerUsageSnapshot,
                            [loaded.path.clone()],
                            ctx,
                        );
                        Some(saved::ViewState::DockerUsage(State::Ready {
                            visit: ticket,
                            sort: loaded.report.sort,
                            loaded,
                            query: String::new(),
                        }))
                    }
                    Err(error) => Some(saved::ViewState::DockerUsage(State::Failed(error))),
                    Ok(None) => None,
                };
            }
            Action::Filter(visit, query) => {
                if let Some(saved::ViewState::DockerUsage(State::Ready {
                    visit: current,
                    query: filter,
                    ..
                })) = &mut self.health.saved
                    && Arc::ptr_eq(&visit, current)
                {
                    *filter = query;
                }
            }
            Action::Sort(visit, index) => {
                if let Some(saved::ViewState::DockerUsage(State::Ready {
                    visit: current,
                    sort,
                    ..
                })) = &mut self.health.saved
                    && Arc::ptr_eq(&visit, current)
                    && let Some((selected, _)) = Sort::OPTIONS.get(index)
                {
                    *sort = *selected;
                }
            }
        }
    }
}
