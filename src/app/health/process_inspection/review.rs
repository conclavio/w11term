use super::*;
use std::path::PathBuf;
use w11term::diagnostic_history::Kind as DiagnosticKind;

mod compare;

const TITLE: &str = "Saved SSH process memory";

pub enum Action {
    Loaded(Arc<()>, Result<Option<Box<Loaded>>, String>),
    Expand(Arc<()>, MemorySection, bool),
    Compare(Arc<()>, compare::Action),
    SaveComparison(Arc<()>),
}

pub enum Loaded {
    Single {
        path: PathBuf,
        report: MemoryReport,
        expanded: [bool; 3],
    },
    Pair(Box<compare::Pair>),
}

enum Source {
    Single(PathBuf),
    Pair(compare::Source),
}

impl Source {
    fn open(self) -> anyhow::Result<Loaded> {
        match self {
            Self::Single(path) => MemoryReport::open(&path).map(|report| Loaded::Single {
                path,
                report,
                expanded: [false; 3],
            }),
            Self::Pair(paths) => compare::Pair::open(paths).map(Box::new).map(Loaded::Pair),
        }
    }
}

fn dispatch(action: Action) -> Message {
    Message::Health(super::super::Action::SavedProcessMemory(action))
}

pub(in crate::app::health) enum State {
    Loading { ticket: Arc<()>, comparison: bool },
    Ready { visit: Arc<()>, loaded: Box<Loaded> },
    Failed { error: String, comparison: bool },
}

impl State {
    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading { ticket, .. } => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(in crate::app::health) fn title(&self) -> &'static str {
        let comparison = match self {
            Self::Loading { comparison, .. } | Self::Failed { comparison, .. } => *comparison,
            Self::Ready { loaded, .. } => matches!(loaded.as_ref(), Loaded::Pair(_)),
        };
        if comparison { compare::TITLE } else { TITLE }
    }

    pub(in crate::app::health) fn view(
        &self,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let mut actions = None;
        let body = match self {
            Self::Loading { .. } => caption("Opening saved SSH process memory…").into(),
            Self::Failed { error, .. } => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready { visit, loaded } => match loaded.as_ref() {
                Loaded::Single {
                    path,
                    report,
                    expanded,
                } => {
                    let mut rows = metadata(&path.to_string_lossy(), report);
                    rows.extend(memory_rows(&report.memory, *expanded, |section| {
                        let visit = visit.clone();
                        ctx.callback(move |expanded| {
                            dispatch(Action::Expand(visit.clone(), section, expanded))
                        })
                    }));
                    StackPanel::new().spacing(7.0).keyed_children(rows)
                }
                Loaded::Pair(pair) => {
                    actions = Some(pair.actions(visit, export_idle, ctx));
                    pair.view(visit, ctx)
                }
            },
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        self.title(),
                        "Close saved SSH process memory",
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

fn metadata(source: &str, report: &MemoryReport) -> Vec<KeyedView> {
    let (host, user, port) = report.endpoint();
    let endpoint = diagnostics::ssh_endpoint(user, host, port);
    let (pid, start) = report.identity();
    let mut rows = vec![
        KeyedView::new("endpoint", caption(&diagnostics::safe_text(&endpoint))),
        KeyedView::new("path", caption(&diagnostics::safe_text(source))),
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
    rows
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_process_memory(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_process_memory(Source::Single(path), ctx);
    }

    pub(in crate::app) fn compare_saved_process_memory(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_process_memory(Source::Pair(compare::Source::Files(paths)), ctx);
        true
    }

    pub(in crate::app) fn open_archived_process_memory_comparison(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_process_memory(Source::Pair(compare::Source::Archive(path)), ctx);
    }

    fn begin_saved_process_memory(&mut self, source: Source, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::ProcessMemory(State::Loading {
            ticket: ticket.clone(),
            comparison: matches!(source, Source::Pair(_)),
        }));
        let rejected = dispatch(Action::Loaded(
            ticket.clone(),
            Err("SSH process memory report worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    source
                        .open()
                        .map(|loaded| Some(Box::new(loaded)))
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
        if let Action::Loaded(ticket, result) = action {
            self.process_memory_review_loaded(ticket, result, ctx);
            return;
        }
        if let Action::SaveComparison(visit) = action {
            self.save_process_memory_comparison(&visit, ctx);
            return;
        }
        let Some(saved::ViewState::ProcessMemory(State::Ready {
            visit: active,
            loaded,
        })) = &mut self.health.saved
        else {
            return;
        };
        match (action, loaded.as_mut()) {
            (Action::Expand(visit, section, value), Loaded::Single { expanded, .. })
                if Arc::ptr_eq(active, &visit) =>
            {
                expanded[section as usize] = value
            }
            (Action::Compare(visit, action), Loaded::Pair(pair)) if Arc::ptr_eq(active, &visit) => {
                if pair.update(action)
                    && let Some(sides) = pair.sides()
                {
                    self.remember_diagnostic_comparison(
                        DiagnosticKind::HealthProcessMemory,
                        sides,
                        ctx,
                    );
                }
            }
            _ => {}
        }
    }

    fn save_process_memory_comparison(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let Some(saved::ViewState::ProcessMemory(State::Ready {
            visit: active,
            loaded,
        })) = &self.health.saved
        else {
            return;
        };
        let Loaded::Pair(pair) = loaded.as_ref() else {
            return;
        };
        if !Arc::ptr_eq(active, visit) || self.export.pending.is_some() {
            return;
        }
        let archive = pair.archive().clone();
        self.begin_text_export(
            text_export::Subject::SshProcessMemoryComparison,
            move |file| archive.write(file),
            ctx,
        );
    }

    fn process_memory_review_loaded(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Box<Loaded>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        if let Ok(Some(loaded)) = &result {
            self.diagnostic_control
                .set_comparison(&ticket, matches!(loaded.as_ref(), Loaded::Pair(_)));
        }
        self.diagnostic_control.finish(&ticket, &result);
        let Some(saved::ViewState::ProcessMemory(State::Loading {
            ticket: pending,
            comparison,
        })) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(pending, &ticket) {
            return;
        }

        let comparison = *comparison;
        let kind = DiagnosticKind::HealthProcessMemory;
        let state = match result {
            Ok(Some(loaded)) => {
                match loaded.as_ref() {
                    Loaded::Single { path, .. } => {
                        self.remember_diagnostic(kind, [path.clone()], ctx)
                    }
                    Loaded::Pair(pair) => match &pair.source {
                        compare::Source::Files(paths) => {
                            for path in paths {
                                self.remember_diagnostic(kind, [path.clone()], ctx);
                            }
                            self.remember_diagnostic_comparison(
                                kind,
                                paths.each_ref().map(|path| vec![path.clone()]),
                                ctx,
                            );
                        }
                        compare::Source::Archive(path) => self.remember_diagnostic(
                            DiagnosticKind::HealthProcessMemoryComparison,
                            [path.clone()],
                            ctx,
                        ),
                    },
                }
                State::Ready {
                    visit: ticket,
                    loaded,
                }
            }
            Ok(None) => State::Failed {
                error: "Opening saved SSH process memory was canceled.".into(),
                comparison,
            },
            Err(error) => State::Failed { error, comparison },
        };
        self.health.saved = Some(saved::ViewState::ProcessMemory(state));
    }
}
