use super::*;
use w11term::search::query::Query;

impl Picker {
    pub(super) fn allows_groups(&self) -> bool {
        matches!(self.target, Target::First | Target::Tab)
    }

    pub(super) fn groups(&self) -> Vec<&str> {
        if !self.allows_groups() {
            return Vec::new();
        }
        let query = Query::names_and_details(&self.filter);
        let mut groups = Vec::new();
        for (name, members) in &self.catalog.ssh_host_groups {
            let addresses = members
                .iter()
                .filter_map(|name| self.catalog.profiles.get(name))
                .map(review::address)
                .collect::<Vec<_>>();
            let fields = std::iter::once((name, true))
                .chain(members.iter().map(|profile| (profile, true)))
                .chain(addresses.iter().map(|address| (address, false)));
            if let Some(rank) = query.rank_text_fields(fields) {
                groups.push((rank, name.as_str()));
            }
        }
        groups.sort_by_key(|(rank, _)| *rank);
        groups.into_iter().map(|(_, name)| name).collect()
    }

    pub(super) fn group_preview(&self, name: &str) -> anyhow::Result<String> {
        let members = self
            .catalog
            .ssh_host_groups
            .get(name)
            .context("SSH group unavailable")?;
        let profiles = self.catalog.resolve_ssh_host_group_members(members)?;
        let mut lines = vec![format!(
            "{} · One tab per host. Opening this workspace starts independent sessions without broadcast or group login limits.",
            review::visible_text(name)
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

    pub(super) fn check_group(&self, path: &Path, name: &str) -> anyhow::Result<()> {
        let members = self
            .catalog
            .ssh_host_groups
            .get(name)
            .context("SSH group unavailable")?;
        let current = ProfileStore::new(path.to_owned())?.catalog()?;
        anyhow::ensure!(
            current.ssh_host_groups.get(name) == Some(members)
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
            assert_eq!(picker.groups(), ["Fleet"]);
        }
        let preview = picker.group_preview("Fleet").unwrap();
        assert!(preview.contains("ops@build.test") && preview.contains("www@edge.test"));
        picker.check_group(&path, "Fleet").unwrap();
        for other in [
            json.replace("edge.test", "new.test"),
            json.replace(r#""Build","Edge""#, r#""Edge","Build""#),
        ] {
            std::fs::write(&path, other).unwrap();
            assert!(picker.check_group(&path, "Fleet").is_err());
        }
        picker.target = Target::Split(Arc::new(()));
        assert!(picker.groups().is_empty());
        picker.target = Target::Replace(Arc::new(()));
        assert!(picker.groups().is_empty());
    }
}
