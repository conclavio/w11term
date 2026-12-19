use super::*;
use w11term::ssh::health::{BlockIoSample, BlockIoUsage, NamedBlockDevice};

const UNAVAILABLE: &str = "Device counters unavailable";

struct Row {
    id: disk::Device,
    name: String,
    usage: Option<BlockIoUsage>,
    in_flight: u32,
    mounted: bool,
}

impl Row {
    fn activity(&self) -> Option<(u8, u128)> {
        self.usage.map(|usage| {
            (
                usage.busy_percent,
                u128::from(usage.read_bytes_per_second) + u128::from(usage.write_bytes_per_second),
            )
        })
    }

    fn view(
        &self,
        connection: flame_graph::Connection,
        history: Option<(&resource_history::Window, View)>,
        can_inspect: bool,
        sender: &LocalSender<Message>,
    ) -> View {
        let queue = format!("{} in flight", self.in_flight);
        let (activity, rate) = match self.usage {
            Some(usage) => {
                let rates = format!(
                    "Read {}/s · Write {}/s",
                    bytes(usage.read_bytes_per_second),
                    bytes(usage.write_bytes_per_second)
                );
                (
                    format!("{}% busy · {queue}", usage.busy_percent),
                    caption(&rates)
                        .automation_name(format!("{} · {rates}", self.name))
                        .into(),
                )
            }
            None => (format!("Measuring I/O… · {queue}"), View::empty()),
        };
        let metrics = StackPanel::new().spacing(2.0).children((
            caption(&self.name),
            caption(&activity).automation_name(format!("{} · {activity}", self.name)),
            rate,
            self.usage
                .filter(|usage| usage.timing.has_values())
                .map_or_else(View::empty, |usage| {
                    let text = usage.timing.summary();
                    caption(&text)
                        .automation_name(format!("{} · {text}", self.name))
                        .into()
                }),
        ));
        let mounts = if self.mounted {
            let device = self.id.clone();
            let label = format!("Browse mountpoints for {}", self.name);
            title_tools::button(&label)
                .width(32.0)
                .height(32.0)
                .on_click(sender.callback(move |_| {
                    Message::Health(Action::Disk(disk::Action::DeviceMounts {
                        pane: connection.pane,
                        generation: connection.generation,
                        device: device.clone(),
                    }))
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e8b7}")
                        .tooltip_with(title_tools::below(label)),
                )
        } else {
            View::empty()
        };
        let verb = if history.is_some() { "Hide" } else { "Show" };
        let label = format!("{verb} history for {}", self.name);
        let id = self.id.clone();
        let toggle = title_tools::button(&label)
            .width(32.0)
            .height(32.0)
            .on_click(sender.callback(move |_| {
                Message::Health(Action::ToggleDiskHistory(connection, id.clone()))
            }))
            .content(
                FontIcon::new()
                    .glyph("\u{e81c}")
                    .tooltip_with(title_tools::below(label)),
            );
        StackPanel::new().spacing(4.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(5.0)
                .children((
                    metrics,
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .grid_column(1)
                        .spacing(5.0)
                        .children((
                            toggle,
                            history
                                .as_ref()
                                .map_or_else(View::empty, |(_, review)| review.clone()),
                            mounts,
                        )),
                )),
            history.map_or_else(View::empty, |(window, _)| {
                let links =
                    can_inspect.then(|| resource_history::Links::new(window, connection, sender));
                window.block_overview(&self.id, &self.name, links)
            }),
        ))
    }
}

pub(super) struct Rows {
    revision: u64,
    data: Rc<[Row]>,
    summary: String,
}

impl Rows {
    pub(super) fn new(
        sample: &BlockIoSample,
        mounts: &disk::MountRows,
        previous: Option<&Reading>,
    ) -> Self {
        let previous_sample = previous.and_then(|reading| reading.snapshot.block_io.as_ref());
        let mut devices: Vec<_> = sample
            .readings(previous_sample)
            .map(|reading| Row {
                id: disk::Device {
                    number: reading.identifier,
                    sequence: reading.sequence,
                    name: reading.name.to_vec(),
                },
                name: diagnostics::safe_text(&String::from_utf8_lossy(reading.name)),
                usage: reading.usage,
                in_flight: reading.in_flight,
                mounted: mounts.for_device(reading.identifier).is_some(),
            })
            .collect();
        devices.sort_by(|left, right| {
            right
                .activity()
                .cmp(&left.activity())
                .then_with(|| left.name.cmp(&right.name))
                .then_with(|| left.id.cmp(&right.id))
        });
        let label = if devices.len() == 1 {
            "device"
        } else {
            "devices"
        };
        let mut summary = format!("{} {label}", devices.len());
        if let Some(usage) = devices.first().and_then(|row| row.usage) {
            summary.push_str(&format!(" · Busiest {}%", usage.busy_percent));
        }
        if sample.partial {
            summary.push_str(" · Partial");
        }
        let revision = previous
            .and_then(|reading| reading.block_io.as_ref())
            .map_or(0, |before| {
                let changed = before
                    .data
                    .iter()
                    .map(|row| &row.id)
                    .ne(devices.iter().map(|row| &row.id));
                before.revision.wrapping_add(u64::from(changed))
            });
        Self {
            revision,
            data: devices.into(),
            summary,
        }
    }

    pub(super) fn contains(&self, id: &disk::Device) -> bool {
        self.data.iter().any(|row| &row.id == id)
    }

    pub(super) fn measurements(
        &self,
    ) -> impl Iterator<Item = (&disk::Device, BlockIoUsage)> + Clone {
        self.data
            .iter()
            .filter_map(|row| row.usage.map(|usage| (&row.id, usage)))
    }

    fn source(
        &self,
        connection: flame_graph::Connection,
        selected: Option<(disk::Device, View)>,
        history: resource_history::Window,
        can_inspect: bool,
        sender: LocalSender<Message>,
    ) -> VirtualSource {
        let keys = self.data.clone();
        let data = self.data.clone();
        VirtualSource::new(
            self.revision,
            data.len(),
            move |index| {
                let id = &keys[index].id;
                let (major, minor) = id.number;
                format!("{major}:{minor}:{}:{:?}", id.sequence, id.name)
            },
            move |index| {
                let row = &data[index];
                let history = selected
                    .as_ref()
                    .filter(|(id, _)| *id == row.id)
                    .map(|(_, button)| (&history, button.clone()));
                row.view(connection, history, can_inspect, &sender)
            },
        )
    }
}

pub(super) fn summary(rows: Option<&Rows>) -> &str {
    rows.map_or(UNAVAILABLE, |rows| &rows.summary)
}

impl Panel {
    pub(super) fn inspected_block_device(&self) -> Option<NamedBlockDevice> {
        if self.inventory.is_some()
            || self.processes.is_some()
            || self.device_mounts.is_some()
            || !self.expanded[Resource::BlockIo as usize]
        {
            return None;
        }
        let id = self.disk_history.as_ref()?;
        if !self.reading.as_ref()?.block_io.as_ref()?.contains(id) {
            return None;
        }
        NamedBlockDevice::new(std::str::from_utf8(&id.name).ok()?, id.number, id.sequence)
    }
}

pub(super) fn view(
    reading: &Reading,
    app: &TerminalApp,
    can_inspect: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let panel = &app.health;
    let sender = ctx.sender();
    let (Some(rows), Some(Connection { pane, generation })) = (&reading.block_io, panel.connection)
    else {
        return caption("This Linux host did not report block device counters.").into();
    };
    if rows.data.is_empty() {
        return caption("This sample contains no block devices.").into();
    }
    let connection = flame_graph::Connection { pane, generation };
    let label = "Rank processes by storage I/O";
    let rank = title_tools::button(label)
        .width(32.0)
        .height(32.0)
        .grid_column(1)
        .on_click(sender.callback(move |_| {
            Message::Health(Action::Processes(process_list::Action::OpenStorage(
                connection,
            )))
        }))
        .content(
            FontIcon::new()
                .glyph("\u{e9d2}")
                .tooltip_with(title_tools::below(label)),
        );
    StackPanel::new().spacing(5.0).children((
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                caption("Activity since the previous sample")
                    .vertical_alignment(VerticalAlignment::Center),
                rank,
            )),
        ItemsRepeater::new().virtual_source(rows.source(
            connection,
            panel.disk_history.clone().map(|id| {
                let review = panel
                    .inspected_block_device()
                    .map_or_else(View::empty, |device| {
                        process_tools::checks_button(
                            app,
                            ctx,
                            "Review disk checks in SSH scratchpad",
                            "Review queue settings and a one-second I/O sample.",
                            true,
                            move |origin| {
                                Message::Health(Action::CheckBlockDevice(origin, device.clone()))
                            },
                        )
                    });
                (id, review)
            }),
            reading.history.clone(),
            can_inspect,
            sender,
        )),
    ))
}

impl TerminalApp {
    pub(super) fn toggle_disk_history(
        &mut self,
        source: flame_graph::Connection,
        id: disk::Device,
    ) {
        let panel = &mut self.health;
        if panel.resource_is_open(Resource::BlockIo, source)
            && panel
                .reading
                .as_ref()
                .and_then(|reading| reading.block_io.as_ref())
                .is_some_and(|rows| rows.contains(&id))
        {
            panel.disk_history = (panel.disk_history.as_ref() != Some(&id)).then_some(id);
            panel.prefer_disk_checks = true;
        }
    }
}
