use super::*;
use command_palette::{CommandId, Row, query::Query};
use w11term::{diagnostic_text::approval_text, quick_connect_history::Store};

const MODE: Mode = Mode::Commands(Search::RecentAddresses);

pub(super) struct Return {
    selected: CommandId,
    query: String,
    help: bool,
}

// Only the endpoint and matching names belong in the picker. In particular,
// a profile sharing the login does not supply authentication or a jump route.
pub(super) struct Entry {
    original: String,
    endpoint: String,
    exact: bool,
    user: String,
    host: String,
    port: String,
    profiles: Vec<String>,
}

fn snapshot(addresses: impl IntoIterator<Item = String>, catalog: Option<&Profiles>) -> Vec<Entry> {
    addresses
        .into_iter()
        .filter_map(|original| {
            let ssh = SshOptions::from_destination(&original).ok()?;
            if ssh.user.contains(':') {
                return None;
            }
            let endpoint = profile_query::address(&ssh);
            let exact = live_profile::matches_ssh_address(&ssh, &endpoint)
                && approval_text(&endpoint) == endpoint;
            let mut profiles = Vec::new();
            if let Some(catalog) = catalog {
                for name in &catalog.profile_order {
                    if let Some(profile) = catalog.profiles.get(name)
                        && profile.user == ssh.user
                        && profile.host == ssh.host
                        && profile.port == ssh.port
                    {
                        profiles.push(approval_text(name));
                    }
                }
            }
            Some(Entry {
                original,
                endpoint,
                exact,
                user: ssh.user,
                host: ssh.host,
                port: ssh.port.to_string(),
                profiles,
            })
        })
        .collect()
}

impl TerminalApp {
    pub(super) fn browse_recent_profiles(&mut self, id: CommandId, ctx: &ComponentContext<Self>) {
        let CommandId::ReviewRecentAddress(original, _) = &id else {
            return;
        };
        let Some(login) = profile_query::Login::parse(original) else {
            return;
        };
        let Some(picker) = self.picker.as_mut().filter(|picker| picker.mode == MODE) else {
            return;
        };
        picker.recent_return = Some(Return {
            selected: id,
            query: std::mem::take(&mut picker.query),
            help: std::mem::take(&mut picker.palette_search_help),
        });
        picker.profile_login = Some(login);
        picker.mode = Mode::Commands(Search::Profiles(command_palette::ProfileDestination::Tab));
        self.load_navigation_rows(None, ctx);
    }

    pub(super) fn return_from_recent_profiles(&mut self, ctx: &ComponentContext<Self>) -> bool {
        let Some(picker) = self.picker.as_mut() else {
            return false;
        };
        let Some(previous) = picker.recent_return.take() else {
            return false;
        };
        picker.profile_login = None;
        picker.mode = MODE;
        picker.query = previous.query;
        picker.palette_search_help = previous.help;
        self.reload_recent_addresses();
        self.load_navigation_rows(Some(previous.selected), ctx);
        true
    }

    pub(in crate::app) fn open_recent_address_search(&mut self, ctx: &ComponentContext<Self>) {
        if self.picker.is_some() {
            return;
        }
        if !self.can_open_window_dialog() {
            // A prompt may have appeared since keydown claimed the picker keys.
            self.keyboard.set_picker(None);
            return;
        }
        self.start_picker(MODE, ctx);
        self.reload_recent_addresses();
        self.refresh_open_commands();
    }

    // Filter one bounded snapshot while typing. Re-read on invocation so the
    // normal command ID check also covers history changes in other windows.
    pub(super) fn reload_recent_addresses(&mut self) {
        self.refresh_profiles();
        // A failed refresh leaves the previous catalog available elsewhere.
        // Omit stale aliases but keep the independent history usable.
        let catalog = self.profile_error.is_none().then_some(&self.catalog);
        if let Some(picker) = self.picker.as_mut() {
            picker.recent_addresses = Store::user()
                .and_then(|store| store.list())
                .map(|addresses| snapshot(addresses, catalog))
                .map_err(|error| {
                    log::warn!("Could not read recent SSH addresses. {error:#}");
                    "Could not load recent SSH addresses"
                });
        }
    }
}

impl Picker {
    pub(in crate::app) fn returns_to_recent_addresses(&self) -> bool {
        self.recent_return.is_some()
    }

    pub(in crate::app) fn recent_address_error(&self) -> Option<&'static str> {
        self.recent_addresses.as_ref().err().copied()
    }
}

pub(super) fn rows(addresses: &[Entry], query: &str) -> Vec<Row> {
    let pattern = Query::names_and_details(query);
    let mut matches = addresses
        .iter()
        .filter_map(|entry| {
            let login = [
                (entry.original.as_str(), true),
                (entry.endpoint.as_str(), true),
                (entry.user.as_str(), true),
                (entry.host.as_str(), true),
                (entry.port.as_str(), false),
            ];
            let names = entry.profiles.iter().map(|name| (name.as_str(), true));
            let rank = pattern.rank_text_fields(login.into_iter().chain(names))?;
            let detail = match entry.profiles.as_slice() {
                [] => String::new(),
                [name] => format!("Profile · {name}"),
                [first, others @ ..] => {
                    // Bring the matching alias forward even when it is not
                    // first in profile order. Keep one row per login.
                    let best = entry
                        .profiles
                        .iter()
                        .find(|name| {
                            pattern
                                .rank_text_fields(login.into_iter().chain([(name.as_str(), true)]))
                                == Some(rank)
                        })
                        .unwrap_or(first);
                    format!("Profile · {best} +{}", others.len())
                }
            };
            Some((
                rank,
                Row {
                    id: CommandId::ReviewRecentAddress(
                        entry.original.clone(),
                        entry.exact.then(|| entry.endpoint.clone()),
                    ),
                    label: approval_text(&entry.original),
                    chord: detail,
                    enabled: true,
                },
            ))
        })
        .collect::<Vec<_>>();
    // Equal ranks retain the store's most-recent-first order.
    matches.sort_by_key(|(rank, _)| *rank);
    matches.into_iter().map(|(_, row)| row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_history_results_can_open_an_address_profile_scope() {
        let action = CommandAction::MatchingProfiles;
        assert!(MODE.supports_action(action));
        assert!(
            !Mode::Commands(Search::Profiles(command_palette::ProfileDestination::Tab))
                .supports_action(action)
        );
        assert!(!Mode::Commands(Search::Window).supports_action(action));
        assert!(!Mode::Focus.supports_action(action));
    }

    #[test]
    fn recent_address_search_keeps_the_original_uri_and_matches_login_host_and_port() {
        let addresses = [
            "ops@production.test:2222",
            "ssh://ops@production.dev/",
            "ssh://game%2Bpilot@[2001:db8::1]:6792",
        ]
        .map(String::from);
        let entries = snapshot(addresses.clone(), None);
        let labels = |q| {
            rows(&entries, q)
                .into_iter()
                .map(|row| row.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(""), addresses);
        assert_eq!(labels("prdn ^ops$"), addresses[..2]);
        assert_eq!(labels("^prod !test :22$"), addresses[1..2]);
        assert_eq!(labels("game+pilot ^2001 6792$"), addresses[2..]);
        let row = rows(&entries, "^ssh:// :22$").pop().unwrap();
        assert!(
            row.id
                == CommandId::ReviewRecentAddress(
                    addresses[1].clone(),
                    Some("ops@production.dev:22".into())
                )
        );
    }

    #[test]
    fn aliases_only_describe_the_exact_login_and_never_replace_the_review_target() {
        let original = "ssh://ops@prod.dev/".to_owned();
        let ssh = SshOptions::from_destination(&original).unwrap();
        let mut catalog = Profiles::default();
        for (name, login) in [
            ("Finance", ssh.clone()),
            ("West fleet", ssh.clone()),
            (
                "Backup",
                SshOptions {
                    port: 2222,
                    ..ssh.clone()
                },
            ),
            (
                "Admin",
                SshOptions {
                    user: "root".into(),
                    ..ssh.clone()
                },
            ),
            (
                "Staging",
                SshOptions {
                    host: "stage.dev".into(),
                    ..ssh
                },
            ),
        ] {
            catalog.profiles.insert(name.into(), login);
            catalog.profile_order.push(name.into());
        }
        let entries = snapshot([original.clone()], Some(&catalog));
        let default = rows(&entries, "");
        assert_eq!(default.len(), 1);
        assert_eq!(default[0].chord, "Profile · Finance +1");
        let by_name = rows(&entries, "wstflt :22$");
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].label, original);
        assert_eq!(by_name[0].chord, "Profile · West fleet +1");
        assert_eq!(by_name[0].id, default[0].id);
        for query in ["!finance", "backup", "admin", "staging"] {
            assert!(rows(&entries, query).is_empty());
        }
        let without_catalog = snapshot([original], None);
        assert!(rows(&without_catalog, "wstflt").is_empty());
        assert!(rows(&without_catalog, "prod")[0].chord.is_empty());
    }

    #[test]
    fn only_offer_a_round_tripping_endpoint_for_copy_and_pane_lookup() {
        let addresses = [
            "ssh://game%2Bpilot@[2001:db8::1]:6792",
            "ssh://user%2Fname@host",
            "ssh://ops%E2%80%AE@host",
        ]
        .map(String::from);
        let candidates = rows(&snapshot(addresses, None), "");
        assert_eq!(candidates.len(), 3);
        let catalog = Profiles::default();
        assert_eq!(
            candidates[0].profile_address(&catalog),
            Some("game+pilot@[2001:db8::1]:6792")
        );
        assert!(
            candidates[1..]
                .iter()
                .all(|row| row.profile_address(&catalog).is_none())
        );
    }

    #[test]
    fn recent_address_search_never_displays_a_password_as_a_login() {
        let addresses = [
            "ssh://user%3Asecret@host",
            "user:secret@host",
            "bad address",
        ]
        .map(String::from);
        assert!(rows(&snapshot(addresses, None), "").is_empty());
    }
}
