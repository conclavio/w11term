use super::*;
use chrono::Local;
use std::num::NonZeroU32;
use w11term::ssh::health::process_handles::saved::{Report, Snapshot};
use w11term::ssh::health::process_handles::{DescriptorSample, HandleLocation};
use w11term::ssh::health::{HandleChange, HandleRow, ProcessHandle, ProcessHandles, SocketDetails};

mod export;
mod reveal;
pub(super) mod review;
mod trace;
mod usage;
mod watch;

const PAGE: usize = 20;
pub(super) const TITLE: &str = "Open files and handles";
pub(super) const REFRESH: &str = "Refresh open files and handles";

pub enum Action {
    Open(Arc<()>),
    Back(Arc<()>),
    Refresh(Arc<()>),
    Filter(Arc<()>, String),
    Page(Arc<()>, usize),
    Baseline(Arc<()>, bool),
    ChangesOnly(Arc<()>, bool),
    Save(Arc<()>, bool),
    Trace(Arc<()>, Arc<Snapshot>),
    PrepareCapture(Arc<()>, u32, SocketDetails),
    Forward(Arc<Snapshot>, u32),
    RevealPath(Arc<Snapshot>, u32, reveal::PathAction),
    PathRead(Arc<()>, Result<HandleLocation, String>),
    Loaded(Arc<()>, Result<ProcessHandles, String>),
    WatchCount(Arc<()>, bool),
    PauseAtLimit(Arc<()>, bool),
    CountSample(Arc<()>, Result<Option<DescriptorSample>, String>),
    SavedLoaded(Arc<()>, review::Source, Result<Option<Box<Report>>, String>),
    SwapSavedPair(Arc<()>),
    SaveSavedPair(Arc<()>),
}

pub(super) struct Browser {
    pub visit: Arc<()>,
    live: Option<LiveProcess>,
    identity: (NonZeroU32, u64),
    pending: Option<Pending>,
    result: Option<Arc<Snapshot>>,
    baseline: Option<Arc<Snapshot>>,
    changes_only: bool,
    error: Option<String>,
    reveal: reveal::State,
    watch: watch::State,
    query: String,
    page: usize,
}

struct LiveProcess {
    owner: Arc<()>,
    source: Connection,
}

struct Pending {
    ticket: Arc<()>,
    _cancel: oneshot::Sender<()>,
}

fn dispatch(action: Action) -> Message {
    Message::Health(super::Action::ProcessHandles(action))
}

// The existing SSH forward always dials literal IPv4 127.0.0.1 on the host.
// IPv6 ::1, other 127/8 addresses and wildcard listeners aren't exact matches.
fn forward_port(socket: SocketDetails) -> Option<std::num::NonZeroU16> {
    if socket.protocol != "TCP"
        || socket.state != Some("Listening")
        || socket.peer.is_some()
        || socket.local.ip().to_canonical() != std::net::Ipv4Addr::LOCALHOST
    {
        return None;
    }
    std::num::NonZeroU16::new(socket.local.port())
}

#[test]
fn only_a_tcp_listener_matching_the_exact_forward_destination_is_offered() {
    let listener = SocketDetails {
        local: "127.0.0.1:8443".parse().unwrap(),
        protocol: "TCP",
        state: Some("Listening"),
        peer: None,
    };
    assert_eq!(forward_port(listener).unwrap().get(), 8443);
    let with_address = |text: &str| SocketDetails {
        local: text.parse().unwrap(),
        ..listener
    };
    assert_eq!(
        forward_port(with_address("[::ffff:127.0.0.1]:8080"))
            .unwrap()
            .get(),
        8080
    );
    for address in [
        "127.0.0.1:0",
        "127.0.0.2:80",
        "0.0.0.0:80",
        "[::1]:80",
        "[::]:80",
        "10.0.0.1:80",
    ] {
        assert!(forward_port(with_address(address)).is_none(), "{address}");
    }
    assert!(
        forward_port(SocketDetails {
            protocol: "UDP",
            ..listener
        })
        .is_none()
    );
    assert!(
        forward_port(SocketDetails {
            state: Some("Established"),
            ..listener
        })
        .is_none()
    );
    assert!(
        forward_port(SocketDetails {
            peer: Some(listener.local),
            ..listener
        })
        .is_none()
    );
}

pub(super) fn button(visit: Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
    process_tools::button(
        TITLE,
        "\u{e8a5}",
        true,
        ctx.callback(move |_| dispatch(Action::Open(visit.clone()))),
    )
}

impl Browser {
    pub(super) fn prepare_for_sibling(mut self) -> Option<Self> {
        let snapshot = self.result.as_mut()?;
        self.pending = None;
        self.reveal = reveal::State::default();
        self.watch.cancel_pending();
        // RevealPath checks the snapshot pointer separately from the visit.
        *snapshot = Arc::new((**snapshot).clone());
        Some(self)
    }

    pub(super) fn rebind(&mut self, source: Connection, owner: Arc<()>) {
        self.visit = Arc::new(());
        self.live = Some(LiveProcess { owner, source });
    }

    fn snapshot_with_history(&self) -> Option<Arc<Snapshot>> {
        let snapshot = self.result.as_ref()?;
        let Some(history) = self.watch.history() else {
            return Some(snapshot.clone());
        };
        Some(Arc::new(Snapshot {
            descriptor_history: Some(history),
            ..(**snapshot).clone()
        }))
    }

    pub(super) fn matches_live(&self, panel: &Panel) -> bool {
        self.live.as_ref().is_some_and(|live| {
            panel.process_inspection_source() == Some(live.source)
                && panel.process_inspection_identity(&live.owner) == Some(self.identity)
        })
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some() || self.reveal.is_pending()
    }

    fn finish_load(&mut self, ticket: &Arc<()>, result: Result<ProcessHandles, String>) {
        if self
            .pending
            .take_if(|pending| Arc::ptr_eq(&pending.ticket, ticket))
            .is_none()
        {
            return;
        }
        match result {
            Ok(result)
                if self.watch.different_boot(result.boot_id.as_deref())
                    || self
                        .result
                        .iter()
                        .chain(&self.baseline)
                        .any(|snapshot| snapshot.handles.different_boot(&result)) =>
            {
                self.error =
                    Some("The host boot changed. Select a current process in SSH Health.".into());
            }
            Ok(result) => {
                self.result = Some(Arc::new(Snapshot {
                    observed_at: Local::now().fixed_offset(),
                    handles: Arc::new(result),
                    descriptor_history: None,
                }));
                self.error = None;
                self.reveal = reveal::State::default();
                self.set_page(self.page);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn has_descriptor_rows(&self) -> bool {
        self.result
            .iter()
            .chain(&self.baseline)
            .all(|snapshot| snapshot.has_descriptor_details())
    }

    fn rows<'a>(&'a self, result: &'a ProcessHandles) -> Vec<HandleRow<'a>> {
        if !self.has_descriptor_rows() {
            return Vec::new();
        }
        if let Some(baseline) = &self.baseline {
            result.compare_to(&baseline.handles)
        } else {
            result
                .entries
                .iter()
                .map(|handle| HandleRow {
                    before: None,
                    current: Some(handle),
                    change: HandleChange::Unchanged,
                })
                .collect()
        }
    }

    fn matches<'a>(&self, rows: Vec<HandleRow<'a>>) -> Vec<HandleRow<'a>> {
        let query = self.query.trim().to_lowercase();
        let number = query.parse::<u32>().ok();
        rows.into_iter()
            .filter(|row| {
                (!self.changes_only || row.change.observed())
                    && (query.is_empty()
                        || number == Some(row.displayed().number)
                        || matches_target(row.displayed(), &query)
                        || row
                            .previous_target()
                            .is_some_and(|handle| matches_target(handle, &query)))
            })
            .collect()
    }

    fn set_page(&mut self, page: usize) {
        let count = self.result.as_ref().map_or(0, |snapshot| {
            self.matches(self.rows(&snapshot.handles)).len()
        });
        self.page = page.min(count.saturating_sub(1) / PAGE);
    }

    fn list_action(&mut self, action: Action) {
        match action {
            Action::Filter(visit, query)
                if Arc::ptr_eq(&self.visit, &visit) && self.query != query =>
            {
                self.query = query;
                self.page = 0;
            }
            Action::Page(visit, page) if Arc::ptr_eq(&self.visit, &visit) => self.set_page(page),
            Action::ChangesOnly(visit, checked)
                if Arc::ptr_eq(&self.visit, &visit) && self.baseline.is_some() =>
            {
                self.changes_only = checked;
                self.page = 0;
            }
            _ => {}
        }
    }

    fn comparison_controls(
        &self,
        current: &Snapshot,
        rows: &[HandleRow<'_>],
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let button = |label, pin| {
            let visit = self.visit.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!self.pending())
                .on_click(ctx.callback(move |_| dispatch(Action::Baseline(visit.clone(), pin))))
                .content(label)
        };
        let Some(baseline) = &self.baseline else {
            return self.live.as_ref().map_or_else(Vec::new, |_| {
                vec![KeyedView::new("baseline", button("Set baseline", true))]
            });
        };
        let mut added = 0;
        let mut removed = 0;
        let mut changed = 0;
        let mut incomplete = 0;
        for row in rows {
            match row.change {
                HandleChange::Added => added += 1,
                HandleChange::Removed => removed += 1,
                HandleChange::TargetChanged => changed += 1,
                HandleChange::Incomplete => incomplete += 1,
                HandleChange::Unchanged => {}
            }
        }
        let visit = self.visit.clone();
        let mut controls = Vec::new();
        if self.live.is_some() {
            controls.push(KeyedView::new(
                "baseline",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        button("Replace baseline", true),
                        button("Clear baseline", false),
                    )),
            ));
        }
        controls.extend([
            KeyedView::new(
                "baseline-time",
                caption(&format!(
                    "Baseline · {}",
                    baseline
                        .observed_at
                        .with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M:%S %:z")
                )),
            ),
            KeyedView::new(
                "comparison-summary",
                caption(&format!(
                    "{added} added · {removed} removed · {changed} changed target"
                )),
            ),
        ]);
        if incomplete > 0 {
            controls.push(KeyedView::new(
                "comparison-incomplete",
                caption(&format!("Incomplete comparisons · {incomplete}")),
            ));
        }
        if baseline.boot_id().is_none() || current.boot_id().is_none() {
            controls.push(KeyedView::new(
                "boot-identity-unavailable",
                caption("Linux boot identity unavailable for one or both samples"),
            ));
        }
        if baseline.handles.limited {
            controls.push(KeyedView::new(
                "baseline-limit",
                caption(&format!(
                    "Baseline details · {} sampled",
                    baseline.handles.entries.len()
                )),
            ));
        }
        if baseline.handles.sockets_limited {
            controls.push(KeyedView::new(
                "baseline-socket-limit",
                caption("Baseline socket lookup reached the scan limit"),
            ));
        }
        controls.push(KeyedView::new(
            "changes-only",
            CheckBox::new()
                .is_checked(self.changes_only)
                .on_is_checked_changed(
                    ctx.callback(move |checked| {
                        dispatch(Action::ChangesOnly(visit.clone(), checked))
                    }),
                )
                .content("Changes only"),
        ));
        controls
    }

    pub fn view(
        &self,
        app: Option<&TerminalApp>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let can_prepare_capture = app.is_some_and(|app| app.packet_capture.pending.is_none());
        let can_reveal_path = app.is_some_and(|app| self.can_reveal_path(app));
        let visit = self.visit.clone();
        let filter = visit.clone();
        let mut body = Vec::new();
        if self.live.is_some() {
            body.push(KeyedView::new(
                "back",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(move |_| dispatch(Action::Back(visit.clone()))))
                    .content("Back to process details"),
            ));
        }
        let pid = caption(&format!("PID {}", self.identity.0));
        let identity = match app.and_then(|app| self.trace_button(app, ctx)) {
            Some(trace) => Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    pid.vertical_alignment(VerticalAlignment::Center),
                    Border::new().grid_column(1).content(trace),
                )),
            None => pid.into(),
        };
        body.push(KeyedView::new("pid", identity));
        if self.has_descriptor_rows() {
            body.push(KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter open files and handles")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by path, address, or descriptor")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| dispatch(Action::Filter(filter.clone(), text))),
                    ),
            ));
        }
        if self.pending.is_some() {
            body.push(KeyedView::new(
                "loading",
                caption("Reading open files and handles…"),
            ));
        }
        if let Some(status) = self.reveal.status() {
            body.push(KeyedView::new("reveal-status", caption(&status)));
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
        let Some(snapshot) = &self.result else {
            return body;
        };
        let result = &snapshot.handles;
        body.extend(usage::rows(result, self.baseline.as_deref()));
        if self.live.is_some() {
            body.extend(self.watch.view(&self.visit, ctx));
        } else {
            body.extend(watch::saved_rows(self.baseline.as_deref(), snapshot));
        }
        if !self.has_descriptor_rows() {
            let label = if self.baseline.is_some() {
                "Descriptor comparison unavailable for count-only samples"
            } else {
                "Descriptor details unavailable for this recording"
            };
            body.push(KeyedView::new("details-unavailable", caption(label)));
            return body;
        }
        let rows = self.rows(result);
        body.extend(self.comparison_controls(snapshot, &rows, ctx));
        let total = rows.len();
        let matches = self.matches(rows);
        let noun = if self.baseline.is_some() {
            "descriptor numbers"
        } else {
            "handles"
        };
        body.push(KeyedView::new(
            "count",
            caption(&format!("{} of {total} {noun}", matches.len())),
        ));
        if result.limited {
            body.push(KeyedView::new(
                "limit",
                caption(&format!(
                    "Current descriptor details · {} sampled",
                    result.entries.len()
                )),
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
                .map(|row| {
                    let handle = row.displayed();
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
                            self.live.is_some()
                                && row.current.is_some()
                                && result.capture_namespace.is_some()
                                && socket.packet_filter().is_some()
                        })
                        .map_or_else(View::empty, |socket| {
                            let number = handle.number;
                            let visit = self.visit.clone();
                            let prepare = Button::new()
                                .style(ButtonStyle::Subtle)
                                .horizontal_alignment(HorizontalAlignment::Left)
                                .automation_name(format!("Prepare packet capture for FD {number}"))
                                .is_enabled(can_prepare_capture && !self.pending())
                                .on_click(ctx.callback(move |_| {
                                    dispatch(Action::PrepareCapture(visit.clone(), number, socket))
                                }))
                                .content("Prepare packet capture");
                            if socket.peer.is_none() {
                                StackPanel::new().spacing(2.0).children((
                                    caption("All peers on this address and port"),
                                    prepare,
                                ))
                            } else {
                                prepare
                            }
                        });
                    let status = match row.change {
                        HandleChange::Unchanged => "",
                        HandleChange::Added => "Added",
                        HandleChange::Removed => "Removed",
                        HandleChange::TargetChanged => "Changed target",
                        HandleChange::Incomplete if row.current.is_none() => {
                            "Missing from limited current snapshot"
                        }
                        HandleChange::Incomplete if row.before.is_none() => {
                            "Missing from limited baseline"
                        }
                        HandleChange::Incomplete => "Target or endpoint unavailable in comparison",
                    };
                    let status = if status.is_empty() {
                        View::empty()
                    } else {
                        caption(&format!("FD {} · {status}", handle.number)).into()
                    };
                    let before = row.previous_target().map_or_else(View::empty, |previous| {
                        caption(&previous_description(previous))
                            .is_text_selection_enabled(true)
                            .into()
                    });
                    let shortcut = if self.live.is_some()
                        && result.capture_namespace.is_some()
                        && let Some(entry) = row.current
                        && let Some(port) = entry.socket.and_then(forward_port)
                    {
                        let number = entry.number;
                        let snapshot = snapshot.clone();
                        title_tools::button(&format!("Forward port for FD {number}"))
                            .grid_column(1)
                            .width(30.0)
                            .height(28.0)
                            .is_enabled(!self.pending() && self.error.is_none())
                            .on_click(ctx.callback(move |_| {
                                dispatch(Action::Forward(snapshot.clone(), number))
                            }))
                            .content(FontIcon::new().glyph("\u{e8ab}").tooltip_with(
                                title_tools::below(format!("Forward 127.0.0.1:{port} to Windows…")),
                            ))
                    } else {
                        self.path_actions(row.current, snapshot, can_reveal_path, ctx)
                    };
                    let header = Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((TextBlock::new().text(label), shortcut));
                    KeyedView::new(
                        format!("fd:{}", handle.number),
                        StackPanel::new().spacing(2.0).children((
                            header,
                            status,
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
                            before,
                            capture,
                        )),
                    )
                }),
        );
        body
    }
}

fn matches_target(handle: &ProcessHandle, query: &str) -> bool {
    kind(&handle.target).to_lowercase().contains(query)
        || handle.socket.is_some_and(|socket| {
            socket.protocol.to_ascii_lowercase().contains(query)
                || socket
                    .state
                    .is_some_and(|state| state.to_ascii_lowercase().contains(query))
                || socket_addresses(socket)
                    .to_ascii_lowercase()
                    .contains(query)
        })
        || display_target(&handle.target)
            .to_lowercase()
            .contains(query)
}

fn previous_description(handle: &ProcessHandle) -> String {
    let mut text = format!("Before · {}", display_target(&handle.target));
    if let Some(mount) = handle.mount_id {
        text.push_str(&format!(" · Mount ID {mount}"));
    }
    if let Some(inode) = handle.inode {
        text.push_str(&format!(" · Inode {inode}"));
    }
    if let Some(socket) = handle.socket {
        text.push_str(&format!(" · {}", socket_addresses(socket)));
    }
    text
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

enum HandleUpdate {
    Visible(Action),
    LimitReached(Connection, NonZeroU32, watch::LimitHit),
}

impl Panel {
    fn live_process_panel_visible(&self) -> bool {
        self.open
            && self.saved.is_none()
            && self.log_inspection.is_none()
            && self.trace_draft.is_none()
    }

    fn active_process_handles(&self) -> bool {
        self.live_process_panel_visible()
            && self
                .handles
                .as_ref()
                .is_some_and(|browser| browser.matches_live(self))
    }

    fn finish_process_handle_read(&mut self, action: Action) -> Option<HandleUpdate> {
        match action {
            Action::Loaded(ticket, result) => {
                if let Some(browser) = &mut self.handles {
                    browser.finish_load(&ticket, result);
                }
            }
            Action::CountSample(ticket, result) => {
                if let Some(browser) = &mut self.handles
                    && let Some(hit) = browser.watch.finish(&ticket, result)
                    && let Some(live) = &browser.live
                {
                    return Some(HandleUpdate::LimitReached(
                        live.source,
                        browser.identity.0,
                        hit,
                    ));
                }
            }
            Action::PathRead(ticket, _) if !self.active_process_handles() => {
                // Release the request even if another view now owns navigation.
                if let Some(browser) = &mut self.handles {
                    let _ = browser.reveal.finish(&ticket);
                }
            }
            // Files can cover a running descriptor watch. Finish the outstanding
            // reads above, but never handle UI actions while Health is hidden.
            action if self.open => return Some(HandleUpdate::Visible(action)),
            _ => {}
        }
        None
    }

    pub(super) fn process_inspection_identity(&self, owner: &Arc<()>) -> Option<(NonZeroU32, u64)> {
        if let Some(inventory) = &self.inventory {
            inventory.handle_identity(owner)
        } else {
            self.processes
                .as_ref()?
                .inspection()?
                .handle_identity(owner)
        }
    }

    pub(super) fn process_inspection_source(&self) -> Option<Connection> {
        self.command_logs
            .map(|context| context.source)
            .or(self.connection)
    }
}

impl TerminalApp {
    pub(super) fn process_handles_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let action = match self.health.finish_process_handle_read(action) {
            Some(HandleUpdate::Visible(action)) => action,
            Some(HandleUpdate::LimitReached(source, pid, hit)) => {
                // An outstanding count can finish while Files covers Health.
                if let Some(session) = self.history_log_session(source.pane, source.generation) {
                    session.events.record_descriptor_limit(
                        source.generation,
                        pid.get(),
                        hit.count,
                        hit.soft,
                    );
                }
                return;
            }
            None => return,
        };
        if let Action::SavedLoaded(ticket, path, result) = action {
            self.saved_process_handles_loaded(ticket, path, result, ctx);
            return;
        }
        if let Action::SwapSavedPair(visit) = action {
            self.swap_saved_handle_pair(&visit, ctx);
            return;
        }
        if let Action::SaveSavedPair(visit) = action {
            self.save_saved_handle_pair(&visit, ctx);
            return;
        }
        if let Some(saved) = &mut self.health.saved {
            if let saved::ViewState::Handles(review::State::Ready(view)) = saved {
                view.browser.list_action(action);
            }
            return;
        }
        if !self.health.live_process_panel_visible() {
            return;
        }
        if let Action::Open(owner) = action {
            if self.health.handles.is_none()
                && self.health.process_inspection.is_none()
                && let Some(identity) = self.health.process_inspection_identity(&owner)
                && let Some(source) = self.health.process_inspection_source()
            {
                self.health.handles = Some(Browser {
                    visit: Arc::new(()),
                    live: Some(LiveProcess { owner, source }),
                    identity,
                    pending: None,
                    result: None,
                    baseline: None,
                    changes_only: false,
                    error: None,
                    reveal: reveal::State::default(),
                    watch: watch::State::default(),
                    query: String::new(),
                    page: 0,
                });
                self.load_process_handles(ctx);
            }
            return;
        }
        if !self.health.active_process_handles() {
            return;
        }
        if let Action::Trace(visit, snapshot) = action {
            self.trace_handle_process(&visit, &snapshot);
            return;
        }
        if let Action::Save(visit, comparison) = action {
            self.save_process_handles(visit, comparison, ctx);
            return;
        }
        if let Action::RevealPath(snapshot, number, action) = action {
            self.reveal_process_handle(snapshot, number, action, ctx);
            return;
        }
        if let Action::PathRead(ticket, result) = action {
            self.process_handle_path_read(&ticket, result, ctx);
            return;
        }
        if let Action::Forward(snapshot, number) = action {
            if self.picker.is_none()
                && self.switcher.is_none()
                && self.can_open_window_dialog()
                && let Some(browser) = self.health.handles.as_ref()
                && !browser.pending()
                && browser.error.is_none()
                && let Some(live) = &browser.live
                && browser
                    .result
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &snapshot))
                && snapshot.handles.capture_namespace.is_some()
                && let Some(port) = snapshot
                    .handles
                    .entries
                    .iter()
                    .find(|entry| entry.number == number)
                    .and_then(|entry| entry.socket)
                    .and_then(forward_port)
            {
                self.prepare_health_forward(live.source.pane, live.source.generation, port, ctx);
            }
            return;
        }
        if let Action::PrepareCapture(visit, number, expected) = action {
            if let Some(browser) = self.health.handles.as_ref()
                && let Some(live) = &browser.live
                && Arc::ptr_eq(&browser.visit, &visit)
                && !browser.pending()
                && let Some(result) = &browser.result
                && let Some(namespace) = result.handles.capture_namespace
                && result
                    .handles
                    .entries
                    .iter()
                    .any(|entry| entry.number == number && entry.socket == Some(expected))
                && let Some(filter) = expected.packet_filter()
            {
                let Connection { pane, generation } = live.source;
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
            Action::PauseAtLimit(visit, checked) if Arc::ptr_eq(&browser.visit, &visit) => {
                browser.watch.arm(checked);
            }
            Action::WatchCount(visit, watch) if Arc::ptr_eq(&browser.visit, &visit) => {
                if watch {
                    if let Some(snapshot) = &browser.result {
                        browser.watch.start(snapshot.handles.boot_id.as_deref());
                    }
                } else {
                    browser.watch.pause();
                }
            }
            Action::Baseline(visit, true)
                if Arc::ptr_eq(&browser.visit, &visit) && !browser.pending() =>
            {
                browser.baseline = browser.snapshot_with_history();
                browser.page = 0;
            }
            Action::Baseline(visit, false)
                if Arc::ptr_eq(&browser.visit, &visit) && !browser.pending() =>
            {
                browser.baseline = None;
                browser.changes_only = false;
                browser.page = 0;
            }
            action => browser.list_action(action),
        }
    }

    fn load_process_handles(&mut self, ctx: &ComponentContext<Self>) {
        let Some(browser) = &self.health.handles else {
            return;
        };
        let (pid, started) = browser.identity;
        let Some(live) = &browser.live else { return };
        let source = live.source;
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
