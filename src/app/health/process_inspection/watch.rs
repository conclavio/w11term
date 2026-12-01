use super::*;
use w11term::ssh::health::{
    HISTORY_SLOTS,
    process_io::history::{Observation, Report, Status},
};

const SAVE: &str = "Save storage history…";

#[derive(Default)]
pub(super) struct State {
    origin: Option<Instant>,
    next: Option<Instant>,
    pending: Option<(Pending, u64)>,
    baseline: Option<(u64, StorageSample)>,
    history: History,
    error: Option<String>,
}

#[derive(Default)]
struct History {
    last: Option<u64>,
    points: [Option<Observation>; HISTORY_SLOTS],
}

impl History {
    fn observe(&mut self, slot: u64, rates: Option<Observation>) {
        let advance = self.last.map_or(1, |last| slot.saturating_sub(last));
        if advance == 0 {
            return;
        }
        let advance = advance.min(HISTORY_SLOTS as u64) as usize;
        self.points.rotate_left(advance);
        self.points[HISTORY_SLOTS - advance..].fill(None);
        self.points[HISTORY_SLOTS - 1] = rates;
        self.last = Some(slot);
    }
}

impl State {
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
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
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

    pub(super) fn finish(&mut self, ticket: &Arc<()>, result: Result<StorageSample, String>) {
        let Some((_, slot)) = self
            .pending
            .take_if(|(pending, _)| Arc::ptr_eq(&pending.ticket, ticket))
        else {
            return;
        };
        match result {
            Ok(sample) => {
                let rates = self
                    .baseline
                    .as_ref()
                    .filter(|(before, _)| before.checked_add(1) == Some(slot))
                    .and_then(|(_, before)| sample.rates_since(before))
                    .map(|rates| Observation::new(Local::now().fixed_offset(), rates));
                self.history.observe(slot, rates);
                self.baseline = Some((slot, sample));
            }
            Err(error) => self.fail(error),
        }
    }

    pub(super) fn buttons(
        &self,
        visit: &Arc<()>,
        record: View,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let running = self.next.is_some();
        let (label, glyph) = if running {
            ("Pause storage history", "\u{e769}")
        } else if self.origin.is_some() || self.error.is_some() {
            ("Resume storage history", "\u{e768}")
        } else {
            ("Watch storage I/O", "\u{e9d2}")
        };
        let toggle_visit = visit.clone();
        let toggle =
            title_tools::button(label)
                .on_click(ctx.callback(move |_| {
                    dispatch(Action::WatchStorage(toggle_visit.clone(), !running))
                }))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                );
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

    pub(super) fn view(&self) -> Vec<KeyedView> {
        if self.next.is_none() && self.origin.is_none() && self.error.is_none() {
            return Vec::new();
        }
        let mut views = vec![KeyedView::new(
            "watch-heading",
            caption("Storage history · 5-second samples"),
        )];
        if let Some(reading) = self.history.points.last().and_then(Option::as_ref) {
            views.push(KeyedView::new(
                "watch-latest",
                caption(&format!(
                    "Latest · {}",
                    process_storage_history::rate_summary(reading)
                )),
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
    pub(super) fn save_process_storage_history(&mut self, ctx: &ComponentContext<Self>) {
        if self.export.pending.is_some() {
            return;
        }
        let Some(inspection) = self
            .health
            .process_inspection
            .as_ref()
            .filter(|view| view.watch.can_save() && view.matches_live(&self.health))
        else {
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
        let report = Report::new(
            (host, user, port),
            inspection.identity,
            Local::now().fixed_offset(),
            inspection.watch.status(),
            inspection.watch.history.points.clone(),
        );
        self.begin_text_export(
            text_export::Subject::SshProcessStorageHistory(inspection.identity.0.get()),
            move |file| report.write(file),
            ctx,
        );
    }

    pub(in crate::app::health) fn poll_process_storage_watch(
        &mut self,
        ctx: &ComponentContext<Self>,
    ) {
        let now = Instant::now();
        let Some(inspection) = &self.health.process_inspection else {
            return;
        };
        if !matches!(inspection.kind, Kind::Io)
            || !inspection.can_refresh()
            || inspection.watch.next.is_none_or(|next| now < next)
        {
            return;
        }
        let (pid, started) = inspection.identity;
        let source = inspection.source;
        let target = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(source.generation));
        let watch = &mut self.health.process_inspection.as_mut().unwrap().watch;
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                watch.fail(error.to_string());
                return;
            }
        };
        let origin = *watch.origin.get_or_insert(now);
        let period = POLL.as_secs();
        let slot = now.duration_since(origin).as_secs() / period;
        watch.next = Some(origin + Duration::from_secs((slot + 1) * period));
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        watch.pending = Some((
            Pending {
                ticket: ticket.clone(),
                _cancel: cancel,
            },
            slot,
        ));
        let rejected = dispatch(Action::StorageSample(
            ticket.clone(),
            Err("Process storage history worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                dispatch(Action::StorageSample(
                    ticket,
                    target
                        .process_storage_sample_blocking(pid, started, canceled)
                        .map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::process_io::StorageInterval;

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
