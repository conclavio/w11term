use super::*;
use w11term::ssh::health::{
    HISTORY_INTERVAL, HISTORY_SLOTS,
    process_handles::{DescriptorHistory, DescriptorObservation, DescriptorUsage, OpenFileLimit},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LimitHit {
    pub count: u32,
    pub soft: u64,
}

fn finite_limit(usage: DescriptorUsage) -> Option<u64> {
    match usage.soft_limit {
        Some(OpenFileLimit::Finite(limit)) if limit > 0 => Some(limit),
        _ => None,
    }
}

impl LimitHit {
    fn check(usage: DescriptorUsage) -> Option<Self> {
        let soft = finite_limit(usage)?;
        // Compare before rounding. The limit can be as large as u64::MAX.
        (usage.complete && u128::from(usage.count) * 10 >= u128::from(soft) * 9).then_some(Self {
            count: usage.count,
            soft,
        })
    }
}

#[derive(Default)]
pub(super) struct State {
    next: Option<Instant>,
    origin: Option<Instant>,
    pending: Option<(Pending, u64)>,
    boot_id: Option<String>,
    last_slot: u64,
    missed: u8,
    history: Option<Arc<DescriptorHistory>>,
    armed: bool,
    hit: Option<LimitHit>,
    error: Option<String>,
}

impl State {
    pub(super) fn cancel_pending(&mut self) {
        self.pending = None;
    }

    pub(super) fn failed(&self) -> bool {
        self.error.is_some()
    }

    pub(super) fn start(&mut self, boot_id: Option<&str>) {
        if self.next.is_none() {
            if self.boot_id.is_none() {
                self.boot_id = boot_id.map(str::to_owned);
            }
            self.error = None;
            self.hit = None;
            self.next = Some(Instant::now());
        }
    }

    pub(super) fn pause(&mut self) {
        self.armed = false;
        self.next = None;
        self.missed = 0;
        self.pending = None;
    }

    pub(super) fn arm(&mut self, enabled: bool) {
        self.armed = enabled && self.next.is_some();
    }

    fn fail(&mut self, error: String) {
        self.pause();
        self.error = Some(error);
    }

    pub(super) fn different_boot(&self, boot_id: Option<&str>) -> bool {
        self.boot_id
            .as_deref()
            .zip(boot_id)
            .is_some_and(|(expected, observed)| expected != observed)
    }

    pub(super) fn history(&self) -> Option<Arc<DescriptorHistory>> {
        self.history.clone()
    }

    fn record(&mut self, slot: u64, sample: DescriptorSample) -> Option<LimitHit> {
        if self.boot_id.is_some() && self.boot_id != sample.boot_id {
            self.fail("The Linux boot identity changed or is unavailable. Select a current process in SSH Health.".into());
            return None;
        }
        self.boot_id = sample.boot_id.clone();
        self.missed = 0;
        let skipped = slot
            .saturating_sub(self.last_slot)
            .min(HISTORY_SLOTS as u64) as usize;
        let history = Arc::make_mut(self.history.get_or_insert_with(Arc::default));
        history.boot_id = sample.boot_id;
        history.buckets.rotate_left(skipped);
        history.buckets[HISTORY_SLOTS - skipped..].fill(None);
        history.buckets[HISTORY_SLOTS - 1] = Some(DescriptorObservation::new(
            Local::now().fixed_offset(),
            sample.usage,
        ));
        self.last_slot = slot;
        if self.armed
            && let Some(hit) = LimitHit::check(sample.usage)
        {
            self.pause();
            self.hit = Some(hit);
            return Some(hit);
        }
        None
    }

    pub(super) fn finish(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Option<DescriptorSample>, String>,
    ) -> Option<LimitHit> {
        if let Some((_, slot)) = self
            .pending
            .take_if(|(pending, _)| Arc::ptr_eq(&pending.ticket, ticket))
        {
            match result {
                Ok(Some(sample)) => return self.record(slot, sample),
                Ok(None) => {
                    // Preserve the last real reading for snapshots. The next
                    // success rotates the skipped slots into the chart as gaps.
                    self.missed += 1;
                    if self.missed == 3 {
                        self.fail(
                            "Three consecutive descriptor samples timed out. Resume to try again."
                                .into(),
                        );
                    }
                }
                Err(error) => self.fail(error),
            }
        }
        None
    }

    pub(super) fn view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let running = self.next.is_some();
        let button = if running {
            "Pause descriptor history"
        } else if self.origin.is_some() || self.error.is_some() {
            "Resume descriptor history"
        } else {
            "Watch descriptor count"
        };
        let toggle = visit.clone();
        let visit = visit.clone();
        let mut views = vec![KeyedView::new(
            "watch-count",
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(
                    ctx.callback(move |_| dispatch(Action::WatchCount(visit.clone(), !running))),
                )
                .content(button),
        )];
        if running || self.history.is_some() {
            views.push(KeyedView::new(
                "pause-at-limit",
                CheckBox::new()
                    .is_enabled(running)
                    .is_checked(self.armed)
                    .on_is_checked_changed(ctx.callback(move |checked| {
                        dispatch(Action::PauseAtLimit(toggle.clone(), checked))
                    }))
                    .content("Pause at 90% of soft limit"),
            ));
        }
        if let Some(history) = &self.history
            && let Some(latest) = history.latest()
        {
            if let Some(hit) = self.hit {
                views.push(KeyedView::new(
                    "limit-hit",
                    caption(&format!(
                        "Descriptor watch paused · {} open · Soft limit {}",
                        hit.count, hit.soft
                    )),
                ));
            } else if self.armed {
                let status = match finite_limit(latest.usage) {
                    None => "Waiting for a finite, positive soft limit".to_owned(),
                    Some(_) if !latest.usage.complete => {
                        "Waiting for a complete descriptor count".to_owned()
                    }
                    Some(limit) => format!("Watching the live soft limit · {limit}"),
                };
                views.push(KeyedView::new("limit-status", caption(&status)));
            }
            views.push(KeyedView::new(
                "watched-count",
                caption(&format!(
                    "Latest watched count · {}",
                    usage::count(latest.usage)
                )),
            ));
            let scale = history
                .complete_counts()
                .into_iter()
                .flatten()
                .max()
                .unwrap_or(1)
                .max(1);
            if let Some(plot) = plot(history, "Descriptor count", scale) {
                views.push(KeyedView::new(
                    "watch-period",
                    caption("Descriptor history · 5-second samples"),
                ));
                views.push(KeyedView::new("watch-plot", plot));
            }
        } else if running && self.missed == 0 {
            views.push(KeyedView::new(
                "watch-loading",
                caption("Reading descriptor count…"),
            ));
        }
        if self.missed > 0 {
            views.push(KeyedView::new(
                "watch-missed",
                caption("Descriptor sample timed out · Waiting for the next reading"),
            ));
        }
        if let Some(error) = &self.error {
            views.push(KeyedView::new(
                "watch-error",
                caption(&format!(
                    "Descriptor history stopped · {}",
                    diagnostics::safe_text(error)
                )),
            ));
        }
        views
    }
}

fn plot(history: &DescriptorHistory, label: &str, scale: u64) -> Option<View> {
    resource_history::chart(label, history.complete_counts(), scale, 12.0, |count| {
        count.to_string()
    })
}

pub(super) fn saved_rows(baseline: Option<&Snapshot>, current: &Snapshot) -> Vec<KeyedView> {
    let before = baseline.and_then(|baseline| baseline.descriptor_history.as_deref());
    let after = current.descriptor_history.as_deref();
    let scale = before
        .into_iter()
        .chain(after)
        .flat_map(|history| history.complete_counts().into_iter().flatten())
        .max()
        .unwrap_or(1)
        .max(1);
    let after_title = if baseline.is_some() {
        "After descriptor count"
    } else {
        "Descriptor count"
    };
    [
        (
            "baseline-descriptor-history",
            before,
            "Before descriptor count",
        ),
        ("descriptor-history", after, after_title),
    ]
    .into_iter()
    .filter_map(|(key, history, title)| {
        Some(KeyedView::new(key, saved_view(history?, title, scale)?))
    })
    .collect()
}

fn saved_view(history: &DescriptorHistory, title: &str, scale: u64) -> Option<View> {
    let latest = history.latest()?;
    let time = latest.sample_time().ok()?.with_timezone(&Local);
    Some(
        StackPanel::new().spacing(3.0).children((
            caption(&format!("{title} · 5-second samples")),
            caption(&format!(
                "Latest watched count · {} · {}",
                usage::count(latest.usage),
                time.format("%Y-%m-%d %H:%M:%S %:z")
            )),
            history
                .termination
                .map_or_else(View::empty, |end| caption(&end.label()).into()),
            plot(history, title, scale).unwrap_or_else(View::empty),
        )),
    )
}

impl TerminalApp {
    pub(in crate::app::health) fn poll_descriptor_watch(&mut self, ctx: &ComponentContext<Self>) {
        let now = Instant::now();
        let Some(browser) = &self.health.handles else {
            return;
        };
        let Some(live) = &browser.live else { return };
        if self.health.trace_draft.is_some()
            || browser.pending()
            || browser.watch.pending.is_some()
            || browser.watch.next.is_none_or(|next| now < next)
        {
            return;
        }
        let (pid, started) = browser.identity;
        let source = live.source;
        let target = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(source.generation));
        let watch = &mut self.health.handles.as_mut().unwrap().watch;
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                watch.fail(error.to_string());
                return;
            }
        };
        let origin = *watch.origin.get_or_insert(now);
        let interval = HISTORY_INTERVAL.as_secs();
        let slot = now.duration_since(origin).as_secs() / interval;
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        watch.pending = Some((
            Pending {
                ticket: ticket.clone(),
                _cancel: cancel,
            },
            slot,
        ));
        let next = origin + Duration::from_secs((slot + 1) * interval);
        watch.next = Some(next);
        let rejected = dispatch(Action::CountSample(
            ticket.clone(),
            Err("Descriptor count worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                dispatch(Action::CountSample(
                    ticket,
                    target
                        .descriptor_watch_slot_blocking(pid, started, next, canceled)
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

    fn sample(count: u32, complete: bool, boot: &str) -> DescriptorSample {
        DescriptorSample {
            boot_id: Some(boot.into()),
            usage: DescriptorUsage {
                count,
                complete,
                soft_limit: None,
                hard_limit: None,
            },
        }
    }

    #[test]
    fn saved_report_keeps_live_handle_reads_moving_without_revealing_paths() {
        check_covered_handle_reads(false);
    }

    #[test]
    fn files_keeps_the_descriptor_watch_ready_for_the_next_sample() {
        check_covered_handle_reads(true);
    }

    fn check_covered_handle_reads(files_open: bool) {
        let load_ticket = Arc::new(());
        let count_ticket = Arc::new(());
        let (cancel_load, _load) = oneshot::channel();
        let (cancel_count, _count) = oneshot::channel();
        let source = Connection {
            pane: 2,
            generation: 1,
        };
        let mut panel = Panel {
            open: !files_open,
            files_return: files_open.then_some(source),
            saved: (!files_open).then(|| saved::ViewState::Loading {
                ticket: Arc::new(()),
                comparison: false,
            }),
            handles: Some(Browser {
                visit: Arc::new(()),
                live: Some(LiveProcess {
                    owner: Arc::new(()),
                    source,
                }),
                identity: (NonZeroU32::new(3).unwrap(), 4),
                pending: Some(Pending {
                    ticket: load_ticket.clone(),
                    _cancel: cancel_load,
                }),
                result: None,
                baseline: None,
                changes_only: false,
                error: None,
                reveal: reveal::State::default(),
                watch: State {
                    next: Some(Instant::now()),
                    pending: Some((
                        Pending {
                            ticket: count_ticket.clone(),
                            _cancel: cancel_count,
                        },
                        1,
                    )),
                    ..State::default()
                },
                query: String::new(),
                page: 0,
            }),
            ..Panel::default()
        };
        let stale = Arc::new(());
        assert!(
            panel
                .finish_process_handle_read(Action::Loaded(stale.clone(), Err("stale".into())))
                .is_none()
        );
        assert!(
            panel
                .finish_process_handle_read(Action::CountSample(
                    stale.clone(),
                    Ok(Some(sample(99, true, "boot"))),
                ))
                .is_none()
        );
        let browser = panel.handles.as_ref().unwrap();
        assert!(browser.pending());
        assert!(browser.watch.pending.is_some());
        assert!(browser.watch.history().is_none());
        assert!(
            panel
                .finish_process_handle_read(Action::Loaded(
                    load_ticket,
                    Ok(ProcessHandles {
                        entries: Vec::new(),
                        boot_id: Some("boot".into()),
                        usage: None,
                        limited: false,
                        sockets_limited: false,
                        capture_namespace: None,
                    }),
                ))
                .is_none()
        );
        assert!(
            panel
                .finish_process_handle_read(Action::CountSample(
                    count_ticket,
                    Ok(Some(sample(12, true, "boot"))),
                ))
                .is_none()
        );
        let browser = panel.handles.as_mut().unwrap();
        assert!(!browser.pending());
        assert!(browser.result.is_some());
        assert!(browser.watch.pending.is_none());
        assert!(browser.watch.next.is_some());
        assert_eq!(
            browser
                .watch
                .history()
                .unwrap()
                .latest()
                .unwrap()
                .usage
                .count,
            12
        );
        let (path_ticket, _path) = browser.reveal.begin(7, reveal::PathAction::Follow);
        let location = || HandleLocation {
            directory: "/tmp".into(),
            name: Some("test.log".into()),
        };
        assert!(
            panel
                .finish_process_handle_read(Action::PathRead(stale, Ok(location())))
                .is_none()
        );
        assert!(panel.handles.as_ref().unwrap().pending());
        assert!(
            panel
                .finish_process_handle_read(Action::PathRead(path_ticket, Ok(location())))
                .is_none()
        );
        assert!(!panel.handles.as_ref().unwrap().pending());
        let back = Action::Back(panel.handles.as_ref().unwrap().visit.clone());
        if files_open {
            assert!(panel.finish_process_handle_read(back).is_none());
            assert!(panel.files_return == Some(source));
        } else {
            assert!(panel.finish_process_handle_read(back).is_some());
            assert!(matches!(
                panel.saved,
                Some(saved::ViewState::Loading { .. })
            ));
        }
    }

    #[test]
    fn sibling_keeps_counts_but_retires_the_old_path_and_watch_requests() {
        let old = Arc::new(Snapshot {
            handles: Arc::new(ProcessHandles {
                entries: vec![],
                boot_id: Some("boot".into()),
                usage: None,
                limited: false,
                sockets_limited: false,
                capture_namespace: None,
            }),
            observed_at: Local::now().fixed_offset(),
            descriptor_history: None,
        });
        let visit = Arc::new(());
        let ticket = Arc::new(());
        let (cancel, mut canceled) = oneshot::channel();
        let mut watch = State::default();
        watch.start(Some("boot"));
        watch.record(0, sample(13, true, "boot"));
        watch.pending = Some((
            Pending {
                ticket: ticket.clone(),
                _cancel: cancel,
            },
            1,
        ));
        let mut reveal = reveal::State::default();
        let (path, mut path_canceled) = reveal.begin(7, reveal::PathAction::Show);
        let browser = Browser {
            visit: visit.clone(),
            live: Some(LiveProcess {
                owner: Arc::new(()),
                source: Connection {
                    pane: 1,
                    generation: 3,
                },
            }),
            identity: (NonZeroU32::new(42).unwrap(), 9),
            pending: None,
            result: Some(old.clone()),
            baseline: Some(old.clone()),
            changes_only: true,
            error: None,
            reveal,
            watch,
            query: "log".into(),
            page: 0,
        };
        let mut moved = browser.prepare_for_sibling().unwrap();
        let sibling = Connection {
            pane: 2,
            generation: 8,
        };
        let owner = Arc::new(());
        moved.rebind(sibling, owner.clone());
        for canceled in [&mut canceled, &mut path_canceled] {
            assert!(matches!(
                canceled.try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            ));
        }
        assert!(moved.reveal.finish(&path).is_none());
        moved.watch.finish(&ticket, Err("retired".into()));
        assert!(moved.watch.next.is_some());
        assert_eq!(
            moved.watch.history().unwrap().latest().unwrap().usage.count,
            13
        );
        assert!(
            moved
                .live
                .as_ref()
                .is_some_and(|live| live.source == sibling && Arc::ptr_eq(&live.owner, &owner))
        );
        assert!(!Arc::ptr_eq(&visit, &moved.visit));
        assert!(!Arc::ptr_eq(&old, moved.result.as_ref().unwrap()));
        assert!(Arc::ptr_eq(&old, moved.baseline.as_ref().unwrap()));
        assert!(moved.changes_only && moved.query == "log");
    }

    #[test]
    fn watch_keeps_missing_and_partial_buckets_distinct_from_zero() {
        let mut watch = State::default();
        watch.record(0, sample(0, true, "boot"));
        watch.record(2, sample(65_537, false, "boot"));
        watch.record(3, sample(20, true, "boot"));
        let captured = watch.history().unwrap();
        assert_eq!(
            &captured.complete_counts()[HISTORY_SLOTS - 4..],
            &[Some(0), None, None, Some(20)]
        );
        assert!(
            !captured.buckets[HISTORY_SLOTS - 2]
                .as_ref()
                .unwrap()
                .usage
                .complete
        );
        watch.record(28, sample(21, true, "boot"));
        assert_eq!(
            watch
                .history()
                .unwrap()
                .complete_counts()
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            [21]
        );
        assert_eq!(captured.latest().unwrap().usage.count, 20);
    }

    #[test]
    fn live_watch_leaves_a_gap_for_timeouts_and_stops_on_repeated_misses_or_hard_errors() {
        let mut watch = State::default();
        watch.start(Some("boot"));
        let finish = |state: &mut State, slot, result| {
            let (_cancel, _canceled) = oneshot::channel();
            let ticket = Arc::new(());
            state.pending = Some((
                Pending {
                    ticket: ticket.clone(),
                    _cancel,
                },
                slot,
            ));
            state.finish(&ticket, result);
        };
        finish(&mut watch, 0, Ok(Some(sample(4, true, "boot"))));
        let before = watch.history().unwrap();
        finish(&mut watch, 1, Ok(None));
        assert_eq!(watch.missed, 1);
        assert!(watch.next.is_some() && watch.pending.is_none());
        assert!(Arc::ptr_eq(&before, &watch.history().unwrap()));
        finish(&mut watch, 2, Ok(Some(sample(7, true, "boot"))));
        let history = watch.history().unwrap();
        assert_eq!(
            &history.complete_counts()[HISTORY_SLOTS - 3..],
            &[Some(4), None, Some(7)]
        );
        assert_eq!(before.latest().unwrap().usage.count, 4);
        assert_eq!(watch.missed, 0);
        finish(&mut watch, 3, Ok(None));
        finish(&mut watch, 4, Ok(None));
        assert!(watch.next.is_some());
        finish(&mut watch, 5, Ok(None));
        assert!(
            watch.next.is_none() && watch.error.as_ref().unwrap().contains("Three consecutive")
        );
        watch.start(Some("boot"));
        assert!(watch.error.is_none());
        finish(&mut watch, 6, Ok(None));
        assert_eq!(watch.missed, 1);
        finish(&mut watch, 7, Err("PID reused".into()));
        assert!(watch.next.is_none());
        assert_eq!(watch.error.as_deref(), Some("PID reused"));
        assert_eq!(watch.history().unwrap().latest().unwrap().usage.count, 7);
    }

    #[test]
    fn limit_uses_the_current_complete_sample_without_rounding_or_overflow() {
        let mut usage = sample(57, true, "boot").usage;
        usage.soft_limit = Some(OpenFileLimit::Finite(64));
        assert!(LimitHit::check(usage).is_none());
        usage.count = 58;
        assert_eq!(
            LimitHit::check(usage),
            Some(LimitHit {
                count: 58,
                soft: 64
            })
        );
        usage.complete = false;
        assert!(LimitHit::check(usage).is_none());
        usage.complete = true;
        usage.count = u32::MAX;
        usage.hard_limit = Some(OpenFileLimit::Finite(1));
        for soft in [
            None,
            Some(OpenFileLimit::Unlimited),
            Some(OpenFileLimit::Finite(0)),
            Some(OpenFileLimit::Finite(u64::MAX)),
        ] {
            usage.soft_limit = soft;
            assert!(LimitHit::check(usage).is_none());
        }
    }

    #[test]
    fn limit_pauses_once_on_a_fresh_reading_and_keeps_the_triggering_count() {
        let mut watch = State::default();
        let begin = |watch: &mut State, slot| {
            let (_cancel, _rx) = oneshot::channel();
            let ticket = Arc::new(());
            watch.pending = Some((
                Pending {
                    ticket: ticket.clone(),
                    _cancel,
                },
                slot,
            ));
            ticket
        };
        let reading = |boot: &str| {
            let mut value = sample(18, true, boot);
            value.usage.soft_limit = Some(OpenFileLimit::Finite(20));
            Ok(Some(value))
        };
        watch.start(Some("boot"));
        let first = begin(&mut watch, 0);
        assert!(watch.finish(&first, reading("boot")).is_none());
        watch.arm(true);
        let deadline = begin(&mut watch, 1);
        assert!(watch.finish(&first, reading("boot")).is_none());
        assert!(watch.finish(&deadline, Ok(None)).is_none());
        assert!(watch.armed && watch.next.is_some());
        let trigger = begin(&mut watch, 2);
        let hit = watch.finish(&trigger, reading("boot")).unwrap();
        assert_eq!(
            hit,
            LimitHit {
                count: 18,
                soft: 20
            }
        );
        assert_eq!(watch.hit, Some(hit));
        assert_eq!(watch.history().unwrap().latest().unwrap().usage.count, 18);
        assert!(watch.next.is_none() && !watch.armed);
        assert!(watch.finish(&trigger, reading("boot")).is_none());
        watch.arm(true);
        watch.start(Some("boot"));
        assert!(!watch.armed && watch.hit.is_none());
        let resumed = begin(&mut watch, 3);
        assert!(watch.finish(&resumed, reading("boot")).is_none());
        assert!(watch.next.is_some());
        watch.arm(true);
        let canceled = begin(&mut watch, 4);
        watch.pause();
        assert!(watch.finish(&canceled, reading("boot")).is_none());
        watch.start(Some("boot"));
        watch.arm(true);
        let changed = begin(&mut watch, 5);
        assert!(watch.finish(&changed, reading("other")).is_none());
        assert!(watch.failed() && !watch.armed && watch.hit.is_none());
    }

    #[test]
    fn watch_stops_on_boot_change_and_discards_a_canceled_reply() {
        let mut watch = State::default();
        watch.record(0, sample(13, true, "before"));
        watch.start(None);
        watch.record(1, sample(99, true, "after"));
        assert!(watch.next.is_none());
        assert!(watch.error.is_some());
        assert_eq!(watch.history().unwrap().latest().unwrap().usage.count, 13);

        watch.start(None);
        let (_cancel, _canceled) = oneshot::channel();
        let ticket = Arc::new(());
        watch.pending = Some((
            Pending {
                ticket: ticket.clone(),
                _cancel,
            },
            1,
        ));
        watch.pause();
        watch.finish(&ticket, Ok(Some(sample(14, true, "before"))));
        assert_eq!(watch.history().unwrap().latest().unwrap().usage.count, 13);
    }
}
