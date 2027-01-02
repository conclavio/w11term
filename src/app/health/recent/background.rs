//! Keep a one-shot watch on its authenticated transport when focus moves.
//! Park the current probe with its ticket so a tab switch cannot duplicate
//! a sample, lose the first matching response or feed it to the new pane.
use super::*;

pub(super) enum Condition {
    Spike(spike::Watch),
    Processes(Box<process_list::Browser>),
}

impl Condition {
    pub(super) fn section(&self) -> Section {
        match self {
            Self::Spike(_) => Section::Overview,
            Self::Processes(_) => Section::Processes,
        }
    }

    pub(super) fn process_scope(&self) -> ProcessScope {
        match self {
            Self::Spike(spike) => spike.process_scope(),
            Self::Processes(list) if list.wants_storage() => ProcessScope::Storage,
            Self::Processes(_) => ProcessScope::Basic,
        }
    }

    fn reset_progress(&mut self) {
        if let Self::Spike(spike) = self {
            spike.reset_progress();
        }
    }

    fn label(&self, reading: Option<&Reading>) -> Option<String> {
        match self {
            Self::Spike(spike) => spike.background_label(reading),
            Self::Processes(list) => list.watch_note(),
        }
    }
}

pub(super) struct Watch {
    pub(super) condition: Condition,
    pub(super) pending: Option<Pending>,
    preferred: Option<u64>,
    visit: Arc<()>,
}

impl Watch {
    pub(super) fn new(
        source: Option<Connection>,
        pending: Option<Pending>,
        condition: Condition,
    ) -> Self {
        Self {
            condition,
            pending,
            preferred: source.map(|c| c.pane),
            visit: Arc::new(()),
        }
    }
}

impl Connections {
    pub(in crate::app::health) fn has_watch_slot(&self) -> bool {
        self.entries
            .iter()
            .filter(|(_, state)| state.background.is_some())
            .count()
            < MAX_INACTIVE
    }

    pub(super) fn evict_excess(&mut self) {
        if self.entries.len() > MAX_INACTIVE {
            // Opening Attention can park a fourth host just after a hit.
            // Prefer expiring ordinary readings. Never evict an armed watch.
            let idle = |(_, state): &(_, Measurements)| state.background.is_none();
            if let Some(index) = self
                .entries
                .iter()
                .rposition(|entry| {
                    idle(entry) && entry.1.paused_list.is_none() && entry.1.spike.is_none()
                })
                .or_else(|| self.entries.iter().rposition(idle))
            {
                self.entries.remove(index);
            }
        }
    }

    fn watch_index(&self, visit: &Arc<()>) -> Option<usize> {
        self.entries.iter().position(|(_, state)| {
            state
                .background
                .as_ref()
                .is_some_and(|watch| Arc::ptr_eq(&watch.visit, visit))
        })
    }

    pub(in crate::app::health) fn cancel_watch(&mut self, visit: &Arc<()>) {
        if let Some(index) = self.watch_index(visit) {
            self.entries[index].1.stop_watch();
        }
    }

    pub(in crate::app::health) fn keep_watches_for(&mut self, section: Option<Section>) {
        for (_, state) in &mut self.entries {
            if state
                .background
                .as_ref()
                .is_some_and(|w| Some(w.condition.section()) != section)
            {
                state.stop_watch();
            }
        }
    }
}

impl Measurements {
    pub(super) fn collecting(&self) -> bool {
        self.background.as_ref().is_some_and(
            |watch| matches!(&watch.condition, Condition::Spike(spike) if spike.collecting()),
        )
    }

    fn stop_watch(&mut self) {
        // Cancelling after a hit still retains the trigger and any completed intervals.
        if let Some(Watch {
            condition: Condition::Spike(spike::Watch::Collecting(trigger)),
            ..
        }) = self.background.take()
        {
            self.spike = Some(trigger);
            self.sampling.pause();
        }
    }

    fn observe_watch(&mut self, reading: &mut Reading, slot: Instant) -> Option<SampleMatch> {
        let mut watch = self.background.take()?;
        watch.condition = match watch.condition {
            Condition::Spike(mut spike) => {
                if let Some(trigger) = spike.observe(reading) {
                    if spike.begin_capture(reading, slot) {
                        watch.condition = Condition::Spike(spike);
                        self.background = Some(watch);
                    } else {
                        self.spike = Some(trigger);
                    }
                    return Some(SampleMatch::Spike(trigger.hit));
                }
                Condition::Spike(spike)
            }
            Condition::Processes(mut list) => {
                list.replace(Some(reading));
                if let Some(count) = list.hold_match() {
                    self.paused_list = Some(list);
                    return Some(SampleMatch::Processes(count));
                }
                // Replacing the reading can invalidate a change filter's baseline.
                if !list.watching_across_tabs() {
                    return None;
                }
                Condition::Processes(list)
            }
        };
        self.background = Some(watch);
        None
    }
}

impl TerminalApp {
    // Prefer the pane that armed the watch. A surviving sibling may take
    // over only if it is still in this window on that exact transport.
    fn watch_session(
        &self,
        membership: &Membership,
        preferred: Option<u64>,
    ) -> Option<(Connection, &Session, w11term::ssh::ConnectionShare)> {
        if !connected(membership) {
            return None;
        }
        let owner = membership.borrow().clone();
        preferred
            .into_iter()
            .chain(owner.pane_ids.iter().copied())
            .find_map(|pane| {
                let Page::Terminal(live) = &self.tabs.get(self.tab_for_pane(pane)?)?.page else {
                    return None;
                };
                let session = live.session.as_ref();
                let generation = session.health_connection_generation()?;
                let link = session.ssh_connection_at(generation)?;
                (link.transport_id() == owner.id).then_some((
                    Connection { pane, generation },
                    session,
                    link,
                ))
            })
    }

    pub(in crate::app::health) fn focus_background_watch(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        // A queued click can outlive the row or the pane that armed it.
        // Resolve the current owner again, using the same check as polling.
        let recent = &self.health.recent;
        let Some(index) = recent.watch_index(visit) else {
            return;
        };
        let (membership, state) = &recent.entries[index];
        if let Some(watch) = &state.background
            && let Some((source, ..)) = self.watch_session(membership, watch.preferred)
            && let Some(id) = self.tab_for_pane(source.pane)
            && self.incoming.is_none()
            && !self.existing_destination_blocked()
            && self.tabs.select(id)
        {
            self.sync_selection(ctx);
            self.activate(ctx);
        }
    }

    pub(in crate::app::health) fn poll_background_watches(&mut self, ctx: &ComponentContext<Self>) {
        for index in 0..self.health.recent.entries.len() {
            let (membership, state) = &self.health.recent.entries[index];
            let Some(watch) = &state.background else {
                continue;
            };
            if state.collecting()
                && state
                    .reading
                    .as_ref()
                    .is_none_or(|r| r.capture_expired(Instant::now()))
            {
                self.health.recent.entries[index].1.stop_watch();
                continue;
            }
            let Some((source, session, _)) = self.watch_session(membership, watch.preferred) else {
                self.health.recent.entries[index].1.stop_watch();
                continue;
            };
            if watch.pending.is_some() || state.sampling.is_waiting(Instant::now()) {
                continue;
            }
            let target = session.health_target(source.generation);
            let state = &mut self.health.recent.entries[index].1;
            let Some(watch) = &mut state.background else {
                continue;
            };
            match target {
                Ok(target) => {
                    watch.preferred = Some(source.pane);
                    watch.pending = Some(Self::start_health_probe(
                        source,
                        target,
                        watch.condition.process_scope(),
                        &mut state.sampling,
                        ctx,
                    ));
                }
                Err(error) => {
                    watch.condition.reset_progress();
                    state.error = Some(error.to_string());
                    state.sampling.failed(Instant::now());
                }
            }
        }
    }

    pub(in crate::app::health) fn finish_background_watch(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Box<Snapshot>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(index) = self.health.recent.entries.iter().position(|(_, state)| {
            state
                .background
                .as_ref()
                .and_then(|w| w.pending.as_ref())
                .is_some_and(|p| Arc::ptr_eq(&p.ticket, ticket))
        }) else {
            return;
        };
        let (membership, state) = &self.health.recent.entries[index];
        let preferred = state.background.as_ref().and_then(|w| w.preferred);
        let Some((source, ..)) = self.watch_session(membership, preferred) else {
            self.health.recent.entries[index].1.stop_watch();
            return;
        };
        let state = &mut self.health.recent.entries[index].1;
        let Some(watch) = &mut state.background else {
            return;
        };
        let Some(pending) = watch.pending.take() else {
            return;
        };
        let now = Instant::now();
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(_) if pending.source != source => {
                watch.condition.reset_progress();
                state.sampling.refresh();
                return;
            }
            Err(error) => {
                watch.condition.reset_progress();
                state.error = Some(error);
                state.sampling.failed(now);
                return;
            }
        };
        if matches!(&watch.condition, Condition::Spike(spike) if spike.collecting()) {
            state.error = None;
            state.sampling.completed(
                pending.slot_at,
                pending.processes,
                watch.condition.process_scope(),
                now,
            );
            if state.reading.as_mut().is_none_or(|trigger| {
                trigger.collect_interval(snapshot, &mut state.history, &pending, source, ctx)
            }) {
                state.stop_watch();
            }
            return;
        }
        let mut reading = Reading::new(
            Arc::from(snapshot),
            &mut state.history,
            resource_history::SampleTime {
                slot_at: pending.slot_at,
                observed_at: now,
            },
            pending.started_at,
            state.reading.as_deref().map(Reading::latest_sample),
            source,
            ctx.sender(),
        );
        state.error = None;
        state.sampling.completed(
            pending.slot_at,
            pending.processes,
            watch.condition.process_scope(),
            now,
        );
        let matched = state.observe_watch(&mut reading, pending.slot_at);
        state.reading = Some(Box::new(reading));
        if let Some(matched) = matched {
            if !state.collecting() {
                state.sampling.pause();
            }
            if let Some(session) = self.history_log_session(source.pane, source.generation) {
                matched.record(session, source.generation);
            }
        }
    }

    pub(in crate::app::health) fn background_watch_rows(
        &self,
        ctx: &ViewContext<Self>,
    ) -> Vec<KeyedView> {
        self.health
            .recent
            .entries
            .iter()
            .filter_map(|(membership, state)| {
                let watch = state.background.as_ref()?;
                let from = self.tabs.active_id()?;
                let (source, _, link) = self.watch_session(membership, watch.preferred)?;
                let (host, user, port, _) = link.verified_endpoint();
                let endpoint = triage::display_output(&diagnostics::ssh_endpoint(user, host, port));
                let label = watch.condition.label(state.reading.as_deref())?;
                let pane = source.pane;
                let visit = watch.visit.clone();
                let focus = visit.clone();
                let cancel = format!("Cancel health watch for pane {pane}");
                let status = if state.error.is_some() {
                    " · Retrying"
                } else {
                    ""
                };
                let summary = format!("Pane {pane} · {label}{status}");
                Some(KeyedView::new(
                    format!("background-watch-{}", membership.borrow().id),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            Button::new()
                                .automation_name(format!("Go to {endpoint} · {summary}"))
                                .style(ButtonStyle::Subtle)
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                                .padding(Thickness::xy(6.0, 0.0))
                                .on_click(ctx.callback(move |_| {
                                    Message::Health(Action::FocusBackgroundWatch(
                                        from,
                                        focus.clone(),
                                    ))
                                }))
                                .content(detail(&endpoint, &summary)),
                            title_tools::button(&cancel)
                                .grid_column(1)
                                .width(30.)
                                .height(28.)
                                .on_click(ctx.callback(move |_| {
                                    Message::Health(Action::CancelBackgroundWatch(visit.clone()))
                                }))
                                .content(
                                    FontIcon::new()
                                        .glyph("\u{e711}")
                                        .tooltip_with(title_tools::below(&cancel)),
                                ),
                        )),
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_focus_and_cancel_cannot_target_a_new_visit_to_the_same_watch() {
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let (login, membership) = watch::channel(Arc::new(SshTransport {
            id: 1,
            pane_ids: [1].into(),
        }));
        let source = Connection {
            pane: 1,
            generation: 3,
        };
        panel.select_live(source, "a@host".into(), 1);
        panel.recent.observe(membership);
        for edit in [
            spike::Edit::Open,
            spike::Edit::AcrossTabs(true),
            spike::Edit::Arm,
        ] {
            panel.spike.edit(edit);
        }
        panel.change_transport(None, None, None);
        let visit = |panel: &Panel| {
            panel.recent.entries[0]
                .1
                .background
                .as_ref()
                .unwrap()
                .visit
                .clone()
        };
        let old = visit(&panel);
        panel.select_live(source, "a@host".into(), 1);
        panel.recent.observe(login.subscribe());
        panel.change_transport(None, None, None);
        assert_eq!(panel.recent.watch_index(&old), None);
        panel.recent.cancel_watch(&old);
        let current = visit(&panel);
        assert_eq!(panel.recent.watch_index(&current), Some(0));
        panel.recent.cancel_watch(&current);
        assert_eq!(panel.recent.watch_index(&current), None);
        assert!(panel.recent.entries[0].1.background.is_none());
    }
}
