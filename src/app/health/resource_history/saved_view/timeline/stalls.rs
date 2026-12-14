//! Synchronized pressure stall peaks from the recorded Linux avg10 series.
//! Older kernels and partial captures can have just one of Some and Full.
use super::*;

pub(super) const COLORS: [[u8; 3]; 2] = [[250, 199, 108], [248, 132, 115]];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stalls {
    Cpu,
    Memory,
    Io,
}

impl Stalls {
    // Match pressure::METRICS in the history format.
    pub(in super::super) fn from_metric(metric: usize) -> Self {
        match metric {
            0 => Self::Cpu,
            1 | 2 => Self::Memory,
            3 | 4 => Self::Io,
            _ => unreachable!(),
        }
    }

    pub(in super::super) fn metrics(self) -> std::ops::Range<usize> {
        match self {
            Self::Cpu => 0..1,
            Self::Memory => 1..3,
            Self::Io => 3..5,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Io => "I/O",
        }
    }

    fn chart(self, window: &Window) -> Option<Plot> {
        let mut metrics = self.metrics().filter(|&i| reported(window, i));
        let first = metrics.next()?;
        let second = metrics.next();
        let (labels, colors): (&[&str], _) = match (first, second) {
            (_, Some(_)) => (&["Some", "Full"], COLORS),
            (2 | 4, _) => (&["Full"], [COLORS[1]; 2]),
            _ => (&["Some"], COLORS),
        };
        let values = window
            .series(|slot| {
                Some([
                    slot.pressure[first].map(u64::from),
                    second.and_then(|i| slot.pressure[i]).map(u64::from),
                ])
            })
            .map(Option::unwrap_or_default);
        let peak = values.iter().flatten().flatten().copied().max()?;
        Some(Plot {
            labels,
            colors,
            values,
            peak,
            measure: Measure::Pressure,
        })
    }
}

fn reported(window: &Window, metric: usize) -> bool {
    window.measured.iter().any(|s| s.pressure[metric].is_some())
}

pub(super) fn available(window: &Window) -> Vec<Stalls> {
    [Stalls::Cpu, Stalls::Memory, Stalls::Io]
        .into_iter()
        .filter(|s| s.metrics().any(|i| reported(window, i)))
        .collect()
}

pub(super) fn plot(input: &Input) -> Option<Plot> {
    input.sources.stalls?.chart(&input.window)
}

fn change(visit: &Arc<()>, next: Option<Stalls>) -> Message {
    Message::Health(Action::SavedHistorySource(
        visit.clone(),
        ChartSource::Stalls(next),
    ))
}

impl Timeline {
    pub(super) fn stall_view(&self, input: &Input) -> View {
        let Some(&first) = self.stalls.first() else {
            return View::empty();
        };
        let state = self.scene.borrow();
        let plot = state.plots[STALL_BAND].as_ref();
        let open = plot.is_some();
        let label = if open {
            "Hide pressure stalls"
        } else {
            "Show pressure stalls"
        };
        let visit = input.visit.clone();
        let toggle = title_tools::button(label)
            .width(30.)
            .height(30.)
            .on_click(
                input
                    .sender
                    .callback(move |_| change(&visit, (!open).then_some(first))),
            )
            .content(
                FontIcon::new()
                    .glyph(if open { "\u{e70e}" } else { "\u{e70d}" })
                    .tooltip_with(title_tools::below(label)),
            );
        let header = Grid::new()
            .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .column_spacing(4.);
        let (Some(resource), Some(plot)) = (input.sources.stalls, plot) else {
            return header.children((
                toggle,
                caption("Pressure stalls · 10 s averages")
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center),
            ));
        };
        let names: Vec<_> = self
            .stalls
            .iter()
            .map(|s| format!("{} pressure", s.name()))
            .collect();
        let resources = self.stalls.clone();
        let picker = throughput::picker(
            input,
            &names,
            "Timeline pressure resource",
            resources.iter().position(|s| *s == resource).unwrap(),
            move |i| ChartSource::Stalls(resources.get(i).copied()),
        );
        let label = format!(
            "Pressure interval history · {} · {}",
            resource.name(),
            plot.readings(input.selected, " · ")
        );
        StackPanel::new().spacing(3.).children((
            header.children((
                toggle,
                Grid::new().grid_column(1).children((picker,)),
                caption(&format!("Peak {}", pressure_percent(plot.peak)))
                    .grid_column(2)
                    .vertical_alignment(VerticalAlignment::Center),
            )),
            self.chart(input, STALL_BAND, &label),
            caption("10 s peaks · Some = any task stalled · Full = all non-idle tasks stalled"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(history: &mut History, now: Instant, at: u32, values: [Option<u16>; 5]) {
        history.advance(now + POLL * at, 100 + u64::from(at) * 5);
        history.add(
            Some(30),
            std::iter::empty(),
            MemoryUsage {
                ram: None,
                swap: None,
            },
        );
        history.current_slot().unwrap().pressure = values;
    }

    #[test]
    fn partial_recordings_show_only_reported_series_and_keep_small_stalls() {
        let mut history = History::default();
        assert!(available(&history.window()).is_empty());
        let now = Instant::now();
        sample(&mut history, now, 0, [Some(1), None, None, None, Some(0)]);
        let window = history.window();
        assert_eq!(available(&window), [Stalls::Cpu, Stalls::Io]);
        assert!(Stalls::Memory.chart(&window).is_none());
        let cpu = Stalls::Cpu.chart(&window).unwrap();
        assert_eq!(cpu.canvas_height(), HEADER + ROW + 4.);
        assert_eq!(cpu.readings(SLOTS - 1, " · "), "Some 0.01%");
        let io = Stalls::Io.chart(&window).unwrap();
        assert_eq!(io.colors[0], COLORS[1]);
        assert_eq!(io.readings(SLOTS - 1, " · "), "Full 0.00%");
        assert_eq!(io.peak, 0);
        assert_eq!(io.height(0), 1.);
        for metric in 0..pressure::METRICS.len() {
            assert!(Stalls::from_metric(metric).metrics().contains(&metric));
        }
    }

    #[test]
    fn pressure_uses_a_shared_scale_and_leaves_gaps_in_each_series() {
        let mut history = History::default();
        let now = Instant::now();
        sample(
            &mut history,
            now,
            0,
            [None, Some(10000), Some(5000), None, None],
        );
        sample(&mut history, now, 2, [None, Some(251), None, None, None]);
        let mem = Stalls::Memory.chart(&history.window()).unwrap();
        assert_eq!(mem.peak, 10000);
        assert_eq!(mem.height(10000), 2. * mem.height(5000));
        assert_eq!(mem.readings(SLOTS - 3, " · "), "Some 100.00% · Full 50.00%");
        assert_eq!(mem.readings(SLOTS - 2, " · "), "Some – · Full –");
        assert_eq!(mem.readings(SLOTS - 1, " · "), "Some 2.51% · Full –");
    }
}
