use super::*;

const LABEL: &str = "Jump to peak";

pub(super) struct Jump {
    label: String,
    pub(super) interval: usize,
    pub(super) source: Option<ChartSource>,
}

pub(super) fn catalog(
    window: &Window,
    links: &[network::InterfaceId],
    disks: &[disk::Device],
) -> Arc<[Jump]> {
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
                |value, core| {
                    (
                        format!("CPU {core} · {value}%"),
                        Some(ChartSource::Core(Some(core))),
                    )
                },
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
                    |value, ()| {
                        (
                            format!("{} · {}", metric.label(), metric.format(value)),
                            None,
                        )
                    },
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
                    |value, ()| {
                        (
                            format!("{name} · {}", pressure_percent(value)),
                            Some(ChartSource::Stalls(Some(timeline::Stalls::from_metric(
                                metric,
                            )))),
                        )
                    },
                )
            }),
    );
    peaks.extend(
        [
            link_peak(window, links, "RX", |(receive, _)| receive),
            link_peak(window, links, "TX", |(_, transmit)| transmit),
        ]
        .into_iter()
        .flatten(),
    );
    peaks.extend(PACKET_COUNTERS.into_iter().filter_map(|(name, read)| {
        peak(
            window,
            |slot| {
                slot.packet_problem_peaks
                    .iter()
                    .map(|(link, &counts)| (read(counts), link))
                    .filter(|&(value, _)| value > 0)
                    .max_by_key(|&(value, _)| value)
            },
            |value, link| link_label(links, link, name, value),
        )
    }));
    peaks.extend(
        [
            disk_peak(
                window,
                disks,
                "Busy",
                |usage| Some(u64::from(usage.busy_percent)),
                |value| format!("{value}%"),
            ),
            disk_peak(
                window,
                disks,
                "Read",
                |usage| Some(usage.read_bytes_per_second),
                bytes_per_second,
            ),
            disk_peak(
                window,
                disks,
                "Write",
                |usage| Some(usage.write_bytes_per_second),
                bytes_per_second,
            ),
            disk_peak(
                window,
                disks,
                "Read wait",
                |usage| usage.timing.read_wait_micros,
                BlockIoTiming::format_wait,
            ),
            disk_peak(
                window,
                disks,
                "Write wait",
                |usage| usage.timing.write_wait_micros,
                BlockIoTiming::format_wait,
            ),
            disk_peak(
                window,
                disks,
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
    label: impl FnOnce(u64, T) -> (String, Option<ChartSource>),
) -> Option<Jump> {
    let (interval, value, source) = window
        .intervals()
        .enumerate()
        .filter_map(|(interval, (_, slot))| {
            let (value, source) = measurement(slot?)?;
            Some((interval, value, source))
        })
        .max_by_key(|&(interval, value, _)| (value, interval))?;
    let (label, source) = label(value, source);
    Some(Jump {
        label,
        interval,
        source,
    })
}

fn percent_peak(window: &Window, name: &str, measurement: fn(&Slot) -> Option<u8>) -> Option<Jump> {
    peak(
        window,
        |slot| measurement(slot).map(|value| (u64::from(value), ())),
        |value, ()| (format!("{name} · {value}%"), None),
    )
}

fn link_peak(
    window: &Window,
    links: &[network::InterfaceId],
    direction: &str,
    measurement: fn((u64, u64)) -> u64,
) -> Option<Jump> {
    peak(
        window,
        |slot| {
            slot.network
                .iter()
                .map(|(link, &rates)| (measurement(rates), link))
                .max_by_key(|&(value, _)| value)
        },
        |value, link| link_label(links, link, direction, bytes_per_second(value)),
    )
}

fn link_label(
    links: &[network::InterfaceId],
    link: &network::InterfaceId,
    metric: &str,
    value: impl std::fmt::Display,
) -> (String, Option<ChartSource>) {
    let name = display(&String::from_utf8_lossy(&link.name));
    let mut label = format!("{metric} {name} · {value}");
    if links
        .iter()
        .any(|other| other != link && other.name == link.name)
    {
        label.push_str(&format!(" · Interface index {}", link.index));
    }
    (
        label,
        links.binary_search(link).ok().map(ChartSource::Network),
    )
}

fn disk_peak(
    window: &Window,
    disks: &[disk::Device],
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
            let mut label = format!("{activity} {name} · {}", format_value(value));
            if disks
                .iter()
                .any(|other| other != disk && other.name == disk.name)
            {
                let (major, minor) = disk.number;
                label.push_str(&format!(" · {major}:{minor} · Sequence {}", disk.sequence));
            }
            (label, disks.binary_search(disk).ok().map(ChartSource::Disk))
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
                    peaks
                        .iter()
                        .position(|peak| peak.label == label)
                        .map_or(Message::ControlIdle, |index| {
                            Message::Health(Action::SavedHistoryPeak(visit.clone(), index))
                        })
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
        let peaks = catalog(&history.window(), &[receiver, sender], &[]);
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
        let source = |name: &str| {
            peaks
                .iter()
                .find(|peak| peak.label.starts_with(name))
                .unwrap()
                .source
        };
        assert_eq!(source("RX "), Some(ChartSource::Network(0)));
        assert_eq!(source("TX "), Some(ChartSource::Network(1)));
        assert_eq!(source("Total CPU"), None);
        assert_eq!(
            source("I/O some"),
            Some(ChartSource::Stalls(Some(timeline::Stalls::Io)))
        );
        assert_eq!(source("CPU 2 "), Some(ChartSource::Core(Some(2))));
        assert!(!peaks.iter().any(|peak| peak.label.starts_with("Swap used")));
    }

    #[test]
    fn packet_jumps_skip_quiet_and_missing_values_and_find_the_latest_tied_interval_across_gaps() {
        let links = [network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index: 5,
        }];
        let mut history = History::default();
        let now = Instant::now();
        let add = |history: &mut History, index: u32, counts| {
            history.advance(now + POLL * index, 100 + u64::from(index) * 5);
            history.add(Some(1), std::iter::empty(), MemoryUsage::default());
            let slot = history.current_slot().unwrap();
            slot.network.insert(links[0].clone(), (0, 0));
            if let Some(counts) = counts {
                slot.packet_problem_peaks.insert(links[0].clone(), counts);
            }
        };
        add(&mut history, 0, None);
        add(&mut history, 1, Some(PacketProblems::default()));
        let quiet = catalog(&history.window(), &links, &[]);
        assert_eq!(
            quiet
                .iter()
                .map(|entry| entry.label.as_str())
                .collect::<Vec<_>>(),
            ["Total CPU · 1%", "RX eth0 · 0 B/s", "TX eth0 · 0 B/s"]
        );
        add(
            &mut history,
            2,
            Some(PacketProblems {
                receive_errors: 2,
                receive_drops: 1,
                transmit_errors: 1,
                transmit_drops: 3,
            }),
        );
        // Slot 3 is a gap. Slot 5 has rates but no comparable counters.
        add(
            &mut history,
            4,
            Some(PacketProblems {
                receive_errors: 2,
                receive_drops: 7,
                ..Default::default()
            }),
        );
        add(&mut history, 5, None);
        let peaks = catalog(&history.window(), &links, &[]);
        assert_eq!(peaks.len(), quiet.len() + 4);
        for (label, interval) in [
            ("RX errors eth0 · 2", SLOTS - 2),
            ("RX drops eth0 · 7", SLOTS - 2),
            ("TX errors eth0 · 1", SLOTS - 4),
            ("TX drops eth0 · 3", SLOTS - 4),
        ] {
            let peak = peaks.iter().find(|entry| entry.label == label).unwrap();
            assert_eq!(peak.interval, interval);
            assert_eq!(peak.source, Some(ChartSource::Network(0)));
        }
    }

    #[test]
    fn identical_names_keep_the_interface_index_and_disk_sequence_on_each_peak() {
        let links = [12, 35].map(|index| network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index,
        });
        let disks = [21, 22].map(|sequence| disk::Device {
            number: (259, 0),
            sequence,
            name: b"nvme0n1".to_vec(),
        });
        let mut history = History::default();
        let now = Instant::now();
        for (i, (link, disk)) in links.iter().zip(&disks).enumerate() {
            history.advance(now + POLL * i as u32, 100 + i as u64 * 5);
            history.add(
                Some(40),
                std::iter::empty(),
                MemoryUsage {
                    ram: Some(45),
                    swap: None,
                },
            );
            let slot = history.current_slot().unwrap();
            let (rx, tx) = if i == 0 { (100, 5) } else { (25, 75) };
            slot.add_network([(link, (rx, tx))].into_iter());
            slot.packet_problem_peaks.insert(
                link.clone(),
                PacketProblems {
                    receive_errors: 1,
                    transmit_drops: if i == 0 { 8 } else { 1 },
                    ..Default::default()
                },
            );
            slot.add_block(
                [(
                    disk,
                    BlockIoUsage {
                        busy_percent: 50,
                        read_bytes_per_second: tx,
                        write_bytes_per_second: rx,
                        timing: BlockIoTiming {
                            read_wait_micros: Some(rx),
                            write_wait_micros: Some(tx),
                            average_queue_thousandths: Some(tx),
                        },
                    },
                )]
                .into_iter(),
            );
        }
        let peaks = catalog(&history.window(), &links, &disks);
        for (label, source, interval) in [
            (
                "RX errors eth0 · 1 · Interface index 35",
                ChartSource::Network(1),
                SLOTS - 1,
            ),
            (
                "TX drops eth0 · 8 · Interface index 12",
                ChartSource::Network(0),
                SLOTS - 2,
            ),
        ] {
            let peak = peaks.iter().find(|entry| entry.label == label).unwrap();
            assert_eq!((peak.interval, peak.source), (interval, Some(source)));
        }
        for (metric, source, suffix, interval) in [
            (
                "RX ",
                ChartSource::Network(0),
                "Interface index 12",
                SLOTS - 2,
            ),
            (
                "TX ",
                ChartSource::Network(1),
                "Interface index 35",
                SLOTS - 1,
            ),
            ("Busy ", ChartSource::Disk(1), "Sequence 22", SLOTS - 1),
            ("Read nvme", ChartSource::Disk(1), "Sequence 22", SLOTS - 1),
            ("Write nvme", ChartSource::Disk(0), "Sequence 21", SLOTS - 2),
            ("Read wait ", ChartSource::Disk(0), "Sequence 21", SLOTS - 2),
            (
                "Write wait ",
                ChartSource::Disk(1),
                "Sequence 22",
                SLOTS - 1,
            ),
            ("Avg queue ", ChartSource::Disk(1), "Sequence 22", SLOTS - 1),
        ] {
            let peak = peaks
                .iter()
                .find(|peak| peak.label.starts_with(metric))
                .unwrap();
            assert!(peak.label.ends_with(suffix), "{}", peak.label);
            assert_eq!((peak.interval, peak.source), (interval, Some(source)));
        }
    }
}
