use super::*;
use w11term::search::query::Query;

impl Picker {
    pub(super) fn allows_groups(&self) -> bool {
        matches!(self.target, Target::First | Target::Tab)
    }

    pub(super) fn groups(&self) -> Vec<(&str, Option<&str>)> {
        if !self.allows_groups() {
            return Vec::new();
        }
        let query = Query::names_and_details(&self.filter);
        let mut groups = Vec::new();
        for (name, members) in &self.catalog.ssh_host_groups {
            let sets = self
                .catalog
                .ssh_recipient_sets
                .get(name)
                .into_iter()
                .flatten()
                .map(|(label, list)| (Some(label.as_str()), list));
            for (set, selected) in std::iter::once((None, members)).chain(sets) {
                let addresses = selected
                    .iter()
                    .filter_map(|name| self.catalog.profiles.get(name))
                    .map(review::address)
                    .collect::<Vec<_>>();
                let fields = std::iter::once((name.as_str(), true))
                    .chain(set.map(|label| (label, true)))
                    .chain(selected.iter().map(|profile| (profile.as_str(), true)))
                    .chain(addresses.iter().map(|address| (address.as_str(), false)));
                if let Some(rank) = query.rank_text_fields(fields) {
                    groups.push((rank, (name.as_str(), set)));
                }
            }
        }
        groups.sort_by_key(|(rank, _)| *rank);
        groups.into_iter().map(|(_, name)| name).collect()
    }

    pub(super) fn group_count(&self, name: &str, set: Option<&str>) -> usize {
        match set {
            Some(label) => self.catalog.ssh_recipient_sets[name][label].len(),
            None => self.catalog.ssh_host_groups[name].len(),
        }
    }

    pub(super) fn group_label(name: &str, set: Option<&str>) -> String {
        let group = review::visible_text(name);
        match set {
            Some(label) => format!("{group} / {}", review::visible_text(label)),
            None => group,
        }
    }

    pub(super) fn group_controls(&self, click: impl Fn(Event) -> Callback<()>) -> View {
        let Some(choice @ Selection::Group(name, set, current)) = &self.selected else {
            return View::empty();
        };
        let count = self.group_count(name, set.as_deref());
        if count < 2 {
            return View::empty();
        }
        let choices = [
            ("Tabs", "One tab per host", None),
            ("Grid", "One tab with a grid", Some(Arrangement::Grid)),
            (
                "Columns",
                "One tab with columns",
                Some(Arrangement::Columns),
            ),
            ("Rows", "One tab with rows", Some(Arrangement::Rows)),
        ];
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .keyed_children(
                choices
                    .into_iter()
                    .filter(|(_, _, preset)| count > 2 || *preset != Some(Arrangement::Grid))
                    .map(|(label, name, preset)| {
                        KeyedView::new(
                            label,
                            Button::new()
                                .automation_name(name)
                                .style(if *current == preset {
                                    ButtonStyle::Accent
                                } else {
                                    ButtonStyle::Default
                                })
                                .on_click(click(Event::Arrange(choice.clone(), preset)))
                                .content(label)
                                .tooltip_with(title_tools::below(name)),
                        )
                    }),
            )
    }

    pub(super) fn group_preview(
        &self,
        name: &str,
        set: Option<&str>,
        preset: Option<Arrangement>,
        existing: Option<&Workspace>,
    ) -> anyhow::Result<String> {
        let members = Workspace::ssh_tab_members(&self.catalog, name, set, preset)?;
        if let Some(layout) = existing {
            layout.check_ssh_group_capacity(members.len(), preset)?;
        }
        let profiles = self.catalog.resolve_ssh_host_group_members(&members)?;
        let layout = match preset {
            None => "One tab per host.".to_owned(),
            Some(preset) => {
                let shape = match preset {
                    Arrangement::Grid => "a grid",
                    Arrangement::Columns => "columns",
                    Arrangement::Rows => "rows",
                };
                format!("One tab with {} panes in {shape}.", members.len())
            }
        };
        let mut lines = vec![format!(
            "{} · {layout} Opening this workspace starts independent sessions without broadcast or group login limits.",
            Self::group_label(name, set)
        )];
        for (member, ssh) in members.iter().zip(profiles) {
            lines.push(format!(
                "{} · {}",
                review::visible_text(member),
                review::visible_text(&review::address(ssh))
            ));
        }
        Ok(lines.join("\n"))
    }

    pub(super) fn check_group(
        &self,
        path: &Path,
        name: &str,
        set: Option<&str>,
        preset: Option<Arrangement>,
    ) -> anyhow::Result<()> {
        let members = Workspace::ssh_tab_members(&self.catalog, name, set, preset)?;
        let current = ProfileStore::new(path.to_owned())?.catalog()?;
        anyhow::ensure!(
            current.ssh_host_groups.get(name) == self.catalog.ssh_host_groups.get(name)
                && set.is_none_or(|label| current
                    .ssh_recipient_sets
                    .get(name)
                    .and_then(|sets| sets.get(label))
                    == self
                        .catalog
                        .ssh_recipient_sets
                        .get(name)
                        .and_then(|sets| sets.get(label)))
                && members
                    .iter()
                    .all(|member| current.ssh_host_group_member(member)
                        == self.catalog.ssh_host_group_member(member)),
            "The SSH group or one of its profiles changed. Reopen the picker and review it again."
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_matches_do_not_filter_members_or_offer_a_group_for_one_pane() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        let json = r#"{
            "profiles":{
                "Build":{"host":"build.test","user":"ops","auth":"none"},
                "Edge":{"host":"edge.test","user":"www","auth":"none"}
            },
            "ssh_host_groups":{"Fleet":["Build","Edge"]}
        }"#;
        std::fs::write(&path, json).unwrap();
        let mut picker = Picker::load(Target::First, &path, BTreeMap::new()).unwrap();
        for search in ["flt", "Build", "www@edge.test"] {
            picker.filter = search.into();
            assert_eq!(picker.groups(), [("Fleet", None)]);
        }
        let preview = picker.group_preview("Fleet", None, None, None).unwrap();
        assert!(preview.contains("ops@build.test") && preview.contains("www@edge.test"));
        picker.check_group(&path, "Fleet", None, None).unwrap();
        for other in [
            json.replace("edge.test", "new.test"),
            json.replace(r#""Build","Edge""#, r#""Edge","Build""#),
        ] {
            std::fs::write(&path, other).unwrap();
            assert!(picker.check_group(&path, "Fleet", None, None).is_err());
        }
        picker.target = Target::Split(Arc::new(()));
        assert!(picker.groups().is_empty());
        picker.target = Target::Replace(Arc::new(()));
        assert!(picker.groups().is_empty());
    }

    #[test]
    fn confirmation_is_bound_to_the_reviewed_layout_and_tab_budget() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        std::fs::write(
            &path,
            r#"{
            "profiles":{
                "Build":{"host":"build.test","user":"ops","auth":"none"},
                "Edge":{"host":"edge.test","user":"www","auth":"none"}
            },
            "ssh_host_groups":{"Fleet":["Build","Edge"]}
        }"#,
        )
        .unwrap();
        let mut picker = Picker::load(Target::First, &path, BTreeMap::new()).unwrap();
        let tabs = Selection::Group("Fleet".into(), None, None);
        let columns = Some(Arrangement::Columns);
        picker.edit(Event::Choose(tabs.clone()));
        picker.edit(Event::Arrange(tabs.clone(), columns));
        assert!(picker.first_layout(&path, &tabs).unwrap().is_none());
        assert!(matches!(
            picker.edit(Event::Arrange(tabs, None)),
            Outcome::Ignored
        ));
        let choice = picker.selected.as_ref().unwrap();
        let mut layout = picker.first_layout(&path, choice).unwrap().unwrap();
        assert_eq!(layout.tabs.len(), 1);
        assert_eq!(layout.tabs[0].layout.pane_count(), 2);
        for _ in 1..w11term::workspace::MAX_WORKSPACE_TABS - 1 {
            layout
                .add_profile_tab(SavedSource::SavedProfile("Build".into()))
                .unwrap();
        }
        assert!(
            picker
                .group_preview("Fleet", None, None, Some(&layout))
                .is_err()
        );
        assert!(
            picker
                .group_preview("Fleet", None, columns, Some(&layout))
                .unwrap()
                .contains("2 panes in columns")
        );
    }

    #[test]
    fn recipient_search_and_review_only_use_selected_hosts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        let json = r#"{
            "profiles":{
                "Build":{"host":"build.test","user":"ops","auth":"none"},
                "Edge":{"host":"edge.test","user":"www","auth":"none"}
            },
            "ssh_host_groups":{"Fleet":["Build","Edge"]},
            "ssh_recipient_sets":{"Fleet":{"Canaries":["Edge"]}}
        }"#;
        std::fs::write(&path, json).unwrap();
        let mut picker = Picker::load(Target::Tab, &path, BTreeMap::new()).unwrap();
        let set = Some("Canaries");
        picker.filter = "ops@build.test".into();
        assert_eq!(picker.groups(), [("Fleet", None)]);
        picker.filter = "canaries".into();
        assert_eq!(picker.groups(), [("Fleet", set)]);
        let preview = picker.group_preview("Fleet", set, None, None).unwrap();
        assert!(preview.contains("www@edge.test") && !preview.contains("ops@build.test"));
        std::fs::write(&path, json.replace("build.test", "moved.test")).unwrap();
        picker.check_group(&path, "Fleet", set, None).unwrap();
        for other in [
            json.replace("edge.test", "moved.test"),
            json.replace("Canaries", "Other"),
            json.replace(r#"["Edge"]"#, r#"["Build"]"#),
        ] {
            std::fs::write(&path, other).unwrap();
            assert!(picker.check_group(&path, "Fleet", set, None).is_err());
        }
    }
}
