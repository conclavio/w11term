use super::*;
use std::num::NonZeroU32;
use w11term::{
    control::PacketCaptureOptions,
    ssh::health::{NamedInterface, NetworkSample, PacketProblemReading, PacketProblems},
};

pub(super) fn summary(reading: &Reading) -> String {
    let (Some(sample), Some(rows)) = (&reading.snapshot.network, &reading.network) else {
        return if reading.network_peak.is_some() {
            "Counters unavailable · Recent errors or drops".into()
        } else {
            "Network counters unavailable".into()
        };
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
    } else if reading.network_peak.is_some() {
        format!("{count} {label}{coverage} · Recent errors or drops")
    } else {
        format!("{count} {label}{coverage}")
    }
}

pub use w11term::ssh::health::saved::history::InterfaceId;

#[derive(Clone, Copy)]
pub(super) struct Interval {
    pub(super) rates: (u64, u64),
    pub(super) problems: PacketProblemReading,
}

struct Row {
    id: InterfaceId,
    name: String,
    rates: Option<(u64, u64)>,
    problems: PacketProblemReading,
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

    pub(super) fn measurements(&self) -> impl Iterator<Item = (&InterfaceId, Interval)> + Clone {
        self.data.iter().filter_map(|row| {
            Some((
                &row.id,
                Interval {
                    rates: row.rates?,
                    problems: row.problems,
                },
            ))
        })
    }

    fn source(
        &self,
        source: flame_graph::Connection,
        capture_idle: bool,
        selected_history: Option<(InterfaceId, View)>,
        window: resource_history::Window,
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
                format!("{:?}:{}", id.name, id.index)
            },
            move |index| {
                let row = &data[index];
                let history = selected_history
                    .as_ref()
                    .filter(|(id, _)| *id == row.id)
                    .map(|(_, button)| (&window, button.clone()));
                row.view(source, capture_idle, history, can_inspect, &sender)
            },
        )
    }
}

impl Row {
    fn view(
        &self,
        source: flame_graph::Connection,
        capture_idle: bool,
        history: Option<(&resource_history::Window, View)>,
        can_inspect: bool,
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
        let capture = capture_target(&self.id).map(|(name, _)| {
            let id = self.id.clone();
            let label = format!("Capture packets on {name}");
            title_tools::button(&label)
                .width(32.0)
                .height(32.0)
                .is_enabled(capture_idle)
                .on_click(sender.callback(move |_| {
                    Message::Health(Action::CaptureInterface(source, id.clone()))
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
                history
                    .as_ref()
                    .map_or_else(View::empty, |(_, review)| review.clone()),
                capture.unwrap_or_else(View::empty),
            ));
        StackPanel::new().spacing(4.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(5.0)
                .children((summary, buttons)),
            history.map_or_else(View::empty, |(window, _)| {
                let links =
                    can_inspect.then(|| resource_history::Links::new(window, source, sender));
                window.network_overview(&self.id, &self.name, links)
            }),
        ))
    }
}

pub(super) fn capture_target(id: &InterfaceId) -> Option<(&str, NonZeroU32)> {
    let index = NonZeroU32::new(id.index)?;
    let name = std::str::from_utf8(&id.name).ok()?;
    PacketCaptureOptions::supports_named_interface(name).then_some((name, index))
}

impl Panel {
    pub(super) fn inspected_interface(&self) -> Option<NamedInterface> {
        if self.inventory.is_some()
            || self.processes.is_some()
            || self.device_mounts.is_some()
            || !self.expanded[Resource::Network as usize]
        {
            return None;
        }
        let id = self.network_history.as_ref()?;
        if !self.reading.as_ref()?.network.as_ref()?.contains(id) {
            return None;
        }
        let (name, index) = capture_target(id)?;
        NamedInterface::new(name, index)
    }
}

pub(super) fn view(
    reading: &Reading,
    app: &TerminalApp,
    can_export: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let panel = &app.health;
    let sender = ctx.sender();
    let Some(Connection { pane, generation }) = panel.connection else {
        return View::empty();
    };
    let source = flame_graph::Connection { pane, generation };
    let shortcut = reading
        .network_peak
        .clone()
        .map_or_else(View::empty, |peak| {
            let name = diagnostics::safe_text(&String::from_utf8_lossy(&peak.link.name));
            let detail = format!("{name} · {} {}", peak.metric, peak.count);
            let jump = resource_history::Peak::packets(&reading.history, &peak);
            let when = peak
                .sampled
                .with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string();
            let hint = format!(
                "Inspect peak at {when} · Interface index {} · Pauses live sampling",
                peak.link.index
            );
            Button::new()
                .style(ButtonStyle::Subtle)
                .padding(Thickness::new(3., 2., 3., 2.))
                .is_enabled(can_export && panel.baseline_picker.is_none())
                .automation_name(format!("Inspect network peak · {detail}"))
                .on_click(sender.callback(move |_| {
                    Message::Health(Action::InspectRecent(source, Some(jump.clone())))
                }))
                .content(
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::STAR])
                        .column_spacing(6.0)
                        .children((
                            FontIcon::new().glyph("\u{e9d9}"),
                            caption(&format!("Peak at {when} · {detail}"))
                                .text_wrapping(TextWrapping::Wrap)
                                .grid_column(1)
                                .tooltip_with(title_tools::below(hint)),
                        )),
                )
        });
    let current: View = match &reading.network {
        None => caption("This Linux host did not report network counters.").into(),
        Some(rows) if rows.data.is_empty() => {
            caption("This sample contains no interface readings.").into()
        }
        Some(rows) => StackPanel::new().spacing(5.0).children((
            caption("Traffic rates and packet counts since the previous sample"),
            ItemsRepeater::new().virtual_source(rows.source(
                source,
                app.packet_capture.pending.is_none(),
                panel.network_history.clone().map(|id| {
                    let review =
                        panel
                            .inspected_interface()
                            .map_or_else(View::empty, |interface| {
                                process_tools::checks_button(
                                    app,
                                    ctx,
                                    "Review interface checks in SSH scratchpad",
                                    "Review link settings and a one-second traffic sample.",
                                    true,
                                    move |origin| {
                                        Message::Health(Action::CheckInterface(
                                            origin,
                                            interface.clone(),
                                        ))
                                    },
                                )
                            });
                    (id, review)
                }),
                reading.history.clone(),
                can_export && panel.baseline_picker.is_none(),
                sender,
            )),
        )),
    };
    StackPanel::new().spacing(5.0).children((shortcut, current))
}

impl TerminalApp {
    fn current_health_interface(&self, source: flame_graph::Connection, id: &InterfaceId) -> bool {
        let panel = &self.health;
        panel.resource_is_open(Resource::Network, source)
            && panel
                .reading
                .as_ref()
                .and_then(|reading| reading.network.as_ref())
                .is_some_and(|rows| rows.contains(id))
    }

    pub(super) fn toggle_network_history(
        &mut self,
        source: flame_graph::Connection,
        id: InterfaceId,
    ) {
        if self.current_health_interface(source, &id) {
            let panel = &mut self.health;
            panel.network_history = (panel.network_history.as_ref() != Some(&id)).then_some(id);
            panel.prefer_disk_checks = false;
        }
    }

    pub(super) fn capture_health_interface(
        &mut self,
        source: flame_graph::Connection,
        id: InterfaceId,
    ) {
        if self.current_health_interface(source, &id)
            && let Some((name, index)) = capture_target(&id)
        {
            self.open_health_packet_capture(source, name.into(), index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(name: &[u8], index: u32) -> InterfaceId {
        InterfaceId {
            name: name.into(),
            index,
        }
    }

    #[test]
    fn capture_requires_a_literal_device_with_a_known_linux_index() {
        let id = interface(b"eth0.42", 9);
        assert_eq!(
            capture_target(&id),
            Some(("eth0.42", NonZeroU32::new(9).unwrap()))
        );
        for invalid in [
            interface(b"eth0", 0),
            interface(b"any", 1),
            interface(b"2", 2),
            interface(b"eth\xff", 3),
        ] {
            assert!(capture_target(&invalid).is_none());
        }
    }

    #[test]
    fn queued_health_click_cannot_follow_a_recreated_link() {
        let current = interface(b"veth0", 38);
        let rows = Rows {
            revision: 1,
            data: Rc::new([Row {
                id: current.clone(),
                name: "veth0".into(),
                rates: None,
                problems: PacketProblemReading::Measuring,
            }]),
            with_problems: 0,
        };
        assert!(rows.contains(&current));
        assert!(!rows.contains(&interface(b"veth0", 37)));
        assert!(!rows.contains(&interface(b"veth1", 38)));
    }
}
