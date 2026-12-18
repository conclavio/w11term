use super::*;
use w11term::ssh::health::{
    HISTORY_SLOTS,
    process_io::history::{Observation, Report, Status},
    process_memory::history::History as MemoryHistory,
};

const SAVE: &str = process_storage_history::SAVE_WATCH;

fn history_heading(status: &str, name: &str, ready: bool, action: Callback<()>) -> KeyedView {
    let inspect = saved::comparison_button(name, "\u{e9d9}", ready, action);
    KeyedView::new(
        "watch-heading",
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                caption(status).vertical_alignment(VerticalAlignment::Center),
                Border::new().grid_column(1).content(inspect),
            )),
    )
}

// An expired slot makes a gap. A terminal error ends the series at the
// last measurement, and a result from a retired request changes nothing.
enum Delivery<T> {
    Slot(u64, Option<T>),
    Stopped(String),
    Retired,
}

#[derive(Default)]
pub(super) struct State {
    origin: Option<Instant>,
    next: Option<Instant>,
    pending: Option<(Pending, u64)>,
    baseline: Option<(u64, StorageSample)>,
    missed: u8,
    history: History<Observation>,
    memory: Option<Box<History<MemoryReport>>>,
    threads: threads::History,
    error: Option<String>,
}

struct History<T> {
    last: Option<u64>,
    points: [Option<T>; HISTORY_SLOTS],
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            last: None,
            points: [const { None }; HISTORY_SLOTS],
        }
    }
}

impl<T> History<T> {
    // The chart is right aligned. Keep gaps since the watch began, but
    // exclude the visual padding that predates the first scheduled sample.
    fn retained(&self) -> &[Option<T>] {
        let len = self.last.map_or(0, |slot| {
            slot.saturating_add(1).min(HISTORY_SLOTS as u64) as usize
        });
        &self.points[HISTORY_SLOTS - len..]
    }

    fn observe(&mut self, slot: u64, sample: Option<T>) {
        let advance = self.last.map_or(1, |last| slot.saturating_sub(last));
        if advance == 0 {
            // A quick resume can supply a fresher reading in the same slot.
            // Never replace a successful reading with a missed sample.
            if self.last == Some(slot) && sample.is_some() {
                self.points[HISTORY_SLOTS - 1] = sample;
            }
            return;
        }
        let advance = advance.min(HISTORY_SLOTS as u64) as usize;
        self.points.rotate_left(advance);
        self.points[HISTORY_SLOTS - advance..].fill_with(|| None);
        self.points[HISTORY_SLOTS - 1] = sample;
        self.last = Some(slot);
    }
}

impl State {
    pub(super) fn cancel_pending(&mut self) {
        self.pending = None;
    }

    pub(super) fn suspend_for_capture(&mut self) {
        self.cancel_pending();
        // Do not attribute I/O during the draft to the first interval on return.
        self.baseline = None;
    }

    pub(super) fn set_running(&mut self, enabled: bool) {
        if enabled {
            if self.next.is_none() {
                self.next = Some(Instant::now());
                self.error = None;
            }
        } else {
            self.next = None;
            self.pending = None;
            self.baseline = None;
            self.missed = 0;
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn running(&self) -> bool {
        self.next.is_some()
    }

    fn reserve_slot(&mut self, now: Instant, kind: Kind) -> Option<(u64, Instant)> {
        let origin = *self.origin.get_or_insert(now);
        let period = POLL.as_secs();
        let slot = now.duration_since(origin).as_secs() / period;
        let next = origin + Duration::from_secs((slot + 1) * period);
        self.next = Some(next);
        // The thread probe sleeps for a second between reads. A late resume
        // should wait for a full slot instead of timing out during that sleep.
        if matches!(kind, Kind::Threads) && next - now <= Duration::from_millis(1500) {
            return None;
        }
        Some((slot, next))
    }

    pub(super) fn thread_history(&self) -> Option<&threads::History> {
        self.origin.map(|_| &self.threads)
    }

    pub(super) fn stale(&self) -> bool {
        self.error.is_some() || self.missed != 0
    }

    fn can_save(&self) -> bool {
        self.history.points.iter().flatten().any(|point| {
            point.read_bytes_per_second.is_some() || point.write_bytes_per_second.is_some()
        })
    }

    fn status(&self) -> Status {
        if self.next.is_some() {
            Status::Running
        } else if self.error.is_some() {
            Status::Stopped
        } else {
            Status::Paused
        }
    }

    fn fail(&mut self, error: String) {
        self.set_running(false);
        self.error = Some(error);
    }

    fn accept<T>(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Option<T>, String>,
        subject: &str,
    ) -> Delivery<T> {
        let Some((_, slot)) = self
            .pending
            .take_if(|(pending, _)| Arc::ptr_eq(&pending.ticket, ticket))
        else {
            return Delivery::Retired;
        };
        match result {
            Ok(Some(sample)) => {
                self.missed = 0;
                Delivery::Slot(slot, Some(sample))
            }
            Ok(None) => {
                self.missed += 1;
                if self.missed >= 3 {
                    self.fail(format!(
                        "Three consecutive {subject} samples timed out. Resume to try again."
                    ));
                }
                Delivery::Slot(slot, None)
            }
            Err(error) => {
                self.fail(error.clone());
                Delivery::Stopped(error)
            }
        }
    }

    pub(super) fn finish_memory(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Option<Box<MemoryReport>>, String>,
    ) -> Option<Result<Reading, String>> {
        let (slot, sample) = match self.accept(ticket, result, "memory") {
            Delivery::Slot(slot, sample) => (slot, sample),
            Delivery::Stopped(error) => return Some(Err(error)),
            Delivery::Retired => return None,
        };
        let reading = sample.as_ref().map(|report| Reading {
            sampled_at: report.sampled_at,
            details: Details::Memory(report.memory.clone()),
        });
        self.memory
            .get_or_insert_with(Default::default)
            .observe(slot, sample.map(|report| *report));
        Some(reading.ok_or_else(|| {
            self.error
                .clone()
                .unwrap_or_else(|| "Memory sample timed out".into())
        }))
    }

    fn inspectable_memory(&self) -> Option<&[Option<MemoryReport>]> {
        let samples = self.memory.as_ref()?.retained();
        samples.iter().flatten().nth(1).map(|_| samples)
    }

    pub(super) fn memory_rows(
        &self,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        if self.origin.is_none() && !self.running() {
            return Vec::new();
        }
        let ready = self.inspectable_memory().is_some();
        let status = if self.running() && !ready {
            "Collecting two readings to inspect history…"
        } else if self.running() {
            "Last 2 minutes · 5-second samples"
        } else if self.error.is_some() {
            "Memory history stopped"
        } else if !ready {
            "Resume to collect two readings for inspection"
        } else {
            "Memory history paused"
        };
        let visit = visit.clone();
        let mut rows = vec![history_heading(
            status,
            "Inspect memory history",
            ready,
            ctx.callback(move |_| dispatch(Action::InspectMemoryHistory(visit.clone()))),
        )];
        let Some(history) = &self.memory else {
            return rows;
        };
        let usage = history
            .points
            .each_ref()
            .map(|sample| sample.as_ref().map(|report| report.memory.usage()));
        let rss = usage.map(|sample| sample.and_then(|usage| usage.rss_bytes));
        let pss = usage.map(|sample| sample.and_then(|usage| usage.pss_bytes));
        let swap = usage.map(|sample| sample.and_then(|usage| usage.private_swap_bytes));
        let scale = rss.iter().chain(&pss).flatten().copied().max().unwrap_or(0);
        let swap_scale = swap.iter().flatten().copied().max().unwrap_or(0);
        for (name, points, peak) in [
            ("RSS", rss, scale),
            ("PSS", pss, scale),
            ("Private swap", swap, swap_scale),
        ] {
            if let Some(plot) = resource_history::chart(name, points, peak, 12.0, bytes) {
                rows.push(KeyedView::new(
                    name,
                    resource_history::chart_row(name, plot),
                ));
            }
        }
        rows
    }

    pub(super) fn finish_threads(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Option<ThreadSnapshot>, String>,
    ) -> Option<Reading> {
        let Delivery::Slot(slot, sample) = self.accept(ticket, result, "thread CPU") else {
            return None;
        };
        self.threads.observe(slot, sample)
    }

    pub(super) fn finish(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Option<StorageSample>, String>,
    ) {
        let Delivery::Slot(slot, sample) = self.accept(ticket, result, "storage") else {
            return;
        };
        match sample {
            Some(sample) => {
                let rates = self
                    .baseline
                    .as_ref()
                    .filter(|(before, _)| before.checked_add(1) == Some(slot))
                    .and_then(|(_, before)| sample.rates_since(before))
                    .filter(|rates| rates.read.is_some() || rates.write.is_some())
                    .map(|rates| Observation::new(Local::now().fixed_offset(), rates));
                self.history.observe(slot, rates);
                self.baseline = Some((slot, sample));
            }
            None => {
                self.baseline = None;
                self.history.observe(slot, None);
            }
        }
    }

    pub(super) fn thread_caption(&self) -> Option<KeyedView> {
        let message = if let Some(error) = &self.error {
            format!(
                "Thread CPU history stopped · {}",
                diagnostics::safe_text(error)
            )
        } else if !self.running() {
            self.origin?;
            "Thread CPU history paused".into()
        } else if self.missed > 0 {
            "Thread sample timed out · Showing previous reading".into()
        } else {
            "Last 2 minutes · 1-second readings every 5 seconds · Dots mark gaps".into()
        };
        Some(KeyedView::new("watch-heading", caption(&message)))
    }

    pub(super) fn toggle(
        &self,
        visit: &Arc<()>,
        kind: Kind,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (start, pause, resume) = match kind {
            Kind::Io => (
                "Watch storage I/O",
                "Pause storage history",
                "Resume storage history",
            ),
            Kind::Threads => (
                "Watch thread CPU",
                "Pause thread CPU history",
                "Resume thread CPU history",
            ),
            Kind::Memory => (
                "Watch process memory",
                "Pause memory history",
                "Resume memory history",
            ),
        };
        let running = self.running();
        let (label, glyph) = if running {
            (pause, "\u{e769}")
        } else if self.origin.is_some() || self.error.is_some() {
            (resume, "\u{e768}")
        } else {
            (start, "\u{e9d2}")
        };
        let toggle_visit = visit.clone();
        title_tools::button(label)
            .on_click(
                ctx.callback(move |_| dispatch(Action::Watch(toggle_visit.clone(), !running))),
            )
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(label)),
            )
    }

    pub(super) fn buttons(
        &self,
        visit: &Arc<()>,
        record: View,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let toggle = self.toggle(visit, Kind::Io, ctx);
        let save = if self.can_save() {
            let visit = visit.clone();
            title_tools::button(SAVE)
                .is_enabled(export_idle)
                .on_click(
                    ctx.callback(move |_| dispatch(Action::SaveStorageHistory(visit.clone()))),
                )
                .content(
                    FontIcon::new()
                        .glyph("\u{e74e}")
                        .tooltip_with(title_tools::below(SAVE)),
                )
        } else {
            View::empty()
        };
        StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .children((toggle, record, save))
    }

    pub(super) fn storage_rows(
        &self,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        if self.next.is_none() && self.origin.is_none() && self.error.is_none() {
            return Vec::new();
        }
        let visit = visit.clone();
        let mut views = vec![history_heading(
            "Storage history · 5-second samples",
            "Inspect storage history",
            self.can_save(),
            ctx.callback(move |_| dispatch(Action::InspectStorageHistory(visit.clone()))),
        )];
        if let Some(reading) = self.history.points.last().and_then(Option::as_ref) {
            views.push(KeyedView::new(
                "watch-latest",
                caption(&format!(
                    "Latest · {}",
                    process_storage_history::rate_summary(reading)
                )),
            ));
        } else if self.missed > 0 {
            views.push(KeyedView::new(
                "watch-timeout",
                caption("Storage sample timed out · Waiting for a fresh baseline…"),
            ));
        } else if self.next.is_some() {
            views.push(KeyedView::new(
                "watch-loading",
                caption("Waiting for comparable storage readings…"),
            ));
        }
        views.extend(process_storage_history::charts(&self.history.points));
        if let Some(error) = &self.error {
            views.push(KeyedView::new(
                "watch-error",
                caption(&format!(
                    "Storage history stopped · {}",
                    diagnostics::safe_text(error),
                )),
            ));
        }
        views
    }
}

impl TerminalApp {
    pub(super) fn inspect_watched_memory(&mut self, visit: &Arc<()>) {
        let Some(inspection) = self
            .health
            .process_inspection
            .as_ref()
            .filter(|inspection| {
                matches!(inspection.kind, Kind::Memory)
                    && Arc::ptr_eq(&inspection.visit, visit)
                    && inspection.matches_live(&self.health)
            })
        else {
            return;
        };
        let Some(samples) = inspection.watch.inspectable_memory() else {
            return;
        };
        let source = inspection.source;
        let Some(link) = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .and_then(|session| session.ssh_connection_at(source.generation))
        else {
            return;
        };
        let (host, user, port, _) = link.verified_endpoint();
        let Ok(history) = MemoryHistory::from_watch(samples) else {
            return;
        };
        let first = history.first_reading();
        if first.identity() != inspection.identity || first.endpoint() != (host, user, port) {
            return;
        }
        // Retire any pending watch read before reviewing this snapshot. Leave
        // a timed recording (including an unsaved result) completely alone.
        self.health
            .process_inspection
            .as_mut()
            .unwrap()
            .pause_memory_watch();
        self.health.saved = Some(saved::ViewState::ProcessMemory(review::State::recording(
            Arc::new(()),
            Arc::new(history),
        )));
    }

    fn watched_storage_report(&self, visit: &Arc<()>) -> Option<Report> {
        let inspection = self.health.process_inspection.as_ref()?;
        if self.health.log_inspection.is_some()
            || !matches!(inspection.kind, Kind::Io)
            || !Arc::ptr_eq(&inspection.visit, visit)
            || !inspection.watch.can_save()
            || !inspection.matches_live(&self.health)
        {
            return None;
        }
        let source = inspection.source;
        let link = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .and_then(|session| session.ssh_connection_at(source.generation))?;
        let (host, user, port, _) = link.verified_endpoint();
        Some(Report::new(
            (host, user, port),
            inspection.identity,
            Local::now().fixed_offset(),
            inspection.watch.status(),
            inspection.watch.history.points.clone(),
        ))
    }

    pub(super) fn inspect_watched_storage(&mut self, visit: &Arc<()>) {
        let Some(mut report) = self.watched_storage_report(visit) else {
            return;
        };
        let inspection = self.health.process_inspection.as_mut().unwrap();
        // Retire queued controls and the pending read, including its rate baseline.
        // A separate timed recording keeps its own ticket and samples.
        inspection.visit = Arc::new(());
        inspection.watch.set_running(false);
        report.status = inspection.watch.status();
        let history = process_storage_history::State::Watch {
            visit: Arc::new(()),
            source: inspection.source,
            report: Arc::new(report),
            slots: inspection.watch.history.retained().len(),
            service: None,
        };
        self.health.saved = Some(saved::ViewState::ProcessStorageHistory(history));
    }

    pub(super) fn save_process_storage_history(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_none()
            && let Some(report) = self.watched_storage_report(visit)
        {
            self.save_storage_report(Arc::new(report), ctx);
        }
    }

    pub(in crate::app::health) fn poll_process_watch(&mut self, ctx: &ComponentContext<Self>) {
        let now = Instant::now();
        let Some(inspection) = &self.health.process_inspection else {
            return;
        };
        if !inspection.idle() || inspection.watch.next.is_none_or(|next| now < next) {
            return;
        }
        let kind = inspection.kind;
        let (pid, started) = inspection.identity;
        let source = inspection.source;
        let target = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(source.generation));
        let inspection = self.health.process_inspection.as_mut().unwrap();
        let watch = &mut inspection.watch;
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                if matches!(kind, Kind::Memory) {
                    inspection.error = Some(error.to_string());
                }
                watch.fail(error.to_string());
                return;
            }
        };
        let Some((slot, next)) = watch.reserve_slot(now, kind) else {
            return;
        };
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        watch.pending = Some((
            Pending {
                ticket: ticket.clone(),
                _cancel: cancel,
            },
            slot,
        ));
        let error = "Process history worker is unavailable".to_owned();
        let rejected = dispatch(match kind {
            Kind::Threads => Action::ThreadSample(ticket.clone(), Err(error)),
            Kind::Io => Action::StorageSample(ticket.clone(), Err(error)),
            Kind::Memory => Action::MemorySample(ticket.clone(), Err(error)),
        });
        ctx.spawn_background_with_rejection(
            move |_| {
                dispatch(match kind {
                    Kind::Threads => Action::ThreadSample(
                        ticket,
                        target
                            .process_threads_watch_slot_blocking(pid, started, next, canceled)
                            .map_err(|error| format!("{error:#}")),
                    ),
                    Kind::Io => Action::StorageSample(
                        ticket,
                        target
                            .process_storage_watch_slot_blocking(pid, started, next, canceled)
                            .map_err(|error| format!("{error:#}")),
                    ),
                    Kind::Memory => Action::MemorySample(
                        ticket,
                        target
                            .process_memory_watch_slot_blocking(pid, started, next, canceled)
                            .map(|sample| sample.map(Box::new))
                            .map_err(|error| format!("{error:#}")),
                    ),
                })
            },
            rejected,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::process_io::StorageInterval;
    use w11term::ssh::health::process_memory::MemoryUsage;

    fn schedule(state: &mut State, slot: u64) -> Arc<()> {
        let ticket = Arc::new(());
        state.pending = Some((
            Pending {
                ticket: ticket.clone(),
                _cancel: oneshot::channel().0,
            },
            slot,
        ));
        ticket
    }

    #[test]
    fn timeouts_leave_gaps_and_only_three_in_a_row_stop_the_watch() {
        let mut state = State::default();
        state.set_running(true);
        state.history.observe(
            1,
            Some(Observation::new(
                Local::now().fixed_offset(),
                StorageInterval {
                    elapsed: POLL,
                    read: Some(42),
                    write: None,
                },
            )),
        );
        for slot in 2..=3 {
            let ticket = schedule(&mut state, slot);
            state.finish(&ticket, Ok(None));
            assert!(state.next.is_some() && state.error.is_none());
        }
        assert!(
            state.history.points[HISTORY_SLOTS - 2..]
                .iter()
                .all(Option::is_none)
        );
        assert!(state.can_save());
        state.set_running(false);
        state.set_running(true);
        for slot in 4..=6 {
            let ticket = schedule(&mut state, slot);
            state.finish(&ticket, Ok(None));
            assert_eq!(state.next.is_some(), slot < 6);
        }
        assert!(state.error.as_deref().unwrap().contains("timed out"));
        assert!(state.can_save());
        state.set_running(true);
        let ticket = schedule(&mut state, 7);
        state.finish(&ticket, Err("PID reused".into()));
        assert_eq!(state.error.as_deref(), Some("PID reused"));
        assert!(state.next.is_none());
    }

    #[test]
    fn a_hard_stop_leaves_the_last_storage_timestamp_and_rates_in_the_final_bucket() {
        let mut state = State::default();
        state.set_running(true);
        state.history.observe(
            4,
            Some(Observation::new(
                Local::now().fixed_offset(),
                StorageInterval {
                    elapsed: POLL,
                    read: Some(0),
                    write: Some(3072),
                },
            )),
        );
        let ticket = schedule(&mut state, 5);
        state.finish(&ticket, Err("PID changed".into()));
        assert!(!state.running());
        assert_eq!(state.history.last, Some(4));
        let last = state.history.points.last().unwrap().as_ref().unwrap();
        assert_eq!(last.write_bytes_per_second, Some(3072));
    }

    #[test]
    fn leaves_gaps_and_ages_out_old_measurements_as_slots_advance() {
        let rates = |read, write| {
            Observation::new(
                Local::now().fixed_offset(),
                StorageInterval {
                    elapsed: POLL,
                    read,
                    write,
                },
            )
        };
        let mut history = History::default();
        history.observe(0, None);
        history.observe(1, Some(rates(Some(0), Some(10))));
        history.observe(1, None);
        assert_eq!(
            history.points[HISTORY_SLOTS - 1]
                .as_ref()
                .unwrap()
                .write_bytes_per_second,
            Some(10)
        );
        history.observe(4, Some(rates(None, Some(20))));
        assert_eq!(
            history.points[HISTORY_SLOTS - 4..]
                .iter()
                .map(|point| point
                    .as_ref()
                    .and_then(|point| point.write_bytes_per_second))
                .collect::<Vec<_>>(),
            [Some(10), None, None, Some(20)]
        );
        history.observe(4 + HISTORY_SLOTS as u64, None);
        assert!(history.points.iter().all(Option::is_none));
    }

    #[test]
    fn memory_watch_distinguishes_a_stale_reading_from_a_retired_request() {
        let mut state = State::default();
        state.set_running(true);
        let old = schedule(&mut state, 0);
        state.cancel_pending();
        let current = schedule(&mut state, 1);
        assert!(state.finish_memory(&old, Err("old shell".into())).is_none());
        assert!(state.memory.is_none());
        assert!(
            matches!(state.finish_memory(&current, Ok(None)), Some(Err(s)) if s.contains("timed out"))
        );
        assert!(state.running());
        let changed = schedule(&mut state, 2);
        assert!(
            matches!(state.finish_memory(&changed, Err("PID changed".into())), Some(Err(s)) if s == "PID changed")
        );
        assert!(!state.running());
    }

    #[test]
    fn retained_slots_exclude_pre_watch_padding_but_keep_actual_gaps_and_expire_old_slots() {
        let mut history = History::default();
        assert!(history.retained().is_empty());
        history.observe(0, None);
        history.observe(1, Some(10));
        history.observe(3, Some(12));
        history.observe(3, Some(19));
        assert_eq!(history.retained(), &[None, Some(10), None, Some(19)]);
        history.observe(HISTORY_SLOTS as u64 + 1, Some(30));
        assert_eq!(history.retained().len(), HISTORY_SLOTS);
        assert_eq!(&history.retained()[0..2], &[None, Some(19)]);
        assert_eq!(history.retained().last(), Some(&Some(30)));
    }

    #[test]
    fn memory_graph_keeps_real_zero_and_missing_counters_separate() {
        let mut history = History::default();
        let reading = MemoryUsage {
            rss_bytes: Some(8192),
            pss_bytes: None,
            private_swap_bytes: Some(0),
        };
        history.observe(0, Some(reading));
        history.observe(2, Some(reading));
        let fresh = MemoryUsage {
            rss_bytes: Some(4096),
            ..reading
        };
        history.observe(2, Some(fresh));
        history.observe(1, Some(reading));
        assert_eq!(
            &history.points[HISTORY_SLOTS - 3..],
            &[Some(reading), None, Some(fresh)]
        );
        history.observe(2 + HISTORY_SLOTS as u64, None);
        assert!(history.points.iter().all(Option::is_none));
    }

    #[test]
    fn late_thread_resume_waits_for_a_full_interval_without_counting_a_timeout() {
        let mut state = State::default();
        let start = Instant::now();
        assert_eq!(
            state.reserve_slot(start, Kind::Threads),
            Some((0, start + POLL))
        );
        state.set_running(false);
        state.set_running(true);
        let late = start + Duration::from_millis(4500);
        assert!(state.reserve_slot(late, Kind::Threads).is_none());
        assert_eq!(state.next, Some(start + POLL));
        assert_eq!(state.missed, 0);
        assert_eq!(
            state.reserve_slot(start + POLL, Kind::Threads),
            Some((1, start + POLL * 2))
        );
    }

    #[test]
    fn thread_watch_ignores_old_callbacks_and_stops_after_three_missing_slots() {
        let mut state = State::default();
        state.set_running(true);
        let old = schedule(&mut state, 0);
        state.cancel_pending();
        let ticket = schedule(&mut state, 1);
        state.finish_threads(&old, Err("old shell".into()));
        assert!(state.pending());
        state.finish_threads(&ticket, Ok(None));
        assert_eq!(state.missed, 1);
        let late = schedule(&mut state, 2);
        state.set_running(false);
        state.set_running(true);
        state.finish_threads(&late, Err("paused".into()));
        for slot in 3..6 {
            assert!(state.running());
            let ticket = schedule(&mut state, slot);
            state.finish_threads(&ticket, Ok(None));
        }
        assert!(!state.running());
        assert!(state.error.unwrap().contains("thread CPU"));
    }

    #[test]
    fn switching_shells_cancels_only_the_inflight_slot() {
        let mut state = State::default();
        state.set_running(true);
        let deadline = state.next;
        let (cancel, mut canceled) = oneshot::channel();
        let ticket = Arc::new(());
        state.pending = Some((
            Pending {
                ticket: ticket.clone(),
                _cancel: cancel,
            },
            1,
        ));
        state.cancel_pending();
        assert!(matches!(
            canceled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        state.finish(&ticket, Err("old channel".into()));
        assert_eq!(state.next, deadline);
        assert!(state.error.is_none());
    }

    #[test]
    fn pause_cancels_work_and_a_late_callback_cannot_stop_a_resumed_watch() {
        let mut state = State::default();
        state.set_running(true);
        let (cancel, mut receiver) = oneshot::channel();
        let ticket = Arc::new(());
        state.pending = Some((
            Pending {
                ticket: ticket.clone(),
                _cancel: cancel,
            },
            0,
        ));
        state.set_running(false);
        assert!(matches!(
            receiver.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        state.set_running(true);
        state.finish(&ticket, Err("late failure".into()));
        assert!(state.next.is_some());
        assert!(state.error.is_none());
    }
}
