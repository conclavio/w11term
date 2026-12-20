//! Palette constraints share one snapshot with action highlighting and key editing.
use super::{Field, Highlights, MatchMode, Query, Rank, Subject, Syntax, tokenize};
use crate::shortcuts::{Action, Chord};

#[derive(Clone, Copy)]
pub struct CommandBinding {
    pub action: Action,
    pub current: Option<Chord>,
}

#[derive(Default, Clone, Copy)]
pub struct CommandState {
    pub binding: Option<CommandBinding>,
    pub pinned: bool,
    pub recent: bool,
    pub available: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    Remappable,
    Assigned,
    Unassigned,
    Customized,
    Pinned,
    Recent,
    Available(bool),
}

impl Filter {
    pub(super) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "is:remappable" => Self::Remappable,
            "is:assigned" => Self::Assigned,
            "is:unassigned" => Self::Unassigned,
            "is:customized" => Self::Customized,
            "is:pinned" => Self::Pinned,
            "is:recent" => Self::Recent,
            "is:available" => Self::Available(true),
            "is:unavailable" => Self::Available(false),
            _ => return None,
        })
    }

    pub(super) fn matches(self, state: CommandState) -> bool {
        match self {
            Self::Pinned => state.pinned,
            Self::Recent => state.recent,
            Self::Available(wanted) => state.available == wanted,
            Self::Remappable => state.binding.is_some(),
            Self::Assigned => state
                .binding
                .is_some_and(|binding| binding.current.is_some()),
            Self::Unassigned => state
                .binding
                .is_some_and(|binding| binding.current.is_none()),
            Self::Customized => state
                .binding
                .is_some_and(|binding| binding.current != binding.action.binding().default_chord()),
        }
    }
}

impl Query {
    pub fn commands(input: &str) -> Self {
        let folded = input.to_lowercase();
        Self::from_tokens(tokenize(&folded), |_| true, Syntax::Commands)
    }

    pub fn uses_command_filters(&self) -> bool {
        self.groups
            .iter()
            .flatten()
            .any(|term| matches!(term.mode, MatchMode::Command(_)))
    }

    pub fn rank_command(
        &self,
        state: CommandState,
        fields: [(&str, &str, bool); 2],
    ) -> Option<Rank> {
        let mut fields = fields.map(|(label, folded, fuzzy)| Field::new(label, folded, fuzzy));
        self.match_fields(&mut fields, None, Some(Subject::Command(state)))
            .map(|(rank, _)| rank)
    }

    pub fn command_highlights(&self, state: CommandState, fields: [(&str, bool); 2]) -> Highlights {
        self.highlight_scoped_fields(fields, Some(Subject::Command(state)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(query: &str, binding: Option<CommandBinding>) -> bool {
        Query::commands(query)
            .rank_command(
                CommandState {
                    binding,
                    ..Default::default()
                },
                [("Rename tab", "rename tab", true), ("", "", false)],
            )
            .is_some()
    }

    #[test]
    fn fixed_and_saved_actions_can_be_filtered_by_pin_history_and_availability() {
        let state = CommandState {
            pinned: true,
            recent: true,
            available: true,
            binding: None,
        };
        let fields = [
            ("Disk checks", "disk checks", true),
            ("Insert disk checks", "insert disk checks", true),
        ];
        let query = Query::commands("is:pinned is:recent !is:unavailable !is:remappable disk");
        assert!(query.rank_command(state, fields).is_some());
        assert!(
            query
                .rank_command(
                    CommandState {
                        recent: false,
                        ..state
                    },
                    fields
                )
                .is_none()
        );
        assert!(
            Query::commands("is:unavailable | is:assigned")
                .rank_command(state, fields)
                .is_none()
        );
        assert!(
            Query::commands("is:available 'is:pinned")
                .rank_command(state, fields)
                .is_none()
        );
        let [name, label] =
            query.command_highlights(state, [("Disk checks", true), ("Insert disk checks", true)]);
        assert_eq!(name, [0..1, 1..2, 2..3, 3..4]);
        assert!(label.is_empty());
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
        assert!(query.uses_command_filters());
        let state = CommandState {
            binding: assigned,
            ..Default::default()
        };
        let fields = [("Rename tab", "rename tab", true), ("F13", "f13", false)];
        assert!(query.rank_command(state, fields).is_some());
        for spans in query.command_highlights(state, [("Rename tab", true), ("F13", false)]) {
            assert_eq!(spans, [0..1, 1..2, 2..3]);
        }
        assert!(
            query
                .rank_command(CommandState::default(), fields)
                .is_none()
        );
    }

    #[test]
    fn only_complete_unquoted_filters_in_the_command_palette_are_special() {
        for query in [
            Query::commands("'is:assigned"),
            Query::commands("is:assign"),
            Query::new("is:assigned"),
            Query::new("is:pinned"),
        ] {
            assert!(!query.uses_command_filters());
            assert!(
                query
                    .rank("is:assigned is:pinned", "is:assigned is:pinned", "")
                    .is_some()
            );
        }
    }
}
