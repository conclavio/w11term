//! One-shot trigger on the filtered rows of an incoming Health sample.
use super::*;

#[derive(Default)]
pub(super) enum Watch {
    #[default]
    Off,
    Waiting,
    WaitingEarlier,
    Held(usize),
    HeldEarlier(usize),
}

impl Watch {
    pub(super) fn clear_earlier(&mut self) {
        if matches!(self, Self::WaitingEarlier | Self::HeldEarlier(_)) {
            *self = Self::Off;
        }
    }

    fn held(&self) -> bool {
        matches!(self, Self::Held(_) | Self::HeldEarlier(_))
    }

    pub(super) fn note(&self) -> Option<String> {
        Some(match self {
            Self::Off => return None,
            Self::Waiting => "Waiting for a process match…".into(),
            Self::WaitingEarlier => "Waiting for a process to leave the list…".into(),
            Self::HeldEarlier(1) => "Paused on 1 earlier process".into(),
            Self::HeldEarlier(n) => format!("Paused on {n} earlier processes"),
            Self::Held(1) => "Paused on 1 matching process".into(),
            Self::Held(n) => format!("Paused on {n} matching processes"),
        })
    }
}

impl Panel {
    pub(in crate::app::health) fn take_paused_list(&mut self) -> Option<Box<Browser>> {
        let list = self.processes.as_mut()?;
        if !self.sampling.paused()
            || self.inventory.is_some()
            || self.saved.is_some()
            || !(list.watch.held()
                || matches!(self.spike, spike::Watch::Held(_))
                || list.review.upgrade().is_some())
            || list.inspection.is_some()
            || !list.inspection_path.is_empty()
            || list.triage_return.is_some()
        {
            return None;
        }
        Some(list.detach_list())
    }
}

impl Browser {
    // The filter, pin and previous readings belong to this SSH transport.
    // Inspector navigation and callbacks belong to the old pane.
    pub(in crate::app::health) fn detach_list(&mut self) -> Box<Self> {
        let mut list = Box::new(std::mem::take(self));
        list.visit = Arc::new(());
        list.revision = Arc::new(());
        list.inspection_forward.clear();
        list.copy_note = None;
        list
    }

    pub(in crate::app::health) fn watching_across_tabs(&self) -> bool {
        self.across_tabs
            && matches!(self.watch, Watch::Waiting | Watch::WaitingEarlier)
            && self.inspection.is_none()
            && self.inspection_path.is_empty()
            && self.triage_return.is_none()
    }

    pub(in crate::app::health) fn watch_note(&self) -> Option<String> {
        self.watch.note()
    }

    fn has_filter(&self) -> bool {
        self.can_watch()
            || (self.metrics.identities && self.memory.departed.watch_query().is_some())
    }

    pub(in crate::app::health) fn set_across_tabs(&mut self, enabled: bool) {
        if !enabled || self.has_filter() {
            self.across_tabs = enabled;
        }
    }

    pub(super) fn background_option(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        if !self.has_filter() {
            return None;
        }
        let visit = self.visit.clone();
        let available = app.health.recent.has_watch_slot();
        Some(
            CheckBox::new()
                .automation_name("Keep watching across tabs")
                .is_enabled(available)
                .is_checked(self.across_tabs)
                .on_is_checked_changed(
                    ctx.callback(move |enabled| {
                        message(Action::AcrossTabs(visit.clone(), enabled))
                    }),
                )
                .content(if available {
                    "Keep watching across tabs"
                } else {
                    "Three background watches active"
                }),
        )
    }
    pub(super) fn can_watch(&self) -> bool {
        let query = self.query.trim();
        !matches!(self.watch, Watch::WaitingEarlier)
            && !query.is_empty()
            && ProcessFilter::parse(query).is_ok()
    }

    pub(in crate::app::health) fn watch_match(&mut self, query: &str, enabled: bool) {
        if self.query == query && self.can_watch() {
            self.watch = if enabled { Watch::Waiting } else { Watch::Off };
        }
    }

    pub(in crate::app::health) fn watch_earlier(&mut self, query: &str, enabled: bool) {
        if self.metrics.identities
            && self.memory.departed.watch_query() == Some(query)
            && matches!(self.watch, Watch::Off | Watch::WaitingEarlier)
        {
            self.watch = if enabled {
                Watch::WaitingEarlier
            } else {
                Watch::Off
            };
        }
    }

    pub(super) fn earlier_button(&self, ctx: &ViewContext<TerminalApp>) -> Option<View> {
        let query = self.memory.departed.watch_query()?.to_owned();
        let (label, glyph, tip, enable) = match self.watch {
            Watch::Off => (
                "Pause on next earlier process match",
                "\u{e769}",
                "Pause when a new sample shows a matching earlier process absent or replaced",
                true,
            ),
            Watch::WaitingEarlier => (
                "Cancel earlier process watch",
                "\u{e711}",
                "Cancel waiting and keep sampling",
                false,
            ),
            _ => return None,
        };
        let visit = self.visit.clone();
        Some(
            title_tools::button(label)
                .grid_column(1)
                .width(32.)
                .height(32.)
                .on_click(ctx.callback(move |_| {
                    message(Action::WatchEarlier(visit.clone(), query.clone(), enable))
                }))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(tip)),
                ),
        )
    }

    pub(in crate::app::health) fn clear_watch(&mut self) {
        self.watch = Watch::Off;
        self.across_tabs = false;
    }

    pub(super) fn cancel_wait(&mut self) {
        if matches!(self.watch, Watch::Waiting | Watch::WaitingEarlier) {
            self.clear_watch();
        }
    }

    pub(in crate::app::health) fn release_match(&mut self) {
        if self.watch.held() {
            self.clear_watch();
        }
    }

    // Called only after accepting a sample, never on a sort or filter edit.
    // A partial scan can establish a match. Missing metrics cannot.
    pub(in crate::app::health) fn hold_match(&mut self) -> Option<usize> {
        if self.status.is_some() || self.inspection.is_some() {
            return None;
        }
        if matches!(self.watch, Watch::WaitingEarlier) {
            let count = self.memory.departed.hold_matches()?;
            self.watch = Watch::HeldEarlier(count);
            return Some(count);
        }
        if !matches!(self.watch, Watch::Waiting) || self.matches.is_empty() {
            return None;
        }
        self.page = 0;
        self.watch = Watch::Held(self.matches.len());
        Some(self.matches.len())
    }

    pub(super) fn watch_button(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let waiting = matches!(self.watch, Watch::Waiting);
        let (name, glyph, tip) = if waiting {
            (
                "Cancel process match watch",
                "\u{e711}",
                "Cancel waiting and keep sampling",
            )
        } else {
            (
                "Pause on next process match",
                "\u{e769}",
                "Pause on next process match · Editing the filter or leaving the list cancels",
            )
        };
        let visit = self.visit.clone();
        let query = self.query.clone();
        title_tools::button(name)
            .grid_column(1)
            .width(32.0)
            .height(28.0)
            .on_click(ctx.callback(move |_| {
                message(Action::WatchMatch(visit.clone(), query.clone(), !waiting))
            }))
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(tip)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::row;
    use super::*;

    #[test]
    fn held_list_follows_only_its_transport_and_retires_old_controls() {
        use tokio::sync::watch;
        use w11term::ssh::SshTransport;
        let (login, membership) = watch::channel(Arc::new(SshTransport {
            id: 10,
            pane_ids: [1, 2].into(),
        }));
        let mut panel = Panel::default();
        let first = Connection {
            pane: 1,
            generation: 1,
        };
        let sibling = Connection {
            pane: 2,
            generation: 1,
        };
        panel.select_live(first, "same@host:22".into(), 10);
        panel.recent.observe(membership.clone());
        let mut list = Browser {
            rows: [row(42, "worker", 10, None)].into(),
            ..Browser::default()
        };
        list.filter("42".into());
        list.watch_match("42", true);
        assert_eq!(list.hold_match(), Some(1));
        let visit = list.visit.clone();
        panel.processes = Some(list);
        panel.set_sampling_paused(true);
        panel.suspend_live();
        panel.select_live(sibling, "same@host:22".into(), 10);
        let restored = panel.processes.as_ref().unwrap();
        assert!(matches!(restored.watch, Watch::Held(1)));
        assert!(!Arc::ptr_eq(&visit, &restored.visit));
        panel.suspend_live();
        panel.select_live(first, "same@host:22".into(), 11);
        assert!(!panel.sampling.paused());
        assert!(panel.processes.as_ref().unwrap().query.is_empty());
        panel.select_live(first, "same@host:22".into(), 10);
        assert!(panel.sampling.paused());
        let restored = panel.processes.as_ref().unwrap();
        assert_eq!(restored.query, "42");
        assert_eq!(restored.rows[0].name, "worker");
        panel.recent.observe(membership);
        panel.change_transport(None, None, None);
        drop(login);
        panel.select_live(first, "same@host:22".into(), 10);
        assert!(!panel.sampling.paused());
        assert!(panel.processes.as_ref().unwrap().query.is_empty());
    }

    #[test]
    fn a_spike_table_keeps_its_filter_and_order_only_on_the_same_login() {
        use tokio::sync::watch;
        use w11term::ssh::SshTransport;
        let (login, membership) = watch::channel(Arc::new(SshTransport {
            id: 31,
            pane_ids: [1, 3].into(),
        }));
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let source = Connection {
            pane: 1,
            generation: 1,
        };
        panel.select_live(source, "same@host:22".into(), 31);
        panel.recent.observe(membership);
        let mut list = Browser {
            rows: [row(42, "worker", 10, None)].into(),
            ..Browser::default()
        };
        list.filter("pid:42".into());
        list.order(Order::Memory);
        let visit = list.visit.clone();
        panel.processes = Some(list);
        panel.spike = spike::Watch::Held(spike::Trigger {
            hit: spike::Hit::Ram {
                percent: 90,
                limit: 85,
            },
            rule: w11term::ssh::health::spike::Rule {
                metric: spike::Metric::Ram,
                limit: w11term::ssh::health::spike::Limit::BasisPoints(8500),
            },
            options: spike::WatchOptions::default(),
        });
        panel.set_sampling_paused(true);
        panel.select_live(
            Connection {
                pane: 2,
                generation: 1,
            },
            "same@host:22".into(),
            32,
        );
        assert!(!panel.sampling.paused());
        assert!(panel.processes.as_ref().unwrap().query.is_empty());
        panel.select_live(
            Connection {
                pane: 3,
                generation: 1,
            },
            "same@host:22".into(),
            31,
        );
        let list = panel.processes.as_ref().unwrap();
        assert!(panel.sampling.paused());
        assert_eq!(list.query, "pid:42");
        assert!(list.order == Order::Memory);
        assert_eq!(list.rows[0].name, "worker");
        assert!(!Arc::ptr_eq(&visit, &list.visit));
        drop(login);
    }

    #[test]
    fn manual_pause_and_pending_watches_do_not_retain_process_lists() {
        let mut list = Browser::default();
        list.filter("worker".into());
        list.watch_match("worker", true);
        let mut panel = Panel {
            processes: Some(list),
            ..Panel::default()
        };
        assert!(panel.take_paused_list().is_none());
        panel.set_sampling_paused(true);
        panel.processes.as_mut().unwrap().clear_watch();
        assert!(panel.take_paused_list().is_none());
    }

    #[test]
    fn watch_waits_for_known_metrics_then_stops_once_without_counting_tree_context() {
        let mut list = Browser::default();
        list.set_tree(true);
        list.filter("cpu:>=25%".into());
        list.watch_match("cpu:>=25%", true);
        list.release_match();
        list.rows = [row(1, "init", 0, Some(249)), row(2, "worker", 0, None)].into();
        list.update_matches();
        assert_eq!(list.hold_match(), None);
        list.replace(None);
        assert_eq!(list.hold_match(), None);
        list.status = None;
        list.partial = true;
        let mut worker = row(2, "worker", 0, Some(250));
        worker.parent_pid = Some(1);
        list.rows = [row(1, "init", 0, None), worker].into();
        list.update_matches();
        assert_eq!(list.visible_count(), 2);
        assert_eq!(list.hold_match(), Some(1));
        assert_eq!(list.hold_match(), None);
        assert!(matches!(list.watch, Watch::Held(1)));
        list.release_match();
        assert!(list.watch.note().is_none());
    }

    #[test]
    fn watches_exclude_invalid_filters_and_do_not_survive_edits_or_cancellation() {
        let mut list = Browser {
            rows: (1..=35).map(|pid| row(pid, "worker", 0, None)).collect(),
            ..Browser::default()
        };
        for query in ["", " ", "age:later"] {
            list.filter(query.into());
            list.watch_match(query, true);
            assert!(list.watch.note().is_none());
        }
        list.filter("work".into());
        list.watch_match("work", true);
        list.filter("worker".into());
        list.watch_match("work", true);
        assert_eq!(list.hold_match(), None);
        list.watch_match("worker", true);
        list.cancel_wait();
        assert_eq!(list.hold_match(), None);
        list.watch_match("worker", true);
        list.watch_match("worker", false);
        assert_eq!(list.hold_match(), None);
        list.watch_match("worker", true);
        list.order(Order::Pid);
        list.page(1);
        assert!(matches!(list.watch, Watch::Waiting));
        assert_eq!(list.hold_match(), Some(35));
        assert_eq!(list.page, 0);
        assert!(matches!(list.watch, Watch::Held(35)));
    }
}
