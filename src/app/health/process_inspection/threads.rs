use super::*;
use std::collections::{BTreeMap, VecDeque};
use w11term::ssh::health::HISTORY_SLOTS;
use w11term::ssh::health::process_threads::{LIMIT, ThreadReading};

const PAGE: usize = 20;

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
        let matches: Vec<_> = snapshot
            .threads
            .iter()
            .filter(|thread| {
                tid.map_or_else(
                    || thread.name.to_lowercase().contains(&query),
                    |tid| thread.tid.get() == tid,
                )
            })
            .collect();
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
            KeyedView::new(
                "count",
                caption(&format!(
                    "{} of {} threads",
                    matches.len(),
                    snapshot.threads.len()
                )),
            ),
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
        let history = self.watch.thread_history();
        rows.extend(
            matches
                .into_iter()
                .skip(page * PAGE)
                .take(PAGE)
                .map(|thread| thread_row(thread, history)),
        );
        rows
    }
}

fn thread_row(thread: &ThreadReading, history: Option<&History>) -> KeyedView {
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
        |tenths| format!("CPU {}.{}%", tenths / 10, tenths % 10),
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
        let plot = resource_history::chart(
            &format!("TID {} CPU", thread.tid),
            history.series(thread),
            1000,
            12.0,
            |value| format!("{}.{}%", value / 10, value % 10),
        )
        .unwrap_or_else(View::empty);
        Grid::new()
            .columns([GridLength::STAR, GridLength::Pixel(106.0)])
            .column_spacing(6.0)
            .children((details, Border::new().grid_column(1).content(plot)))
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
