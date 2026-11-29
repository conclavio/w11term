use crate::app::{command_palette::fuzzy::rank_names, host_groups::ssh_address};
use std::collections::{BTreeMap, BTreeSet};
use w11term::{
    options::SshOptions,
    workspace::{SavedSource, Workspace, WorkspaceStore},
};

pub(in crate::app) type Index = BTreeMap<String, Metadata>;

#[derive(Default)]
pub(in crate::app) struct Metadata {
    labels: BTreeSet<String>,
    ssh_profiles: BTreeSet<String>,
    ssh_addresses: BTreeSet<String>,
    tab_count: usize,
    pane_count: usize,
}

pub(in crate::app) fn load() -> anyhow::Result<Index> {
    Ok(WorkspaceStore::open()?
        .load()?
        .into_iter()
        .map(|(name, layout)| (name, (&layout).into()))
        .collect())
}

impl From<&Workspace> for Metadata {
    fn from(workspace: &Workspace) -> Self {
        let mut entry = Self {
            tab_count: workspace.tabs.len(),
            ..Self::default()
        };
        for tab in &workspace.tabs {
            entry
                .labels
                .extend(tab.title.iter().map(|title| title.as_str().to_owned()));
            for pane in tab.layout.panes() {
                entry.pane_count += 1;
                entry
                    .labels
                    .extend(pane.pane_name.iter().map(|name| name.as_str().to_owned()));
                entry
                    .labels
                    .extend(pane.source.profile_name().map(str::to_owned));
                entry.add_ssh_destination(&pane.source);
            }
        }
        entry
    }
}

impl Metadata {
    pub(in crate::app) fn summary(&self) -> String {
        let tabs = if self.tab_count == 1 { "tab" } else { "tabs" };
        let panes = if self.pane_count == 1 {
            "pane"
        } else {
            "panes"
        };
        format!("{} {tabs} · {} {panes}", self.tab_count, self.pane_count)
    }

    fn add_ssh_destination(&mut self, source: &SavedSource) {
        match source {
            SavedSource::SavedProfile(name)
            | SavedSource::Discovery(name)
            | SavedSource::HerdrDiscovery(name) => {
                self.ssh_profiles.insert(name.clone());
            }
            SavedSource::Startup { connection, .. } | SavedSource::Durable { connection, .. } => {
                self.add_ssh_destination(connection);
            }
            SavedSource::Ssh(ssh) => {
                self.ssh_addresses.insert(address(ssh));
            }
            _ => (),
        }
    }

    fn addresses(&self, profiles: &BTreeMap<String, SshOptions>) -> String {
        let mut addresses = String::new();
        for target in &self.ssh_addresses {
            addresses.push_str(target);
            addresses.push(' ');
        }
        for ssh in self
            .ssh_profiles
            .iter()
            .filter_map(|name| profiles.get(name))
        {
            addresses.push_str(&address(ssh));
            addresses.push(' ');
        }
        addresses
    }
}

fn address(ssh: &SshOptions) -> String {
    ssh_address(&ssh.user, &ssh.host, ssh.port)
}

pub(in crate::app) fn matching_names<'a>(
    index: &'a Index,
    profiles: &BTreeMap<String, SshOptions>,
    query: &str,
) -> Vec<&'a str> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return index.keys().map(String::as_str).collect();
    }

    let words: Vec<_> = query.split_whitespace().collect();
    let mut matches: Vec<_> = index
        .iter()
        .filter_map(|(name, metadata)| {
            let folded = name.to_lowercase();
            if folded == query {
                return Some((0, Default::default(), name.as_str()));
            }
            if folded.contains(&query) {
                return Some((1, Default::default(), name.as_str()));
            }
            let labels =
                std::iter::once(name.as_str()).chain(metadata.labels.iter().map(String::as_str));
            let rank = rank_names(labels, &metadata.addresses(profiles), &words)?;
            Some((2, rank, name.as_str()))
        })
        .collect();
    matches.sort_unstable();
    matches.into_iter().map(|(_, _, name)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use w11term::{
        pane_layout::{Axis, Layout},
        workspace::SshStartup,
    };

    #[test]
    fn empty_search_keeps_catalog_order_and_literal_name_matches_rank_first() {
        let index = BTreeMap::from([
            ("Admin console".into(), Metadata::default()),
            (
                "Audit desk".into(),
                Metadata {
                    labels: ["Console".into()].into(),
                    ..Metadata::default()
                },
            ),
            ("Console".into(), Metadata::default()),
        ]);
        let profiles = BTreeMap::new();
        assert_eq!(
            matching_names(&index, &profiles, " "),
            ["Admin console", "Audit desk", "Console"],
        );
        assert_eq!(
            matching_names(&index, &profiles, "  CoNsOlE "),
            ["Console", "Admin console", "Audit desk"],
        );
        assert_eq!(
            matching_names(&index, &profiles, "admcon"),
            ["Admin console"]
        );
        assert!(matching_names(&index, &profiles, "absent").is_empty());
    }

    #[test]
    fn searches_saved_panes_and_current_destinations_without_opening_sources() {
        let ssh: SshOptions = serde_json::from_value(json!({
            "auth": "identity",
            "identity": r"C:\private\secret-key",
            "host": "2001:db8::44",
            "port": 2223,
            "user": "remote",
        }))
        .unwrap();
        let launch =
            SshStartup::new(&ssh, "/private/secret-dir".into(), "secret-command".into()).unwrap();
        let mut split = Layout::Leaf(1);
        assert!(split.split(1, 2, Axis::Columns));
        let mut layout = Workspace::capture_panes([(&split, 1)], 0, |id| {
            Ok(if id == 1 {
                (
                    SavedSource::SavedProfile("Build remote".into()),
                    Some("Network trace log".to_owned().try_into().unwrap()),
                    None,
                )
            } else {
                (
                    SavedSource::Startup {
                        connection: Box::new(SavedSource::Ssh(Box::new(ssh.clone()))),
                        launch: launch.clone(),
                    },
                    None,
                    None,
                )
            })
        })
        .unwrap();
        layout.tabs[0].title = Some("Build dashboard".to_owned().try_into().unwrap());
        let index: Index = BTreeMap::from([("Night operations".into(), (&layout).into())]);
        assert_eq!(index["Night operations"].summary(), "1 tab · 2 panes");
        let options = serde_json::from_value(json!({
            "auth": "none",
            "host": "build.example.test",
            "port": 2290,
            "user": "ops",
        }))
        .unwrap();
        let mut profiles = BTreeMap::from([("Build remote".into(), options)]);
        for query in [
            "bdsh",
            "ntlg bdrm",
            "ops@build.example.test:2290 ntrl",
            "remote@[2001:db8::44]:2223",
        ] {
            assert_eq!(
                matching_names(&index, &profiles, query),
                ["Night operations"],
                "{query}"
            );
        }
        for query in [
            "root@build.example.test",
            "secret-command",
            "secret-key",
            "secret-dir",
        ] {
            assert!(
                matching_names(&index, &profiles, query).is_empty(),
                "{query}"
            );
        }
        profiles.get_mut("Build remote").unwrap().host = "other.example.test".into();
        assert!(matching_names(&index, &profiles, "ops@build.example.test").is_empty());
        assert_eq!(
            matching_names(&index, &profiles, "ops@other.example.test"),
            ["Night operations"]
        );
        profiles.clear();
        assert_eq!(
            matching_names(&index, &profiles, "bdrm"),
            ["Night operations"]
        );
    }
}
