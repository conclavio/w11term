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
        let plan = preset.layout(&slots);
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
        let mut leaves = Vec::with_capacity(slots.len());
        while let Some(node) = pending.pop() {
            match *node {
                Self::Leaf(_) => leaves.push(node),
                Self::Split { first, second, .. } => pending.extend([second, first]),
            }
        }
        *self = *assemble(plan, &mut leaves.into_iter());
        true
    }
}

fn matches_plan(tree: &SavedLayout, plan: &Layout) -> bool {
    match (tree, plan) {
        (SavedLayout::Leaf(_), Layout::Leaf(_)) => true,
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
