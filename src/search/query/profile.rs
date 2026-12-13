//! Profile metadata is matched separately from the display name and endpoint.
use super::{Highlights, MatchMode, Query, Rank, Subject, Syntax, fuzzy, tokenize};
use crate::options::{Authentication, Profiles, TabColor};

#[derive(Clone, Copy)]
pub struct ProfileState<'a> {
    pub open_panes: usize,
    pinned: bool,
    startup: bool,
    color: TabColor,
    jump: bool,
    auth: Option<&'a Authentication>,
}

impl<'a> ProfileState<'a> {
    pub fn new(catalog: &'a Profiles, name: &str) -> Self {
        let ssh = catalog.profiles.get(name);
        Self {
            pinned: catalog.pinned_profiles.contains(name),
            open_panes: 0,
            startup: catalog.startup_profile.as_deref() == Some(name),
            color: ssh
                .map(|s| s.tab_color)
                .or_else(|| catalog.local.get(name).map(|local| local.tab_color))
                .unwrap_or_default(),
            jump: ssh.is_some_and(|s| !s.proxy_jump.is_empty()),
            auth: ssh.map(|s| &s.authentication),
        }
    }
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
            Self::Jump => profile.jump,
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

    pub fn profile_labels(&self, profile: ProfileState<'_>) -> Vec<&'static str> {
        let mut labels = Vec::new();
        for term in self.groups.iter().flatten() {
            if let MatchMode::Profile(filter) = term.mode
                && !term.excluded
                && filter.matches(profile)
                // The adjacent pane count already shows these matches.
                && !matches!(filter, Filter::Local | Filter::Ssh | Filter::Open | Filter::Multiple)
                && !labels.contains(&filter.label())
            {
                labels.push(filter.label());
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
