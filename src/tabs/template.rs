//! Borrow the geometry of a saved tab without retaining any launch recipes.
use super::*;
use crate::workspace::{MAX_DEPTH, MAX_WORKSPACE_PANES, SavedLayout};

#[cfg(test)]
mod tests;

/// A snapshot that can cross from the workspace reader to the UI. The
/// pre-order sequence encodes geometry only, with no stored pane identities.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedDividers(Arc<[Node]>);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Node {
    Pane,
    Split(Axis, f64),
}

impl SavedDividers {
    pub fn from_saved(saved: &SavedLayout) -> Option<Self> {
        // A binary split tree with N panes has N - 1 dividers.
        let mut nodes = Vec::new();
        let mut pending = vec![(saved, 0)];
        while let Some((node, depth)) = pending.pop() {
            if depth > MAX_DEPTH || nodes.len() >= 2 * MAX_WORKSPACE_PANES - 1 {
                return None;
            }
            nodes.push(match node {
                SavedLayout::Leaf(_) => Node::Pane,
                SavedLayout::Split {
                    axis,
                    ratio,
                    first,
                    second,
                } => {
                    if !(*ratio > 0.0 && *ratio < 1.0) {
                        return None;
                    }
                    pending.push((second, depth + 1));
                    pending.push((first, depth + 1));
                    Node::Split(*axis, *ratio)
                }
            });
        }
        (nodes.len() > 1).then(|| Self(nodes.into()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneTemplate {
    expected: PaneBalance,
    target: Arc<Layout>,
}

impl PaneBalance {
    /// Bind saved splits to the live tab in traversal order. Stored slots,
    /// profiles, startup commands and all other leaf data stay in the workspace.
    pub fn saved_template(&self, saved: &SavedLayout) -> Option<PaneTemplate> {
        self.bind_dividers(&SavedDividers::from_saved(saved)?)
    }

    pub fn bind_dividers(&self, saved: &SavedDividers) -> Option<PaneTemplate> {
        let mut panes = self.layout.leaves().into_iter();
        let layout = bind(&mut saved.0.iter().copied(), &mut panes)?;
        panes.next().is_none().then(|| PaneTemplate {
            expected: self.clone(),
            target: Arc::new(layout),
        })
    }
}

fn bind(
    nodes: &mut impl Iterator<Item = Node>,
    panes: &mut impl Iterator<Item = TabId>,
) -> Option<Layout> {
    match nodes.next()? {
        Node::Pane => Some(Layout::Leaf(panes.next()?)),
        Node::Split(axis, ratio) => Some(Layout::Split {
            axis,
            ratio,
            first: Box::new(bind(nodes, panes)?),
            second: Box::new(bind(nodes, panes)?),
        }),
    }
}

impl PaneTemplate {
    pub fn layout(&self) -> &Layout {
        &self.target
    }

    pub fn unchanged(&self) -> bool {
        self.expected.layout == self.target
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

    /// Return a valid plan even for an unchanged tree so callers can distinguish
    /// an idempotent request from a layout that won't fit the measured surfaces.
    pub fn measure(
        &self,
        divider: f64,
        measure: impl FnMut(TabId, Axis) -> Option<(f64, f64)>,
    ) -> Option<BalancedPanes> {
        self.fits(divider, measure).then(|| BalancedPanes {
            expected: self.expected.clone(),
            layout: (*self.target).clone(),
            restore: None,
        })
    }
}
