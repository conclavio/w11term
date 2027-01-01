//! Per-window terminal navigation. Unlike the MRU list, repeated visits are
//! meaningful here and moving through the trail must preserve the way forward.
use super::{TabId, Tabs};
use std::collections::VecDeque;

const MAX_VISITS: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Stop {
    id: TabId,
    session: u64,
}

/// A particular Back or Forward step offered by this window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaneHistoryTarget {
    window: u64,
    revision: u64,
    forward: bool,
    index: usize,
    stop: Stop,
}

impl PaneHistoryTarget {
    pub fn id(self) -> TabId {
        self.stop.id
    }
}

#[derive(Default)]
pub(super) struct PaneHistory {
    stops: VecDeque<Stop>,
    cursor: usize,
    revision: u64,
}

impl PaneHistory {
    pub(super) fn record(&mut self, id: TabId, session: u64) {
        let stop = Stop { id, session };
        // Activation also records focus after following a history target.
        if self.stops.get(self.cursor) == Some(&stop) {
            return;
        }
        self.stops.truncate(self.cursor + 1);
        if self.stops.len() == MAX_VISITS {
            self.stops.pop_front();
        }
        self.stops.push_back(stop);
        self.cursor = self.stops.len() - 1;
        self.revision += 1;
    }
}

impl<T> Tabs<T> {
    /// Utility pages and transient previews do not own a terminal navigation
    /// trail. A moved pane is eligible only while it belongs to this window.
    pub fn pane_history(
        &self,
        forward: bool,
        pane: impl Fn(&T) -> Option<u64>,
    ) -> Option<PaneHistoryTarget> {
        let history = &self.pane_history;
        let current = *history.stops.get(history.cursor)?;
        if self.active_id() != Some(current.id)
            || pane(self.get(current.id)?) != Some(current.session)
        {
            return None;
        }
        let mut index = history.cursor;
        loop {
            index = index.checked_add_signed(if forward { 1 } else { -1 })?;
            let stop = *history.stops.get(index)?;
            // Removing a split can turn A, B, A into consecutive visits to A.
            if stop == current {
                continue;
            }
            let Some(entry) = self.entries.iter().find(|entry| entry.id == stop.id) else {
                continue;
            };
            if entry
                .visit
                .is_some_and(|visit| visit.window == self.window && visit.session == stop.session)
                && pane(&entry.value) == Some(stop.session)
            {
                return Some(PaneHistoryTarget {
                    window: self.window,
                    revision: history.revision,
                    forward,
                    index,
                    stop,
                });
            }
        }
    }

    /// Recheck the exact offer before committing. A queued command must never
    /// silently jump to a different pane when the offered one closes.
    pub fn follow_pane_history(
        &mut self,
        target: PaneHistoryTarget,
        pane: impl Fn(&T) -> Option<u64>,
    ) -> bool {
        if self.pane_history(target.forward, pane) != Some(target) || !self.select(target.id()) {
            return false;
        }
        self.pane_history.cursor = target.index;
        self.pane_history.revision += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane_layout::Axis;

    fn pane(value: &Option<u64>) -> Option<u64> {
        *value
    }

    fn focus(tabs: &mut Tabs<Option<u64>>, id: TabId) {
        assert!(tabs.select(id));
        tabs.record_pane_focus(pane);
    }

    fn follow(tabs: &mut Tabs<Option<u64>>, forward: bool, expected: TabId) {
        let target = tabs.pane_history(forward, pane).unwrap();
        assert_eq!(target.id(), expected);
        assert!(tabs.follow_pane_history(target, pane));
        assert_eq!(tabs.active_id(), Some(expected));
        tabs.record_pane_focus(pane);
    }

    #[test]
    fn retracing_a_zoomed_split_updates_recency_without_losing_forward_visits() {
        let mut tabs = Tabs::default();
        let a = tabs.insert(Some(1));
        tabs.record_pane_focus(pane);
        let b = tabs.split(a, Some(2), Axis::Columns).unwrap();
        tabs.record_pane_focus(pane);
        assert!(tabs.toggle_zoom());
        let c = tabs.insert(Some(3));
        tabs.record_pane_focus(pane);
        let offered = tabs.pane_history(false, pane).unwrap();
        follow(&mut tabs, false, b);
        assert_eq!(tabs.previous_pane(pane), Some(c));
        follow(&mut tabs, false, a);
        assert!(tabs.zoomed() && tabs.visible(a));
        assert_eq!(tabs.last_used_split(pane), Some(b));
        assert_eq!(tabs.pane_history(false, pane), None);
        follow(&mut tabs, true, b);
        follow(&mut tabs, true, c);
        // The same pair is offered again, but the original action has expired.
        assert!(!tabs.follow_pane_history(offered, pane));
        assert_eq!(tabs.active_id(), Some(c));
        follow(&mut tabs, false, b);
        focus(&mut tabs, a);
        assert_eq!(tabs.pane_history(true, pane), None);
        // Repeated visits to A remain distinct when B separates them.
        follow(&mut tabs, false, b);
        follow(&mut tabs, false, a);
    }

    #[test]
    fn skips_closed_and_replaced_sessions_and_collapses_adjacent_stops_both_ways() {
        let mut tabs = Tabs::default();
        let [a, b, c, d, e] = [1, 2, 3, 4, 5].map(|id| tabs.insert(Some(id)));
        for id in [a, b, c, b, d, e] {
            focus(&mut tabs, id);
        }
        let stale = tabs.pane_history(false, pane).unwrap();
        *tabs.get_mut(d).unwrap() = Some(40);
        tabs.remove(c);
        assert!(!tabs.follow_pane_history(stale, pane));
        assert_eq!(tabs.active_id(), Some(e));
        follow(&mut tabs, false, b);
        follow(&mut tabs, false, a);
        follow(&mut tabs, true, b);
        follow(&mut tabs, true, e);
    }

    #[test]
    fn utility_pages_and_unclaimed_transfers_preserve_the_window_trail() {
        let mut tabs = Tabs::default();
        let [a, b, c] = [1, 2, 3].map(|id| tabs.insert(Some(id)));
        for id in [a, b, c] {
            focus(&mut tabs, id);
        }
        follow(&mut tabs, false, b);
        let offered = tabs.pane_history(true, pane).unwrap();
        tabs.insert(None);
        tabs.record_pane_focus(pane);
        assert_eq!(tabs.pane_history(false, pane), None);
        assert!(!tabs.follow_pane_history(offered, pane));
        focus(&mut tabs, b);
        let moved = tabs.take_group(tabs.group_id(c).unwrap()).unwrap();
        assert_eq!(moved.pane_history(false, pane), None);
        assert_eq!(tabs.pane_history(true, pane), None);
        tabs.restore_group(moved, 2, false);
        follow(&mut tabs, true, c);
    }

    #[test]
    fn bounded_history_counts_visits_instead_of_activation_calls() {
        let mut tabs = Tabs::default();
        let ids = [1, 2, 3].map(|id| tabs.insert(Some(id)));
        for i in 0..MAX_VISITS + 10 {
            focus(&mut tabs, ids[i % 3]);
            tabs.record_pane_focus(pane);
        }
        assert_eq!(tabs.pane_history.stops.len(), MAX_VISITS);
        for i in (10..MAX_VISITS + 9).rev() {
            follow(&mut tabs, false, ids[i % 3]);
        }
        assert_eq!(tabs.pane_history(false, pane), None);
    }
}
