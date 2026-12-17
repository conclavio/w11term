use super::*;
use w11term::diagnostic_text::signed_delta;

type Pair<T> = [Option<T>; 2];
type Rows<K, T> = Arc<[(K, Pair<T>)]>;

#[derive(Clone, Copy)]
pub(super) struct Link {
    rates: Pair<(u64, u64)>,
    peaks: Pair<PacketProblems>,
}

pub(super) struct Readings {
    pub(super) mode: Mode,
    pub(super) totals: Vec<(&'static str, Pair<u8>)>,
    pub(super) activity: Vec<(memory_activity::Metric, Pair<u64>)>,
    pub(super) pressure: Vec<(&'static str, Pair<u16>)>,
    pub(super) links: Arc<[(network::InterfaceId, Link)]>,
    pub(super) devices: Rows<disk::Device, BlockIoUsage>,
    pub(super) cores: Rows<u32, u8>,
}

impl Readings {
    pub(super) fn new([before, after]: Pair<&Slot>, changes_only: bool) -> Self {
        let pair = |measurement: fn(&Slot) -> Option<u8>| {
            [before, after].map(|slot| slot.and_then(measurement))
        };
        let totals = [
            ("Total CPU", pair(|slot| slot.total)),
            ("RAM used", pair(|slot| slot.memory.ram)),
            ("Swap used", pair(|slot| slot.memory.swap)),
        ]
        .into_iter()
        .filter(|(_, pair)| visible(pair, changes_only))
        .collect();
        let activity = memory_activity::Metric::ALL
            .into_iter()
            .map(|metric| {
                (
                    metric,
                    [before, after]
                        .map(|slot| slot.and_then(|slot| slot.memory_activity.get(metric))),
                )
            })
            .filter(|(_, pair)| pair.iter().any(Option::is_some) && visible(pair, changes_only))
            .collect();
        let values = |slot: Option<&Slot>| {
            slot.map_or([None; pressure::METRICS.len()], |slot| slot.pressure)
        };
        let pressure = pressure::METRICS
            .into_iter()
            .zip(values(before).into_iter().zip(values(after)))
            .map(|(name, (before, after))| (name, [before, after]))
            .filter(|(_, pair)| pair.iter().any(Option::is_some) && visible(pair, changes_only))
            .collect();
        // A packet counter can change while both byte rates stay flat.
        // Match by name and kernel index before applying Changes only.
        let links = aligned(before.map(|s| &s.network), after.map(|s| &s.network))
            .into_iter()
            .filter_map(|(id, rates)| {
                let peaks = [before, after].map(|slot| slot?.packet_problem_peaks.get(id).copied());
                (visible(&rates, changes_only) || visible(&peaks, changes_only))
                    .then(|| (id.clone(), Link { rates, peaks }))
            })
            .collect();
        Self {
            mode: Mode {
                comparing: before.is_some(),
                changes_only,
            },
            totals,
            activity,
            pressure,
            links,
            devices: paired(
                before.map(|slot| &slot.block),
                after.map(|slot| &slot.block),
                changes_only,
            ),
            cores: paired(
                before.map(|slot| &slot.cores),
                after.map(|slot| &slot.cores),
                changes_only,
            ),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Mode {
    comparing: bool,
    changes_only: bool,
}

impl Mode {
    pub(super) fn show_peaks(self, link: Link) -> bool {
        link.peaks.iter().any(Option::is_some) && visible(&link.peaks, self.changes_only)
    }

    pub(super) fn link_priority(self, link: Link) -> (u64, u64) {
        // Preserve the busiest links when counters are absent or quiet, but
        // keep an isolated drop visible even on an otherwise quiet interface.
        let peak = PACKET_COUNTERS
            .into_iter()
            .map(|(_, read)| link.peaks.map(|p| p.map(read)))
            .filter(|pair| visible(pair, self.changes_only))
            .flatten()
            .flatten()
            .max()
            .unwrap_or(0);
        let rate = link
            .rates
            .into_iter()
            .flatten()
            .map(|(rx, tx)| rx.max(tx))
            .max()
            .unwrap_or(0);
        (peak, rate)
    }

    pub(super) fn percent(self, pair: Pair<u8>) -> String {
        Unit::Percent.reading(pair, self.comparing)
    }

    pub(super) fn pressure(self, pair: Pair<u16>) -> String {
        Unit::Pressure.reading(pair, self.comparing)
    }

    pub(super) fn activity(self, metric: memory_activity::Metric, pair: Pair<u64>) -> String {
        Unit::Activity(metric).reading(pair, self.comparing)
    }

    pub(super) fn link(self, link: Link) -> String {
        let rx = self.rate("RX", link.rates.map(|rates| rates.map(|(rx, _)| rx)));
        let tx = self.rate("TX", link.rates.map(|rates| rates.map(|(_, tx)| tx)));
        let peaks = link.peaks;
        if !self.show_peaks(link) {
            return join([rx, tx]);
        }
        if peaks
            .iter()
            .flatten()
            .all(|p| *p == PacketProblems::default())
        {
            let quiet = match peaks {
                [None, Some(_)] if self.comparing => {
                    "Errors and drops · Before Unavailable · After 0"
                }
                [Some(_), None] => "Errors and drops · Before 0 · After Unavailable",
                [Some(_), Some(_)] => "No errors or drops in either interval",
                _ => "No errors or drops",
            };
            return join([rx, tx, Some(quiet.into())]);
        }
        let counters = PACKET_COUNTERS
            .map(|(name, read)| self.metric(name, peaks.map(|p| p.map(read)), Unit::Count));
        join([rx, tx, Some(format!("Peak increases · {}", join(counters)))])
    }

    pub(super) fn device(self, pair: Pair<BlockIoUsage>) -> String {
        let busy = pair.map(|usage| usage.map(|usage| usage.busy_percent));
        let busy = visible(&busy, self.changes_only).then(|| {
            let value = self.percent(busy);
            if self.comparing {
                format!("Busy {value}")
            } else {
                format!("{value} busy")
            }
        });
        let read = self.rate(
            "Read",
            pair.map(|usage| usage.map(|usage| usage.read_bytes_per_second)),
        );
        let write = self.rate(
            "Write",
            pair.map(|usage| usage.map(|usage| usage.write_bytes_per_second)),
        );
        let timing =
            pair.map(|usage| usage.map_or_else(BlockIoTiming::default, |usage| usage.timing));
        let read_wait = self.metric(
            "Read wait",
            timing.map(|timing| timing.read_wait_micros),
            Unit::Wait,
        );
        let write_wait = self.metric(
            "Write wait",
            timing.map(|timing| timing.write_wait_micros),
            Unit::Wait,
        );
        let queue = self.metric(
            "Avg queue",
            timing.map(|timing| timing.average_queue_thousandths),
            Unit::Queue,
        );
        join([busy, read, write, read_wait, write_wait, queue])
    }

    fn rate(self, name: &str, pair: Pair<u64>) -> Option<String> {
        self.metric(name, pair, Unit::Throughput)
    }

    fn metric(self, name: &str, pair: Pair<u64>, unit: Unit) -> Option<String> {
        (pair.iter().any(Option::is_some) && visible(&pair, self.changes_only))
            .then(|| format!("{name} {}", unit.reading(pair, self.comparing)))
    }
}

fn join<const N: usize>(fields: [Option<String>; N]) -> String {
    fields.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[derive(Clone, Copy)]
enum Unit {
    Count,
    Percent,
    Pressure,
    Throughput,
    Wait,
    Queue,
    Activity(memory_activity::Metric),
}

impl Unit {
    fn format(self, value: u64, delta: bool) -> String {
        let suffix = if delta { " pp" } else { "%" };
        match self {
            Self::Count => value.to_string(),
            Self::Percent => format!("{value}{suffix}"),
            Self::Pressure => format!("{}{suffix}", pressure_decimal(value)),
            Self::Throughput => format!("{}/s", bytes(value)),
            Self::Wait => BlockIoTiming::format_wait(value),
            Self::Queue => BlockIoTiming::format_queue(value),
            Self::Activity(metric) => metric.format(value),
        }
    }

    fn reading(self, values: [Option<impl Into<u64>>; 2], compare: bool) -> String {
        let [before, after] = values.map(|value| value.map(Into::into));
        let display = |value: Option<u64>| {
            value.map_or_else(|| "Unavailable".into(), |value| self.format(value, false))
        };
        if !compare {
            return display(after);
        }
        let mut text = format!("Before {} · After {}", display(before), display(after));
        if let Some((before, after)) = before.zip(after) {
            let change = signed_delta(before, after, |value| self.format(value, true));
            text.push_str(&format!(" · Change {change}"));
        }
        text
    }
}

fn visible<T: PartialEq>(pair: &Pair<T>, changes_only: bool) -> bool {
    !changes_only || pair[0] != pair[1]
}

fn paired<K: Clone + Ord, V: Copy + PartialEq>(
    before: Option<&BTreeMap<K, V>>,
    after: Option<&BTreeMap<K, V>>,
    changes_only: bool,
) -> Rows<K, V> {
    aligned(before, after)
        .into_iter()
        .filter(|(_, pair)| visible(pair, changes_only))
        .map(|(id, pair)| (id.clone(), pair))
        .collect()
}

fn aligned<'a, K: Ord, V: Copy>(
    before: Option<&'a BTreeMap<K, V>>,
    after: Option<&'a BTreeMap<K, V>>,
) -> BTreeMap<&'a K, Pair<V>> {
    let mut pairs = BTreeMap::<&K, [Option<V>; 2]>::new();
    for (side, readings) in [before, after].into_iter().enumerate() {
        for (id, &reading) in readings.into_iter().flatten() {
            pairs.entry(id).or_default()[side] = Some(reading);
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_peaks_distinguish_old_reports_from_quiet_intervals_and_filter_each_direction() {
        let single = Mode {
            comparing: false,
            changes_only: false,
        };
        let changes = Mode {
            comparing: true,
            changes_only: true,
        };
        let mut link = Link {
            rates: [Some((100, 200)); 2],
            peaks: [None, None],
        };
        assert_eq!(single.link(link), "RX 100 B/s · TX 200 B/s");
        link.peaks[1] = Some(PacketProblems::default());
        assert_eq!(
            single.link(link),
            "RX 100 B/s · TX 200 B/s · No errors or drops"
        );
        assert_eq!(
            changes.link(link),
            "Errors and drops · Before Unavailable · After 0"
        );
        link.peaks = [Some(PacketProblems {
            receive_errors: 4,
            transmit_errors: 42,
            ..Default::default()
        }); 2];
        assert!(changes.link(link).is_empty());
        let after = link.peaks[1].as_mut().unwrap();
        after.receive_errors = 1;
        after.transmit_drops = 7;
        assert_eq!(
            changes.link(link),
            "Peak increases · RX errors Before 4 · After 1 · Change −3 · TX drops Before 0 · After 7 · Change +7"
        );
        assert_eq!(changes.link_priority(link), (7, 200));
        assert_eq!(single.link_priority(link), (42, 200));
    }

    #[test]
    fn comparisons_distinguish_zero_from_missing_and_use_percentage_points() {
        assert_eq!(
            Unit::Percent.reading([Some(74u8), Some(25)], true),
            "Before 74% · After 25% · Change −49 pp"
        );
        assert_eq!(
            Unit::Pressure.reading([Some(975u16), Some(250)], true),
            "Before 9.75% · After 2.50% · Change −7.25 pp"
        );
        assert_eq!(
            Unit::Throughput.reading([Some(0u64), Some(2048)], true),
            "Before 0 B/s · After 2.0 KiB/s · Change +2.0 KiB/s"
        );
        assert_eq!(
            Unit::Throughput.reading([Some(u64::MAX), None], true),
            format!("Before {}/s · After Unavailable", bytes(u64::MAX))
        );
    }

    #[test]
    fn pairs_matching_interfaces_and_keeps_replacements_separate() {
        let interface = |index| network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index,
        };
        let before = BTreeMap::from([
            (interface(2), (4096, 0)),
            (interface(3), (10, 1)),
            (interface(5), (0, 0)),
        ]);
        let after = BTreeMap::from([
            (interface(3), (20, 0)),
            (interface(4), (0, 0)),
            (interface(5), (0, 0)),
        ]);
        let comparison = paired(Some(&before), Some(&after), true);
        assert_eq!(
            &*comparison,
            &[
                (interface(2), [Some((4096, 0)), None]),
                (interface(3), [Some((10, 1)), Some((20, 0))]),
                (interface(4), [None, Some((0, 0))]),
            ]
        );
        assert_eq!(paired(Some(&before), Some(&after), false).len(), 4);
        assert!(!visible(&[None::<u64>, None], true));
        assert!(visible(&[Some(4096), Some(4097)], true));
    }
}
