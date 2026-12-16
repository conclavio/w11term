use std::sync::Arc;
use w11term::{
    tabs::TabTitle,
    workspace::{Workspace, WorkspaceEntry, WorkspaceStore},
};

/// Edit the saved layout without resolving profiles or starting any panes.
pub(in crate::app::workspace_view::manage) struct Draft {
    pub(super) layout: Workspace,
    pub(super) panes: Option<Box<super::panes::Model>>,
    pub(super) picker: Option<Box<super::profile::Picker>>,
    pub(super) index: usize,
    pub(super) ticket: Arc<()>,
    pub(super) title: String,
    title_error: Option<&'static str>,
}

impl Draft {
    pub(in crate::app::workspace_view::manage) fn new(layout: &Workspace) -> Self {
        let index = layout.active_tab;
        Self {
            layout: layout.clone(),
            panes: None,
            picker: None,
            index,
            ticket: Arc::new(()),
            title: saved_title(layout, index),
            title_error: None,
        }
    }

    pub(super) fn select(&mut self, index: usize) {
        if self.title_error.is_none() && index != self.index && index < self.layout.tabs.len() {
            self.selected(index);
        }
    }

    fn selected(&mut self, index: usize) {
        self.index = index;
        self.title = saved_title(&self.layout, index);
        // Retire callbacks even when a removal leaves the same index selected.
        self.ticket = Arc::new(());
    }

    pub(super) fn set_title(&mut self, title: String) {
        self.title = title;
        let value = self.title.trim();
        let parsed = if value.is_empty() {
            Ok(None)
        } else {
            TabTitle::try_from(value.to_owned()).map(Some)
        };
        self.title_error = match parsed {
            Ok(name) => {
                self.layout.tabs[self.index].title = name;
                None
            }
            Err(error) => Some(error),
        };
    }

    pub(super) fn error(&self) -> Option<String> {
        self.title_error.map(str::to_owned)
    }

    pub(super) fn dirty(&self, original: &Workspace) -> bool {
        self.title_error.is_some() || self.layout != *original
    }

    pub(super) fn make_active(&mut self) {
        if self.title_error.is_none() {
            self.layout.active_tab = self.index;
        }
    }

    // The live strip puts pinned tabs first, even for an imported layout
    // whose catalog order interleaves pinned and unpinned tabs.
    fn neighbor(&self, up: bool) -> Option<usize> {
        if self.title_error.is_some() {
            return None;
        }
        let tabs = &self.layout.tabs;
        let same_group = |i: &usize| tabs[*i].pinned == tabs[self.index].pinned;
        if up {
            (0..self.index).rev().find(same_group)
        } else {
            (self.index + 1..tabs.len()).find(same_group)
        }
    }

    pub(super) fn can_move_up(&self) -> bool {
        self.neighbor(true).is_some()
    }

    pub(super) fn can_move_down(&self) -> bool {
        self.neighbor(false).is_some()
    }

    pub(super) fn move_up(&mut self) {
        self.move_to_neighbor(true);
    }

    pub(super) fn move_down(&mut self) {
        self.move_to_neighbor(false);
    }

    fn move_to_neighbor(&mut self, up: bool) {
        if let Some(index) = self.neighbor(up) {
            let active = self.layout.tabs[self.layout.active_tab].focused;
            self.layout.tabs.swap(self.index, index);
            self.reordered(index, active);
        }
    }

    pub(super) fn toggle_pin(&mut self) {
        if self.title_error.is_some() {
            return;
        }
        let tabs = &mut self.layout.tabs;
        let active = tabs[self.layout.active_tab].focused;
        let mut tab = tabs.remove(self.index);
        tab.pinned = !tab.pinned;
        let index = if tab.pinned {
            tabs.iter().rposition(|t| t.pinned).map_or(0, |i| i + 1)
        } else {
            tabs.iter().position(|t| !t.pinned).unwrap_or(tabs.len())
        };
        tabs.insert(index, tab);
        self.reordered(index, active);
    }

    fn reordered(&mut self, index: usize, active_slot: u64) {
        // Slot IDs are unique across the entire workspace.
        self.layout.active_tab = self
            .layout
            .tabs
            .iter()
            .position(|tab| tab.focused == active_slot)
            .expect("reordering preserves all tabs");
        self.selected(index);
    }

    pub(super) fn remove(&mut self) {
        if self.title_error.is_some() || self.layout.tabs.len() <= 1 {
            return;
        }
        self.layout.tabs.remove(self.index);
        let next = self.index.min(self.layout.tabs.len() - 1);
        if self.layout.active_tab == self.index {
            self.layout.active_tab = next;
        } else if self.layout.active_tab > self.index {
            self.layout.active_tab -= 1;
        }
        self.selected(next);
    }

    pub(super) fn save(
        &self,
        store: &WorkspaceStore,
        name: &str,
        expected: &WorkspaceEntry,
    ) -> anyhow::Result<()> {
        if let Some(error) = self.title_error {
            anyhow::bail!(error);
        }
        anyhow::ensure!(self.dirty(&expected.layout), "No tab changes to save");
        store.save_checked(name, &self.layout, Some(expected), |_| Ok(()))
    }
}

fn saved_title(layout: &Workspace, index: usize) -> String {
    layout.tabs[index]
        .title
        .as_ref()
        .map_or_else(String::new, |title| title.as_str().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::{
        pane_layout::{Axis, Layout},
        workspace::SavedSource,
    };

    fn desk() -> Workspace {
        let mut split = Layout::Leaf(2);
        assert!(split.split(2, 3, Axis::Columns));
        let mut layout = Workspace::capture(
            [(&Layout::Leaf(1), 1), (&split, 3), (&Layout::Leaf(4), 4)],
            1,
            |id| {
                Ok(if id == 2 {
                    SavedSource::SavedProfile("unconfigured".into())
                } else {
                    SavedSource::Demo
                })
            },
        )
        .unwrap();
        layout.tabs[1].title = Some("Split".to_owned().try_into().unwrap());
        layout
    }

    #[test]
    fn moving_tabs_keeps_the_selection_and_the_opening_tab_independent() {
        let layout = desk();
        let mut draft = Draft::new(&layout);
        assert_eq!(draft.title, "Split");
        assert_eq!(draft.index, 1);
        assert!(!draft.dirty(&layout));
        let ticket = draft.ticket.clone();
        draft.move_up();
        assert!(!Arc::ptr_eq(&ticket, &draft.ticket));
        assert_eq!((draft.index, draft.layout.active_tab), (0, 0));
        assert!(!draft.can_move_up());
        draft.move_up();
        draft.select(1);
        draft.move_up();
        assert_eq!(draft.layout, layout);
        assert_eq!(draft.index, 0);
        draft.make_active();
        draft.select(1);
        draft.move_down();
        assert!(!draft.can_move_down());
        draft.move_down();
        draft.select(usize::MAX);
        assert_eq!((draft.index, draft.layout.active_tab), (2, 0));
        assert_eq!(draft.layout.tabs[2], layout.tabs[1]);
    }

    #[test]
    fn removal_follows_the_next_survivor_and_never_empties_the_layout() {
        let layout = desk();
        let mut draft = Draft::new(&layout);
        let ticket = draft.ticket.clone();
        draft.remove();
        assert!(!Arc::ptr_eq(&ticket, &draft.ticket));
        assert_eq!((draft.index, draft.layout.active_tab), (1, 1));
        assert_eq!(draft.layout.tabs[1], layout.tabs[2]);
        assert!(draft.title.is_empty());
        draft.remove();
        draft.remove();
        assert_eq!((draft.index, draft.layout.active_tab), (0, 0));
        assert_eq!(draft.layout.tabs, layout.tabs[..1]);
        let mut draft = Draft::new(&layout);
        draft.select(0);
        draft.remove();
        assert_eq!(draft.layout.active_tab, 0);
        assert_eq!(draft.layout.tabs[0], layout.tabs[1]);
    }

    #[test]
    fn pins_move_to_the_group_boundary_and_moves_follow_live_pin_order() {
        let mut layout = desk();
        layout.tabs[1].pinned = true;
        let mut draft = Draft::new(&layout);
        assert!(!draft.can_move_up() && !draft.can_move_down());
        draft.select(0);
        draft.move_down();
        assert_eq!(draft.index, 2);
        assert_eq!(draft.layout.tabs[2], layout.tabs[0]);
        assert_eq!(draft.layout.tabs[1], layout.tabs[1]);
        draft.move_up();
        assert_eq!(draft.layout, layout);
        draft.toggle_pin();
        assert_eq!((draft.index, draft.layout.active_tab), (1, 0));
        assert!(draft.layout.tabs[1].pinned);
        assert!(draft.can_move_up() && !draft.can_move_down());
        draft.select(0);
        draft.toggle_pin();
        assert_eq!((draft.index, draft.layout.active_tab), (1, 1));
        assert!(!draft.layout.tabs[1].pinned);
        assert!(!draft.can_move_up() && draft.can_move_down());
    }

    #[test]
    fn an_invalid_title_blocks_mutations_and_save_until_fixed() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorkspaceStore::new(dir.path().join("workspaces.json"));
        store.save("Desk", &desk()).unwrap();
        let entry = store.entry("Desk").unwrap();
        let mut draft = Draft::new(&entry.layout);
        let ticket = draft.ticket.clone();
        for invalid in ["x".repeat(129), "a\tb".to_owned()] {
            draft.set_title(invalid.clone());
            assert_eq!(draft.title, invalid);
            assert!(draft.error().is_some());
            assert!(!draft.can_move_up() && !draft.can_move_down());
            draft.select(0);
            draft.move_up();
            draft.move_down();
            draft.remove();
            draft.toggle_pin();
            assert!(Arc::ptr_eq(&ticket, &draft.ticket));
            assert_eq!(draft.layout, entry.layout);
            assert!(draft.save(&store, "Desk", &entry).is_err());
        }
        draft.set_title("   ".into());
        assert!(draft.layout.tabs[1].title.is_none());
        assert!(draft.error().is_none());
        draft.set_title(" Split ".into());
        assert!(!draft.dirty(&entry.layout));
        assert_eq!(store.entry("Desk").unwrap(), entry);
    }

    #[test]
    fn save_preserves_the_split_and_identity_and_rejects_changed_or_recreated_layouts() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorkspaceStore::new(dir.path().join("workspaces.json"));
        store.save("Desk", &desk()).unwrap();
        let original = store.entry("Desk").unwrap();
        let mut draft = Draft::new(&original.layout);
        draft.set_title("Operations".into());
        draft.move_up();
        draft.save(&store, "Desk", &original).unwrap();
        let saved = store.entry("Desk").unwrap();
        assert_eq!(saved.identity, original.identity);
        assert_eq!(saved.layout.tabs[0].layout, original.layout.tabs[1].layout);
        assert_eq!(
            saved.layout.tabs[0].title.as_ref().unwrap().as_str(),
            "Operations"
        );
        assert_eq!(saved.layout, draft.layout);
        draft.remove();
        assert!(draft.save(&store, "Desk", &original).is_err());
        assert_eq!(store.entry("Desk").unwrap(), saved);
        store.remove("Desk", &saved).unwrap();
        store.save("Desk", &saved.layout).unwrap();
        assert!(draft.save(&store, "Desk", &saved).is_err());
        assert_eq!(store.entry("Desk").unwrap().layout, saved.layout);
    }
}
