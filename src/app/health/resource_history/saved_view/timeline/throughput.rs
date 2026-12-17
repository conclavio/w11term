//! Pick real sources. Summing per-interval maxima could combine measurements
//! from different times, or double count traffic through virtual devices.
use super::*;

impl Sources {
    pub(in crate::app::health::resource_history::saved_view) fn busiest(
        window: &Window,
        links: &[network::InterfaceId],
        disks: &[disk::Device],
    ) -> Self {
        // Stable across hover and interval changes. Prefer a more recent
        // sample when two device instances have the same peak rate.
        let slots = &window.measured;
        let link = slots
            .iter()
            .flat_map(|s| {
                s.network
                    .iter()
                    .map(move |(id, &(rx, tx))| (rx.max(tx), s.number, id))
            })
            .max_by_key(|&(rate, number, _)| (rate, number))
            .and_then(|(_, _, id)| links.binary_search(id).ok());
        let disk = slots
            .iter()
            .flat_map(|s| {
                s.block.iter().map(move |(id, usage)| {
                    (
                        usage
                            .read_bytes_per_second
                            .max(usage.write_bytes_per_second),
                        s.number,
                        id,
                    )
                })
            })
            .max_by_key(|&(rate, number, _)| (rate, number))
            .and_then(|(_, _, id)| disks.binary_search(id).ok());
        Self {
            link,
            disk,
            core: None,
            stalls: None,
        }
    }
}

pub(super) const LINK_COLORS: [[u8; 3]; 2] = [[119, 199, 254], [255, 190, 110]];

pub(super) fn network_plot(input: &Input) -> Option<Plot> {
    let id = input.links.get(input.sources.link?)?;
    Some(Plot::rates(
        &["RX", "TX"],
        LINK_COLORS,
        input.window.network_series(id),
    ))
}

pub(super) fn packet_plots(input: &Input) -> [Option<Plot>; 2] {
    let Some(id) = input.sources.link.and_then(|i| input.links.get(i)) else {
        return [None, None];
    };
    packet_bands(input.window.packet_series(id))
}

fn packet_bands(series: [Option<PacketProblems>; SLOTS]) -> [Option<Plot>; 2] {
    let band = |read: fn(PacketProblems) -> (u64, u64)| {
        let plot = Plot::pair(
            &["RX", "TX"],
            LINK_COLORS,
            series.map(|p| p.map(read)),
            Measure::Count,
        );
        (plot.peak > 0).then_some(plot)
    };
    [
        band(|p| (p.receive_errors, p.transmit_errors)),
        band(|p| (p.receive_drops, p.transmit_drops)),
    ]
}

pub(super) fn disk_plot(input: &Input) -> Option<Plot> {
    let id = input.disks.get(input.sources.disk?)?;
    Some(Plot::rates(
        &["Read", "Write"],
        [[172, 161, 245], [102, 213, 194]],
        input
            .window
            .block_series(id)
            .map(|usage| usage.map(|v| (v.read_bytes_per_second, v.write_bytes_per_second))),
    ))
}

pub(super) fn link_name(link: &network::InterfaceId) -> String {
    link_title(link, &display(&String::from_utf8_lossy(&link.name)))
}

pub(super) fn disk_name(disk: &disk::Device) -> String {
    disk_title(disk, &display(&String::from_utf8_lossy(&disk.name)))
}

pub(super) fn picker(
    input: &Input,
    names: &[String],
    label: &str,
    index: usize,
    choose: impl Fn(usize) -> ChartSource + 'static,
) -> View {
    if names.len() == 1 {
        return caption(&names[0]).into();
    }
    let visit = input.visit.clone();
    ComboBox::new()
        .automation_name(label)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .items_source(names.to_vec())
        .selected_index(Some(index))
        .on_selection_changed(input.sender.callback(move |next: Option<usize>| {
            next.filter(|&i| i != index)
                .map_or(Message::ControlIdle, |i| {
                    Message::Health(Action::SavedHistorySource(visit.clone(), choose(i)))
                })
        }))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_bands_hide_quiet_pairs_and_show_exact_counts_with_gaps() {
        let mut series = [None; SLOTS];
        series[1] = Some(PacketProblems::default());
        assert!(packet_bands(series).iter().all(Option::is_none));
        series[2] = Some(PacketProblems {
            receive_drops: 4096,
            transmit_drops: 3,
            ..Default::default()
        });
        let [errors, drops] = packet_bands(series);
        assert!(errors.is_none());
        let plot = drops.unwrap();
        assert_eq!(plot.readings(0, " · "), "RX – · TX –");
        assert_eq!(plot.readings(1, " · "), "RX 0 · TX 0");
        assert_eq!(plot.readings(2, " · "), "RX 4096 · TX 3");
    }

    #[test]
    fn picks_directional_peaks_by_identity_and_uses_newer_samples_to_break_ties() {
        let links = [7, 8].map(|index| network::InterfaceId {
            name: (&b"ens5"[..]).into(),
            index,
        });
        let disks = [21, 22].map(|sequence| disk::Device {
            number: (259, 0),
            sequence,
            name: b"nvme0n1".to_vec(),
        });
        let mut history = History::default();
        let mut empty = Sources::busiest(&history.window(), &[], &[]);
        empty.choose(ChartSource::Network(0), &[], 0, 0);
        assert_eq!((empty.link, empty.disk), (None, None));
        let now = Instant::now();
        for i in 0..2 {
            history.advance(now + POLL * i as u32, 100 + i as u64 * 5);
            history.add(
                Some(2),
                std::iter::empty(),
                MemoryUsage {
                    ram: Some(34),
                    swap: None,
                },
            );
            let slot = history.current_slot().unwrap();
            let rates = if i == 0 { (0, 90) } else { (80, 80) };
            slot.add_network([(&links[i], rates)].into_iter());
            slot.add_block(
                [(
                    &disks[i],
                    BlockIoUsage {
                        read_bytes_per_second: if i == 0 { 0 } else { u64::MAX },
                        write_bytes_per_second: if i == 0 { u64::MAX } else { 0 },
                        busy_percent: 10,
                        timing: BlockIoTiming::default(),
                    },
                )]
                .into_iter(),
            );
        }
        let window = history.window();
        let mut sources = Sources::busiest(&window, &links, &disks);
        assert_eq!((sources.link, sources.disk), (Some(0), Some(1)));
        assert_eq!(
            &window.network_series(&links[0])[SLOTS - 2..],
            &[Some((0, 90)), None]
        );
        assert!(window.block_series(&disks[1])[SLOTS - 2].is_none());
        sources.choose(ChartSource::Disk(0), &[], 2, 2);
        sources.choose(ChartSource::Network(1), &[], 2, 2);
        sources.choose(ChartSource::Disk(2), &[], 2, 2);
        assert_eq!((sources.link, sources.disk), (Some(1), Some(0)));
    }

    #[test]
    fn both_directions_share_one_scale_and_keep_measured_zero_distinct_from_gaps() {
        let mut rates = [None; SLOTS];
        rates[0] = Some((0, 0));
        let idle = Plot::rates(&["RX", "TX"], [[0; 3]; 2], rates);
        assert_eq!(idle.height(0), 1.);
        assert_eq!(idle.readings(0, " · "), "RX 0 B/s · TX 0 B/s");
        assert_eq!(idle.readings(1, " · "), "RX – · TX –");
        rates[2] = Some((1024, 2048));
        rates[3] = Some((1, 0));
        let busy = Plot::rates(&["RX", "TX"], [[0; 3]; 2], rates);
        assert_eq!(busy.height(1024), busy.height(2048) / 2.);
        assert!(busy.height(1) > busy.height(0));
        assert_eq!(busy.readings(2, " · "), "RX 1.0 KiB/s · TX 2.0 KiB/s");
    }
}
