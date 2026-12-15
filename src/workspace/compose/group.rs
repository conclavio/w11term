use super::*;
use crate::options::Profiles;

impl Workspace {
    /// Resolve only the requested profiles. A saved set selects names, while
    /// the parent group's order determines tab placement in previews and saves.
    pub fn ssh_tab_members(
        catalog: &Profiles,
        name: &str,
        set: Option<&str>,
    ) -> Result<Vec<String>> {
        let group = catalog
            .ssh_host_groups
            .get(name)
            .context("SSH host group unavailable")?;
        let selected = match set {
            None => group,
            Some(set) => catalog
                .ssh_recipient_sets
                .get(name)
                .and_then(|sets| sets.get(set))
                .context("SSH recipient set unavailable")?,
        };
        ensure!(
            selected.len() <= MAX_WORKSPACE_TABS,
            "A workspace can have at most {MAX_WORKSPACE_TABS} tabs"
        );
        catalog.resolve_ssh_host_group_members(selected)?;
        ensure!(
            selected.iter().all(|member| !member.trim().is_empty()),
            "Missing profile name"
        );
        if set.is_none() {
            return Ok(group.clone());
        }

        // An entry in the set must occur exactly once in the parent group.
        // An unrelated profile may have been removed or become ineligible.
        let mut seen: BTreeMap<_, _> = selected.iter().map(|name| (name.as_str(), false)).collect();
        let mut members = Vec::with_capacity(selected.len());
        for member in group {
            if let Some(found) = seen.get_mut(member.as_str()) {
                ensure!(
                    !*found,
                    "A selected profile appears twice in the SSH host group"
                );
                *found = true;
                members.push(member.clone());
            }
        }
        ensure!(
            members.len() == selected.len(),
            "A selected profile is no longer in the SSH host group"
        );
        Ok(members)
    }

    /// Snapshot the current group order as ordinary, independent SSH tabs.
    /// The workspace keeps profile references, with no link to the roster.
    pub fn from_ssh_group(catalog: &Profiles, name: &str, set: Option<&str>) -> Result<Self> {
        Ok(Self {
            active_tab: 0,
            tabs: group_tabs(Self::ssh_tab_members(catalog, name, set)?, &[])?,
        })
    }

    /// Return the first appended tab's index, preserving the startup selection.
    pub fn add_ssh_group(
        &mut self,
        catalog: &Profiles,
        name: &str,
        set: Option<&str>,
    ) -> Result<usize> {
        self.validate_launch_limits()?;
        self.validate()?;
        let first = self.tabs.len();
        let tabs = group_tabs(Self::ssh_tab_members(catalog, name, set)?, &self.tabs)?;
        self.tabs.extend(tabs);
        Ok(first)
    }
}

/// Stage the complete group so an unavailable member or limit never leaves a
/// partial set of tabs in the editor.
fn group_tabs(members: Vec<String>, existing: &[WorkspaceTab]) -> Result<Vec<WorkspaceTab>> {
    ensure!(
        existing.len() + members.len() <= MAX_WORKSPACE_TABS,
        "A workspace can have at most {MAX_WORKSPACE_TABS} tabs"
    );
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
    Ok(members
        .into_iter()
        .zip(available)
        .map(|(name, slot)| WorkspaceTab {
            title: None,
            tab_color: None,
            pinned: false,
            focused: slot,
            layout: SavedLayout::Leaf(SavedPane {
                slot,
                source: SavedSource::SavedProfile(name),
                pane_name: None,
                font_size: None,
            }),
        })
        .collect())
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
        let layout = Workspace::from_ssh_group(&catalog, "Fleet", None).unwrap();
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
        let mut layout = Workspace::from_ssh_group(&catalog, "Fleet", None).unwrap();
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
        assert_eq!(layout.add_ssh_group(&catalog, "Fleet", None).unwrap(), 2);
        assert_eq!(layout.active_tab, before.active_tab);
        assert_eq!(layout.tabs[..2], before.tabs);
        assert_eq!(layout.tabs[2].focused, 2);
        assert_eq!(layout.tabs[3].focused, 4);
        layout.validate().unwrap();
    }

    #[test]
    fn missing_duplicate_or_ineligible_members_never_add_partial_groups() {
        let mut catalog = catalog();
        let mut layout = Workspace::from_ssh_group(&catalog, "Fleet", None).unwrap();
        let before = layout.clone();
        assert!(Workspace::from_ssh_group(&catalog, "Missing", None).is_err());
        catalog.profiles.get_mut("A").unwrap().durable = true;
        for members in [vec![], vec!["B", "B"], vec!["B", "Absent"], vec!["B", "A"]] {
            catalog.ssh_host_groups.insert(
                "Fleet".into(),
                members.into_iter().map(str::to_owned).collect(),
            );
            assert!(Workspace::from_ssh_group(&catalog, "Fleet", None).is_err());
            assert!(layout.add_ssh_group(&catalog, "Fleet", None).is_err());
            assert_eq!(layout, before);
        }
    }

    fn recipient_set(catalog: &mut Profiles, members: &[&str]) {
        catalog
            .ssh_recipient_sets
            .entry("Fleet".into())
            .or_default()
            .insert(
                "Canary".into(),
                members.iter().map(|name| (*name).to_owned()).collect(),
            );
    }

    #[test]
    fn recipient_sets_skip_unselected_missing_profiles_and_follow_group_order() {
        let mut catalog = catalog();
        catalog
            .ssh_host_groups
            .get_mut("Fleet")
            .unwrap()
            .insert(1, "Gone".into());
        recipient_set(&mut catalog, &["A", "B"]);
        let set = Some("Canary");
        assert!(Workspace::ssh_tab_members(&catalog, "Fleet", None).is_err());
        assert_eq!(
            Workspace::ssh_tab_members(&catalog, "Fleet", set).unwrap(),
            ["B", "A"]
        );
        let mut workspace = Workspace::from_ssh_group(&catalog, "Fleet", set).unwrap();
        recipient_set(&mut catalog, &["B"]);
        assert_eq!(workspace.add_ssh_group(&catalog, "Fleet", set).unwrap(), 2);
        let names: Vec<_> = workspace
            .tabs
            .iter()
            .flat_map(|tab| tab.layout.panes())
            .map(|pane| pane.source.profile_name().unwrap())
            .collect();
        assert_eq!(names, ["B", "A", "B"]);
    }

    #[test]
    fn invalid_or_ambiguous_recipient_sets_leave_the_workspace_unchanged() {
        let mut catalog = catalog();
        let mut workspace = Workspace::from_ssh_group(&catalog, "Fleet", None).unwrap();
        let before = workspace.clone();
        assert!(Workspace::ssh_tab_members(&catalog, "Fleet", Some("Missing")).is_err());
        recipient_set(&mut catalog, &["B", "B"]);
        assert!(Workspace::ssh_tab_members(&catalog, "Fleet", Some("Canary")).is_err());
        catalog
            .ssh_host_groups
            .insert("Fleet".into(), vec!["B".into(), "B".into(), "Gone".into()]);
        for members in [vec![], vec!["A"], vec!["Gone"], vec!["B"], vec!["A", "B"]] {
            recipient_set(&mut catalog, &members);
            assert!(Workspace::ssh_tab_members(&catalog, "Fleet", Some("Canary")).is_err());
            assert!(
                workspace
                    .add_ssh_group(&catalog, "Fleet", Some("Canary"))
                    .is_err()
            );
            assert_eq!(workspace, before);
        }
    }

    #[test]
    fn tab_limit_applies_to_selected_members_only() {
        let mut catalog = catalog();
        let options = catalog.profiles["A"].clone();
        let group: Vec<_> = (0..=MAX_WORKSPACE_TABS)
            .map(|i| format!("Node {i}"))
            .collect();
        for member in &group {
            catalog.profiles.insert(member.clone(), options.clone());
        }
        catalog
            .ssh_host_groups
            .insert("Fleet".into(), group.clone());
        catalog
            .ssh_recipient_sets
            .insert("Fleet".into(), [("All".into(), group)].into());
        assert!(Workspace::ssh_tab_members(&catalog, "Fleet", Some("All")).is_err());
        recipient_set(&mut catalog, &["Node 1"]);
        let workspace = Workspace::from_ssh_group(&catalog, "Fleet", Some("Canary")).unwrap();
        assert_eq!(workspace.tabs.len(), 1);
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
        let mut tabs = Workspace::from_ssh_group(&catalog, "Fleet", None).unwrap();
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
            assert!(layout.add_ssh_group(&catalog, "Fleet", None).is_err());
            assert_eq!(*layout, before);
        }
    }
}
