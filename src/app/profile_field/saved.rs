//! Local bundle references from saved SSH profiles. The receiving editor
//! keeps its own account, startup settings and approval.
use std::collections::BTreeSet;
use w11term::{
    options::{Profiles, SshOptions},
    sftp::{DotfileShell, UtilityBundle, normalize_sha256},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Kind {
    Dotfiles(DotfileShell),
    Tools,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub source: String,
    pub path: String,
    pub label: String,
    pub digest: Option<String>,
    kind: Kind,
    // Even an unpinned tool manifest must retain its approved destination.
    tools: Option<(String, String)>,
}

pub(in crate::app) fn eligible(
    catalog: &Profiles,
    excluded: Option<&str>,
    kind: Kind,
) -> Vec<Saved> {
    choices(
        catalog
            .profile_order
            .iter()
            .filter_map(|name| Some((name.as_str(), catalog.profiles.get(name)?))),
        excluded,
        kind,
    )
}

fn choices<'a>(
    profiles: impl IntoIterator<Item = (&'a str, &'a SshOptions)>,
    excluded: Option<&str>,
    kind: Kind,
) -> Vec<Saved> {
    // Keep the first eligible source in profile order. Different pins for the
    // same file must remain separate choices, including an unpinned reference.
    let mut seen = BTreeSet::new();
    profiles
        .into_iter()
        .filter_map(|(name, profile)| Saved::from_profile(name, profile, excluded, kind))
        .filter(|item| seen.insert((item.path.clone(), item.digest.clone(), item.tools.clone())))
        .collect()
}

impl Saved {
    fn from_profile(
        source: &str,
        profile: &SshOptions,
        excluded: Option<&str>,
        kind: Kind,
    ) -> Option<Self> {
        if Some(source) == excluded
            || source.trim().is_empty()
            || source.chars().any(char::is_control)
            || profile.durable
            || profile.player.rustmush
        {
            return None;
        }
        let (bundle, description, digest, tools) = match kind {
            Kind::Dotfiles(shell) => {
                let sync = profile.dotfiles.as_deref().filter(|s| s.shell == shell)?;
                sync.validate_profile(profile).ok()?;
                // DotfileBundle::verify_version requires the canonical digest.
                if let Some(pin) = sync.bundle_sha256.as_deref()
                    && normalize_sha256(pin).ok()? != pin
                {
                    return None;
                }
                (
                    &sync.bundle,
                    shell.label(),
                    sync.bundle_sha256.clone(),
                    None,
                )
            }
            Kind::Tools => {
                let sync = profile.tool_bundle.as_deref()?;
                sync.validate_profile(profile).ok()?;
                let pin = sync
                    .manifest_sha256
                    .as_deref()
                    .map(normalize_sha256)
                    .transpose()
                    .ok()?;
                (
                    &sync.bundle,
                    sync.name.as_str(),
                    pin,
                    Some((sync.name.clone(), sync.bin_directory.clone())),
                )
            }
        };
        // Catalog loading has already resolved paths relative to profiles.json.
        // Avoid probing files (including network shares) when building a menu.
        let path = bundle.to_str()?;
        if !bundle.is_absolute() || path != path.trim() || path.chars().any(char::is_control) {
            return None;
        }
        let file = bundle.file_name()?.to_str()?;
        Some(Self {
            source: source.into(),
            path: path.into(),
            label: format!("{source} · {description} · {file}"),
            digest,
            kind,
            tools,
        })
    }

    pub(in crate::app) fn is_current(
        &self,
        catalog: &Profiles,
        excluded: Option<&str>,
        kind: Kind,
    ) -> bool {
        self.matches_source(catalog.profiles.get(&self.source), excluded, kind)
    }

    fn matches_source(
        &self,
        profile: Option<&SshOptions>,
        excluded: Option<&str>,
        kind: Kind,
    ) -> bool {
        profile
            .and_then(|ssh| Self::from_profile(&self.source, ssh, excluded, kind))
            .as_ref()
            == Some(self)
    }

    pub(in crate::app) fn check_tools(
        &self,
        bundle: &UtilityBundle,
        digest: &str,
    ) -> Result<(), String> {
        let Some((name, bin)) = &self.tools else {
            return Err("Choose a saved SSH tool bundle.".into());
        };
        if name != &bundle.name || bin != &bundle.bin_directory {
            return Err(
                "The tool bundle name or bin directory differs from the saved profile.".into(),
            );
        }
        if self.digest.as_deref().is_some_and(|pin| pin != digest) {
            return Err("The tool manifest differs from the saved profile’s SHA-256 pin.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;

    const BASH: Kind = Kind::Dotfiles(DotfileShell::Bash);

    fn profile() -> SshOptions {
        let key = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        serde_json::from_value(serde_json::json!({
            "host": "east.test", "user": "operator", "auth": "agent", "host_key": key,
            "dotfiles": {
                "host": "east.test", "user": "operator", "port": 22, "fingerprint": key,
                "home": "/home/operator", "shell": "bash", "bundle": r"C:\fleet\prompt.json",
                "bundle_sha256": "a".repeat(64)
            },
            "tool_bundle": {
                "host": "east.test", "user": "operator", "port": 22, "fingerprint": key,
                "home": "/home/operator", "name": "portable", "bin_directory": ".local/bin",
                "bundle": r"C:\fleet\tools.json", "manifest_sha256": "B".repeat(64)
            }
        }))
        .unwrap()
    }

    #[test]
    fn ordered_choices_exclude_the_editing_profile_and_other_shells_but_keep_different_pins() {
        let east = profile();
        let mut west = east.clone();
        west.dotfiles.as_mut().unwrap().bundle_sha256 = None;
        let mut fish = east.clone();
        fish.dotfiles.as_mut().unwrap().shell = DotfileShell::Fish;
        let rows = choices(
            [
                ("Me", &east),
                ("East", &east),
                ("Alias", &east),
                ("Fish", &fish),
                ("West", &west),
            ],
            Some("Me"),
            BASH,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "East · Bash · prompt.json");
        assert_eq!(rows[0].digest, Some("a".repeat(64)));
        assert_eq!(rows[1].source, "West");
        assert_eq!(rows[1].digest, None);
    }

    #[test]
    fn a_stale_menu_item_cannot_select_another_path_pin_shell_or_profile() {
        let mut ssh = profile();
        let saved = Saved::from_profile("East", &ssh, None, BASH).unwrap();
        assert!(saved.matches_source(Some(&ssh), None, BASH));
        assert!(!saved.matches_source(None, None, BASH));
        assert!(!saved.matches_source(Some(&ssh), Some("East"), BASH));
        assert!(!saved.matches_source(Some(&ssh), None, Kind::Dotfiles(DotfileShell::Fish)));
        assert!(!saved.matches_source(Some(&ssh), None, Kind::Tools));
        ssh.dotfiles.as_mut().unwrap().bundle = r"C:\other\prompt.json".into();
        assert!(!saved.matches_source(Some(&ssh), None, BASH));
        ssh.dotfiles.as_mut().unwrap().bundle = saved.path.clone().into();
        ssh.dotfiles.as_mut().unwrap().bundle_sha256 = None;
        assert!(!saved.matches_source(Some(&ssh), None, BASH));
    }

    #[test]
    fn invalid_pins_accounts_and_lossy_editor_paths_are_not_reusable() {
        let mut ssh = profile();
        ssh.dotfiles.as_mut().unwrap().bundle_sha256 = Some("A".repeat(64));
        ssh.tool_bundle.as_mut().unwrap().manifest_sha256 = Some("malformed".into());
        for kind in [BASH, Kind::Tools] {
            assert!(choices([("East", &ssh)], None, kind).is_empty());
        }
        let mut ssh = profile();
        ssh.user = "someone-else".into();
        for kind in [BASH, Kind::Tools] {
            assert!(choices([("East", &ssh)], None, kind).is_empty());
        }
        let mut ssh = profile();
        ssh.dotfiles.as_mut().unwrap().bundle = r"C:\fleet\prompt.json ".into();
        assert!(choices([("East", &ssh)], None, BASH).is_empty());
        let path = &mut ssh.tool_bundle.as_mut().unwrap().bundle;
        path.set_file_name(std::ffi::OsString::from_wide(&[0xd800]));
        assert!(choices([("East", &ssh)], None, Kind::Tools).is_empty());
    }

    #[test]
    fn tool_selection_and_manifest_must_still_match_the_saved_pin_and_destination() {
        let mut ssh = profile();
        let item = |ssh: &SshOptions| Saved::from_profile("East", ssh, None, Kind::Tools).unwrap();
        let saved = item(&ssh);
        assert_eq!(saved.label, "East · portable · tools.json");
        let mut bundle = UtilityBundle {
            version: 1,
            name: "portable".into(),
            bin_directory: ".local/bin".into(),
            tools: vec![],
        };
        let digest = "b".repeat(64);
        saved.check_tools(&bundle, &digest).unwrap();
        assert!(saved.check_tools(&bundle, &"c".repeat(64)).is_err());
        ssh.tool_bundle.as_mut().unwrap().manifest_sha256 = None;
        let following = item(&ssh);
        assert_ne!(saved, following);
        following.check_tools(&bundle, &"c".repeat(64)).unwrap();
        bundle.name = "other".into();
        assert!(following.check_tools(&bundle, &digest).is_err());
        ssh.tool_bundle.as_mut().unwrap().name = bundle.name.clone();
        let renamed = item(&ssh);
        assert_ne!(following, renamed);
        bundle.bin_directory = "bin".into();
        assert!(renamed.check_tools(&bundle, &digest).is_err());
        ssh.tool_bundle.as_mut().unwrap().bin_directory = bundle.bin_directory.clone();
        assert_ne!(renamed, item(&ssh));
    }
}
