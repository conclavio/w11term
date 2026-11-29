use super::*;
use tokio::sync::oneshot;
use w11term::ssh::health::{Process, Processes, Snapshot};

mod disk;
mod inventory;
mod inventory_control;
mod width;

pub(super) const LABEL: &str = "SSH Health";
const POLL: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Connection {
    pane: u64,
    generation: u64,
}

enum Resource {
    Cpu,
    Memory,
    Disk,
}

pub enum Action {
    Open,
    Close,
    Poll,
    Refresh,
    Expanded(usize, bool),
    Sample(Arc<()>, Result<Box<Snapshot>, String>),
    Disk(disk::Action),
    Inventory(inventory::Action),
    Control(inventory_control::Action),
    Resize(u64, width::Action),
}

struct Pending {
    ticket: Arc<()>,
    _cancel: oneshot::Sender<()>,
    include_processes: bool,
}

struct Reading {
    snapshot: Snapshot,
    cpu: Option<u8>,
    cores: VirtualSource,
    mounts: VirtualSource,
    rankings: Option<Rankings>,
    timestamp: String,
}

struct Rankings {
    cpu: Option<Vec<(String, String)>>,
    memory: Vec<(String, String)>,
    cpu_partial: bool,
    memory_partial: bool,
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) open: bool,
    connection: Option<Connection>,
    endpoint: Option<String>,
    expanded: [bool; 3],
    timer: Option<crate::ui_timer::RetryTimer>,
    pending: Option<Pending>,
    next_sample: Option<Instant>,
    last_process_start: Option<Instant>,
    reading: Option<Reading>,
    error: Option<String>,
    disk: Option<disk::Navigation>,
    disk_revision: u64,
    inventory: Option<inventory::Browser>,
    inventory_control: inventory_control::Operations,
    resize: width::Resize,
}

impl Panel {
    pub(super) fn has_inventory_filter(&self) -> bool {
        self.connection.is_some()
            && self
                .inventory
                .as_ref()
                .is_some_and(inventory::Browser::has_search_field)
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.resize.close();
        self.timer = None;
        self.inventory = None;
        self.select(None, None);
    }

    fn select(&mut self, connection: Option<Connection>, endpoint: Option<String>) {
        self.connection = connection;
        if let Some(inventory) = &mut self.inventory {
            inventory.reset();
        }
        self.endpoint = endpoint;
        self.pending = None;
        self.reading = None;
        self.disk = None;
        self.next_sample = None;
        self.last_process_start = None;
        self.error = None;
    }

    fn wants_processes(&self) -> bool {
        self.expanded[Resource::Cpu as usize] || self.expanded[Resource::Memory as usize]
    }

    fn next_process_sample(&self, now: Instant) -> Instant {
        self.last_process_start
            .map_or(now, |last| now.max(last + POLL))
    }

    fn set_expanded(&mut self, index: usize, open: bool) {
        let was_sampling_processes = self.wants_processes();
        self.expanded[index] = open;
        if index == Resource::Disk as usize && !open {
            self.disk = None;
        }
        match (was_sampling_processes, self.wants_processes()) {
            (false, true) => self.next_sample = Some(self.next_process_sample(Instant::now())),
            (true, false)
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.include_processes) =>
            {
                self.pending = None;
                self.next_sample = Some(Instant::now() + POLL);
            }
            _ => {}
        }
    }

    fn finish(
        &mut self,
        result: Result<Box<Snapshot>, String>,
        included_processes: bool,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(connection) = self.connection else {
            return;
        };
        let now = Instant::now();
        match result {
            Ok(snapshot) => {
                if self
                    .disk
                    .as_ref()
                    .is_some_and(|disk| !disk.mount_exists(&snapshot.mounts))
                {
                    self.disk = None;
                }
                self.reading = Some(Reading::new(
                    *snapshot,
                    self.reading.as_ref(),
                    connection,
                    ctx.sender(),
                ));
                self.error = None;
                self.next_sample = Some(if !included_processes && self.wants_processes() {
                    self.next_process_sample(now)
                } else {
                    now + POLL
                });
            }
            Err(error) => {
                self.error = Some(error);
                self.next_sample = Some(now + RETRY);
            }
        }
    }
}

impl Reading {
    fn new(
        snapshot: Snapshot,
        previous: Option<&Self>,
        connection: Connection,
        sender: LocalSender<Message>,
    ) -> Self {
        let before = previous.map(|reading| &reading.snapshot);
        let cpu = before.and_then(|before| snapshot.cpu.utilization(before.cpu));
        let cores = rows(
            snapshot.cores.iter().map(|(&id, &ticks)| {
                let usage = before
                    .and_then(|before| before.cores.get(&id))
                    .and_then(|&before| ticks.utilization(before));
                (format!("CPU {id}"), percent(usage))
            }),
            previous.map(|before| &before.cores),
        );
        let mounts = disk::mount_rows(
            &snapshot.mounts,
            previous.map(|before| &before.mounts),
            connection,
            sender,
        );
        let rankings = match &snapshot.processes {
            Processes::Sample(sample) => {
                let previous = before.and_then(|before| match &before.processes {
                    Processes::Sample(previous) => Some(previous),
                    _ => None,
                });
                let cpu = previous
                    .and_then(|previous| sample.top_cpu(previous))
                    .map(|ranked| {
                        ranked
                            .into_iter()
                            .map(|(process, usage)| {
                                (
                                    process_label(process),
                                    format!("{}.{}% CPU", usage / 10, usage % 10),
                                )
                            })
                            .collect()
                    });
                let memory = sample
                    .top_memory()
                    .into_iter()
                    .map(|process| {
                        (
                            process_label(process),
                            format!("{} resident", bytes(process.resident_bytes)),
                        )
                    })
                    .collect();
                Some(Rankings {
                    cpu,
                    memory,
                    cpu_partial: sample.partial
                        || previous.is_some_and(|previous| previous.partial),
                    memory_partial: sample.partial,
                })
            }
            _ => None,
        };
        Self {
            snapshot,
            cpu,
            cores,
            mounts,
            rankings,
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
        }
    }
}

fn process_label(process: &Process) -> String {
    let name = diagnostics::safe_text(&process.name);
    if name.is_empty() {
        format!("PID {}", process.pid)
    } else {
        format!("{name} (PID {})", process.pid)
    }
}

fn process_ranking(reading: &Reading, cpu: bool) -> View {
    let (title, measurement) = if cpu {
        ("Top CPU processes", "100% is one logical CPU")
    } else {
        (
            "Top memory processes",
            "Resident memory includes shared pages",
        )
    };
    let (rows, partial, status) = match (&reading.rankings, &reading.snapshot.processes) {
        (Some(ranked), _) if cpu => (
            ranked.cpu.as_deref().unwrap_or_default(),
            ranked.cpu_partial,
            if ranked.cpu.is_some() {
                "No CPU activity in sampled processes"
            } else {
                "Waiting for a second process sample…"
            },
        ),
        (Some(ranked), _) => (
            ranked.memory.as_slice(),
            ranked.memory_partial,
            "No resident memory reported",
        ),
        (None, Processes::Unavailable) => (&[][..], false, "Process readings are unavailable"),
        (None, _) => (&[][..], false, "Waiting for process data…"),
    };
    StackPanel::new()
        .margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
        .spacing(4.0)
        .keyed_children(
            [
                KeyedView::new("heading", TextBlock::new().text(title)),
                KeyedView::new("measurement", caption(measurement)),
            ]
            .into_iter()
            .chain(partial.then(|| KeyedView::new("partial", caption("Partial process sample"))))
            .chain(
                rows.is_empty()
                    .then(|| KeyedView::new("status", caption(status))),
            )
            .chain(rows.iter().enumerate().map(|(index, (label, value))| {
                KeyedView::new(index.to_string(), detail(label, value))
            })),
        )
}

// The current rows keep no state of their own. Their position is their key
// so value updates preserve the viewport between samples.
fn rows(
    data: impl IntoIterator<Item = (String, String)>,
    old: Option<&VirtualSource>,
) -> VirtualSource {
    let data: Vec<_> = data.into_iter().collect();
    let len = data.len();
    let revision = old.map_or(0, |old| {
        old.key_revision().wrapping_add(u64::from(old.len() != len))
    });
    VirtualSource::new(
        revision,
        len,
        |index| index.to_string(),
        move |index| {
            let (label, value) = &data[index];
            detail(label, value)
        },
    )
}

fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "Measuring…".into(), |value| format!("{value}%"))
}

fn bytes(value: u64) -> String {
    for (unit, scale) in [
        ("TiB", 1u64 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ] {
        if value >= scale {
            return format!("{:.1} {unit}", value as f64 / scale as f64);
        }
    }
    format!("{value} B")
}

fn detail(label: &str, value: &str) -> View {
    StackPanel::new()
        .spacing(2.0)
        .margin(Thickness::xy(0.0, 4.0))
        .children((
            TextBlock::new()
                .text(label)
                .text_trimming(TextTrimming::CharacterEllipsis)
                .tooltip_with(title_tools::below(label)),
            caption(value),
        ))
}

fn caption(value: &str) -> TextBlock {
    TextBlock::new()
        .text(value)
        .font_size(12.0)
        .foreground(Color::rgb(184, 184, 184))
        .text_wrapping(TextWrapping::Wrap)
}

impl TerminalApp {
    pub(super) fn health_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Open if !self.health.open => {
                self.command_reference.close();
                self.set_diagnostics_drawer(None);
                self.health.open = true;
                let sender = ctx.sender();
                self.health.timer = crate::ui_timer::RetryTimer::with_next_delay(1000, move || {
                    sender.send(Message::Health(Action::Poll));
                    1000
                })
                .ok();
            }
            Action::Close => self.health.close(),
            Action::Refresh => self.health.next_sample = None,
            Action::Expanded(index, open) => self.health.set_expanded(index, open),
            Action::Disk(action) if self.health.inventory.is_none() => {
                self.health_disk_action(action, ctx)
            }
            Action::Inventory(action) => self.health_inventory_action(action, ctx),
            Action::Control(action) => self.health_control_action(action, ctx),
            Action::Resize(epoch, action) => self.resize_health(epoch, action),
            Action::Sample(ticket, result)
                if self
                    .health
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, &ticket)) =>
            {
                let included_processes = self.health.pending.take().unwrap().include_processes;
                self.health.finish(result, included_processes, ctx);
            }
            _ => {}
        }
    }

    pub(super) fn reconcile_health(&mut self, ctx: &ComponentContext<Self>) {
        if !self.health.open {
            return;
        }
        if self.command_reference.open
            || self.diagnostics_open
            || self.triage.open
            || self.flame_graph.open
            || self.packet_capture.open
        {
            self.health.close();
            return;
        }
        let connection = self.triage_session().and_then(|session| {
            let generation = session.health_connection_generation()?;
            Some(Connection {
                pane: session.pane_id,
                generation,
            })
        });
        if self.health.connection != connection {
            let endpoint = connection.and_then(|connection| {
                let link = self
                    .triage_session()?
                    .ssh_connection_at(connection.generation)?;
                let (host, user, port, _) = link.verified_endpoint();
                Some(diagnostics::ssh_endpoint(user, host, port))
            });
            self.health.select(connection, endpoint);
        }
        let Some(connection) = connection else { return };
        if self.health.inventory.is_some() {
            self.reconcile_inventory(connection, ctx);
            return;
        }
        if self.health.pending.is_some()
            || self
                .health
                .disk
                .as_ref()
                .is_some_and(disk::Navigation::scanning)
            || self
                .health
                .next_sample
                .is_some_and(|next| Instant::now() < next)
        {
            return;
        }
        let Some(session) = self.triage_session() else {
            return;
        };
        let target = match session.health_target(connection.generation) {
            Ok(target) => target,
            Err(error) => {
                self.health.finish(Err(error.to_string()), false, ctx);
                return;
            }
        };
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        let include_processes = self.health.wants_processes();
        if include_processes {
            self.health.last_process_start = Some(Instant::now());
        }
        self.health.pending = Some(Pending {
            ticket: ticket.clone(),
            _cancel: cancel,
            include_processes,
        });
        let rejected = Message::Health(Action::Sample(
            ticket.clone(),
            Err("SSH Health worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target
                    .sample_blocking(include_processes, canceled)
                    .map(Box::new)
                    .map_err(|error| format!("{error:#}"));
                Message::Health(Action::Sample(ticket, result))
            },
            rejected,
        );
    }

    fn health_view(&self, ctx: &ViewContext<Self>) -> View {
        let health = &self.health;
        let inventory = health.inventory.as_ref();
        let refresh = inventory.map_or("Refresh SSH Health", inventory::Browser::refresh_label);
        let close = "Close SSH Health";
        let endpoint = health
            .endpoint
            .as_deref()
            .unwrap_or("Select a connected Linux SSH pane");
        let mut body = Vec::new();
        if let Some(status) = health.inventory_control.status() {
            body.push(KeyedView::new("control-outcome", caption(&status)));
        }
        if let Some(inventory) = inventory {
            body.extend(inventory.view(
                health.connection.is_some(),
                self.control_connection().is_some() && !health.inventory_control.busy(),
                self.export.pending.is_none(),
                ctx,
            ));
        } else {
            let open = |kind, label| {
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .is_enabled(health.connection.is_some())
                    .on_click(ctx.callback(move |_| {
                        Message::Health(Action::Inventory(inventory::Action::Open(kind)))
                    }))
                    .content(label)
            };
            body.push(KeyedView::new(
                "inventories",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        open(inventory::Kind::Systemd, "Systemd services"),
                        open(inventory::Kind::Docker, "Docker containers"),
                    )),
            ));
            if let Some(reading) = &health.reading {
                let status = if health.error.is_some() {
                    "Stale · Last sampled"
                } else {
                    "Last sampled"
                };
                body.push(KeyedView::new(
                    "last-sampled",
                    caption(&format!("{status} {}", reading.timestamp)),
                ));
                body.extend(health_resources(health, reading, ctx));
            } else if health.pending.is_some() {
                body.push(KeyedView::new(
                    "waiting",
                    caption("Collecting host health…"),
                ));
            }
            if let Some(error) = &health.error {
                body.insert(
                    0,
                    KeyedView::new("health-error", caption(&triage::display_output(error))),
                );
            }
        }
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .children((
                Grid::new()
                    .margin(10.0)
                    .columns([
                        GridLength::Star(1.0),
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .children((
                        StackPanel::new().spacing(3.0).children((
                            TextBlock::new()
                                .text(inventory.map_or("Health", inventory::Browser::title))
                                .automation_name("SSH Health panel")
                                .font_size(18.0),
                            caption(&triage::display_output(endpoint)),
                        )),
                        inventory.map_or_else(View::empty, |view| view.follow_button(ctx)),
                        title_tools::button(refresh)
                            .grid_column(2)
                            .is_enabled(
                                health.connection.is_some()
                                    && inventory.map_or_else(
                                        || health.pending.is_none(),
                                        inventory::Browser::can_refresh,
                                    ),
                            )
                            .on_click(ctx.callback({
                                let inventory = inventory.is_some();
                                move |_| {
                                    Message::Health(if inventory {
                                        Action::Inventory(inventory::Action::Refresh)
                                    } else {
                                        Action::Refresh
                                    })
                                }
                            }))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e72c}")
                                    .tooltip_with(title_tools::below(refresh)),
                            ),
                        if self.diagnostics_window_is_empty() {
                            View::empty()
                        } else {
                            health.resize.menu(
                                self.width,
                                self.appearance.read().unwrap().ssh_health_width,
                                ctx,
                            )
                        },
                        title_tools::button(close)
                            .grid_column(4)
                            .on_click(ctx.callback(|_| Message::Health(Action::Close)))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e8bb}")
                                    .tooltip_with(title_tools::below(close)),
                            ),
                    )),
                ScrollViewer::new()
                    .grid_row(1)
                    .margin(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(StackPanel::new().spacing(7.0).keyed_children(body)),
            ))
    }
}

fn health_resources(
    health: &Panel,
    reading: &Reading,
    ctx: &ViewContext<TerminalApp>,
) -> [KeyedView; 5] {
    let snapshot = &reading.snapshot;
    let expand = |resource: Resource, label: &str, caption: String, content: &dyn Fn() -> View| {
        let index = resource as usize;
        let expanded = health.expanded[index];
        KeyedView::new(
            label,
            Expander::new()
                .automation_name(label)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_expanded(expanded)
                .on_is_expanded_changed(
                    ctx.callback(move |open| Message::Health(Action::Expanded(index, open))),
                )
                .slots([
                    SlotView::new(ExpanderSlot::Header, detail(label, &caption)),
                    SlotView::new(
                        ExpanderSlot::Content,
                        if expanded { content() } else { View::empty() },
                    ),
                ]),
        )
    };
    let memory = &snapshot.memory;
    let disk = snapshot
        .mounts
        .iter()
        .rev()
        .find(|item| item.path.is_root())
        .and_then(|item| item.space.as_ref())
        .and_then(|space| space.used_percent())
        .map_or_else(
            || format!("{} mountpoints", snapshot.mounts.len()),
            |used| format!("/ · {used}% used"),
        );
    let seconds = snapshot.uptime_seconds;
    let [one, five, fifteen] = snapshot.load;
    [
        expand(Resource::Cpu, "CPU", percent(reading.cpu), &|| {
            StackPanel::new().children((
                ItemsRepeater::new().virtual_source(reading.cores.clone()),
                process_ranking(reading, true),
            ))
        }),
        expand(
            Resource::Memory,
            "Memory",
            format!(
                "{} available of {}",
                bytes(memory.available),
                bytes(memory.total)
            ),
            &|| {
                StackPanel::new().children((
                    detail("Used (from available)", &bytes(memory.used())),
                    detail("Free", &bytes(memory.free)),
                    detail("Cache and reclaimable memory", &bytes(memory.cache)),
                    detail("Buffers", &bytes(memory.buffers)),
                    detail(
                        "In use excluding cache and buffers",
                        &bytes(memory.in_use_excluding_cache()),
                    ),
                    detail(
                        "Swap used",
                        &format!(
                            "{} of {}",
                            bytes(memory.swap_total - memory.swap_free),
                            bytes(memory.swap_total)
                        ),
                    ),
                    process_ranking(reading, false),
                ))
            },
        ),
        expand(Resource::Disk, "Disk", disk, &|| {
            health.disk.as_ref().map_or_else(
                || {
                    ItemsRepeater::new()
                        .virtual_source(reading.mounts.clone())
                        .into()
                },
                |disk| disk.view(ctx),
            )
        }),
        KeyedView::new(
            "load",
            detail(
                "Load average",
                &format!("{one:.2} / {five:.2} / {fifteen:.2}"),
            ),
        ),
        KeyedView::new(
            "uptime",
            detail(
                "Uptime",
                &format!(
                    "{}d {:02}h {:02}m",
                    seconds / 86_400,
                    seconds / 3600 % 24,
                    seconds / 60 % 60
                ),
            ),
        ),
    ]
}
