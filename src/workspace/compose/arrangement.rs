use super::*;
use crate::pane_layout::Arrangement;

impl SavedLayout {
    /// Apply the live pane geometry to a saved tree without copying profiles,
    /// commands or any other per-pane state.
    pub fn arrange(&mut self, preset: Arrangement) -> bool {
        if matches!(self, Self::Leaf(_)) {
            return false;
        }
        let slots: Vec<_> = self.panes().map(|pane| pane.slot).collect();
        self.apply_arrangement(preset.layout(&slots), slots.len(), 0)
    }

    /// Put this slot on the left or top, keeping the other saved panes in
    /// order. The tab's startup focus is independent of the main pane.
    pub fn arrange_main(&mut self, main: u64, axis: Axis) -> bool {
        let slots: Vec<_> = self
            .panes()
            .take(MAX_WORKSPACE_PANES + 1)
            .map(|pane| pane.slot)
            .collect();
        let count = slots.len();
        if !(2..=MAX_WORKSPACE_PANES).contains(&count) {
            return false;
        }
        let Some((plan, index)) = Layout::main_split(slots, main, axis) else {
            return false;
        };
        self.apply_arrangement(plan, count, index)
    }

    fn apply_arrangement(&mut self, plan: Layout, count: usize, first_index: usize) -> bool {
        if matches_plan(self, &plan) {
            return false;
        }

        let placeholder = Self::Leaf(SavedPane {
            slot: 0,
            source: SavedSource::Demo,
            pane_name: None,
            font_size: None,
        });
        let mut pending = vec![Box::new(std::mem::replace(self, placeholder))];
        let mut leaves = Vec::with_capacity(count);
        while let Some(node) = pending.pop() {
            match *node {
                Self::Leaf(_) => leaves.push(node),
                Self::Split { first, second, .. } => pending.extend([second, first]),
            }
        }
        leaves[..=first_index].rotate_right(1);
        *self = *assemble(plan, &mut leaves.into_iter());
        true
    }
}

fn matches_plan(tree: &SavedLayout, plan: &Layout) -> bool {
    match (tree, plan) {
        (SavedLayout::Leaf(pane), Layout::Leaf(id)) => pane.slot == *id,
        (
            SavedLayout::Split {
                axis,
                ratio,
                first,
                second,
            },
            Layout::Split {
                axis: target,
                ratio: weight,
                first: a,
                second: b,
            },
        ) => axis == target && ratio == weight && matches_plan(first, a) && matches_plan(second, b),
        _ => false,
    }
}

pub(super) fn assemble(
    plan: Layout,
    leaves: &mut impl Iterator<Item = Box<SavedLayout>>,
) -> Box<SavedLayout> {
    match plan {
        Layout::Leaf(_) => leaves.next().expect("one saved pane per planned slot"),
        Layout::Split {
            axis,
            ratio,
            first,
            second,
        } => Box::new(SavedLayout::Split {
            axis,
            ratio,
            first: assemble(*first, leaves),
            second: assemble(*second, leaves),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_slot_moves_intact_even_when_only_the_selected_slot_changes() {
        let original = Arrangement::Grid.layout(&[40, 10, 80, 20]);
        let mut workspace =
            Workspace::capture_panes([(&Layout::Leaf(7), 7), (&original, 80)], 1, |id| {
                Ok((
                    SavedSource::SavedProfile(format!("Profile {id}")),
                    Some(format!("Role {id}").try_into().unwrap()),
                    Some(10.0 + id as f32 / 10.0),
                ))
            })
            .unwrap();
        assert!(!workspace.tabs[0].layout.arrange_main(1, Axis::Rows));
        let tab = &mut workspace.tabs[1];
        let before: Vec<_> = tab.layout.panes().cloned().collect();
        let addresses: Vec<_> = tab.layout.panes().map(std::ptr::from_ref).collect();
        assert!(!tab.layout.arrange_main(1, Axis::Columns));
        assert!(tab.layout.panes().eq(&before));
        for (main, axis, order) in [
            (5, Axis::Columns, [3, 0, 1, 2]),
            (3, Axis::Columns, [1, 3, 0, 2]),
            (2, Axis::Rows, [0, 1, 3, 2]),
        ] {
            assert!(tab.layout.arrange_main(main, axis));
            assert!(!tab.layout.arrange_main(main, axis));
            assert!(matches!(
                &tab.layout,
                SavedLayout::Split { axis: root, ratio: 0.6, .. } if *root == axis
            ));
            assert!(tab.layout.panes().eq(order.map(|i| &before[i])));
            assert!(
                tab.layout
                    .panes()
                    .map(std::ptr::from_ref)
                    .eq(order.map(|i| addresses[i]))
            );
            assert_eq!(tab.focused, 4);
        }
        workspace.validate().unwrap();
    }

    #[test]
    fn rearranging_a_full_workspace_tab_moves_the_original_panes() {
        let ids: Vec<_> = (1..=256).collect();
        let original = Arrangement::Columns.layout(&ids);
        let mut workspace = Workspace::capture_panes([(&original, 177)], 0, |id| {
            Ok((
                SavedSource::SavedProfile(format!("Profile {id}")),
                Some(format!("Role {id}").try_into().unwrap()),
                Some(10.0 + (id % 10) as f32),
            ))
        })
        .unwrap();
        let tab = &mut workspace.tabs[0];
        let before: Vec<_> = tab.layout.panes().cloned().collect();
        let addresses: Vec<_> = tab.layout.panes().map(std::ptr::from_ref).collect();
        for preset in [Arrangement::Grid, Arrangement::Rows, Arrangement::Columns] {
            assert!(tab.layout.arrange(preset));
            assert!(!tab.layout.arrange(preset));
            assert!(matches_plan(&tab.layout, &preset.layout(&ids)));
            assert!(tab.layout.panes().eq(&before));
            assert!(
                tab.layout
                    .panes()
                    .map(std::ptr::from_ref)
                    .eq(addresses.iter().copied())
            );
            assert_eq!(tab.focused, 177);
        }
        workspace.validate().unwrap();
    }
}
