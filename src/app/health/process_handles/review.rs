use super::*;
use w11term::diagnostic_history::Kind;

const TITLE: &str = "Saved SSH process handles";
const COMPARISON_TITLE: &str = "Saved SSH process handle comparison";

pub(in crate::app::health) enum State {
    Loading(Arc<()>),
    Ready(Box<Review>),
    Failed(String),
}

pub(in crate::app::health) struct Review {
    pub(super) browser: Browser,
    path: PathBuf,
    endpoint: String,
}

impl State {
    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket) => Some(ticket.clone()),
            Self::Ready(_) | Self::Failed(_) => None,
        }
    }

    pub(in crate::app::health) fn title(&self) -> &'static str {
        if matches!(self, Self::Ready(review) if review.browser.baseline.is_some()) {
            COMPARISON_TITLE
        } else {
            TITLE
        }
    }

    pub(in crate::app::health) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let body = match self {
            Self::Loading(_) => caption("Opening saved SSH process handles…").into(),
            Self::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready(review) => {
                let browser = &review.browser;
                let mut rows = vec![
                    KeyedView::new(
                        "report-path",
                        caption(&diagnostics::safe_text(&review.path.to_string_lossy())),
                    ),
                    KeyedView::new(
                        "endpoint",
                        caption(&diagnostics::safe_text(&review.endpoint)),
                    ),
                ];
                if let Some(current) = &browser.result {
                    rows.push(KeyedView::new(
                        "sample-time",
                        caption(&format!(
                            "Sampled · {}",
                            current
                                .observed_at
                                .with_timezone(&Local)
                                .format("%Y-%m-%d %H:%M:%S %:z"),
                        )),
                    ));
                }
                rows.extend(browser.view(false, ctx));
                StackPanel::new().spacing(7.0).keyed_children(rows)
            }
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new().margin(10.0).content(diagnostics::header(
                    self.title(),
                    "Close saved SSH process handles",
                    ctx.callback(|_| Message::Health(super::super::Action::Close)),
                    ctx,
                )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_health_handles(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::Handles(State::Loading(ticket.clone())));
        let rejected = dispatch(Action::SavedLoaded(
            ticket.clone(),
            path.clone(),
            Err("SSH process handle report worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let report = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    Report::open(&path)
                        .map(|report| Some(Box::new(report)))
                        .map_err(|error| format!("{error:#}"))
                };
                dispatch(Action::SavedLoaded(ticket, path, report))
            },
            rejected,
        );
    }

    pub(super) fn saved_process_handles_loaded(
        &mut self,
        ticket: Arc<()>,
        path: PathBuf,
        result: Result<Option<Box<Report>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        if let Ok(Some(report)) = &result {
            self.diagnostic_control
                .set_comparison(&ticket, report.baseline.is_some());
        }
        self.diagnostic_control.finish(&ticket, &result);
        if !matches!(&self.health.saved, Some(saved::ViewState::Handles(State::Loading(pending))) if Arc::ptr_eq(pending, &ticket))
        {
            return;
        }
        let state = match result {
            Ok(Some(report)) => {
                self.remember_diagnostic(Kind::HealthProcessHandles, [path.clone()], ctx);
                let Report {
                    endpoint,
                    pid,
                    start_time_ticks,
                    current,
                    baseline,
                } = *report;
                State::Ready(Box::new(Review {
                    path,
                    endpoint: diagnostics::ssh_endpoint(
                        &endpoint.user,
                        &endpoint.host,
                        endpoint.port,
                    ),
                    browser: Browser {
                        visit: ticket,
                        live: None,
                        identity: (pid, start_time_ticks),
                        pending: None,
                        result: Some(Arc::new(current)),
                        baseline: baseline.map(Arc::new),
                        changes_only: false,
                        error: None,
                        query: String::new(),
                        page: 0,
                    },
                }))
            }
            Ok(None) => State::Failed("Opening the saved SSH process handles was canceled".into()),
            Err(error) => State::Failed(error),
        };
        self.health.saved = Some(saved::ViewState::Handles(state));
    }
}
