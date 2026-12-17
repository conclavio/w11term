use super::*;
use w11term::ssh::health::ProcessDetails;

pub enum Action {
    Open(Arc<()>, u32, u64),
    Ranked(RankedTarget),
    Back(Arc<()>),
    Refresh(Arc<()>),
    Loaded(Arc<()>, Result<Box<ProcessDetails>, String>),
    Browse(Arc<()>),
}

pub(in crate::app::health) struct Inspection {
    visit: Arc<()>,
    target: ProcessTarget,
    pub(super) from_overview: bool,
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
    inspector: Option<process_inspection::Browser>,
    handles: Option<process_handles::Browser>,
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
        let inspector = self
            .process_inspection
            .take()
            .filter(|view| view.matches_live(self))
            .and_then(process_inspection::Browser::prepare_for_sibling);
        let handles = self
            .handles
            .take()
            .filter(|view| view.matches_live(self))
            .and_then(process_handles::Browser::prepare_for_sibling);
        Some(Box::new(SharedProcess {
            list: std::mem::take(self.processes.as_mut()?),
            inspector,
            handles,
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
        current.target.source = source;
        current.visit = Arc::new(());
        if let Some(view) = &mut process.inspector {
            view.rebind(source, current.visit.clone());
        }
        if let Some(view) = &mut process.handles {
            view.rebind(source, current.visit.clone());
        }
        self.processes = Some(process.list);
        self.process_inspection = process.inspector;
        self.handles = process.handles;
    }
}

fn dispatch(action: Action) -> Message {
    message(super::Action::Details(action))
}

impl Inspection {
    pub(in crate::app::health) fn back_action(&self) -> super::Action {
        super::Action::Details(Action::Back(self.visit.clone()))
    }

    pub(in crate::app::health) fn source(&self) -> Connection {
        self.target.source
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
        let visit = self.visit.clone();
        let title = if self.target.name.is_empty() {
            format!("PID {}", self.target.pid)
        } else {
            format!("{} · PID {}", self.target.name, self.target.pid)
        };
        let mut body = vec![
            KeyedView::new(
                "back",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(move |_| dispatch(Action::Back(visit.clone()))))
                    .content(if self.from_overview {
                        "Back to Health"
                    } else {
                        "Back to processes"
                    }),
            ),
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
        body.extend(ready_fields(
            details,
            &self.visit,
            app.can_reveal_health_path(self.source()),
            ctx.callback(move |_| dispatch(Action::Browse(visit.clone()))),
            ctx,
        ));
        body
    }
}

pub(in crate::app::health) fn ready_fields(
    details: &ProcessDetails,
    owner: &Arc<()>,
    can_browse: bool,
    browse: windows_reactor::Callback<()>,
    ctx: &ViewContext<TerminalApp>,
) -> Vec<KeyedView> {
    let directory_available = details.files_directory().is_some();
    let directory = directory_available.then_some((can_browse, browse));
    let mut body = vec![
        KeyedView::new(
            "process-tools",
            process_tools::toolbar(owner, directory, ctx),
        ),
        field("Parent PID", details.parent_pid.to_string()),
        field(
            "Real UID",
            details
                .uid
                .map_or_else(|| "Unavailable".into(), |uid| uid.to_string()),
        ),
        field("Executable", path_display(&details.executable)),
        field("Working directory", path_display(&details.cwd)),
    ];
    if !directory_available && !details.cwd.is_empty() {
        body.push(KeyedView::new(
            "directory-status",
            caption("This path is unavailable in SSH Files"),
        ));
    }
    let arguments = match details.arguments.as_deref() {
        Some([]) => "No arguments reported".into(),
        Some(args) => {
            let arguments: Vec<_> = args.iter().map(|arg| display_bytes(arg)).collect();
            format!("{arguments:?}")
        }
        None => "Unavailable".into(),
    };
    if details.arguments_truncated {
        body.push(KeyedView::new(
            "arguments-limit",
            caption(
                "Command line exceeds 16 KiB. Showing complete arguments from the captured prefix.",
            ),
        ));
    }
    body.push(field("Command arguments", arguments));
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

impl Panel {
    fn process_refresh(&self, visit: &Arc<()>) -> Option<(ProcessTarget, bool)> {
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
        .then(|| (current.target.clone(), current.from_overview))
    }
}

impl TerminalApp {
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
                    self.inspect_health_process(target, false, ctx);
                }
            }
            Action::Ranked(target) => {
                if let Some(row) = target.current(&self.health)
                    && let Some(pid) = NonZeroU32::new(row.pid)
                    && let Some(source) = self.health.connection
                {
                    let target = ProcessTarget {
                        source,
                        pid,
                        started: row.started,
                        name: row.name.clone(),
                    };
                    self.inspect_health_process(target, true, ctx);
                }
            }
            Action::Refresh(visit) => {
                if let Some((target, from_overview)) = self.health.process_refresh(&visit) {
                    self.inspect_health_process(target, from_overview, ctx);
                }
            }
            Action::Back(visit) => {
                if let Some(browser) = &mut self.health.processes
                    && let Some(current) = browser.inspection.as_ref()
                    && Arc::ptr_eq(&current.visit, &visit)
                {
                    if current.from_overview {
                        self.health.processes = None;
                    } else {
                        browser.inspection = None;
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
                let Some(current) = self
                    .health
                    .processes
                    .as_ref()
                    .and_then(Browser::inspection)
                    .filter(|current| Arc::ptr_eq(&current.visit, &visit))
                else {
                    return;
                };
                let State::Ready(details) = &current.state else {
                    return;
                };
                let source = current.source();
                if let Some(directory) = details.files_directory()
                    && self.can_reveal_health_path(source)
                {
                    let directory = directory.to_owned();
                    self.close_health();
                    self.file_action(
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
        from_overview: bool,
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
        self.health
            .processes
            .get_or_insert_with(Browser::default)
            .inspection = Some(Inspection {
            visit,
            target: process,
            from_overview,
            state,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loading_details(from_overview: bool) -> Inspection {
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
            state: State::Loading { _cancel: cancel },
        }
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
