use super::*;
use w11term::ssh::health::ProcessDetails;

pub enum Action {
    Open(Arc<()>, u32, u64),
    Back(Arc<()>),
    Loaded(Arc<()>, Result<Box<ProcessDetails>, String>),
    Browse(Arc<()>),
}

pub(in crate::app::health) struct Inspection {
    visit: Arc<()>,
    source: Connection,
    pid: NonZeroU32,
    name: String,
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
        can_browse: bool,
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
                    .content("Back to processes"),
            ),
            KeyedView::new(
                "process",
                TextBlock::new()
                    .text(title)
                    .text_wrapping(TextWrapping::Wrap),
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
        body.push(KeyedView::new(
            "handles",
            process_handles::button(self.visit.clone(), ctx),
        ));
        body.push(KeyedView::new(
            "memory",
            process_inspection::button(process_inspection::Kind::Memory, self.visit.clone(), ctx),
        ));
        body.push(KeyedView::new(
            "threads",
            process_inspection::button(process_inspection::Kind::Threads, self.visit.clone(), ctx),
        ));
        body.extend(ready_fields(
            details,
            Button::new()
                .is_enabled(can_browse)
                .on_click(ctx.callback(move |_| dispatch(Action::Browse(visit.clone()))))
                .content("Open working directory in Files"),
        ));
        body
    }
}

pub(in crate::app::health) fn ready_fields(
    details: &ProcessDetails,
    browse: View,
) -> Vec<KeyedView> {
    let mut body = vec![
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
    if details.files_directory().is_some() {
        body.push(KeyedView::new("browse", browse));
    } else if !details.cwd.is_empty() {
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
                self.inspect_health_process(&visit, pid, started, ctx)
            }
            Action::Back(visit) => {
                if let Some(browser) = &mut self.health.processes
                    && browser
                        .inspection
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(&current.visit, &visit))
                {
                    browser.inspection = None;
                    self.health.next_sample = None;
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
        visit: &Arc<()>,
        pid: u32,
        started: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((pid, source, row)) = self.selected_health_process(visit, pid, started) else {
            return;
        };
        let name = row.name.clone();
        let Some(session) = self.triage_session() else {
            return;
        };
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
            .as_mut()
            .expect("process browser is open")
            .inspection = Some(Inspection {
            visit,
            source,
            pid,
            name,
            state,
        });
    }
}
