//! Select a measured interface and follow it into the frozen reading.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use w11term::ssh::health::PacketProblemReading;

pub(super) fn display(name: &[u8]) -> String {
    w11term::diagnostic_text::approval_text(&String::from_utf8_lossy(name))
}

pub(super) fn measured(snapshot: &Snapshot, key: InterfaceKey) -> bool {
    snapshot.network.as_ref().is_some_and(|sample| {
        key.resolve(snapshot).is_some_and(|name| {
            sample.packet_problems(None, name) != PacketProblemReading::Unavailable
        })
    })
}

pub(super) fn picker(
    snapshot: Option<&Snapshot>,
    metric: Metric,
    selected: Option<InterfaceKey>,
    source: flame_graph::Connection,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let mut labels = Vec::new();
    let mut keys = Vec::new();
    if let Some(snapshot) = snapshot
        && let Some(sample) = snapshot.network.as_ref()
    {
        for (name, index) in sample.identities() {
            if (is_rate(metric)
                || sample.packet_problems(None, name) != PacketProblemReading::Unavailable)
                && let Some(key) = InterfaceKey::new(snapshot, name, index)
            {
                labels.push(format!("{} · Index {index}", display(name)));
                keys.push(key);
            }
        }
    }
    let position = keys.iter().position(|&key| Some(key) == selected);
    let hint = if keys.is_empty() && is_rate(metric) {
        "No interface has traffic counters and a verified identity."
    } else if keys.is_empty() {
        "No interface has packet counters and a verified identity."
    } else if selected.is_some() && position.is_none() {
        "The selected interface is unavailable. Choose an interface again."
    } else if is_rate(metric) {
        "Each reading averages traffic since the previous sample. The first sets a baseline."
    } else {
        "Watch receive and transmit errors and drops on one interface."
    };
    // A refreshed counter must not close an open combo or change its selection.
    let mut inventory = DefaultHasher::new();
    keys.hash(&mut inventory);
    let combo = ComboBox::new()
        .automation_name("Health watch interface")
        .placeholder_text("Choose an interface")
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_enabled(!keys.is_empty())
        .items_source(labels)
        .selected_index(position)
        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
            index
                .filter(|&i| Some(i) != position)
                .and_then(|i| keys.get(i))
                .map_or(Message::ControlIdle, |&key| {
                    Message::Health(Action::Spike(source, Edit::Interface(metric, key)))
                })
        }));
    StackPanel::new().spacing(3.).keyed_children([
        KeyedView::new(format!("interface:{}", inventory.finish()), combo),
        KeyedView::new("network-hint", caption(hint)),
    ])
}

impl Trigger {
    pub(super) fn interface(self, sample: &Snapshot) -> Option<network::InterfaceId> {
        let (key, ifindex) = match (self.rule.metric, self.hit) {
            (Metric::PacketProblems(Some(key)), Hit::PacketProblems { ifindex, .. })
            | (Metric::NetworkRx(Some(key)), Hit::NetworkRx { ifindex, .. })
            | (Metric::NetworkTx(Some(key)), Hit::NetworkTx { ifindex, .. }) => (key, ifindex),
            _ => return None,
        };
        if key.index() != ifindex {
            return None;
        }
        Some(network::InterfaceId {
            name: key.resolve(sample)?.into(),
            index: ifindex,
        })
    }
}

impl Panel {
    pub(in crate::app::health) fn show_packet_spike(
        &mut self,
        trigger: Trigger,
        sample: &Snapshot,
    ) {
        if let Some(id) = trigger.interface(sample) {
            self.expanded[Resource::Network as usize] = true;
            self.network_history = Some(id);
            self.prefer_disk_checks = false;
        }
    }
}
