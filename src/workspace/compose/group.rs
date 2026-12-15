use super::*;
use crate::options::Profiles;

impl Workspace {
    /// Snapshot the current group order as ordinary, independent SSH tabs.
    /// The workspace keeps profile references, with no link to the roster.
    pub fn from_ssh_group(catalog: &Profiles, name: &str) -> Result<Self> {
        Ok(Self {
            active_tab: 0,
            tabs: group_tabs(catalog, name, &[])?,
        })
    }

    /// Return the first appended tab's index, preserving the startup selection.
    pub fn add_ssh_group(&mut self, catalog: &Profiles, name: &str) -> Result<usize> {
        self.validate_launch_limits()?;
        self.validate()?;
        let first = self.tabs.len();
        let tabs = group_tabs(catalog, name, &self.tabs)?;
        self.tabs.extend(tabs);
        Ok(first)
    }
}

/// Stage the complete group so an unavailable member or limit never leaves a
/// partial set of tabs in the editor.
fn group_tabs(
    catalog: &Profiles,
    name: &str,
    existing: &[WorkspaceTab],
) -> Result<Vec<WorkspaceTab>> {
    let members = catalog
        .ssh_host_groups
        .get(name)
        .context("SSH host group unavailable")?;
    ensure!(
        existing.len() + members.len() <= MAX_WORKSPACE_TABS,
        "A workspace can have at most {MAX_WORKSPACE_TABS} tabs"
    );
    catalog.resolve_ssh_host_group_members(members)?;
    let occupied: BTreeSet<_> = existing
        .iter()
        .flat_map(|tab| tab.layout.panes())
        .map(|pane| pane.slot)
        .collect();
    ensure!(
        occupied.len() + members.len() <= MAX_WORKSPACE_PANES,
        "A workspace can have at most {MAX_WORKSPACE_PANES} panes"
    );

    // Use gaps in ascending order, including when imported slots are sparse.
    let available = (1..=MAX_WORKSPACE_PANES as u64).filter(|slot| !occupied.contains(slot));
    members
        .iter()
        .zip(available)
        .map(|(name, slot)| {
            let source = SavedSource::SavedProfile(name.clone());
            source.validate()?;
            Ok(WorkspaceTab {
                title: None,
                tab_color: None,
                pinned: false,
                focused: slot,
                layout: SavedLayout::Leaf(SavedPane {
                    slot,
                    source,
                    pane_name: None,
                    font_size: None,
                }),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Profiles {
        let mut catalog = Profiles::default();
        for name in ["A", "B"] {
            let options = serde_json::from_value(serde_json::json!({
                "host": "ops.test", "user": "ops", "auth": "none"
            }))
            .unwrap();
            catalog.profiles.insert(name.into(), options);
        }
        catalog
            .ssh_host_groups
            .insert("Fleet".into(), vec!["B".into(), "A".into()]);
        catalog
    }

    #[test]
    fn snapshots_membership_as_unpinned_profile_tabs_in_group_order() {
        let mut catalog = catalog();
        let layout = Workspace::from_ssh_group(&catalog, "Fleet").unwrap();
        catalog.ssh_host_groups.clear();
        let expected =
            Workspace::capture([(&Layout::Leaf(1), 1), (&Layout::Leaf(2), 2)], 0, |slot| {
                Ok(SavedSource::SavedProfile(
                    if slot == 1 { "B" } else { "A" }.into(),
                ))
            })
            .unwrap();
        assert_eq!(layout, expected);
    }

    #[test]
    fn appending_keeps_focus_and_fills_gaps_across_existing_splits() {
        let catalog = catalog();
        let mut layout = Workspace::from_ssh_group(&catalog, "Fleet").unwrap();
        let mut split = layout.tabs[0].clone();
        layout
            .split_profile_pane(
                0,
                &mut split,
                1,
                Axis::Rows,
                SavedSource::SavedProfile("Other".into()),
            )
            .unwrap();
        layout.tabs[0] = split;
        let SavedLayout::Leaf(pane) = &mut layout.tabs[1].layout else {
            unreachable!()
        };
        pane.slot = u64::MAX;
        layout.tabs[1].focused = u64::MAX;
        layout.active_tab = 1;
        let before = layout.clone();
        assert_eq!(layout.add_ssh_group(&catalog, "Fleet").unwrap(), 2);
        assert_eq!(layout.active_tab, before.active_tab);
        assert_eq!(layout.tabs[..2], before.tabs);
        assert_eq!(layout.tabs[2].focused, 2);
        assert_eq!(layout.tabs[3].focused, 4);
        layout.validate().unwrap();
    }

    #[test]
    fn missing_duplicate_or_ineligible_members_never_add_partial_groups() {
        let mut catalog = catalog();
        let mut layout = Workspace::from_ssh_group(&catalog, "Fleet").unwrap();
        let before = layout.clone();
        assert!(Workspace::from_ssh_group(&catalog, "Missing").is_err());
        catalog.profiles.get_mut("A").unwrap().durable = true;
        for members in [vec![], vec!["B", "B"], vec!["B", "Absent"], vec!["B", "A"]] {
            catalog.ssh_host_groups.insert(
                "Fleet".into(),
                members.into_iter().map(str::to_owned).collect(),
            );
            assert!(Workspace::from_ssh_group(&catalog, "Fleet").is_err());
            assert!(layout.add_ssh_group(&catalog, "Fleet").is_err());
            assert_eq!(layout, before);
        }
    }

    #[test]
    fn limits_count_the_entire_group_before_appending() {
        fn tree(start: u64, count: usize) -> Layout {
            if count == 1 {
                return Layout::Leaf(start);
            }
            let half = count / 2;
            Layout::Split {
                axis: Axis::Columns,
                ratio: 0.5,
                first: Box::new(tree(start, half)),
                second: Box::new(tree(start + half as u64, count - half)),
            }
        }

        let catalog = catalog();
        let mut tabs = Workspace::from_ssh_group(&catalog, "Fleet").unwrap();
        while tabs.tabs.len() < MAX_WORKSPACE_TABS - 1 {
            tabs.add_profile_tab(SavedSource::SavedProfile("Extra".into()))
                .unwrap();
        }
        let mut panes = Workspace::capture([(&tree(1, MAX_WORKSPACE_PANES - 1), 1)], 0, |_| {
            Ok(SavedSource::Demo)
        })
        .unwrap();
        for layout in [&mut tabs, &mut panes] {
            let before = layout.clone();
            assert!(layout.add_ssh_group(&catalog, "Fleet").is_err());
            assert_eq!(*layout, before);
        }
    }
}
