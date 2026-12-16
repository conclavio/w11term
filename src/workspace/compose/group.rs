use super::*;
use crate::options::Profiles;
use crate::pane_layout::Arrangement;

impl Workspace {
    /// Resolve only the requested profiles. A saved set selects names, while
    /// the parent group's order determines tab placement in previews and saves.
    pub fn ssh_tab_members(
        catalog: &Profiles,
        name: &str,
        set: Option<&str>,
        arrangement: Option<Arrangement>,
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
        check_capacity(&[], selected.len(), arrangement)?;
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

    /// Snapshot profile names in group order, either as independent tabs or as
    /// panes in one tab. No live link to the SSH roster is kept.
    pub fn from_ssh_group(
        catalog: &Profiles,
        name: &str,
        set: Option<&str>,
        arrangement: Option<Arrangement>,
    ) -> Result<Self> {
        let members = Self::ssh_tab_members(catalog, name, set, arrangement)?;
        Ok(Self {
            active_tab: 0,
            tabs: group_tabs(members, &[], arrangement),
        })
    }

    /// Check the same tab and pane limits used when applying a reviewed group.
    pub fn check_ssh_group_capacity(
        &self,
        member_count: usize,
        arrangement: Option<Arrangement>,
    ) -> Result<()> {
        check_capacity(&self.tabs, member_count, arrangement)
    }

    /// Return the first appended tab's index, preserving the startup selection.
    pub fn add_ssh_group(
        &mut self,
        catalog: &Profiles,
        name: &str,
        set: Option<&str>,
        arrangement: Option<Arrangement>,
    ) -> Result<usize> {
        let members = Self::ssh_tab_members(catalog, name, set, arrangement)?;
        self.check_ssh_group_capacity(members.len(), arrangement)?;
        self.validate()?;
        let first = self.tabs.len();
        let tabs = group_tabs(members, &self.tabs, arrangement);
        self.tabs.extend(tabs);
        Ok(first)
    }
}

fn check_capacity(
    existing: &[WorkspaceTab],
    member_count: usize,
    arrangement: Option<Arrangement>,
) -> Result<()> {
    ensure!(member_count > 0, "Choose at least one SSH profile");
    let tabs = if arrangement.is_some() {
        1
    } else {
        member_count
    };
    let free_tabs = MAX_WORKSPACE_TABS.saturating_sub(existing.len());
    ensure!(
        tabs <= free_tabs,
        "This workspace would exceed {MAX_WORKSPACE_TABS} tabs ({tabs} needed, {free_tabs} available)."
    );
    let used = existing
        .iter()
        .flat_map(|tab| tab.layout.panes())
        .take(MAX_WORKSPACE_PANES)
        .count();
    let free_panes = MAX_WORKSPACE_PANES - used;
    ensure!(
        member_count <= free_panes,
        "This workspace would exceed {MAX_WORKSPACE_PANES} panes ({member_count} needed, {free_panes} available)."
    );
    Ok(())
}

/// The caller has checked capacity and validated the existing layout.
fn group_tabs(
    members: Vec<String>,
    existing: &[WorkspaceTab],
    arrangement: Option<Arrangement>,
) -> Vec<WorkspaceTab> {
    let occupied: BTreeSet<_> = existing
        .iter()
        .flat_map(|tab| tab.layout.panes())
        .map(|pane| pane.slot)
        .collect();
    // Use gaps in ascending order, including when imported slots are sparse.
    let slots: Vec<_> = (1..=MAX_WORKSPACE_PANES as u64)
        .filter(|slot| !occupied.contains(slot))
        .take(members.len())
        .collect();
    let panes = members
        .into_iter()
        .zip(slots.iter().copied())
        .map(|(name, slot)| SavedPane {
            slot,
            source: SavedSource::SavedProfile(name),
            pane_name: None,
            font_size: None,
        });
    let tab = |focused, layout| WorkspaceTab {
        title: None,
        tab_color: None,
        pinned: false,
        focused,
        layout,
    };
    if let Some(preset) = arrangement {
        let plan = preset.layout(&slots);
        let mut leaves = panes.map(|pane| Box::new(SavedLayout::Leaf(pane)));
        vec![tab(
            slots[0],
            *super::arrangement::assemble(plan, &mut leaves),
        )]
    } else {
        panes
            .map(|pane| tab(pane.slot, SavedLayout::Leaf(pane)))
            .collect()
    }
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
        let layout = Workspace::from_ssh_group(&catalog, "Fleet", None, None).unwrap();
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
        let mut layout = Workspace::from_ssh_group(&catalog, "Fleet", None, None).unwrap();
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
        assert_eq!(
            layout.add_ssh_group(&catalog, "Fleet", None, None).unwrap(),
            2
        );
        assert_eq!(layout.active_tab, before.active_tab);
        assert_eq!(layout.tabs[..2], before.tabs);
        assert_eq!(layout.tabs[2].focused, 2);
        assert_eq!(layout.tabs[3].focused, 4);
        layout.validate().unwrap();

        let mut packed = before.clone();
        let index = packed
            .add_ssh_group(&catalog, "Fleet", None, Some(Arrangement::Rows))
            .unwrap();
        assert_eq!(index, 2);
        assert_eq!(packed.tabs.len(), 3);
        assert_eq!(packed.tabs[..index], before.tabs);
        assert_eq!(packed.active_tab, before.active_tab);
        assert_eq!(packed.tabs[index].focused, 2);
        let slots: Vec<_> = packed.tabs[index]
            .layout
            .panes()
            .map(|pane| pane.slot)
            .collect();
        assert_eq!(slots, [2, 4]);
        packed.validate().unwrap();
    }

    #[test]
    fn missing_duplicate_or_ineligible_members_never_add_partial_groups() {
        let mut catalog = catalog();
        let mut layout = Workspace::from_ssh_group(&catalog, "Fleet", None, None).unwrap();
        let before = layout.clone();
        assert!(Workspace::from_ssh_group(&catalog, "Missing", None, None).is_err());
        catalog.profiles.get_mut("A").unwrap().durable = true;
        for members in [vec![], vec!["B", "B"], vec!["B", "Absent"], vec!["B", "A"]] {
            catalog.ssh_host_groups.insert(
                "Fleet".into(),
                members.into_iter().map(str::to_owned).collect(),
            );
            assert!(Workspace::from_ssh_group(&catalog, "Fleet", None, None).is_err());
            assert!(layout.add_ssh_group(&catalog, "Fleet", None, None).is_err());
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
        assert!(Workspace::ssh_tab_members(&catalog, "Fleet", None, None).is_err());
        assert_eq!(
            Workspace::ssh_tab_members(&catalog, "Fleet", set, None).unwrap(),
            ["B", "A"]
        );
        let mut workspace = Workspace::from_ssh_group(&catalog, "Fleet", set, None).unwrap();
        let packed =
            Workspace::from_ssh_group(&catalog, "Fleet", set, Some(Arrangement::Columns)).unwrap();
        assert_eq!(packed.tabs.len(), 1);
        assert!(
            packed.tabs[0]
                .layout
                .panes()
                .eq(workspace.tabs.iter().flat_map(|tab| tab.layout.panes()))
        );
        recipient_set(&mut catalog, &["B"]);
        assert_eq!(
            workspace
                .add_ssh_group(&catalog, "Fleet", set, None)
                .unwrap(),
            2
        );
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
        let mut workspace = Workspace::from_ssh_group(&catalog, "Fleet", None, None).unwrap();
        let before = workspace.clone();
        assert!(Workspace::ssh_tab_members(&catalog, "Fleet", Some("Missing"), None).is_err());
        recipient_set(&mut catalog, &["B", "B"]);
        assert!(Workspace::ssh_tab_members(&catalog, "Fleet", Some("Canary"), None).is_err());
        catalog
            .ssh_host_groups
            .insert("Fleet".into(), vec!["B".into(), "B".into(), "Gone".into()]);
        for members in [vec![], vec!["A"], vec!["Gone"], vec!["B"], vec!["A", "B"]] {
            recipient_set(&mut catalog, &members);
            assert!(Workspace::ssh_tab_members(&catalog, "Fleet", Some("Canary"), None).is_err());
            assert!(
                workspace
                    .add_ssh_group(&catalog, "Fleet", Some("Canary"), None)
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
        assert!(Workspace::ssh_tab_members(&catalog, "Fleet", Some("All"), None).is_err());
        recipient_set(&mut catalog, &["Node 1"]);
        let workspace = Workspace::from_ssh_group(&catalog, "Fleet", Some("Canary"), None).unwrap();
        assert_eq!(workspace.tabs.len(), 1);
    }

    #[test]
    fn split_groups_can_fill_one_tab_up_to_the_workspace_pane_limit() {
        let mut catalog = catalog();
        let options = catalog.profiles["A"].clone();
        let names: Vec<_> = (1..=MAX_WORKSPACE_PANES)
            .rev()
            .map(|id| format!("Node {id}"))
            .collect();
        for name in &names {
            catalog.profiles.insert(name.clone(), options.clone());
        }
        catalog
            .ssh_host_groups
            .insert("Fleet".into(), names.clone());
        assert!(Workspace::from_ssh_group(&catalog, "Fleet", None, None).is_err());
        for preset in [Arrangement::Grid, Arrangement::Columns, Arrangement::Rows] {
            let mut layout =
                Workspace::from_ssh_group(&catalog, "Fleet", None, Some(preset)).unwrap();
            layout.validate().unwrap();
            assert_eq!(layout.active_tab, 0);
            assert_eq!(layout.tabs.len(), 1);
            let tab = &mut layout.tabs[0];
            assert!(!tab.pinned && tab.title.is_none() && tab.tab_color.is_none());
            assert_eq!(tab.focused, 1);
            assert!(!tab.layout.arrange(preset));
            assert!(
                tab.layout
                    .panes()
                    .map(|p| p.source.profile_name().unwrap())
                    .eq(names.iter().map(String::as_str))
            );
            assert!(layout.check_ssh_group_capacity(1, Some(preset)).is_err());
        }
        catalog
            .ssh_host_groups
            .get_mut("Fleet")
            .unwrap()
            .push("A".into());
        assert!(
            Workspace::ssh_tab_members(&catalog, "Fleet", None, Some(Arrangement::Grid)).is_err()
        );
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
        let mut tabs = Workspace::from_ssh_group(&catalog, "Fleet", None, None).unwrap();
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
            let preflight = layout.check_ssh_group_capacity(2, None).unwrap_err();
            let error = layout
                .add_ssh_group(&catalog, "Fleet", None, None)
                .unwrap_err();
            assert_eq!(preflight.to_string(), error.to_string());
            assert_eq!(*layout, before);
        }
        let grid = Some(Arrangement::Grid);
        tabs.check_ssh_group_capacity(2, grid).unwrap();
        tabs.add_ssh_group(&catalog, "Fleet", None, grid).unwrap();
        assert_eq!(tabs.tabs.len(), MAX_WORKSPACE_TABS);
        assert!(tabs.check_ssh_group_capacity(1, grid).is_err());
        let before = panes.clone();
        assert!(panes.add_ssh_group(&catalog, "Fleet", None, grid).is_err());
        assert_eq!(panes, before);
        panes.check_ssh_group_capacity(1, grid).unwrap();
        assert!(panes.check_ssh_group_capacity(usize::MAX, grid).is_err());
        assert!(panes.check_ssh_group_capacity(0, None).is_err());
    }
}
