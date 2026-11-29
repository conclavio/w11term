use super::*;
use w11term::{control::PacketCaptureOptions, ssh::health::NetworkSample};

pub(super) fn summary(sample: Option<&NetworkSample>) -> String {
    let Some(sample) = sample else {
        return "Network counters unavailable".into();
    };
    let count = sample.names().len();
    let label = if count == 1 {
        "interface"
    } else {
        "interfaces"
    };
    let coverage = if sample.partial { " · Partial" } else { "" };
    format!("{count} {label}{coverage}")
}

struct Row {
    key: String,
    name: String,
    rates: String,
    capture_name: Option<String>,
}

pub(super) struct Rows {
    revision: u64,
    data: Rc<[Row]>,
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
        let data = sample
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
                    capture_name: std::str::from_utf8(raw_name)
                        .ok()
                        .filter(|name| is_named_interface(name))
                        .map(str::to_owned),
                }
            })
            .collect();
        Self { revision, data }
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
        let summary = StackPanel::new().spacing(2.0).children((
            caption(&self.name),
            caption(&self.rates).automation_name(format!("{} · {}", self.name, self.rates)),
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
        caption("Receive and transmit rates since the previous sample"),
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
