//! Pick a stable Linux block device and follow the interval that froze Health.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) fn picker(
    snapshot: Option<&Snapshot>,
    metric: Metric,
    source: flame_graph::Connection,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let mut labels = vec!["Any device".to_string()];
    let mut choices = vec![Metric::AnyDeviceBusy];
    if let Some(snapshot) = snapshot {
        for (key, name) in snapshot.watch_devices() {
            let (major, minor) = key.identifier();
            labels.push(format!("{} · {major}:{minor}", packets::display(name)));
            choices.push(Metric::DeviceBusy(Some(key)));
        }
    }
    let position = choices.iter().position(|&choice| choice == metric);
    let available = choices.len() > 1;
    let hint = if !available {
        "No disk has usable counters and a verified device identity."
    } else if position.is_none() {
        "The selected device is unavailable. Choose a device again."
    } else if metric == Metric::AnyDeviceBusy {
        "Each interval uses the busiest measured device. It can change between readings."
    } else {
        "Busy time is measured between samples. The first sample sets a baseline."
    };
    let mut inventory = DefaultHasher::new();
    for choice in &choices {
        if let Metric::DeviceBusy(Some(key)) = choice {
            key.hash(&mut inventory);
        }
    }
    let combo = ComboBox::new()
        .automation_name("Health watch device")
        .placeholder_text("Choose a device")
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_enabled(available)
        .items_source(labels)
        .selected_index(position)
        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
            index
                .filter(|&i| Some(i) != position)
                .and_then(|i| choices.get(i))
                .map_or(Message::ControlIdle, |&choice| {
                    Message::Health(Action::Spike(source, Edit::Device(metric, choice)))
                })
        }));
    StackPanel::new().spacing(3.).keyed_children([
        KeyedView::new(format!("device:{}", inventory.finish()), combo),
        KeyedView::new("device-hint", caption(hint)),
    ])
}

pub(super) fn status(label: &mut String, rule: Rule, phase: Phase, reading: Option<&Reading>) {
    let Some(reading) = reading else { return };
    if let Metric::DeviceBusy(Some(key)) = rule.metric {
        let Some(name) = key.resolve(&reading.snapshot) else {
            let (major, minor) = key.identifier();
            label.push_str(&format!(" · Device {major}:{minor} unavailable"));
            return;
        };
        label.push_str(&format!(" · {}", packets::display(name)));
    }
    if matches!(phase, Phase::Baseline | Phase::RecoveryBaseline) {
        return;
    }
    let Some(((major, minor), percent)) =
        rule.device_busy(&reading.snapshot, reading.previous_snapshot.as_deref())
    else {
        label.push_str(" · No reading");
        return;
    };
    if rule.metric == Metric::AnyDeviceBusy {
        label.push_str(&format!(" · Device {major}:{minor}"));
    }
    label.push_str(&format!(" · Now {percent}% busy"));
}

impl Trigger {
    pub(super) fn device(self, reading: &Reading) -> Option<disk::Device> {
        let row = reading
            .snapshot
            .spike_device(self.hit, reading.previous_snapshot.as_deref())?;
        Some(disk::Device {
            number: row.identifier,
            sequence: row.sequence,
            name: row.name.to_vec(),
        })
    }
}
