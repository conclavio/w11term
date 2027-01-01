//! Pick a stable Linux block device and follow the interval that froze Health.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use w11term::ssh::health::spike::DeviceKey;

pub(super) fn is_wait(metric: Metric) -> bool {
    matches!(
        metric,
        Metric::DeviceReadWait(_) | Metric::DeviceWriteWait(_)
    )
}

pub(super) fn key(metric: Metric) -> Option<DeviceKey> {
    match metric {
        Metric::DeviceReadWait(key) | Metric::DeviceWriteWait(key) | Metric::DeviceBusy(key) => key,
        _ => None,
    }
}

pub(super) fn available(snapshot: &Snapshot, metric: Metric, key: DeviceKey) -> bool {
    !is_wait(metric)
        || snapshot
            .block_io
            .as_ref()
            .is_some_and(|io| io.has_timing(key.identifier()))
}

pub(super) fn with_device(metric: Metric, key: Option<DeviceKey>) -> Metric {
    match metric {
        Metric::DeviceReadWait(_) => Metric::DeviceReadWait(key),
        Metric::DeviceWriteWait(_) => Metric::DeviceWriteWait(key),
        Metric::AnyDeviceBusy | Metric::DeviceBusy(_) => {
            key.map_or(Metric::AnyDeviceBusy, |key| Metric::DeviceBusy(Some(key)))
        }
        _ => metric,
    }
}

pub(super) fn picker(
    snapshot: Option<&Snapshot>,
    metric: Metric,
    source: flame_graph::Connection,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let waiting = is_wait(metric);
    let mut labels = Vec::new();
    let mut choices = Vec::new();
    if !waiting {
        labels.push("Any device".to_string());
        choices.push(Metric::AnyDeviceBusy);
    }
    if let Some(snapshot) = snapshot {
        for (key, name) in snapshot.watch_devices() {
            if !available(snapshot, metric, key) {
                continue;
            }
            let (major, minor) = key.identifier();
            labels.push(format!("{} · {major}:{minor}", packets::display(name)));
            choices.push(with_device(metric, Some(key)));
        }
    }
    let position = choices.iter().position(|&choice| choice == metric);
    let available = choices.iter().any(|&m| key(m).is_some());
    let hint = if waiting && !available {
        "No disk reports both timing counters and a verified device identity."
    } else if !available {
        "No disk has usable counters and a verified device identity."
    } else if waiting && key(metric).is_none() {
        "Choose a disk to watch its average wait per completed request."
    } else if position.is_none() {
        "The selected device is unavailable. Choose a device again."
    } else if waiting {
        "The first sample sets a baseline. Intervals without completed requests break the streak."
    } else if metric == Metric::AnyDeviceBusy {
        "Each interval uses the busiest measured device. It can change between readings."
    } else {
        "Busy time is measured between samples. The first sample sets a baseline."
    };
    let mut inventory = DefaultHasher::new();
    std::mem::discriminant(&metric_choice(metric)).hash(&mut inventory);
    for &choice in &choices {
        key(choice).hash(&mut inventory);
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
    if let Some(key) = key(rule.metric) {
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
    if is_wait(rule.metric) {
        match rule.device_wait(&reading.snapshot, reading.previous_snapshot.as_deref()) {
            Some((_, wait)) => {
                label.push_str(&format!(" · Now {}", BlockIoTiming::format_wait(wait)))
            }
            None => label.push_str(" · No reading"),
        }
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
