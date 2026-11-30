use super::*;
use w11term::{
    diagnostic_history::Kind,
    ssh::health::{
        HISTORY_SLOTS,
        process_io::history::{Observation, Report, Status},
    },
};

pub(super) const TITLE: &str = "Saved process storage I/O history";

pub(super) enum State {
    Loading(Arc<()>),
    Ready(PathBuf, Box<Report>),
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
            Self::Loading(_) => caption("Opening saved process storage I/O history…").into(),
            Self::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready(path, report) => report_view(path, report),
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        TITLE,
                        "Close saved process storage I/O history",
                        ctx.callback(|_| Message::Health(Action::Close)),
                        None,
                        None,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(10.0)
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

fn report_view(path: &std::path::Path, report: &Report) -> View {
    let (host, user, port) = report.endpoint();
    let (pid, start) = report.identity();
    let status = match report.status {
        Status::Running => "Watching when saved",
        Status::Paused => "Paused when saved",
        Status::Stopped => "Stopped when saved",
    };
    let mut rows = vec![
        KeyedView::new(
            "path",
            caption(&diagnostics::safe_text(&path.to_string_lossy())),
        ),
        KeyedView::new(
            "endpoint",
            caption(&diagnostics::ssh_endpoint(user, host, port)),
        ),
        KeyedView::new(
            "identity",
            caption(&format!("PID {pid} · Start time {start} ticks")),
        ),
        KeyedView::new("state", caption(status)),
    ];
    if let Ok(saved) = report.saved_at() {
        rows.push(KeyedView::new(
            "saved",
            caption(&format!("Saved · {}", local_time(saved))),
        ));
    }
    rows.extend(charts(&report.buckets));
    rows.push(KeyedView::new(
        "intervals",
        caption("5-second buckets · oldest first"),
    ));
    rows.extend(report.buckets.iter().enumerate().map(|(index, point)| {
        let seconds = (HISTORY_SLOTS - 1 - index) as u64 * POLL.as_secs();
        let age = format!("{seconds} s before latest bucket");
        let reading = point.as_ref().map_or_else(
            || "No measured interval".into(),
            |point| {
                let time = point
                    .sample_time()
                    .map_or_else(|_| "Unavailable".into(), local_time);
                format!("{time}\n{}", rate_summary(point))
            },
        );
        KeyedView::new(format!("bucket-{index}"), detail(&age, &reading))
    }));
    StackPanel::new().spacing(5.0).keyed_children(rows)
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

pub(super) fn charts(
    points: &[Option<Observation>; HISTORY_SLOTS],
) -> impl Iterator<Item = KeyedView> {
    let read = std::array::from_fn(|index| points[index].as_ref()?.read_bytes_per_second);
    let write = std::array::from_fn(|index| points[index].as_ref()?.write_bytes_per_second);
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
    .filter_map(move |(key, label, points)| {
        let plot = resource_history::chart(label, points, scale, 12.0, format_rate)?;
        Some(KeyedView::new(
            key,
            StackPanel::new()
                .spacing(2.0)
                .children((caption(label), plot)),
        ))
    })
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_process_storage_history(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::ProcessStorageHistory(State::Loading(
            ticket.clone(),
        )));
        let rejected = Message::Health(Action::SavedProcessStorageLoaded(
            ticket.clone(),
            path.clone(),
            Err("Process storage history worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    Report::open(&path)
                        .map(|report| Some(Box::new(report)))
                        .map_err(|error| format!("{error:#}"))
                };
                Message::Health(Action::SavedProcessStorageLoaded(ticket, path, result))
            },
            rejected,
        );
    }

    pub(super) fn saved_process_storage_history_loaded(
        &mut self,
        ticket: Arc<()>,
        path: PathBuf,
        result: Result<Option<Box<Report>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        self.diagnostic_control.finish(&ticket, &result);
        if !matches!(&self.health.saved,
            Some(saved::ViewState::ProcessStorageHistory(State::Loading(pending)))
                if Arc::ptr_eq(pending, &ticket))
        {
            return;
        }
        self.health.saved = match result {
            Ok(Some(report)) => {
                self.remember_diagnostic(Kind::HealthProcessStorageHistory, [path.clone()], ctx);
                Some(saved::ViewState::ProcessStorageHistory(State::Ready(
                    path, report,
                )))
            }
            Ok(None) => None,
            Err(error) => Some(saved::ViewState::ProcessStorageHistory(State::Failed(
                error,
            ))),
        };
    }
}
