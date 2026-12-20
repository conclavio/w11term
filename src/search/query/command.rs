//! Command palette filters use the binding snapshot that produced each row.
use super::{Field, Highlights, MatchMode, Query, Rank, Subject, Syntax, tokenize};
use crate::shortcuts::{Action, Chord};

#[derive(Clone, Copy)]
pub struct CommandBinding {
    pub action: Action,
    pub current: Option<Chord>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    Remappable,
    Assigned,
    Unassigned,
    Customized,
}

impl Filter {
    pub(super) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "is:remappable" => Self::Remappable,
            "is:assigned" => Self::Assigned,
            "is:unassigned" => Self::Unassigned,
            "is:customized" => Self::Customized,
            _ => return None,
        })
    }

    pub(super) fn matches(self, binding: CommandBinding) -> bool {
        match self {
            Self::Remappable => true,
            Self::Assigned => binding.current.is_some(),
            Self::Unassigned => binding.current.is_none(),
            Self::Customized => binding.current != binding.action.binding().default_chord(),
        }
    }
}

impl Query {
    pub fn commands(input: &str) -> Self {
        let folded = input.to_lowercase();
        Self::from_tokens(tokenize(&folded), |_| true, Syntax::Commands)
    }

    pub fn uses_binding_filters(&self) -> bool {
        self.groups
            .iter()
            .flatten()
            .any(|term| matches!(term.mode, MatchMode::Binding(_)))
    }

    pub fn rank_command(
        &self,
        binding: Option<CommandBinding>,
        label: &str,
        folded_label: &str,
        folded_chord: &str,
    ) -> Option<Rank> {
        let mut fields = [
            Field::new(label, folded_label, true),
            Field::new("", folded_chord, false),
        ];
        self.match_fields(&mut fields, None, binding.map(Subject::Binding))
            .map(|(rank, _)| rank)
    }

    pub fn command_highlights(
        &self,
        binding: Option<CommandBinding>,
        label: &str,
        chord: &str,
    ) -> Highlights {
        self.highlight_scoped_fields(
            [(label, true), (chord, false)],
            binding.map(Subject::Binding),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(query: &str, binding: Option<CommandBinding>) -> bool {
        Query::commands(query)
            .rank_command(binding, "Rename tab", "rename tab", "")
            .is_some()
    }

    #[test]
    fn fixed_commands_are_distinct_from_actions_that_can_take_a_key() {
        for filter in [
            "is:remappable",
            "is:assigned",
            "is:unassigned",
            "is:customized",
        ] {
            assert!(!matches(filter, None), "{filter}");
            assert!(matches(&format!("!{filter}"), None));
        }
        let unassigned = Some(CommandBinding {
            action: Action::RenameTab,
            current: None,
        });
        assert!(matches(
            "is:remappable is:unassigned !is:customized rnmtb",
            unassigned
        ));
        assert!(!matches("is:assigned", unassigned));
        let cleared = Some(CommandBinding {
            action: Action::FocusRight,
            current: None,
        });
        assert!(matches("is:UNASSIGNED is:customized", cleared));
        let default = Some(CommandBinding {
            action: Action::FocusRight,
            current: Action::FocusRight.binding().default_chord(),
        });
        assert!(matches("is:assigned !is:customized", default));
        assert!(!matches("is:customized", default));
    }

    #[test]
    fn filters_compose_with_alternatives_and_highlight_only_matching_text() {
        let assigned = Some(CommandBinding {
            action: Action::RenameTab,
            current: Some("F13".parse().unwrap()),
        });
        let query = Query::commands("is:unassigned | is:customized ^ren F13$");
        assert!(query.uses_binding_filters());
        assert!(
            query
                .rank_command(assigned, "Rename tab", "rename tab", "f13")
                .is_some()
        );
        for spans in query.command_highlights(assigned, "Rename tab", "F13") {
            assert_eq!(spans, [0..1, 1..2, 2..3]);
        }
        assert!(
            query
                .rank_command(None, "Rename tab", "rename tab", "f13")
                .is_none()
        );
    }

    #[test]
    fn only_complete_unquoted_filters_in_the_command_palette_are_special() {
        for query in [
            Query::commands("'is:assigned"),
            Query::commands("is:assign"),
            Query::new("is:assigned"),
        ] {
            assert!(!query.uses_binding_filters());
            assert!(query.rank("is:assigned", "is:assigned", "").is_some());
        }
    }
}
