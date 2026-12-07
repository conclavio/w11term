use super::*;
use chrono::{DateTime, FixedOffset};
use std::path::PathBuf;
use w11term::{
    diagnostic_history::Kind,
    ssh::health::saved::{
        docker_usage::{
            Archive, ArchiveView, Recording, Report, Row, Selection, Sort, format_percent,
        },
        history::format_sample_time,
    },
};

mod comparison;
mod recording;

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
        Self::from_report(path, report)
    }

    fn from_report(path: PathBuf, report: Report) -> anyhow::Result<Self> {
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
    archive: Option<(PathBuf, ArchiveView)>,
}

enum Input {
    Files(PathBuf, Option<PathBuf>),
    Archive(PathBuf),
}

impl Input {
    fn is_comparison(&self) -> bool {
        matches!(self, Self::Files(_, Some(_)) | Self::Archive(_))
    }

    fn open(self) -> anyhow::Result<Loaded> {
        match self {
            Self::Files(before, after) => {
                let before = Snapshot::open(before)?;
                let after = after.map(Snapshot::open).transpose()?;
                if let Some(after) = &after {
                    before.report.compare(&after.report)?;
                }
                Ok(Loaded {
                    before,
                    after,
                    archive: None,
                })
            }
            Self::Archive(path) => {
                let archive = Archive::open(&path)?;
                let before =
                    Snapshot::from_report(archive.before.name.into(), archive.before.report)?;
                let after = Snapshot::from_report(archive.after.name.into(), archive.after.report)?;
                Ok(Loaded {
                    before,
                    after: Some(after),
                    archive: Some((path, archive.view)),
                })
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum Export {
    Markdown,
    Archive,
}

pub enum Action {
    Loaded(Arc<()>, Result<Option<Arc<Loaded>>, String>),
    Filter(Arc<()>, String),
    Sort(Arc<()>, usize),
    ChangesOnly(Arc<()>, bool),
    Export(Arc<()>, Export),
    BackToRecording(Arc<()>),
    Recording(recording::Action),
}

pub(super) enum State {
    Loading(Arc<()>, bool),
    Ready {
        visit: Arc<()>,
        loaded: Arc<Loaded>,
        query: String,
        sort: Sort,
        changes_only: bool,
        return_recording: Option<Box<recording::Browser>>,
    },
    Failed(String, bool),
    Recording(recording::State),
}

impl State {
    pub(super) fn captured(report: Arc<Recording>) -> Self {
        Self::Recording(recording::State::captured(report))
    }

    pub(super) fn captured_recording_visit(&self) -> Option<&Arc<()>> {
        match self {
            Self::Recording(recording::State::Ready(browser)) => browser.captured_visit(),
            _ => None,
        }
    }

    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket, _) => Some(ticket.clone()),
            Self::Recording(state) => state.pending(),
            _ => None,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        let comparison = match self {
            Self::Loading(_, comparison) | Self::Failed(_, comparison) => *comparison,
            Self::Ready { loaded, .. } => loaded.after.is_some(),
            Self::Recording(recording::State::Comparison(_)) => {
                return recording::comparison::TITLE;
            }
            Self::Recording(_) if self.captured_recording_visit().is_some() => {
                return "Docker usage recording";
            }
            Self::Recording(_) => return recording::TITLE,
        };
        if comparison { COMPARISON_TITLE } else { TITLE }
    }

    pub(super) fn has_filter(&self) -> bool {
        match self {
            Self::Recording(state) => state.has_filter(),
            Self::Ready { .. } => true,
            _ => false,
        }
    }

    pub(super) fn return_from_sample_tool(&mut self) -> Option<inventory::Browser> {
        match self {
            Self::Recording(recording::State::Ready(browser)) => browser.return_from_sample_tool(),
            Self::Recording(recording::State::Comparison(recording::comparison::State::Ready(
                browser,
            ))) => {
                browser.renew_visit();
                None
            }
            _ => None,
        }
    }

    pub(super) fn view(
        &self,
        app: &TerminalApp,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (header_action, back) = if let Self::Recording(state) = self
            && let Some(back) = state.trend_back(ctx)
        {
            (None, Some(back))
        } else if let Some(visit) = self.captured_recording_visit() {
            let save = visit.clone();
            let visit = visit.clone();
            (
                Some(saved::comparison_button(
                    super::recording::DOCKER_SAVE,
                    "\u{e74e}",
                    export_idle,
                    ctx.callback(move |_| {
                        message(Action::Recording(recording::Action::Edit(
                            save.clone(),
                            recording::Edit::SaveRecording,
                        )))
                    }),
                )),
                Some((
                    "Return to SSH Health",
                    ctx.callback(move |_| {
                        super::recording::message(super::recording::Action::ReturnFromInspection(
                            visit.clone(),
                        ))
                    }),
                )),
            )
        } else if let Self::Ready {
            visit,
            return_recording: Some(_),
            ..
        } = self
        {
            let visit = visit.clone();
            (
                None,
                Some((
                    "Back to recording",
                    ctx.callback(move |_| message(Action::BackToRecording(visit.clone()))),
                )),
            )
        } else if let Self::Recording(recording::State::Ready(browser)) = self {
            (None, browser.comparison_back(ctx))
        } else {
            (None, None)
        };
        let body = match self {
            Self::Loading(..) => caption("Opening saved Docker usage…").into(),
            Self::Failed(error, _) => caption(&diagnostics::safe_text(error)).into(),
            Self::Recording(state) => state.view(app, export_idle, ctx),
            Self::Ready {
                visit,
                loaded,
                query,
                sort,
                changes_only,
                ..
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
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        self.title(),
                        "Close saved Docker usage",
                        ctx.callback(|_| Message::Health(super::Action::Close)),
                        header_action,
                        back,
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

fn matches_container(name: &str, id: &str, terms: &[String]) -> bool {
    let name = name.to_lowercase();
    terms
        .iter()
        .all(|term| name.contains(term) || id.contains(term))
}

fn matching_rows<'a>(
    rows: &'a [Row],
    original_sort: Sort,
    query: &str,
    sort: Sort,
) -> Vec<&'a Row> {
    let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut rows: Vec<_> = rows
        .iter()
        .filter(|row| matches_container(&row.name, &row.id, &terms))
        .collect();
    // Opening the report preserves its exported ordering, including ties.
    if sort != original_sort {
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
    append_usage_rows(
        &mut fields,
        &report.containers,
        report.sort,
        query,
        sort,
        |_| None,
    );
    StackPanel::new().spacing(8.0).keyed_children(fields)
}

fn append_usage_rows(
    fields: &mut Vec<KeyedView>,
    containers: &[Row],
    original_sort: Sort,
    query: &str,
    sort: Sort,
    action: impl Fn(&Row) -> Option<View>,
) {
    let rows = matching_rows(containers, original_sort, query, sort);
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
        let body = StackPanel::new().spacing(2.0).children((
            detail(&diagnostics::safe_text(&row.name), &usage_summary(row)),
            caption(&format!("ID {}", row.id)).is_text_selection_enabled(true),
            io,
        ));
        let view = match action(row) {
            Some(action) => usage_row_actions(body, action),
            None => body,
        };
        KeyedView::new(row.id.as_str(), view)
    }));
}

fn usage_row_actions(body: View, actions: View) -> View {
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(6.0)
        .children((
            body,
            Border::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Top)
                .content(actions),
        ))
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
        self.begin_saved_docker_usage(Input::Files(path, None), ctx);
    }

    pub(in crate::app) fn open_archived_docker_usage(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_docker_usage(Input::Archive(path), ctx);
    }

    pub(in crate::app) fn compare_saved_docker_usage(
        &mut self,
        [before, after]: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_docker_usage(Input::Files(before, Some(after)), ctx);
        true
    }

    fn begin_saved_docker_usage(&mut self, input: Input, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::DockerUsage(State::Loading(
            ticket.clone(),
            input.is_comparison(),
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
                    input
                        .open()
                        .map(|loaded| Some(Arc::new(loaded)))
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
            Action::Recording(action) => self.saved_docker_recording_action(action, ctx),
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
                        if let Some((path, _)) = &loaded.archive {
                            self.remember_diagnostic(Kind::DockerUsageArchive, [path.clone()], ctx);
                        } else {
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
                        }
                        let defaults = if loaded.after.is_some() {
                            Sort::Cpu
                        } else {
                            loaded.before.report.sort
                        };
                        let (query, sort, changes_only) = loaded.archive.as_ref().map_or_else(
                            || (String::new(), defaults, false),
                            |(_, view)| (view.query.clone(), view.sort, view.changes_only),
                        );
                        Some(saved::ViewState::DockerUsage(State::Ready {
                            visit: ticket,
                            sort,
                            loaded,
                            query,
                            changes_only,
                            return_recording: None,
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
            Action::Export(visit, format) => {
                let Some(saved::ViewState::DockerUsage(State::Ready {
                    visit: current,
                    loaded,
                    query,
                    sort,
                    changes_only,
                    ..
                })) = &self.health.saved
                else {
                    return;
                };
                if !Arc::ptr_eq(&visit, current) || loaded.after.is_none() {
                    return;
                }
                let (loaded, query, sort, changes_only) =
                    (loaded.clone(), query.clone(), *sort, *changes_only);
                let subject = match format {
                    Export::Markdown => text_export::Subject::DockerUsageComparisonMarkdown,
                    Export::Archive => text_export::Subject::DockerUsageArchive,
                };
                self.begin_text_export(
                    subject,
                    move |file| {
                        let Some(after) = &loaded.after else {
                            return Err(std::io::Error::other(
                                "Choose two Docker usage snapshots to compare",
                            ));
                        };
                        let before = &loaded.before.report;
                        let paths = [loaded.before.path.as_path(), after.path.as_path()];
                        let selection = Selection {
                            query: &query,
                            sort,
                            changes_only,
                        };
                        match format {
                            Export::Markdown => before.write_comparison_markdown(
                                &after.report,
                                paths,
                                selection,
                                file,
                            ),
                            Export::Archive => before.write_comparison_archive(
                                &after.report,
                                paths,
                                selection,
                                file,
                            ),
                        }
                    },
                    ctx,
                );
            }
            Action::BackToRecording(visit) => {
                if let Some(saved::ViewState::DockerUsage(State::Ready {
                    visit: current,
                    return_recording,
                    ..
                })) = &mut self.health.saved
                    && Arc::ptr_eq(&visit, current)
                    && let Some(browser) = return_recording.take()
                {
                    self.health.saved = Some(saved::ViewState::DockerUsage(State::Recording(
                        recording::State::Ready(browser),
                    )));
                }
            }
        }
    }
}
