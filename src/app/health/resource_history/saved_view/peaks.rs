use super::*;

const LABEL: &str = "Jump to peak";

pub(super) struct Jump {
    label: String,
    interval: usize,
}

pub(super) fn catalog(window: &Window) -> Arc<[Jump]> {
    let mut peaks = Vec::new();
    peaks.extend(
        [
            percent_peak(window, "Total CPU", |slot| slot.total),
            peak(
                window,
                |slot| {
                    slot.cores
                        .iter()
                        .map(|(&core, &value)| (u64::from(value), core))
                        .max_by_key(|&(value, _)| value)
                },
                |value, core| format!("CPU {core} · {value}%"),
            ),
            percent_peak(window, "RAM used", |slot| slot.memory.ram),
            percent_peak(window, "Swap used", |slot| slot.memory.swap),
        ]
        .into_iter()
        .flatten(),
    );
    peaks.extend(
        memory_activity::Metric::ALL
            .into_iter()
            .filter_map(|metric| {
                peak(
                    window,
                    |slot| slot.memory_activity.get(metric).map(|value| (value, ())),
                    |value, ()| format!("{} · {}", metric.label(), metric.format(value)),
                )
            }),
    );
    peaks.extend(
        pressure::METRICS
            .iter()
            .enumerate()
            .filter_map(|(metric, name)| {
                peak(
                    window,
                    |slot| slot.pressure[metric].map(|value| (u64::from(value), ())),
                    |value, ()| format!("{name} · {}", pressure_percent(value)),
                )
            }),
    );
    peaks.extend(
        [
            link_peak(window, "RX", |(receive, _)| receive),
            link_peak(window, "TX", |(_, transmit)| transmit),
            disk_peak(
                window,
                "Busy",
                |usage| Some(u64::from(usage.busy_percent)),
                |value| format!("{value}%"),
            ),
            disk_peak(
                window,
                "Read",
                |usage| Some(usage.read_bytes_per_second),
                bytes_per_second,
            ),
            disk_peak(
                window,
                "Write",
                |usage| Some(usage.write_bytes_per_second),
                bytes_per_second,
            ),
            disk_peak(
                window,
                "Read wait",
                |usage| usage.timing.read_wait_micros,
                BlockIoTiming::format_wait,
            ),
            disk_peak(
                window,
                "Write wait",
                |usage| usage.timing.write_wait_micros,
                BlockIoTiming::format_wait,
            ),
            disk_peak(
                window,
                "Avg queue",
                |usage| usage.timing.average_queue_thousandths,
                BlockIoTiming::format_queue,
            ),
        ]
        .into_iter()
        .flatten(),
    );
    peaks.into()
}

fn peak<'a, T>(
    window: &'a Window,
    measurement: impl Fn(&'a Slot) -> Option<(u64, T)>,
    label: impl FnOnce(u64, T) -> String,
) -> Option<Jump> {
    let (interval, value, source) = window
        .intervals()
        .enumerate()
        .filter_map(|(interval, (_, slot))| {
            let (value, source) = measurement(slot?)?;
            Some((interval, value, source))
        })
        .max_by_key(|&(interval, value, _)| (value, interval))?;
    Some(Jump {
        label: label(value, source),
        interval,
    })
}

fn percent_peak(window: &Window, name: &str, measurement: fn(&Slot) -> Option<u8>) -> Option<Jump> {
    peak(
        window,
        |slot| measurement(slot).map(|value| (u64::from(value), ())),
        |value, ()| format!("{name} · {value}%"),
    )
}

fn link_peak(window: &Window, direction: &str, measurement: fn((u64, u64)) -> u64) -> Option<Jump> {
    peak(
        window,
        |slot| {
            slot.network
                .iter()
                .map(|(link, &rates)| (measurement(rates), link))
                .max_by_key(|&(value, _)| value)
        },
        |value, link| {
            let name = display(&String::from_utf8_lossy(&link.name));
            format!("{direction} {name} · {}", bytes_per_second(value))
        },
    )
}

fn disk_peak(
    window: &Window,
    activity: &str,
    measurement: fn(&BlockIoUsage) -> Option<u64>,
    format_value: impl FnOnce(u64) -> String,
) -> Option<Jump> {
    peak(
        window,
        |slot| {
            slot.block
                .iter()
                .filter_map(|(disk, usage)| Some((measurement(usage)?, disk)))
                .max_by_key(|&(value, _)| value)
        },
        |value, disk| {
            let name = display(&String::from_utf8_lossy(&disk.name));
            format!("{activity} {name} · {}", format_value(value))
        },
    )
}

fn bytes_per_second(value: u64) -> String {
    format!("{}/s", bytes(value))
}

pub(super) fn button(peaks: &Arc<[Jump]>, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
    if peaks.is_empty() {
        return View::empty();
    }
    View::component::<PeakMenu>(PeakMenuInput {
        peaks: peaks.clone(),
        visit: visit.clone(),
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct PeakMenuInput {
    peaks: Arc<[Jump]>,
    visit: Arc<()>,
    sender: LocalSender<Message>,
}

impl PartialEq for PeakMenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.peaks, &other.peaks) && Arc::ptr_eq(&self.visit, &other.visit)
    }
}

struct PeakMenu;

impl Component for PeakMenu {
    type Input = PeakMenuInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let items: Vec<_> = input
            .peaks
            .iter()
            .enumerate()
            .map(|(index, peak)| MenuItem::item(index as u64, &peak.label))
            .collect();
        let peaks = input.peaks.clone();
        let visit = input.visit.clone();
        title_tools::button(LABEL)
            .width(32.0)
            .height(32.0)
            .grid_column(1)
            .content(
                FontIcon::new()
                    .glyph("\u{e9d9}")
                    .tooltip_with(title_tools::below(LABEL)),
            )
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    peaks.iter().find(|peak| peak.label == label).map_or(
                        Message::ControlIdle,
                        |peak| {
                            Message::Health(Action::SavedHistoryInterval(
                                visit.clone(),
                                peak.interval,
                            ))
                        },
                    )
                }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_catalog_skips_unavailable_values_and_uses_the_latest_interval_on_ties() {
        let mut history = History::default();
        let now = Instant::now();
        let receiver = network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index: 5,
        };
        let sender = network::InterfaceId {
            name: (&b"eth1"[..]).into(),
            index: 6,
        };
        let memory = |ram| MemoryUsage {
            ram: Some(ram),
            swap: None,
        };
        history.advance(now, 100);
        history.add(Some(88), [(2, 99)].into_iter(), memory(74));
        let slot = history.current_slot().unwrap();
        slot.pressure[3] = Some(25);
        slot.add_network([(&receiver, (4096, 0))].into_iter());

        history.advance(now + POLL * 2, 110);
        history.add(Some(88), [(8, 1)].into_iter(), memory(25));
        history
            .current_slot()
            .unwrap()
            .add_network([(&sender, (0, 8192))].into_iter());
        let peaks = catalog(&history.window());
        let index = |label| {
            peaks
                .iter()
                .find(|entry| entry.label == label)
                .map(|entry| entry.interval)
        };
        assert_eq!(index("Total CPU · 88%"), Some(SLOTS - 1));
        assert_eq!(index("CPU 2 · 99%"), Some(SLOTS - 3));
        assert_eq!(index("RAM used · 74%"), Some(SLOTS - 3));
        assert_eq!(index("I/O some · 0.25%"), Some(SLOTS - 3));
        assert_eq!(index("RX eth0 · 4.0 KiB/s"), Some(SLOTS - 3));
        assert_eq!(index("TX eth1 · 8.0 KiB/s"), Some(SLOTS - 1));
        assert!(!peaks.iter().any(|peak| peak.label.starts_with("Swap used")));
    }
}
