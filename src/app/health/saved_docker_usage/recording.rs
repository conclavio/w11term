use super::*;
use std::path::Path;
use w11term::ssh::health::saved::docker_usage::{
    GapReason, Recording, RecordingSample, RecordingSlot,
};

mod budget;
pub(super) mod comparison;
mod sample_tools;
mod trend;

pub(super) const TITLE: &str = "Saved Docker usage recording";
const SAVE: &str = "Save selected Docker sample…";
const PEAKS_PAGE_SIZE: usize = 24;

pub enum Action {
    Loaded(Arc<()>, Result<Option<(PathBuf, Arc<Recording>)>, String>),
    Edit(Arc<()>, Edit),
    CompareRecordings(comparison::Action),
    OpenSampleTool(Arc<()>, sample_tools::Request),
}

pub enum Edit {
    Select(usize),
    Filter(String),
    Sort(usize),
    Peaks(bool),
    Page(usize),
    Jump(u64, String),
    Baseline,
    Compare,
    Save,
    SaveRecording,
    Budget(budget::DraftEdit),
    SaveBudget,
    BackToComparison,
    Trend(trend::Edit),
}

pub(in crate::app::health) enum State {
    Loading(Arc<()>),
    Ready(Box<Browser>),
    Failed(String),
    Comparison(comparison::State),
}

impl State {
    pub(super) fn has_filter(&self) -> bool {
        match self {
            Self::Ready(browser) => browser.has_filter(),
            Self::Comparison(comparison::State::Ready(browser)) => browser.has_filter(),
            _ => false,
        }
    }

    pub(super) fn trend_back(
        &self,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(&'static str, Callback<()>)> {
        match self {
            Self::Ready(browser) => browser.trend_back(ctx),
            Self::Comparison(comparison::State::Ready(browser)) => browser.trend_back(ctx),
            _ => None,
        }
    }

    pub(super) fn captured(recording: Arc<Recording>) -> Self {
        Self::Ready(Box::new(Browser::new(Arc::new(()), None, recording)))
    }

    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket) => Some(ticket.clone()),
            Self::Comparison(state) => state.pending(),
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
            Self::Loading(_) => caption("Opening Docker usage recording…").into(),
            Self::Ready(browser) => browser.view(app, export_idle, ctx),
            Self::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Self::Comparison(state) => state.view(app, export_idle, ctx),
        }
    }
}

pub(in crate::app::health) struct Browser {
    visit: Arc<()>,
    path: Option<PathBuf>,
    recording: Arc<Recording>,
    labels: Vec<String>,
    selected: usize,
    baseline: Option<u64>,
    query: String,
    sort: Sort,
    show_peaks: bool,
    page: usize,
    budget: budget::Draft,
    return_comparison: Option<Box<comparison::Browser>>,
    sample_return_inventory: Option<Box<inventory::Browser>>,
    trend: Option<trend::Trend>,
}

impl Browser {
    fn new(visit: Arc<()>, path: Option<PathBuf>, recording: Arc<Recording>) -> Self {
        let labels = recording
            .slots()
            .iter()
            .map(|slot| {
                let label = match slot.sample {
                    RecordingSample::Captured { .. } => "Captured",
                    RecordingSample::Gap { reason } => gap_label(reason),
                };
                format!("+{} s · {label}", slot.offset_seconds)
            })
            .collect();
        Self {
            visit,
            path,
            labels,
            sort: recording.sort(),
            recording,
            selected: 0,
            baseline: None,
            query: String::new(),
            show_peaks: false,
            page: 0,
            budget: budget::Draft::default(),
            return_comparison: None,
            sample_return_inventory: None,
            trend: None,
        }
    }

    pub(super) fn captured_visit(&self) -> Option<&Arc<()>> {
        self.path.is_none().then_some(&self.visit)
    }

    pub(super) fn comparison_back(
        &self,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(&'static str, Callback<()>)> {
        let comparison = self.return_comparison.as_ref()?;
        let visit = self.visit.clone();
        Some((
            comparison.return_label(),
            ctx.callback(move |_| edit(&visit, Edit::BackToComparison)),
        ))
    }

    fn source_path(&self) -> &Path {
        self.path
            .as_deref()
            .unwrap_or_else(|| Path::new("Docker usage recording"))
    }

    fn view(&self, app: &TerminalApp, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        if let Some(trend) = &self.trend {
            return trend.view(&self.recording, &self.visit, ctx);
        }
        let endpoint = self.recording.endpoint();
        let scope = self.recording.scope();
        let select = self.visit.clone();
        let filter = self.visit.clone();
        let sort = self.visit.clone();
        let peaks = self.visit.clone();
        let mut fields = vec![
            KeyedView::new(
                "endpoint",
                detail(
                    &diagnostics::safe_text(&diagnostics::ssh_endpoint(
                        &endpoint.user,
                        &endpoint.host,
                        endpoint.port,
                    )),
                    &self.path.as_ref().map_or_else(
                        || "Captured in SSH Health".into(),
                        |path| diagnostics::safe_text(&path.to_string_lossy()),
                    ),
                ),
            ),
            KeyedView::new(
                "time",
                caption(&format!(
                    "Started · {}",
                    local_time(self.recording.started_at())
                )),
            ),
            KeyedView::new("scope", caption(&diagnostics::safe_text(&scope.label()))),
            KeyedView::new(
                "coverage",
                caption(&format!(
                    "{} of {} samples captured",
                    self.recording.captured_samples(),
                    self.recording.scheduled_samples(),
                )),
            ),
        ];
        if !scope.filter.is_empty() {
            fields.push(KeyedView::new(
                "capture-filter",
                detail("Capture filter", &diagnostics::safe_text(&scope.filter)),
            ));
        }
        fields.extend([
            KeyedView::new(
                "slot",
                ComboBox::new()
                    .automation_name("Docker recording sample")
                    .items_source(self.labels.clone())
                    .selected_index(Some(self.selected))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            edit(&select, Edit::Select(index))
                        })
                    })),
            ),
            KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter recording containers")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by container name or ID")
                    .text(&self.query)
                    .on_text_changed(ctx.callback(move |query| edit(&filter, Edit::Filter(query)))),
            ),
            KeyedView::new(
                "display",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        ComboBox::new()
                            .automation_name("Sort Docker recording usage")
                            .items_source(Sort::OPTIONS.map(|(_, label)| label))
                            .selected_index(
                                Sort::OPTIONS
                                    .iter()
                                    .position(|(option, _)| *option == self.sort),
                            )
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index.map_or(Message::ControlIdle, |index| {
                                    edit(&sort, Edit::Sort(index))
                                })
                            })),
                        CheckBox::new()
                            .automation_name("Show recording peaks")
                            .is_checked(self.show_peaks)
                            .on_is_checked_changed(
                                ctx.callback(move |checked| edit(&peaks, Edit::Peaks(checked))),
                            )
                            .content("Show peaks"),
                    )),
            ),
        ]);
        fields.push(KeyedView::new(
            "budget",
            self.budget.view(self, export_idle, ctx),
        ));
        if self.show_peaks {
            self.append_peaks(&mut fields, ctx);
        } else if let Some(slot) = self.recording.slots().get(self.selected) {
            if let Some(offset) = self.baseline {
                fields.push(KeyedView::new(
                    "baseline",
                    caption(&format!("Baseline · +{offset} s")),
                ));
            }
            self.append_sample(
                &mut fields,
                slot,
                self.sample_connection(app),
                export_idle,
                ctx,
            );
        }
        StackPanel::new().spacing(8.0).keyed_children(fields)
    }

    fn append_sample(
        &self,
        fields: &mut Vec<KeyedView>,
        slot: &RecordingSlot,
        source: Option<Connection>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        match &slot.sample {
            RecordingSample::Captured {
                sampled_at,
                containers,
            } => {
                let measured = containers.iter().filter(|row| row.usage.is_some()).count();
                fields.push(KeyedView::new(
                    "sample-time",
                    caption(&format!("Sampled · {}", local_time(sampled_at))),
                ));
                fields.push(KeyedView::new(
                    "sample-coverage",
                    caption(&format!(
                        "Usage reported for {measured} of {} containers",
                        containers.len()
                    )),
                ));
                let save = self.visit.clone();
                fields.push(KeyedView::new(
                    "save",
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name(SAVE)
                        .is_enabled(export_idle)
                        .on_click(ctx.callback(move |_| edit(&save, Edit::Save)))
                        .content(SAVE),
                ));
                let baseline = self.visit.clone();
                let compare = self.visit.clone();
                let is_baseline = self.baseline == Some(slot.offset_seconds);
                fields.push(KeyedView::new(
                    "comparison",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(!is_baseline)
                                .on_click(ctx.callback(move |_| edit(&baseline, Edit::Baseline)))
                                .content("Set baseline"),
                            Button::new()
                                .is_enabled(self.baseline.is_some() && !is_baseline)
                                .on_click(ctx.callback(move |_| edit(&compare, Edit::Compare)))
                                .content("Compare with baseline"),
                        )),
                ));
                if source.is_none() && !containers.is_empty() {
                    fields.push(KeyedView::new(
                        "sample-tools-unavailable",
                        caption("Use a matching SSH pane to view logs and events for this sample"),
                    ));
                }
                append_usage_rows(
                    fields,
                    containers,
                    self.recording.sort(),
                    &self.query,
                    self.sort,
                    |row| {
                        let [logs, events] = source.map_or_else(
                            || [View::empty(), View::empty()],
                            |source| {
                                self.sample_tool_buttons(
                                    row,
                                    slot.offset_seconds,
                                    source,
                                    export_idle,
                                    ctx,
                                )
                            },
                        );
                        Some(
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(4.0)
                                .children((
                                    self.trend_button(&row.id, &row.name, ctx),
                                    logs,
                                    events,
                                )),
                        )
                    },
                );
            }
            RecordingSample::Gap { reason } => fields.push(KeyedView::new(
                "gap",
                caption(&format!(
                    "+{} s · {}",
                    slot.offset_seconds,
                    gap_label(*reason)
                )),
            )),
        }
    }

    fn selected_capture(&self) -> Option<u64> {
        self.recording
            .slots()
            .get(self.selected)
            .filter(|slot| matches!(slot.sample, RecordingSample::Captured { .. }))
            .map(|slot| slot.offset_seconds)
    }

    fn comparison(&self) -> Option<Loaded> {
        let before = self.baseline?;
        let after = self.selected_capture().filter(|offset| *offset != before)?;
        let path = self.source_path();
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let snapshot = |offset| {
            Snapshot::from_report(
                PathBuf::from(format!("{name} (+{offset} s)")),
                self.recording.snapshot_at(offset)?,
            )
        };
        Some(Loaded {
            before: snapshot(before).ok()?,
            after: Some(snapshot(after).ok()?),
            archive: None,
        })
    }

    fn append_peaks(&self, fields: &mut Vec<KeyedView>, ctx: &ViewContext<TerminalApp>) {
        let terms: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut rows: Vec<_> = self
            .recording
            .container_summaries()
            .into_iter()
            .filter_map(|row| {
                if !matches_container(row.name, row.id, &terms) {
                    return None;
                }
                let metric = row
                    .metrics
                    .iter()
                    .position(|metric| metric.metric == self.sort)?;
                Some((row, metric))
            })
            .collect();
        rows.sort_unstable_by(|(left, left_metric), (right, right_metric)| {
            let value = |metric: &w11term::ssh::health::saved::docker_usage::RecordingMetric| {
                metric.peak.as_ref().map(|peak| peak.value)
            };
            value(&right.metrics[*right_metric])
                .cmp(&value(&left.metrics[*left_metric]))
                .then_with(|| left.name.cmp(right.name))
                .then_with(|| left.id.cmp(right.id))
        });
        if rows.is_empty() {
            fields.push(KeyedView::new(
                "no-peaks",
                caption("No matching containers"),
            ));
            return;
        }
        let pages = rows.len().div_ceil(PEAKS_PAGE_SIZE);
        let page = self.page.min(pages - 1);
        for (row, index) in rows
            .into_iter()
            .skip(page * PEAKS_PAGE_SIZE)
            .take(PEAKS_PAGE_SIZE)
        {
            let metric = &row.metrics[index];
            let name = diagnostics::safe_text(row.name);
            let (label, jump) = match &metric.peak {
                Some(peak) => {
                    let visit = self.visit.clone();
                    let id = row.id.to_owned();
                    let offset = peak.offset_seconds;
                    let value = trend::format_value(self.sort, peak.value);
                    let jump = Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name(format!("Open peak sample for {name}"))
                        .on_click(
                            ctx.callback(move |_| edit(&visit, Edit::Jump(offset, id.clone()))),
                        )
                        .content(format!("Open sample at +{offset} s"));
                    (format!("Peak {value}"), jump)
                }
                None => ("Peak unavailable".into(), View::empty()),
            };
            let body = StackPanel::new().spacing(2.0).children((
                detail(&name, &label),
                caption(&format!("ID {}", row.id)).is_text_selection_enabled(true),
                caption(&format!(
                    "{} measured · {} present · {} captured samples",
                    metric.measured_samples,
                    row.present_samples,
                    self.recording.captured_samples(),
                )),
                jump,
            ));
            fields.push(KeyedView::new(
                row.id,
                usage_row_actions(body, self.trend_button(row.id, row.name, ctx)),
            ));
        }
        if pages > 1 {
            let navigation = |label: &'static str, target: usize, enabled| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| edit(&visit, Edit::Page(target))))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "peak-pages",
                StackPanel::new()
                    .spacing(8.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        navigation("Previous page", page.saturating_sub(1), page > 0),
                        caption(&format!("{} of {pages}", page + 1)),
                        navigation("Next page", page + 1, page + 1 < pages),
                    )),
            ));
        }
    }
}

fn gap_label(reason: GapReason) -> &'static str {
    match reason {
        GapReason::CaptureFailed => "Capture failed",
        GapReason::MissedInterval => "Missed interval",
    }
}

fn local_time(timestamp: &str) -> String {
    DateTime::parse_from_rfc3339(timestamp)
        .map(format_sample_time)
        .unwrap_or_else(|_| diagnostics::safe_text(timestamp))
}

fn message(action: Action) -> Message {
    super::message(super::Action::Recording(action))
}

fn edit(visit: &Arc<()>, action: Edit) -> Message {
    message(Action::Edit(visit.clone(), action))
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_docker_recording(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::DockerUsage(super::State::Recording(
            State::Loading(ticket.clone()),
        )));
        let rejected = message(Action::Loaded(
            ticket.clone(),
            Err("Docker recording reader is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    Recording::open(&path)
                        .map(|loaded| Some((path, Arc::new(loaded))))
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn saved_docker_recording_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::OpenSampleTool(visit, request) => {
                self.open_docker_recording_sample_tool(&visit, request)
            }
            Action::CompareRecordings(action) => {
                self.docker_recording_comparison_action(action, ctx)
            }
            Action::Loaded(ticket, result) => {
                self.diagnostic_control.finish(&ticket, &result);
                let Some(saved::ViewState::DockerUsage(super::State::Recording(State::Loading(
                    pending,
                )))) = &self.health.saved
                else {
                    return;
                };
                if !Arc::ptr_eq(pending, &ticket) {
                    return;
                }
                let ready = match result {
                    Ok(Some((path, recording))) => {
                        self.remember_diagnostic(Kind::DockerUsageRecording, [path.clone()], ctx);
                        State::Ready(Box::new(Browser::new(ticket, Some(path), recording)))
                    }
                    Err(error) => State::Failed(error),
                    Ok(None) => {
                        self.health.saved = None;
                        return;
                    }
                };
                self.health.saved = Some(saved::ViewState::DockerUsage(super::State::Recording(
                    ready,
                )));
            }
            Action::Edit(visit, action) => {
                let Some(saved::ViewState::DockerUsage(super::State::Recording(State::Ready(
                    browser,
                )))) = &mut self.health.saved
                else {
                    return;
                };
                if !Arc::ptr_eq(&browser.visit, &visit) {
                    return;
                }
                match action {
                    Edit::Trend(action) => browser.edit_trend(action),
                    Edit::Select(index)
                        if index != browser.selected
                            && index < browser.recording.scheduled_samples() =>
                    {
                        browser.selected = index;
                        browser.show_peaks = false;
                    }
                    Edit::Filter(query) => {
                        browser.query = query;
                        browser.page = 0;
                    }
                    Edit::Sort(index) => {
                        if let Some(&(sort, _)) = Sort::OPTIONS.get(index) {
                            browser.sort = sort;
                            browser.page = 0;
                        }
                    }
                    Edit::Peaks(show) => browser.show_peaks = show,
                    Edit::Page(page) => browser.page = page,
                    Edit::Jump(offset, id) => {
                        if let Some(index) = browser
                            .recording
                            .slots()
                            .iter()
                            .position(|slot| slot.offset_seconds == offset)
                        {
                            browser.jump_to_sample(index, id);
                        }
                    }
                    Edit::Baseline => {
                        if let Some(offset) = browser.selected_capture() {
                            browser.baseline = Some(offset);
                        }
                    }
                    Edit::Compare => {
                        let Some(loaded) = browser.comparison() else {
                            return;
                        };
                        let query = browser.query.clone();
                        let sort = browser.sort;
                        let Some(saved::ViewState::DockerUsage(super::State::Recording(
                            State::Ready(mut browser),
                        ))) = self.health.saved.take()
                        else {
                            return;
                        };
                        browser.visit = Arc::new(());
                        self.health.saved =
                            Some(saved::ViewState::DockerUsage(super::State::Ready {
                                visit: Arc::new(()),
                                loaded: Arc::new(loaded),
                                query,
                                sort,
                                changes_only: false,
                                return_recording: Some(browser),
                            }));
                    }
                    Edit::Save if self.export.pending.is_none() => {
                        let Some(offset) = browser.selected_capture() else {
                            return;
                        };
                        let recording = browser.recording.clone();
                        self.begin_text_export(
                            text_export::Subject::DockerUsageSnapshot,
                            move |file| {
                                recording
                                    .snapshot_at(offset)
                                    .map_err(std::io::Error::other)?
                                    .write(file)
                            },
                            ctx,
                        );
                    }
                    Edit::SaveRecording if browser.captured_visit().is_some() => {
                        let recording = browser.recording.clone();
                        self.save_docker_usage_recording(recording, ctx);
                    }
                    Edit::Budget(edit) => browser.budget.update(edit),
                    Edit::SaveBudget if browser.budget.expanded => {
                        let Ok(limits) = browser.budget.budgets(budget::Kind::Peak) else {
                            return;
                        };
                        if limits.is_empty() {
                            return;
                        }
                        let recording = browser.recording.clone();
                        let path = browser.source_path().to_path_buf();
                        let query = browser.query.clone();
                        self.begin_text_export(
                            text_export::Subject::DockerUsageRecordingCheck,
                            move |file| {
                                recording
                                    .check_peaks(&path, &query, &limits)
                                    .map_err(std::io::Error::other)?
                                    .write(file)
                            },
                            ctx,
                        );
                    }
                    Edit::BackToComparison => {
                        if let Some(comparison) = browser.return_comparison.take() {
                            self.health.saved =
                                Some(saved::ViewState::DockerUsage(super::State::Recording(
                                    State::Comparison(comparison::State::Ready(comparison)),
                                )));
                        }
                    }
                    _ => (),
                }
            }
        }
    }
}
