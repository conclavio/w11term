//! Separate packet counter changes from byte rates. Each peak is the largest
//! observed change between two consecutive readings, never a cumulative total.
use super::*;
use w11term::ssh::health::PacketProblemReading;

fn retain_max(peak: &mut PacketProblems, value: PacketProblems) {
    peak.receive_errors = peak.receive_errors.max(value.receive_errors);
    peak.receive_drops = peak.receive_drops.max(value.receive_drops);
    peak.transmit_errors = peak.transmit_errors.max(value.transmit_errors);
    peak.transmit_drops = peak.transmit_drops.max(value.transmit_drops);
}

impl Slot {
    pub(super) fn add_traffic<'a>(
        &mut self,
        readings: impl Iterator<Item = (&'a network::InterfaceId, network::Interval)> + Clone,
    ) {
        self.add_network(readings.clone().map(|(id, point)| (id, point.rates)));
        // Interface churn within a bucket can evict byte-rate entries.
        self.packet_problem_peaks
            .retain(|id, _| self.network.contains_key(id));
        for (id, point) in readings {
            if let PacketProblemReading::Counted(value) = point.problems {
                self.packet_problem_peaks
                    .entry(id.clone())
                    .and_modify(|peak| retain_max(peak, value))
                    .or_insert(value);
            }
        }
    }
}

impl Window {
    pub(super) fn packet_series(
        &self,
        id: &network::InterfaceId,
    ) -> [Option<PacketProblems>; SLOTS] {
        self.series(|slot| slot.packet_problem_peaks.get(id).copied())
    }

    pub(super) fn packet_charts(&self, id: &network::InterfaceId, name: &str) -> View {
        let series = self.packet_series(id);
        let Some(peak) = peaks(&series) else {
            return caption("No comparable packet counters in this window.").into();
        };
        let measured = series.iter().flatten().count();
        let label = format!(
            "{name} · Peak packet increases · RX errors {}, drops {} · TX errors {}, drops {}",
            peak.receive_errors, peak.receive_drops, peak.transmit_errors, peak.transmit_drops
        );
        let note = if peak == PacketProblems::default() {
            format!("No errors or drops · {measured} of {SLOTS} intervals measured")
        } else {
            format!("Peak increases per sample · {measured} of {SLOTS} intervals measured")
        };
        let mut rows = vec![KeyedView::new(
            "coverage",
            caption(&note)
                .automation_name(&label)
                .text_wrapping(TextWrapping::Wrap),
        )];
        let scale = peak
            .receive_errors
            .max(peak.transmit_errors)
            .max(peak.receive_drops)
            .max(peak.transmit_drops);
        let mut append = |title: &'static str, read: fn(PacketProblems) -> u64| {
            // Keep quiet interfaces compact. Counted zero still draws a bar
            // in a series with activity, while a gap stays a dot.
            if read(peak) == 0 {
                return;
            }
            if let Some(plot) = chart(
                &format!("{name} {title}"),
                series.map(|p| p.map(read)),
                scale,
                12.0,
                |value| value.to_string(),
            ) {
                rows.push(KeyedView::new(
                    title,
                    chart_row(&format!("{title} · {}", read(peak)), plot),
                ));
            }
        };
        append("RX errors", |p| p.receive_errors);
        append("RX drops", |p| p.receive_drops);
        append("TX errors", |p| p.transmit_errors);
        append("TX drops", |p| p.transmit_drops);
        StackPanel::new().spacing(3.0).keyed_children(rows)
    }
}

fn peaks(series: &[Option<PacketProblems>]) -> Option<PacketProblems> {
    series.iter().copied().flatten().reduce(|mut peak, value| {
        retain_max(&mut peak, value);
        peak
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(index: u32) -> network::InterfaceId {
        network::InterfaceId {
            name: (&b"eth0"[..]).into(),
            index,
        }
    }

    fn point(problems: PacketProblemReading) -> network::Interval {
        network::Interval {
            rates: (0, 0),
            problems,
        }
    }

    fn slot(history: &mut History, at: Instant, uptime: u64) -> &mut Slot {
        history.advance(at, uptime);
        history.add(
            None,
            std::iter::empty(),
            MemoryUsage {
                ram: Some(40),
                swap: None,
            },
        );
        history.current_slot().unwrap()
    }

    #[test]
    fn retains_independent_spikes_then_expires_them_without_filling_gaps() {
        use PacketProblemReading::*;
        let mut history = History::default();
        let start = Instant::now();
        let id = interface(2);
        let first = PacketProblems {
            receive_errors: 2,
            receive_drops: 7,
            ..Default::default()
        };
        let second = PacketProblems {
            receive_errors: 1,
            transmit_drops: 3,
            ..Default::default()
        };
        let add = |history: &mut History, n, reading| {
            slot(
                history,
                start + POLL * n,
                300 + u64::from(n) * POLL.as_secs(),
            )
            .add_traffic([(&id, point(reading))].into_iter());
        };
        add(&mut history, 0, Measuring);
        assert_eq!(peaks(&history.window().packet_series(&id)), None);
        add(&mut history, 1, Counted(first));
        let frozen = history.window();
        add(&mut history, 1, Counted(second));
        add(&mut history, 1, Counted(PacketProblems::default()));
        add(&mut history, 2, Unavailable);
        add(&mut history, 3, Counted(PacketProblems::default()));
        let series = history.window().packet_series(&id);
        let combined = PacketProblems {
            transmit_drops: 3,
            ..first
        };
        assert_eq!(
            &series[SLOTS - 4..],
            &[None, Some(combined), None, Some(PacketProblems::default())]
        );
        assert_eq!(peaks(&series), Some(combined));
        assert_eq!(peaks(&frozen.packet_series(&id)), Some(first));
        assert_eq!(peaks(&history.window().packet_series(&interface(3))), None);
        add(&mut history, SLOTS as u32 + 1, Measuring);
        assert_eq!(
            peaks(&history.window().packet_series(&id)),
            Some(PacketProblems::default())
        );
        slot(&mut history, start + POLL * (SLOTS as u32 + 2), 1);
        assert_eq!(peaks(&history.window().packet_series(&id)), None);
    }

    #[test]
    fn interface_churn_evicts_packet_data_together_with_byte_rates() {
        let mut history = History::default();
        let slot = slot(&mut history, Instant::now(), 300);
        let ids: Vec<_> = (1..=MAX_INTERFACES as u32).map(interface).collect();
        let extreme = PacketProblems {
            transmit_errors: u64::MAX,
            ..Default::default()
        };
        slot.add_traffic(
            ids.iter()
                .map(|id| (id, point(PacketProblemReading::Counted(extreme)))),
        );
        assert_eq!(slot.packet_problem_peaks.len(), MAX_INTERFACES);
        let new = interface(MAX_INTERFACES as u32 + 1);
        slot.add_traffic([(&new, point(PacketProblemReading::Measuring))].into_iter());
        assert_eq!(slot.network.len(), 1);
        assert!(slot.packet_problem_peaks.is_empty());
    }
}
