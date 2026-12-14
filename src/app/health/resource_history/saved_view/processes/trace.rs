//! A history row follows a single PID and start time inside a frozen window.
//! Each series uses its own host peak. A rank cutoff cannot imply zero.
use super::*;

type Identity = (u32, u64);

#[derive(Clone, Copy, Default)]
struct Point<'a> {
    ranking: Option<&'a Ranking>,
    row: Option<&'a RankedProcess>,
}

impl<'a> Point<'a> {
    fn new(ranking: Option<&'a Ranking>, identity: Identity) -> Self {
        let row = ranking.and_then(|r| r.rows.iter().find(|p| (p.pid, p.started) == identity));
        Self { ranking, row }
    }

    fn value(self, cpu: bool) -> String {
        match (self.ranking, self.row) {
            (_, Some(row)) => row.value(cpu),
            (Some(_), None) => "Not listed".into(),
            _ => "No sample".into(),
        }
    }
}

type Series<'a> = [Point<'a>; SLOTS];

struct Trace<'a> {
    cpu: Series<'a>,
    rss: Series<'a>,
}

impl<'a> Trace<'a> {
    fn new(window: &'a Window, identity: Identity) -> Self {
        let mut cpu = [Point::default(); SLOTS];
        let mut rss = cpu;
        for (i, (_, slot)) in window.intervals().enumerate() {
            if let Some(slot) = slot {
                cpu[i] = Point::new(slot.processes.cpu.as_ref(), identity);
                rss[i] = Point::new(slot.processes.memory.as_ref(), identity);
            }
        }
        Self { cpu, rss }
    }

    fn name(&self, index: usize) -> Option<&str> {
        [self.cpu[index], self.rss[index]]
            .into_iter()
            .filter_map(|p| Some((p.ranking?.at, p.row?)))
            .max_by_key(|(time, _)| *time)
            .map(|(_, p)| p.name.as_str())
    }

    fn destination(&self, jump: Jump, selected: usize) -> Option<usize> {
        match jump {
            Jump::Earlier => (0..selected).rev().find(|&i| self.name(i).is_some()),
            Jump::Later => ((selected + 1)..SLOTS).find(|&i| self.name(i).is_some()),
            Jump::Peak(cpu) => {
                let points = if cpu { &self.cpu } else { &self.rss };
                points
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| Some((p.row?.amount, i)))
                    .max()
                    .map(|(_, i)| i)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Jump {
    Earlier,
    Later,
    Peak(bool),
}

#[derive(Clone, Copy)]
enum Change {
    Follow(Identity),
    Jump(Jump),
    Close,
}

#[derive(Clone, Copy)]
pub struct TraceAction {
    current: Option<Identity>,
    inspection: Inspection,
    change: Change,
}

impl TerminalApp {
    pub(in crate::app::health) fn trace_saved_process(
        &mut self,
        visit: &Arc<()>,
        action: TraceAction,
    ) {
        let Some(saved::ViewState::History(State::Ready {
            loaded,
            visit: current,
            expanded,
            inspection,
            baseline_picker: None,
            ..
        })) = &mut self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(visit, current)
            || loaded.process_search.active()
            || loaded.source.kind() != SourceKind::Recent
            || !expanded[PROCESSES_SECTION]
            || action.current != loaded.tracked_process
            || action.inspection != *inspection
        {
            return;
        }
        match action.change {
            Change::Close => loaded.tracked_process = None,
            Change::Follow(identity) => {
                let trace = Trace::new(&loaded.doc.window, identity);
                if trace.name(inspection.selected).is_some()
                    || inspection.baseline.is_some_and(|i| trace.name(i).is_some())
                {
                    loaded.tracked_process = Some(identity);
                }
            }
            Change::Jump(jump) => {
                if let Some(identity) = loaded.tracked_process
                    && let Some(index) = Trace::new(&loaded.doc.window, identity)
                        .destination(jump, inspection.selected)
                {
                    inspection.selected = index;
                    expanded[0] = true;
                }
            }
        }
    }
}

pub(super) struct Controls<'a> {
    inspection: Inspection,
    current: Option<Identity>,
    visit: &'a Arc<()>,
    ctx: &'a ViewContext<TerminalApp>,
}

impl<'a> Controls<'a> {
    pub(super) fn new(
        loaded: &Loaded,
        inspection: Inspection,
        visit: &'a Arc<()>,
        ctx: &'a ViewContext<TerminalApp>,
    ) -> Self {
        Self {
            inspection,
            current: loaded.tracked_process,
            visit,
            ctx,
        }
    }

    fn click(&self, change: Change) -> Callback<()> {
        let action = TraceAction {
            current: self.current,
            inspection: self.inspection,
            change,
        };
        let visit = self.visit.clone();
        self.ctx
            .callback(move |_| Message::Health(Action::SavedHistoryTrace(visit.clone(), action)))
    }

    pub(super) fn row(&self, cpu: bool, row: &RankedProcess, content: View) -> View {
        let metric = if cpu { "CPU" } else { "RSS" };
        let label = format!("Show {metric} history for {} · PID {}", row.name, row.pid);
        Grid::new().children((
            content,
            Button::new()
                .automation_name(&label)
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .vertical_alignment(VerticalAlignment::Stretch)
                .padding(0.0)
                .on_click(self.click(Change::Follow((row.pid, row.started))))
                .content("")
                .tooltip_with(title_tools::below(label)),
        ))
    }

    pub(super) fn panel(&self, window: &Window, identity: Identity) -> View {
        let trace = Trace::new(window, identity);
        let selected = self.inspection.selected;
        let Some(name) = trace
            .name(selected)
            .or_else(|| (0..SLOTS).rev().find_map(|i| trace.name(i)))
        else {
            return View::empty();
        };
        let button = |column, label: &str, glyph: &str, change| {
            let enabled = match change {
                Change::Jump(jump) => trace
                    .destination(jump, selected)
                    .is_some_and(|i| i != selected),
                _ => true,
            };
            title_tools::button(label)
                .grid_column(column)
                .width(30.)
                .height(30.)
                .is_enabled(enabled)
                .on_click(self.click(change))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                )
        };
        let graph = |label: &str, cpu: bool, points: &Series<'_>| {
            let jump = Jump::Peak(cpu);
            let Some(index) = trace.destination(jump, selected) else {
                return caption(&format!("{label} · Never ranked in this history")).into();
            };
            let reading = points[selected];
            let peak = points[index].row.unwrap().amount;
            let values = points.map(|point| point.row.map(|p| p.amount));
            let plot = chart(
                &format!("Process {label}"),
                values,
                peak.max(if cpu { 1000 } else { 1 }),
                14.,
                |n| RankedProcess::format(n, cpu),
            )
            .unwrap();
            let status = format!(
                "{label} · {} · Peak {}",
                reading.value(cpu),
                RankedProcess::format(peak, cpu)
            );
            let hint = reading.ranking.map_or_else(
                || "No process sample at this peak".into(),
                |ranking| {
                    let stamp = stamp(ranking);
                    reading
                        .row
                        .map_or(stamp.clone(), |row| format!("{} · {stamp}", row.name))
                },
            );
            StackPanel::new().spacing(2.).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        caption(&status)
                            .vertical_alignment(VerticalAlignment::Center)
                            .tooltip_with(title_tools::below(hint)),
                        button(
                            1,
                            &format!("Jump to process {label} peak"),
                            "\u{e9d9}",
                            Change::Jump(jump),
                        ),
                    )),
                plot,
            ))
        };
        let age = (SLOTS - 1 - selected) as u64 * POLL.as_secs();
        let time = if age == 0 {
            "Latest".into()
        } else {
            format!("{age} s before latest")
        };
        Border::new()
            .background(Color::rgb(35, 37, 41))
            .padding(Thickness::xy(8., 6.))
            .content(
                StackPanel::new().spacing(3.).children((
                    Grid::new()
                        .columns([
                            GridLength::STAR,
                            GridLength::Auto,
                            GridLength::Auto,
                            GridLength::Auto,
                        ])
                        .children((
                            TextBlock::new()
                                .text(format!("{name} · PID {}", identity.0))
                                .font_size(13.)
                                .text_wrapping(TextWrapping::Wrap)
                                .vertical_alignment(VerticalAlignment::Center),
                            button(
                                1,
                                "Previous ranked interval",
                                "\u{e76b}",
                                Change::Jump(Jump::Earlier),
                            ),
                            button(
                                2,
                                "Next ranked interval",
                                "\u{e76c}",
                                Change::Jump(Jump::Later),
                            ),
                            button(3, "Close process history", "\u{e711}", Change::Close),
                        )),
                    caption(&format!("{time} · Dots mark missing or unlisted readings")),
                    graph("CPU", true, &trace.cpu),
                    graph("RSS", false, &trace.rss),
                )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Window {
        let mut history = History::default();
        let start = Instant::now();
        for (i, pid, started, name, cpu, rss) in [
            (0, 42, 7, "server", Some(1400), Some(1024)),
            (2, 43, 7, "neighbor", Some(2000), None),
            (3, 42, 7, "worker", Some(1400), Some(4096)),
            (4, 42, 8, "worker", Some(9000), Some(65536)),
        ] {
            history.advance(start + POLL * i, 120 + u64::from(i) * POLL.as_secs());
            history.add(Some(75), std::iter::empty(), MemoryUsage::default());
            let ranking = |amount| Ranking {
                at: "2026-12-10T10:16:29Z".parse().unwrap(),
                percent: 75,
                partial: false,
                rows: Arc::from([RankedProcess {
                    pid,
                    started,
                    name: name.into(),
                    amount,
                }]),
            };
            history.current_slot().unwrap().processes = Peaks {
                cpu: cpu.map(ranking),
                memory: rss.map(ranking),
            };
        }
        history.window()
    }

    #[test]
    fn jumps_skip_missing_rows_and_reused_pids_and_choose_the_latest_tied_peak() {
        let window = fixture();
        let trace = Trace::new(&window, (42, 7));
        let first = SLOTS - 5;
        let last = SLOTS - 2;
        assert_eq!(trace.name(first), Some("server"));
        assert_eq!(trace.name(last), Some("worker"));
        assert_eq!(trace.destination(Jump::Earlier, last), Some(first));
        assert_eq!(trace.destination(Jump::Later, first), Some(last));
        assert_eq!(trace.destination(Jump::Later, last), None);
        assert_eq!(trace.destination(Jump::Earlier, first), None);
        assert_eq!(trace.destination(Jump::Peak(true), first), Some(last));
        assert_eq!(trace.destination(Jump::Peak(false), first), Some(last));
        assert_eq!(
            Trace::new(&window, (43, 7)).destination(Jump::Peak(false), last),
            None
        );
    }

    #[test]
    fn missing_samples_and_rank_cutoffs_are_distinct_and_never_zero() {
        let window = fixture();
        let trace = Trace::new(&window, (42, 7));
        assert_eq!(trace.cpu[SLOTS - 5].value(true), "140.0%");
        assert_eq!(trace.cpu[SLOTS - 4].value(true), "No sample");
        assert_eq!(trace.cpu[SLOTS - 3].value(true), "Not listed");
        assert_eq!(trace.rss[SLOTS - 3].value(false), "No sample");
        assert_eq!(trace.rss[SLOTS - 1].value(false), "Not listed");
        assert!(trace.cpu[SLOTS - 1].row.is_none());
    }
}
