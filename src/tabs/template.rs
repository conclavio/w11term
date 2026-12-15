//! Borrow the geometry of a saved tab without retaining any launch recipes.
use super::*;
use crate::workspace::{MAX_DEPTH, MAX_WORKSPACE_PANES, SavedLayout};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq)]
pub struct PaneTemplate {
    expected: PaneBalance,
    target: Arc<Layout>,
}

impl PaneBalance {
    /// Bind saved splits to the live tab in traversal order. Stored slots,
    /// profiles, startup commands and all other leaf data stay in the workspace.
    pub fn saved_template(&self, saved: &SavedLayout) -> Option<PaneTemplate> {
        let panes = self.layout.leaves();
        if !(2..=MAX_WORKSPACE_PANES).contains(&panes.len()) {
            return None;
        }
        let mut panes = panes.into_iter();
        let layout = bind(saved, 0, &mut panes)?;
        panes.next().is_none().then(|| PaneTemplate {
            expected: self.clone(),
            target: Arc::new(layout),
        })
    }
}

fn bind(
    saved: &SavedLayout,
    depth: usize,
    panes: &mut impl Iterator<Item = TabId>,
) -> Option<Layout> {
    if depth > MAX_DEPTH {
        return None;
    }
    match saved {
        SavedLayout::Leaf(_) => Some(Layout::Leaf(panes.next()?)),
        SavedLayout::Split {
            axis,
            ratio,
            first,
            second,
        } if *ratio > 0.0 && *ratio < 1.0 => Some(Layout::Split {
            axis: *axis,
            ratio: *ratio,
            first: Box::new(bind(first, depth + 1, panes)?),
            second: Box::new(bind(second, depth + 1, panes)?),
        }),
        SavedLayout::Split { .. } => None,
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
