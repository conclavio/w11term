//! Keep the matching reading intact while collecting a bounded amount of
//! context. A follow-up uses the normal transport's existing polling slots.
use super::*;

pub(in crate::app::health) struct Capture {
    start: Instant,
    end: Instant,
    latest_slot: Instant,
    received: u64,
    latest: Option<Reading>,
    stopped: Option<&'static str>,
}

impl Capture {
    fn new(start: Instant, seconds: u16) -> Self {
        Self {
            start,
            end: start + Duration::from_secs(u64::from(seconds)),
            latest_slot: start,
            received: 0,
            latest: None,
            stopped: None,
        }
    }

    fn expired(&self, now: Instant) -> bool {
        // Allow the last requested poll one slot in which to respond.
        // Missed samples never extend the collection.
        now >= self.end + POLL
    }

    fn expected(&self) -> u64 {
        self.end.duration_since(self.start).as_secs() / POLL.as_secs()
    }

    pub(super) fn progress(&self) -> String {
        format!(
            "{} of {} readings · {} s after spike",
            self.received,
            self.expected(),
            self.end.duration_since(self.start).as_secs()
        )
    }
}

impl Watch {
    pub(in crate::app::health) fn collecting(&self) -> bool {
        matches!(self, Self::Collecting(_))
    }

    pub(in crate::app::health) fn begin_capture(
        &mut self,
        reading: &mut Reading,
        slot: Instant,
    ) -> bool {
        let Self::Held(trigger) = *self else {
            return false;
        };
        let seconds = trigger.options.after_seconds;
        if seconds == 0 {
            return false;
        }
        let mut capture = Capture::new(slot, seconds);
        if reading.snapshot.boot_id.is_none() {
            capture.stopped = Some("No boot ID to match later readings");
        } else {
            *self = Self::Collecting(trigger);
        }
        reading.after = Some(Box::new(capture));
        self.collecting()
    }
}

impl Reading {
    pub(in crate::app::health) fn latest_sample(&self) -> &Self {
        self.after
            .as_ref()
            .and_then(|after| after.latest.as_ref())
            .unwrap_or(self)
    }

    pub(in crate::app::health) fn after_spike(
        &self,
    ) -> Option<(
        &resource_history::Window,
        chrono::DateTime<chrono::FixedOffset>,
    )> {
        let latest = self.after.as_ref()?.latest.as_ref()?;
        Some((&latest.history, latest.timestamp))
    }

    pub(in crate::app::health) fn capture_expired(&self, now: Instant) -> bool {
        self.after.as_ref().is_none_or(|after| after.expired(now))
    }

    /// Return true once the trigger can be held without any further probes.
    pub(in crate::app::health) fn collect_interval(
        &mut self,
        snapshot: Box<Snapshot>,
        history: &mut resource_history::History,
        pending: &Pending,
        source: Connection,
        ctx: &ComponentContext<TerminalApp>,
    ) -> bool {
        let Some(after) = &self.after else {
            return true;
        };
        let now = Instant::now();
        let slot = pending.slot_at;
        if after.expired(now) || slot > after.end {
            return true;
        }
        if slot <= after.latest_slot {
            return false;
        }
        let previous = self.latest_sample();
        if !snapshot.can_compare_counters(&previous.snapshot) {
            self.after.as_mut().unwrap().stopped = Some("Boot ID or uptime changed");
            return true;
        }
        let next = Reading::new(
            Arc::from(snapshot),
            history,
            resource_history::SampleTime {
                slot_at: slot,
                observed_at: now,
            },
            pending.started_at,
            Some(previous),
            source,
            ctx.sender(),
        );
        let after = self.after.as_mut().unwrap();
        after.latest_slot = slot;
        after.received += 1;
        after.latest = Some(next);
        slot >= after.end
    }

    pub(super) fn capture_view(
        &self,
        connection: Connection,
        active: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let after = self.after.as_deref()?;
        let can_compare = self
            .after_spike()
            .is_some_and(|(window, _)| window.spike_baseline(&self.history).is_some());
        let state = if active {
            "Collecting"
        } else if let Some(reason) = after.stopped {
            reason
        } else if !can_compare {
            "No later reading"
        } else if after.received < after.expected() {
            "Partial"
        } else {
            "Captured"
        };
        let note = TextBlock::new()
            .text(format!("{state} · {}", after.progress()))
            .text_wrapping(TextWrapping::Wrap);
        if !active && !can_compare {
            return Some(note.into());
        }
        let sample = Arc::downgrade(&self.snapshot);
        let (label, caption) = if active {
            ("Finish spike capture", "Finish now")
        } else {
            ("Compare spike intervals", "Compare intervals")
        };
        Some(
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.)
                .children((
                    note.vertical_alignment(VerticalAlignment::Center),
                    Button::new()
                        .grid_column(1)
                        .automation_name(label)
                        .on_click(ctx.callback(move |_| {
                            Message::Health(Action::InspectSpike(logs::Request::capture(
                                connection,
                                sample.clone(),
                                active,
                            )))
                        }))
                        .content(caption),
                )),
        )
    }
}

impl Panel {
    pub(in crate::app::health) fn finish_capture(&mut self) {
        if let Watch::Collecting(trigger) = self.spike {
            self.spike = Watch::Held(trigger);
            self.set_sampling_paused(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trigger() -> Trigger {
        Trigger {
            hit: Hit::Oom { count: 1 },
            rule: Rule {
                metric: Metric::Oom,
                limit: Limit::BasisPoints(0),
            },
            options: WatchOptions {
                after_seconds: 15,
                processes: true,
                across_tabs: true,
                ..Default::default()
            },
        }
    }

    #[test]
    fn only_supported_durations_survive_edit_and_rearm() {
        let mut watch = Watch::Off;
        watch.edit(Edit::Open);
        watch.edit(Edit::AfterSeconds(900));
        assert!(matches!(
            watch,
            Watch::Editing(
                _,
                WatchOptions {
                    after_seconds: 0,
                    ..
                },
                _
            )
        ));
        watch.edit(Edit::AfterSeconds(30));
        watch.edit(Edit::Arm);
        watch.edit(Edit::AfterSeconds(15));
        assert!(matches!(
            watch,
            Watch::Waiting(
                _,
                WatchOptions {
                    after_seconds: 30,
                    ..
                }
            )
        ));
        assert!(matches!(
            trigger().rearm(),
            Watch::Waiting(
                _,
                WatchOptions {
                    after_seconds: 15,
                    ..
                }
            )
        ));
    }

    #[test]
    fn missed_intervals_are_visible_even_if_the_last_poll_arrives() {
        let mut capture = Capture::new(Instant::now(), 15);
        capture.latest_slot = capture.end;
        capture.received = 2;
        assert_eq!(capture.progress(), "2 of 3 readings · 15 s after spike");
    }

    #[test]
    fn late_or_missed_polls_never_move_the_deadline() {
        let start = Instant::now();
        let capture = Capture::new(start, 15);
        assert!(!capture.expired(start + Duration::from_secs(15)));
        assert!(capture.expired(start + Duration::from_secs(15) + POLL));
    }

    #[test]
    fn finishing_keeps_the_original_trigger_and_drops_the_pending_probe() {
        let trigger = trigger();
        let mut panel = Panel {
            spike: Watch::Collecting(trigger),
            ..Default::default()
        };
        assert!(panel.spike.across_tabs());
        assert!(panel.process_scope() == ProcessScope::Storage);
        let (cancel, mut receiver) = oneshot::channel();
        panel.pending = Some(Pending {
            source: Connection {
                pane: 1,
                generation: 2,
            },
            ticket: Arc::new(()),
            _cancel: cancel,
            processes: ProcessScope::Storage,
            slot_at: Instant::now(),
            started_at: chrono::Local::now().fixed_offset(),
        });
        panel.finish_capture();
        assert!(panel.sampling.paused());
        assert!(panel.pending.is_none());
        assert!(matches!(
            receiver.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert!(matches!(panel.spike, Watch::Held(t) if t.hit == trigger.hit));
        assert!(!panel.spike.across_tabs());
    }
}
