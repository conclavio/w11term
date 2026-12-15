//! Borrow divider geometry from a saved or open tab without copying its panes.
use super::*;
use crate::workspace::{MAX_DEPTH, MAX_WORKSPACE_PANES, SavedLayout};

#[cfg(test)]
mod tests;

/// A pre-order snapshot of divider geometry, with no pane identities or recipes.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedDividers(Arc<[Node]>);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Node {
    Pane,
    Split(Axis, f64),
}

impl SavedDividers {
    pub fn from_saved(saved: &SavedLayout) -> Option<Self> {
        Self::capture(saved, |node| match node {
            SavedLayout::Leaf(_) => None,
            SavedLayout::Split {
                axis,
                ratio,
                first,
                second,
            } => Some((*axis, *ratio, first.as_ref(), second.as_ref())),
        })
    }

    pub fn from_live(layout: &Layout) -> Option<Self> {
        Self::capture(layout, |node| match node {
            Layout::Leaf(_) => None,
            Layout::Split {
                axis,
                ratio,
                first,
                second,
            } => Some((*axis, *ratio, first.as_ref(), second.as_ref())),
        })
    }

    fn capture<T>(root: &T, split: impl Fn(&T) -> Option<(Axis, f64, &T, &T)>) -> Option<Self> {
        // A binary split tree with N panes has N - 1 dividers.
        let mut nodes = Vec::new();
        let mut pending = vec![(root, 0)];
        while let Some((node, depth)) = pending.pop() {
            if depth > MAX_DEPTH || nodes.len() >= 2 * MAX_WORKSPACE_PANES - 1 {
                return None;
            }
            if let Some((axis, ratio, first, second)) = split(node) {
                if !(ratio > 0.0 && ratio < 1.0) {
                    return None;
                }
                pending.push((second, depth + 1));
                pending.push((first, depth + 1));
                nodes.push(Node::Split(axis, ratio));
            } else {
                nodes.push(Node::Pane);
            }
        }
        (nodes.len() > 1).then(|| Self(nodes.into()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneTemplate {
    expected: PaneBalance,
    target: Arc<Layout>,
}

/// One live measurement pass shared by all candidates in a layout picker.
/// A committed edit still measures its own surfaces immediately before use.
#[derive(Debug, PartialEq)]
pub struct TemplateMeasurements {
    expected: PaneBalance,
    divider: f64,
    axes: [AxisSamples; 2],
}

#[derive(Debug, PartialEq)]
struct AxisSamples {
    axis: Axis,
    span: f64,
    panes: Vec<(TabId, (f64, f64))>,
}

impl TemplateMeasurements {
    pub fn fits(&self, template: &PaneTemplate) -> bool {
        self.expected == template.expected
            && self.axes.iter().all(|samples| {
                // Template binding preserves traversal order. Match the IDs as we
                // walk rather than building a per-candidate map as for a swap.
                let mut panes = samples.panes.iter();
                let extents =
                    template
                        .target
                        .axis_extents(samples.axis, self.divider, &mut |id, _| {
                            let &(live, sample) = panes.next()?;
                            (live == id).then_some(sample)
                        });
                extents.is_some_and(|(_, required)| required <= samples.span)
                    && panes.next().is_none()
            })
    }
}

impl PaneBalance {
    pub fn template_measurements(
        &self,
        divider: f64,
        mut measure: impl FnMut(TabId, Axis) -> Option<(f64, f64)>,
    ) -> Option<TemplateMeasurements> {
        if !divider.is_finite() || divider < 0.0 {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let mut capture = |axis| {
            let mut panes = Vec::new();
            let (span, minimum) = self.layout.axis_extents(axis, divider, &mut |id, dim| {
                if panes.len() >= MAX_WORKSPACE_PANES || (dim == Axis::Columns && !seen.insert(id))
                {
                    return None;
                }
                let sample = measure(id, dim)?;
                panes.push((id, sample));
                (sample.0 >= 1.0).then_some(sample)
            })?;
            (span.is_finite() && minimum.is_finite()).then_some(AxisSamples { axis, span, panes })
        };
        Some(TemplateMeasurements {
            expected: self.clone(),
            divider,
            axes: [capture(Axis::Columns)?, capture(Axis::Rows)?],
        })
    }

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
