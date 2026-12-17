use super::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};
use w11term::ssh::health::HISTORY_SLOTS;
use w11term::ssh::health::process_threads::{LIMIT, ThreadReading};

const PAGE: usize = 20;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Latest,
    Peak,
    Mean,
    Tid,
}

impl Order {
    const OPTIONS: [(Self, &str); 4] = [
        (Self::Latest, "Latest CPU"),
        (Self::Peak, "Peak CPU"),
        (Self::Mean, "Mean CPU"),
        (Self::Tid, "Thread ID"),
    ];

    fn sort(self, threads: &mut [&ThreadReading], history: &History) {
        // Incoming rows are ordered by latest usage then TID. A stable sort
        // keeps that order for ties. Missing readings follow real zeroes.
        match self {
            Self::Latest => {}
            Self::Tid => threads.sort_unstable_by_key(|thread| thread.tid),
            Self::Peak | Self::Mean => {
                threads.sort_by_cached_key(|thread| Reverse(self.summary(&history.series(thread))))
            }
        }
    }

    fn summary(self, series: &[Option<u64>]) -> Option<u64> {
        let measured = series.iter().flatten().copied();
        if self != Self::Mean {
            return measured.max();
        }
        // Each successful one-second probe has equal weight. Round to the
        // displayed tenth of a percent without counting missed intervals.
        let count = measured.clone().count() as u128;
        let total: u128 = measured.map(u128::from).sum();
        (total + count / 2).checked_div(count).map(|n| n as u64)
    }
}

fn percentage(tenths: u64) -> String {
    format!("{}.{}%", tenths / 10, tenths % 10)
}

// Keep at most one bounded map per five-second slot, independent of the
// active filter. Missing and newly created threads are gaps, never zeroes.
#[derive(Default)]
pub(super) struct History {
    latest: Option<u64>,
    samples: VecDeque<Sample>,
}

struct Sample {
    slot: u64,
    usage: BTreeMap<(NonZeroU32, u64), u64>,
}

impl History {
    pub(super) fn observe(&mut self, slot: u64, snapshot: Option<&ThreadSnapshot>) {
        if self.latest.is_some_and(|last| slot < last) {
            return;
        }
        self.latest = Some(slot);
        let oldest = slot.saturating_sub(HISTORY_SLOTS as u64 - 1);
        while self.samples.front().is_some_and(|s| s.slot < oldest) {
            self.samples.pop_front();
        }
        let Some(snapshot) = snapshot else { return };
        // Pausing and resuming within the same slot replaces the reading.
        if self.samples.back().is_some_and(|s| s.slot == slot) {
            self.samples.pop_back();
        }
        let usage = snapshot
            .threads
            .iter()
            .filter_map(|thread| Some(((thread.tid, thread.started), thread.cpu_tenths_percent?)))
            .collect();
        self.samples.push_back(Sample { slot, usage });
    }

    fn series(&self, thread: &ThreadReading) -> [Option<u64>; HISTORY_SLOTS] {
        let mut points = [None; HISTORY_SLOTS];
        if let Some(latest) = self.latest {
            for sample in &self.samples {
                let offset = (latest - sample.slot) as usize;
                points[HISTORY_SLOTS - 1 - offset] =
                    sample.usage.get(&(thread.tid, thread.started)).copied();
            }
        }
        points
    }
}

impl Browser {
    pub(super) fn thread_rows(
        &self,
        snapshot: &ThreadSnapshot,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let query = self.query.trim().to_lowercase();
        let tid = query.parse::<u32>().ok();
        let mut matches: Vec<_> = snapshot
            .threads
            .iter()
            .filter(|thread| {
                tid.map_or_else(
                    || thread.name.to_lowercase().contains(&query),
                    |tid| thread.tid.get() == tid,
                )
            })
            .collect();
        let history = self.watch.thread_history();
        let count = caption(&format!(
            "{} of {} threads",
            matches.len(),
            snapshot.threads.len()
        ));
        let header = if let Some(history) = history {
            self.thread_order.sort(&mut matches, history);
            let owner = self.visit.clone();
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    count.vertical_alignment(VerticalAlignment::Center),
                    ComboBox::new()
                        .grid_column(1)
                        .automation_name("Sort process threads")
                        .items_source(Order::OPTIONS.map(|(_, label)| label))
                        .selected_index(
                            Order::OPTIONS
                                .iter()
                                .position(|(choice, _)| *choice == self.thread_order),
                        )
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .and_then(|i| Order::OPTIONS.get(i))
                                .map_or(Message::ControlIdle, |&(order, _)| {
                                    dispatch(Action::ThreadOrder(owner.clone(), order))
                                })
                        })),
                ))
        } else {
            count.into()
        };
        let mut rows = vec![
            KeyedView::new(
                "interval",
                caption(&format!(
                    "CPU over {:.2} s · 100% is one logical CPU",
                    snapshot.interval.as_secs_f64()
                )),
            ),
            KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter process threads")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by thread name or TID")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| dispatch(Action::Filter(visit.clone(), text))),
                    ),
            ),
            KeyedView::new("count", header),
        ];
        if snapshot.partial {
            rows.push(KeyedView::new(
                "coverage",
                caption(&format!(
                    "Thread scan was partial · At most {LIMIT} threads sampled"
                )),
            ));
        }
        let pages = matches.len().div_ceil(PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        if pages > 1 {
            let button = |label, enabled, to| {
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| dispatch(Action::Page(visit.clone(), to))))
                    .content(label)
            };
            rows.push(KeyedView::new(
                "navigation",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        button("Previous page", page > 0, page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", page + 1)),
                        button("Next page", page + 1 < pages, page + 1),
                    )),
            ));
        }
        rows.extend(
            matches
                .into_iter()
                .skip(page * PAGE)
                .take(PAGE)
                .map(|thread| thread_row(thread, history, self.thread_order)),
        );
        rows
    }
}

fn thread_row(thread: &ThreadReading, history: Option<&History>, order: Order) -> KeyedView {
    let state = match thread.state {
        'R' => "Running",
        'S' => "Sleeping",
        'D' => "Uninterruptible sleep",
        'T' => "Stopped",
        't' => "Tracing stop",
        'I' => "Idle",
        'Z' => "Zombie",
        'X' | 'x' => "Dead",
        'P' => "Parked",
        _ => "Unknown state",
    };
    let cpu = thread.cpu_tenths_percent.map_or_else(
        || "CPU unavailable".to_owned(),
        |tenths| format!("CPU {}", percentage(tenths)),
    );
    let mut values = format!("{cpu} · {state}");
    if let Some(cpu) = thread.last_cpu {
        values.push_str(&format!(" · Last CPU {cpu}"));
    }
    let name = diagnostics::safe_text(&thread.name);
    let title = if name.is_empty() {
        format!("TID {}", thread.tid)
    } else {
        format!("{name} · TID {}", thread.tid)
    };
    let details = detail(&title, &values);
    let row = if let Some(history) = history {
        let series = history.series(thread);
        let plot = resource_history::chart(
            &format!("TID {} CPU", thread.tid),
            series,
            1000,
            12.0,
            percentage,
        )
        .unwrap_or_else(View::empty);
        let label = if order == Order::Mean { "Mean" } else { "Peak" };
        let value = order
            .summary(&series)
            .map_or_else(|| "—".into(), percentage);
        let count = series.iter().flatten().count();
        let summary = caption(&format!("{label} {value}")).tooltip_with(title_tools::below(
            format!("Samples measured · {count} · Gaps excluded"),
        ));
        Grid::new()
            .columns([GridLength::STAR, GridLength::Pixel(106.0)])
            .column_spacing(6.0)
            .children((
                details,
                StackPanel::new().grid_column(1).children((plot, summary)),
            ))
    } else {
        details
    };
    KeyedView::new(format!("thread-{}-{}", thread.tid, thread.started), row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(started: u64, usage: Option<u64>) -> ThreadReading {
        ThreadReading {
            tid: NonZeroU32::new(43).unwrap(),
            started,
            name: "worker".into(),
            cpu_tenths_percent: usage,
            last_cpu: None,
            state: 'S',
        }
    }

    fn reading(started: u64, usage: Option<u64>) -> ThreadSnapshot {
        ThreadSnapshot {
            interval: Duration::from_secs(1),
            partial: true,
            threads: vec![task(started, usage)],
        }
    }

    #[test]
    fn thread_means_ignore_gaps_keep_zero_and_round_to_tenths() {
        assert_eq!(Order::Mean.summary(&[None, None]), None);
        assert_eq!(Order::Mean.summary(&[Some(0), None, Some(51)]), Some(26));
        assert_eq!(
            Order::Mean.summary(&[Some(u64::MAX); HISTORY_SLOTS]),
            Some(u64::MAX)
        );
    }

    #[test]
    fn rank_spikes_before_paging_without_losing_ties_or_unmeasured_threads() {
        let mut sample = reading(1, Some(700));
        sample.threads = (1..=PAGE + 2)
            .map(|id| {
                let mut thread = task(1, Some(0));
                thread.tid = NonZeroU32::new(id as u32).unwrap();
                thread
            })
            .collect();
        sample.threads[0].cpu_tenths_percent = Some(400);
        sample.threads[1].cpu_tenths_percent = Some(400);
        sample.threads[PAGE].cpu_tenths_percent = Some(700);
        sample.threads[PAGE + 1].cpu_tenths_percent = None;
        let mut history = History::default();
        history.observe(0, Some(&sample));
        sample.threads[0].cpu_tenths_percent = Some(550);
        sample.threads[1].cpu_tenths_percent = Some(550);
        sample.threads[PAGE].cpu_tenths_percent = Some(0);
        history.observe(1, Some(&sample));
        let first_ids = |order: Order, history: &History| {
            let mut rows = sample.threads.iter().collect::<Vec<_>>();
            order.sort(&mut rows, history);
            assert_eq!(rows.last().unwrap().cpu_tenths_percent, None);
            rows[..3]
                .iter()
                .map(|thread| thread.tid.get())
                .collect::<Vec<_>>()
        };
        assert_eq!(first_ids(Order::Latest, &history), [1, 2, 3]);
        assert_eq!(first_ids(Order::Peak, &history), [PAGE as u32 + 1, 1, 2]);
        assert_eq!(first_ids(Order::Mean, &history), [1, 2, PAGE as u32 + 1]);
        history.observe(HISTORY_SLOTS as u64, Some(&sample));
        assert_eq!(first_ids(Order::Peak, &history), [1, 2, 3]);
    }

    #[test]
    fn same_tid_and_name_cannot_inherit_a_previous_threads_peak() {
        let mut history = History::default();
        history.observe(0, Some(&reading(8, Some(850))));
        history.observe(1, None);
        history.observe(2, Some(&reading(8, Some(0))));
        history.observe(4, Some(&reading(9, None)));
        history.observe(5, Some(&reading(9, Some(55))));
        assert_eq!(
            &history.series(&task(8, None))[HISTORY_SLOTS - 6..],
            &[Some(850), None, Some(0), None, None, None]
        );
        let current = history.series(&task(9, None));
        assert_eq!(current[HISTORY_SLOTS - 1], Some(55));
        assert_eq!(current.iter().flatten().count(), 1);
    }

    #[test]
    fn history_cannot_accumulate_threads_beyond_the_visible_window() {
        let mut history = History::default();
        for slot in 0..100 {
            history.observe(slot, Some(&reading(slot, Some(99))));
        }
        assert_eq!(history.samples.len(), HISTORY_SLOTS);
        history.observe(99, Some(&reading(99, Some(120))));
        history.observe(93, Some(&reading(99, Some(999))));
        assert_eq!(history.samples.len(), HISTORY_SLOTS);
        assert_eq!(
            history.series(&task(99, None)).into_iter().flatten().max(),
            Some(120)
        );
        history.observe(99 + HISTORY_SLOTS as u64, None);
        assert!(history.samples.is_empty());
    }
}
