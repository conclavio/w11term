use super::*;

mod arrangement;
mod group;
mod local;
mod split;

impl Workspace {
    /// Append a tab to the recipe without changing the startup tab or launching
    /// a session. Returns the new tab's zero-based index for the editor.
    pub fn add_profile_tab(&mut self, source: SavedSource) -> Result<usize> {
        let index = self.tabs.len();
        ensure!(
            index < MAX_WORKSPACE_TABS,
            "A workspace can have at most {MAX_WORKSPACE_TABS} tabs"
        );
        let pane = self.new_profile_pane(source)?;
        self.tabs.push(WorkspaceTab {
            title: None,
            tab_color: None,
            pinned: false,
            focused: pane.slot,
            layout: SavedLayout::Leaf(pane),
        });
        Ok(index)
    }

    fn new_profile_pane(&self, source: SavedSource) -> Result<SavedPane> {
        ensure!(
            matches!(
                source,
                SavedSource::SavedProfile(_) | SavedSource::Local { .. }
            ),
            "Choose an SSH or local profile"
        );
        source.validate()?;
        self.validate_launch_limits()?;
        self.validate()?;

        // Slots span all tabs. Fill the first gap even if an imported slot is u64::MAX.
        let occupied: BTreeSet<_> = self
            .tabs
            .iter()
            .flat_map(|tab| tab.layout.panes())
            .map(|pane| pane.slot)
            .collect();
        ensure!(
            occupied.len() < MAX_WORKSPACE_PANES,
            "A workspace can have at most {MAX_WORKSPACE_PANES} panes"
        );
        let mut slot = 1;
        while occupied.contains(&slot) {
            slot += 1;
        }
        Ok(SavedPane {
            slot,
            source,
            pane_name: None,
            font_size: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(slot: u64) -> WorkspaceTab {
        WorkspaceTab {
            title: None,
            tab_color: None,
            pinned: true,
            focused: slot,
            layout: SavedLayout::Leaf(SavedPane {
                slot,
                source: SavedSource::Demo,
                pane_name: None,
                font_size: Some(14.0),
            }),
        }
    }

    fn split(first: SavedLayout, second: SavedLayout) -> SavedLayout {
        SavedLayout::Split {
            axis: Axis::Columns,
            ratio: 0.5,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    fn ssh() -> SavedSource {
        SavedSource::SavedProfile("Unconfigured".into())
    }

    fn rejected(workspace: &mut Workspace, source: SavedSource) {
        let before = workspace.clone();
        assert!(workspace.add_profile_tab(source).is_err());
        assert_eq!(*workspace, before);
    }

    #[test]
    fn append_preserves_focus_and_fills_the_first_gap_across_tabs() {
        let mut workspace = Workspace {
            active_tab: 1,
            tabs: vec![tab(2), tab(u64::MAX)],
        };
        workspace.tabs[1].layout = split(tab(1).layout, tab(u64::MAX).layout);
        let before = workspace.clone();
        assert_eq!(workspace.add_profile_tab(ssh()).unwrap(), 2);
        assert_eq!(workspace.active_tab, before.active_tab);
        assert_eq!(workspace.tabs[..2], before.tabs);
        assert_eq!(
            workspace.tabs[2],
            WorkspaceTab {
                title: None,
                tab_color: None,
                pinned: false,
                focused: 3,
                layout: SavedLayout::Leaf(SavedPane {
                    slot: 3,
                    source: ssh(),
                    pane_name: None,
                    font_size: None,
                }),
            }
        );

        // Missing SSH references remain repairable while editing the recipe.
        let local = SavedSource::Local {
            name: Some("Console".into()),
            shell: serde_json::from_value(serde_json::json!({"executable":"cmd.exe"})).unwrap(),
        };
        assert_eq!(workspace.add_profile_tab(local.clone()).unwrap(), 3);
        assert_eq!(
            workspace.tabs[3].layout.panes().next().unwrap().source,
            local
        );
        assert_eq!(workspace.tabs[3].focused, 4);
        assert_eq!(workspace.active_tab, 1);
        assert!(workspace.resolve_sources(&BTreeMap::new()).is_err());
    }

    #[test]
    fn append_rejects_invalid_or_non_profile_sources_without_changes() {
        let mut workspace = Workspace {
            active_tab: 0,
            tabs: vec![tab(1)],
        };
        rejected(&mut workspace, SavedSource::Demo);
        rejected(&mut workspace, SavedSource::Discovery("Host".into()));
        rejected(&mut workspace, SavedSource::SavedProfile(" ".into()));
        rejected(
            &mut workspace,
            SavedSource::Local {
                name: None,
                shell: serde_json::from_value(serde_json::json!({
                    "executable": "cmd.exe",
                    "cwd": "relative"
                }))
                .unwrap(),
            },
        );
    }

    #[test]
    fn append_enforces_tab_pane_and_depth_limits() {
        fn tree(start: u64, count: usize) -> SavedLayout {
            if count == 1 {
                return tab(start).layout;
            }
            let half = count / 2;
            split(tree(start, half), tree(start + half as u64, count - half))
        }

        let mut workspace = Workspace {
            active_tab: 0,
            tabs: (1..MAX_WORKSPACE_TABS as u64).map(tab).collect(),
        };
        workspace.add_profile_tab(ssh()).unwrap();
        rejected(&mut workspace, ssh());

        workspace.tabs = vec![tab(10)];
        workspace.tabs[0].layout = tree(10, MAX_WORKSPACE_PANES - 1);
        workspace.add_profile_tab(ssh()).unwrap();
        rejected(&mut workspace, ssh());

        workspace.tabs = vec![tab(1)];
        workspace.tabs[0].layout = (2..=MAX_DEPTH as u64 + 2)
            .fold(tab(1).layout, |tree, slot| split(tree, tab(slot).layout));
        rejected(&mut workspace, ssh());
    }
}
