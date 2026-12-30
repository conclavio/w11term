use super::*;

impl Workspace {
    /// Split a leaf in a staged tab, returning the new pane's zero-based index
    /// in SavedLayout::panes order. Startup focus stays on the original slot.
    pub fn split_profile_pane(
        &self,
        tab_index: usize,
        draft: &mut WorkspaceTab,
        slot: u64,
        axis: Axis,
        source: SavedSource,
    ) -> Result<usize> {
        // Previous draft edits may have added or removed slots. Count only the
        // current draft and the other tabs when checking limits and allocating.
        let mut staged = self.clone();
        staged
            .tabs
            .get_mut(tab_index)
            .context("Selected tab missing from workspace")?
            .clone_from(draft);
        let pane = staged.new_profile_pane(source)?;
        let new_slot = pane.slot;
        let leaf = find_leaf(&mut staged.tabs[tab_index].layout, slot)
            .context("Selected pane missing from workspace tab")?;
        *leaf = SavedLayout::Split {
            axis,
            ratio: 0.5,
            first: Box::new(leaf.clone()),
            second: Box::new(SavedLayout::Leaf(pane)),
        };

        // Splitting a valid leaf can exceed the maximum tree depth.
        staged.validate()?;
        let index = staged.tabs[tab_index]
            .layout
            .panes()
            .position(|pane| pane.slot == new_slot)
            .context("New pane missing from workspace tab")?;
        *draft = staged.tabs.swap_remove(tab_index);
        Ok(index)
    }
}

fn find_leaf(layout: &mut SavedLayout, slot: u64) -> Option<&mut SavedLayout> {
    match layout {
        SavedLayout::Leaf(pane) => (pane.slot == slot).then_some(layout),
        SavedLayout::Split { first, second, .. } => {
            find_leaf(first, slot).or_else(|| find_leaf(second, slot))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ssh() -> SavedSource {
        SavedSource::SavedProfile("Unconfigured".into())
    }

    fn workspace() -> Workspace {
        Workspace::capture([(&Layout::Leaf(1), 1), (&Layout::Leaf(2), 2)], 0, |_| {
            Ok(SavedSource::Demo)
        })
        .unwrap()
    }

    fn leaf(slot: u64) -> SavedLayout {
        SavedLayout::Leaf(SavedPane {
            slot,
            source: SavedSource::Demo,
            pane_name: Some(format!("Pane {slot}").try_into().unwrap()),
            font_size: Some(14.0),
        })
    }

    fn pair(first: SavedLayout, second: SavedLayout) -> SavedLayout {
        SavedLayout::Split {
            axis: Axis::Columns,
            ratio: 0.7,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    #[test]
    fn nested_split_keeps_siblings_focus_and_prior_edits() {
        let workspace = workspace();
        let mut draft = workspace.tabs[1].clone();
        // The original slot 2 was removed. Slot 1 belongs to another tab.
        draft.layout = pair(leaf(u64::MAX), pair(leaf(3), leaf(4)));
        draft.focused = 4;
        draft.pinned = true;
        let index = workspace
            .split_profile_pane(1, &mut draft, 3, Axis::Rows, ssh())
            .unwrap();
        assert_eq!(index, 2);
        let inserted = SavedLayout::Split {
            axis: Axis::Rows,
            ratio: 0.5,
            first: Box::new(leaf(3)),
            second: Box::new(SavedLayout::Leaf(SavedPane {
                slot: 2,
                source: ssh(),
                pane_name: None,
                font_size: None,
            })),
        };
        assert_eq!(draft.layout, pair(leaf(u64::MAX), pair(inserted, leaf(4))));
        assert_eq!(draft.focused, 4);
        assert!(draft.pinned);

        let index = workspace
            .split_profile_pane(1, &mut draft, 4, Axis::Columns, ssh())
            .unwrap();
        assert_eq!(index, 4);
        assert_eq!(draft.layout.panes().nth(index).unwrap().slot, 5);
        assert_eq!(draft.focused, 4);
        assert_eq!(workspace.tabs[1].layout.pane_count(), 1);
    }

    #[test]
    fn invalid_targets_sources_and_conflicting_drafts_are_atomic() {
        let workspace = workspace();
        let mut draft = workspace.tabs[1].clone();
        let reject = |index, slot, source, draft: &mut WorkspaceTab| {
            let before = draft.clone();
            assert!(
                workspace
                    .split_profile_pane(index, draft, slot, Axis::Rows, source)
                    .is_err()
            );
            assert_eq!(*draft, before);
        };
        reject(2, 2, ssh(), &mut draft);
        reject(1, 1, ssh(), &mut draft);
        reject(1, 2, SavedSource::Demo, &mut draft);
        draft.layout = pair(leaf(1), leaf(2));
        reject(1, 2, ssh(), &mut draft);
    }

    #[test]
    fn splits_check_the_resulting_depth_and_workspace_wide_pane_count() {
        fn tree(start: u64, count: usize) -> SavedLayout {
            if count == 1 {
                return leaf(start);
            }
            let half = count / 2;
            pair(tree(start, half), tree(start + half as u64, count - half))
        }

        let workspace = workspace();
        let mut draft = workspace.tabs[1].clone();
        let split =
            |draft: &mut WorkspaceTab| workspace.split_profile_pane(1, draft, 2, Axis::Rows, ssh());
        draft.layout =
            (3..=MAX_DEPTH as u64 + 1).fold(leaf(2), |tree, slot| pair(tree, leaf(slot)));
        split(&mut draft).unwrap();
        let before = draft.clone();
        assert!(split(&mut draft).is_err());
        assert_eq!(draft, before);

        draft.layout = tree(2, MAX_WORKSPACE_PANES - 2);
        split(&mut draft).unwrap();
        let before = draft.clone();
        assert!(split(&mut draft).is_err());
        assert_eq!(draft, before);
    }
}
