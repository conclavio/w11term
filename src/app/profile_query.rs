use super::{Profiles, SshOptions, host_groups};

// Keep only the destination while browsing profiles. Two aliases can share
// it while using different keys, routes or startup commands.
#[derive(PartialEq, Eq)]
pub(super) struct Login {
    pub(super) user: String,
    pub(super) host: String,
    pub(super) port: u16,
}

impl Login {
    pub(super) fn parse(address: &str) -> Option<Self> {
        let ssh = SshOptions::from_destination(address).ok()?;
        if ssh.user.contains(':') {
            return None;
        }
        Some(Self {
            user: ssh.user,
            host: ssh.host,
            port: ssh.port,
        })
    }

    pub(super) fn matches(&self, ssh: &SshOptions) -> bool {
        self.user == ssh.user && self.host == ssh.host && self.port == ssh.port
    }

    pub(super) fn address(&self) -> String {
        host_groups::ssh_address(&self.user, &self.host, self.port)
    }

    pub(super) fn profile_names<'a>(
        &'a self,
        catalog: &'a Profiles,
    ) -> impl Iterator<Item = &'a str> {
        catalog.profile_order.iter().filter_map(|name| {
            let ssh = catalog.profiles.get(name)?;
            self.matches(ssh).then_some(name.as_str())
        })
    }

    pub(super) fn saved_summary(
        &self,
        catalog: &Profiles,
        editing: Option<&str>,
    ) -> Option<(usize, String)> {
        let mut names = self.profile_names(catalog);
        let first = names.next()?;
        let count = names.count() + 1;
        if count == 1 && editing == Some(first) {
            return None;
        }
        let name = w11term::diagnostic_text::approval_text_preview(first, 80);
        let hint = if count == 1 {
            format!("Saved as {name}")
        } else {
            format!("Saved as {name} and {} more", count - 1)
        };
        Some((count, hint))
    }
}

pub(super) struct Query(String);

impl Query {
    pub(super) fn new(value: &str) -> Self {
        Self(value.trim().to_lowercase())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn words(&self) -> impl Iterator<Item = &str> {
        self.0.split_whitespace()
    }

    // Smaller ranks put an exact name first, then name prefixes. Equal ranks keep catalog order.
    pub(super) fn rank(&self, name: &str, details: &str) -> Option<(bool, bool)> {
        if self.is_empty() {
            return Some((true, false));
        }
        let name = name.to_lowercase();
        let details = details.to_lowercase();
        self.words()
            .all(|word| name.contains(word) || details.contains(word))
            .then(|| (name != self.0, !name.starts_with(&self.0)))
    }
}

pub(super) fn address(ssh: &SshOptions) -> String {
    host_groups::ssh_address(&ssh.user, &ssh.host, ssh.port)
}

/// Match and highlight only what we can show in a picker. Keep the exact
/// address for comparing identities and detecting edits to an open profile.
pub(super) fn display_address(ssh: &SshOptions) -> String {
    if ssh.user.contains(':') {
        host_groups::ssh_address("SSH user", &ssh.host, ssh.port)
    } else {
        address(ssh)
    }
}

/// A profile can be edited or replaced with a different backend while the old pane lives on.
pub(super) fn pane_counts<'a>(
    catalog: &Profiles,
    keys: impl Iterator<Item = (&'a str, Option<&'a str>)>,
) -> std::collections::BTreeMap<String, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for (name, endpoint) in keys {
        let matches = match endpoint {
            Some(endpoint) => catalog
                .profiles
                .get(name)
                .is_some_and(|ssh| address(ssh) == endpoint),
            None => catalog.local.contains_key(name),
        };
        if matches {
            *counts.entry(name.to_owned()).or_default() += 1;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_follow_both_profile_name_and_saved_ssh_destination() {
        let mut catalog = Profiles::default();
        catalog.profiles.insert(
            "Ops".into(),
            SshOptions::from_destination("user@host:2222").unwrap(),
        );
        catalog.local.insert(
            "Shell".into(),
            serde_json::from_value(serde_json::json!({"executable":"pwsh.exe"})).unwrap(),
        );
        let matches = pane_counts(
            &catalog,
            [
                ("Ops", Some("user@host:22")),
                ("Ops", Some("user@host:2222")),
                ("Alias", Some("user@host:2222")),
                ("Ops", None),
                ("Shell", Some("user@host:2222")),
                ("Shell", None),
                ("Ops", Some("user@host:2222")),
            ]
            .into_iter(),
        );
        assert_eq!(matches, [("Ops".into(), 2), ("Shell".into(), 1)].into());
    }

    #[test]
    fn only_offer_saved_logins_when_the_form_has_a_match_besides_itself() {
        let mut catalog = Profiles::default();
        let ssh = SshOptions::from_destination("pilot+red@[2001:db8::1]:2222").unwrap();
        let login = Login::parse("ssh://pilot%2Bred@[2001:db8::1]:2222").unwrap();
        assert_eq!(login.saved_summary(&catalog, None), None);
        catalog.profiles.insert("Games".into(), ssh.clone());
        catalog.profile_order.push("Games".into());
        assert_eq!(
            login.saved_summary(&catalog, None),
            Some((1, "Saved as Games".into()))
        );
        assert_eq!(login.saved_summary(&catalog, Some("Games")), None);
        assert!(login.saved_summary(&catalog, Some("Other")).is_some());
        catalog.profiles.insert(
            "Dev".into(),
            SshOptions {
                port: 2221,
                ..ssh.clone()
            },
        );
        catalog.profile_order.push("Dev".into());
        assert_eq!(login.saved_summary(&catalog, Some("Games")), None);
        catalog.profiles.insert("Another".into(), ssh);
        catalog.profile_order.push("Another".into());
        assert_eq!(
            login.saved_summary(&catalog, Some("Games")),
            Some((2, "Saved as Games and 1 more".into()))
        );
    }
}
