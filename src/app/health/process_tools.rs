use super::*;
use std::num::NonZeroU32;
use windows_reactor::Callback;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Directory,
    ServiceDirectory,
    Executable,
    Argument(usize),
    Process(u32, u64),
}

// Changing views replaces the Health scroll viewer. Remember the originating
// row, so a resize or a different DPI during the visit is harmless.
enum Origin {
    Visit(std::sync::Weak<()>, Row),
    Ranking(RankedTarget),
}

pub(super) struct ReturnRow {
    origin: Origin,
    ticket: Arc<()>,
    queued: std::cell::Cell<bool>,
    target: ElementRef<Grid>,
}

impl ReturnRow {
    fn new(origin: Origin) -> Self {
        Self {
            origin,
            ticket: Arc::new(()),
            queued: Default::default(),
            target: ElementRef::new(),
        }
    }

    pub(super) fn visit(owner: &Arc<()>, row: Row) -> Self {
        Self::new(Origin::Visit(Arc::downgrade(owner), row))
    }

    pub(super) fn ranking(target: RankedTarget, ctx: &ComponentContext<TerminalApp>) -> Self {
        let point = Self::new(Origin::Ranking(target));
        // The restored WinUI expander clips rows while opening. As with the
        // profile editor, reveal only after that animation finishes.
        let ticket = point.ticket.clone();
        ctx.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(350));
            Message::Health(Action::RevealProcessRow(ticket))
        });
        point
    }

    fn grid(&self, ctx: &ViewContext<TerminalApp>) -> Grid {
        // Bind before scrolling, and never scroll again on a live refresh.
        if matches!(self.origin, Origin::Visit(..)) && !self.queued.replace(true) {
            ctx.sender().send(Message::Health(Action::RevealProcessRow(
                self.ticket.clone(),
            )));
        }
        Grid::new().element_ref(&self.target)
    }
}

impl Panel {
    pub(super) fn can_review_inspection(&self) -> bool {
        self.open
            && self.saved.is_none()
            && self.log_inspection.is_none()
            && self.handles.is_none()
            && self.process_inspection.is_none()
            && self.trace_draft.is_none()
            && self.command_logs.is_none()
            && !self.inventory_control.busy()
    }

    pub(super) fn scratchpad_inspection(&self) -> Option<CheckSubject> {
        if let Some(inventory) = &self.inventory {
            return inventory.scratchpad_inspection();
        }
        if self.processes.is_none() {
            let device = || self.inspected_block_device().map(CheckSubject::BlockDevice);
            let interface = || self.inspected_interface().map(CheckSubject::Interface);
            return if self.prefer_disk_checks {
                device().or_else(interface)
            } else {
                interface().or_else(device)
            };
        }
        let inspection = self.processes.as_ref()?.inspection()?;
        if Some(inspection.source()) != self.connection {
            return None;
        }
        inspection.check_subject()
    }

    pub(super) fn process_grid(
        &self,
        owner: &Arc<()>,
        row: Row,
        ctx: &ViewContext<TerminalApp>,
    ) -> Grid {
        if self.open
            && let Some(point) = &self.process_return_row
            && let Origin::Visit(visit, field) = &point.origin
            && *field == row
            && visit.ptr_eq(&Arc::downgrade(owner))
        {
            return point.grid(ctx);
        }
        Grid::new()
    }

    pub(super) fn ranking_item(
        &self,
        cpu: bool,
        row: Option<&RankedProcess>,
        content: View,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if let Some(point) = &self.process_return_row
            && let Origin::Ranking(target) = point.origin
            && target.cpu == cpu
            && target.table_open(self)
            // None is the table heading. Use it when the original identity
            // has dropped out of the sample, including a reused PID.
            && match row {
                Some(row) => (target.pid, target.started) == (row.pid, row.started),
                None => target.current(self).is_none(),
            }
        {
            return point.grid(ctx).children((content,));
        }
        content
    }
}

#[derive(Clone, Copy)]
pub enum Tool {
    Profile,
    Trace,
}

impl TerminalApp {
    pub(super) fn show_process_files(
        &mut self,
        source: Connection,
        owner: &Arc<()>,
        row: Row,
        action: FileAction,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_files_from_health(source, action, ctx);
        if self.health.files_return == Some(source) {
            self.health.process_return_row = Some(ReturnRow::visit(owner, row));
        }
    }

    pub(super) fn reveal_process_row(&self, ticket: &Arc<()>) {
        if let Some(point) = &self.health.process_return_row
            && Arc::ptr_eq(ticket, &point.ticket)
            && match &point.origin {
                Origin::Visit(owner, Row::Process(..)) => {
                    self.health.open
                        && self.health.section() == Some(Section::Processes)
                        && self
                            .health
                            .processes
                            .as_ref()
                            .is_some_and(|browser| owner.ptr_eq(&Arc::downgrade(&browser.visit)))
                }
                Origin::Visit(owner, Row::ServiceDirectory) => {
                    self.health.open
                        && owner.upgrade().is_some_and(|visit| {
                            self.health
                                .inventory
                                .as_ref()
                                .and_then(|b| b.configured_directory(&visit))
                                .is_some()
                        })
                }
                Origin::Visit(owner, _) => owner
                    .upgrade()
                    .is_some_and(|visit| self.inspected_process(&visit).is_some()),
                Origin::Ranking(target) => target.table_open(&self.health),
            }
        {
            let _ = point.target.request_bring_into_view();
        }
    }

    pub(super) fn inspection_checks_origin(&self) -> Option<clipboard_paste::Origin> {
        let panel = &self.health;
        let origin = self.paste_origin()?;
        (panel.can_review_inspection()
            && panel.connection
                == Some(Connection {
                    pane: origin.pane,
                    generation: origin.connection,
                }))
        .then_some(origin)
    }

    pub(super) fn inspected_process(
        &self,
        owner: &Arc<()>,
    ) -> Option<(flame_graph::Connection, NonZeroU32, u64)> {
        let panel = &self.health;
        if !panel.open
            || panel.saved.is_some()
            || panel.log_inspection.is_some()
            || panel.handles.is_some()
            || panel.process_inspection.is_some()
        {
            return None;
        }
        let Connection { pane, generation } = panel.process_inspection_source()?;
        let (pid, started) = panel.process_inspection_identity(owner)?;
        let source = flame_graph::Connection { pane, generation };
        (self.profile_connection() == Some(source)).then_some((source, pid, started))
    }

    pub(super) fn capture_inspected_process(&mut self, owner: &Arc<()>, tool: Tool) {
        if let Some((source, pid, started)) = self.inspected_process(owner) {
            self.capture_health_process(source, pid, started, tool);
        }
    }

    pub(super) fn capture_health_process(
        &mut self,
        source: flame_graph::Connection,
        pid: NonZeroU32,
        started: u64,
        tool: Tool,
    ) {
        if self.health.trace_draft.is_some() {
            return;
        }
        match tool {
            Tool::Profile => self.show_health_process_profile(source, pid, started),
            Tool::Trace if self.profile_connection() == Some(source) => {
                self.health.pending = None;
                self.health.trace_draft =
                    Some(syscall_view::ProcessDraft::new(source, pid, started));
            }
            Tool::Trace => {}
        }
    }

    fn inspected_shell_target(
        &self,
        owner: &Arc<()>,
    ) -> Option<(directory_split::SharedSshOrigin, &str)> {
        // Recheck the active inspection and login on click. Never fall back
        // to the active prompt's directory or start a new SSH transport.
        self.inspected_process(owner)?;
        if self.health.trace_draft.is_some() {
            return None;
        }
        let directory = match &self.health.inventory {
            Some(browser) => browser.main_process_directory(owner)?,
            None => self.health.process_directory(owner)?,
        };
        Some((self.shared_ssh_origin()?, directory))
    }

    pub(super) fn open_inspected_shell(
        &mut self,
        owner: &Arc<()>,
        expected: directory_split::SharedSshOrigin,
        destination: directory_split::Destination,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some((origin, path)) = self.inspected_shell_target(owner)
            && origin == expected
        {
            self.open_on_ssh_connection(destination, origin, Some(path.to_owned()), ctx);
        }
    }

    pub(super) fn open_inspected_service(
        &mut self,
        owner: &Arc<()>,
        destination: inventory::ProcessDestination,
    ) {
        if self.health.inventory.is_none()
            && let Some((_, pid, started)) = self.inspected_process(owner)
        {
            self.open_health_inventory(inventory::Browser::for_process(
                pid,
                started,
                destination,
                "Back to process details",
            ));
        }
    }
}

// Keep the process tools row within the narrowest sidebar. Capture starts
// from the identity heading and always goes through the existing review.
pub(super) fn heading(
    title: String,
    owner: &Arc<()>,
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let actions = if let Some((_, pid, started)) = app.inspected_process(owner) {
        // A service's Main PID is already inside its own inventory. Do not
        // replace that browser with another service lookup.
        let service_action = |label: &str, glyph: &str, destination| {
            if app.health.inventory.is_some() {
                return View::empty();
            }
            let owner = owner.clone();
            button(
                label,
                glyph,
                true,
                ctx.callback(move |_| {
                    Message::Health(Action::InspectedService(owner.clone(), destination))
                }),
            )
        };
        let details = service_action(
            "Inspect owning service",
            "\u{e946}",
            inventory::ProcessDestination::Details,
        );
        let journal = service_action(
            "Open process service journal",
            "\u{e8a5}",
            inventory::ProcessDestination::Journal,
        );
        let check_owner = owner.clone();
        let checks = checks_button(
            app,
            ctx,
            "Review process checks in SSH scratchpad",
            "Review memory, thread counts and two I/O readings for this PID",
            true,
            move |origin| {
                Message::Health(Action::ReviewProcessChecks(
                    check_owner.clone(),
                    origin,
                    pid,
                    started,
                ))
            },
        );
        let trace_owner = owner.clone();
        let owner = owner.clone();
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .grid_column(1)
            .spacing(3.0)
            .children((
                button(
                    "Profile this process",
                    "\u{e9d2}",
                    app.flame_graph.pending.is_none(),
                    ctx.callback(move |_| {
                        Message::Health(Action::CaptureInspected(owner.clone(), Tool::Profile))
                    }),
                ),
                button(
                    "Trace this process",
                    "\u{e9d9}",
                    true,
                    ctx.callback(move |_| {
                        Message::Health(Action::CaptureInspected(trace_owner.clone(), Tool::Trace))
                    }),
                ),
                checks,
                details,
                journal,
            ))
    } else {
        View::empty()
    };
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(4.0)
        .children((
            TextBlock::new()
                .text(title)
                .text_wrapping(TextWrapping::Wrap)
                .vertical_alignment(VerticalAlignment::Center),
            actions,
        ))
}

pub(super) fn checks_button(
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
    label: &'static str,
    hint: &'static str,
    ready: bool,
    action: impl Fn(clipboard_paste::Origin) -> Message + 'static,
) -> View {
    let Some(origin) = app.inspection_checks_origin() else {
        return View::empty();
    };
    let problem = app.health_checks_problem(origin);
    title_tools::button(label)
        .is_enabled(ready && problem.is_none())
        .on_click(ctx.callback(move |_| action(origin)))
        .content(FontIcon::new().glyph("\u{e70f}"))
        .tooltip_with(title_tools::below(problem.unwrap_or(hint)))
}

pub(super) fn button(label: &str, glyph: &str, enabled: bool, action: Callback<()>) -> View {
    title_tools::button(label)
        .is_enabled(enabled)
        .on_click(action)
        .content(FontIcon::new().glyph(glyph))
        .tooltip_with(title_tools::below(label))
}

#[derive(Clone, PartialEq)]
pub(super) enum ShellDirectory {
    Process,
    Service(String),
    Scan,
}

// A live sample must not rebuild an open menu, but a new inspection or
// changing the source pane must retire it, even within one SSH login.
#[derive(Clone)]
struct ShellInput {
    owner: Arc<()>,
    origin: directory_split::SharedSshOrigin,
    directory: ShellDirectory,
    sender: LocalSender<Message>,
}

impl PartialEq for ShellInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && self.origin == other.origin
            && self.directory == other.directory
    }
}

struct ShellMenu;

pub(super) fn shell_menu(
    owner: &Arc<()>,
    origin: directory_split::SharedSshOrigin,
    directory: ShellDirectory,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<ShellMenu>(ShellInput {
        owner: owner.clone(),
        origin,
        directory,
        sender: ctx.sender(),
    })
}

pub(super) fn shell_items() -> [MenuItem; 3] {
    command_history::SHELL_TARGETS.map(|(id, label, _)| MenuItem::item(id, label))
}

pub(super) fn shell_placement(label: &str) -> Option<directory_split::Destination> {
    command_history::SHELL_TARGETS
        .into_iter()
        .find_map(|(_, text, destination)| (text == label).then_some(destination))
}

impl Component for ShellMenu {
    type Input = ShellInput;
    type Message = ();

    fn create(_: &ShellInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &ShellInput, _: &mut ViewContext<Self>) -> View {
        let ShellInput {
            owner,
            origin,
            directory,
            sender,
        } = input.clone();
        let label = match &directory {
            ShellDirectory::Service(_) => Some("Open shell in configured working directory"),
            ShellDirectory::Scan => Some("Open shell in scanned directory"),
            ShellDirectory::Process => None,
        };
        let button = if let Some(label) = label {
            title_tools::button(label).content(
                FontIcon::new()
                    .glyph("\u{e756}")
                    .tooltip_with(title_tools::below(label)),
            )
        } else {
            title_tools::button("Working directory shell options")
                .width(20.)
                .content(TextBlock::new().text("▾").tooltip_with(title_tools::below(
                    "New tab or split in the working directory",
                )))
        };
        button.menu(Menu::new(
            shell_items(),
            sender.callback(move |label: String| {
                shell_placement(&label).map_or(Message::ControlIdle, |destination| match &directory
                {
                    ShellDirectory::Service(path) => {
                        inventory::message(inventory::Action::OpenServiceDirectory(
                            owner.clone(),
                            path.clone(),
                            Some((origin, destination)),
                        ))
                    }
                    ShellDirectory::Scan => Message::Health(Action::Disk(disk::Action::Shell(
                        owner.clone(),
                        origin,
                        destination,
                    ))),
                    ShellDirectory::Process => {
                        Message::Health(Action::InspectedShell(owner.clone(), origin, destination))
                    }
                })
            }),
        ))
    }
}

pub(super) fn toolbar(
    owner: &Arc<()>,
    directory: Option<(bool, Callback<()>)>,
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let [memory, threads, io] = process_inspection::buttons(owner, ctx);
    let shell = if let Some((origin, _)) = app.inspected_shell_target(owner) {
        let options = shell_menu(owner, origin, ShellDirectory::Process, ctx);
        let owner = owner.clone();
        let right = button(
            "Open shell in working directory",
            "\u{e756}",
            true,
            ctx.callback(move |_| {
                Message::Health(Action::InspectedShell(
                    owner.clone(),
                    origin,
                    directory_split::Destination::Split(Axis::Columns),
                ))
            }),
        );
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((right, options))
    } else {
        View::empty()
    };
    let (separator, folder) = directory.map_or_else(
        || (View::empty(), View::empty()),
        |(enabled, callback)| {
            (
                Border::new()
                    .width(1.0)
                    .height(18.0)
                    .margin(Thickness::xy(1.0, 0.0))
                    .vertical_alignment(VerticalAlignment::Center)
                    .background(Color::rgb(80, 81, 84))
                    .into(),
                button(
                    "Open working directory in Files",
                    "\u{e838}",
                    enabled,
                    callback,
                ),
            )
        },
    );
    let tools = StackPanel::new()
        .orientation(Orientation::Horizontal)
        .horizontal_alignment(HorizontalAlignment::Left)
        .spacing(1.0)
        .children((
            process_handles::button(owner.clone(), ctx),
            memory,
            threads,
            io,
            separator,
            folder,
            shell,
        ));
    app.health
        .process_grid(owner, Row::Directory, ctx)
        .children((tools,))
}
