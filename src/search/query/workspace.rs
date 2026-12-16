//! Workspace filters use layout metadata and the current profile catalog.
use super::{MatchMode, Query, Rank, Subject, Syntax, fuzzy, tokenize};

#[derive(Clone, Copy, Default)]
pub struct WorkspaceState {
    pub pinned: bool,
    pub startup: bool,
    pub split: bool,
    pub command: bool,
    pub missing: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Filter {
    Pinned,
    Startup,
    Split,
    Command,
    Missing,
}

impl Filter {
    pub(super) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "is:pinned" => Self::Pinned,
            "is:startup" => Self::Startup,
            "is:split" => Self::Split,
            "has:command" => Self::Command,
            "has:missing" => Self::Missing,
            _ => return None,
        })
    }

    pub(super) fn matches(self, state: WorkspaceState) -> bool {
        match self {
            Self::Pinned => state.pinned,
            Self::Startup => state.startup,
            Self::Split => state.split,
            Self::Command => state.command,
            Self::Missing => state.missing,
        }
    }
}

impl Query {
    /// Return the literal name preference separately so constraints do not
    /// demote an exact name match or affect the order of a filter-only search.
    pub fn workspaces(input: &str) -> (String, Self) {
        let folded = input.trim().to_lowercase();
        let query = Self::from_tokens(
            tokenize(&folded),
            fuzzy::can_abbreviate_name,
            Syntax::Workspaces,
        );
        let terms = || query.groups.iter().flatten();
        let ranking = if terms().any(|term| matches!(term.mode, MatchMode::Workspace(_))) {
            terms()
                .filter(|term| !term.excluded && !term.text.is_empty())
                .map(|term| term.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            folded
        };
        (ranking, query)
    }

    pub fn rank_workspace<T: AsRef<str>>(
        &self,
        state: WorkspaceState,
        fields: impl Iterator<Item = (T, bool)>,
    ) -> Option<Rank> {
        self.rank_scoped_fields(fields, Some(Subject::Workspace(state)))
            .map(|(rank, _)| rank)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_constraints_use_the_shared_query_operators_and_stay_local() {
        let state = WorkspaceState {
            startup: true,
            split: true,
            ..Default::default()
        };
        let title = "is:pinned has:command release log";
        let found = |text: &str| {
            Query::workspaces(text)
                .1
                .rank_workspace(state, [(title, true)].into_iter())
                .is_some()
        };
        for text in [
            "IS:STARTUP is:split !has:missing",
            "is:pinned | is:split rlog",
            "has:missing | log$",
            "'is:pinned",
            "'has:command'",
            r"^is:pinned\ has:command",
            "is:startup !is:pinned",
        ] {
            assert!(found(text), "{text}");
        }
        for text in [
            "is:pinned",
            "has:command",
            "is:split !is:startup",
            "is:pinned | has:missing",
            "!is:split | !is:startup",
            "'is:startup",
        ] {
            assert!(!found(text), "{text}");
        }
        assert_eq!(
            Query::workspaces("is:split Release !has:command").0,
            "release"
        );
        assert_eq!(Query::workspaces("!is:startup | has:command").0, "");
        assert!(
            Query::names_and_details("has:command")
                .rank(title, title, "")
                .is_some()
        );
    }
}
