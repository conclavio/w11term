use super::*;
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};
use w11term::{
    diagnostic_history::Kind,
    openrouter::Task as AnalysisTask,
    ssh::health::{
        HISTORY_SLOTS,
        process_io::{
            StorageDirection,
            history::{Archive, ArchiveEntry, Observation, Report, Status, budget::BudgetReport},
        },
    },
};

mod budgets;
mod comparison;
mod peak_logs;

const TITLE: &str = "Saved process storage I/O history";
const COMPARISON_TITLE: &str = "Process storage I/O history comparison";
const RECORDING_TITLE: &str = "Process storage I/O recording";
const WATCH_TITLE: &str = "Recent process storage I/O";
pub(super) const SAVE_WATCH: &str = "Save storage history…";
const BASELINE: &str = "Compare with saved process storage history…";
const SAVE_COMPARISON: &str = "Save reopenable process storage comparison…";
const RECORDING_NAME: &str = "Timed recording";
const PEAK_LOGS: &str = "Journal around storage peak…";

enum Location {
    File(PathBuf),
    Embedded(String),
}

pub struct SavedHistory {
    location: Location,
    report: Arc<Report>,
}

impl SavedHistory {
    fn open(path: PathBuf) -> anyhow::Result<Self> {
        let report = Report::open(&path)?;
        Ok(Self {
            location: Location::File(path),
            report: Arc::new(report),
        })
    }

    fn embedded(entry: ArchiveEntry) -> Self {
        Self {
            location: Location::Embedded(entry.name),
            report: Arc::new(entry.history),
        }
    }

    fn label(&self) -> Cow<'_, str> {
        match &self.location {
            Location::File(path) => path.to_string_lossy(),
            Location::Embedded(name) => Cow::Borrowed(name),
        }
    }

    fn name(&self) -> Cow<'_, str> {
        match &self.location {
            Location::File(path) => path.file_name().map_or_else(
                || Cow::Borrowed("Unnamed history"),
                std::ffi::OsStr::to_string_lossy,
            ),
            Location::Embedded(name) => Cow::Borrowed(name),
        }
    }

    fn file(&self) -> Option<&Path> {
        match &self.location {
            Location::File(path) => Some(path),
            Location::Embedded(_) => None,
        }
    }
}

pub struct Loaded {
    before: SavedHistory,
    after: Option<SavedHistory>,
    archive: Option<PathBuf>,
}

enum OpenSource {
    Files(PathBuf, Option<PathBuf>),
    Archive(PathBuf),
}

impl OpenSource {
    fn load(self) -> anyhow::Result<Loaded> {
        match self {
            Self::Files(before, after) => {
                let before = SavedHistory::open(before).context(if after.is_some() {
                    "Opening the Before storage history"
                } else {
                    "Opening the process storage history"
                })?;
                let after = after
                    .map(SavedHistory::open)
                    .transpose()
                    .context("Opening the After storage history")?;
                Ok(Loaded {
                    before,
                    after,
                    archive: None,
                })
            }
            Self::Archive(path) => {
                let archive = Archive::open(&path)?;
                Ok(Loaded {
                    before: SavedHistory::embedded(archive.before),
                    after: Some(SavedHistory::embedded(archive.after)),
                    archive: Some(path),
                })
            }
        }
    }
}

pub enum HistoryAction {
    Review(Arc<()>),
    Choose(Arc<()>),
    Selected(Arc<()>, Result<Option<Box<SavedHistory>>, String>),
    Back(Arc<()>),
    SaveComparison(Arc<()>),
    SaveBudgetReport(Arc<()>, Arc<BudgetReport>),
}

#[derive(Clone)]
pub(super) struct RecordingView {
    visit: Arc<()>,
    log_visit: Arc<()>,
    report: Arc<Report>,
    picker: Option<Arc<()>>,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct Visit {
    token: Arc<()>,
    budgets: budgets::Draft,
}

pub(super) enum State {
    Loading(Arc<()>, bool),
    Ready(Visit, Box<Loaded>),
    Failed(String, bool),
    Watch {
        visit: Arc<()>,
        source: Connection,
        report: Arc<Report>,
        slots: usize,
        service: Option<Box<inventory::Browser>>,
    },
    Recording(RecordingView),
    Compared {
        visit: Visit,
        baseline: Box<SavedHistory>,
        recording: RecordingView,
    },
}

// Both analysis and journal navigation use the displayed reports in their
// displayed order. Only the journal needs a matching live SSH connection.
struct Reports<'a> {
    visit: &'a Arc<()>,
    before: &'a Report,
    after: Option<&'a Report>,
    watch_slots: Option<usize>,
}

impl State {
    fn reports(&self) -> Option<Reports<'_>> {
        let (visit, before, after) = match self {
            Self::Ready(visit, loaded) => (
                &visit.token,
                &loaded.before.report,
                loaded.after.as_ref().map(|after| after.report.as_ref()),
            ),
            Self::Watch { visit, report, .. } => (visit, report, None),
            Self::Recording(recording) if recording.picker.is_none() => {
                (&recording.log_visit, &recording.report, None)
            }
            Self::Compared {
                visit,
                baseline,
                recording,
            } => (
                &visit.token,
                &baseline.report,
                Some(recording.report.as_ref()),
            ),
            _ => return None,
        };
        Some(Reports {
            visit,
            before,
            after,
            watch_slots: match self {
                Self::Watch { slots, .. } => Some(*slots),
                _ => None,
            },
        })
    }

    fn analysis(&self, expected: &Arc<()>) -> Option<(AnalysisTask, String)> {
        let reports = self.reports()?;
        if !Arc::ptr_eq(expected, reports.visit) {
            return None;
        }
        let task = if reports.after.is_some() {
            AnalysisTask::ProcessStorageComparison
        } else {
            AnalysisTask::ProcessStorage
        };
        let text = w11term::ssh::health::process_io::history::analysis::review(
            reports.before,
            reports.after,
            reports.watch_slots,
        );
        Some((task, text))
    }

    pub(super) fn recording(visit: Arc<()>, report: Arc<Report>) -> Self {
        Self::Recording(RecordingView {
            visit,
            log_visit: Arc::new(()),
            report,
            picker: None,
            error: None,
        })
    }

    pub(super) fn inspection_visit(&self) -> Option<&Arc<()>> {
        match self {
            Self::Watch { visit, .. } => Some(visit),
            Self::Recording(recording) => Some(&recording.visit),
            _ => None,
        }
    }

    pub(super) fn comparison_back(&self) -> Option<Message> {
        let Self::Compared { visit, .. } = self else {
            return None;
        };
        Some(history_message(HistoryAction::Back(visit.token.clone())))
    }

    pub(super) fn watch_for_save(&self, expected: &Arc<()>) -> Option<Arc<Report>> {
        match self {
            Self::Watch { visit, report, .. } if Arc::ptr_eq(visit, expected) => {
                Some(report.clone())
            }
            _ => None,
        }
    }

    fn comparison_visit(&self) -> Option<&Arc<()>> {
        match self {
            Self::Ready(visit, loaded) if loaded.after.is_some() => Some(&visit.token),
            Self::Compared { visit, .. } => Some(&visit.token),
            _ => None,
        }
    }

    pub(super) fn renew_log_visit(&mut self) {
        match self {
            Self::Ready(visit, _) | Self::Compared { visit, .. } => visit.token = Arc::new(()),
            Self::Watch { visit, .. } => *visit = Arc::new(()),
            Self::Recording(recording) => recording.log_visit = Arc::new(()),
            _ => {}
        }
    }

    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket, _) => Some(ticket.clone()),
            _ => None,
        }
    }

    fn is_comparison(&self) -> bool {
        match self {
            Self::Loading(_, comparison) | Self::Failed(_, comparison) => *comparison,
            Self::Ready(_, loaded) => loaded.after.is_some(),
            Self::Compared { .. } => true,
            Self::Watch { .. } | Self::Recording(..) => false,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Watch { .. } => WATCH_TITLE,
            Self::Recording(..) => RECORDING_TITLE,
            _ if self.is_comparison() => COMPARISON_TITLE,
            _ => TITLE,
        }
    }

    pub(super) fn view(
        &self,
        export_idle: bool,
        can_analyze: bool,
        session: Option<&Session>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let comparison = self.is_comparison();
        let journals = session.and_then(|session| self.journals(session));
        let heading = |index| {
            let age = TextBlock::new()
                .text(bucket_age(index))
                .text_wrapping(TextWrapping::Wrap)
                .vertical_alignment(VerticalAlignment::Center);
            if let Some(button) = journals
                .as_ref()
                .and_then(|j| j.interval_button(index, export_idle, ctx))
            {
                Grid::new()
                    .columns([GridLength::Auto, GridLength::STAR])
                    .column_spacing(4.0)
                    .children((button, Border::new().grid_column(1).content(age)))
            } else {
                age.into()
            }
        };
        let body = match self {
            Self::Loading(_, _) => caption("Opening saved process storage I/O data…").into(),
            Self::Failed(error, _) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready(visit, loaded) => match &loaded.after {
                Some(after) => comparison::view(
                    visit,
                    &loaded.before,
                    &after.report,
                    Some(&after.label()),
                    export_idle,
                    &heading,
                    ctx,
                ),
                None => report_view(
                    &loaded.before.report,
                    ReportView::File(&loaded.before.label()),
                    &heading,
                ),
            },
            Self::Watch { report, slots, .. } => {
                report_view(report, ReportView::Watch(*slots), &heading)
            }
            Self::Recording(recording) => {
                let notice = if recording.picker.is_some() {
                    Some("Opening baseline process storage I/O history…")
                } else {
                    recording.error.as_deref()
                };
                report_view(&recording.report, ReportView::Recording(notice), &heading)
            }
            Self::Compared {
                visit,
                baseline,
                recording,
            } => comparison::view(
                visit,
                baseline,
                &recording.report,
                None,
                export_idle,
                &heading,
                ctx,
            ),
        };
        let body = if let Some(journal) = journals
            .as_ref()
            .and_then(|j| j.peak_button(export_idle, ctx))
        {
            StackPanel::new().spacing(6.0).children((journal, body))
        } else {
            body
        };
        let (action, back, close) = match self {
            Self::Watch { visit, .. } => {
                let save = visit.clone();
                (
                    Some(saved::comparison_button(
                        SAVE_WATCH,
                        "\u{e74e}",
                        export_idle,
                        ctx.callback(move |_| {
                            recording::message(recording::Action::SaveInspection(save.clone()))
                        }),
                    )),
                    Some(return_to_health(visit, ctx)),
                    "Close recent process storage I/O",
                )
            }
            Self::Recording(recording) => {
                let visit = recording.visit.clone();
                let can_act = export_idle && recording.picker.is_none();
                let actions = StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .children((
                        saved::comparison_button(
                            BASELINE,
                            "\u{e8ab}",
                            can_act,
                            ctx.callback(move |_| {
                                history_message(HistoryAction::Choose(visit.clone()))
                            }),
                        ),
                        recording_save(recording, can_act, ctx),
                    ));
                (
                    Some(actions),
                    Some(return_to_health(&recording.visit, ctx)),
                    "Close process storage I/O recording",
                )
            }
            Self::Compared {
                visit, recording, ..
            } => {
                let back = visit.token.clone();
                let actions = StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .children((
                        comparison_save(&visit.token, export_idle, ctx),
                        recording_save(recording, export_idle, ctx),
                    ));
                (
                    Some(actions),
                    Some((
                        "Return to process storage recording",
                        ctx.callback(move |_| history_message(HistoryAction::Back(back.clone()))),
                    )),
                    "Close process storage I/O history comparison",
                )
            }
            Self::Ready(visit, loaded) if loaded.after.is_some() => (
                Some(comparison_save(&visit.token, export_idle, ctx)),
                None,
                "Close process storage I/O history comparison",
            ),
            _ if comparison => (None, None, "Close process storage I/O history comparison"),
            _ => (None, None, "Close saved process storage I/O history"),
        };
        let action = if let Some(reports) = self.reports() {
            let visit = reports.visit.clone();
            let review = saved::comparison_button(
                if comparison {
                    "Review storage comparison with OpenRouter…"
                } else {
                    "Review storage history with OpenRouter…"
                },
                "\u{e8f2}",
                export_idle && can_analyze,
                ctx.callback(move |_| history_message(HistoryAction::Review(visit.clone()))),
            );
            Some(match action {
                Some(existing) => StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .children((existing, review)),
                None => review,
            })
        } else {
            action
        };
        let mut scroll = ScrollViewer::new();
        if comparison {
            scroll = scroll.horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto);
        }
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        self.title(),
                        close,
                        ctx.callback(|_| Message::Health(Action::Close)),
                        action,
                        back,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(10.0)
                    .content(scroll.content(body)),
            ))
    }
}

fn return_to_health(
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> (&'static str, Callback<()>) {
    let visit = visit.clone();
    (
        "Return to SSH Health",
        ctx.callback(move |_| {
            recording::message(recording::Action::ReturnFromInspection(visit.clone()))
        }),
    )
}

fn recording_save(
    recording: &RecordingView,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = recording.visit.clone();
    saved::comparison_button(
        recording::PROCESS_SAVE,
        "\u{e74e}",
        enabled,
        ctx.callback(move |_| recording::message(recording::Action::Save(visit.clone()))),
    )
}

fn comparison_save(visit: &Arc<()>, enabled: bool, ctx: &ViewContext<TerminalApp>) -> View {
    let visit = visit.clone();
    saved::comparison_button(
        SAVE_COMPARISON,
        "\u{e792}",
        enabled,
        ctx.callback(move |_| history_message(HistoryAction::SaveComparison(visit.clone()))),
    )
}

fn history_message(action: HistoryAction) -> Message {
    Message::Health(Action::ProcessStorageHistory(action))
}

#[derive(Clone, Copy)]
enum ReportView<'a> {
    File(&'a str),
    Recording(Option<&'a str>),
    Watch(usize),
}

fn metadata(report: &Report, view: ReportView<'_>) -> Vec<KeyedView> {
    let watch = matches!(view, ReportView::Watch(_));
    let (host, user, port) = report.endpoint();
    let (pid, start) = report.identity();
    let status = report.termination.map_or_else(
        || match (report.recording_seconds, report.status) {
            (Some(seconds), _) => format!("Completed {seconds}-second recording"),
            (None, Status::Stopped) if watch => "Storage history stopped".into(),
            (None, _) if watch => "Storage history paused".into(),
            (None, Status::Running) => "Watching when saved".into(),
            (None, Status::Paused) => "Paused when saved".into(),
            (None, Status::Stopped) => "Stopped when saved".into(),
        },
        |end| end.label(),
    );
    let mut rows = Vec::new();
    if let ReportView::File(label) = view {
        rows.push(KeyedView::new(
            "path",
            caption(&diagnostics::safe_text(label)),
        ));
    }
    rows.extend([
        KeyedView::new(
            "endpoint",
            caption(&diagnostics::safe_text(&diagnostics::ssh_endpoint(
                user, host, port,
            ))),
        ),
        KeyedView::new(
            "identity",
            caption(&format!("PID {pid} · Start time {start} ticks")),
        ),
        KeyedView::new("state", caption(&status)),
    ]);
    if let Ok(saved) = report.saved_at() {
        let label = if watch { "Captured" } else { "Saved" };
        rows.push(KeyedView::new(
            "saved",
            caption(&format!("{label} · {}", local_time(saved))),
        ));
    }
    rows
}

fn report_view(report: &Report, view: ReportView<'_>, heading: &impl Fn(usize) -> View) -> View {
    let mut rows = metadata(report, view);
    if let ReportView::Recording(Some(notice)) = view {
        rows.insert(0, KeyedView::new("baseline-status", caption(notice)));
    }
    rows.extend(charts(&report.buckets));
    rows.push(KeyedView::new(
        "intervals",
        caption("5-second buckets · oldest first"),
    ));
    let padding = match view {
        ReportView::Watch(slots) => HISTORY_SLOTS - slots,
        _ => 0,
    };
    rows.extend(
        report
            .buckets
            .iter()
            .enumerate()
            .skip(padding)
            .map(|(index, point)| {
                KeyedView::new(
                    format!("bucket-{index}"),
                    StackPanel::new()
                        .spacing(2.0)
                        .margin(Thickness::xy(0.0, 4.0))
                        .children((heading(index), caption(&bucket_reading(point.as_ref())))),
                )
            }),
    );
    StackPanel::new().spacing(5.0).keyed_children(rows)
}

pub(super) fn bucket_age(index: usize) -> String {
    let seconds = (HISTORY_SLOTS - 1 - index) as u64 * POLL.as_secs();
    format!("{seconds} s before latest bucket")
}

fn bucket_reading(point: Option<&Observation>) -> String {
    point.map_or_else(
        || "No measured interval".into(),
        |point| {
            let time = point
                .sample_time()
                .map_or_else(|_| "Unavailable".into(), local_time);
            format!("{time}\n{}", rate_summary(point))
        },
    )
}

fn local_time(time: chrono::DateTime<chrono::FixedOffset>) -> String {
    time.with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string()
}

pub(super) fn rate_summary(reading: &Observation) -> String {
    let display = |rate: Option<u64>| rate.map_or_else(|| "unavailable".into(), format_rate);
    format!(
        "Read {} · Write {} over {:.2} s",
        display(reading.read_bytes_per_second),
        display(reading.write_bytes_per_second),
        reading.interval_seconds,
    )
}

fn format_rate(rate: u64) -> String {
    format!("{}/s", bytes(rate))
}

type Series = [Option<u64>; HISTORY_SLOTS];

fn series(points: &[Option<Observation>; HISTORY_SLOTS]) -> [Series; 2] {
    [StorageDirection::Read, StorageDirection::Write]
        .map(|direction| std::array::from_fn(|index| points[index].as_ref()?.rate(direction)))
}

fn plot(label: &str, points: Series, scale: u64) -> Option<View> {
    let chart = resource_history::chart(label, points, scale, 12.0, format_rate)?;
    Some(
        StackPanel::new()
            .spacing(2.0)
            .children((caption(label), chart)),
    )
}

pub(super) fn charts(
    points: &[Option<Observation>; HISTORY_SLOTS],
) -> impl Iterator<Item = KeyedView> {
    let [read, write] = series(points);
    let scale = read
        .iter()
        .chain(&write)
        .flatten()
        .copied()
        .max()
        .unwrap_or(1)
        .max(1);
    [
        ("watch-read", "Storage read rate", read),
        ("watch-write", "Storage write rate", write),
    ]
    .into_iter()
    .filter_map(move |(key, label, points)| Some(KeyedView::new(key, plot(label, points, scale)?)))
}

impl TerminalApp {
    pub(in crate::app) fn reviewed_storage_reading(
        &self,
        expected: &Arc<()>,
        after: bool,
        number: usize,
    ) -> Option<(usize, &Observation)> {
        let saved::ViewState::ProcessStorageHistory(state) = self.health.saved.as_ref()? else {
            return None;
        };
        let reports = state.reports()?;
        if !self.health.open || !Arc::ptr_eq(reports.visit, expected) {
            return None;
        }
        let report = if after {
            reports.after?
        } else {
            reports.before
        };
        w11term::ssh::health::process_io::history::analysis::reading(
            report,
            reports.watch_slots,
            number,
        )
    }

    pub(super) fn process_storage_history_action(
        &mut self,
        action: HistoryAction,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            HistoryAction::Review(visit) => {
                if self.health.open
                    && self.export.pending.is_none()
                    && let Some(saved::ViewState::ProcessStorageHistory(state)) = &self.health.saved
                    && let Some((task, text)) = state.analysis(&visit)
                {
                    self.review_storage_history(task, &visit, text, ctx);
                }
            }
            HistoryAction::Choose(visit) => self.choose_process_storage_baseline(&visit, ctx),
            HistoryAction::Selected(ticket, result) => {
                let Some(saved::ViewState::ProcessStorageHistory(state)) = &mut self.health.saved
                else {
                    return;
                };
                let State::Recording(recording) = state else {
                    return;
                };
                if !recording
                    .picker
                    .as_ref()
                    .is_some_and(|picker| Arc::ptr_eq(picker, &ticket))
                {
                    return;
                }
                recording.picker = None;
                match result {
                    Ok(Some(baseline)) => {
                        *state = State::Compared {
                            visit: Visit::default(),
                            baseline,
                            recording: recording.clone(),
                        };
                    }
                    Ok(None) => {}
                    Err(error) => {
                        recording.error = Some(format!(
                            "Could not open the process storage baseline · {}",
                            diagnostics::safe_text(&error),
                        ))
                    }
                }
            }
            HistoryAction::Back(ticket) => {
                if let Some(saved::ViewState::ProcessStorageHistory(state)) = &mut self.health.saved
                    && let State::Compared {
                        visit, recording, ..
                    } = state
                    && Arc::ptr_eq(&visit.token, &ticket)
                {
                    *state = State::Recording(recording.clone());
                }
            }
            HistoryAction::SaveComparison(visit) => {
                self.save_process_storage_comparison(&visit, ctx)
            }
            HistoryAction::SaveBudgetReport(visit, report) => {
                if let Some(saved::ViewState::ProcessStorageHistory(state)) = &self.health.saved
                    && state
                        .comparison_visit()
                        .is_some_and(|current| Arc::ptr_eq(current, &visit))
                {
                    self.begin_text_export(
                        text_export::Subject::SshProcessStorageBudget,
                        move |file| report.write(file),
                        ctx,
                    );
                }
            }
        }
    }

    fn save_process_storage_comparison(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let (before, after, after_name) = match &self.health.saved {
            Some(saved::ViewState::ProcessStorageHistory(State::Ready(current, loaded)))
                if Arc::ptr_eq(&current.token, visit) =>
            {
                let Some(after) = &loaded.after else { return };
                (&loaded.before, after.report.as_ref(), after.name())
            }
            Some(saved::ViewState::ProcessStorageHistory(State::Compared {
                visit: current,
                baseline,
                recording,
            })) if Arc::ptr_eq(&current.token, visit) => (
                baseline.as_ref(),
                recording.report.as_ref(),
                Cow::Borrowed(RECORDING_NAME),
            ),
            _ => return,
        };
        let archive = Archive::new([(&before.name(), &before.report), (&after_name, after)]);
        self.begin_text_export(
            text_export::Subject::SshProcessStorageComparison,
            move |file| archive.write(file),
            ctx,
        );
    }

    fn choose_process_storage_baseline(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let Some(owner) = self
            .keyboard
            .hwnd()
            .filter(|_| self.export.pending.is_none())
        else {
            return;
        };
        let Some(saved::ViewState::ProcessStorageHistory(State::Recording(recording))) =
            &mut self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(&recording.visit, visit) || recording.picker.is_some() {
            return;
        }
        let owner = owner.0 as usize;
        let ticket = Arc::new(());
        recording.picker = Some(ticket.clone());
        recording.error = None;
        let rejected = history_message(HistoryAction::Selected(
            ticket.clone(),
            Err("Process storage comparison worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let selection =
                        file_picker::pick(owner, file_picker::Purpose::OpenProcessStorageBaseline)?;
                    selection
                        .filter(|_| !scope.is_cancelled())
                        .map(|selection| SavedHistory::open(selection.path).map(Box::new))
                        .transpose()
                };
                history_message(HistoryAction::Selected(
                    ticket,
                    load().map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }

    pub(in crate::app) fn open_saved_process_storage_history(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_process_storage_history(OpenSource::Files(path, None), ctx);
    }

    pub(in crate::app) fn open_archived_process_storage_comparison(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_process_storage_history(OpenSource::Archive(path), ctx);
    }

    pub(in crate::app) fn compare_saved_process_storage_histories(
        &mut self,
        [before, after]: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_process_storage_history(OpenSource::Files(before, Some(after)), ctx);
        true
    }

    fn begin_process_storage_history(&mut self, source: OpenSource, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        let comparison = !matches!(source, OpenSource::Files(_, None));
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::ProcessStorageHistory(State::Loading(
            ticket.clone(),
            comparison,
        )));
        let rejected = Message::Health(Action::SavedProcessStorageLoaded(
            ticket.clone(),
            Err("Process storage history worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    source
                        .load()
                        .map(Box::new)
                        .map(Some)
                        .map_err(|error| format!("{error:#}"))
                };
                Message::Health(Action::SavedProcessStorageLoaded(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn saved_process_storage_history_loaded(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Box<Loaded>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        if let Ok(Some(loaded)) = &result {
            self.diagnostic_control
                .set_comparison(&ticket, loaded.after.is_some());
        }
        self.diagnostic_control.finish(&ticket, &result);
        let Some(saved::ViewState::ProcessStorageHistory(State::Loading(pending, comparison))) =
            &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(pending, &ticket) {
            return;
        }
        self.health.saved = match result {
            Ok(Some(loaded)) => {
                let kind = Kind::HealthProcessStorageHistory;
                if let Some(archive) = &loaded.archive {
                    self.remember_diagnostic(
                        Kind::HealthProcessStorageComparison,
                        [archive.clone()],
                        ctx,
                    );
                } else if let Some(before) = loaded.before.file() {
                    self.remember_diagnostic(kind, [before.to_path_buf()], ctx);
                    if let Some(after) = loaded.after.as_ref().and_then(SavedHistory::file) {
                        self.remember_diagnostic(kind, [after.to_path_buf()], ctx);
                        self.remember_diagnostic_comparison(
                            kind,
                            [vec![before.to_path_buf()], vec![after.to_path_buf()]],
                            ctx,
                        );
                    }
                }
                Some(saved::ViewState::ProcessStorageHistory(State::Ready(
                    Visit::default(),
                    loaded,
                )))
            }
            Ok(None) => None,
            Err(error) => Some(saved::ViewState::ProcessStorageHistory(State::Failed(
                error,
                *comparison,
            ))),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;

    #[test]
    fn toolbar_back_targets_only_the_current_recording_comparison() {
        let report = Arc::new(Report::new(
            ("host", "user", 22),
            (NonZeroU32::new(42).unwrap(), 7),
            chrono::Local::now().fixed_offset(),
            Status::Paused,
            [const { None }; HISTORY_SLOTS],
        ));
        let baseline = || SavedHistory {
            location: Location::File("before.json".into()),
            report: report.clone(),
        };
        let State::Recording(recording) = State::recording(Arc::new(()), report.clone()) else {
            unreachable!()
        };
        let mut state = State::Compared {
            visit: Visit::default(),
            baseline: Box::new(baseline()),
            recording,
        };
        let previous = state.comparison_visit().unwrap().clone();
        state.renew_log_visit();
        let current = state.comparison_visit().unwrap().clone();
        let saved = saved::ViewState::ProcessStorageHistory(state);
        assert!(matches!(
            saved.back_message(None),
            Message::Health(Action::ProcessStorageHistory(HistoryAction::Back(ticket)))
                if Arc::ptr_eq(&ticket, &current) && !Arc::ptr_eq(&ticket, &previous)
        ));

        let standalone = saved::ViewState::ProcessStorageHistory(State::Ready(
            Visit::default(),
            Box::new(Loaded {
                before: baseline(),
                after: Some(baseline()),
                archive: None,
            }),
        ));
        assert!(matches!(
            standalone.back_message(None),
            Message::Diagnostics(diagnostics::Action::Open)
        ));
    }

    #[test]
    fn storage_watch_exports_its_own_report_and_retires_controls_after_the_journal() {
        let report = Arc::new(Report::new(
            ("host", "user", 22),
            (NonZeroU32::new(42).unwrap(), 7),
            chrono::Local::now().fixed_offset(),
            Status::Paused,
            [const { None }; HISTORY_SLOTS],
        ));
        let visit = Arc::new(());
        let mut watch = State::Watch {
            visit: visit.clone(),
            source: Connection {
                pane: 2,
                generation: 3,
            },
            report: report.clone(),
            slots: 2,
            service: None,
        };
        let timed = State::recording(Arc::new(()), report.clone());
        assert!(
            timed
                .watch_for_save(timed.inspection_visit().unwrap())
                .is_none()
        );
        assert!(
            watch
                .watch_for_save(timed.inspection_visit().unwrap())
                .is_none()
        );
        assert!(Arc::ptr_eq(&watch.watch_for_save(&visit).unwrap(), &report));
        assert!(matches!(
            watch.analysis(&visit),
            Some((AnalysisTask::ProcessStorage, _))
        ));
        assert!(watch.analysis(timed.inspection_visit().unwrap()).is_none());
        watch.renew_log_visit();
        assert!(watch.watch_for_save(&visit).is_none());
        assert!(watch.analysis(&visit).is_none());
        let current = watch.inspection_visit().unwrap();
        assert!(Arc::ptr_eq(
            &watch.watch_for_save(current).unwrap(),
            &report
        ));
    }
}
