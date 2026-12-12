use super::*;
use command_palette::{CommandId, Row, query::Query};
use w11term::{diagnostic_text::approval_text, quick_connect_history::Store};

const MODE: Mode = Mode::Commands(Search::RecentAddresses);

impl TerminalApp {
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
        if let Some(picker) = self.picker.as_mut() {
            picker.recent_addresses =
                Store::user()
                    .and_then(|store| store.list())
                    .map_err(|error| {
                        log::warn!("Could not read recent SSH addresses. {error:#}");
                        "Could not load recent SSH addresses"
                    });
        }
    }
}

impl Picker {
    pub(in crate::app) fn recent_address_error(&self) -> Option<&'static str> {
        self.recent_addresses.as_ref().err().copied()
    }
}

pub(super) fn rows(addresses: &[String], query: &str) -> Vec<Row> {
    let pattern = Query::names_and_details(query);
    let mut matches = addresses
        .iter()
        .filter_map(|address| {
            let ssh = SshOptions::from_destination(address).ok()?;
            if ssh.user.contains(':') {
                return None;
            }
            let endpoint = profile_query::address(&ssh);
            let port = ssh.port.to_string();
            let rank = pattern.rank_text_fields(
                [
                    (address.as_str(), true),
                    (endpoint.as_str(), true),
                    (ssh.user.as_str(), true),
                    (ssh.host.as_str(), true),
                    (port.as_str(), false),
                ]
                .into_iter(),
            )?;
            let exact = live_profile::matches_ssh_address(&ssh, &endpoint)
                && approval_text(&endpoint) == endpoint;
            Some((
                rank,
                Row {
                    id: CommandId::ReviewRecentAddress(address.clone(), exact.then_some(endpoint)),
                    label: approval_text(address),
                    chord: String::new(),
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
    fn recent_address_search_keeps_the_original_uri_and_matches_login_host_and_port() {
        let addresses = [
            "ops@production.test:2222",
            "ssh://ops@production.dev/",
            "ssh://game%2Bpilot@[2001:db8::1]:6792",
        ]
        .map(String::from);
        let labels = |q| {
            rows(&addresses, q)
                .into_iter()
                .map(|row| row.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(""), addresses);
        assert_eq!(labels("prdn ^ops$"), addresses[..2]);
        assert_eq!(labels("^prod !test :22$"), addresses[1..2]);
        assert_eq!(labels("game+pilot ^2001 6792$"), addresses[2..]);
        let row = rows(&addresses, "^ssh:// :22$").pop().unwrap();
        assert!(
            row.id
                == CommandId::ReviewRecentAddress(
                    addresses[1].clone(),
                    Some("ops@production.dev:22".into())
                )
        );
    }

    #[test]
    fn only_offer_a_round_tripping_endpoint_for_copy_and_pane_lookup() {
        let addresses = [
            "ssh://game%2Bpilot@[2001:db8::1]:6792",
            "ssh://user%2Fname@host",
            "ssh://ops%E2%80%AE@host",
        ]
        .map(String::from);
        let candidates = rows(&addresses, "");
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
        assert!(rows(&addresses, "").is_empty());
    }
}
