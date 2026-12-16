use super::{POLL, ProcessScope};
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Schedule {
    origin: Option<Instant>,
    next: Option<Instant>,
    last_process_start: Option<Instant>,
}

impl Schedule {
    pub(super) fn is_waiting(&self, now: Instant) -> bool {
        self.next.is_some_and(|next| now < next)
    }

    pub(super) fn begin(&mut self, processes: ProcessScope, now: Instant) -> Instant {
        if processes != ProcessScope::None {
            self.last_process_start = Some(now);
        }
        // Pick the current slot after a delay instead of replaying missed polls.
        let origin = *self.origin.get_or_insert(now);
        let interval = POLL.as_secs();
        let slot = now.saturating_duration_since(origin).as_secs() / interval;
        origin + Duration::from_secs(slot * interval)
    }

    pub(super) fn completed(
        &mut self,
        slot_at: Instant,
        processes: ProcessScope,
        requested: ProcessScope,
        now: Instant,
    ) {
        self.next = Some(if requested == ProcessScope::None {
            slot_at + POLL
        } else if processes != requested {
            self.next_process_sample(now)
        } else {
            self.next_process_sample(slot_at + POLL)
        });
    }

    pub(super) fn failed(&mut self, now: Instant) {
        self.next = Some(now + RETRY);
    }

    pub(super) fn refresh(&mut self) {
        self.next = None;
    }

    pub(super) fn scope_changed(&mut self, requested: ProcessScope, canceled: bool, now: Instant) {
        if requested != ProcessScope::None {
            self.next = Some(self.next_process_sample(now));
        } else if canceled {
            self.next = Some(now + POLL);
        }
    }

    fn next_process_sample(&self, earliest: Instant) -> Instant {
        self.last_process_start
            .map_or(earliest, |last| earliest.max(last + POLL))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Connection, Panel, Pending};
    use super::*;

    #[test]
    fn only_an_authenticated_sibling_inherits_the_pending_probe_and_schedule() {
        let mut panel = Panel::default();
        let first = Connection {
            pane: 1,
            generation: 3,
        };
        let sibling = Connection {
            pane: 2,
            generation: 1,
        };
        let switch = |panel: &mut Panel, pane, transport| {
            panel.select_live(pane, "demo@host:22".into(), transport);
        };
        switch(&mut panel, first, 11);
        let start = Instant::now();
        panel
            .sampling
            .completed(start, ProcessScope::None, ProcessScope::None, start);
        let (cancel, mut canceled) = tokio::sync::oneshot::channel();
        panel.pending = Some(Pending {
            source: first,
            ticket: std::sync::Arc::new(()),
            _cancel: cancel,
            processes: ProcessScope::None,
            slot_at: start,
            started_at: chrono::Local::now().fixed_offset(),
        });
        switch(&mut panel, sibling, 11);
        assert!(panel.connection == Some(sibling));
        assert!(panel.pending.is_some());
        assert!(panel.sampling.is_waiting(start));
        switch(
            &mut panel,
            Connection {
                generation: 2,
                ..sibling
            },
            12,
        );
        assert!(panel.pending.is_none());
        assert!(matches!(
            canceled.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        assert!(!panel.sampling.is_waiting(start));
    }

    #[test]
    fn probe_latency_and_ui_timer_jitter_do_not_move_the_schedule() {
        let start = Instant::now();
        let mut schedule = Schedule::default();
        for (index, (launched, duration)) in [
            (0, 200),
            (5_100, 200),
            (10_700, 1_300),
            (15_300, 200),
            (20_900, 950),
            (25_200, 200),
        ]
        .into_iter()
        .enumerate()
        {
            let now = start + Duration::from_millis(launched);
            assert!(!schedule.is_waiting(now));
            let slot = schedule.begin(ProcessScope::None, now);
            assert_eq!(slot, start + POLL * index as u32);
            schedule.completed(
                slot,
                ProcessScope::None,
                ProcessScope::None,
                now + Duration::from_millis(duration),
            );
            assert!(schedule.is_waiting(slot + POLL - Duration::from_millis(1)));
            assert!(!schedule.is_waiting(slot + POLL));
        }
    }

    #[test]
    fn overruns_retry_and_resume_skip_unobserved_slots() {
        let start = Instant::now();
        let mut schedule = Schedule::default();
        let slot = schedule.begin(ProcessScope::None, start);
        let overrun = start + Duration::from_secs(12);
        schedule.completed(slot, ProcessScope::None, ProcessScope::None, overrun);
        assert!(!schedule.is_waiting(overrun));
        assert_eq!(
            schedule.begin(ProcessScope::None, overrun),
            start + POLL * 2
        );

        let failed = overrun + Duration::from_secs(1);
        schedule.failed(failed);
        let retry = failed + RETRY;
        assert!(schedule.is_waiting(retry - Duration::from_millis(1)));
        assert!(!schedule.is_waiting(retry));
        let slot = schedule.begin(ProcessScope::None, retry);
        assert_eq!(slot, start + POLL * 5);
        schedule.completed(slot, ProcessScope::None, ProcessScope::None, retry);

        let resumed = start + Duration::from_millis(90_900);
        assert!(!schedule.is_waiting(resumed));
        assert_eq!(
            schedule.begin(ProcessScope::None, resumed),
            start + POLL * 18
        );
    }

    #[test]
    fn a_late_process_scan_cannot_trigger_another_at_the_next_boundary() {
        let start = Instant::now();
        let mut schedule = Schedule::default();
        schedule.begin(ProcessScope::None, start);
        let delayed = start + Duration::from_millis(9_800);
        let slot = schedule.begin(ProcessScope::Storage, delayed);
        schedule.completed(
            slot,
            ProcessScope::Storage,
            ProcessScope::Storage,
            delayed + Duration::from_millis(50),
        );
        assert!(schedule.is_waiting(start + POLL * 2));
        assert!(schedule.is_waiting(delayed + POLL - Duration::from_millis(1)));
        assert!(!schedule.is_waiting(delayed + POLL));
    }

    #[test]
    fn scope_changes_preserve_the_cooldown_and_refresh_reuses_the_current_slot() {
        let start = Instant::now();
        let mut schedule = Schedule::default();
        let elapsed = |secs| start + Duration::from_secs(secs);
        let ordinary = schedule.begin(ProcessScope::None, start);
        schedule.scope_changed(ProcessScope::Basic, false, elapsed(1));
        schedule.completed(
            ordinary,
            ProcessScope::None,
            ProcessScope::Basic,
            elapsed(2),
        );
        assert!(!schedule.is_waiting(elapsed(2)));
        let basic = schedule.begin(ProcessScope::Basic, elapsed(2));
        assert_eq!(basic, ordinary);

        schedule.scope_changed(ProcessScope::Storage, false, elapsed(3));
        schedule.completed(
            basic,
            ProcessScope::Basic,
            ProcessScope::Storage,
            elapsed(4),
        );
        assert!(schedule.is_waiting(elapsed(6)));
        assert!(!schedule.is_waiting(elapsed(7)));
        assert_eq!(
            schedule.begin(ProcessScope::Storage, elapsed(7)),
            elapsed(5)
        );

        schedule.scope_changed(ProcessScope::None, true, elapsed(8));
        assert!(schedule.is_waiting(elapsed(12)));
        assert!(!schedule.is_waiting(elapsed(13)));
        let resumed = schedule.begin(ProcessScope::None, elapsed(13));
        schedule.completed(resumed, ProcessScope::None, ProcessScope::None, elapsed(13));
        assert!(schedule.is_waiting(elapsed(14)));
        schedule.refresh();
        assert!(!schedule.is_waiting(elapsed(14)));
        assert_eq!(schedule.begin(ProcessScope::None, elapsed(14)), resumed);
    }
}
