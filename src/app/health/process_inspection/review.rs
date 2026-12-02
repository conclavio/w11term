use super::*;
use std::path::PathBuf;
use w11term::diagnostic_history::Kind as DiagnosticKind;

const TITLE: &str = "Saved SSH process memory";

pub enum Action {
    Loaded(Arc<()>, Result<Option<Box<Loaded>>, String>),
    Expand(Arc<()>, MemorySection, bool),
}

pub struct Loaded {
    path: PathBuf,
    report: MemoryReport,
}

fn dispatch(action: Action) -> Message {
    Message::Health(super::super::Action::SavedProcessMemory(action))
}

pub(in crate::app::health) enum State {
    Loading(Arc<()>),
    Ready {
        visit: Arc<()>,
        loaded: Box<Loaded>,
        expanded: [bool; 3],
    },
    Failed(String),
}

impl State {
    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket) => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(in crate::app::health) fn title(&self) -> &'static str {
        TITLE
    }

    pub(in crate::app::health) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let body = match self {
            Self::Loading(_) => caption("Opening saved SSH process memory…").into(),
            Self::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready {
                visit,
                loaded,
                expanded,
            } => {
                let report = &loaded.report;
                let (host, user, port) = report.endpoint();
                let endpoint = diagnostics::ssh_endpoint(user, host, port);
                let (pid, start) = report.identity();
                let mut rows = vec![
                    KeyedView::new("endpoint", caption(&diagnostics::safe_text(&endpoint))),
                    KeyedView::new(
                        "path",
                        caption(&diagnostics::safe_text(&loaded.path.to_string_lossy())),
                    ),
                    KeyedView::new(
                        "identity",
                        caption(&format!("PID {pid} · Start tick {start}")),
                    ),
                    sample_time(report.sampled_at),
                ];
                if report.stale {
                    rows.push(KeyedView::new(
                        "stale",
                        caption("Previous reading · Refresh failed before saving"),
                    ));
                }
                rows.extend(memory_rows(&report.memory, *expanded, |section| {
                    let visit = visit.clone();
                    ctx.callback(move |expanded| {
                        dispatch(Action::Expand(visit.clone(), section, expanded))
                    })
                }));
                StackPanel::new().spacing(7.0).keyed_children(rows)
            }
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        TITLE,
                        "Close saved SSH process memory",
                        ctx.callback(|_| Message::Health(super::super::Action::Close)),
                        None,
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
    pub(in crate::app) fn open_saved_process_memory(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::ProcessMemory(State::Loading(
            ticket.clone(),
        )));
        let rejected = dispatch(Action::Loaded(
            ticket.clone(),
            Err("SSH process memory report worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    MemoryReport::open(&path)
                        .map(|report| Some(Box::new(Loaded { path, report })))
                        .map_err(|error| format!("{error:#}"))
                };
                dispatch(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }

    pub(in crate::app::health) fn process_memory_review_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Loaded(ticket, result) => {
                self.diagnostic_control.finish(&ticket, &result);
                if !matches!(&self.health.saved, Some(saved::ViewState::ProcessMemory(State::Loading(pending))) if Arc::ptr_eq(pending, &ticket))
                {
                    return;
                }
                let state = match result {
                    Ok(Some(loaded)) => {
                        self.remember_diagnostic(
                            DiagnosticKind::HealthProcessMemory,
                            [loaded.path.clone()],
                            ctx,
                        );
                        State::Ready {
                            visit: ticket,
                            loaded,
                            expanded: [false; 3],
                        }
                    }
                    Ok(None) => {
                        State::Failed("Opening saved SSH process memory was canceled.".into())
                    }
                    Err(error) => State::Failed(error),
                };
                self.health.saved = Some(saved::ViewState::ProcessMemory(state));
            }
            Action::Expand(visit, section, value) => {
                if let Some(saved::ViewState::ProcessMemory(State::Ready {
                    visit: active,
                    expanded,
                    ..
                })) = &mut self.health.saved
                    && Arc::ptr_eq(active, &visit)
                {
                    expanded[section as usize] = value;
                }
            }
        }
    }
}
