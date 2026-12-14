use super::*;
use w11term::ssh::health::ProcessDetails;

pub enum Action {
    Open(Arc<()>, u32, u64),
    Ranked(RankedTarget),
    Back(Arc<()>),
    Loaded(Arc<()>, Result<Box<ProcessDetails>, String>),
    Browse(Arc<()>),
}

pub(in crate::app::health) struct Inspection {
    visit: Arc<()>,
    source: Connection,
    pid: NonZeroU32,
    name: String,
    pub(super) from_overview: bool,
    state: State,
}

enum State {
    Loading { _cancel: oneshot::Sender<()> },
    Ready(Box<ProcessDetails>),
    Error(String),
}

fn dispatch(action: Action) -> Message {
    message(super::Action::Details(action))
}

impl Inspection {
    pub(in crate::app::health) fn back_action(&self) -> super::Action {
        super::Action::Details(Action::Back(self.visit.clone()))
    }

    pub(in crate::app::health) fn source(&self) -> Connection {
        self.source
    }

    pub(in crate::app::health) fn loading(&self) -> bool {
        matches!(self.state, State::Loading { .. })
    }

    pub(in crate::app::health) fn handle_identity(
        &self,
        owner: &Arc<()>,
    ) -> Option<(NonZeroU32, u64)> {
        match &self.state {
            State::Ready(details) if Arc::ptr_eq(&self.visit, owner) => {
                Some((self.pid, details.started))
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
        let title = if self.name.is_empty() {
            format!("PID {}", self.pid)
        } else {
            format!("{} · PID {}", self.name, self.pid)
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
                State::Error(error) => diagnostics::safe_text(error),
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
                    let name = row.name.clone();
                    self.inspect_health_process(source, pid, started, name, ctx);
                }
            }
            Action::Ranked(target) => {
                if let Some(row) = target.current(&self.health)
                    && let Some(pid) = NonZeroU32::new(row.pid)
                    && let Some(source) = self.health.connection
                {
                    self.inspect_health_process(source, pid, row.started, row.name.clone(), ctx);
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
                    && Arc::ptr_eq(&current.visit, &visit)
                {
                    current.state = match result {
                        Ok(details) => State::Ready(details),
                        Err(error) => State::Error(error),
                    };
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
                let source = current.source;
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
        source: Connection,
        pid: NonZeroU32,
        started: u64,
        name: String,
        ctx: &ComponentContext<Self>,
    ) {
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
        let from_overview = self.health.processes.is_none();
        self.health
            .processes
            .get_or_insert_with(Browser::default)
            .inspection = Some(Inspection {
            visit,
            source,
            pid,
            name,
            from_overview,
            state,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
