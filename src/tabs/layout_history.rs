//! History belongs to the live tab. Entries only retain split trees and pane IDs.
use super::*;
use std::collections::VecDeque;

const LIMIT: usize = 32;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutDirection {
    Undo,
    Redo,
}

// A pane can move between tabs and windows. Keep revisions unique across
// the process so an old command cannot consume another tab's history.
fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone)]
pub(super) struct LayoutHistory {
    revision: u64,
    undo: VecDeque<Arc<Layout>>,
    redo: VecDeque<Arc<Layout>>,
}

impl Default for LayoutHistory {
    fn default() -> Self {
        Self {
            revision: next_revision(),
            undo: VecDeque::new(),
            redo: VecDeque::new(),
        }
    }
}

/// One pointer gesture can generate many ratio changes. Only coalesce while
/// its original snapshot is still the most recent edit on the same tab.
#[derive(Default)]
pub struct DividerGesture(Option<(Arc<Layout>, LayoutHistory)>);

#[derive(Clone, Debug, PartialEq)]
pub struct PaneRestore {
    expected: PaneBalance,
    direction: LayoutDirection,
    target: Arc<Layout>,
}

impl PaneRestore {
    pub fn direction(&self) -> LayoutDirection {
        self.direction
    }

    pub fn fits(
        &self,
        divider: f64,
        measure: impl FnMut(TabId, Axis) -> Option<(f64, f64)>,
    ) -> bool {
        self.expected
            .layout
            .replacement_fits(&self.target, divider, measure)
    }

    pub fn measure(
        &self,
        divider: f64,
        measure: impl FnMut(TabId, Axis) -> Option<(f64, f64)>,
    ) -> Option<BalancedPanes> {
        self.fits(divider, measure).then(|| BalancedPanes {
            expected: self.expected.clone(),
            layout: (*self.target).clone(),
            restore: Some(self.direction),
        })
    }
}

impl LayoutHistory {
    fn target(&self, direction: LayoutDirection) -> Option<&Arc<Layout>> {
        match direction {
            LayoutDirection::Undo => self.undo.back(),
            LayoutDirection::Redo => self.redo.back(),
        }
    }

    pub(super) fn record(&mut self, prior: Arc<Layout>) {
        self.revision = next_revision();
        self.redo.clear();
        if self.undo.len() == LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(prior);
    }

    pub(super) fn step(&mut self, direction: LayoutDirection, plan: &BalancedPanes) -> bool {
        if self.target(direction).map(Arc::as_ref) != Some(&plan.layout) {
            return false;
        }
        let (from, to) = match direction {
            LayoutDirection::Undo => (&mut self.undo, &mut self.redo),
            LayoutDirection::Redo => (&mut self.redo, &mut self.undo),
        };
        from.pop_back();
        to.push_back(plan.expected.layout.clone());
        self.revision = next_revision();
        true
    }
}

impl<T> Tabs<T> {
    pub fn layout_revision(&self, group: TabId) -> Option<u64> {
        self.groups
            .iter()
            .find(|g| g.id == group)
            .map(|g| g.history.revision)
    }

    pub fn pane_restore(&self, direction: LayoutDirection) -> Option<PaneRestore> {
        self.pane_restore_for(&self.pane_balance()?, direction)
    }

    /// Reuse the menu's existing split snapshot for both history directions.
    pub fn pane_restore_for(
        &self,
        current: &PaneBalance,
        direction: LayoutDirection,
    ) -> Option<PaneRestore> {
        let group = self.groups.get(self.active_index()?)?;
        let target = group.history.target(direction)?;
        if group.zoomed || current.group != group.id || *current.layout != group.layout {
            return None;
        }
        Some(PaneRestore {
            direction,
            target: target.clone(),
            expected: current.clone(),
        })
    }

    /// One control resize can change a horizontal and a vertical divider.
    pub fn resize_dividers(&mut self, edits: &[(Vec<bool>, f64)]) -> bool {
        let Some(index) = self.active_index() else {
            return false;
        };
        let group = &mut self.groups[index];
        if group.zoomed || edits.is_empty() {
            return false;
        }
        let mut next = group.layout.clone();
        for (path, ratio) in edits {
            if !next.set_ratio(path, *ratio) {
                return false;
            }
        }
        if next == group.layout {
            return false;
        }
        group
            .history
            .record(Arc::new(std::mem::replace(&mut group.layout, next)));
        true
    }

    pub fn drag_divider(
        &mut self,
        path: &[bool],
        ratio: f64,
        gesture: &mut DividerGesture,
    ) -> bool {
        let Some(index) = self.active_index() else {
            return false;
        };
        let group = &mut self.groups[index];
        if group.zoomed
            || !(0.0 < ratio && ratio < 1.0)
            || !matches!(group.layout.node_at(path), Some(Layout::Split { ratio: old, .. }) if *old != ratio)
        {
            return false;
        }
        if !matches!((&gesture.0, group.history.undo.back()), (Some((start, _)), Some(last)) if Arc::ptr_eq(start, last))
        {
            let start = Arc::new(group.layout.clone());
            gesture.0 = Some((start.clone(), group.history.clone()));
            group.history.record(start);
        } else {
            // Even a coalesced drag changes the live tree seen by other clients.
            group.history.revision = next_revision();
        }
        group.layout.set_ratio(path, ratio);
        // Returning the pointer to its starting position cancels the edit,
        // including any redo branch or oldest undo entry it would discard.
        if gesture
            .0
            .as_ref()
            .is_some_and(|(start, _)| **start == group.layout)
            && let Some((_, prior)) = gesture.0.take()
        {
            group.history = LayoutHistory {
                revision: next_revision(),
                ..prior
            };
        }
        true
    }

    /// Workspace construction is the starting point for a new tab.
    pub fn initialize_ratio(&mut self, path: &[bool], ratio: f64) -> bool {
        let Some(index) = self.active_index() else {
            return false;
        };
        let group = &mut self.groups[index];
        if group.zoomed || !group.layout.set_ratio(path, ratio) {
            return false;
        }
        group.history = LayoutHistory::default();
        true
    }
}
