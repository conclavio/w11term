use super::{Axis, Layout};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    Grid,
    Columns,
    Rows,
}

impl Arrangement {
    /// Build a shallow tree from panes already in traversal order. A grid
    /// fills the wider rows first instead of leaving a short final row.
    pub(crate) fn layout(self, panes: &[u64]) -> Layout {
        let count = panes.len();
        assert!(count > 0, "a pane layout always has a leaf");
        let rows = match self {
            Self::Grid => count.div_ceil((count - 1).isqrt() + 1),
            Self::Columns => 1,
            Self::Rows => count,
        };
        subdivide(panes, rows)
    }
}

fn subdivide(panes: &[u64], rows: usize) -> Layout {
    if let [pane] = panes {
        return Layout::Leaf(*pane);
    }
    let (axis, cut, ratio, first_rows, second_rows) = if rows == 1 {
        let left = panes.len() / 2;
        (Axis::Columns, left, left as f64 / panes.len() as f64, 1, 1)
    } else {
        let top = rows / 2;
        let width = panes.len() / rows;
        let wider = panes.len() % rows;
        // Split the height by row count, even when the first rows have
        // more panes. The two subtrees retain the same row distribution.
        (
            Axis::Rows,
            top * width + wider.min(top),
            top as f64 / rows as f64,
            top,
            rows - top,
        )
    };
    let (first, second) = panes.split_at(cut);
    Layout::Split {
        axis,
        ratio,
        first: Box::new(subdivide(first, first_rows)),
        second: Box::new(subdivide(second, second_rows)),
    }
}

impl Layout {
    /// Give one pane 60% of this axis. Stack the others in traversal order on
    /// the opposite axis. Return the original index so callers can move the
    /// same leaf or measurement to the front without cloning pane contents.
    pub(crate) fn main_split(mut panes: Vec<u64>, main: u64, axis: Axis) -> Option<(Self, usize)> {
        if panes.len() < 2 {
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
        let layout = Self::Split {
            axis,
            ratio: 0.6,
            first: Box::new(Self::Leaf(main)),
            second: Box::new(stack.layout(&panes)),
        };
        Some((layout, index))
    }

    /// Replace dividers without changing pane IDs or traversal order.
    pub fn arrange(&mut self, preset: Arrangement) -> bool {
        if matches!(self, Self::Leaf(_)) {
            return false;
        }
        // A sequence of splits on the same pane can be very deep. Only
        // recurse through the balanced plan, including when dropping the old tree.
        let mut panes = Vec::new();
        let mut pending = vec![&*self];
        while let Some(node) = pending.pop() {
            match node {
                Self::Leaf(id) => panes.push(*id),
                Self::Split { first, second, .. } => {
                    pending.extend([second.as_ref(), first.as_ref()])
                }
            }
        }
        let arranged = preset.layout(&panes);
        if *self == arranged {
            return false;
        }
        let mut discarded = vec![std::mem::replace(self, arranged)];
        while let Some(node) = discarded.pop() {
            if let Self::Split { first, second, .. } = node {
                discarded.extend([*first, *second]);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depth(layout: &Layout) -> usize {
        match layout {
            Layout::Leaf(_) => 0,
            Layout::Split { first, second, .. } => 1 + depth(first).max(depth(second)),
        }
    }

    fn expect_geometry(layout: &Layout, widths: &[usize]) {
        let mut actual = Vec::new();
        layout.visit(super::super::Bounds::FULL, &mut |id, bounds| {
            actual.push((id, bounds))
        });
        let mut index = 0;
        for (row, &width) in widths.iter().enumerate() {
            for column in 0..width {
                let (id, bounds) = actual[index];
                assert_eq!(id, 1000 - index as u64);
                let height = widths.len() as f64;
                for (edge, expected) in [
                    (bounds.top, row as f64 / height),
                    (bounds.bottom, (row + 1) as f64 / height),
                    (bounds.left, column as f64 / width as f64),
                    (bounds.right, (column + 1) as f64 / width as f64),
                ] {
                    assert!((edge - expected).abs() < 1e-12, "{id}: {bounds:?}");
                }
                index += 1;
            }
        }
        assert_eq!(actual.len(), index);
    }

    #[test]
    fn grid_distributes_ragged_rows_without_reordering_panes() {
        for widths in [
            &[2, 1][..],
            &[2, 2],
            &[3, 2],
            &[3, 3],
            &[3, 2, 2],
            &[3, 3, 2],
            &[4, 3, 3],
            &[4, 4, 4, 3],
        ] {
            let count: usize = widths.iter().sum();
            let panes: Vec<_> = (0..count).map(|i| 1000 - i as u64).collect();
            let mut tree = Arrangement::Columns.layout(&panes);
            assert!(tree.arrange(Arrangement::Grid));
            expect_geometry(&tree, widths);
            assert!(!tree.arrange(Arrangement::Grid));
            assert!(tree.arrange(Arrangement::Rows));
            expect_geometry(&tree, &vec![1; count]);
            assert!(tree.arrange(Arrangement::Columns));
            expect_geometry(&tree, &[count]);
        }
    }

    #[test]
    fn a_long_chain_of_splits_does_not_require_a_deep_call_stack() {
        let mut tree = Layout::Leaf(1);
        for id in 2..=16_384 {
            tree = Layout::Split {
                axis: Axis::Rows,
                ratio: 0.5,
                first: Box::new(tree),
                second: Box::new(Layout::Leaf(id)),
            };
        }
        assert!(tree.arrange(Arrangement::Grid));
        assert_eq!(depth(&tree), 14);
        assert!(tree.leaves().into_iter().eq(1..=16_384));
    }

    #[test]
    fn large_presets_are_shallow_and_idempotent() {
        let ids: Vec<_> = (0..256).map(|i| 1000 - i).collect();
        let mut tree = Arrangement::Columns.layout(&ids);
        for preset in [Arrangement::Grid, Arrangement::Rows, Arrangement::Columns] {
            assert!(tree.arrange(preset));
            assert_eq!(tree.leaves(), ids);
            assert_eq!(depth(&tree), 8);
            assert!(!tree.arrange(preset));
            assert!(!Layout::Leaf(1).arrange(preset));
        }
    }
}
