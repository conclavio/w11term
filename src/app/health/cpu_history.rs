use super::*;
use std::collections::VecDeque;

const SLOTS: usize = 24;
const LONG_INTERVAL: Duration = Duration::from_secs(12);
const HEIGHTS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

#[derive(Default)]
pub(super) struct History {
    origin: Option<Instant>,
    previous: Option<Instant>,
    uptime: Option<u64>,
    slot: u64,
    measured: VecDeque<Arc<Slot>>,
}

#[derive(Clone)]
struct Slot {
    number: u64,
    total: Option<u8>,
    cores: BTreeMap<u32, u8>,
}

#[derive(Clone)]
pub(super) struct Window {
    latest: u64,
    measured: Arc<[Arc<Slot>]>,
}

pub(super) struct Sample {
    pub(super) total: Option<u8>,
    pub(super) cores: Arc<[(u32, Option<u8>)]>,
    pub(super) window: Window,
}

impl History {
    pub(super) fn interrupt(&mut self) {
        self.previous = None;
    }

    fn advance(&mut self, at: Instant, uptime: u64) -> bool {
        if self.uptime.is_some_and(|old| uptime < old) {
            *self = Self::default();
        }
        self.uptime = Some(uptime);
        let origin = *self.origin.get_or_insert(at);
        self.slot = at.saturating_duration_since(origin).as_secs() / POLL.as_secs();
        let first = self.slot.saturating_sub(SLOTS as u64 - 1);
        while self
            .measured
            .front()
            .is_some_and(|slot| slot.number < first)
        {
            self.measured.pop_front();
        }
        self.previous
            .replace(at)
            .is_some_and(|previous| at.saturating_duration_since(previous) <= LONG_INTERVAL)
    }

    fn add(&mut self, total: Option<u8>, cores: impl Iterator<Item = (u32, u8)>) {
        let mut cores = cores.peekable();
        if total.is_none() && cores.peek().is_none() {
            return;
        }
        if self
            .measured
            .back()
            .is_none_or(|slot| slot.number != self.slot)
        {
            self.measured.push_back(Arc::new(Slot {
                number: self.slot,
                total,
                cores: cores.collect(),
            }));
            return;
        }
        let slot = Arc::make_mut(self.measured.back_mut().unwrap());
        slot.total = slot.total.max(total);
        for (id, usage) in cores {
            slot.cores
                .entry(id)
                .and_modify(|peak| *peak = (*peak).max(usage))
                .or_insert(usage);
        }
    }

    fn window(&self) -> Window {
        Window {
            latest: self.slot,
            measured: self.measured.iter().cloned().collect(),
        }
    }

    pub(super) fn observe(
        &mut self,
        at: Instant,
        snapshot: &Snapshot,
        previous: Option<&Snapshot>,
    ) -> Sample {
        let consecutive = self.advance(at, snapshot.uptime_seconds);
        let previous = previous.filter(|_| consecutive);
        let total = previous.and_then(|before| snapshot.cpu.utilization(before.cpu));
        let cores: Arc<[_]> = snapshot
            .cores
            .iter()
            .map(|(&id, &ticks)| {
                let usage = previous
                    .and_then(|before| before.cores.get(&id))
                    .and_then(|&before| ticks.utilization(before));
                (id, usage)
            })
            .collect();
        self.add(
            total,
            cores
                .iter()
                .filter_map(|&(id, usage)| usage.map(|usage| (id, usage))),
        );
        Sample {
            total,
            cores,
            window: self.window(),
        }
    }
}

impl Window {
    fn series(&self, core: Option<u32>) -> [Option<u8>; SLOTS] {
        let mut series = [None; SLOTS];
        for slot in &*self.measured {
            let offset = (self.latest - slot.number) as usize;
            series[SLOTS - 1 - offset] = match core {
                Some(id) => slot.cores.get(&id).copied(),
                None => slot.total,
            };
        }
        series
    }

    pub(super) fn overview(&self) -> View {
        StackPanel::new().spacing(3.0).children((
            TextBlock::new().text("Recent CPU usage"),
            caption("Last 2 minutes · Dots mark missing intervals"),
            self.chart("Total CPU", None, 13.0),
        ))
    }

    fn chart(&self, name: &str, core: Option<u32>, font_size: f64) -> View {
        let points = self.series(core);
        let Some(peak) = points.iter().copied().flatten().max() else {
            return if core.is_none() {
                caption("Waiting for CPU history…").into()
            } else {
                View::empty()
            };
        };
        let plot: String = points
            .into_iter()
            .map(|point| match point {
                None => '·',
                Some(0) => '_',
                Some(usage) => HEIGHTS[(usize::from(usage) * HEIGHTS.len()).div_ceil(100) - 1],
            })
            .collect();
        let observed = points.iter().position(Option::is_some).unwrap_or(SLOTS);
        let samples: Vec<_> = points[observed..]
            .iter()
            .map(|point| point.map_or_else(|| "–".into(), |usage| format!("{usage}%")))
            .collect();
        RichTextBlock::new()
            .automation_name(format!("{name} history · Peak {peak}%"))
            .font_family("Consolas")
            .font_size(font_size)
            .text_wrapping(TextWrapping::NoWrap)
            .vertical_alignment(VerticalAlignment::Center)
            .paragraphs(RichText::single_paragraph([RichTextInline::Run(
                RichTextRun {
                    text: plot,
                    foreground: Some(Color::rgb(137, 195, 240)),
                    ..Default::default()
                },
            )]))
            .tooltip_with(title_tools::below(format!(
                "{name} history · Peak {peak}%\nOldest to newest\n{}",
                samples.join("  ")
            )))
    }
}

pub(super) fn core_rows(
    data: Arc<[(u32, Option<u8>)]>,
    window: Window,
    previous: Option<&Reading>,
) -> VirtualSource {
    let len = data.len();
    let keys: Rc<[u32]> = data.iter().map(|&(id, _)| id).collect();
    let revision = previous.map_or(0, |before| {
        let changed = before
            .snapshot
            .cores
            .keys()
            .copied()
            .ne(keys.iter().copied());
        before.cores.key_revision().wrapping_add(u64::from(changed))
    });
    VirtualSource::new(
        revision,
        len,
        move |index| keys[index],
        move |index| {
            let (id, value) = data[index];
            let name = format!("CPU {id}");
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    detail(&name, &percent(value)),
                    Border::new()
                        .grid_column(1)
                        .content(window.chart(&name, Some(id), 11.0)),
                ))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_peaks_in_each_slot_without_filling_gaps_or_reusing_other_cores() {
        let start = Instant::now();
        let mut history = History::default();
        assert!(!history.advance(start, 500));
        assert!(history.advance(start + Duration::from_secs(1), 501));
        history.add(Some(25), [(2, 100), (7, 0)].into_iter());
        let frozen = history.window();
        history.add(Some(12), [(2, 0), (7, 17)].into_iter());
        assert_eq!(history.window().series(None)[SLOTS - 1], Some(25));
        assert_eq!(history.window().series(Some(7))[SLOTS - 1], Some(17));
        assert_eq!(frozen.series(Some(7))[SLOTS - 1], Some(0));

        history.interrupt();
        assert!(!history.advance(start + Duration::from_secs(6), 506));
        assert!(history.advance(start + Duration::from_secs(11), 511));
        history.add(Some(0), [(7, 0)].into_iter());
        let window = history.window();
        assert_eq!(
            &window.series(None)[SLOTS - 3..],
            &[Some(25), None, Some(0)]
        );
        assert_eq!(
            &window.series(Some(2))[SLOTS - 3..],
            &[Some(100), None, None]
        );
        assert_eq!(
            &window.series(Some(7))[SLOTS - 3..],
            &[Some(17), None, Some(0)]
        );
    }

    #[test]
    fn restarts_the_baseline_after_a_long_pause_and_drops_old_or_rebooted_data() {
        let start = Instant::now();
        let mut history = History::default();
        assert!(!history.advance(start, 900));
        assert!(history.advance(start + Duration::from_secs(5), 905));
        history.add(Some(80), std::iter::empty());
        assert!(!history.advance(start + Duration::from_secs(25), 925));
        assert_eq!(history.window().series(None)[SLOTS - 5], Some(80));
        assert!(!history.advance(start + Duration::from_secs(125), 1025));
        assert_eq!(history.window().series(None), [None; SLOTS]);

        assert!(history.advance(start + Duration::from_secs(130), 1030));
        history.add(Some(30), std::iter::empty());
        assert!(!history.advance(start + Duration::from_secs(135), 3));
        assert_eq!(history.window().series(None), [None; SLOTS]);
    }
}
