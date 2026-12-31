use super::*;
mod mount_list;
use std::collections::BTreeMap;
use w11term::ssh::health::spike::MountKey;
use w11term::ssh::health::{
    BlockIoSample, DiskBudget, DiskFiles, DiskUnit, DiskUsage, FilesystemScan, Mount, RemotePath,
};

pub enum Listing {
    Directories(Arc<DiskUsage>),
    Files(Arc<DiskFiles>),
}

pub enum Action {
    List {
        pane: u64,
        generation: u64,
        device: Option<(u32, u32)>,
        edit: mount_list::Edit,
    },
    DeviceMounts {
        pane: u64,
        generation: u64,
        device: Device,
    },
    BackToDevices(Arc<()>),
    Mount {
        pane: u64,
        generation: u64,
        device_number: Option<(u32, u32)>,
        mount_id: u32,
        path: RemotePath,
    },
    Child(Arc<()>, RemotePath),
    Watch(Arc<()>),
    CancelWatch(Arc<()>),
    LargestFiles(Arc<()>),
    Directories(Arc<()>, DiskUnit),
    Browse(Arc<()>, Option<usize>),
    Shell(
        Arc<()>,
        directory_split::SharedSshOrigin,
        directory_split::Destination,
    ),
    Up(Arc<()>),
    Retry(Arc<()>),
    RetryLonger(Arc<()>),
    Stop(Arc<()>),
    Mounts(Arc<()>),
    Finished(Arc<()>, Result<Listing, String>),
}

pub use w11term::ssh::health::saved::history::DeviceId as Device;

fn inventory_incomplete(snapshot: &Snapshot) -> bool {
    snapshot
        .mount_coverage
        .is_some_and(|scan| scan != FilesystemScan::Complete)
}

pub(super) fn coverage_incomplete(snapshot: &Snapshot) -> bool {
    inventory_incomplete(snapshot)
        || snapshot
            .capacity_coverage
            .is_some_and(|scan| scan != FilesystemScan::Complete)
}

pub(super) fn with_coverage(snapshot: &Snapshot, body: View) -> View {
    if !coverage_incomplete(snapshot) {
        return body;
    }
    let inventory: View = match snapshot.mount_coverage {
        Some(FilesystemScan::Partial) => caption("Mount inventory is partial.").into(),
        Some(FilesystemScan::Unavailable | FilesystemScan::TimedOut) => {
            caption("Mount inventory is unavailable.").into()
        }
        _ => View::empty(),
    };
    let capacity: View = match snapshot.capacity_coverage {
        Some(FilesystemScan::Partial) => caption("Filesystem capacity is partial.").into(),
        Some(FilesystemScan::TimedOut) => caption("Filesystem capacity sampling timed out.").into(),
        Some(FilesystemScan::Unavailable) => caption("Filesystem capacity is unavailable.").into(),
        _ => View::empty(),
    };
    StackPanel::new()
        .spacing(5.0)
        .children((inventory, capacity, body))
}

pub(super) struct DeviceMounts {
    device: Device,
    visit: Arc<()>,
}

// Keep the selected device and its directory scan together, including
// the cancellation sender while a sibling shell is being authenticated.
pub(super) struct SharedDisk {
    device: Option<Device>,
    scan: Option<Navigation>,
}

impl Panel {
    pub(super) fn has_mount_filter(&self) -> bool {
        self.disk.is_none()
            && self.reading.as_ref().is_some_and(|reading| {
                if let Some(scope) = &self.device_mounts {
                    scope.available(&reading.snapshot)
                        && reading.mounts.for_device(scope.number()).is_some()
                } else {
                    self.section() == Some(Section::Overview)
                        && self.expanded[Resource::Disk as usize]
                }
            })
    }

    pub(super) fn spike_scan(&self) -> Option<&Navigation> {
        self.disk.as_ref().filter(|scan| scan.location.from_spike)
    }

    pub(super) fn take_shared_disk(&mut self) -> Option<Box<SharedDisk>> {
        (self.device_mounts.is_some() || self.disk.is_some()).then(|| {
            Box::new(SharedDisk {
                device: self.device_mounts.take().map(|mounts| mounts.device),
                scan: self.disk.take(),
            })
        })
    }

    pub(super) fn restore_shared_disk(&mut self, view: SharedDisk) {
        self.device_mounts = view.device.map(|device| DeviceMounts {
            device,
            visit: Arc::new(()),
        });
        self.disk = view.scan;
    }

    fn disk_job(&mut self, job: &Arc<()>) -> Option<&mut Navigation> {
        let scan = match self.suspended_view.as_mut() {
            Some(SharedView::Disk(view)) => view.scan.as_mut(),
            _ => self.disk.as_mut(),
        }?;
        matches!(&scan.phase, Phase::Scanning { job: current, .. } if Arc::ptr_eq(current, job))
            .then_some(scan)
    }
}

impl DeviceMounts {
    pub(super) fn back_action(&self) -> Action {
        Action::BackToDevices(self.visit.clone())
    }

    pub(super) fn available(&self, snapshot: &Snapshot) -> bool {
        self.device.exists(snapshot)
    }

    fn number(&self) -> (u32, u32) {
        self.device.number
    }

    pub(super) fn view(
        &self,
        app: &TerminalApp,
        files_allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let health = &app.health;
        let visit = self.visit.clone();
        let back = Button::new()
            .style(ButtonStyle::Subtle)
            .on_click(ctx.callback(move |_| message(Action::BackToDevices(visit.clone()))))
            .content("Back to Disk I/O");
        let name = diagnostics::safe_text(&String::from_utf8_lossy(&self.device.name));
        let (major, minor) = self.number();
        let body = match health.reading.as_ref() {
            Some(reading) if self.available(&reading.snapshot) => {
                let mounts = if let Some(scan) = &health.disk {
                    scan.view(app, files_allowed, ctx)
                } else if let Some(rows) = reading.mounts.for_device(self.number()) {
                    rows.view(ctx)
                } else if inventory_incomplete(&reading.snapshot) {
                    caption("No matching mountpoints in the available inventory.").into()
                } else {
                    caption("No matching mountpoints in the latest sample.").into()
                };
                with_coverage(&reading.snapshot, mounts)
            }
            _ => caption("The selected block device changed or is unavailable.").into(),
        };
        StackPanel::new().spacing(5.0).children((
            back,
            detail(&name, &format!("Device {major}:{minor}")),
            body,
        ))
    }
}

#[derive(Clone)]
struct Location {
    mount: MountKey,
    device_number: Option<(u32, u32)>,
    root: RemotePath,
    directory: RemotePath,
    unit: DiskUnit,
    from_spike: bool,
}

pub(super) struct Navigation {
    location: Location,
    ticket: Arc<()>,
    revision: u64,
    phase: Phase,
    // Present during the optional file scan, including retries and failures.
    // Back restores the directory listing without another recursive du.
    directories: Option<Arc<DiskUsage>>,
}

enum Phase {
    Scanning {
        job: Arc<()>,
        budget: DiskBudget,
        _cancel: oneshot::Sender<()>,
    },
    Stopped,
    Failed(String),
    Ready {
        usage: Arc<DiskUsage>,
        rows: VirtualSource,
    },
    Files(Arc<DiskFiles>),
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::Disk(action))
}

fn path_label(path: &str) -> String {
    diagnostics::safe_text(path).replace('\t', "\\t")
}

fn directory_amount(unit: DiskUnit, amount: u64) -> String {
    match unit {
        DiskUnit::Space => bytes(amount),
        DiskUnit::Inodes if amount == 1 => "1 inode".into(),
        DiskUnit::Inodes => format!("{amount} inodes"),
    }
}

// A Linux scan can represent arbitrary filename bytes. Never use the
// lossy path label, or a normalized substitute, as an SFTP or shell destination.
fn files_path(raw: &[u8]) -> Option<&str> {
    let path = str::from_utf8(raw).ok()?;
    (!path.contains('\\') && w11term::profiles::bookmark_directory(path)? == path).then_some(path)
}

fn files_name<'a>(directory: &str, raw: &'a [u8]) -> Option<&'a str> {
    let (parent, name) = files_path(raw)?.rsplit_once('/')?;
    let parent = if parent.is_empty() { "/" } else { parent };
    (parent == directory && !name.is_empty()).then_some(name)
}

pub(super) struct MountRows {
    pub(super) all: mount_list::List,
    devices: BTreeMap<(u32, u32), mount_list::List>,
}

impl MountRows {
    pub(super) fn new(
        mounts: &[Mount],
        block_io: Option<&BlockIoSample>,
        previous: Option<&Self>,
        connection: Connection,
        sender: LocalSender<Message>,
    ) -> Self {
        let all = mount_list::List::new(
            mounts.iter(),
            previous.map(|old| &old.all),
            connection,
            None,
            sender.clone(),
        );
        let mut grouped: BTreeMap<_, Vec<_>> = block_io
            .into_iter()
            .flat_map(|sample| sample.readings(None))
            .map(|device| (device.identifier, Vec::new()))
            .collect();
        for mount in mounts {
            if let Some(group) = mount
                .device_number
                .and_then(|number| grouped.get_mut(&number))
            {
                group.push(mount);
            }
        }
        let devices = grouped
            .into_iter()
            .filter(|(_, mounts)| !mounts.is_empty())
            .map(|(number, mounts)| {
                let source = mount_list::List::new(
                    mounts.into_iter(),
                    previous.and_then(|old| old.for_device(number)),
                    connection,
                    Some(number),
                    sender.clone(),
                );
                (number, source)
            })
            .collect();
        Self { all, devices }
    }

    pub(super) fn for_device(&self, number: (u32, u32)) -> Option<&mount_list::List> {
        self.devices.get(&number)
    }

    fn listed(&self, scope: Option<(u32, u32)>, mount_id: u32) -> bool {
        match scope {
            None => self.all.contains(mount_id),
            Some(device) => self
                .for_device(device)
                .is_some_and(|list| list.contains(mount_id)),
        }
    }
}

fn mount_rows<'a>(
    mounts: impl Iterator<Item = &'a Mount>,
    revision: u64,
    keys: Arc<[u32]>,
    connection: Connection,
    device_number: Option<(u32, u32)>,
    sender: LocalSender<Message>,
) -> VirtualSource {
    let mounts: Vec<_> = mounts
        .map(|mount| {
            let label = path_label(&mount.path.display());
            let mut filesystem = diagnostics::safe_text(&mount.filesystem);
            if device_number.is_none()
                && let Some((major, minor)) = mount.device_number
            {
                filesystem.push_str(&format!(" · {major}:{minor}"));
            }
            if let Some(percent) = mount.watch_percent(DiskUnit::Space) {
                filesystem.push_str(&format!(" · {percent}% used"));
            }
            let mut size = mount.space.as_ref().map_or(filesystem.clone(), |space| {
                format!(
                    "{filesystem} · {} free of {}",
                    bytes(space.available),
                    bytes(space.total)
                )
            });
            if let Some(inodes) = mount.inodes {
                size.push('\n');
                size.push_str(&inodes.label());
            }
            (mount.id, mount.path.clone(), label, size)
        })
        .collect();
    let len = mounts.len();
    VirtualSource::new(
        revision,
        len,
        move |index| keys[index].to_string(),
        move |index| {
            let (id, path, label, size) = &mounts[index];
            let mount_id = *id;
            let path = path.clone();
            disk_row(
                &format!("Scan disk {label}"),
                label,
                size,
                sender.callback(move |_| {
                    message(Action::Mount {
                        pane: connection.pane,
                        generation: connection.generation,
                        device_number,
                        mount_id,
                        path: path.clone(),
                    })
                }),
            )
        },
    )
}

fn disk_row(name: &str, label: &str, value: &str, action: Callback<()>) -> View {
    Button::new()
        .automation_name(name)
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .padding(Thickness::xy(6.0, 0.0))
        .on_click(action)
        .content(detail(label, value))
}

impl Navigation {
    pub(super) fn back_action(&self) -> Action {
        if self.directories.is_some() {
            Action::Directories(self.ticket.clone(), self.location.unit)
        } else if self.location.directory == self.location.root {
            Action::Mounts(self.ticket.clone())
        } else {
            Action::Up(self.ticket.clone())
        }
    }

    pub(super) fn scanning(&self) -> bool {
        matches!(self.phase, Phase::Scanning { .. })
    }

    pub(super) fn valid_for_sample(
        &self,
        snapshot: &Snapshot,
        previous: Option<&Snapshot>,
    ) -> bool {
        if let Some(mount) = snapshot
            .mounts
            .iter()
            .find(|mount| mount.id == self.location.mount.id())
        {
            return MountKey::new(snapshot, mount) == self.location.mount;
        }
        inventory_incomplete(snapshot)
            && previous.is_some_and(|before| snapshot.can_compare_counters(before))
    }

    // A worker may outlive the initiating visit. Retire UI callbacks
    // separately so an old click cannot open Files or start a new scan.
    pub(super) fn bind_visit(&mut self, sender: LocalSender<Message>) {
        self.ticket = Arc::new(());
        if let Phase::Ready { usage, .. } = &self.phase {
            self.phase = self.ready(usage.clone(), sender);
        }
    }

    fn ready(&self, usage: Arc<DiskUsage>, sender: LocalSender<Message>) -> Phase {
        let data = usage.clone();
        let ticket = self.ticket.clone();
        let rows = VirtualSource::new(
            self.revision,
            usage.directories.len(),
            |index| index.to_string(),
            move |index| {
                let directory = &data.directories[index];
                let path = directory.path.clone();
                let label = path_label(&path.name());
                let ticket = ticket.clone();
                disk_row(
                    &format!("Scan directory {label}"),
                    &label,
                    &directory_amount(data.unit, directory.amount),
                    sender.callback(move |_| message(Action::Child(ticket.clone(), path.clone()))),
                )
            },
        );
        Phase::Ready { usage, rows }
    }

    fn files_directory(&self) -> Option<&str> {
        if !matches!(self.phase, Phase::Ready { .. } | Phase::Files(_)) {
            return None;
        }
        files_path(self.location.directory.as_bytes())
    }

    fn file_rows(
        &self,
        data: Arc<DiskFiles>,
        files_allowed: bool,
        sender: LocalSender<Message>,
    ) -> VirtualSource {
        let ticket = self.ticket.clone();
        let directory = self.files_directory().map(str::to_owned);
        VirtualSource::new(
            self.revision,
            data.files.len(),
            |index| format!("file-{index}"),
            move |index| {
                let file = &data.files[index];
                let label = path_label(&file.path.name());
                let info = detail(
                    &label,
                    &format!(
                        "{} allocated · {} logical",
                        bytes(file.allocated_bytes),
                        bytes(file.size)
                    ),
                );
                if directory
                    .as_deref()
                    .and_then(|dir| files_name(dir, file.path.as_bytes()))
                    .is_none()
                {
                    return info;
                }
                let action = format!("Show {label} in SSH Files");
                let ticket = ticket.clone();
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        info,
                        title_tools::button(&action)
                            .grid_column(1)
                            .width(30.0)
                            .height(28.0)
                            .is_enabled(files_allowed)
                            .on_click(sender.callback(move |_| {
                                message(Action::Browse(ticket.clone(), Some(index)))
                            }))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e8b7}")
                                    .tooltip_with(title_tools::below(action)),
                            ),
                    ))
            },
        )
    }

    pub(super) fn is_visit(&self, ticket: &Arc<()>) -> bool {
        Arc::ptr_eq(ticket, &self.ticket)
    }

    fn can_watch(&self, health: &Panel) -> bool {
        // Child scans still describe the filesystem selected at the root.
        // Resolve it again on click, including its boot and device identity.
        matches!(self.phase, Phase::Ready { .. })
            && matches!(health.spike, spike::Watch::Off)
            && health.spike_source().is_some()
            && health
                .reading
                .as_ref()
                .and_then(|r| self.location.mount.resolve(&r.snapshot))
                .and_then(|mount| mount.watch_free(self.location.unit))
                .is_some()
    }

    pub(super) fn view(
        &self,
        app: &TerminalApp,
        files_allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let health = &app.health;
        if health.inline_scan_watch().is_some() {
            return StackPanel::new().keyed_children(health.spike_view(app, ctx));
        }
        let watch = if self.can_watch(health) {
            let ticket = self.ticket.clone();
            process_tools::button(
                "Watch this filesystem",
                "\u{e7ed}",
                true,
                ctx.callback(move |_| message(Action::Watch(ticket.clone()))),
            )
        } else {
            View::empty()
        };
        let ticket = self.ticket.clone();
        let mounts = if self.location.from_spike {
            View::empty()
        } else {
            Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(ctx.callback(move |_| message(Action::Mounts(ticket.clone()))))
                .content("Mounts")
        };
        let ticket = self.ticket.clone();
        let up = Button::new()
            .style(ButtonStyle::Subtle)
            .is_enabled(self.location.directory != self.location.root)
            .on_click(ctx.callback(move |_| message(Action::Up(ticket.clone()))))
            .content("Up");
        let ticket = self.ticket.clone();
        let control = if self.scanning() {
            Button::new()
                .on_click(ctx.callback(move |_| message(Action::Stop(ticket.clone()))))
                .content("Stop disk scan")
        } else {
            Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(ctx.callback(move |_| message(Action::Retry(ticket.clone()))))
                .content("Rescan")
        };
        let files = if self.files_directory().is_some() {
            let ticket = self.ticket.clone();
            process_tools::button(
                "Open scanned directory in Files",
                "\u{e838}",
                files_allowed,
                ctx.callback(move |_| message(Action::Browse(ticket.clone(), None))),
            )
        } else {
            View::empty()
        };
        let shell = if files_allowed
            && self.files_directory().is_some()
            && let Some(origin) = app.shared_ssh_origin()
        {
            process_tools::shell_menu(
                &self.ticket,
                origin,
                process_tools::ShellDirectory::Scan,
                ctx,
            )
        } else {
            View::empty()
        };
        let file_view = self.directories.is_some();
        // Keep both directory choices accessible even when du --inodes
        // is unavailable or a long scan has been stopped.
        let current = (!file_view).then_some(self.location.unit);
        let tab = |column, unit: Option<DiskUnit>, label: &'static str| {
            let ticket = self.ticket.clone();
            Button::new()
                .grid_column(column)
                .style(if current == unit {
                    ButtonStyle::Default
                } else {
                    ButtonStyle::Subtle
                })
                .is_enabled(
                    unit.is_some() || file_view || matches!(self.phase, Phase::Ready { .. }),
                )
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .padding(Thickness::xy(2.0, 3.0))
                .on_click(ctx.callback(move |_| {
                    message(match unit {
                        Some(unit) => Action::Directories(ticket.clone(), unit),
                        None => Action::LargestFiles(ticket.clone()),
                    })
                }))
                .content(TextBlock::new().font_size(12.0).text(label))
        };
        let switch = Grid::new()
            .columns([GridLength::STAR, GridLength::STAR, GridLength::Star(1.5)])
            .children((
                tab(0, Some(DiskUnit::Space), "Space"),
                tab(1, Some(DiskUnit::Inodes), "Inodes"),
                tab(2, None, "Largest files"),
            ));
        let body: View = match &self.phase {
            Phase::Scanning { .. } if file_view => {
                caption("Checking files in this directory…").into()
            }
            Phase::Scanning {
                budget: DiskBudget::Extended,
                ..
            } => caption("Retrying directory scan for up to 20 seconds…").into(),
            Phase::Scanning { .. } if self.location.unit == DiskUnit::Inodes => {
                caption("Counting inodes by directory…").into()
            }
            Phase::Scanning { .. } => caption("Scanning allocated disk space…").into(),
            Phase::Stopped => caption("Disk scan stopped").into(),
            Phase::Failed(error) => caption(&triage::display_output(error)).into(),
            Phase::Files(usage) => {
                let summary = match (usage.partial, usage.files.is_empty()) {
                    (true, true) => "Partial file scan · no files could be ranked",
                    (true, _) => "Partial file scan · ranked only among reported files",
                    (false, true) => "No regular files in this directory",
                    (false, false) => "Files in this directory · largest allocation first",
                };
                StackPanel::new().spacing(3.0).children((
                    caption(summary),
                    ItemsRepeater::new().virtual_source(self.file_rows(
                        usage.clone(),
                        files_allowed,
                        ctx.sender(),
                    )),
                ))
            }
            Phase::Ready { usage, rows } => {
                let coverage = match (usage.unit, usage.partial) {
                    (DiskUnit::Space, false) => "Disk scan complete",
                    (DiskUnit::Space, true) => "Partial disk scan",
                    (DiskUnit::Inodes, false) => "Inode scan complete",
                    (DiskUnit::Inodes, true) => "Partial inode scan",
                };
                let summary = usage.total.map_or(coverage.to_owned(), |total| {
                    let amount = directory_amount(usage.unit, total);
                    match usage.unit {
                        DiskUnit::Space => format!("{coverage} · {amount} allocated"),
                        DiskUnit::Inodes => format!("{coverage} · {amount}"),
                    }
                });
                StackPanel::new().spacing(3.0).children((
                    caption(&summary),
                    match usage.timed_out {
                        Some(DiskBudget::Quick) => {
                            let ticket = self.ticket.clone();
                            StackPanel::new().spacing(3.0).children((
                                caption(
                                    "Reached the 3-second limit. Some directories may be missing.",
                                ),
                                Button::new()
                                    .on_click(ctx.callback(move |_| {
                                        message(Action::RetryLonger(ticket.clone()))
                                    }))
                                    .content("Retry for up to 20 seconds"),
                            ))
                        }
                        Some(DiskBudget::Extended) => {
                            caption("Reached the 20-second limit. Some directories may be missing.")
                                .into()
                        }
                        None => View::empty(),
                    },
                    if usage.directories.is_empty() && usage.timed_out.is_none() {
                        caption("No directories reported").into()
                    } else {
                        View::empty()
                    },
                    ItemsRepeater::new().virtual_source(rows.clone()),
                ))
            }
        };
        StackPanel::new().spacing(6.0).children((
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(3.0)
                .children((mounts, up, control)),
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.)
                .children((
                    TextBlock::new()
                        .text(path_label(&self.location.directory.display()))
                        .vertical_alignment(VerticalAlignment::Center)
                        .text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .spacing(3.)
                        .children((files, shell, watch)),
                )),
            switch,
            body,
        ))
    }
}

impl TerminalApp {
    pub(super) fn scan_health_spike(
        &mut self,
        connection: Connection,
        ctx: &ComponentContext<Self>,
    ) {
        let spike::Watch::Held(trigger) = self.health.spike else {
            return;
        };
        let Some(reading) = &self.health.reading else {
            return;
        };
        let Some((mount, unit)) = reading.snapshot.spike_mount(trigger.hit) else {
            return;
        };
        let location = Location {
            mount: MountKey::new(&reading.snapshot, mount),
            device_number: mount.device_number,
            root: mount.path.clone(),
            directory: mount.path.clone(),
            unit,
            from_spike: true,
        };
        self.start_disk_scan(connection, location, None, DiskBudget::Quick, ctx);
    }

    pub(super) fn health_disk_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let health = &self.health;
        if !health.open {
            return;
        }
        // The shell can still be connecting when a scan finishes. Keep
        // that result hidden until select_live verifies the transport.
        if let Action::Finished(job, result) = action {
            if let Some(scan) = self.health.disk_job(&job) {
                scan.phase = match result {
                    Ok(Listing::Directories(usage)) => scan.ready(usage, ctx.sender()),
                    Ok(Listing::Files(usage)) => Phase::Files(usage),
                    Err(error) => Phase::Failed(error),
                };
            }
            return;
        }
        let Some(connection) = health.connection else {
            return;
        };
        if let Some(active) = health.inline_scan_watch() {
            // Ignore queued clicks from the listing underneath the editor.
            if let Action::CancelWatch(ticket) = action
                && Arc::ptr_eq(active, &ticket)
            {
                self.health.edit_spike(spike::Edit::Cancel);
            }
            return;
        }
        let action = match action {
            Action::DeviceMounts {
                pane,
                generation,
                device,
            } => {
                if health.device_mounts.is_none()
                    && health.spike_scan().is_none()
                    && health.expanded[Resource::BlockIo as usize]
                    && connection == (Connection { pane, generation })
                    && self.profile_connection()
                        == Some(flame_graph::Connection { pane, generation })
                    && health.reading.as_ref().is_some_and(|reading| {
                        device.exists(&reading.snapshot)
                            && reading.mounts.for_device(device.number).is_some()
                    })
                {
                    self.health.disk = None;
                    self.health.device_mounts = Some(DeviceMounts {
                        device,
                        visit: Arc::new(()),
                    });
                }
                return;
            }
            Action::BackToDevices(visit) => {
                if health
                    .device_mounts
                    .as_ref()
                    .is_some_and(|scope| Arc::ptr_eq(&scope.visit, &visit))
                {
                    self.health.disk = None;
                    self.health.device_mounts = None;
                }
                return;
            }
            action => action,
        };
        let scope = if let Some(device) = &health.device_mounts {
            if !health
                .reading
                .as_ref()
                .is_some_and(|reading| device.available(&reading.snapshot))
            {
                return;
            }
            Some(device.number())
        } else if let Some(scan) = health.spike_scan() {
            scan.location.device_number
        } else if health.expanded[Resource::Disk as usize] {
            None
        } else {
            return;
        };
        let mut directories = None;
        let mut budget = DiskBudget::Quick;
        let location = match action {
            Action::Watch(ticket) => {
                if let Some(disk) = &health.disk
                    && disk.is_visit(&ticket)
                    && disk.can_watch(health)
                    && self.profile_connection() == health.spike_source()
                {
                    self.health
                        .open_scan_watch(disk.location.unit, disk.location.mount, ticket);
                }
                return;
            }
            Action::List {
                pane,
                generation,
                device,
                edit,
            } => {
                if scope == device
                    && connection == (Connection { pane, generation })
                    && health.has_mount_filter()
                    && let Some(reading) = &mut self.health.reading
                {
                    let list = match scope {
                        None => Some(&mut reading.mounts.all),
                        Some(number) => reading.mounts.devices.get_mut(&number),
                    };
                    if let Some(list) = list {
                        list.edit(edit, &reading.snapshot, ctx.sender());
                    }
                }
                return;
            }
            Action::Shell(ticket, origin, destination) => {
                // Use the exact path of this visit, never the prompt directory.
                // A shared scan can move to another shell while the menu is open.
                if health.saved.is_none()
                    && health.trace_draft.is_none()
                    && let Some(disk) = &health.disk
                    && disk.is_visit(&ticket)
                    && disk.location.device_number == scope
                    && let Some(directory) = disk.files_directory()
                    && self.can_reveal_health_path(connection)
                    && self.shared_ssh_origin() == Some(origin)
                {
                    self.open_on_ssh_connection(
                        destination,
                        origin,
                        Some(directory.to_owned()),
                        ctx,
                    );
                }
                return;
            }
            Action::Browse(ticket, file) => {
                if let Some(disk) = &health.disk
                    && Arc::ptr_eq(&ticket, &disk.ticket)
                    && disk.location.device_number == scope
                    && let Some(directory) = disk.files_directory()
                    && self.can_reveal_health_path(connection)
                {
                    let name = if let Some(index) = file {
                        let Phase::Files(usage) = &disk.phase else {
                            return;
                        };
                        let Some(name) = usage
                            .files
                            .get(index)
                            .and_then(|entry| files_name(directory, entry.path.as_bytes()))
                        else {
                            return;
                        };
                        Some(name.to_owned())
                    } else {
                        None
                    };
                    let action = FileAction::Reveal(
                        connection.pane,
                        connection.generation,
                        directory.into(),
                        name,
                    );
                    self.show_files_from_health(connection, action, ctx);
                }
                return;
            }
            Action::Mount {
                pane,
                generation,
                device_number,
                mount_id,
                path,
            } if health.has_mount_filter()
                && scope == device_number
                && connection == (Connection { pane, generation }) =>
            {
                let Some(reading) = &health.reading else {
                    return;
                };
                if !reading.mounts.listed(scope, mount_id) {
                    return;
                }
                let Some(mount) = reading.snapshot.mounts.iter().find(|mount| {
                    mount.id == mount_id
                        && mount.path == path
                        && scope.is_none_or(|number| mount.device_number == Some(number))
                }) else {
                    return;
                };
                Location {
                    mount: MountKey::new(&reading.snapshot, mount),
                    device_number,
                    root: path.clone(),
                    directory: path,
                    unit: DiskUnit::Space,
                    from_spike: false,
                }
            }
            Action::Mount { .. } => return,
            action => {
                let Some(disk) = self.health.disk.as_mut() else {
                    return;
                };
                match action {
                    Action::LargestFiles(ticket) if Arc::ptr_eq(&ticket, &disk.ticket) => {
                        let Phase::Ready { usage, .. } = &disk.phase else {
                            return;
                        };
                        directories = Some(usage.clone());
                        disk.location.clone()
                    }
                    Action::Directories(ticket, unit) if Arc::ptr_eq(&ticket, &disk.ticket) => {
                        if unit == disk.location.unit {
                            if let Some(usage) = disk.directories.take() {
                                disk.ticket = Arc::new(());
                                self.health.disk_revision =
                                    self.health.disk_revision.wrapping_add(1);
                                disk.revision = self.health.disk_revision;
                                disk.phase = disk.ready(usage, ctx.sender());
                            }
                            return;
                        }
                        Location {
                            unit,
                            ..disk.location.clone()
                        }
                    }
                    Action::Child(ticket, path)
                        if Arc::ptr_eq(&ticket, &disk.ticket)
                            && matches!(&disk.phase, Phase::Ready { usage, .. } if usage.directories.iter().any(|entry| entry.path == path)) =>
                    {
                        Location {
                            directory: path,
                            ..disk.location.clone()
                        }
                    }
                    Action::Up(ticket)
                        if Arc::ptr_eq(&ticket, &disk.ticket)
                            && disk.location.directory != disk.location.root =>
                    {
                        let Some(parent) = disk.location.directory.parent() else {
                            return;
                        };
                        Location {
                            directory: parent,
                            ..disk.location.clone()
                        }
                    }
                    Action::RetryLonger(ticket)
                        if Arc::ptr_eq(&ticket, &disk.ticket)
                            && matches!(&disk.phase, Phase::Ready { usage, .. } if usage.timed_out == Some(DiskBudget::Quick)) =>
                    {
                        budget = DiskBudget::Extended;
                        disk.location.clone()
                    }
                    Action::Retry(ticket)
                        if Arc::ptr_eq(&ticket, &disk.ticket) && !disk.scanning() =>
                    {
                        directories = disk.directories.clone();
                        disk.location.clone()
                    }
                    Action::Stop(ticket)
                        if Arc::ptr_eq(&ticket, &disk.ticket) && disk.scanning() =>
                    {
                        disk.phase = Phase::Stopped;
                        return;
                    }
                    Action::Mounts(ticket) if Arc::ptr_eq(&ticket, &disk.ticket) => {
                        self.health.disk = None;
                        return;
                    }
                    _ => return,
                }
            }
        };
        self.start_disk_scan(connection, location, directories, budget, ctx);
    }

    fn start_disk_scan(
        &mut self,
        connection: Connection,
        location: Location,
        directories: Option<Arc<DiskUsage>>,
        budget: DiskBudget,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(session) = self
            .triage_session()
            .filter(|session| session.pane_id == connection.pane)
        else {
            return;
        };
        let target = session.health_target(connection.generation);
        let ticket = Arc::new(());
        let (cancel, canceled) = oneshot::channel();
        let (mount_id, device_number, directory, unit) = (
            location.mount.id(),
            location.device_number,
            location.directory.clone(),
            location.unit,
        );
        self.health.pending = None;
        let files = directories.is_some();
        self.health.disk_revision = self.health.disk_revision.wrapping_add(1);
        self.health.disk = Some(Navigation {
            location,
            directories,
            ticket: Arc::new(()),
            revision: self.health.disk_revision,
            phase: Phase::Scanning {
                job: ticket.clone(),
                budget,
                _cancel: cancel,
            },
        });
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Disk scan worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target
                    .and_then(|target| {
                        if files {
                            return target
                                .disk_files_blocking(device_number, mount_id, directory, canceled)
                                .map(|files| Listing::Files(Arc::new(files)));
                        }
                        target
                            .disk_directories_with_budget_blocking(
                                device_number,
                                mount_id,
                                directory,
                                unit,
                                budget,
                                canceled,
                            )
                            .map(|dirs| Listing::Directories(Arc::new(dirs)))
                    })
                    .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inode_counts_are_exact_and_never_scaled_as_storage() {
        assert_eq!(directory_amount(DiskUnit::Space, 4096), "4.0 KiB");
        assert_eq!(directory_amount(DiskUnit::Inodes, 4096), "4096 inodes");
        assert_eq!(directory_amount(DiskUnit::Inodes, 1), "1 inode");
    }

    #[test]
    fn device_browser_is_private_while_connecting_and_retires_old_actions() {
        let mut panel = Panel::default();
        let focus = |panel: &mut Panel, pane, transport| {
            panel.select_live(
                Connection {
                    pane,
                    generation: 1,
                },
                "same@host:22".into(),
                transport,
            );
        };
        focus(&mut panel, 5, 10);
        let device = Device {
            number: (8, 3),
            sequence: 23,
            name: b"sda3".to_vec(),
        };
        let old = Arc::new(());
        panel.device_mounts = Some(DeviceMounts {
            device: device.clone(),
            visit: old.clone(),
        });
        panel.suspend_live();
        assert!(panel.device_mounts.is_none());
        assert!(matches!(panel.suspended_view, Some(SharedView::Disk(_))));
        focus(&mut panel, 6, 10);
        let restored = panel.device_mounts.as_ref().unwrap();
        assert_eq!(restored.device, device);
        assert!(!Arc::ptr_eq(&old, &restored.visit));
        focus(&mut panel, 5, 10);
        assert_eq!(panel.device_mounts.as_ref().unwrap().device, device);
        panel.suspend_live();
        focus(&mut panel, 7, 11);
        assert!(panel.device_mounts.is_none() && panel.suspended_view.is_none());
        focus(&mut panel, 5, 10);
        assert!(panel.device_mounts.is_none());
    }

    #[test]
    fn file_reveal_is_limited_to_an_exact_direct_child() {
        assert_eq!(files_name("/", b"/boot.log"), Some("boot.log"));
        assert_eq!(
            files_name("/log files", "/log files/雪 #1".as_bytes()),
            Some("雪 #1")
        );
        for path in [
            b"/logs/other/nested".as_slice(),
            b"/logs2/name",
            b"/logs/../name",
            b"/logs/\xff",
            b"/logs/one\ntwo",
            b"/logs/a\\b",
            b"/logs/",
        ] {
            assert_eq!(files_name("/logs", path), None);
        }
        assert_eq!(files_name("/", b"/"), None);
    }

    #[test]
    fn sftp_requires_an_exact_unambiguous_scan_path() {
        for path in ["/", "/data archive/logs", "/var/log/雪 'daily'"] {
            assert_eq!(files_path(path.as_bytes()), Some(path));
        }
        for path in [
            "relative", "/a/../b", "/a/./b", "/a//b", "/a/", "/a\\b", "/a\tb", "/a\nb",
        ] {
            assert_eq!(files_path(path.as_bytes()), None);
        }
        assert_eq!(files_path(b"/a/\xff"), None);
    }
}
