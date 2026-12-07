use super::*;
use chrono::{DateTime, FixedOffset};
use std::path::PathBuf;
use w11term::{
    diagnostic_history::Kind,
    ssh::health::saved::{
        docker_usage::{Report, Row, Selection, Sort, format_percent},
        history::format_sample_time,
    },
};

mod comparison;

const TITLE: &str = "Saved Docker usage snapshot";
const COMPARISON_TITLE: &str = "Docker usage snapshot comparison";

struct Snapshot {
    path: PathBuf,
    sampled_at: DateTime<FixedOffset>,
    report: Report,
}

impl Snapshot {
    fn open(path: PathBuf) -> anyhow::Result<Self> {
        let report = Report::open(&path)?;
        let sampled_at = report.sampled_at()?;
        Ok(Self {
            path,
            sampled_at,
            report,
        })
    }

    fn captured(&self) -> String {
        format_sample_time(self.sampled_at)
    }
}

pub struct Loaded {
    before: Snapshot,
    after: Option<Snapshot>,
}

pub enum Action {
    Loaded(Arc<()>, Result<Option<Arc<Loaded>>, String>),
    Filter(Arc<()>, String),
    Sort(Arc<()>, usize),
    ChangesOnly(Arc<()>, bool),
    ExportMarkdown(Arc<()>),
}

pub(super) enum State {
    Loading(Arc<()>, bool),
    Ready {
        visit: Arc<()>,
        loaded: Arc<Loaded>,
        query: String,
        sort: Sort,
        changes_only: bool,
    },
    Failed(String, bool),
}

impl State {
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket, _) => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        let comparison = match self {
            Self::Loading(_, comparison) | Self::Failed(_, comparison) => *comparison,
            Self::Ready { loaded, .. } => loaded.after.is_some(),
        };
        if comparison { COMPARISON_TITLE } else { TITLE }
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let body = match self {
            Self::Loading(..) => caption("Opening saved Docker usage…").into(),
            Self::Failed(error, _) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready {
                visit,
                loaded,
                query,
                sort,
                changes_only,
            } => match &loaded.after {
                Some(after) => comparison::view(
                    visit,
                    &loaded.before,
                    after,
                    Selection {
                        query,
                        sort: *sort,
                        changes_only: *changes_only,
                    },
                    ctx,
                ),
                None => report_view(visit, &loaded.before, query, *sort, ctx),
            },
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new().margin(10.0).content(diagnostics::header(
                    self.title(),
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
    loaded: &Snapshot,
    query: &str,
    sort: Sort,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let report = &loaded.report;
    let endpoint = &report.endpoint;
    let captured = loaded.captured();
    let sample_label = if report.stale {
        "Stale sample"
    } else {
        "Sampled"
    };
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
    fields.extend(controls(visit, query, sort, false, ctx));
    let rows = matching_rows(report, query, sort);
    if rows.is_empty() {
        fields.push(KeyedView::new("empty", caption("No matching containers")));
    }
    fields.extend(rows.into_iter().map(|row| {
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
                detail(&diagnostics::safe_text(&row.name), &usage_summary(row)),
                caption(&format!("ID {}", row.id)).is_text_selection_enabled(true),
                io,
            )),
        )
    }));
    StackPanel::new().spacing(8.0).keyed_children(fields)
}

fn usage_summary(row: &Row) -> String {
    row.usage.as_ref().map_or_else(
        || "No usage reported".into(),
        |reading| {
            let cpu = reading
                .cpu_basis_points
                .map_or_else(|| "Unavailable".into(), format_percent);
            let memory = reading
                .memory_limit_basis_points
                .map_or_else(|| "Unavailable".into(), format_percent);
            format!(
                "CPU {cpu} · Memory {} ({memory})",
                diagnostics::safe_text(&reading.memory_display)
            )
        },
    )
}

fn controls(
    visit: &Arc<()>,
    query: &str,
    sort: Sort,
    compare: bool,
    ctx: &ViewContext<TerminalApp>,
) -> [KeyedView; 2] {
    let filter_visit = visit.clone();
    let sort_visit = visit.clone();
    let labels = if compare {
        Sort::OPTIONS.map(|(sort, _)| sort.comparison_label())
    } else {
        Sort::OPTIONS.map(|(_, label)| label)
    };
    [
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
                .items_source(labels)
                .selected_index(Sort::OPTIONS.iter().position(|(option, _)| *option == sort))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(Action::Sort(sort_visit.clone(), index))
                    })
                })),
        ),
    ]
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_docker_usage(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_docker_usage(path, None, ctx);
    }

    pub(in crate::app) fn compare_saved_docker_usage(
        &mut self,
        [before, after]: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_docker_usage(before, Some(after), ctx);
        true
    }

    fn begin_saved_docker_usage(
        &mut self,
        path: PathBuf,
        after: Option<PathBuf>,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::DockerUsage(State::Loading(
            ticket.clone(),
            after.is_some(),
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
                    let open = || -> anyhow::Result<_> {
                        let before = Snapshot::open(path)?;
                        let after = after.map(Snapshot::open).transpose()?;
                        if let Some(after) = &after {
                            before.report.compare(&after.report)?;
                        }
                        Ok(Some(Arc::new(Loaded { before, after })))
                    };
                    open().map_err(|error| format!("{error:#}"))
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
                if let Ok(Some(loaded)) = &result {
                    self.diagnostic_control
                        .set_comparison(&ticket, loaded.after.is_some());
                }
                self.diagnostic_control.finish(&ticket, &result);
                let Some(saved::ViewState::DockerUsage(State::Loading(pending, comparison))) =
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
                            [loaded.before.path.clone()],
                            ctx,
                        );
                        if let Some(after) = &loaded.after {
                            self.remember_diagnostic(
                                Kind::DockerUsageSnapshot,
                                [after.path.clone()],
                                ctx,
                            );
                            self.remember_diagnostic_comparison(
                                Kind::DockerUsageSnapshot,
                                [vec![loaded.before.path.clone()], vec![after.path.clone()]],
                                ctx,
                            );
                        }
                        Some(saved::ViewState::DockerUsage(State::Ready {
                            visit: ticket,
                            sort: if loaded.after.is_some() {
                                Sort::Cpu
                            } else {
                                loaded.before.report.sort
                            },
                            loaded,
                            query: String::new(),
                            changes_only: false,
                        }))
                    }
                    Err(error) => Some(saved::ViewState::DockerUsage(State::Failed(
                        error,
                        *comparison,
                    ))),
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
            Action::ChangesOnly(visit, enabled) => {
                if let Some(saved::ViewState::DockerUsage(State::Ready {
                    visit: current,
                    loaded,
                    changes_only,
                    ..
                })) = &mut self.health.saved
                    && Arc::ptr_eq(&visit, current)
                    && loaded.after.is_some()
                {
                    *changes_only = enabled;
                }
            }
            Action::ExportMarkdown(visit) => {
                let Some(saved::ViewState::DockerUsage(State::Ready {
                    visit: current,
                    loaded,
                    query,
                    sort,
                    changes_only,
                })) = &self.health.saved
                else {
                    return;
                };
                if !Arc::ptr_eq(&visit, current) || loaded.after.is_none() {
                    return;
                }
                let (loaded, query, sort, changes_only) =
                    (loaded.clone(), query.clone(), *sort, *changes_only);
                self.begin_text_export(
                    text_export::Subject::DockerUsageComparisonMarkdown,
                    move |file| {
                        let Some(after) = &loaded.after else {
                            return Err(std::io::Error::other(
                                "Choose two Docker usage snapshots to compare",
                            ));
                        };
                        loaded.before.report.write_comparison_markdown(
                            &after.report,
                            [&loaded.before.path, &after.path],
                            Selection {
                                query: &query,
                                sort,
                                changes_only,
                            },
                            file,
                        )
                    },
                    ctx,
                );
            }
        }
    }
}
