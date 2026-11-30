use super::*;
use std::num::NonZeroU32;
use w11term::ssh::health::{ProcessHandle, ProcessHandles, SocketDetails};

const PAGE: usize = 20;
pub(super) const TITLE: &str = "Open files and handles";
pub(super) const REFRESH: &str = "Refresh open files and handles";

pub enum Action {
    Open(Arc<()>),
    Back(Arc<()>),
    Refresh(Arc<()>),
    Filter(Arc<()>, String),
    Page(Arc<()>, usize),
    PrepareCapture(Arc<()>, u32, SocketDetails),
    Loaded(Arc<()>, Result<ProcessHandles, String>),
}

pub(super) struct Browser {
    pub owner: Arc<()>,
    pub visit: Arc<()>,
    pub source: Connection,
    pub identity: (NonZeroU32, u64),
    pending: Option<Pending>,
    result: Option<ProcessHandles>,
    error: Option<String>,
    query: String,
    page: usize,
}

struct Pending {
    ticket: Arc<()>,
    _cancel: oneshot::Sender<()>,
}

fn dispatch(action: Action) -> Message {
    Message::Health(super::Action::ProcessHandles(action))
}

pub(super) fn button(visit: Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .on_click(ctx.callback(move |_| dispatch(Action::Open(visit.clone()))))
        .content(TITLE)
}

impl Browser {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    fn matches(&self) -> Vec<&ProcessHandle> {
        let query = self.query.trim().to_lowercase();
        let number = query.parse::<u32>().ok();
        self.result
            .iter()
            .flat_map(|result| &result.entries)
            .filter(|handle| {
                query.is_empty()
                    || number == Some(handle.number)
                    || kind(&handle.target).to_lowercase().contains(&query)
                    || handle.socket.is_some_and(|socket| {
                        socket.protocol.to_ascii_lowercase().contains(&query)
                            || socket
                                .state
                                .is_some_and(|state| state.to_ascii_lowercase().contains(&query))
                            || socket_addresses(socket)
                                .to_ascii_lowercase()
                                .contains(&query)
                    })
                    || display_target(&handle.target)
                        .to_lowercase()
                        .contains(&query)
            })
            .collect()
    }

    fn set_page(&mut self, page: usize) {
        self.page = page.min(self.matches().len().saturating_sub(1) / PAGE);
    }

    pub fn view(
        &self,
        can_prepare_capture: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let filter = visit.clone();
        let mut body = vec![
            KeyedView::new(
                "back",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(move |_| dispatch(Action::Back(visit.clone()))))
                    .content("Back to process details"),
            ),
            KeyedView::new("pid", caption(&format!("PID {}", self.identity.0))),
            KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter open files and handles")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by path, address, or descriptor")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| dispatch(Action::Filter(filter.clone(), text))),
                    ),
            ),
        ];
        if self.pending() {
            body.push(KeyedView::new(
                "loading",
                caption("Reading open files and handles…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = diagnostics::safe_text(error);
            let label = if self.result.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            body.push(KeyedView::new("error", caption(&label)));
        }
        let Some(result) = &self.result else {
            return body;
        };
        let matches = self.matches();
        body.push(KeyedView::new(
            "count",
            caption(&format!(
                "{} of {} handles",
                matches.len(),
                result.entries.len()
            )),
        ));
        if result.limited {
            body.push(KeyedView::new(
                "limit",
                caption("Snapshot capped at 256 handles"),
            ));
        }
        if result.sockets_limited {
            body.push(KeyedView::new(
                "socket-limit",
                caption("Socket lookup reached the scan limit"),
            ));
        }
        let pages = matches.len().div_ceil(PAGE);
        if pages > 1 {
            let button = |label, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| dispatch(Action::Page(visit.clone(), page))))
                    .content(label)
            };
            body.push(KeyedView::new(
                "pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Previous page", self.page > 0, self.page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        button("Next page", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        body.extend(
            matches
                .into_iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|handle| {
                    let target = display_target(&handle.target);
                    let label = match handle.socket {
                        Some(socket) => match socket.state {
                            Some(state) => {
                                format!("FD {} · {} · {state}", handle.number, socket.protocol)
                            }
                            None => format!("FD {} · {}", handle.number, socket.protocol),
                        },
                        None => format!("FD {} · {}", handle.number, kind(&handle.target)),
                    };
                    let metadata = [
                        handle.offset.map(|value| format!("Offset {value}")),
                        handle.flags.map(|value| format!("Flags 0{value:o}")),
                        handle.mount_id.map(|value| format!("Mount ID {value}")),
                        handle.inode.map(|value| format!("Inode {value}")),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                    let capture = handle
                        .socket
                        .filter(|socket| {
                            result.capture_namespace.is_some() && socket.packet_filter().is_some()
                        })
                        .map_or_else(View::empty, |socket| {
                            let number = handle.number;
                            let visit = self.visit.clone();
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .horizontal_alignment(HorizontalAlignment::Left)
                                .automation_name(format!("Prepare packet capture for FD {number}"))
                                .is_enabled(can_prepare_capture && !self.pending())
                                .on_click(ctx.callback(move |_| {
                                    dispatch(Action::PrepareCapture(visit.clone(), number, socket))
                                }))
                                .content("Prepare packet capture")
                        });
                    KeyedView::new(
                        format!("fd:{}", handle.number),
                        StackPanel::new().spacing(2.0).children((
                            TextBlock::new().text(label),
                            TextBlock::new()
                                .text(target)
                                .is_text_selection_enabled(true)
                                .text_wrapping(TextWrapping::Wrap),
                            handle.socket.map_or_else(View::empty, |socket| {
                                caption(&socket_addresses(socket))
                                    .is_text_selection_enabled(true)
                                    .into()
                            }),
                            if metadata.is_empty() {
                                View::empty()
                            } else {
                                caption(&metadata).into()
                            },
                            capture,
                        )),
                    )
                }),
        );
        body
    }
}

fn socket_addresses(socket: SocketDetails) -> String {
    match socket.peer {
        Some(peer) => format!("Local {} · Peer {peer}", socket.local),
        None => format!("Local {}", socket.local),
    }
}

fn kind(target: &[u8]) -> &'static str {
    match target {
        [] => "Unavailable",
        [b'/', ..] => "Path",
        _ if target.starts_with(b"socket:[") => "Socket",
        _ if target.starts_with(b"pipe:[") => "Pipe",
        _ if target.starts_with(b"anon_inode:") => "Kernel handle",
        _ => "Other",
    }
}

fn display_target(target: &[u8]) -> String {
    match std::str::from_utf8(target) {
        Ok("") => "Target unavailable".into(),
        Ok(text) if text.chars().any(char::is_control) => text.escape_debug().to_string(),
        Ok(text) => diagnostics::safe_text(text),
        Err(_) => target.escape_ascii().to_string(),
    }
}

impl Panel {
    pub(super) fn handle_identity(&self, owner: &Arc<()>) -> Option<(NonZeroU32, u64)> {
        if let Some(inventory) = &self.inventory {
            inventory.handle_identity(owner)
        } else {
            self.processes
                .as_ref()?
                .inspection()?
                .handle_identity(owner)
        }
    }

    pub(super) fn handles_source(&self) -> Option<Connection> {
        self.command_logs
            .map(|context| context.source)
            .or(self.connection)
    }
}

impl TerminalApp {
    pub(super) fn process_handles_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if let Action::Open(owner) = action {
            if self.health.handles.is_none()
                && let Some(identity) = self.health.handle_identity(&owner)
                && let Some(source) = self.health.handles_source()
            {
                self.health.handles = Some(Browser {
                    owner,
                    visit: Arc::new(()),
                    source,
                    identity,
                    pending: None,
                    result: None,
                    error: None,
                    query: String::new(),
                    page: 0,
                });
                self.load_process_handles(ctx);
            }
            return;
        }
        if let Action::PrepareCapture(visit, number, expected) = action {
            if let Some(browser) = self.health.handles.as_ref()
                && Arc::ptr_eq(&browser.visit, &visit)
                && !browser.pending()
                && let Some(result) = &browser.result
                && let Some(namespace) = result.capture_namespace
                && result
                    .entries
                    .iter()
                    .any(|entry| entry.number == number && entry.socket == Some(expected))
                && let Some(filter) = expected.packet_filter()
            {
                let Connection { pane, generation } = browser.source;
                self.open_health_socket_capture(
                    flame_graph::Connection { pane, generation },
                    filter,
                    namespace,
                );
            }
            return;
        }
        let Some(browser) = &mut self.health.handles else {
            return;
        };
        match action {
            Action::Back(visit) if Arc::ptr_eq(&browser.visit, &visit) => {
                self.health.handles = None
            }
            Action::Refresh(visit) if Arc::ptr_eq(&browser.visit, &visit) && !browser.pending() => {
                self.load_process_handles(ctx)
            }
            Action::Filter(visit, query)
                if Arc::ptr_eq(&browser.visit, &visit) && browser.query != query =>
            {
                browser.query = query;
                browser.page = 0;
            }
            Action::Page(visit, page) if Arc::ptr_eq(&browser.visit, &visit) => {
                browser.set_page(page)
            }
            Action::Loaded(ticket, result)
                if browser
                    .pending
                    .take_if(|pending| Arc::ptr_eq(&pending.ticket, &ticket))
                    .is_some() =>
            {
                match result {
                    Ok(result) => {
                        browser.result = Some(result);
                        browser.error = None;
                        browser.set_page(browser.page);
                    }
                    Err(error) => browser.error = Some(error),
                }
            }
            _ => {}
        }
    }

    fn load_process_handles(&mut self, ctx: &ComponentContext<Self>) {
        let Some(browser) = &self.health.handles else {
            return;
        };
        let (pid, started) = browser.identity;
        let source = browser.source;
        let target = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(source.generation));
        let browser = self.health.handles.as_mut().unwrap();
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                browser.error = Some(error.to_string());
                return;
            }
        };
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        browser.error = None;
        browser.pending = Some(Pending {
            ticket: ticket.clone(),
            _cancel: cancel,
        });
        let rejected = dispatch(Action::Loaded(
            ticket.clone(),
            Err("Process handles worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                dispatch(Action::Loaded(
                    ticket,
                    target
                        .process_handles_blocking(pid, started, canceled)
                        .map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }
}
