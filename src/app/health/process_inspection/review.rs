use super::*;
use std::path::PathBuf;
use w11term::diagnostic_history::Kind as DiagnosticKind;
use w11term::ssh::health::process_memory::history::{
    History, comparison::Comparison as HistoryComparison,
};

mod compare;
mod history;
mod history_comparison;
mod peak_logs;
mod recording_baseline;

const TITLE: &str = "Saved SSH process memory";

pub enum ComparisonExport {
    Archive,
    Markdown,
}

pub enum Action {
    Loaded(Arc<()>, Result<Option<Box<Loaded>>, String>),
    Expand(Arc<()>, MemorySection, bool),
    ReviewMemory(Arc<()>),
    ReviewComparison(Arc<()>, Arc<()>),
    ReviewRecording(Arc<()>, usize),
    ExpandGroups(Arc<()>, bool),
    SelectSample(Arc<()>, usize),
    ToggleSamplePin(Arc<()>, usize, Option<usize>),
    CompareSamples(Arc<()>, [usize; 2]),
    Compare(Arc<()>, compare::Action),
    CompareHistories(Arc<()>, history_comparison::Action),
    RecordingBaseline(recording_baseline::Action),
    SaveComparison(Arc<()>, ComparisonExport),
    SaveHistoryBudget(Arc<()>),
}

pub enum Loaded {
    Single {
        path: PathBuf,
        report: MemoryReport,
        expanded: [bool; 3],
    },
    Pair(Box<compare::Pair>),
    History(history::Review),
    HistoryPair(Box<history_comparison::Pair>),
}

impl Loaded {
    fn return_recording(&self) -> Option<&recording_baseline::Recording> {
        match self {
            Self::Pair(pair) => match &pair.source {
                compare::Source::Samples(source) => Some(source),
                _ => None,
            },
            Self::HistoryPair(pair) => match &pair.source {
                history_comparison::Source::Recording { return_to, .. } => Some(return_to),
                _ => None,
            },
            _ => None,
        }
    }
}

enum Source {
    Single(PathBuf),
    Pair([PathBuf; 2]),
    Archive(PathBuf),
    History(PathBuf),
    HistoryPair([PathBuf; 2]),
    HistoryArchive(PathBuf),
}

impl Source {
    fn title(&self) -> &'static str {
        match self {
            Self::Single(_) => TITLE,
            Self::Pair(_) | Self::Archive(_) => compare::TITLE,
            Self::History(_) => history::TITLE,
            Self::HistoryPair(_) | Self::HistoryArchive(_) => history_comparison::TITLE,
        }
    }

    fn open(self) -> anyhow::Result<Loaded> {
        match self {
            Self::Single(path) => MemoryReport::open(&path).map(|report| Loaded::Single {
                path,
                report,
                expanded: [false; 3],
            }),
            Self::Pair(paths) => compare::Pair::open(paths).map(Box::new).map(Loaded::Pair),
            Self::Archive(path) => compare::Pair::open_archive(path)
                .map(Box::new)
                .map(Loaded::Pair),
            Self::History(path) => history::Review::open(path).map(Loaded::History),
            Self::HistoryPair(paths) => history_comparison::Pair::open(paths)
                .map(Box::new)
                .map(Loaded::HistoryPair),
            Self::HistoryArchive(path) => history_comparison::Pair::open_archive(path)
                .map(Box::new)
                .map(Loaded::HistoryPair),
        }
    }
}

fn dispatch(action: Action) -> Message {
    Message::Health(super::super::Action::SavedProcessMemory(action))
}

pub(in crate::app::health) enum State {
    Loading {
        ticket: Arc<()>,
        title: &'static str,
    },
    Ready {
        visit: Arc<()>,
        loaded: Box<Loaded>,
    },
    Failed {
        error: String,
        title: &'static str,
    },
}

impl State {
    pub(in crate::app::health) fn recording(visit: Arc<()>, history: Arc<History>) -> Self {
        Self::Ready {
            visit,
            loaded: Box::new(Loaded::History(history::Review::new(history, None))),
        }
    }

    pub(in crate::app::health) fn recording_visit(&self) -> Option<&Arc<()>> {
        self.recording_review().map(|(visit, _)| visit)
    }

    pub(in crate::app::health) fn comparison_back(&self) -> Option<Message> {
        let Self::Ready { visit, loaded } = self else {
            return None;
        };
        loaded.return_recording()?;
        Some(recording_baseline::message(
            recording_baseline::Action::Back(visit.clone()),
        ))
    }

    pub(in crate::app::health) fn recording_for_save(
        &self,
        expected: &Arc<()>,
    ) -> Option<Arc<History>> {
        let (visit, review) = self.recording_review()?;
        (Arc::ptr_eq(visit, expected) && review.baseline.idle()).then(|| review.history.clone())
    }

    fn recording_review(&self) -> Option<(&Arc<()>, &history::Review)> {
        let Self::Ready { visit, loaded } = self else {
            return None;
        };
        if let Loaded::History(history) = loaded.as_ref()
            && history.path.is_none()
        {
            return Some((visit, history));
        }
        None
    }

    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading { ticket, .. } => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(in crate::app::health) fn title(&self) -> &'static str {
        match self {
            Self::Loading { title, .. } | Self::Failed { title, .. } => title,
            Self::Ready { loaded, .. } => match loaded.as_ref() {
                Loaded::Single { .. } => TITLE,
                Loaded::Pair(_) => compare::TITLE,
                Loaded::History(history) => history.title(),
                Loaded::HistoryPair(_) => history_comparison::TITLE,
            },
        }
    }

    pub(in crate::app::health) fn view(
        &self,
        export_idle: bool,
        can_review: bool,
        session: Option<&Session>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let mut actions = None;
        let mut back = self.recording_review().map(|(visit, history)| {
            let choose = visit.clone();
            let save = visit.clone();
            let enabled = export_idle && history.baseline.idle();
            actions = Some(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .children((
                        saved::comparison_button(
                            recording_baseline::CHOOSE,
                            "\u{e8ab}",
                            enabled,
                            ctx.callback(move |_| {
                                recording_baseline::message(recording_baseline::Action::Choose(
                                    choose.clone(),
                                ))
                            }),
                        ),
                        saved::comparison_button(
                            recording::MEMORY_SAVE,
                            "\u{e74e}",
                            enabled,
                            ctx.callback(move |_| {
                                recording::message(recording::Action::SaveInspection(save.clone()))
                            }),
                        ),
                    )),
            );
            let visit = visit.clone();
            (
                "Return to SSH Health",
                ctx.callback(move |_| {
                    recording::message(recording::Action::ReturnFromInspection(visit.clone()))
                }),
            )
        });
        let close = if back.is_some() {
            "Close process memory recording"
        } else {
            "Close saved SSH process memory"
        };
        if let Self::Ready { visit, loaded } = self
            && loaded.return_recording().is_some()
        {
            let label = match loaded.as_ref() {
                Loaded::Pair(_) => "Back to memory samples",
                _ => "Return to process memory recording",
            };
            let visit = visit.clone();
            back = Some((
                label,
                ctx.callback(move |_| {
                    recording_baseline::message(recording_baseline::Action::Back(visit.clone()))
                }),
            ));
        }
        let body = match self {
            Self::Loading { .. } => caption("Opening saved SSH process memory…").into(),
            Self::Failed { error, .. } => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready { visit, loaded } => match loaded.as_ref() {
                Loaded::Single {
                    path,
                    report,
                    expanded,
                } => {
                    let target = visit.clone();
                    actions = Some(review_memory_button(
                        export_idle && can_review,
                        ctx.callback(move |_| dispatch(Action::ReviewMemory(target.clone()))),
                    ));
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
                    pair.view(visit, export_idle && can_review, ctx)
                }
                Loaded::History(history) => {
                    let index = history.selected;
                    let journal = session
                        .and_then(|session| self.sample_journal(session, index))
                        .and_then(|(visit, targets)| {
                            saved_logs::journal_button(
                                saved_logs::JournalMenu::MemorySample(index),
                                visit,
                                targets,
                                export_idle,
                                ctx,
                            )
                        });
                    history.view(visit, export_idle, can_review, journal, ctx)
                }
                Loaded::HistoryPair(pair) => {
                    actions = Some(pair.actions(visit, export_idle, ctx));
                    pair.view(visit, export_idle, ctx)
                }
            },
        };
        let body = if let Some(journal) = session
            .and_then(|session| self.journal_peaks(session))
            .and_then(|(visit, peaks)| {
                saved_logs::journal_button(
                    saved_logs::JournalMenu::Summary(self.journal_menu()),
                    visit,
                    peaks,
                    export_idle,
                    ctx,
                )
            }) {
            StackPanel::new().spacing(6.0).children((journal, body))
        } else {
            body
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        self.title(),
                        close,
                        ctx.callback(|_| Message::Health(super::super::Action::Close)),
                        actions,
                        back,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

fn identity_rows(source: &str, report: &MemoryReport) -> Vec<KeyedView> {
    let (host, user, port) = report.endpoint();
    let endpoint = diagnostics::ssh_endpoint(user, host, port);
    let (pid, start) = report.identity();
    vec![
        KeyedView::new("endpoint", caption(&diagnostics::safe_text(&endpoint))),
        KeyedView::new("path", caption(&diagnostics::safe_text(source))),
        KeyedView::new(
            "identity",
            caption(&format!("PID {pid} · Start tick {start}")),
        ),
    ]
}

fn metadata(source: &str, report: &MemoryReport) -> Vec<KeyedView> {
    let mut rows = identity_rows(source, report);
    rows.push(sample_time(report.sampled_at));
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

    pub(in crate::app) fn open_saved_process_memory_history(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_process_memory(Source::History(path), ctx);
    }

    pub(in crate::app) fn compare_saved_process_memory(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_process_memory(Source::Pair(paths), ctx);
        true
    }

    pub(in crate::app) fn compare_process_memory_histories(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_process_memory(Source::HistoryPair(paths), ctx);
        true
    }

    pub(in crate::app) fn open_archived_process_memory_history_comparison(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_process_memory(Source::HistoryArchive(path), ctx);
    }

    pub(in crate::app) fn open_archived_process_memory_comparison(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_process_memory(Source::Archive(path), ctx);
    }

    fn begin_saved_process_memory(&mut self, source: Source, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::ProcessMemory(State::Loading {
            ticket: ticket.clone(),
            title: source.title(),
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

    pub(in crate::app) fn reviewed_memory_history(
        &self,
        expected: &Arc<()>,
    ) -> Option<(&History, usize)> {
        let saved::ViewState::ProcessMemory(State::Ready { visit, loaded }) =
            self.health.saved.as_ref()?
        else {
            return None;
        };
        let Loaded::History(review) = loaded.as_ref() else {
            return None;
        };
        (self.health.open && Arc::ptr_eq(visit, expected) && review.baseline.idle())
            .then_some((review.history.as_ref(), review.selected))
    }

    pub(in crate::app) fn select_reviewed_memory(&mut self, expected: &Arc<()>, index: usize) {
        if self
            .reviewed_memory_history(expected)
            .and_then(|(history, _)| history.buckets().get(index))
            .is_some_and(Option::is_some)
            && let Some(saved::ViewState::ProcessMemory(State::Ready { loaded, .. })) =
                &mut self.health.saved
            && let Loaded::History(review) = loaded.as_mut()
        {
            review.select(index);
        }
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
        if let Action::SaveComparison(visit, format) = action {
            self.save_process_memory_comparison(&visit, format, ctx);
            return;
        }
        if let Action::SaveHistoryBudget(visit) = action {
            self.save_memory_history_budget(&visit, ctx);
            return;
        }
        if let Action::RecordingBaseline(action) = action {
            self.memory_recording_baseline_action(action, ctx);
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
            (Action::ReviewMemory(visit), Loaded::Single { report, .. })
                if self.health.open
                    && self.export.pending.is_none()
                    && Arc::ptr_eq(active, &visit) =>
            {
                let text = analysis::snapshot(&report.memory, report.stale);
                self.review_detached_text(AnalysisTask::ProcessMemory, text, ctx);
            }
            (Action::Expand(visit, section, value), Loaded::Single { expanded, .. })
                if Arc::ptr_eq(active, &visit) =>
            {
                expanded[section as usize] = value
            }
            (Action::Expand(visit, section, value), Loaded::History(history))
                if Arc::ptr_eq(active, &visit) =>
            {
                history.expanded[section as usize] = value;
            }
            (Action::ExpandGroups(visit, value), Loaded::History(history))
                if Arc::ptr_eq(active, &visit) =>
            {
                history.groups_expanded = value;
            }
            (Action::ReviewRecording(visit, index), Loaded::History(history))
                if self.health.open
                    && self.export.pending.is_none()
                    && Arc::ptr_eq(active, &visit) =>
            {
                if let Some(text) = history.analysis(index) {
                    self.review_memory_recording(&visit, index, text, ctx);
                }
            }
            (Action::SelectSample(visit, index), Loaded::History(history))
                if Arc::ptr_eq(active, &visit) =>
            {
                history.select(index);
            }
            (Action::ToggleSamplePin(visit, selected, pinned), Loaded::History(history))
                if self.health.open
                    && self.export.pending.is_none()
                    && Arc::ptr_eq(active, &visit) =>
            {
                history.toggle_pin(selected, pinned);
            }
            (Action::CompareSamples(visit, positions), Loaded::History(history))
                if self.health.open
                    && self.export.pending.is_none()
                    && Arc::ptr_eq(active, &visit)
                    && history.comparison_positions() == Some(positions) =>
            {
                if let Some(pair) = compare::Pair::samples(active, history, positions) {
                    *active = Arc::new(());
                    **loaded = Loaded::Pair(Box::new(pair));
                }
            }
            (Action::ReviewComparison(visit, revision), Loaded::Pair(pair))
                if self.health.open
                    && self.export.pending.is_none()
                    && Arc::ptr_eq(active, &visit) =>
            {
                if let Some(text) = pair.analysis(&revision) {
                    self.review_detached_text(AnalysisTask::ProcessMemoryComparison, text, ctx);
                }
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
            (Action::CompareHistories(visit, action), Loaded::HistoryPair(pair))
                if Arc::ptr_eq(active, &visit) =>
            {
                if pair.update(action)
                    && let Some(sides) = pair.sides()
                {
                    self.remember_diagnostic_comparison(
                        DiagnosticKind::HealthProcessMemoryHistory,
                        sides,
                        ctx,
                    );
                }
            }
            _ => {}
        }
    }

    fn save_process_memory_comparison(
        &mut self,
        visit: &Arc<()>,
        format: ComparisonExport,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::ProcessMemory(State::Ready {
            visit: active,
            loaded,
        })) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(active, visit) || self.export.pending.is_some() {
            return;
        }
        match (loaded.as_ref(), format) {
            (Loaded::Pair(pair), ComparisonExport::Archive) => {
                let archive = pair.archive().clone();
                self.begin_text_export(
                    text_export::Subject::SshProcessMemoryComparison,
                    move |file| archive.write(file),
                    ctx,
                );
            }
            (Loaded::HistoryPair(pair), format) => {
                let archive = pair.archive().clone();
                match format {
                    ComparisonExport::Archive => self.begin_text_export(
                        text_export::Subject::SshProcessMemoryHistoryComparison,
                        move |file| archive.write(file),
                        ctx,
                    ),
                    ComparisonExport::Markdown => self.begin_text_export(
                        text_export::Subject::SshProcessMemoryHistoryComparisonMarkdown,
                        move |file| HistoryComparison::from_archive(archive).write_markdown(file),
                        ctx,
                    ),
                }
            }
            _ => {}
        }
    }

    fn save_memory_history_budget(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let Some(saved::ViewState::ProcessMemory(State::Ready {
            visit: active,
            loaded,
        })) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(active, visit) || self.export.pending.is_some() {
            return;
        }
        let Loaded::HistoryPair(pair) = loaded.as_ref() else {
            return;
        };
        let Ok(Some(report)) = pair.budget_report() else {
            return;
        };
        let mut data = Vec::new();
        if let Err(error) = report.write(&mut data) {
            self.export.status = Some(format!(
                "Could not prepare the memory budget report. {error}"
            ));
            return;
        }
        self.begin_text_export(
            text_export::Subject::SshProcessMemoryHistoryBudget,
            move |file| std::io::Write::write_all(file, &data),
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
            self.diagnostic_control.set_comparison(
                &ticket,
                matches!(loaded.as_ref(), Loaded::Pair(_) | Loaded::HistoryPair(_)),
            );
        }
        self.diagnostic_control.finish(&ticket, &result);
        let Some(saved::ViewState::ProcessMemory(State::Loading {
            ticket: pending,
            title,
        })) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(pending, &ticket) {
            return;
        }

        let title = *title;
        let kind = DiagnosticKind::HealthProcessMemory;
        let state = match result {
            Ok(Some(loaded)) => {
                match loaded.as_ref() {
                    Loaded::Single { path, .. } => {
                        self.remember_diagnostic(kind, [path.clone()], ctx)
                    }
                    Loaded::History(history) => {
                        if let Some(path) = &history.path {
                            self.remember_diagnostic(
                                DiagnosticKind::HealthProcessMemoryHistory,
                                [path.clone()],
                                ctx,
                            );
                        }
                    }
                    Loaded::HistoryPair(pair) => match &pair.source {
                        history_comparison::Source::Files(paths) => {
                            let kind = DiagnosticKind::HealthProcessMemoryHistory;
                            for path in paths {
                                self.remember_diagnostic(kind, [path.clone()], ctx);
                            }
                            self.remember_diagnostic_comparison(
                                kind,
                                paths.each_ref().map(|path| vec![path.clone()]),
                                ctx,
                            );
                        }
                        history_comparison::Source::Archive(path) => self.remember_diagnostic(
                            DiagnosticKind::HealthProcessMemoryHistoryComparison,
                            [path.clone()],
                            ctx,
                        ),
                        history_comparison::Source::Recording { .. } => {}
                    },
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
                        compare::Source::Samples(_) => {}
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
                title,
            },
            Err(error) => State::Failed { error, title },
        };
        self.health.saved = Some(saved::ViewState::ProcessMemory(state));
    }
}
