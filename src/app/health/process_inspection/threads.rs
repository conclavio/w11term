use super::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Weak;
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
    sampled_at: DateTime<FixedOffset>,
    snapshot: Arc<ThreadSnapshot>,
    usage: BTreeMap<(NonZeroU32, u64), u64>,
}

fn matching(query: &str) -> impl Fn(&&ThreadReading) -> bool {
    let query = query.trim().to_lowercase();
    let tid = query.parse::<u32>().ok();
    move |thread| {
        query.is_empty()
            || tid.map_or_else(
                || thread.name.to_lowercase().contains(&query),
                |tid| thread.tid.get() == tid,
            )
    }
}

impl History {
    pub(super) fn observe(
        &mut self,
        slot: u64,
        snapshot: Option<ThreadSnapshot>,
    ) -> Option<Reading> {
        if self.latest.is_some_and(|last| slot < last) {
            return None;
        }
        self.latest = Some(slot);
        let oldest = slot.saturating_sub(HISTORY_SLOTS as u64 - 1);
        while self.samples.front().is_some_and(|s| s.slot < oldest) {
            self.samples.pop_front();
        }
        let snapshot = Arc::new(snapshot?);
        // Pausing and resuming within the same slot replaces the reading.
        if self.samples.back().is_some_and(|s| s.slot == slot) {
            self.samples.pop_back();
        }
        let usage = snapshot
            .threads
            .iter()
            .filter_map(|thread| Some(((thread.tid, thread.started), thread.cpu_tenths_percent?)))
            .collect();
        let sampled_at = Local::now().fixed_offset();
        self.samples.push_back(Sample {
            slot,
            sampled_at,
            snapshot: snapshot.clone(),
            usage,
        });
        Some(Reading {
            sampled_at,
            details: Details::Threads(snapshot),
        })
    }

    // Search historical names and identities, even if the worker has since
    // exited. Ties favor the newer slot.
    fn peak(&self, query: &str) -> Option<u64> {
        let matches = matching(query);
        self.samples
            .iter()
            .filter_map(|sample| {
                let busiest = sample
                    .snapshot
                    .threads
                    .iter()
                    .filter(&matches)
                    .filter_map(|thread| thread.cpu_tenths_percent)
                    .max()?;
                Some((busiest, sample.slot))
            })
            .max()
            .map(|(_, slot)| slot)
    }

    fn index(&self, slot: u64) -> Option<usize> {
        self.samples.iter().position(|sample| sample.slot == slot)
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

#[derive(Clone)]
pub struct CaptureRequest {
    visit: Arc<()>,
    snapshot: Weak<ThreadSnapshot>,
    target: CaptureTarget,
}

#[derive(Clone, Copy)]
enum CaptureTarget {
    ProfileProcess,
    Thread {
        tool: process_tools::Tool,
        page: usize,
        thread: (NonZeroU32, u64),
    },
}

impl TerminalApp {
    pub(super) fn capture_from_threads(&mut self, request: CaptureRequest) {
        let panel = &self.health;
        let Some(view) = &panel.process_inspection else {
            return;
        };
        if !view.accepts_capture(&request)
            || (!matches!(
                request.target,
                CaptureTarget::Thread {
                    tool: process_tools::Tool::Trace,
                    ..
                }
            ) && self.flame_graph.pending.is_some())
        {
            return;
        }
        let (pid, started) = view.identity;
        let Some(source) = self.prepare_inspection_capture() else {
            return;
        };
        match request.target {
            CaptureTarget::ProfileProcess => {
                self.capture_health_process(source, pid, started, process_tools::Tool::Profile);
            }
            CaptureTarget::Thread {
                tool: process_tools::Tool::Profile,
                thread,
                ..
            } => {
                self.show_health_thread_profile(source, pid, started, thread);
            }
            CaptureTarget::Thread {
                tool: process_tools::Tool::Trace,
                thread,
                ..
            } => {
                self.health.pending = None;
                self.health.trace_draft = Some(syscall_view::ProcessDraft::thread(
                    source,
                    (pid, started),
                    thread,
                ));
            }
        }
    }
}

impl Browser {
    fn can_capture_threads(&self) -> bool {
        self.thread_selection.is_none()
            && self.pending.is_none()
            && self.error.is_none()
            && !self.watch.stale()
    }

    pub(super) fn thread_profile_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let Details::Threads(snapshot) = &self.reading.as_deref()?.details else {
            return None;
        };
        if !self.can_capture_threads() {
            return None;
        }
        app.inspection_capture_source(self)?;
        let request = CaptureRequest {
            visit: self.visit.clone(),
            snapshot: Arc::downgrade(snapshot),
            target: CaptureTarget::ProfileProcess,
        };
        Some(process_tools::button(
            "Profile this process",
            "\u{e9d2}",
            app.flame_graph.pending.is_none(),
            ctx.callback(move |_| dispatch(Action::ThreadCapture(request.clone()))),
        ))
    }

    fn accepts_capture(&self, request: &CaptureRequest) -> bool {
        let Some(Reading {
            details: Details::Threads(snapshot),
            ..
        }) = self.reading.as_deref()
        else {
            return false;
        };
        self.can_capture_threads()
            && Arc::ptr_eq(&self.visit, &request.visit)
            && request.snapshot.ptr_eq(&Arc::downgrade(snapshot))
            && match request.target {
                CaptureTarget::ProfileProcess => true,
                CaptureTarget::Thread { page, thread, .. } => {
                    page == self.page
                        && snapshot
                            .threads
                            .iter()
                            .filter(matching(&self.query))
                            .any(|t| (t.tid, t.started) == thread)
                }
            }
    }

    pub(super) fn leave_thread_sample(&mut self) {
        if self.thread_selection.take().is_some() {
            self.page = 0;
        }
    }

    pub(super) fn select_thread_sample(&mut self, slot: Option<u64>) {
        let Some(slot) = slot else {
            self.leave_thread_sample();
            return;
        };
        // A queued click can outlive the oldest point on a running chart.
        if self
            .watch
            .thread_history()
            .and_then(|h| h.index(slot))
            .is_none()
        {
            return;
        }
        self.watch.set_running(false);
        self.thread_selection = Some(slot);
        self.page = 0;
    }

    fn sample_navigation(
        &self,
        history: &History,
        index: usize,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let button = |name, glyph, enabled, slot| {
            let visit = self.visit.clone();
            saved::comparison_button(
                name,
                glyph,
                enabled,
                ctx.callback(move |_| dispatch(Action::ThreadSelection(visit.clone(), slot))),
            )
        };
        let previous = index.checked_sub(1).map(|i| history.samples[i].slot);
        let next = history.samples.get(index + 1).map(|s| s.slot);
        KeyedView::new(
            "thread-sample",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    caption(&format!(
                        "Sample {} of {}",
                        index + 1,
                        history.samples.len()
                    ))
                    .vertical_alignment(VerticalAlignment::Center),
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .children((
                            button(
                                "Previous thread sample",
                                "\u{e76b}",
                                previous.is_some(),
                                previous,
                            ),
                            button("Next thread sample", "\u{e76c}", next.is_some(), next),
                            button("Return to latest threads", "\u{e72a}", true, None),
                        )),
                )),
        )
    }

    pub(super) fn thread_rows(
        &self,
        latest: &Arc<ThreadSnapshot>,
        sampled_at: DateTime<FixedOffset>,
        profile_available: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let history = self.watch.thread_history();
        let mut rows = Vec::new();
        let snapshot = if let Some((history, index)) =
            history.and_then(|h| Some((h, h.index(self.thread_selection?)?)))
        {
            let sample = &history.samples[index];
            rows.push(self.sample_navigation(history, index, ctx));
            rows.push(sample_time(sample.sampled_at));
            &*sample.snapshot
        } else {
            let inspect = history.map(|history| {
                let owner = self.visit.clone();
                let slot = history.peak(&self.query);
                saved::comparison_button(
                    "Inspect peak thread CPU",
                    "\u{e81c}",
                    slot.is_some() && self.pending.is_none(),
                    ctx.callback(move |_| dispatch(Action::ThreadSelection(owner.clone(), slot))),
                )
            });
            rows.push(sample_time_with_action(sampled_at, inspect));
            latest.as_ref()
        };
        let mut matches: Vec<_> = snapshot
            .threads
            .iter()
            .filter(matching(&self.query))
            .collect();
        let count = caption(&format!(
            "{} of {} threads",
            matches.len(),
            snapshot.threads.len()
        ));
        let header = if self.thread_selection.is_some() {
            caption(&format!(
                "{} of {} threads · By sample CPU",
                matches.len(),
                snapshot.threads.len()
            ))
            .into()
        } else if let Some(history) = history {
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
        rows.extend([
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
        ]);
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
                .map(|thread| {
                    let actions = self.can_capture_threads().then(|| {
                        let action = |tool| {
                            let request = CaptureRequest {
                                visit: self.visit.clone(),
                                snapshot: Arc::downgrade(latest),
                                target: CaptureTarget::Thread {
                                    tool,
                                    page: self.page,
                                    thread: (thread.tid, thread.started),
                                },
                            };
                            ctx.callback(move |_| dispatch(Action::ThreadCapture(request.clone())))
                        };
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .children((
                                saved::comparison_button(
                                    &format!("Profile only TID {}", thread.tid),
                                    "\u{e9d2}",
                                    profile_available,
                                    action(process_tools::Tool::Profile),
                                ),
                                saved::comparison_button(
                                    &format!("Trace only TID {}", thread.tid),
                                    "\u{e9d9}",
                                    true,
                                    action(process_tools::Tool::Trace),
                                ),
                            ))
                    });
                    thread_row(thread, history, self.thread_order, actions)
                }),
        );
        rows
    }
}

fn thread_row(
    thread: &ThreadReading,
    history: Option<&History>,
    order: Order,
    actions: Option<View>,
) -> KeyedView {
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
        let summary = caption(&format!("{label} {value}"))
            .vertical_alignment(VerticalAlignment::Center)
            .tooltip_with(title_tools::below(format!(
                "Samples measured · {count} · Gaps excluded"
            )));
        let footer = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                summary,
                Border::new()
                    .grid_column(1)
                    .content(actions.unwrap_or_else(View::empty)),
            ));
        // Keep both actions outside the fixed-width chart so the value and
        // both buttons still fit at the narrowest Health width.
        let header = Grid::new()
            .columns([GridLength::STAR, GridLength::Pixel(106.0)])
            .column_spacing(6.0)
            .children((
                details,
                Border::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .content(plot),
            ));
        StackPanel::new().children((header, footer))
    } else if let Some(actions) = actions {
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((details, Border::new().grid_column(1).content(actions)))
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

    fn inspector(snapshot: &Arc<ThreadSnapshot>) -> Browser {
        Browser {
            visit: Arc::new(()),
            owner: Arc::new(()),
            source: Connection {
                pane: 1,
                generation: 2,
            },
            identity: (NonZeroU32::new(42).unwrap(), 7),
            kind: Kind::Threads,
            pending: None,
            reading: Some(Box::new(Reading {
                details: Details::Threads(snapshot.clone()),
                sampled_at: Local::now().fixed_offset(),
            })),
            error: None,
            query: "worker".into(),
            page: 0,
            thread_order: Order::default(),
            thread_selection: None,
            memory_expanded: [false; 3],
            watch: watch::State::default(),
        }
    }

    #[test]
    fn profiling_the_process_ignores_thread_filters_but_requires_a_current_reading() {
        let snapshot = Arc::new(reading(8, Some(25)));
        let mut view = inspector(&snapshot);
        let request = CaptureRequest {
            visit: view.visit.clone(),
            snapshot: Arc::downgrade(&snapshot),
            target: CaptureTarget::ProfileProcess,
        };
        view.query = "no matches".into();
        view.watch.set_running(true);
        assert!(view.accepts_capture(&request));
        view.watch.set_running(false);
        assert!(view.accepts_capture(&request));
        view.thread_selection = Some(0);
        assert!(!view.accepts_capture(&request));
        view.thread_selection = None;
        view.error = Some("PID reused".into());
        assert!(!view.accepts_capture(&request));
        view.error = None;
        view.reading.as_mut().unwrap().details = Details::Threads(Arc::new(reading(8, Some(25))));
        assert!(!view.accepts_capture(&request));
        view.reading.as_mut().unwrap().details = Details::Threads(snapshot);
        view.rebind(
            Connection {
                pane: 2,
                generation: 2,
            },
            Arc::new(()),
        );
        assert!(!view.accepts_capture(&request));
    }

    #[test]
    fn thread_trace_clicks_belong_to_the_current_visit_and_reading() {
        let snapshot = Arc::new(reading(8, Some(25)));
        let mut view = inspector(&snapshot);
        let trace = |started| CaptureTarget::Thread {
            tool: process_tools::Tool::Trace,
            page: 0,
            thread: (snapshot.threads[0].tid, started),
        };
        let mut click = CaptureRequest {
            visit: view.visit.clone(),
            snapshot: Arc::downgrade(&snapshot),
            target: trace(8),
        };
        assert!(view.accepts_capture(&click));
        click.target = trace(9);
        assert!(!view.accepts_capture(&click));
        click.target = CaptureTarget::Thread {
            tool: process_tools::Tool::Profile,
            page: 0,
            thread: (snapshot.threads[0].tid, 8),
        };
        assert!(view.accepts_capture(&click));
        view.thread_selection = Some(1);
        assert!(!view.accepts_capture(&click));
        view.thread_selection = None;
        view.query = "other".into();
        assert!(!view.accepts_capture(&click));
        view.query.clear();
        view.error = Some("refresh failed".into());
        assert!(!view.accepts_capture(&click));
        view.error = None;
        view.visit = Arc::new(());
        assert!(!view.accepts_capture(&click));
        click.visit = view.visit.clone();
        assert!(view.accepts_capture(&click));
        view.reading.as_mut().unwrap().details = Details::Threads(Arc::new(reading(8, Some(25))));
        assert!(!view.accepts_capture(&click));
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
        let sample = |cooled: bool| {
            let mut sample = reading(1, Some(700));
            sample.threads = (1..=PAGE + 2)
                .map(|id| {
                    let mut thread = task(1, Some(0));
                    thread.tid = NonZeroU32::new(id as u32).unwrap();
                    thread
                })
                .collect();
            sample.threads[0].cpu_tenths_percent = Some(if cooled { 550 } else { 400 });
            sample.threads[1].cpu_tenths_percent = sample.threads[0].cpu_tenths_percent;
            sample.threads[PAGE].cpu_tenths_percent = Some(if cooled { 0 } else { 700 });
            sample.threads[PAGE + 1].cpu_tenths_percent = None;
            sample
        };
        let mut history = History::default();
        history.observe(0, Some(sample(false)));
        history.observe(1, Some(sample(true)));
        let first_ids = |order: Order, history: &History| {
            let mut rows = history
                .samples
                .back()
                .unwrap()
                .snapshot
                .threads
                .iter()
                .collect::<Vec<_>>();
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
        history.observe(HISTORY_SLOTS as u64, Some(sample(true)));
        assert_eq!(first_ids(Order::Peak, &history), [1, 2, 3]);
    }

    #[test]
    fn same_tid_and_name_cannot_inherit_a_previous_threads_peak() {
        let mut history = History::default();
        history.observe(0, Some(reading(8, Some(850))));
        history.observe(1, None);
        history.observe(2, Some(reading(8, Some(0))));
        history.observe(4, Some(reading(9, None)));
        history.observe(5, Some(reading(9, Some(55))));
        assert_eq!(history.peak("43"), Some(0));
        assert_eq!(history.samples[0].snapshot.threads[0].started, 8);
        assert_eq!(
            &history.series(&task(8, None))[HISTORY_SLOTS - 6..],
            &[Some(850), None, Some(0), None, None, None]
        );
        let current = history.series(&task(9, None));
        assert_eq!(current[HISTORY_SLOTS - 1], Some(55));
        assert_eq!(current.iter().flatten().count(), 1);
    }

    #[test]
    fn peak_finds_a_departed_worker_by_old_name_and_keeps_its_exact_reading() {
        let mut history = History::default();
        let mut burst = reading(8, Some(850));
        burst.threads[0].name = "Compiler".into();
        burst.threads[0].state = 'R';
        burst.threads[0].last_cpu = Some(4);
        let original = history.observe(0, Some(burst)).unwrap();
        history.observe(1, None);
        history.observe(2, Some(reading(9, Some(900))));
        history.observe(3, Some(reading(9, Some(900))));
        assert_eq!(history.peak(" CoMP "), Some(0));
        assert_eq!(history.peak(""), Some(3));
        assert_eq!(history.peak("43"), Some(3));
        assert_eq!(history.peak("4"), None);
        assert_eq!(history.index(1), None);
        assert_eq!(history.index(2), Some(1));
        let saved = &history.samples[0];
        assert_eq!(saved.sampled_at, original.sampled_at);
        assert!(saved.snapshot.partial);
        let task = &saved.snapshot.threads[0];
        assert_eq!(
            (&*task.name, task.last_cpu, task.state),
            ("Compiler", Some(4), 'R')
        );
        history.observe(HISTORY_SLOTS as u64, None);
        assert_eq!(history.peak("compiler"), None);
        assert_eq!(history.index(0), None);
    }

    #[test]
    fn historical_peak_distinguishes_idle_from_missing_and_replaces_a_slot() {
        let mut history = History::default();
        assert_eq!(history.peak(""), None);
        history.observe(1, Some(reading(1, None)));
        assert_eq!(history.peak(""), None);
        history.observe(2, Some(reading(1, Some(0))));
        history.observe(2, None);
        assert_eq!(history.peak(""), Some(2));
        history.observe(2, Some(reading(1, None)));
        assert_eq!(history.peak(""), None);
    }

    #[test]
    fn history_cannot_accumulate_threads_beyond_the_visible_window() {
        let mut history = History::default();
        for slot in 0..100 {
            history.observe(slot, Some(reading(slot, Some(99))));
        }
        assert_eq!(history.samples.len(), HISTORY_SLOTS);
        history.observe(99, Some(reading(99, Some(120))));
        history.observe(93, Some(reading(99, Some(999))));
        assert_eq!(history.samples.len(), HISTORY_SLOTS);
        assert_eq!(
            history.series(&task(99, None)).into_iter().flatten().max(),
            Some(120)
        );
        history.observe(99 + HISTORY_SLOTS as u64, None);
        assert!(history.samples.is_empty());
    }
}
