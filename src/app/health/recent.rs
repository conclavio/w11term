//! A short detour to PowerShell or another host must not erase a graph.
//! Only an explicitly armed cross-tab watch can probe an inactive connection.
use super::*;
mod background;
use std::collections::VecDeque;
use std::mem;
use tokio::sync::watch;
use w11term::ssh::SshTransport;

type Membership = watch::Receiver<Arc<SshTransport>>;
const MAX_INACTIVE: usize = 3;

#[derive(Default)]
pub(super) struct Connections {
    // A watch observes shell membership without keeping the SSH link open.
    active: Option<Membership>,
    entries: VecDeque<(Membership, Measurements)>,
}

#[derive(Default)]
struct Measurements {
    history: resource_history::History,
    sampling: live_sampling::Schedule,
    reading: Option<Box<Reading>>,
    paused_list: Option<Box<process_list::Browser>>,
    spike: Option<spike::Trigger>,
    background: Option<background::Watch>,
    network: Option<network::InterfaceId>,
    disk: Option<disk::Device>,
    lists: inventory::Preferences,
    processes: process_list::Preferences,
    error: Option<String>,
}

impl Connections {
    pub(super) fn observe(&mut self, membership: Membership) {
        self.active = Some(membership);
    }

    pub(super) fn prune(&mut self) {
        let now = Instant::now();
        self.entries.retain_mut(|(watch, state)| {
            if !connected(watch) {
                return false;
            }
            // Keep a frozen reading only alongside its paused list or spike.
            if state.paused_list.is_none()
                && state.spike.is_none()
                && !state.collecting()
                && !state.history.fresh_at(now)
            {
                state.reading = None;
            }
            true
        });
    }

    pub(super) fn holds_review(&self, transport: u64, review: &Arc<ReviewedProcesses>) -> bool {
        self.entries.iter().any(|(watch, state)| {
            connected(watch)
                && watch.borrow().id == transport
                && state
                    .paused_list
                    .as_ref()
                    .is_some_and(|list| list.owns_review(review))
        })
    }

    fn take(&mut self, transport: Option<u64>) -> Measurements {
        self.prune();
        let index = self
            .entries
            .iter()
            .position(|(watch, _)| Some(watch.borrow().id) == transport);
        index
            .and_then(|index| self.entries.remove(index))
            .map(|(_, state)| state)
            .unwrap_or_default()
    }
}

fn connected(watch: &Membership) -> bool {
    watch.has_changed().is_ok() && !watch.borrow().pane_ids.is_empty()
}

impl TerminalApp {
    // Do not leave an empty "Select a connected Linux SSH pane" drawer over
    // the review. The normal tab reconciliation still parks its paused list.
    pub(in crate::app) fn process_review_covers_health(&self) -> bool {
        self.health.processes.is_some()
            && self.health.saved.is_none()
            && self.health.inventory.is_none()
            && matches!(self.tabs.active().map(|tab| &tab.page),
                Some(Page::OpenRouter(page)) if page.has_process_key())
    }
}

impl Panel {
    pub(super) fn change_transport(
        &mut self,
        transport: Option<u64>,
        connection: Option<Connection>,
        endpoint: Option<String>,
    ) {
        // Remove the destination before evicting anything, so switching to
        // the oldest of four connected hosts still restores its history.
        let mut saved = self.recent.take(transport);
        if !self.spike.across_tabs() {
            self.finish_capture();
        }
        if let Some(watch) = self.recent.active.take()
            && connected(&watch)
            && Some(watch.borrow().id) == self.transport
        {
            let paused_list = match self.suspended_view.take() {
                Some(SharedView::PausedList(list)) => Some(list),
                _ => self.take_paused_list(),
            };
            // The list and its parent spike can both refer to the same
            // observation. Let the list see why it is paused before parking it.
            let mut previous_watch = mem::take(&mut self.spike);
            let condition = if self.sampling.paused() || paused_list.is_some() {
                None
            } else if previous_watch.across_tabs() {
                Some(background::Condition::Spike(mem::take(&mut previous_watch)))
            } else {
                self.processes
                    .as_mut()
                    .filter(|list| list.watching_across_tabs())
                    .map(|list| background::Condition::Processes(list.detach_list()))
            };
            let background = condition.map(|condition| {
                background::Watch::new(self.connection, self.pending.take(), condition)
            });
            let previous = Measurements {
                background,
                spike: match previous_watch {
                    spike::Watch::Held(hit) if self.sampling.paused() => Some(hit),
                    _ => None,
                },
                paused_list,
                history: mem::take(&mut self.history),
                sampling: mem::take(&mut self.sampling),
                reading: self
                    .suspended_reading
                    .take()
                    .or_else(|| self.reading.take().map(Box::new)),
                network: self.network_history.take(),
                disk: self.disk_history.take(),
                lists: mem::take(&mut self.inventory_preferences),
                processes: mem::take(&mut self.process_preferences),
                error: self.error.take(),
            };
            self.recent.entries.push_front((watch, previous));
            self.recent.evict_excess();
        } else {
            self.spike = spike::Watch::Off;
        }
        self.transport = transport;
        self.suspended_reading = None;
        self.suspended_view = None;
        self.pending = None;
        let paused_list = saved.paused_list.take().filter(|_| {
            self.processes.is_some() && self.inventory.is_none() && connection.is_some()
        });
        let spike = saved.spike.filter(|_| {
            (self.section() == Some(Section::Overview) || paused_list.is_some())
                && connection.is_some()
                && saved.reading.is_some()
        });
        let held = paused_list.is_some() || spike.is_some();
        if !held && !saved.collecting() && !saved.history.fresh_at(Instant::now()) {
            saved.reading = None;
        }
        self.network_history = saved.network;
        self.disk_history = saved.disk;
        if let Some(trigger) = spike
            && let Some(reading) = &saved.reading
        {
            self.show_spike_history(trigger, reading);
        }
        self.reading = saved.reading.map(|reading| *reading);
        self.history = saved.history;
        self.sampling = saved.sampling;
        let mut restore_list = paused_list;
        if let Some(hit) = spike {
            self.spike = spike::Watch::Held(hit);
        } else if connection.is_some()
            && let Some(parked) = saved.background
            && self.section() == Some(parked.condition.section())
        {
            match parked.condition {
                background::Condition::Spike(spike) => self.spike = spike,
                background::Condition::Processes(list) => restore_list = Some(list),
            }
            self.pending = parked.pending;
        }
        if let spike::Watch::Collecting(trigger) = self.spike
            && let Some(reading) = self.reading.take()
        {
            self.show_spike_history(trigger, &reading);
            self.reading = Some(reading);
        }
        if !held {
            self.sampling.resume();
        }
        self.inventory_preferences = saved.lists;
        self.process_preferences = saved.processes;
        self.error = saved.error;
        // Force a new process browser even on a quick return with a reading.
        // select_health_connection rebinds mount actions to this pane as well.
        self.connection = None;
        self.reset_pane(connection, endpoint);
        if let Some(list) = restore_list {
            self.processes = Some(*list);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Login = watch::Sender<Arc<SshTransport>>;

    fn login(id: u64) -> Login {
        watch::channel(Arc::new(SshTransport {
            id,
            pane_ids: [id, id + 100].into(),
        }))
        .0
    }

    fn focus(panel: &mut Panel, login: &Login, pane: u64) {
        let id = login.borrow().id;
        panel.select_live(
            Connection {
                pane,
                generation: 1,
            },
            "same@host:22".into(),
            id,
        );
        panel.recent.observe(login.subscribe());
    }

    #[test]
    fn process_watch_scope_ticket_and_visit_follow_only_the_same_login() {
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let first = login(1);
        let other = login(2);
        focus(&mut panel, &first, 1);
        panel.open_processes(None);
        for (query, scope) in [
            ("worker", ProcessScope::Basic),
            ("read:>=1MiB/s", ProcessScope::Storage),
        ] {
            let list = panel.processes.as_mut().unwrap();
            let old = list.visit.clone();
            list.filter(query.into());
            list.set_across_tabs(true);
            list.watch_match(query, true);
            // A connected sibling can take focus before the first reading.
            focus(&mut panel, &first, 101);
            assert!(panel.processes.as_ref().unwrap().watching_across_tabs());
            let ticket = Arc::new(());
            let (cancel, _receiver) = oneshot::channel();
            panel.pending = Some(Pending {
                source: panel.connection.unwrap(),
                ticket: ticket.clone(),
                _cancel: cancel,
                processes: scope,
                slot_at: Instant::now(),
                started_at: chrono::Local::now().fixed_offset(),
            });
            panel.suspend_live();
            let parked = panel.recent.entries[0].1.background.as_ref().unwrap();
            assert!(parked.condition.process_scope() == scope);
            assert!(panel.pending.is_none());
            focus(&mut panel, &other, 2);
            assert!(!panel.processes.as_ref().unwrap().watching_across_tabs());
            panel.recent.keep_watches_for(Some(Section::Processes));
            focus(&mut panel, &first, 101);
            assert!(Arc::ptr_eq(&panel.pending.take().unwrap().ticket, &ticket));
            assert!(panel.process_browser(&old).is_none());
            assert!(panel.processes.as_ref().unwrap().watching_across_tabs());
        }
        focus(&mut panel, &other, 2);
        drop(first);
        panel.recent.prune();
        assert!(panel.recent.entries.is_empty());
    }

    #[test]
    fn attention_detour_keeps_the_oldest_frozen_match_before_ordinary_readings() {
        let mut recent = Connections::default();
        let logins: Vec<_> = (1..=4).map(login).collect();
        for login in &logins {
            recent
                .entries
                .push_front((login.subscribe(), Measurements::default()));
        }
        recent.entries.back_mut().unwrap().1.paused_list = Some(Box::default());
        recent.evict_excess();
        assert_eq!(recent.entries.len(), MAX_INACTIVE);
        assert!(recent.take(Some(1)).paused_list.is_some());
    }

    #[test]
    fn default_process_watches_stop_on_switch_and_explicit_ones_stop_on_leaving_processes() {
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let first = login(1);
        let other = login(2);
        for across in [false, true] {
            focus(&mut panel, &first, 1);
            panel.open_processes(None);
            let list = panel.processes.as_mut().unwrap();
            list.filter("worker".into());
            list.set_across_tabs(across);
            list.watch_match("worker", true);
            focus(&mut panel, &other, 2);
            assert_eq!(panel.recent.entries[0].1.background.is_some(), across);
            panel.recent.keep_watches_for(Some(Section::Overview));
            assert!(panel.recent.entries[0].1.background.is_none());
        }
    }

    #[test]
    fn only_explicit_watches_keep_the_probe_across_different_transports() {
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let first = login(1);
        let other = login(2);
        focus(&mut panel, &first, 1);
        for across in [false, true] {
            for edit in [
                spike::Edit::Open,
                spike::Edit::AcrossTabs(across),
                spike::Edit::Arm,
            ] {
                panel.spike.edit(edit);
            }
            let ticket = Arc::new(());
            let (cancel, mut receiver) = oneshot::channel();
            panel.pending = Some(Pending {
                source: panel.connection.unwrap(),
                ticket: ticket.clone(),
                _cancel: cancel,
                processes: ProcessScope::None,
                slot_at: Instant::now(),
                started_at: chrono::Local::now().fixed_offset(),
            });
            focus(&mut panel, &other, 2);
            assert!(panel.pending.is_none() && matches!(panel.spike, spike::Watch::Off));
            assert_eq!(panel.recent.entries[0].1.background.is_some(), across);
            focus(&mut panel, &first, 101);
            assert_eq!(panel.spike.across_tabs(), across);
            assert_eq!(
                panel
                    .pending
                    .as_ref()
                    .is_some_and(|probe| Arc::ptr_eq(&probe.ticket, &ticket)),
                across
            );
            assert_eq!(
                receiver.try_recv() == Err(oneshot::error::TryRecvError::Empty),
                across
            );
        }
        panel.suspend_live();
        assert!(panel.transport.is_none());
        assert!(
            panel.recent.entries[0]
                .1
                .background
                .as_ref()
                .unwrap()
                .pending
                .is_some()
        );
        panel.recent.keep_watches_for(None);
        focus(&mut panel, &first, 1);
        assert!(matches!(panel.spike, spike::Watch::Off) && panel.pending.is_none());
    }

    #[test]
    fn background_watches_survive_ordinary_eviction_but_never_follow_a_reconnect() {
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let logins: Vec<_> = (1..=6).map(login).collect();
        for (i, login) in logins.iter().enumerate() {
            focus(&mut panel, login, i as u64 + 1);
            if i < MAX_INACTIVE {
                assert!(panel.recent.has_watch_slot());
                for edit in [
                    spike::Edit::Open,
                    spike::Edit::AcrossTabs(true),
                    spike::Edit::Arm,
                ] {
                    panel.spike.edit(edit);
                }
            } else {
                assert!(!panel.recent.has_watch_slot());
            }
        }
        assert_eq!(panel.recent.entries.len(), MAX_INACTIVE);
        logins[1].send_modify(|s| Arc::make_mut(s).pane_ids.clear());
        panel.recent.prune();
        assert!(panel.recent.has_watch_slot());
        let new_login = login(7);
        focus(&mut panel, &new_login, 2);
        assert!(matches!(panel.spike, spike::Watch::Off));
        focus(&mut panel, &logins[0], 1);
        assert!(panel.spike.across_tabs());
    }

    #[test]
    fn a_local_detour_preserves_only_the_original_login_schedule() {
        let mut panel = Panel::default();
        let first = login(1);
        let second = login(2);
        focus(&mut panel, &first, 1);
        let now = Instant::now();
        panel
            .sampling
            .completed(now, ProcessScope::None, ProcessScope::None, now);
        panel.change_transport(None, None, None);
        assert!(panel.connection.is_none() && !panel.sampling.is_waiting(now));
        focus(&mut panel, &second, 2);
        assert!(!panel.sampling.is_waiting(now));
        panel.suspend_live();
        focus(&mut panel, &first, 101);
        assert!(panel.sampling.is_waiting(now));
        panel.select(None, None);
        focus(&mut panel, &first, 101);
        assert!(!panel.sampling.is_waiting(now));
    }

    #[test]
    fn failure_and_retry_deadline_stay_together_until_the_next_probe() {
        let mut panel = Panel::default();
        let first = login(1);
        let other = login(2);
        let now = Instant::now();
        focus(&mut panel, &first, 1);
        panel.sample_failed("Host declined the probe".into(), now);
        panel.suspend_live();
        assert!(panel.sample_error().is_none());
        focus(&mut panel, &first, 101);
        assert_eq!(panel.sample_error(), Some("Host declined the probe"));
        assert!(panel.sampling.is_waiting(now));
        panel.suspend_live();
        focus(&mut panel, &other, 2);
        assert!(panel.sample_error().is_none() && !panel.sampling.is_waiting(now));
        focus(&mut panel, &first, 1);
        assert_eq!(panel.sample_error(), Some("Host declined the probe"));
        assert!(panel.sampling.is_waiting(now));
        assert!(!panel.sampling.is_waiting(now + Duration::from_secs(15)));
    }

    #[test]
    fn forgets_closed_logins_and_limits_inactive_hosts_by_recency() {
        let mut panel = Panel::default();
        let logins: Vec<_> = (1..=5).map(login).collect();
        for (i, login) in logins.iter().enumerate() {
            focus(&mut panel, login, i as u64 + 1);
        }
        let ids = |panel: &Panel| {
            panel
                .recent
                .entries
                .iter()
                .map(|(watch, _)| watch.borrow().id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&panel), [4, 3, 2]);
        focus(&mut panel, &logins[1], 102);
        assert_eq!(ids(&panel), [5, 4, 3]);
        logins[3].send_modify(|state| Arc::make_mut(state).pane_ids.clear());
        panel.recent.prune();
        assert_eq!(ids(&panel), [5, 3]);
        drop(logins);
        panel.recent.prune();
        assert!(ids(&panel).is_empty());
    }
}
