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

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct InterfaceId {
    pub(super) name: Arc<[u8]>,
    pub(super) index: u32,
}

struct Row {
    id: InterfaceId,
    name: String,
    rates: Option<(u64, u64)>,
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
                let changed =
                    prior_sample.is_none_or(|prior| prior.identities().ne(sample.identities()));
                rows.revision.wrapping_add(u64::from(changed))
            });
        let data: Rc<[Row]> = sample
            .identities()
            .map(|(raw_name, index)| {
                let name = diagnostics::safe_text(&String::from_utf8_lossy(raw_name));
                Row {
                    id: InterfaceId {
                        name: raw_name.into(),
                        index,
                    },
                    name,
                    rates: prior_sample.and_then(|prior| sample.rates(prior, raw_name)),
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

    pub(super) fn contains(&self, id: &InterfaceId) -> bool {
        self.data.binary_search_by(|row| row.id.cmp(id)).is_ok()
    }

    pub(super) fn measurements(&self) -> impl Iterator<Item = (&InterfaceId, (u64, u64))> + Clone {
        self.data
            .iter()
            .filter_map(|row| row.rates.map(|rates| (&row.id, rates)))
    }

    fn source(
        &self,
        source: flame_graph::Connection,
        capture_idle: bool,
        selected_history: Option<InterfaceId>,
        window: resource_history::Window,
        sender: LocalSender<Message>,
    ) -> VirtualSource {
        let keys = self.data.clone();
        let data = self.data.clone();
        VirtualSource::new(
            self.revision,
            data.len(),
            move |index| {
                let id = &keys[index].id;
                format!("{:?}:{}", id.name, id.index)
            },
            move |index| {
                let row = &data[index];
                let history = (selected_history.as_ref() == Some(&row.id)).then_some(&window);
                row.view(source, capture_idle, history, &sender)
            },
        )
    }
}

impl Row {
    fn view(
        &self,
        source: flame_graph::Connection,
        capture_idle: bool,
        history: Option<&resource_history::Window>,
        sender: &LocalSender<Message>,
    ) -> View {
        let rates = self.rates.map_or_else(
            || "Measuring traffic…".into(),
            |(receive, transmit)| format!("RX {}/s · TX {}/s", bytes(receive), bytes(transmit)),
        );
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
            caption(&rates).automation_name(format!("{} · {rates}", self.name)),
            caption(&problems).automation_name(format!("{} · {problems}", self.name)),
        ));
        let capture = self.capture_name.clone().map(|name| {
            let label = format!("Capture packets on {name}");
            title_tools::button(&label)
                .width(32.0)
                .height(32.0)
                .is_enabled(capture_idle)
                .on_click(sender.callback(move |_| {
                    Message::Health(Action::CaptureInterface(source, name.clone()))
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e968}")
                        .tooltip_with(title_tools::below(label)),
                )
        });
        let verb = if history.is_some() { "Hide" } else { "Show" };
        let label = format!("{verb} history for {}", self.name);
        let id = self.id.clone();
        let buttons = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .grid_column(1)
            .spacing(5.0)
            .children((
                title_tools::button(&label)
                    .width(32.0)
                    .height(32.0)
                    .on_click(sender.callback(move |_| {
                        Message::Health(Action::ToggleNetworkHistory(source, id.clone()))
                    }))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e81c}")
                            .tooltip_with(title_tools::below(label)),
                    ),
                capture.unwrap_or_else(View::empty),
            ));
        StackPanel::new().spacing(4.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(5.0)
                .children((summary, buttons)),
            history.map_or_else(View::empty, |window| {
                window.network_overview(&self.id, &self.name)
            }),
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
    panel: &Panel,
    capture_idle: bool,
    sender: LocalSender<Message>,
) -> View {
    let (Some(rows), Some(Connection { pane, generation })) = (&reading.network, panel.connection)
    else {
        return caption("This Linux host did not report network counters.").into();
    };
    if rows.data.is_empty() {
        return caption("This sample contains no interface readings.").into();
    }
    let source = flame_graph::Connection { pane, generation };
    StackPanel::new().spacing(5.0).children((
        caption("Traffic rates and packet counts since the previous sample"),
        ItemsRepeater::new().virtual_source(rows.source(
            source,
            capture_idle,
            panel.network_history.clone(),
            reading.history.clone(),
            sender,
        )),
    ))
}

impl TerminalApp {
    pub(super) fn toggle_network_history(
        &mut self,
        source: flame_graph::Connection,
        id: InterfaceId,
    ) {
        let panel = &mut self.health;
        if panel.open
            && panel.saved.is_none()
            && panel.inventory.is_none()
            && panel.processes.is_none()
            && panel.disk.is_none()
            && panel.device_mounts.is_none()
            && panel.expanded[Resource::Network as usize]
            && panel.connection
                == Some(Connection {
                    pane: source.pane,
                    generation: source.generation,
                })
            && panel
                .reading
                .as_ref()
                .and_then(|reading| reading.network.as_ref())
                .is_some_and(|rows| rows.contains(&id))
        {
            panel.network_history = (panel.network_history.as_ref() != Some(&id)).then_some(id);
        }
    }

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
