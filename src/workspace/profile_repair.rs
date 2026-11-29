use super::*;

#[derive(Debug, PartialEq, Eq)]
pub struct ProfileReference {
    pub name: String,
    pub panes: usize,
    pub replacements: Vec<String>,
}

pub type MissingProfile = ProfileReference;

impl SavedSource {
    pub(crate) fn ssh_profile(&self) -> Option<&str> {
        match self {
            Self::SavedProfile(name) | Self::Discovery(name) | Self::HerdrDiscovery(name) => {
                Some(name)
            }
            Self::Startup { connection, .. } | Self::Durable { connection, .. } => {
                connection.ssh_profile()
            }
            _ => None,
        }
    }

    fn set_ssh_profile(&mut self, replacement: &str) {
        match self {
            Self::SavedProfile(name) | Self::Discovery(name) | Self::HerdrDiscovery(name) => {
                *name = replacement.to_owned();
            }
            Self::Startup { connection, .. } | Self::Durable { connection, .. } => {
                connection.set_ssh_profile(replacement);
            }
            _ => unreachable!("checked saved SSH profile reference"),
        }
    }

    fn replacement(&self, name: &str, profiles: &BTreeMap<String, SshOptions>) -> Result<Self> {
        let mut updated = self.clone();
        updated.set_ssh_profile(name);
        updated.resolve(profiles)?;
        Ok(updated)
    }
}

impl Workspace {
    pub fn missing_profiles(
        &self,
        profiles: &BTreeMap<String, SshOptions>,
    ) -> Result<Vec<MissingProfile>> {
        self.profile_references_where(profiles, |name| !profiles.contains_key(name))
    }

    /// List named SSH references and the profiles compatible with every pane
    /// that uses each name, including when the original name is available.
    pub fn profile_references(
        &self,
        profiles: &BTreeMap<String, SshOptions>,
    ) -> Result<Vec<ProfileReference>> {
        self.profile_references_where(profiles, |_| true)
    }

    fn profile_references_where(
        &self,
        profiles: &BTreeMap<String, SshOptions>,
        include: impl Fn(&str) -> bool,
    ) -> Result<Vec<ProfileReference>> {
        let mut references = BTreeMap::new();
        for tab in &self.tabs {
            tab.layout.visit(0, &mut |pane| {
                let Some(name) = pane.source.ssh_profile().filter(|name| include(name)) else {
                    return Ok(());
                };
                let row = references
                    .entry(name.to_owned())
                    .or_insert_with(|| ProfileReference {
                        name: name.to_owned(),
                        panes: 0,
                        replacements: profiles.keys().cloned().collect(),
                    });
                row.panes += 1;
                // A plain profile reference accepts any saved SSH profile. Wrapped
                // sources use the same checks as a normal workspace launch.
                if !matches!(pane.source, SavedSource::SavedProfile(_)) {
                    row.replacements.retain(|replacement| {
                        pane.source.replacement(replacement, profiles).is_ok()
                    });
                }
                Ok(())
            })?;
        }
        Ok(references.into_values().collect())
    }

    /// Apply explicit SSH profile mappings to a layout in memory. Wrapped
    /// sources retain the account checks used when opening a workspace.
    pub fn remap_ssh_profiles(
        mut self,
        replacements: &BTreeMap<String, String>,
        profiles: &BTreeMap<String, SshOptions>,
    ) -> Result<(Self, usize)> {
        ensure!(!replacements.is_empty(), "Choose a replacement SSH profile");
        self.validate()?;
        let mut applied = BTreeSet::new();
        let mut pane_count = 0;
        for tab in &mut self.tabs {
            pane_count += tab
                .layout
                .remap_ssh_profiles(replacements, profiles, &mut applied)?;
        }
        if let Some(name) = replacements.keys().find(|name| !applied.contains(*name)) {
            anyhow::bail!("SSH profile {name} is no longer in the layout");
        }
        Ok((self, pane_count))
    }

    pub fn referenced_ssh_profiles(&self) -> impl Iterator<Item = &str> {
        self.tabs
            .iter()
            .flat_map(|tab| tab.layout.panes())
            .filter_map(|pane| pane.source.ssh_profile())
    }
}

impl SavedLayout {
    fn remap_ssh_profiles(
        &mut self,
        replacements: &BTreeMap<String, String>,
        profiles: &BTreeMap<String, SshOptions>,
        applied: &mut BTreeSet<String>,
    ) -> Result<usize> {
        match self {
            Self::Split { first, second, .. } => {
                Ok(first.remap_ssh_profiles(replacements, profiles, applied)?
                    + second.remap_ssh_profiles(replacements, profiles, applied)?)
            }
            Self::Leaf(pane) => {
                if let Some(name) = pane.source.ssh_profile()
                    && let Some(replacement) = replacements.get(name)
                {
                    let updated = pane
                        .source
                        .replacement(replacement, profiles)
                        .with_context(|| {
                            format!("Replacing SSH profile {name} with {replacement}")
                        })?;
                    applied.insert(name.to_owned());
                    pane.source = updated;
                    return Ok(1);
                }
                Ok(0)
            }
        }
    }
}

impl WorkspaceStore {
    /// Repair saved profile names without launching the layout or changing its identity.
    pub fn repair_profiles(
        &self,
        name: &str,
        expected: &WorkspaceEntry,
        replacements: &BTreeMap<String, String>,
        profiles: &BTreeMap<String, SshOptions>,
    ) -> Result<usize> {
        self.edit(|catalog| {
            catalog.check_entry(name, expected)?;
            if let Some(name) = replacements
                .keys()
                .find(|name| profiles.contains_key(*name))
            {
                anyhow::bail!(
                    "SSH profile {name} is available again. Review the workspace profiles again."
                );
            }
            let (updated, pane_count) = expected
                .layout
                .clone()
                .remap_ssh_profiles(replacements, profiles)?;
            catalog.workspaces.insert(name.to_owned(), updated);
            Ok(pane_count)
        })
    }
}
