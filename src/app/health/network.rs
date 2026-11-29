use super::*;
use w11term::{
    control::PacketCaptureOptions,
    ssh::health::{NetworkSample, PacketProblemReading, PacketProblems},
};

pub(super) fn summary(reading: &Reading) -> String {
    let (Some(sample), Some(rows)) = (&reading.snapshot.network, &reading.network) else {
        return "Network counters unavailable".into();
    };
    let count = rows.data.len();
    let label = if count == 1 {
        "interface"
    } else {
        "interfaces"
    };
    let coverage = if sample.partial { " · Partial" } else { "" };
    if rows.with_problems != 0 {
        format!(
            "{count} {label}{coverage} · {} with errors or drops",
            rows.with_problems
        )
    } else {
        format!("{count} {label}{coverage}")
    }
}

struct Row {
    key: String,
    name: String,
    rates: String,
    problems: PacketProblemReading,
    capture_name: Option<String>,
}

pub(super) struct Rows {
    revision: u64,
    data: Rc<[Row]>,
    with_problems: usize,
}

impl Rows {
    pub(super) fn new(sample: &NetworkSample, previous: Option<&Reading>) -> Self {
        let prior_sample = previous.and_then(|reading| reading.snapshot.network.as_ref());
        let revision = previous
            .and_then(|reading| reading.network.as_ref())
            .map_or(0, |rows| {
                let changed = prior_sample.is_none_or(|prior| prior.names().ne(sample.names()));
                rows.revision.wrapping_add(u64::from(changed))
            });
        let data: Rc<[Row]> = sample
            .names()
            .map(|raw_name| {
                let name = diagnostics::safe_text(&String::from_utf8_lossy(raw_name));
                let rates = prior_sample
                    .and_then(|prior| sample.rates(prior, raw_name))
                    .map_or_else(
                        || "Measuring traffic…".into(),
                        |(receive, transmit)| {
                            format!("RX {}/s · TX {}/s", bytes(receive), bytes(transmit))
                        },
                    );
                Row {
                    key: format!("{raw_name:?}"),
                    name,
                    rates,
                    problems: sample.packet_problems(prior_sample, raw_name),
                    capture_name: std::str::from_utf8(raw_name)
                        .ok()
                        .filter(|name| is_named_interface(name))
                        .map(str::to_owned),
                }
            })
            .collect();
        let with_problems = data
            .iter()
            .filter(|row| {
                matches!(
                    row.problems,
                    PacketProblemReading::Counted(counts) if counts != PacketProblems::default()
                )
            })
            .count();
        Self {
            revision,
            data,
            with_problems,
        }
    }

    fn source(
        &self,
        source: flame_graph::Connection,
        capture_idle: bool,
        sender: LocalSender<Message>,
    ) -> VirtualSource {
        let keys = self.data.clone();
        let data = self.data.clone();
        VirtualSource::new(
            self.revision,
            data.len(),
            move |index| keys[index].key.clone(),
            move |index| data[index].view(source, capture_idle, &sender),
        )
    }
}

impl Row {
    fn view(
        &self,
        source: flame_graph::Connection,
        capture_idle: bool,
        sender: &LocalSender<Message>,
    ) -> View {
        let problems = match self.problems {
            PacketProblemReading::Unavailable => "Packet counters unavailable".into(),
            PacketProblemReading::Measuring => "Measuring errors and drops…".into(),
            PacketProblemReading::Counted(counts) if counts == PacketProblems::default() => {
                "No errors or drops".into()
            }
            PacketProblemReading::Counted(counts) => format!(
                "RX errors {}, drops {} · TX errors {}, drops {}",
                counts.receive_errors,
                counts.receive_drops,
                counts.transmit_errors,
                counts.transmit_drops
            ),
        };
        let summary = StackPanel::new().spacing(2.0).children((
            caption(&self.name),
            caption(&self.rates).automation_name(format!("{} · {}", self.name, self.rates)),
            caption(&problems).automation_name(format!("{} · {problems}", self.name)),
        ));
        let Some(name) = self.capture_name.clone() else {
            return summary;
        };
        let label = format!("Capture packets on {name}");
        Grid::new()
            .columns([GridLength::STAR, GridLength::Pixel(32.0)])
            .column_spacing(5.0)
            .children((
                summary,
                title_tools::button(&label)
                    .width(32.0)
                    .height(32.0)
                    .grid_column(1)
                    .is_enabled(capture_idle)
                    .on_click(sender.callback(move |_| {
                        Message::Health(Action::CaptureInterface(source, name.clone()))
                    }))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e968}")
                            .tooltip_with(title_tools::below(label)),
                    ),
            ))
    }
}

fn is_named_interface(name: &str) -> bool {
    // tcpdump treats "any" and device numbers as selectors rather than literal interfaces.
    name != "any"
        && !name.bytes().all(|byte| byte.is_ascii_digit())
        && PacketCaptureOptions::supports_interface(name)
}

pub(super) fn view(
    reading: &Reading,
    connection: Option<Connection>,
    capture_idle: bool,
    sender: LocalSender<Message>,
) -> View {
    let (Some(rows), Some(Connection { pane, generation })) = (&reading.network, connection) else {
        return caption("This Linux host did not report network counters.").into();
    };
    if rows.data.is_empty() {
        return caption("This sample contains no interface readings.").into();
    }
    let source = flame_graph::Connection { pane, generation };
    StackPanel::new().spacing(5.0).children((
        caption("Traffic rates and packet counts since the previous sample"),
        ItemsRepeater::new().virtual_source(rows.source(source, capture_idle, sender)),
    ))
}

impl TerminalApp {
    pub(super) fn capture_health_interface(
        &mut self,
        source: flame_graph::Connection,
        name: String,
    ) {
        if self.health.open
            && self.health.inventory.is_none()
            && self.health.processes.is_none()
            && self.health.device_mounts.is_none()
            && self.health.expanded[Resource::Network as usize]
            && self.health.connection
                == Some(Connection {
                    pane: source.pane,
                    generation: source.generation,
                })
            && is_named_interface(&name)
            && self
                .health
                .reading
                .as_ref()
                .and_then(|reading| reading.snapshot.network.as_ref())
                .is_some_and(|sample| sample.names().any(|raw| raw == name.as_bytes()))
        {
            self.open_health_packet_capture(source, name);
        }
    }
}
