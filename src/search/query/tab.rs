//! Tab filters are constraints, never extra text added to a tab title.
use super::{MatchMode, Query, Rank, Subject};
use crate::options::TabColor;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TabState {
    pub pinned: bool,
    pub split: bool,
    pub zoomed: bool,
    pub unread: bool,
    pub color: TabColor,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Filter {
    Pinned,
    Split,
    Zoomed,
    Unread,
    Color(TabColor),
}

impl Filter {
    pub(super) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "is:pinned" => Self::Pinned,
            "is:split" => Self::Split,
            "is:zoomed" => Self::Zoomed,
            "is:unread" => Self::Unread,
            _ => {
                let name = text.strip_prefix("color:")?;
                let color = TabColor::ALL
                    .into_iter()
                    .find(|c| c.label().eq_ignore_ascii_case(name))?;
                Self::Color(color)
            }
        })
    }

    pub(super) fn matches(self, state: TabState) -> bool {
        match self {
            Self::Pinned => state.pinned,
            Self::Split => state.split,
            Self::Zoomed => state.zoomed,
            Self::Unread => state.unread,
            Self::Color(color) => state.color == color,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Pinned => "Pinned",
            Self::Split => "Split",
            Self::Zoomed => "Zoomed",
            Self::Unread => "Unread",
            Self::Color(TabColor::None) => "No color",
            Self::Color(color) => color.label(),
        }
    }
}

impl Query {
    pub fn has_tab_filters(&self) -> bool {
        self.groups
            .iter()
            .flatten()
            .any(|term| matches!(term.mode, MatchMode::Tab(_)))
    }

    /// The final field is the candidate tab title. Report whether a positive
    /// term matched it so a negated active title alone cannot select a sibling.
    pub fn rank_window_tab<'a>(
        &self,
        state: TabState,
        fields: impl Iterator<Item = (&'a str, &'a str, bool)>,
    ) -> Option<(Rank, bool)> {
        if self.is_empty() {
            return Some(Default::default());
        }
        let mut fields: Vec<_> = fields
            .map(|(text, folded, fuzzy)| super::Field::new(text, folded, fuzzy))
            .collect();
        self.match_fields(&mut fields, None, Some(Subject::Tab(state)))
    }

    /// Rank the same tab state against its caption and each individual pane.
    /// The boolean reports whether the folder explains a positive match.
    pub fn rank_tab<'a>(
        &self,
        state: TabState,
        fields: impl Iterator<Item = (&'a str, bool)>,
        folder: Option<&'a str>,
    ) -> Option<(Rank, bool)> {
        self.rank_scoped_fields(
            fields.chain(folder.map(|path| (path, false))),
            Some(Subject::Tab(state)),
        )
        .map(|(rank, last)| (rank, folder.is_some() && last))
    }

    /// Only annotate predicates the user asked for, particularly in OR queries.
    pub fn tab_labels(&self, state: TabState) -> Vec<&'static str> {
        let mut labels = Vec::new();
        for term in self.groups.iter().flatten() {
            if let MatchMode::Tab(filter) = term.mode
                && !term.excluded
                && filter.matches(state)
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
    use crate::search::query::SearchLevel;

    #[test]
    fn tab_filters_are_exact_composable_and_can_be_quoted() {
        let tab = TabState {
            pinned: true,
            split: true,
            zoomed: true,
            color: TabColor::Blue,
            ..Default::default()
        };
        let title = "is:unread color:red build";
        let found = |input: &str| {
            let (_, _, query) = Query::by_position(input, SearchLevel::Tab).unwrap();
            query
                .rank_tab(tab, [(title, true)].into_iter(), None)
                .map(|_| query.tab_labels(tab))
        };
        assert_eq!(
            found("is:Pinned is:split is:zoomed !is:unread color:blue build").unwrap(),
            ["Pinned", "Split", "Zoomed", "Blue"]
        );
        assert_eq!(
            found("color:red | color:blue is:split is:split").unwrap(),
            ["Blue", "Split"]
        );
        for query in [
            "is:unread",
            "color:red",
            "!is:split",
            "!color:blue",
            "color:none",
            "is:unread | color:purple",
        ] {
            assert!(found(query).is_none(), "{query}");
        }
        for literal in ["'is:unread", "^is:unread", "'color:red", "build !is:unread"] {
            assert!(found(literal).unwrap().is_empty(), "{literal}");
        }
        for level in [SearchLevel::Pane, SearchLevel::Window] {
            let (_, _, text) = Query::by_position("is:unread", level).unwrap();
            assert!(text.rank(title, title, "").is_some());
        }
    }
}
