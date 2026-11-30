use super::*;
use std::path::PathBuf;
use w11term::diagnostic_history::Kind;
use w11term::ssh::health::process_handles::saved::Endpoint;

const TITLE: &str = "Saved SSH process handles";
const COMPARISON_TITLE: &str = "Saved SSH process handle comparison";
const SWAP: &str = "Swap Before and After handle snapshots";
const SAVE: &str = "Save reopenable SSH process handle comparison…";

#[derive(Clone)]
pub enum Source {
    File(PathBuf),
    Pair([PathBuf; 2]),
}

pub(in crate::app::health) enum State {
    Loading(Arc<()>),
    Ready(Box<Review>),
    Failed(String),
}

pub(in crate::app::health) struct Review {
    pub(super) browser: Browser,
    source: Source,
    endpoint: Endpoint,
}

impl Review {
    fn actions(&self, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> Option<View> {
        if !matches!(self.source, Source::Pair(_)) {
            return None;
        }
        let visit = self.browser.visit.clone();
        let save = visit.clone();
        Some(
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .children((
                    saved::comparison_button(
                        SWAP,
                        "\u{e8ab}",
                        true,
                        ctx.callback(move |_| dispatch(Action::SwapSavedPair(visit.clone()))),
                    ),
                    saved::comparison_button(
                        SAVE,
                        "\u{e74e}",
                        export_idle,
                        ctx.callback(move |_| dispatch(Action::SaveSavedPair(save.clone()))),
                    ),
                )),
        )
    }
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

    pub(in crate::app::health) fn view(
        &self,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let mut actions = None;
        let body = match self {
            Self::Loading(_) => caption("Opening saved SSH process handles…").into(),
            Self::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready(review) => {
                actions = review.actions(export_idle, ctx);
                let browser = &review.browser;
                let mut rows = match &review.source {
                    Source::File(path) => vec![KeyedView::new(
                        "report-path",
                        caption(&diagnostics::safe_text(&path.to_string_lossy())),
                    )],
                    Source::Pair([before, after]) => [("Before", before), ("After", after)]
                        .into_iter()
                        .map(|(label, path)| {
                            KeyedView::new(
                                label,
                                caption(&format!(
                                    "{label} · {}",
                                    diagnostics::safe_text(&path.to_string_lossy())
                                )),
                            )
                        })
                        .collect(),
                };
                let Endpoint { host, user, port } = &review.endpoint;
                let endpoint = diagnostics::ssh_endpoint(user, host, *port);
                rows.push(KeyedView::new(
                    "endpoint",
                    caption(&diagnostics::safe_text(&endpoint)),
                ));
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
                rows.extend(browser.view(false, false, ctx));
                StackPanel::new().spacing(7.0).keyed_children(rows)
            }
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        self.title(),
                        "Close saved SSH process handles",
                        ctx.callback(|_| Message::Health(super::super::Action::Close)),
                        actions,
                        None,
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
        self.begin_saved_health_handles(Source::File(path), ctx);
    }

    pub(in crate::app) fn compare_saved_health_handles(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_health_handles(Source::Pair(paths), ctx);
        true
    }

    fn begin_saved_health_handles(&mut self, source: Source, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::Handles(State::Loading(ticket.clone())));
        let rejected = dispatch(Action::SavedLoaded(
            ticket.clone(),
            source.clone(),
            Err("SSH process handle report worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let report = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    match &source {
                        Source::File(path) => Report::open(path),
                        Source::Pair(paths) => {
                            Report::compare(paths.each_ref().map(PathBuf::as_path))
                        }
                    }
                    .map(|report| Some(Box::new(report)))
                    .map_err(|error| format!("{error:#}"))
                };
                dispatch(Action::SavedLoaded(ticket, source, report))
            },
            rejected,
        );
    }

    pub(super) fn saved_process_handles_loaded(
        &mut self,
        ticket: Arc<()>,
        source: Source,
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
                match &source {
                    Source::File(path) => {
                        self.remember_diagnostic(Kind::HealthProcessHandles, [path.clone()], ctx)
                    }
                    Source::Pair(paths) => {
                        for path in paths {
                            self.remember_diagnostic(
                                Kind::HealthProcessHandles,
                                [path.clone()],
                                ctx,
                            );
                        }
                        self.remember_diagnostic_comparison(
                            Kind::HealthProcessHandles,
                            paths.clone().map(|path| vec![path]),
                            ctx,
                        );
                    }
                }
                let Report {
                    endpoint,
                    pid,
                    start_time_ticks,
                    current,
                    baseline,
                } = *report;
                State::Ready(Box::new(Review {
                    source,
                    endpoint,
                    browser: Browser {
                        visit: ticket,
                        live: None,
                        identity: (pid, start_time_ticks),
                        pending: None,
                        result: Some(Arc::new(current)),
                        baseline: baseline.map(Arc::new),
                        changes_only: false,
                        error: None,
                        reveal: reveal::State::default(),
                        watch: watch::State::default(),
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

    pub(super) fn swap_saved_handle_pair(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        if let Some(saved::ViewState::Handles(State::Ready(review))) = &mut self.health.saved
            && Arc::ptr_eq(&review.browser.visit, visit)
            && let Source::Pair(paths) = &mut review.source
        {
            paths.swap(0, 1);
            let browser = &mut review.browser;
            std::mem::swap(&mut browser.result, &mut browser.baseline);
            browser.page = 0;
            let sides = paths.clone().map(|path| vec![path]);
            self.remember_diagnostic_comparison(Kind::HealthProcessHandles, sides, ctx);
        }
    }

    pub(super) fn save_saved_handle_pair(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        if let Some(saved::ViewState::Handles(State::Ready(review))) = &self.health.saved
            && Arc::ptr_eq(&review.browser.visit, visit)
            && matches!(review.source, Source::Pair(_))
            && let Some(current) = &review.browser.result
            && let Some(baseline) = &review.browser.baseline
        {
            self.save_process_handle_report(
                review.endpoint.clone(),
                review.browser.identity,
                current.clone(),
                Some(baseline.clone()),
                ctx,
            );
        }
    }
}
