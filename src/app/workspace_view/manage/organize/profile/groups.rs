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

    pub(super) fn group_preview(&self, name: &str, set: Option<&str>) -> anyhow::Result<String> {
        let members = Workspace::ssh_tab_members(&self.catalog, name, set)?;
        let profiles = self.catalog.resolve_ssh_host_group_members(&members)?;
        let mut lines = vec![format!(
            "{} · One tab per host. Opening this workspace starts independent sessions without broadcast or group login limits.",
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
    ) -> anyhow::Result<()> {
        let members = Workspace::ssh_tab_members(&self.catalog, name, set)?;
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
        let preview = picker.group_preview("Fleet", None).unwrap();
        assert!(preview.contains("ops@build.test") && preview.contains("www@edge.test"));
        picker.check_group(&path, "Fleet", None).unwrap();
        for other in [
            json.replace("edge.test", "new.test"),
            json.replace(r#""Build","Edge""#, r#""Edge","Build""#),
        ] {
            std::fs::write(&path, other).unwrap();
            assert!(picker.check_group(&path, "Fleet", None).is_err());
        }
        picker.target = Target::Split(Arc::new(()));
        assert!(picker.groups().is_empty());
        picker.target = Target::Replace(Arc::new(()));
        assert!(picker.groups().is_empty());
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
        let preview = picker.group_preview("Fleet", set).unwrap();
        assert!(preview.contains("www@edge.test") && !preview.contains("ops@build.test"));
        std::fs::write(&path, json.replace("build.test", "moved.test")).unwrap();
        picker.check_group(&path, "Fleet", set).unwrap();
        for other in [
            json.replace("edge.test", "moved.test"),
            json.replace("Canaries", "Other"),
            json.replace(r#"["Edge"]"#, r#"["Build"]"#),
        ] {
            std::fs::write(&path, other).unwrap();
            assert!(picker.check_group(&path, "Fleet", set).is_err());
        }
    }
}
