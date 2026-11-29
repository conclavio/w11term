use super::*;
use w11term::ssh::health::{DiskUsage, Mount, RemotePath};

pub enum Action {
    Mount {
        pane: u64,
        generation: u64,
        mount_id: u32,
        path: RemotePath,
    },
    Child(Arc<()>, RemotePath),
    Up(Arc<()>),
    Retry(Arc<()>),
    Stop(Arc<()>),
    Mounts(Arc<()>),
    Finished(Arc<()>, Result<Box<DiskUsage>, String>),
}

#[derive(Clone)]
struct Location {
    mount_id: u32,
    root: RemotePath,
    directory: RemotePath,
}

pub(super) struct Navigation {
    location: Location,
    ticket: Arc<()>,
    revision: u64,
    phase: Phase,
}

enum Phase {
    Scanning {
        _cancel: oneshot::Sender<()>,
    },
    Stopped,
    Failed(String),
    Ready {
        usage: Arc<DiskUsage>,
        rows: VirtualSource,
    },
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::Disk(action))
}

fn path_label(path: &str) -> String {
    diagnostics::safe_text(path).replace('\t', "\\t")
}

pub(super) fn mount_rows(
    mounts: &[Mount],
    old: Option<&VirtualSource>,
    connection: Connection,
    sender: LocalSender<Message>,
) -> VirtualSource {
    let mounts: Vec<_> = mounts
        .iter()
        .map(|mount| {
            let label = path_label(&mount.path.display());
            let filesystem = diagnostics::safe_text(&mount.filesystem);
            let size = mount.space.as_ref().map_or(filesystem.clone(), |space| {
                format!(
                    "{filesystem} · {} free of {}",
                    bytes(space.available),
                    bytes(space.total)
                )
            });
            (mount.id, mount.path.clone(), label, size)
        })
        .collect();
    let len = mounts.len();
    let revision = old.map_or(0, |old| {
        old.key_revision().wrapping_add(u64::from(old.len() != len))
    });
    VirtualSource::new(
        revision,
        len,
        |index| index.to_string(),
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
    pub(super) fn scanning(&self) -> bool {
        matches!(self.phase, Phase::Scanning { .. })
    }

    pub(super) fn mount_exists(&self, mounts: &[Mount]) -> bool {
        mounts
            .iter()
            .any(|mount| mount.id == self.location.mount_id && mount.path == self.location.root)
    }

    fn apply(&mut self, result: Result<Box<DiskUsage>, String>, sender: LocalSender<Message>) {
        self.phase = match result {
            Ok(usage) => {
                let usage: Arc<DiskUsage> = Arc::from(usage);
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
                            &bytes(directory.allocated_bytes),
                            sender.callback(move |_| {
                                message(Action::Child(ticket.clone(), path.clone()))
                            }),
                        )
                    },
                );
                Phase::Ready { usage, rows }
            }
            Err(error) => Phase::Failed(error),
        };
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let ticket = self.ticket.clone();
        let mounts = Button::new()
            .style(ButtonStyle::Subtle)
            .on_click(ctx.callback(move |_| message(Action::Mounts(ticket.clone()))))
            .content("Mounts");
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
        let body: View = match &self.phase {
            Phase::Scanning { .. } => caption("Scanning allocated disk space…").into(),
            Phase::Stopped => caption("Disk scan stopped").into(),
            Phase::Failed(error) => caption(&triage::display_output(error)).into(),
            Phase::Ready { usage, rows } => {
                let coverage = if usage.partial {
                    "Partial disk scan"
                } else {
                    "Disk scan complete"
                };
                let summary = usage.total.map_or(coverage.to_owned(), |total| {
                    format!("{coverage} · {} allocated", bytes(total))
                });
                let description = if usage.directories.is_empty() {
                    "No directories reported"
                } else {
                    "Largest directories"
                };
                StackPanel::new().spacing(3.0).children((
                    caption(&summary),
                    TextBlock::new().text(description),
                    ItemsRepeater::new().virtual_source(rows.clone()),
                ))
            }
        };
        StackPanel::new().spacing(6.0).children((
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(3.0)
                .children((mounts, up, control)),
            TextBlock::new()
                .text(path_label(&self.location.directory.display()))
                .text_wrapping(TextWrapping::Wrap),
            body,
        ))
    }
}

impl TerminalApp {
    pub(super) fn health_disk_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let health = &self.health;
        if !health.open || !health.expanded[Resource::Disk as usize] {
            return;
        }
        let Some(connection) = health.connection else {
            return;
        };
        let location = match action {
            Action::Mount {
                pane,
                generation,
                mount_id,
                path,
            } if connection == (Connection { pane, generation })
                && health.reading.as_ref().is_some_and(|reading| {
                    reading
                        .snapshot
                        .mounts
                        .iter()
                        .any(|mount| mount.id == mount_id && mount.path == path)
                }) =>
            {
                Location {
                    mount_id,
                    root: path.clone(),
                    directory: path,
                }
            }
            Action::Mount { .. } => return,
            action => {
                let Some(disk) = self.health.disk.as_mut() else {
                    return;
                };
                match action {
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
                    Action::Retry(ticket)
                        if Arc::ptr_eq(&ticket, &disk.ticket) && !disk.scanning() =>
                    {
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
                    Action::Finished(ticket, result)
                        if Arc::ptr_eq(&ticket, &disk.ticket) && disk.scanning() =>
                    {
                        disk.apply(result, ctx.sender());
                        return;
                    }
                    _ => return,
                }
            }
        };
        let Some(session) = self
            .triage_session()
            .filter(|session| session.pane_id == connection.pane)
        else {
            return;
        };
        let target = session.health_target(connection.generation);
        let ticket = Arc::new(());
        let (cancel, canceled) = oneshot::channel();
        let (mount_id, directory) = (location.mount_id, location.directory.clone());
        self.health.pending = None;
        self.health.disk_revision = self.health.disk_revision.wrapping_add(1);
        self.health.disk = Some(Navigation {
            location,
            ticket: ticket.clone(),
            revision: self.health.disk_revision,
            phase: Phase::Scanning { _cancel: cancel },
        });
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Disk scan worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target
                    .and_then(|target| target.disk_usage_blocking(mount_id, directory, canceled))
                    .map(Box::new)
                    .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }
}
