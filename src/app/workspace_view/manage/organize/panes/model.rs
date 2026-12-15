use std::sync::Arc;
use w11term::{
    tabs::TabTitle,
    workspace::{SavedLayout, SavedPane, SavedSource, WorkspaceTab},
};

/// An isolated edit of one tab. Pane indices follow SavedLayout::panes.
pub(in super::super) struct Model {
    pub(in super::super) tab: WorkspaceTab,
    pub(in super::super) index: usize,
    // By default edit the closest divider containing this pane.
    pub(super) divider: Option<usize>,
    pub(in super::super) ticket: Arc<()>,
    pub(in super::super) name: String,
    pub(in super::super) launch: Option<Box<super::super::launch::Form>>,
    name_error: Option<&'static str>,
}

impl Model {
    pub(in super::super) fn new(tab: &WorkspaceTab) -> Self {
        let (index, pane) = tab
            .layout
            .panes()
            .enumerate()
            .find(|(_, pane)| pane.slot == tab.focused)
            .expect("a validated tab contains its focused pane");
        Self {
            tab: tab.clone(),
            index,
            divider: None,
            ticket: Arc::new(()),
            name: saved_name(pane),
            launch: None,
            name_error: None,
        }
    }

    pub(in super::super) fn current(&self) -> &SavedPane {
        self.tab
            .layout
            .panes()
            .nth(self.index)
            .expect("selected saved pane")
    }

    pub(in super::super) fn select(&mut self, index: usize) {
        if self.name_error.is_none() && index != self.index && index < self.tab.layout.pane_count()
        {
            self.selected(index);
        }
    }

    fn selected(&mut self, index: usize) {
        self.index = index;
        self.divider = None;
        self.name = saved_name(self.current());
        self.ticket = Arc::new(());
    }

    pub(in super::super) fn set_name(&mut self, name: String) {
        self.name = name;
        let value = self.name.trim();
        let parsed = if value.is_empty() {
            Ok(None)
        } else {
            TabTitle::try_from(value.to_owned()).map(Some)
        };
        self.name_error = match parsed {
            Ok(name) => {
                panes_mut(&mut self.tab.layout)
                    .nth(self.index)
                    .expect("selected saved pane")
                    .pane_name = name;
                None
            }
            Err(error) => Some(error),
        };
    }

    pub(in super::super) fn error(&self) -> Option<String> {
        self.name_error.map(str::to_owned)
    }

    pub(in super::super) fn dirty(&self, original: &WorkspaceTab) -> bool {
        self.name_error.is_some()
            || self.tab != *original
            || self.launch.as_ref().is_some_and(|form| form.changed())
    }

    /// Keep the pane's identity and geometry. Never transfer a startup command
    /// or a durable session binding to a different destination.
    pub(in super::super) fn replace_source(&mut self, source: SavedSource) {
        let selected = panes_mut(&mut self.tab.layout)
            .nth(self.index)
            .expect("selected saved pane");
        selected.source = source;
        self.ticket = Arc::new(());
    }

    pub(in super::super) fn make_focused(&mut self) {
        if self.name_error.is_none() {
            self.tab.focused = self.current().slot;
        }
    }

    pub(in super::super) fn move_up(&mut self) {
        if self.index > 0 {
            self.swap_neighbor(self.index - 1);
        }
    }

    pub(in super::super) fn move_down(&mut self) {
        self.swap_neighbor(self.index + 1);
    }

    fn swap_neighbor(&mut self, index: usize) {
        if self.name_error.is_some() {
            return;
        }
        {
            let mut pair = panes_mut(&mut self.tab.layout).skip(self.index.min(index));
            let Some((first, second)) = pair.next().zip(pair.next()) else {
                return;
            };
            // Move the entire saved pane, including its slot. Tab focus already
            // refers to that slot and the split nodes stay in place.
            std::mem::swap(first, second);
        }
        self.selected(index);
    }

    pub(in super::super) fn remove(&mut self) {
        if self.name_error.is_some() {
            return;
        }
        let slot = self.current().slot;
        let Some(next) = collapse(&mut self.tab.layout, slot, self.index) else {
            return;
        };
        self.selected(next);
        if self.tab.focused == slot {
            self.make_focused();
        }
    }
}

fn saved_name(pane: &SavedPane) -> String {
    pane.pane_name
        .as_ref()
        .map_or_else(String::new, |name| name.as_str().to_owned())
}

fn panes_mut(root: &mut SavedLayout) -> impl Iterator<Item = &mut SavedPane> {
    let mut pending = vec![root];
    std::iter::from_fn(move || {
        while let Some(node) = pending.pop() {
            match node {
                SavedLayout::Leaf(pane) => return Some(pane),
                SavedLayout::Split { first, second, .. } => {
                    pending.extend([second.as_mut(), first.as_mut()]);
                }
            }
        }
        None
    })
}

/// Promote only the removed pane's sibling. Its closest leaf is at the old
/// index if the sibling was on the right, or one earlier if on the left.
fn collapse(layout: &mut SavedLayout, slot: u64, index: usize) -> Option<usize> {
    let SavedLayout::Split { first, second, .. } = layout else {
        return None;
    };
    let (sibling, next) = if matches!(first.as_ref(), SavedLayout::Leaf(p) if p.slot == slot) {
        (second, index)
    } else if matches!(second.as_ref(), SavedLayout::Leaf(p) if p.slot == slot) {
        (first, index - 1)
    } else {
        return collapse(first, slot, index).or_else(|| collapse(second, slot, index));
    };
    // A temporary leaf lets us take the surviving subtree without cloning it.
    let placeholder = SavedLayout::Leaf(SavedPane {
        slot,
        source: SavedSource::Demo,
        pane_name: None,
        font_size: None,
    });
    *layout = std::mem::replace(sibling.as_mut(), placeholder);
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::{
        pane_layout::{Axis, Layout},
        workspace::Workspace,
    };

    fn split_tab() -> WorkspaceTab {
        // Original leaf IDs [1, 2, 3, 4], grouped as [[1, 2], [3, 4]].
        let mut tree = Layout::Leaf(1);
        assert!(tree.split(1, 3, Axis::Columns));
        assert!(tree.split(1, 2, Axis::Rows));
        assert!(tree.split(3, 4, Axis::Rows));
        assert!(tree.set_ratio(&[], 0.7));
        assert!(tree.set_ratio(&[false], 0.3));
        assert!(tree.set_ratio(&[true], 0.6));
        Workspace::capture_panes([(&tree, 2)], 0, |id| {
            Ok((
                SavedSource::SavedProfile(format!("missing-{id}")),
                Some(format!("Pane {id}").try_into().unwrap()),
                Some(12.0 + id as f32),
            ))
        })
        .unwrap()
        .tabs
        .remove(0)
    }

    #[test]
    fn replacement_preserves_the_named_pane_and_does_not_retarget_siblings() {
        let mut tab = split_tab();
        let name = "old".to_owned();
        for pane in panes_mut(&mut tab.layout) {
            pane.source = SavedSource::HerdrDiscovery(name.clone());
        }
        let mut edit = Model::new(&tab);
        let ticket = edit.ticket.clone();
        edit.replace_source(SavedSource::SavedProfile(name.clone()));
        assert!(!Arc::ptr_eq(&ticket, &edit.ticket));
        assert_eq!(edit.index, 1);
        assert_eq!(edit.name, "Pane 2");
        panes_mut(&mut tab.layout).nth(1).unwrap().source = SavedSource::SavedProfile(name);
        assert_eq!(edit.tab, tab);
        assert!(!edit.dirty(&tab));
    }

    #[test]
    fn swapping_across_subtrees_preserves_focus_metadata_and_geometry() {
        let tab = split_tab();
        let mut edit = Model::new(&tab);
        assert_eq!((edit.index, edit.tab.focused), (1, 2));
        let ticket = edit.ticket.clone();
        edit.move_down();
        assert!(!Arc::ptr_eq(&ticket, &edit.ticket));
        assert_eq!(edit.index, 2);
        assert_eq!(edit.current(), tab.layout.panes().nth(1).unwrap());
        assert_eq!(edit.tab.focused, 2);
        let mut expected = tab.clone();
        let SavedLayout::Split { first, second, .. } = &mut expected.layout else {
            unreachable!()
        };
        let SavedLayout::Split { second: left, .. } = first.as_mut() else {
            unreachable!()
        };
        let SavedLayout::Split { first: right, .. } = second.as_mut() else {
            unreachable!()
        };
        std::mem::swap(left, right);
        assert_eq!(edit.tab, expected);
        edit.select(1);
        edit.make_focused();
        edit.move_down();
        assert_eq!(edit.tab.focused, 3);
        assert_eq!(edit.tab.layout, tab.layout);
        edit.move_up();
        assert_eq!(edit.current().slot, 3);
        assert_eq!(edit.tab.focused, 3);
    }

    #[test]
    fn removing_a_focused_pane_prefers_its_sibling_and_keeps_other_splits() {
        let tab = split_tab();
        let mut edit = Model::new(&tab);
        edit.remove();
        assert_eq!((edit.index, edit.tab.focused), (0, 1));
        let SavedLayout::Split { first, second, .. } = &tab.layout else {
            unreachable!()
        };
        let SavedLayout::Split { first: kept, .. } = first.as_ref() else {
            unreachable!()
        };
        assert_eq!(
            edit.tab.layout,
            SavedLayout::Split {
                axis: Axis::Columns,
                ratio: 0.7,
                first: kept.clone(),
                second: second.clone(),
            }
        );
        let ticket = edit.ticket.clone();
        edit.remove();
        assert!(!Arc::ptr_eq(&ticket, &edit.ticket));
        assert_eq!((edit.index, edit.tab.focused), (0, 3));
        assert_eq!(&edit.tab.layout, second.as_ref());
        assert_eq!(edit.name, "Pane 3");
        edit.select(1);
        edit.remove();
        assert_eq!(edit.tab.focused, 3);
        let last = edit.tab.clone();
        edit.remove();
        edit.move_up();
        edit.move_down();
        edit.select(usize::MAX);
        assert_eq!(edit.tab, last);
        assert_eq!(edit.index, 0);
    }

    #[test]
    fn removal_keeps_unrelated_focus_and_picks_last_leaf_of_left_sibling() {
        let mut edit = Model::new(&split_tab());
        edit.select(2);
        edit.remove();
        assert_eq!(edit.current().slot, 4);
        assert_eq!(edit.tab.focused, 2);
        edit.make_focused();
        edit.remove();
        assert_eq!((edit.index, edit.tab.focused), (1, 2));
        assert_eq!(edit.current().slot, 2);
    }

    #[test]
    fn invalid_names_hold_the_selection_until_repaired_and_blank_restores_default() {
        let tab = split_tab();
        let mut edit = Model::new(&tab);
        let ticket = edit.ticket.clone();
        edit.select(0);
        assert!(!Arc::ptr_eq(&ticket, &edit.ticket));
        assert!(!edit.dirty(&tab));
        for invalid in ["x".repeat(129), "a\tb".into()] {
            edit.set_name(invalid.clone());
            assert_eq!(edit.name, invalid);
            assert!(edit.error().is_some() && edit.dirty(&tab));
            edit.make_focused();
            edit.move_down();
            edit.remove();
            edit.select(2);
            assert_eq!(edit.index, 0);
            assert_eq!(edit.tab, tab);
        }
        edit.set_name("  Build 雪  ".into());
        assert!(edit.error().is_none());
        assert_eq!(
            edit.current().pane_name.as_ref().unwrap().as_str(),
            "Build 雪"
        );
        edit.set_name("  ".into());
        assert!(edit.current().pane_name.is_none());
        edit.set_name("Pane 1".into());
        assert!(!edit.dirty(&tab));
    }
}
