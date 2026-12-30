use super::super::process_arguments::Listing as ArgumentListing;
use super::*;
use w11term::ssh::health::ProcessDetails;

mod children;
mod history;

// A detail can contain a command line of up to 16 KiB. Bound the return
// path even when a remote process list changes during the investigation.
const MAX_RELATED: usize = 32;

pub enum Action {
    Open(Arc<()>, u32, u64),
    Ranked(RankedTarget),
    Parent(Arc<()>, u32, u64),
    Children(Arc<()>, children::Edit),
    Back(Arc<()>, history::Destination),
    Forward(Arc<()>),
    Refresh(Arc<()>),
    Loaded(Arc<()>, Result<Box<ProcessDetails>, String>),
    Browse(Arc<()>),
}

pub(in crate::app::health) struct Inspection {
    visit: Arc<()>,
    target: ProcessTarget,
    pub(super) from_overview: bool,
    children: children::List,
    arguments: ArgumentListing,
    state: State,
}

// Retain the original identity even if the first read failed or the process
// has since dropped out of the live ranking.
#[derive(Clone)]
struct ProcessTarget {
    source: Connection,
    pid: NonZeroU32,
    started: u64,
    name: String,
}

enum State {
    Loading { _cancel: oneshot::Sender<()> },
    Ready(Box<ProcessDetails>),
    Error(String),
}

pub(in crate::app::health) struct SharedProcess {
    list: Browser,
    tool: Option<SharedProcessTool>,
}

impl Panel {
    pub(in crate::app::health) fn take_shared_process(&mut self) -> Option<Box<SharedProcess>> {
        let current = self.processes.as_ref()?.inspection()?;
        if self.connection != Some(current.source())
            || self.trace_draft.is_some()
            || self.saved.is_some()
            || self.log_inspection.is_some()
            || self.command_logs.is_some()
            || !matches!(&current.state, State::Ready(details) if details.started == current.target.started)
        {
            return None;
        }
        // Leave a list in place while a new shell's transport is unknown.
        // Only carry children of this exact PID, start time and detail visit.
        let tool = self.take_shared_process_tool();
        Some(Box::new(SharedProcess {
            list: std::mem::take(self.processes.as_mut()?),
            tool,
        }))
    }

    pub(in crate::app::health) fn restore_shared_process(
        &mut self,
        mut process: SharedProcess,
        source: Connection,
    ) {
        let Some(current) = &mut process.list.inspection else {
            return;
        };
        process.list.visit = Arc::new(());
        if let Some(target) = &mut process.list.ranking_origin {
            target.source = flame_graph::Connection {
                pane: source.pane,
                generation: source.generation,
            };
        }
        for child in process
            .list
            .inspection_path
            .iter_mut()
            .chain(&mut process.list.inspection_forward)
        {
            child.target.source = source;
        }
        current.target.source = source;
        current.visit = Arc::new(());
        let owner = current.visit.clone();
        self.processes = Some(process.list);
        self.restore_shared_process_tool(process.tool, source, owner);
    }
}

fn dispatch(action: Action) -> Message {
    message(super::Action::Details(action))
}

pub(super) struct TriageReturn {
    report: std::sync::Weak<w11term::ssh::TriageReport>,
    health: Option<Connection>,
}

impl Browser {
    fn triage_origin(&self, panel: &triage::Panel) -> Option<&TriageReturn> {
        let report = panel.report_source()?;
        self.triage_return
            .as_ref()
            .filter(|origin| origin.report.ptr_eq(&Arc::downgrade(report)))
    }
}

impl Inspection {
    pub(in crate::app::health) fn back_action(&self) -> super::Action {
        super::Action::Details(Action::Back(
            self.visit.clone(),
            history::Destination::Previous,
        ))
    }

    pub(in crate::app::health) fn source(&self) -> Connection {
        self.target.source
    }

    pub(in crate::app::health) fn has_search_field(&self) -> bool {
        matches!(&self.state, State::Ready(details) if super::super::process_arguments::has_filter(details))
    }

    pub(in crate::app::health) fn loading(&self) -> bool {
        matches!(self.state, State::Loading { .. })
    }

    pub(in crate::app::health) fn refresh_button(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = self.visit.clone();
        let label = "Refresh process details";
        title_tools::button(label)
            .grid_column(2)
            .is_enabled(!self.loading())
            .on_click(ctx.callback(move |_| dispatch(Action::Refresh(visit.clone()))))
            .content(
                FontIcon::new()
                    .glyph("\u{e72c}")
                    .tooltip_with(title_tools::below(label)),
            )
    }

    fn finish(&mut self, visit: &Arc<()>, result: Result<Box<ProcessDetails>, String>) {
        if self.loading() && Arc::ptr_eq(&self.visit, visit) {
            self.state = match result {
                Ok(details) => State::Ready(details),
                Err(error) => State::Error(error),
            };
        }
    }

    pub(in crate::app::health) fn check_subject(&self) -> Option<CheckSubject> {
        let (pid, started) = self.handle_identity(&self.visit)?;
        Some(CheckSubject::Process(pid, started))
    }

    pub(in crate::app::health) fn handle_identity(
        &self,
        owner: &Arc<()>,
    ) -> Option<(NonZeroU32, u64)> {
        match &self.state {
            State::Ready(details) if Arc::ptr_eq(&self.visit, owner) => {
                Some((self.target.pid, details.started))
            }
            _ => None,
        }
    }

    pub(in crate::app::health) fn view(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let title = if self.target.name.is_empty() {
            format!("PID {}", self.target.pid)
        } else {
            format!("{} · PID {}", self.target.name, self.target.pid)
        };
        let mut body = vec![
            KeyedView::new("back", history::back_row(self, app, ctx)),
            KeyedView::new(
                "process",
                process_tools::heading(title, &self.visit, app, ctx),
            ),
        ];
        let State::Ready(details) = &self.state else {
            let status = match &self.state {
                State::Loading { .. } => "Reading process details…".into(),
                State::Error(error) => format!(
                    "{} · Refresh to retry this process",
                    w11term::diagnostic_text::approval_text_preview(error, 240),
                ),
                State::Ready(_) => unreachable!(),
            };
            body.push(KeyedView::new("status", caption(&status)));
            return body;
        };
        let visit = self.visit.clone();
        let parent = app.health.inspected_parent(&self.visit).map(|row| {
            let (pid, started) = (row.pid, row.started);
            let visit = self.visit.clone();
            KeyedView::new(
                "Parent PID",
                StackPanel::new().children((
                    caption("Parent PID"),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(format!("Inspect parent PID {pid}"))
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .on_click(ctx.callback(move |_| {
                            dispatch(Action::Parent(visit.clone(), pid, started))
                        }))
                        .content(format!("{pid} · {} →", row.name)),
                )),
            )
        });
        body.extend(children::view(&app.health, self, ctx));
        body.extend(ready_fields(
            details,
            &self.visit,
            &self.arguments,
            parent,
            (
                app.can_reveal_health_path(self.source()),
                ctx.callback(move |_| dispatch(Action::Browse(visit.clone()))),
            ),
            app,
            ctx,
        ));
        body
    }
}

pub(in crate::app::health) fn ready_fields(
    details: &ProcessDetails,
    owner: &Arc<()>,
    arguments: &ArgumentListing,
    parent: Option<KeyedView>,
    (can_browse, browse): (bool, windows_reactor::Callback<()>),
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
) -> Vec<KeyedView> {
    let directory_available = details.files_directory().is_some();
    let directory = directory_available.then_some((can_browse, browse));
    let mut body = vec![
        KeyedView::new(
            "process-tools",
            process_tools::toolbar(owner, directory, app, ctx),
        ),
        parent.unwrap_or_else(|| field("Parent PID", details.parent_pid.to_string())),
        field(
            "Real UID",
            details
                .uid
                .map_or_else(|| "Unavailable".into(), |uid| uid.to_string()),
        ),
        match details.files_executable() {
            Some(path) => {
                super::super::process_executable::field(app, owner, path, can_browse, ctx)
            }
            None => field("Executable", path_display(&details.executable)),
        },
        field("Working directory", path_display(&details.cwd)),
    ];
    if !directory_available && !details.cwd.is_empty() {
        body.push(KeyedView::new(
            "directory-status",
            caption("This path is unavailable in SSH Files"),
        ));
    }
    if details.arguments_truncated {
        body.push(KeyedView::new(
            "arguments-limit",
            caption(
                "Command line exceeds 16 KiB. Showing complete arguments from the captured prefix.",
            ),
        ));
    }
    body.extend(super::super::process_arguments::rows(
        details, owner, arguments, app, ctx,
    ));
    body
}

fn field(label: &'static str, value: String) -> KeyedView {
    KeyedView::new(
        label,
        StackPanel::new().spacing(2.0).children((
            caption(label),
            TextBlock::new()
                .text(value)
                .is_text_selection_enabled(true)
                .text_wrapping(TextWrapping::Wrap),
        )),
    )
}

fn path_display(value: &[u8]) -> String {
    if value.is_empty() {
        "Unavailable".into()
    } else {
        display_bytes(value)
    }
}

fn display_bytes(value: &[u8]) -> String {
    match std::str::from_utf8(value) {
        Ok(path) => diagnostics::safe_text(path),
        Err(_) => value.escape_ascii().to_string(),
    }
}

// Resolve both ends in the same live sample. A stored PPID alone could
// identify a different process after exit, reuse or reparenting.
fn sampled_parent<'a>(
    rows: &'a [Row],
    child: &ProcessTarget,
    parent: u32,
    path: &[Inspection],
) -> Option<&'a Row> {
    if parent == 0
        || parent == child.pid.get()
        || path.len() >= MAX_RELATED
        || path.iter().any(|entry| entry.target.pid.get() == parent)
    {
        return None;
    }
    let row = rows.iter().find(|row| row.pid == child.pid.get())?;
    if row.started != child.started || row.parent_pid != Some(parent) {
        return None;
    }
    rows.iter().find(|row| {
        row.pid == parent
            && row.started <= child.started
            && row.parent_pid != Some(child.pid.get())
            && row.parent_pid != Some(parent)
    })
}

impl Panel {
    fn inspected_parent(&self, visit: &Arc<()>) -> Option<&Row> {
        let current = self.active_details(visit)?;
        let State::Ready(details) = &current.state else {
            return None;
        };
        sampled_parent(
            &self.reading.as_ref()?.rankings.as_ref()?.process_rows,
            &current.target,
            details.parent_pid,
            &self.processes.as_ref()?.inspection_path,
        )
    }

    fn active_details(&self, visit: &Arc<()>) -> Option<&Inspection> {
        let current = self.processes.as_ref()?.inspection()?;
        (self.open
            && self.connection == Some(current.source())
            && self.saved.is_none()
            && self.inventory.is_none()
            && self.handles.is_none()
            && self.process_inspection.is_none()
            && self.log_inspection.is_none()
            && self.trace_draft.is_none()
            && !current.loading()
            && Arc::ptr_eq(&current.visit, visit))
        .then_some(current)
    }

    pub(in crate::app::health) fn process_directory(&self, visit: &Arc<()>) -> Option<&str> {
        let State::Ready(details) = &self.active_details(visit)?.state else {
            return None;
        };
        details.files_directory()
    }

    pub(in crate::app::health) fn process_arguments(
        &mut self,
        visit: &Arc<()>,
    ) -> Option<(&ProcessDetails, &mut ArgumentListing)> {
        self.active_details(visit)?;
        let current = self.processes.as_mut()?.inspection.as_mut()?;
        let State::Ready(details) = &current.state else {
            return None;
        };
        Some((details, &mut current.arguments))
    }

    fn process_refresh(&self, visit: &Arc<()>) -> Option<(ProcessTarget, bool)> {
        let current = self.active_details(visit)?;
        Some((current.target.clone(), current.from_overview))
    }
}

enum Open {
    List,
    Triage,
    Ranked(RankedTarget),
    Refresh(bool),
    Related,
}

impl TerminalApp {
    pub(in crate::app) fn inspect_triage_process(
        &mut self,
        source: flame_graph::Connection,
        pid: NonZeroU32,
        started: u64,
        name: String,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(report) = self.triage.report_source() else {
            return;
        };
        let owner = Arc::downgrade(report);
        let connection = Connection {
            pane: source.pane,
            generation: source.generation,
        };
        // A report opened from Health already owns the live overview. Borrow
        // it for the inspection and put it back behind the same report on Back.
        let from_health = self.active_health_capture() == Some(Capture::Triage);
        if from_health {
            self.resume_after_capture(ctx);
        } else {
            self.start_live_health(ctx);
            self.select_health_connection(connection, ctx);
        }
        if self.health.connection != Some(connection) {
            self.close_health();
            self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
            return;
        }
        self.inspect_health_process(
            ProcessTarget {
                source: connection,
                pid,
                started,
                name,
            },
            Open::Triage,
            ctx,
        );
        // Keep the link with this process path, never with a later list or
        // an unrelated report loaded into the same diagnostics drawer.
        if let Some(browser) = &mut self.health.processes {
            browser.triage_return = Some(TriageReturn {
                report: owner,
                health: from_health.then_some(connection),
            });
        }
    }

    pub(in crate::app::health) fn process_details_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open(visit, pid, started) => {
                if let Some((pid, source, row)) = self.selected_health_process(&visit, pid, started)
                {
                    let target = ProcessTarget {
                        source,
                        pid,
                        started,
                        name: row.name.clone(),
                    };
                    self.inspect_health_process(target, Open::List, ctx);
                }
            }
            Action::Ranked(target) => {
                if let Some(row) = target.current(&self.health)
                    && let Some(pid) = NonZeroU32::new(row.pid)
                    && let Some(source) = self.health.connection
                {
                    let process = ProcessTarget {
                        source,
                        pid,
                        started: row.started,
                        name: row.name.clone(),
                    };
                    self.inspect_health_process(process, Open::Ranked(target), ctx);
                }
            }
            Action::Children(visit, edit) => self.child_action(&visit, edit, ctx),
            Action::Parent(visit, pid, started) => {
                if let Some(row) = self.health.inspected_parent(&visit)
                    && row.pid == pid
                    && row.started == started
                    && let Some(pid) = NonZeroU32::new(pid)
                    && let Some(source) = self.health.connection
                {
                    let target = ProcessTarget {
                        source,
                        pid,
                        started,
                        name: row.name.clone(),
                    };
                    self.inspect_health_process(target, Open::Related, ctx);
                }
            }
            Action::Refresh(visit) => {
                if let Some((target, from_overview)) = self.health.process_refresh(&visit) {
                    self.inspect_health_process(target, Open::Refresh(from_overview), ctx);
                }
            }
            Action::Forward(visit) => {
                if self.health.active_details(&visit).is_some()
                    && let Some(browser) = &mut self.health.processes
                {
                    browser.go_forward(&visit);
                }
            }
            Action::Back(visit, destination) => {
                if let Some(browser) = &mut self.health.processes
                    && let Some(current) = browser.inspection.as_ref()
                    && Arc::ptr_eq(&current.visit, &visit)
                {
                    // A jump to the list discards the path. Remember the
                    // original row before truncating the related inspections.
                    let first = &browser.inspection_path.first().unwrap_or(current).target;
                    let origin = (first.pid.get(), first.started);
                    let from_overview = current.from_overview;
                    if !matches!(browser.back_in_history(destination), history::Back::Origin) {
                        return;
                    }
                    if let Some(origin) = browser.triage_origin(&self.triage) {
                        if origin
                            .health
                            .is_some_and(|source| Some(source) == self.health.connection)
                        {
                            self.health.processes = None;
                            self.preserve_health_for_capture(Capture::Triage);
                        } else {
                            self.close_health();
                        }
                        self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
                        return;
                    } else if from_overview {
                        self.health.process_return_row = browser
                            .ranking_origin
                            .map(|origin| process_tools::ReturnRow::ranking(origin, ctx));
                        self.health.processes = None;
                    } else {
                        browser.inspection = None;
                        self.health.process_return_row = browser.return_to_row(origin);
                    }
                    self.health.refresh_live_sample();
                }
            }
            Action::Loaded(visit, result) => {
                if let Some(current) = self
                    .health
                    .processes
                    .as_mut()
                    .and_then(|browser| browser.inspection.as_mut())
                {
                    current.finish(&visit, result);
                }
            }
            Action::Browse(visit) => {
                if let Some(source) = self.health.connection
                    && let Some(directory) = self.health.process_directory(&visit)
                    && self.can_reveal_health_path(source)
                {
                    let directory = directory.to_owned();
                    self.show_process_files(
                        source,
                        &visit,
                        process_tools::Row::Directory,
                        FileAction::Reveal(source.pane, source.generation, directory, None),
                        ctx,
                    );
                }
            }
        }
    }

    fn inspect_health_process(
        &mut self,
        process: ProcessTarget,
        open: Open,
        ctx: &ComponentContext<Self>,
    ) {
        let ProcessTarget {
            source,
            pid,
            started,
            ..
        } = process;
        let Some(session) = self.triage_session() else {
            return;
        };
        if session.pane_id != source.pane
            || session.health_connection_generation() != Some(source.generation)
        {
            return;
        }
        let target = session.health_target(source.generation);
        self.health.pending = None;
        let visit = Arc::new(());
        let state = match target {
            Ok(target) => {
                let (cancel, canceled) = oneshot::channel();
                let request = visit.clone();
                let rejected = dispatch(Action::Loaded(
                    visit.clone(),
                    Err("Process details worker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |_| {
                        dispatch(Action::Loaded(
                            request,
                            target
                                .process_details_blocking(pid, started, canceled)
                                .map(Box::new)
                                .map_err(|error| format!("{error:#}")),
                        ))
                    },
                    rejected,
                );
                State::Loading { _cancel: cancel }
            }
            Err(error) => State::Error(format!("{error:#}")),
        };
        let browser = self.health.processes.get_or_insert_with(Browser::default);
        let from_overview = match open {
            Open::Related => {
                let Some(prior) = browser.inspection.take() else {
                    return;
                };
                let from_overview = prior.from_overview;
                browser.inspection_path.push(prior);
                from_overview
            }
            Open::List | Open::Triage | Open::Ranked(_) => {
                browser.inspection_path.clear();
                browser.triage_return = None;
                browser.ranking_origin = if let Open::Ranked(origin) = open {
                    Some(origin)
                } else {
                    None
                };
                matches!(open, Open::Triage | Open::Ranked(_))
            }
            Open::Refresh(from_overview) => from_overview,
        };
        browser.cancel_wait();
        // A new lookup (including Refresh) starts a different branch.
        browser.inspection_forward.clear();
        browser.inspection = Some(Inspection {
            visit,
            target: process,
            from_overview,
            children: children::List::default(),
            arguments: ArgumentListing::default(),
            state,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn loading_details(from_overview: bool) -> Inspection {
        let (cancel, _) = oneshot::channel();
        Inspection {
            visit: Arc::new(()),
            target: ProcessTarget {
                source: Connection {
                    pane: 3,
                    generation: 5,
                },
                pid: NonZeroU32::new(42).unwrap(),
                started: 7,
                name: "worker".into(),
            },
            from_overview,
            children: children::List::default(),
            arguments: ArgumentListing::default(),
            state: State::Loading { _cancel: cancel },
        }
    }

    #[test]
    fn parent_links_require_a_current_child_and_a_compatible_parent() {
        let child = loading_details(false).target;
        let row = |pid, started, parent_pid| Row {
            pid,
            started,
            parent_pid,
            name: "worker".into(),
            folded: "worker".into(),
            cpu: None,
            resident: 0,
            storage: None,
            major_millifaults_per_second: None,
            state: None,
            threads: None,
            age_seconds: None,
        };
        let mut rows = [row(42, 7, Some(20)), row(20, 5, Some(1))];
        assert_eq!(sampled_parent(&rows, &child, 20, &[]).unwrap().started, 5);
        assert!(sampled_parent(&rows[0..1], &child, 20, &[]).is_none());
        assert!(sampled_parent(&rows[1..], &child, 20, &[]).is_none());
        assert!(sampled_parent(&rows, &child, 0, &[]).is_none());
        assert!(sampled_parent(&rows, &child, 42, &[]).is_none());
        let mut previous = loading_details(false);
        previous.target.pid = NonZeroU32::new(20).unwrap();
        assert!(sampled_parent(&rows, &child, 20, &[previous]).is_none());
        rows[0].started += 1;
        assert!(sampled_parent(&rows, &child, 20, &[]).is_none());
        rows[0] = row(42, 7, None);
        assert!(sampled_parent(&rows, &child, 20, &[]).is_none());
        rows[0] = row(42, 7, Some(1));
        assert!(sampled_parent(&rows, &child, 20, &[]).is_none());
        rows[0] = row(42, 7, Some(20));
        rows[1].started = 8;
        assert!(sampled_parent(&rows, &child, 20, &[]).is_none());
        rows[1] = row(20, 7, Some(42));
        assert!(sampled_parent(&rows, &child, 20, &[]).is_none());
        rows[1].parent_pid = None;
        assert!(sampled_parent(&rows, &child, 20, &[]).is_some());
        let full: Vec<_> = (0..MAX_RELATED).map(|_| loading_details(true)).collect();
        assert!(sampled_parent(&rows, &child, 20, &full).is_none());
    }

    #[test]
    fn detail_refresh_accepts_only_the_current_pending_read() {
        let mut current = loading_details(false);
        let old = Arc::new(());
        current.finish(&old, Err("superseded".into()));
        assert!(current.loading());
        let visit = current.visit.clone();
        current.finish(&visit, Err("process exited".into()));
        current.finish(&visit, Err("duplicate".into()));
        assert!(matches!(&current.state, State::Error(error) if error == "process exited"));
        assert!(current.handle_identity(&visit).is_none());
    }

    #[test]
    fn retry_after_a_failed_read_keeps_identity_and_back_destination_without_a_ranked_row() {
        for from_overview in [false, true] {
            let current = loading_details(from_overview);
            let visit = current.visit.clone();
            let source = current.source();
            let mut panel = Panel {
                open: true,
                connection: Some(source),
                processes: Some(Browser {
                    inspection: Some(current),
                    ..Browser::default()
                }),
                ..Panel::default()
            };
            assert!(panel.process_refresh(&visit).is_none());
            let current = panel
                .processes
                .as_mut()
                .unwrap()
                .inspection
                .as_mut()
                .unwrap();
            current.finish(&visit, Err("temporary failure".into()));
            let (target, back) = panel.process_refresh(&visit).unwrap();
            assert!(target.source == source);
            assert_eq!((target.pid.get(), target.started), (42, 7));
            assert_eq!(target.name, "worker");
            assert_eq!(back, from_overview);
            assert!(panel.process_refresh(&Arc::new(())).is_none());
            for connection in [
                None,
                Some(Connection { pane: 4, ..source }),
                Some(Connection {
                    generation: 6,
                    ..source
                }),
            ] {
                panel.connection = connection;
                assert!(panel.process_refresh(&visit).is_none());
            }
        }
    }

    #[test]
    fn ranking_return_requires_the_original_table_and_live_session() {
        let target = RankedTarget {
            source: flame_graph::Connection {
                pane: 2,
                generation: 4,
            },
            cpu: true,
            pid: 42,
            started: 7,
        };
        let mut panel = Panel {
            open: true,
            connection: Some(Connection {
                pane: 2,
                generation: 4,
            }),
            ..Default::default()
        };
        panel.expanded[Resource::Cpu as usize] = true;
        assert!(target.table_open(&panel));
        assert!(
            !RankedTarget {
                cpu: false,
                ..target
            }
            .table_open(&panel)
        );
        panel.processes = Some(Browser::default());
        assert!(!target.table_open(&panel));
        panel.processes = None;
        panel.connection = Some(Connection {
            pane: 2,
            generation: 5,
        });
        assert!(!target.table_open(&panel));
    }

    #[test]
    fn rank_targets_follow_the_process_not_the_row_or_recycled_pid() {
        let process = |pid, started| RankedProcess {
            pid,
            started,
            name: "worker".into(),
            amount: 120,
        };
        let mut rankings = Rankings {
            cpu: Some(Arc::from([process(1, 2), process(42, 7)])),
            memory: Arc::from([process(42, 8)]),
            cpu_partial: false,
            memory_partial: false,
            process_rows: Arc::default(),
            storage: None,
        };
        let target = RankedTarget {
            source: flame_graph::Connection {
                pane: 1,
                generation: 3,
            },
            cpu: true,
            pid: 42,
            started: 7,
        };
        assert!(target.in_ranking(&rankings).is_some());
        Arc::get_mut(rankings.cpu.as_mut().unwrap())
            .unwrap()
            .reverse();
        assert!(target.in_ranking(&rankings).is_some());
        assert!(
            RankedTarget {
                cpu: false,
                ..target
            }
            .in_ranking(&rankings)
            .is_none()
        );
        rankings.cpu = Some(Arc::from([process(42, 8)]));
        assert!(target.in_ranking(&rankings).is_none());
        rankings.cpu = None;
        assert!(target.in_ranking(&rankings).is_none());
    }
}
