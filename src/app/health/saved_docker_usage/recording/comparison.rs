use super::*;
use crate::app::health::log_comparison::Origin;
use w11term::ssh::health::{
    ContainerId, LogRange,
    log_snapshot::{DockerSampleContext, DockerSampleKind, comparison::CaptureSource},
    saved::docker_usage::{
        Budget, RecordingArchive, RecordingArchiveView, RecordingChangeDirection,
        RecordingComparison, RecordingComparisonOptions, RecordingComparisonRow,
        RecordingMatchKind, format_points,
    },
};
mod regression;
mod trend;

pub(in crate::app::health) const TITLE: &str = "Docker recording comparison";
const SAVE: &str = "Save Docker recording comparison…";
const SAVE_ARCHIVE: &str = "Save reopenable Docker recording comparison…";
const SAVE_BEFORE_RECORDING: &str = "Save Before recording…";
const SAVE_AFTER_RECORDING: &str = "Save After recording…";
const EXPORT_MENU: &str = "Export Docker recording comparison";
const PAGE_SIZE: usize = 12;
const METRICS: [&str; 3] = [
    "CPU peak change",
    "Memory peak change",
    "Memory limit peak change",
];

pub enum Action {
    Loaded(Arc<()>, Result<Option<Arc<Loaded>>, String>),
    Filter(Arc<()>, String),
    Metric(Arc<()>, usize),
    MatchNames(Arc<()>, bool),
    Page(Arc<()>, usize),
    Jump(Arc<()>, usize, u64, String),
    Save(Arc<()>, Export),
    Budget(Arc<()>, budget::DraftEdit),
    SaveBudget(Arc<()>),
    Trend(Arc<()>, trend::Edit),
    CompareEvidence(Arc<()>, trend::EvidenceRequest),
    ComparePeakEvidence(Arc<()>, regression::EvidenceRequest),
}

#[derive(Clone, Copy)]
enum Evidence {
    Logs,
    Events,
}

struct EvidenceSample {
    id: ContainerId,
    range: LogRange,
    sample: DockerSampleContext,
}

impl EvidenceSample {
    fn for_point(
        path: &Path,
        point: &super::trend::Point<'_>,
        kind: DockerSampleKind,
        metric: Sort,
    ) -> Option<Self> {
        let id = ContainerId::parse(point.row()?.id.clone()).ok()?;
        let sampled_at = DateTime::parse_from_rfc3339(point.sampled_at()?)
            .ok()?
            .to_utc();
        let range = LogRange::around_sample(sampled_at)?;
        let sample = DockerSampleContext::new(
            &path.file_name()?.to_string_lossy(),
            kind,
            point.offset(),
            sampled_at,
            metric,
            point.value(metric),
        )
        .ok()?;
        Some(Self { id, range, sample })
    }
}

fn matching_connection(recording: &Recording, app: &TerminalApp) -> Option<Connection> {
    let endpoint = recording.endpoint();
    app.saved_log_connection((&endpoint.host, &endpoint.user, endpoint.port))
}

pub enum Export {
    Report,
    Archive,
    BeforeRecording,
    AfterRecording,
}

enum Input {
    Pair([PathBuf; 2]),
    Archive(PathBuf),
}

pub struct Loaded {
    paths: [PathBuf; 2],
    recordings: [Arc<Recording>; 2],
    initial_view: RecordingArchiveView,
    initial_budgets: Vec<Budget>,
    archive: Option<PathBuf>,
}

impl Loaded {
    fn open(input: Input) -> anyhow::Result<Self> {
        match input {
            Input::Pair(paths) => {
                let before =
                    Recording::open(&paths[0]).context("Opening the Before Docker recording")?;
                let after =
                    Recording::open(&paths[1]).context("Opening the After Docker recording")?;
                anyhow::ensure!(
                    before.endpoint() == after.endpoint(),
                    "Docker usage recordings must have the same SSH endpoint"
                );
                Ok(Self {
                    paths,
                    recordings: [Arc::new(before), Arc::new(after)],
                    initial_view: RecordingArchiveView::default(),
                    initial_budgets: Vec::new(),
                    archive: None,
                })
            }
            Input::Archive(path) => {
                let archive = RecordingArchive::open(&path)?;
                let initial_budgets = archive
                    .gate()
                    .map_or_else(Vec::new, |gate| gate.budgets.clone());
                let (paths, recordings, initial_view) = archive.into_parts();
                Ok(Self {
                    paths,
                    recordings: recordings.map(Arc::new),
                    initial_view,
                    initial_budgets,
                    archive: Some(path),
                })
            }
        }
    }

    fn report<'a>(
        &'a self,
        options: RecordingComparisonOptions<'a>,
    ) -> anyhow::Result<RecordingComparison<'a>> {
        self.recordings[0].compare_peaks(
            &self.recordings[1],
            self.paths.each_ref().map(PathBuf::as_path),
            options,
        )
    }
}

pub(in crate::app::health) enum State {
    Loading(Arc<()>),
    Ready(Box<Browser>),
    Failed(String),
}

impl State {
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket) => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn view(
        &self,
        app: &TerminalApp,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        match self {
            Self::Loading(_) => caption("Opening Docker recordings…").into(),
            Self::Ready(browser) => browser.view(app, export_idle, ctx),
            Self::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
        }
    }
}

pub(in crate::app::health) struct Browser {
    visit: Arc<()>,
    loaded: Arc<Loaded>,
    query: String,
    metric: usize,
    match_names: bool,
    page: usize,
    budget: budget::Draft,
    trend: Option<trend::Trend>,
}

impl Browser {
    pub(in crate::app::health::saved_docker_usage) fn renew_visit(&mut self) {
        self.visit = Arc::new(());
    }

    fn options(&self) -> RecordingComparisonOptions<'_> {
        RecordingComparisonOptions {
            filter: &self.query,
            sort: Sort::OPTIONS[self.metric].0,
            match_replacements_by_name: self.match_names,
        }
    }

    fn view(&self, app: &TerminalApp, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        if let Some(trend) = &self.trend {
            return trend.view(&self.loaded, app, &self.visit, ctx);
        }
        let report = match self.loaded.report(self.options()) {
            Ok(report) => report,
            Err(error) => return caption(&diagnostics::safe_text(&error.to_string())).into(),
        };
        let endpoint = self.loaded.recordings[0].endpoint();
        let mut fields = vec![KeyedView::new(
            "endpoint",
            caption(&diagnostics::safe_text(&diagnostics::ssh_endpoint(
                &endpoint.user,
                &endpoint.host,
                endpoint.port,
            ))),
        )];
        if let Some(path) = &self.loaded.archive {
            fields.push(KeyedView::new(
                "archive",
                caption(&diagnostics::safe_text(&path.to_string_lossy())),
            ));
        }
        for (index, label) in ["Before", "After"].into_iter().enumerate() {
            let recording = &self.loaded.recordings[index];
            let path = &self.loaded.paths[index];
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            let scope = recording.scope();
            let filter = if scope.filter.is_empty() {
                View::empty()
            } else {
                caption(&format!(
                    "Capture filter · {}",
                    diagnostics::safe_text(&scope.filter)
                ))
                .into()
            };
            fields.push(KeyedView::new(
                label,
                StackPanel::new().spacing(2.0).children((
                    detail(label, &diagnostics::safe_text(&name)),
                    caption(&format!("Started · {}", local_time(recording.started_at()))),
                    caption(&format!(
                        "{} of {} samples captured · {}",
                        recording.captured_samples(),
                        recording.scheduled_samples(),
                        diagnostics::safe_text(&scope.label())
                    )),
                    filter,
                )),
            ));
        }
        if !report.scope_matches {
            fields.push(KeyedView::new("scopes", caption("Capture scopes differ")));
        }
        if !report.schedule_matches {
            fields.push(KeyedView::new(
                "schedules",
                caption("Sampling schedules differ"),
            ));
        }
        let filter = self.visit.clone();
        let metric = self.visit.clone();
        let names = self.visit.clone();
        fields.extend([
            KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .automation_name("Filter compared Docker recordings")
                    .placeholder_text("Filter by container name or ID")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |query| message(Action::Filter(filter.clone(), query))),
                    ),
            ),
            KeyedView::new(
                "metric",
                ComboBox::new()
                    .automation_name("Docker recording comparison metric")
                    .items_source(METRICS)
                    .selected_index(Some(self.metric))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            message(Action::Metric(metric.clone(), index))
                        })
                    })),
            ),
            KeyedView::new(
                "matching",
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .children((
                        CheckBox::new()
                            .automation_name("Match Docker replacements by name")
                            .is_checked(self.match_names)
                            .on_is_checked_changed(ctx.callback(move |enabled| {
                                message(Action::MatchNames(names.clone(), enabled))
                            }))
                            .content("Match replacements by name"),
                        Border::new()
                            .grid_column(1)
                            .content(View::component::<ExportMenu>(ExportMenuInput {
                                visit: self.visit.clone(),
                                enabled: export_idle,
                                sender: ctx.sender(),
                            })),
                    )),
            ),
            KeyedView::new(
                "counts",
                caption(&format!(
                    "{} matched by ID · {} by name · {} Before only · {} After only",
                    report.counts.matched_by_id,
                    report.counts.matched_by_name,
                    report.counts.before_only,
                    report.counts.after_only,
                )),
            ),
        ]);
        if report.containers.is_empty() {
            fields.push(KeyedView::new("empty", caption("No matching containers")));
        }
        let pages = report.containers.len().div_ceil(PAGE_SIZE).max(1);
        let page = self.page.min(pages - 1);
        if pages > 1 {
            let nav = |name, page, enabled| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| message(Action::Page(visit.clone(), page))))
                    .content(name)
            };
            fields.push(KeyedView::new(
                "page",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        nav("Previous page", page.saturating_sub(1), page > 0),
                        caption(&format!("{} of {pages}", page + 1)),
                        nav("Next page", page + 1, page + 1 < pages),
                    )),
            ));
        }
        let rows: Vec<_> = report
            .containers
            .iter()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .map(|row| self.row(row, ctx))
            .collect();
        fields.push(KeyedView::new(
            "regression-budget",
            regression::view(self, report, app, export_idle, ctx),
        ));
        fields.extend(rows);
        StackPanel::new().spacing(8.0).keyed_children(fields)
    }

    fn row(&self, row: &RecordingComparisonRow<'_>, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let [before, after] = [row.before.as_ref(), row.after.as_ref()];
        let name = pair_name([before.map(|row| row.name), after.map(|row| row.name)]);
        let metric = &row.metrics[self.metric];
        let summary = match metric.observed_change {
            Some(change) => {
                let sign = match change.direction {
                    RecordingChangeDirection::Increase => "+",
                    RecordingChangeDirection::Decrease => "−",
                    RecordingChangeDirection::Unchanged => "",
                };
                let magnitude = match Sort::OPTIONS[self.metric].0 {
                    Sort::Memory => format!("{} B", change.magnitude),
                    _ => format_points(change.magnitude),
                };
                if metric.comparable {
                    format!("Change {sign}{magnitude}")
                } else {
                    format!("Observed change {sign}{magnitude} · Partial evidence")
                }
            }
            None => "Change unavailable".into(),
        };
        let matching = match row.matched_by {
            RecordingMatchKind::Id => "Matched by full ID",
            RecordingMatchKind::Name => "Replacement matched by name",
            RecordingMatchKind::BeforeOnly => "Before only",
            RecordingMatchKind::AfterOnly => "After only",
        };
        let side_view = |index: usize| {
            let label = ["Before", "After"][index];
            let reading = [&metric.before, &metric.after][index].as_ref();
            let Some((container, reading)) = [before, after][index].zip(reading) else {
                return View::empty();
            };
            let measured = format!(
                "{} ID {} · {} of {} readings",
                label, container.id, reading.measured_samples, container.present_samples
            );
            let peak_view = if let Some(peak) = &reading.peak {
                let detail = peak_detail(
                    Sort::OPTIONS[self.metric].0,
                    peak.value,
                    peak.offset_seconds,
                    peak.sampled_at,
                );
                usage_row_actions(
                    caption(&format!("{label} peak {detail}")).into(),
                    self.sample_button(
                        "Open sample",
                        format!("Open {label} peak for {name}"),
                        (index, peak.offset_seconds, container.id),
                        ctx,
                    ),
                )
            } else {
                caption(&format!("{label} peak unavailable")).into()
            };
            StackPanel::new()
                .spacing(2.0)
                .children((caption(&measured), peak_view))
        };
        let key = format!(
            "{}:{}",
            before.map_or("", |row| row.id),
            after.map_or("", |row| row.id)
        );
        let heading = detail(&name, &format!("{matching} · {summary}"));
        let heading = match before.zip(after) {
            Some((before, after)) => usage_row_actions(
                heading,
                self.trend_button([before.id, after.id], &name, ctx),
            ),
            None => heading,
        };
        KeyedView::new(
            key,
            StackPanel::new()
                .spacing(4.0)
                .children((heading, side_view(0), side_view(1))),
        )
    }

    fn sample_button(
        &self,
        label: &'static str,
        automation_name: String,
        (side, offset, id): (usize, u64, &str),
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = self.visit.clone();
        let id = id.to_owned();
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(automation_name)
            .on_click(
                ctx.callback(move |_| {
                    message(Action::Jump(visit.clone(), side, offset, id.clone()))
                }),
            )
            .content(label)
    }
}

fn peak_detail(metric: Sort, value: u64, offset: u64, sampled_at: &str) -> String {
    let value = match metric {
        Sort::Memory => format!("{value} B"),
        _ => format_percent(value),
    };
    format!("{value} · +{offset} s · {}", local_time(sampled_at))
}

fn pair_name([before, after]: [Option<&str>; 2]) -> String {
    match (before, after) {
        (Some(before), Some(after)) if before != after => {
            diagnostics::safe_text(&format!("{before} → {after}"))
        }
        _ => diagnostics::safe_text(before.or(after).unwrap_or_default()),
    }
}

#[derive(Clone)]
struct ExportMenuInput {
    visit: Arc<()>,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for ExportMenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit) && self.enabled == other.enabled
    }
}

struct ExportMenu;

impl Component for ExportMenu {
    type Input = ExportMenuInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        crate::app::title_tools::button(EXPORT_MENU)
            .width(32.0)
            .height(32.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e72d}")
                    .tooltip_with(crate::app::title_tools::below(EXPORT_MENU)),
            )
            .menu(Menu::new(
                [
                    MenuItem::item("report", SAVE),
                    MenuItem::item("archive", SAVE_ARCHIVE),
                    MenuItem::separator("recordings"),
                    MenuItem::item("before-recording", SAVE_BEFORE_RECORDING),
                    MenuItem::item("after-recording", SAVE_AFTER_RECORDING),
                ],
                input.sender.callback(move |label: String| {
                    let format = match label.as_str() {
                        SAVE => Export::Report,
                        SAVE_ARCHIVE => Export::Archive,
                        SAVE_BEFORE_RECORDING => Export::BeforeRecording,
                        SAVE_AFTER_RECORDING => Export::AfterRecording,
                        _ => return Message::ControlIdle,
                    };
                    message(Action::Save(visit.clone(), format))
                }),
            ))
    }
}

fn message(action: Action) -> Message {
    super::message(super::Action::CompareRecordings(action))
}

impl TerminalApp {
    pub(in crate::app) fn compare_saved_docker_recordings(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_docker_recording_comparison(Input::Pair(paths), ctx);
        true
    }

    pub(in crate::app) fn open_archived_docker_recordings(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_docker_recording_comparison(Input::Archive(path), ctx);
    }

    fn begin_docker_recording_comparison(&mut self, input: Input, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::DockerUsage(
            super::super::State::Recording(super::State::Comparison(State::Loading(
                ticket.clone(),
            ))),
        ));
        let rejected = message(Action::Loaded(
            ticket.clone(),
            Err("Docker recording reader is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    Loaded::open(input)
                        .map(|loaded| Some(Arc::new(loaded)))
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn docker_recording_comparison_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if let Action::Loaded(ticket, result) = action {
            if matches!(&result, Ok(Some(_))) {
                self.diagnostic_control.set_comparison(&ticket, true);
            }
            self.diagnostic_control.finish(&ticket, &result);
            let expected = matches!(&self.health.saved,
                Some(saved::ViewState::DockerUsage(super::super::State::Recording(
                    super::State::Comparison(State::Loading(current)),
                ))) if Arc::ptr_eq(current, &ticket));
            if !expected {
                return;
            }
            self.health.saved = match result {
                Ok(Some(loaded)) => {
                    if let Some(path) = &loaded.archive {
                        self.remember_diagnostic(
                            Kind::DockerUsageRecordingArchive,
                            [path.clone()],
                            ctx,
                        );
                    } else {
                        for path in &loaded.paths {
                            self.remember_diagnostic(
                                Kind::DockerUsageRecording,
                                [path.clone()],
                                ctx,
                            );
                        }
                        self.remember_diagnostic_comparison(
                            Kind::DockerUsageRecording,
                            loaded.paths.each_ref().map(|path| vec![path.clone()]),
                            ctx,
                        );
                    }
                    let metric = Sort::OPTIONS
                        .iter()
                        .position(|(sort, _)| *sort == loaded.initial_view.sort)
                        .unwrap_or_default();
                    Some(saved::ViewState::DockerUsage(
                        super::super::State::Recording(super::State::Comparison(State::Ready(
                            Box::new(Browser {
                                visit: ticket,
                                query: loaded.initial_view.query.clone(),
                                metric,
                                match_names: loaded.initial_view.match_replacements_by_name,
                                page: 0,
                                budget: budget::Draft::from_limits(&loaded.initial_budgets),
                                trend: None,
                                loaded,
                            }),
                        ))),
                    ))
                }
                Err(error) => Some(saved::ViewState::DockerUsage(
                    super::super::State::Recording(super::State::Comparison(State::Failed(error))),
                )),
                Ok(None) => None,
            };
            return;
        }
        if let Action::CompareEvidence(visit, request) = action {
            return self.compare_docker_recording_evidence(&visit, request, ctx);
        }
        if let Action::ComparePeakEvidence(visit, request) = action {
            return self.compare_docker_peak_evidence(&visit, request, ctx);
        }
        let Some(saved::ViewState::DockerUsage(super::super::State::Recording(
            super::State::Comparison(State::Ready(browser)),
        ))) = &mut self.health.saved
        else {
            return;
        };
        let visit = match &action {
            Action::Filter(visit, _)
            | Action::Metric(visit, _)
            | Action::MatchNames(visit, _)
            | Action::Page(visit, _)
            | Action::Jump(visit, ..)
            | Action::Save(visit, _)
            | Action::Budget(visit, _)
            | Action::Trend(visit, _)
            | Action::SaveBudget(visit) => visit,
            Action::Loaded(..) | Action::CompareEvidence(..) | Action::ComparePeakEvidence(..) => {
                return;
            }
        };
        if !Arc::ptr_eq(&browser.visit, visit) {
            return;
        }
        match action {
            Action::Trend(_, action) => browser.edit_trend(action),
            Action::Filter(_, text) => {
                browser.query = text;
                browser.page = 0;
            }
            Action::Metric(_, index) if index < METRICS.len() => {
                browser.metric = index;
                browser.page = 0;
            }
            Action::MatchNames(_, enabled) => {
                browser.match_names = enabled;
                browser.page = 0;
            }
            Action::Page(_, page) => browser.page = page,
            Action::Budget(_, change) => browser.budget.update(change),
            Action::SaveBudget(_) if browser.budget.expanded => {
                let Ok(limits) = browser.budget.budgets(budget::Kind::Increase) else {
                    return;
                };
                if limits.is_empty() {
                    return;
                }
                let loaded = browser.loaded.clone();
                let query = browser.query.clone();
                let sort = Sort::OPTIONS[browser.metric].0;
                let match_replacements_by_name = browser.match_names;
                self.begin_text_export(
                    text_export::Subject::DockerUsageRecordingRegression,
                    move |file| {
                        loaded
                            .report(RecordingComparisonOptions {
                                filter: &query,
                                sort,
                                match_replacements_by_name,
                            })
                            .and_then(|report| report.check_increases(&limits))
                            .map_err(std::io::Error::other)?
                            .write(file)
                    },
                    ctx,
                );
            }
            Action::Save(_, format) => {
                let loaded = browser.loaded.clone();
                let query = browser.query.clone();
                let sort = Sort::OPTIONS[browser.metric].0;
                let match_replacements_by_name = browser.match_names;
                let budgets =
                    if matches!(format, Export::Archive) && !loaded.initial_budgets.is_empty() {
                        match browser.budget.budgets(budget::Kind::Increase) {
                            Ok(limits) => limits,
                            Err(error) => {
                                self.export.status = Some(error);
                                return;
                            }
                        }
                    } else {
                        Vec::new()
                    };
                let subject = match format {
                    Export::Report => text_export::Subject::DockerUsageRecordingComparison,
                    Export::Archive => text_export::Subject::DockerUsageRecordingArchive,
                    Export::BeforeRecording | Export::AfterRecording => {
                        text_export::Subject::DockerUsageRecording
                    }
                };
                self.begin_text_export(
                    subject,
                    move |file| {
                        let options = RecordingComparisonOptions {
                            filter: &query,
                            sort,
                            match_replacements_by_name,
                        };
                        match format {
                            Export::Report => loaded
                                .report(options)
                                .map_err(std::io::Error::other)?
                                .write(file),
                            Export::Archive if !budgets.is_empty() => loaded.recordings[0]
                                .checked_comparison_archive(
                                    &loaded.recordings[1],
                                    loaded.paths.each_ref().map(PathBuf::as_path),
                                    options,
                                    &budgets,
                                )
                                .map_err(std::io::Error::other)?
                                .write(file),
                            Export::Archive => loaded.recordings[0].write_comparison_archive(
                                &loaded.recordings[1],
                                loaded.paths.each_ref().map(PathBuf::as_path),
                                options,
                                file,
                            ),
                            Export::BeforeRecording => loaded.recordings[0].write(file),
                            Export::AfterRecording => loaded.recordings[1].write(file),
                        }
                    },
                    ctx,
                );
            }
            Action::Jump(_, side, offset, id) => {
                if let Some(trend) = &browser.trend
                    && trend.selection(side) != Some((offset, id.as_str()))
                {
                    return;
                }
                let Some(recording) = browser.loaded.recordings.get(side) else {
                    return;
                };
                let Some(index) = recording.slots().iter().position(|slot| slot.offset_seconds == offset
                    && matches!(&slot.sample, RecordingSample::Captured { containers, .. } if containers.iter().any(|row| row.id == id))) else { return; };
                let mut selected = super::Browser::new(
                    Arc::new(()),
                    Some(browser.loaded.paths[side].clone()),
                    recording.clone(),
                );
                selected.selected = index;
                selected.query = id;
                let Some(saved::ViewState::DockerUsage(super::super::State::Recording(
                    super::State::Comparison(State::Ready(mut browser)),
                ))) = self.health.saved.take()
                else {
                    return;
                };
                browser.visit = Arc::new(());
                selected.return_comparison = Some(browser);
                self.health.saved = Some(saved::ViewState::DockerUsage(
                    super::super::State::Recording(super::State::Ready(Box::new(selected))),
                ));
            }
            _ => {}
        }
    }

    fn docker_evidence_browser(&self, visit: &Arc<()>, source: Connection) -> Option<&Browser> {
        if !self.health.open || self.export.pending.is_some() {
            return None;
        }
        let Some(saved::ViewState::DockerUsage(super::super::State::Recording(
            super::State::Comparison(State::Ready(browser)),
        ))) = &self.health.saved
        else {
            return None;
        };
        (Arc::ptr_eq(visit, &browser.visit)
            && matching_connection(&browser.loaded.recordings[0], self) == Some(source))
        .then_some(browser.as_ref())
    }

    fn compare_docker_evidence(
        &mut self,
        source: Connection,
        samples: [EvidenceSample; 2],
        evidence: Evidence,
        origin: Origin,
        ctx: &ComponentContext<Self>,
    ) {
        let targets = self
            .history_log_session(source.pane, source.generation)
            .context("The matching SSH pane changed")
            .and_then(|session| {
                Ok([
                    session.health_target(source.generation)?,
                    session.health_target(source.generation)?,
                ])
            });
        let sources = samples.map(|EvidenceSample { id, range, sample }| match evidence {
            Evidence::Logs => CaptureSource::DockerSample { id, range, sample },
            Evidence::Events => CaptureSource::DockerSampleEvents { id, range, sample },
        });
        self.compare_logs_from_saved_view(origin, targets, sources, None, ctx);
    }
}
