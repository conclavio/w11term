//! Bind presets and borrowed divider geometry to the current tab's panes.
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
    // The target starts with this live pane, then takes the rest in order.
    first_index: usize,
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
                let Some((before, tail)) = samples.panes.split_at_checked(template.first_index)
                else {
                    return false;
                };
                let Some((first, after)) = tail.split_first() else {
                    return false;
                };
                let mut panes = std::iter::once(first).chain(before).chain(after);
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
            first_index: 0,
        })
    }

    /// Give the main pane 60% of the split on the left or top. Divide the
    /// opposite axis into equal shares, retaining the other panes' order.
    /// Weights are fractions of each split (three lanes use 1:2 then 1:1).
    /// Nested divider widths and pixel rounding can vary visible cell areas.
    pub fn main_template(&self, main: TabId, axis: Axis) -> Option<PaneTemplate> {
        let mut panes = self.layout.leaves();
        if !(2..=MAX_WORKSPACE_PANES).contains(&panes.len()) {
            return None;
        }
        let mut seen = std::collections::HashSet::with_capacity(panes.len());
        if !panes.iter().all(|&id| seen.insert(id)) {
            return None;
        }
        let index = panes.iter().position(|&id| id == main)?;
        panes.remove(index);
        let stack = match axis {
            Axis::Columns => Arrangement::Rows,
            Axis::Rows => Arrangement::Columns,
        };
        Some(PaneTemplate {
            expected: self.clone(),
            target: Arc::new(Layout::Split {
                axis,
                ratio: 0.6,
                first: Box::new(Layout::Leaf(main)),
                second: Box::new(stack.layout(&panes)),
            }),
            first_index: index,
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
