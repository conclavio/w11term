use super::*;
use std::path::{Path, PathBuf};
use w11term::{
    diagnostic_history::Kind,
    ssh::health::{
        HISTORY_SLOTS,
        process_io::{
            StorageDirection,
            history::{Observation, Report, Status},
        },
    },
};

mod comparison;

const TITLE: &str = "Saved process storage I/O history";
const COMPARISON_TITLE: &str = "Process storage I/O history comparison";
const RECORDING_TITLE: &str = "Process storage I/O recording";
const BASELINE: &str = "Compare with saved process storage history…";

pub struct SavedHistory {
    path: PathBuf,
    report: Report,
}

impl SavedHistory {
    fn open(path: PathBuf) -> anyhow::Result<Self> {
        let report = Report::open(&path)?;
        Ok(Self { path, report })
    }
}

pub struct Loaded {
    before: SavedHistory,
    after: Option<SavedHistory>,
}

pub enum BaselineAction {
    Choose(Arc<()>),
    Selected(Arc<()>, Result<Option<Box<SavedHistory>>, String>),
    Back(Arc<()>),
}

#[derive(Clone)]
pub(super) struct RecordingView {
    visit: Arc<()>,
    report: Arc<Report>,
    picker: Option<Arc<()>>,
    error: Option<String>,
}

pub(super) enum State {
    Loading(Arc<()>, bool),
    Ready(Box<Loaded>),
    Failed(String, bool),
    Recording(RecordingView),
    Compared {
        visit: Arc<()>,
        baseline: Box<SavedHistory>,
        recording: RecordingView,
    },
}

impl State {
    pub(super) fn recording(visit: Arc<()>, report: Arc<Report>) -> Self {
        Self::Recording(RecordingView {
            visit,
            report,
            picker: None,
            error: None,
        })
    }

    pub(super) fn recording_visit(&self) -> Option<&Arc<()>> {
        match self {
            Self::Recording(recording) => Some(&recording.visit),
            _ => None,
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
            Self::Ready(loaded) => loaded.after.is_some(),
            Self::Compared { .. } => true,
            Self::Recording(..) => false,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Recording(..) => RECORDING_TITLE,
            _ if self.is_comparison() => COMPARISON_TITLE,
            _ => TITLE,
        }
    }

    pub(super) fn view(&self, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let comparison = self.is_comparison();
        let body = match self {
            Self::Loading(_, _) => caption("Opening saved process storage I/O data…").into(),
            Self::Failed(error, _) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready(loaded) => match &loaded.after {
                Some(after) => comparison::view(&loaded.before, &after.report, Some(&after.path)),
                None => report_view(Some(&loaded.before.path), &loaded.before.report, None),
            },
            Self::Recording(recording) => {
                let notice = if recording.picker.is_some() {
                    Some("Opening baseline process storage I/O history…")
                } else {
                    recording.error.as_deref()
                };
                report_view(None, &recording.report, notice)
            }
            Self::Compared {
                baseline,
                recording,
                ..
            } => comparison::view(baseline, &recording.report, None),
        };
        let (action, back, close) = match self {
            Self::Recording(recording) => {
                let visit = recording.visit.clone();
                let back = visit.clone();
                let can_act = export_idle && recording.picker.is_none();
                let actions = StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .children((
                        saved::comparison_button(
                            BASELINE,
                            "\u{e8ab}",
                            can_act,
                            ctx.callback(move |_| {
                                baseline_message(BaselineAction::Choose(visit.clone()))
                            }),
                        ),
                        recording_save(recording, can_act, ctx),
                    ));
                (
                    Some(actions),
                    Some((
                        "Return to SSH Health",
                        ctx.callback(move |_| {
                            recording::message(recording::Action::ReturnFromInspection(
                                back.clone(),
                            ))
                        }),
                    )),
                    "Close process storage I/O recording",
                )
            }
            Self::Compared {
                visit, recording, ..
            } => {
                let back = visit.clone();
                (
                    Some(recording_save(recording, export_idle, ctx)),
                    Some((
                        "Return to process storage recording",
                        ctx.callback(move |_| baseline_message(BaselineAction::Back(back.clone()))),
                    )),
                    "Close process storage I/O history comparison",
                )
            }
            _ if comparison => (None, None, "Close process storage I/O history comparison"),
            _ => (None, None, "Close saved process storage I/O history"),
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

fn baseline_message(action: BaselineAction) -> Message {
    Message::Health(Action::ProcessStorageBaseline(action))
}

fn metadata(path: Option<&Path>, report: &Report) -> Vec<KeyedView> {
    let (host, user, port) = report.endpoint();
    let (pid, start) = report.identity();
    let status = match (report.recording_seconds, report.status) {
        (Some(seconds), _) => format!("Completed {seconds}-second recording"),
        (None, Status::Running) => "Watching when saved".into(),
        (None, Status::Paused) => "Paused when saved".into(),
        (None, Status::Stopped) => "Stopped when saved".into(),
    };
    let mut rows = Vec::new();
    if let Some(path) = path {
        rows.push(KeyedView::new(
            "path",
            caption(&diagnostics::safe_text(&path.to_string_lossy())),
        ));
    }
    rows.extend([
        KeyedView::new(
            "endpoint",
            caption(&diagnostics::ssh_endpoint(user, host, port)),
        ),
        KeyedView::new(
            "identity",
            caption(&format!("PID {pid} · Start time {start} ticks")),
        ),
        KeyedView::new("state", caption(&status)),
    ]);
    if let Ok(saved) = report.saved_at() {
        rows.push(KeyedView::new(
            "saved",
            caption(&format!("Saved · {}", local_time(saved))),
        ));
    }
    rows
}

fn report_view(path: Option<&Path>, report: &Report, notice: Option<&str>) -> View {
    let mut rows = metadata(path, report);
    if let Some(notice) = notice {
        rows.insert(0, KeyedView::new("baseline-status", caption(notice)));
    }
    rows.extend(charts(&report.buckets));
    rows.push(KeyedView::new(
        "intervals",
        caption("5-second buckets · oldest first"),
    ));
    rows.extend(report.buckets.iter().enumerate().map(|(index, point)| {
        KeyedView::new(
            format!("bucket-{index}"),
            detail(&bucket_age(index), &bucket_reading(point.as_ref())),
        )
    }));
    StackPanel::new().spacing(5.0).keyed_children(rows)
}

fn bucket_age(index: usize) -> String {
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
    pub(super) fn process_storage_baseline(
        &mut self,
        action: BaselineAction,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            BaselineAction::Choose(visit) => self.choose_process_storage_baseline(&visit, ctx),
            BaselineAction::Selected(ticket, result) => {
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
                            visit: ticket,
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
            BaselineAction::Back(ticket) => {
                if let Some(saved::ViewState::ProcessStorageHistory(state)) = &mut self.health.saved
                    && let State::Compared {
                        visit, recording, ..
                    } = state
                    && Arc::ptr_eq(visit, &ticket)
                {
                    *state = State::Recording(recording.clone());
                }
            }
        }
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
        let rejected = baseline_message(BaselineAction::Selected(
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
                baseline_message(BaselineAction::Selected(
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
        self.begin_process_storage_history(path, None, ctx);
    }

    pub(in crate::app) fn compare_saved_process_storage_histories(
        &mut self,
        [before, after]: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_process_storage_history(before, Some(after), ctx);
        true
    }

    fn begin_process_storage_history(
        &mut self,
        before: PathBuf,
        after: Option<PathBuf>,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        let comparison = after.is_some();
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
                    let read = || -> anyhow::Result<_> {
                        let before = SavedHistory::open(before).context(if comparison {
                            "Opening the Before storage history"
                        } else {
                            "Opening the process storage history"
                        })?;
                        let after = after
                            .map(SavedHistory::open)
                            .transpose()
                            .context("Opening the After storage history")?;
                        Ok(Some(Box::new(Loaded { before, after })))
                    };
                    read().map_err(|error| format!("{error:#}"))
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
                let before = &loaded.before.path;
                let kind = Kind::HealthProcessStorageHistory;
                self.remember_diagnostic(kind, [before.clone()], ctx);
                if let Some(after) = &loaded.after {
                    self.remember_diagnostic(kind, [after.path.clone()], ctx);
                    self.remember_diagnostic_comparison(
                        kind,
                        [vec![before.clone()], vec![after.path.clone()]],
                        ctx,
                    );
                }
                Some(saved::ViewState::ProcessStorageHistory(State::Ready(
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
