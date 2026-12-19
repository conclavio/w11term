//! Translate a live chart into a location in its exact two-minute window.
use super::*;
use std::sync::Weak;

#[derive(Clone)]
pub(super) enum Target {
    Cpu(Option<u32>),
    Memory,
    Pressure(usize),
    Network {
        id: network::InterfaceId,
        from_row: bool,
    },
    Disk(disk::Device),
}

impl Target {
    fn row_visible(&self, panel: &Panel) -> bool {
        match self {
            Self::Network { id, from_row: true } => panel.network_history.as_ref() == Some(id),
            Self::Disk(id) => panel.disk_history.as_ref() == Some(id),
            _ => true,
        }
    }

    fn resource(&self) -> Resource {
        match self {
            Self::Cpu(_) => Resource::Cpu,
            Self::Memory => Resource::Memory,
            Self::Pressure(_) => Resource::Pressure,
            Self::Network { .. } => Resource::Network,
            Self::Disk(_) => Resource::BlockIo,
        }
    }
}

#[derive(Clone)]
pub struct Peak {
    window: Weak<[Arc<Slot>]>,
    pub(super) interval: usize,
    pub(super) target: Target,
}

impl Peak {
    fn new(window: &Window, interval: usize, target: Target) -> Self {
        Self {
            window: Arc::downgrade(&window.measured),
            interval,
            target,
        }
    }

    pub(in crate::app::health) fn packets(window: &Window, peak: &NetworkPeak) -> Self {
        Self::new(
            window,
            peak.interval,
            Target::Network {
                id: peak.link.clone(),
                from_row: false,
            },
        )
    }

    fn belongs_to(&self, window: &Window) -> bool {
        self.window.ptr_eq(&Arc::downgrade(&window.measured))
    }

    pub(in crate::app::health) fn current(
        &self,
        panel: &Panel,
        source: flame_graph::Connection,
    ) -> bool {
        panel.resource_is_open(self.target.resource(), source)
            && panel
                .reading
                .as_ref()
                .is_some_and(|reading| self.belongs_to(&reading.history))
            && self.target.row_visible(panel)
    }
}

// Keep the newest occurrence of a tied peak, including a real zero.
pub(super) fn highest(points: &[Option<u64>]) -> Option<(usize, u64)> {
    points
        .iter()
        .enumerate()
        .filter_map(|(i, value)| Some((i, (*value)?)))
        .max_by_key(|&(_, value)| value)
}

#[derive(Clone, Copy)]
pub(in crate::app::health) struct Links<'a> {
    window: &'a Window,
    source: flame_graph::Connection,
    sender: &'a LocalSender<Message>,
}

impl<'a> Links<'a> {
    pub(in crate::app::health) fn new(
        window: &'a Window,
        source: flame_graph::Connection,
        sender: &'a LocalSender<Message>,
    ) -> Self {
        Self {
            window,
            source,
            sender,
        }
    }

    pub(super) fn button(
        self,
        target: Target,
        interval: usize,
        label: &str,
        plot: View,
        height: f64,
    ) -> View {
        let source = self.source;
        let peak = Peak::new(self.window, interval, target);
        // One keyboard stop per graph. Leave the bar layout and scale intact.
        Button::new()
            .style(ButtonStyle::Subtle)
            .padding(Thickness::new(0., 0., 0., 0.))
            .min_height(0.)
            .height(height)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .automation_name(label)
            .on_click(self.sender.callback(move |_| {
                Message::Health(Action::InspectRecent(source, Some(peak.clone())))
            }))
            .content(plot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_shortcuts_retire_when_devices_are_replaced_or_collapsed() {
        let link = network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index: 2,
        };
        let device = disk::Device {
            name: b"sda".to_vec(),
            number: (8, 0),
            sequence: 4,
        };
        let rates = Target::Network {
            id: link.clone(),
            from_row: true,
        };
        let summary = Target::Network {
            id: link.clone(),
            from_row: false,
        };
        let disk = Target::Disk(device.clone());
        let mut panel = Panel {
            network_history: Some(link.clone()),
            disk_history: Some(device.clone()),
            ..Default::default()
        };
        assert!(rates.row_visible(&panel) && disk.row_visible(&panel));
        panel.network_history = Some(network::InterfaceId { index: 3, ..link });
        panel.disk_history = Some(disk::Device {
            sequence: 5,
            ..device
        });
        assert!(!rates.row_visible(&panel) && !disk.row_visible(&panel));
        panel.network_history = None;
        panel.disk_history = None;
        assert!(!rates.row_visible(&panel) && !disk.row_visible(&panel));
        assert!(summary.row_visible(&panel));
    }

    #[test]
    fn the_peak_keeps_its_interval_across_gaps_and_uses_the_latest_tie() {
        assert_eq!(highest(&[None, None]), None);
        assert_eq!(highest(&[None, Some(0), None]), Some((1, 0)));
        assert_eq!(
            highest(&[Some(95), None, Some(95), Some(30)]),
            Some((2, 95))
        );
    }

    #[test]
    fn refreshing_even_the_same_interval_retires_its_shortcuts() {
        let mut history = History::default();
        let now = Instant::now();
        history.advance(now, 100);
        history.add(Some(65), std::iter::empty(), MemoryUsage::default());
        let window = history.window();
        let peak = Peak::new(&window, SLOTS - 1, Target::Cpu(None));
        assert!(peak.belongs_to(&window.clone()));
        history.advance(now + Duration::from_secs(1), 101);
        history.add(Some(98), std::iter::empty(), MemoryUsage::default());
        assert!(!peak.belongs_to(&history.window()));
    }
}
