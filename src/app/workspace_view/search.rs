use crate::app::{command_palette::query::Query, host_groups::ssh_address};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};
use w11term::{
    options::{Profiles, SshOptions},
    workspace::{SavedSource, Workspace, WorkspaceIdentity, WorkspaceStore},
};

pub(in crate::app) type Index = BTreeMap<String, Metadata>;

pub(in crate::app) struct Metadata {
    identity: WorkspaceIdentity,
    labels: BTreeSet<String>,
    ssh_profiles: BTreeSet<String>,
    ssh_addresses: BTreeSet<String>,
    tab_count: usize,
    pane_count: usize,
}

pub(in crate::app) fn load() -> anyhow::Result<Index> {
    Ok(WorkspaceStore::open()?
        .entries()?
        .into_iter()
        .map(|(name, entry)| (name, Metadata::new(entry.identity, &entry.layout)))
        .collect())
}

impl Metadata {
    pub(super) fn new(identity: WorkspaceIdentity, workspace: &Workspace) -> Self {
        let mut entry = Self {
            identity,
            labels: BTreeSet::new(),
            ssh_profiles: BTreeSet::new(),
            ssh_addresses: BTreeSet::new(),
            tab_count: workspace.tabs.len(),
            pane_count: 0,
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

    pub(in crate::app) fn is_pinned(&self, catalog: &Profiles) -> bool {
        catalog.pinned_workspaces.contains(&self.identity)
    }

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

    fn addresses<'a>(&'a self, catalog: &'a Profiles) -> impl Iterator<Item = Cow<'a, str>> {
        self.ssh_addresses
            .iter()
            .map(|target| Cow::Borrowed(target.as_str()))
            .chain(
                self.ssh_profiles
                    .iter()
                    .filter_map(|name| catalog.profiles.get(name))
                    .map(|ssh| Cow::Owned(address(ssh))),
            )
    }
}

fn address(ssh: &SshOptions) -> String {
    ssh_address(&ssh.user, &ssh.host, ssh.port)
}

pub(in crate::app) fn matching_names<'a>(
    index: &'a Index,
    catalog: &Profiles,
    query: &str,
) -> Vec<&'a str> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        let mut ordered: Vec<_> = index.iter().collect();
        ordered.sort_by_key(|(_, metadata)| !metadata.is_pinned(catalog));
        return ordered.into_iter().map(|(name, _)| name.as_str()).collect();
    }

    let pattern = Query::names_and_details(&query);
    let mut matches: Vec<_> = index
        .iter()
        .filter_map(|(name, metadata)| {
            let folded = name.to_lowercase();
            let fields = std::iter::once(name)
                .chain(&metadata.labels)
                .map(|label| (Cow::Borrowed(label.as_str()), true))
                .chain(metadata.addresses(catalog).map(|target| (target, false)));
            let rank = pattern.rank_text_fields(fields)?;
            Some((
                folded != query,
                !folded.contains(&query),
                rank,
                name.as_str(),
            ))
        })
        .collect();
    matches.sort_unstable();
    matches.into_iter().map(|(_, _, _, name)| name).collect()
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
    fn empty_search_promotes_pins_and_literal_name_matches_rank_first_when_filtering() {
        let entry = |name: &str| {
            Metadata::new(
                WorkspaceIdentity::Legacy(name.into()),
                &Workspace {
                    active_tab: 0,
                    tabs: Vec::new(),
                },
            )
        };
        let index = BTreeMap::from([
            ("Admin console".into(), entry("Admin console")),
            (
                "Audit desk".into(),
                Metadata {
                    labels: ["Console".into()].into(),
                    ..entry("Original audit")
                },
            ),
            ("Console".into(), entry("Console")),
        ]);
        let mut profiles = Profiles::default();
        assert_eq!(
            matching_names(&index, &profiles, " "),
            ["Admin console", "Audit desk", "Console"],
        );
        profiles
            .pinned_workspaces
            .insert(WorkspaceIdentity::Legacy("Original audit".into()));
        assert_eq!(
            matching_names(&index, &profiles, ""),
            ["Audit desk", "Admin console", "Console"],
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
        let index = BTreeMap::from([(
            "Night operations".into(),
            Metadata::new(
                WorkspaceIdentity::Legacy("Night operations".into()),
                &layout,
            ),
        )]);
        assert_eq!(index["Night operations"].summary(), "1 tab · 2 panes");
        let options = serde_json::from_value(json!({
            "auth": "none",
            "host": "build.example.test",
            "port": 2290,
            "user": "ops",
        }))
        .unwrap();
        let mut profiles = Profiles::default();
        profiles.profiles.insert("Build remote".into(), options);
        for query in [
            "bdsh",
            "ntlg bdrm",
            "ops@build.example.test:2290 ntrl",
            "remote@[2001:db8::44]:2223",
            r"^night\ operations$ ntrl 'log' !staging",
            "^ops@ | ^build ^remote@ :2290$ :2223$",
            "remote@[2001:db8::44]:2223$ !:22$",
        ] {
            assert_eq!(
                matching_names(&index, &profiles, query),
                ["Night operations"],
                "{query}"
            );
        }
        for query in [
            "root@build.example.test",
            "^night !^network",
            "'builds'",
            "bldxmpl",
            r"^ops@build.example.test:2290\ remote@",
            "secret-command",
            "secret-key",
            "secret-dir",
        ] {
            assert!(
                matching_names(&index, &profiles, query).is_empty(),
                "{query}"
            );
        }
        profiles.profiles.get_mut("Build remote").unwrap().host = "other.example.test".into();
        assert!(matching_names(&index, &profiles, "ops@build.example.test").is_empty());
        assert_eq!(
            matching_names(&index, &profiles, "ops@other.example.test"),
            ["Night operations"]
        );
        profiles.profiles.clear();
        assert_eq!(
            matching_names(&index, &profiles, "bdrm"),
            ["Night operations"]
        );
    }
}
