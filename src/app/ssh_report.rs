//! Shared presentation of authenticated SSH peers. Neither view needs
//! access to a profile, key file, terminal buffer or authentication prompt.
use super::*;
use w11term::diagnostic_text::approval_text;
use w11term::ssh::{
    AdditionalSshAuthentication, SshKeySource, VerifiedSshAuthentication, VerifiedSshPeer,
    VerifiedSshRoute,
};

#[derive(Clone, Debug)]
pub struct Target {
    tab: TabId,
    route: Arc<VerifiedSshRoute>,
}

// Two successful logins to the same host can have identical public fields.
// Only the original pane or test attempt can answer this copy request.
impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        self.tab == other.tab && Arc::ptr_eq(&self.route, &other.route)
    }
}

impl TerminalApp {
    pub(super) fn ssh_route_target(&self) -> Option<Target> {
        if !self.can_open_window_dialog() {
            return None;
        }
        let tab = self.tabs.active_id()?;
        let route = match &self.tabs.get(tab)?.page {
            Page::Terminal(live) => {
                let generation = live.session.frames.load().connection_generation;
                live.session
                    .ssh_connection_at(generation)?
                    .forwarding_identity()
                    .0
            }
            page => page
                .connection_test()?
                .result
                .as_ref()?
                .as_ref()
                .ok()?
                .route
                .clone(),
        };
        // Legacy profiles can have password-like text in the username.
        if std::iter::once(&route.destination)
            .chain(&route.jump_hosts)
            .any(|peer| peer.user.contains(':'))
        {
            return None;
        }
        Some(Target { tab, route })
    }

    pub(super) fn copy_ssh_route(&mut self, offered: Target) {
        if self.ssh_route_target().as_ref() != Some(&offered) {
            return;
        }
        let timings = self
            .tabs
            .active()
            .and_then(|tab| tab.page.connection_test())
            .and_then(|state| state.result.as_ref()?.as_ref().ok())
            .map(|verified| verified.timings.as_str());
        if let Err(error) = w11term::clipboard::write(&plain_text(&offered.route, timings)) {
            self.window_error = Some(format!("Could not copy the SSH route. {error:#}"));
        }
    }
}

fn peers(route: &VerifiedSshRoute) -> impl Iterator<Item = (String, &VerifiedSshPeer)> {
    std::iter::once(("Destination".into(), &route.destination)).chain(
        route
            .jump_hosts
            .iter()
            .enumerate()
            .map(|(index, peer)| (format!("Jump {}", index + 1), peer)),
    )
}

fn rows(role: &str, peer: &VerifiedSshPeer) -> Vec<(&'static str, String)> {
    let mut fields = Vec::new();
    let mut push = |key, label: &str, value: &str| {
        fields.push((key, format!("{label}   {}", approval_text(value))));
    };
    push(
        "address",
        role,
        &host_groups::ssh_address(&peer.user, &peer.host, peer.port),
    );
    push("host-key", "Host key", &peer.key_fingerprint);
    match &peer.authentication {
        VerifiedSshAuthentication::None => push("auth", "Authentication", "None"),
        VerifiedSshAuthentication::Password => push("auth", "Authentication", "Password"),
        VerifiedSshAuthentication::KeyboardInteractive => {
            push("auth", "Authentication", "Keyboard-interactive")
        }
        VerifiedSshAuthentication::PublicKey {
            source,
            key_fingerprint,
            certificate_authority_fingerprint,
            additional_methods,
        } => {
            let key_source = match source {
                SshKeySource::File => "key file",
                SshKeySource::Agent => "SSH agent",
            };
            let kind = if certificate_authority_fingerprint.is_some() {
                "User certificate"
            } else {
                "Public key"
            };
            let mut method = format!("{kind} ({key_source})");
            for additional in additional_methods {
                method.push_str(match additional {
                    AdditionalSshAuthentication::Password => " + Password",
                    AdditionalSshAuthentication::KeyboardInteractive => " + Keyboard-interactive",
                });
            }
            push("auth", "Authentication", &method);
            push("user-key", "User key", key_fingerprint);
            if let Some(ca) = certificate_authority_fingerprint {
                push("user-ca", "User certificate CA key", ca);
            }
        }
    }
    if let Some(alias) = &peer.host_key_alias {
        push("alias", "Host key alias", alias);
    }
    if let Some(algorithms) = &peer.initial_algorithms {
        push("kex", "Key exchange", &algorithms.key_exchange);
        push(
            "host-key-algorithm",
            "Host-key algorithm",
            &algorithms.host_key,
        );
        push("cipher", "Cipher", &algorithms.cipher);
        push(
            "strict-kex",
            "Strict key exchange",
            if algorithms.strict_key_exchange {
                "On"
            } else {
                "Off"
            },
        );
    }
    fields
}

pub(super) fn details(route: &VerifiedSshRoute) -> View {
    StackPanel::new()
        .spacing(8.0)
        .keyed_children(peers(route).map(|(role, peer)| {
            let lines = rows(&role, peer).into_iter().map(|(key, label)| {
                KeyedView::new(
                    key,
                    TextBlock::new()
                        .text(label)
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap),
                )
            });
            KeyedView::new(role, StackPanel::new().spacing(3.0).keyed_children(lines))
        }))
}

fn plain_text(route: &VerifiedSshRoute, timings: Option<&str>) -> String {
    let mut lines = vec![if timings.is_some() {
        "Verified SSH route (connection test)".to_owned()
    } else {
        "Verified SSH route (live session)".to_owned()
    }];
    for (role, peer) in peers(route) {
        lines.push(String::new());
        lines.extend(rows(&role, peer).into_iter().map(|(_, line)| line));
    }
    if let Some(timings) = timings.filter(|value| !value.is_empty()) {
        lines.push(String::new());
        lines.extend(timings.lines().map(approval_text));
    }
    lines.join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::InitialSshAlgorithms;

    fn route() -> VerifiedSshRoute {
        let peer = VerifiedSshPeer {
            user: "ops".into(),
            host: "2001:db8::1".into(),
            port: 2222,
            host_key_alias: None,
            key_fingerprint: "SHA256:host".into(),
            authentication: VerifiedSshAuthentication::PublicKey {
                source: SshKeySource::Agent,
                key_fingerprint: "SHA256:user".into(),
                certificate_authority_fingerprint: Some("SHA256:ca".into()),
                additional_methods: vec![AdditionalSshAuthentication::KeyboardInteractive],
            },
            initial_algorithms: Some(InitialSshAlgorithms {
                key_exchange: "curve25519-sha256".into(),
                host_key: "ssh-ed25519".into(),
                cipher: "aes256-ctr".into(),
                strict_key_exchange: true,
            }),
        };
        VerifiedSshRoute {
            destination: peer.clone(),
            jump_hosts: vec![VerifiedSshPeer {
                host: "gateway".into(),
                host_key_alias: Some("alias\nFake field\u{202e}".into()),
                authentication: VerifiedSshAuthentication::Password,
                initial_algorithms: None,
                ..peer
            }],
        }
    }

    #[test]
    fn copy_requires_the_same_tab_and_authentication_even_at_the_same_address() {
        let first = Target {
            tab: 1,
            route: Arc::new(route()),
        };
        assert_eq!(first, first.clone());
        assert_ne!(
            first,
            Target {
                tab: 2,
                route: first.route.clone()
            }
        );
        assert_ne!(
            first,
            Target {
                tab: 1,
                route: Arc::new(route())
            }
        );
    }

    #[test]
    fn plain_route_identifies_the_source_and_keeps_untrusted_values_on_one_line() {
        let route = route();
        let report = plain_text(&route, None);
        assert_eq!(
            report,
            [
                "Verified SSH route (live session)",
                "",
                "Destination   ops@[2001:db8::1]:2222",
                "Host key   SHA256:host",
                "Authentication   User certificate (SSH agent) + Keyboard-interactive",
                "User key   SHA256:user",
                "User certificate CA key   SHA256:ca",
                "Key exchange   curve25519-sha256",
                "Host-key algorithm   ssh-ed25519",
                "Cipher   aes256-ctr",
                "Strict key exchange   On",
                "",
                "Jump 1   ops@gateway:2222",
                "Host key   SHA256:host",
                "Authentication   Password",
                r"Host key alias   alias\nFake field\u{202e}",
            ]
            .join("\r\n")
        );
        let test = plain_text(&route, Some("SSH setup   15 ms\nDestination   TCP 2 ms"));
        assert!(test.starts_with("Verified SSH route (connection test)\r\n"));
        assert!(test.ends_with("\r\n\r\nSSH setup   15 ms\r\nDestination   TCP 2 ms"));
    }
}
