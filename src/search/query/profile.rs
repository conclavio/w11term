//! Profile metadata is matched separately from the display name and endpoint.
use super::{Highlights, Match, MatchMode, Query, Rank, Subject, Syntax, fuzzy, tokenize};
use crate::diagnostic_text::approval_text_preview;
use crate::options::{Authentication, JumpHost, Profiles, TabColor};

#[derive(Clone, Copy)]
pub struct ProfileState<'a> {
    pub open_panes: usize,
    pinned: bool,
    startup: bool,
    masked_login: bool,
    color: TabColor,
    jumps: &'a [JumpHost],
    auth: Option<&'a Authentication>,
}

impl<'a> ProfileState<'a> {
    pub fn new(catalog: &'a Profiles, name: &str) -> Self {
        let ssh = catalog.profiles.get(name);
        Self {
            pinned: catalog.pinned_profiles.contains(name),
            open_panes: 0,
            startup: catalog.startup_profile.as_deref() == Some(name),
            masked_login: ssh.is_some_and(|s| s.user.contains(':')),
            color: ssh
                .map(|s| s.tab_color)
                .or_else(|| catalog.local.get(name).map(|local| local.tab_color))
                .unwrap_or_default(),
            jumps: ssh.map_or(&[], |s| s.proxy_jump.as_slice()),
            auth: ssh.map(|s| &s.authentication),
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum AddressPart {
    User,
    Host,
    Port,
    Via,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct AddressFilter {
    part: AddressPart,
    prefix: bool,
    suffix: bool,
}

impl AddressFilter {
    pub(super) fn parse(term: &str) -> Option<(Self, &str)> {
        let (field, raw) = term.split_once(':')?;
        let part = match field {
            "user" => AddressPart::User,
            "host" => AddressPart::Host,
            "port" => AddressPart::Port,
            "via" => AddressPart::Via,
            _ => return None,
        };
        let prefix = raw.starts_with('^');
        let suffix = raw.ends_with('$');
        let value = raw.strip_prefix('^').unwrap_or(raw);
        let mut value = value.strip_suffix('$').unwrap_or(value);
        if matches!(part, AddressPart::Host | AddressPart::Via) {
            value = unbracket(value);
        }
        if value.is_empty()
            || part == AddressPart::Port && !value.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        Some((
            Self {
                part,
                prefix,
                suffix,
            },
            value,
        ))
    }

    fn position(self, field: &str, text: &str) -> Option<usize> {
        let mode = match (self.prefix, self.suffix) {
            _ if self.part == AddressPart::Port => MatchMode::Whole,
            (true, true) => MatchMode::Whole,
            (true, false) => MatchMode::Prefix,
            (false, true) => MatchMode::Suffix,
            (false, false) => MatchMode::Contains,
        };
        mode.literal(field, text)
    }

    // Search only the hop hostname. Its username, key paths and aliases are
    // deliberately absent from both the index and the result label.
    fn matching_jump<'a>(self, profile: ProfileState<'a>, text: &str) -> Option<&'a str> {
        if self.part != AddressPart::Via {
            return None;
        }
        profile
            .jumps
            .iter()
            .map(|hop| unbracket(&hop.host))
            .find(|host| self.position(&host.to_lowercase(), text).is_some())
    }

    pub(super) fn find(
        self,
        profile: ProfileState<'_>,
        address: &str,
        text: &str,
    ) -> Option<Match> {
        profile.auth?;
        if self.part == AddressPart::Via {
            return self.matching_jump(profile, text).map(|_| Match::Constraint);
        }
        // Use offsets in the folded display address for the same Unicode
        // highlight mapping as unqualified terms. A login can itself contain @.
        let (login, port) = address.rsplit_once(':')?;
        let (user, host) = login.rsplit_once('@')?;
        let (field, offset) = match self.part {
            AddressPart::User if !profile.masked_login && !user.contains(':') => (user, 0),
            AddressPart::Host => (
                unbracket(host),
                user.len() + 1 + usize::from(host.starts_with('[')),
            ),
            AddressPart::Port => (port, login.len() + 1),
            _ => return None,
        };
        let start = offset + self.position(field, text)?;
        Some(Match::Literal { column: 1, start })
    }
}

fn unbracket(value: &str) -> &str {
    value
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or(value)
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Filter {
    Open,
    Multiple,
    Pinned,
    Startup,
    Color(TabColor),
    Ssh,
    Local,
    Jump,
    Key,
    Certificate,
    Agent,
    Password,
    Interactive,
    Vault,
    None,
}

impl Filter {
    pub(super) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "is:open" => Self::Open,
            "is:multiple" => Self::Multiple,
            "is:pinned" => Self::Pinned,
            "is:startup" => Self::Startup,
            "type:ssh" => Self::Ssh,
            "type:local" => Self::Local,
            "has:jump" => Self::Jump,
            "auth:key" => Self::Key,
            "auth:certificate" => Self::Certificate,
            "auth:agent" => Self::Agent,
            "auth:password" => Self::Password,
            "auth:interactive" => Self::Interactive,
            "auth:vault" => Self::Vault,
            "auth:none" => Self::None,
            _ => {
                let name = text.strip_prefix("color:")?;
                Self::Color(
                    TabColor::ALL
                        .into_iter()
                        .find(|c| c.label().eq_ignore_ascii_case(name))?,
                )
            }
        })
    }

    pub(super) fn matches(self, profile: ProfileState<'_>) -> bool {
        match self {
            Self::Open => profile.open_panes > 0,
            Self::Multiple => profile.open_panes > 1,
            Self::Pinned => profile.pinned,
            Self::Startup => profile.startup,
            Self::Color(color) => color == profile.color,
            Self::Ssh => profile.auth.is_some(),
            Self::Local => profile.auth.is_none(),
            Self::Jump => !profile.jumps.is_empty(),
            Self::Key => matches!(profile.auth, Some(Authentication::Identity { .. })),
            Self::Certificate => matches!(
                profile.auth,
                Some(
                    Authentication::Identity {
                        certificate: Some(_),
                        ..
                    } | Authentication::AgentCertificate { .. }
                )
            ),
            Self::Agent => profile.auth.is_some_and(Authentication::uses_agent),
            Self::Password => matches!(profile.auth, Some(Authentication::Password)),
            Self::Interactive => matches!(profile.auth, Some(Authentication::KeyboardInteractive)),
            Self::Vault => matches!(profile.auth, Some(Authentication::WindowsVault { .. })),
            Self::None => matches!(profile.auth, Some(Authentication::None)),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Multiple => "Multiple panes",
            Self::Pinned => "Pinned",
            Self::Startup => "Startup",
            Self::Color(TabColor::None) => "No color",
            Self::Color(color) => color.label(),
            Self::Ssh => "SSH",
            Self::Local => "Local",
            Self::Jump => "Jump host",
            Self::Key => "Key file",
            Self::Certificate => "Certificate",
            Self::Agent => "Agent",
            Self::Password => "Password",
            Self::Interactive => "Keyboard-interactive",
            Self::Vault => "Windows vault",
            Self::None => "Keyless",
        }
    }
}

impl Query {
    pub fn profiles(input: &str) -> Self {
        Self::from_tokens(
            tokenize(&input.to_lowercase()),
            fuzzy::can_abbreviate_name,
            Syntax::Profiles,
        )
    }

    pub fn needs_profile_panes(&self) -> bool {
        self.groups.iter().flatten().any(|term| {
            matches!(
                term.mode,
                MatchMode::Profile(Filter::Open | Filter::Multiple)
            )
        })
    }

    pub fn rank_profile(
        &self,
        profile: ProfileState<'_>,
        name: &str,
        details: &str,
    ) -> Option<Rank> {
        self.rank_scoped_fields(
            [(name, true), (details, false)].into_iter(),
            Some(Subject::Profile(profile)),
        )
        .map(|(rank, _)| rank)
    }

    pub fn profile_highlights(
        &self,
        profile: ProfileState<'_>,
        name: &str,
        details: &str,
    ) -> Highlights {
        self.highlight_scoped_fields(
            [(name, true), (details, false)],
            Some(Subject::Profile(profile)),
        )
    }

    pub fn profile_labels(&self, profile: ProfileState<'_>) -> Vec<String> {
        let mut labels = Vec::new();
        for term in self.groups.iter().flatten() {
            if term.excluded {
                continue;
            }
            if let MatchMode::Profile(filter) = term.mode
                && filter.matches(profile)
                // The adjacent pane count already shows these matches.
                && !matches!(filter, Filter::Local | Filter::Ssh | Filter::Open | Filter::Multiple)
                && !labels.iter().any(|label| label == filter.label())
            {
                labels.push(filter.label().to_owned());
            }
            if let MatchMode::ProfileAddress(filter) = term.mode
                && let Some(host) = filter.matching_jump(profile, &term.text)
            {
                let via = format!("Via {}", approval_text_preview(host, 120));
                if !labels.contains(&via) {
                    labels.push(via);
                }
            }
        }
        labels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::SshOptions;

    #[test]
    fn profile_constraints_use_the_destination_and_leave_quoted_text_literal() {
        let mut catalog = Profiles::default();
        let name = "East is:startup";
        let ssh: SshOptions = serde_json::from_value(serde_json::json!({
            "user":"ops", "host":"service", "auth":"identity", "identity":"secret-path",
            "certificate":"secret-certificate", "tab_color":"blue",
            "proxy_jump":[{"user":"bastion","host":"gateway","auth":"password"}]
        }))
        .unwrap();
        catalog.profiles.insert(name.into(), ssh);
        catalog.pinned_profiles.insert(name.into());
        let profile = ProfileState::new(&catalog, name);
        let found = |input: &str| {
            let query = Query::profiles(input);
            query
                .rank_profile(profile, name, "ops@service:22")
                .map(|_| query.profile_labels(profile))
        };
        assert_eq!(
            found("type:ssh is:pinned color:Blue has:jump auth:key auth:certificate !auth:agent")
                .unwrap(),
            ["Pinned", "Blue", "Jump host", "Key file", "Certificate"]
        );
        assert_eq!(
            found("auth:agent | auth:key ^ea :22$ auth:key").unwrap(),
            ["Key file"]
        );
        assert!(found("'is:startup").is_some());
        assert!(found("is:startup$").is_some());
        assert!(found(r"^east\ is:startup$").is_some());
        for term in [
            "is:startup",
            "!has:jump",
            "auth:password",
            "type:local",
            "secret-path",
            "bastion",
        ] {
            assert!(found(term).is_none(), "{term}");
        }
        let query = Query::profiles("has:jump ea :22$");
        let [label, endpoint] = query.profile_highlights(profile, name, "ops@service:22");
        assert_eq!(label, [0..1, 1..2]);
        assert_eq!(endpoint, [11..12, 12..13, 13..14]);
    }

    #[test]
    fn profile_address_filters_keep_names_users_hosts_and_ports_separate() {
        let mut catalog = Profiles::default();
        let name = "host:conclav.dev";
        let ssh: SshOptions = serde_json::from_value(serde_json::json!({
            "user":"ops@east", "host":"prod.conclav.io", "port":2222, "auth":"none",
            "proxy_jump":[
                {"user":"hidden-user","host":"entry", "auth":"none"},
                {"user":"ops","host":"Bastion.DEV","auth":"identity","identity":"sensitive-key"}
            ]
        }))
        .unwrap();
        catalog.profiles.insert(name.into(), ssh);
        let state = ProfileState::new(&catalog, name);
        let address = "ops@east@prod.conclav.io:2222";
        let found = |input: &str| {
            let q = Query::profiles(input);
            q.rank_profile(state, name, address)
                .map(|_| q.profile_labels(state))
        };
        assert_eq!(
            found("user:^ops@east$ host:conclav.IO$ port:2222 via:^bastion via:dev").unwrap(),
            ["Via Bastion.DEV"]
        );
        assert_eq!(
            found("via:ENTRY via:dev").unwrap(),
            ["Via entry", "Via Bastion.DEV"]
        );
        assert!(found("host:^prod !via:other port:22 | port:2222").is_some());
        assert!(found("'host:conclav.dev").is_some());
        assert!(found("^host:conclav.dev$").is_some());
        for term in [
            "host:conclav.dev",
            "user:prod",
            "port:22",
            "host:2222",
            "host:^conclav.io$",
            "host:bastion",
            "via:prod",
            "via:hidden-user",
            "via:sensitive-key",
            "!via:dev$",
            "via:ops",
        ] {
            assert!(found(term).is_none(), "{term}");
        }
        assert!(
            Query::profiles("!via:entry")
                .rank_profile(ProfileState::new(&catalog, "Local"), "Local", "Local")
                .is_some()
        );
    }

    #[test]
    fn scoped_address_highlights_use_the_right_field_with_ipv6_and_unicode() {
        let mut catalog = Profiles::default();
        let ssh: SshOptions = serde_json::from_value(serde_json::json!({
            "user":"Écho@22", "host":"2001:db8::22", "port":22, "auth":"none",
            "proxy_jump":[{"user":"hop","host":"2001:db8::1","auth":"none"}]
        }))
        .unwrap();
        catalog.profiles.insert("22".into(), ssh);
        let state = ProfileState::new(&catalog, "22");
        let address = "Écho@22@[2001:db8::22]:22";
        let q = Query::profiles("user:^é host:22$ port:22 via:^[2001:DB8::1]$");
        assert!(q.rank_profile(state, "22", address).is_some());
        let [name, ranges] = q.profile_highlights(state, "22", address);
        assert!(name.is_empty());
        let host = address.find("22]").unwrap();
        let port = address.len() - 2;
        assert_eq!(
            ranges,
            [
                0..2,
                host..host + 1,
                host + 1..host + 2,
                port..port + 1,
                port + 1..port + 2
            ]
        );
        assert!(
            Query::profiles("host:^[2001:db8::22]$")
                .rank_profile(state, "22", address)
                .is_some()
        );
    }

    #[test]
    fn open_profile_filters_use_the_count_and_respect_query_operators() {
        let catalog = Profiles::default();
        let found = |text, count| {
            let query = Query::profiles(text);
            let mut profile = ProfileState::new(&catalog, "is:open");
            profile.open_panes = count;
            query.rank_profile(profile, "is:open", "Local").is_some()
        };
        assert!(!found("is:open", 0));
        assert!(found("!is:open", 0));
        assert!(found("is:open !is:multiple", 1));
        assert!(!found("is:multiple", 1));
        assert!(found("is:pinned | is:multiple", 2));
        assert!(Query::profiles("!is:open").needs_profile_panes());
        assert!(!Query::profiles("'is:open").needs_profile_panes());
        assert!(found("'is:open", 0));
    }

    #[test]
    fn local_profiles_are_never_ssh_profiles_with_no_authentication() {
        let mut catalog = Profiles::default();
        catalog.local.insert(
            "Lab".into(),
            serde_json::from_value(serde_json::json!({
                "executable":"pwsh.exe", "tab_color":"red"
            }))
            .unwrap(),
        );
        catalog.startup_profile = Some("Lab".into());
        let profile = ProfileState::new(&catalog, "Lab");
        assert!(
            Query::profiles("type:local is:startup color:red !is:pinned")
                .rank_profile(profile, "Lab", "Local")
                .is_some()
        );
        assert!(
            Query::profiles("auth:none | type:ssh")
                .rank_profile(profile, "Lab", "Local")
                .is_none()
        );
    }
}
