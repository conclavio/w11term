use super::*;
use w11term::ssh::health::{BlockIoSample, BlockIoUsage};

const UNAVAILABLE: &str = "Device counters unavailable";

struct Row {
    key: u64,
    name: String,
    usage: Option<BlockIoUsage>,
    in_flight: u32,
    mounted: Option<disk::Device>,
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

    fn view(&self, connection: Connection, sender: &LocalSender<Message>) -> View {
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
        ));
        let Some(device) = self.mounted.clone() else {
            return metrics;
        };
        let label = format!("Browse mountpoints for {}", self.name);
        Grid::new()
            .columns([GridLength::STAR, GridLength::Pixel(32.0)])
            .column_spacing(5.0)
            .children((
                metrics,
                title_tools::button(&label)
                    .grid_column(1)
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
                    ),
            ))
    }
}

pub(super) struct Rows {
    keys: Rc<[u64]>,
    source: VirtualSource,
    summary: String,
}

impl Rows {
    pub(super) fn new(
        sample: &BlockIoSample,
        mounts: &disk::MountRows,
        previous: Option<&Reading>,
        connection: Connection,
        sender: LocalSender<Message>,
    ) -> Self {
        let previous_sample = previous.and_then(|reading| reading.snapshot.block_io.as_ref());
        let mut devices: Vec<_> = sample
            .readings(previous_sample)
            .map(|reading| {
                let (major, minor) = reading.identifier;
                Row {
                    key: (u64::from(major) << 32) | u64::from(minor),
                    name: diagnostics::safe_text(&String::from_utf8_lossy(reading.name)),
                    usage: reading.usage,
                    in_flight: reading.in_flight,
                    mounted: mounts.for_device(reading.identifier).map(|_| disk::Device {
                        number: reading.identifier,
                        sequence: reading.sequence,
                        name: reading.name.to_vec(),
                    }),
                }
            })
            .collect();
        devices.sort_by(|left, right| {
            right
                .activity()
                .cmp(&left.activity())
                .then_with(|| left.name.cmp(&right.name))
                .then(left.key.cmp(&right.key))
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
        let keys: Rc<[u64]> = devices.iter().map(|row| row.key).collect();
        let revision = previous
            .and_then(|reading| reading.block_io.as_ref())
            .map_or(0, |before| {
                before
                    .source
                    .key_revision()
                    .wrapping_add(u64::from(before.keys != keys))
            });
        let source_keys = keys.clone();
        let source = VirtualSource::new(
            revision,
            devices.len(),
            move |index| source_keys[index],
            move |index| devices[index].view(connection, &sender),
        );
        Self {
            keys,
            source,
            summary,
        }
    }
}

pub(super) fn summary(rows: Option<&Rows>) -> &str {
    rows.map_or(UNAVAILABLE, |rows| &rows.summary)
}

pub(super) fn view(rows: Option<&Rows>) -> View {
    let Some(rows) = rows else {
        return caption("This Linux host did not report block device counters.").into();
    };
    if rows.source.is_empty() {
        return caption("This sample contains no block devices.").into();
    }
    StackPanel::new().spacing(5.0).children((
        caption("Activity since the previous sample"),
        ItemsRepeater::new().virtual_source(rows.source.clone()),
    ))
}
