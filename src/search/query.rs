//! Fuzzy text queries for pickers and saved reports.

use self::fuzzy::Label;
use std::{cmp::Reverse, ops::Range};

mod alert;
mod command;
mod fuzzy;
mod profile;
mod tab;
mod workspace;
pub use command::{CommandBinding, CommandState};
pub use profile::ProfileState;
pub use tab::{ActivityFilter, TabState};
pub use workspace::WorkspaceState;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Syntax {
    Text,
    Commands,
    Runs,
    Tabs,
    Alerts,
    Profiles,
    Workspaces,
}

#[derive(Clone, Copy)]
enum Subject<'a> {
    Run(u64),
    Command(CommandState),
    Tab(TabState),
    Alert(&'a crate::events::Notice),
    Profile(ProfileState<'a>),
    Workspace(WorkspaceState),
}

type Rank = (usize, Reverse<i64>);
type Highlights = [Vec<Range<usize>>; 2];
type Token = Vec<(char, bool)>;

pub struct Query {
    groups: Vec<Vec<Term>>,
    can_fuzz: fn(&str) -> bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SearchLevel {
    Window,
    Tab,
    Pane,
}

#[derive(Default, PartialEq, Eq)]
pub struct Positions {
    pub window: Option<u64>,
    pub tab: Option<u64>,
    pub pane: Option<u64>,
}

struct Term {
    text: String,
    mode: MatchMode,
    excluded: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MatchMode {
    Fuzzy,
    Contains,
    Word,
    Prefix,
    Suffix,
    Whole,
    RunId(u64),
    Command(command::Filter),
    Tab(tab::Filter),
    Alert(alert::Filter),
    Profile(profile::Filter),
    ProfileAddress(profile::AddressFilter),
    Workspace(workspace::Filter),
}

#[derive(Clone, Copy)]
enum Match {
    Literal { column: usize, start: usize },
    Fuzzy { column: usize, score: i64 },
    Constraint,
}

struct Field<'a> {
    original: &'a str,
    folded: &'a str,
    abbreviate: bool,
    letters: Option<Label>,
}

impl<'a> Field<'a> {
    fn new(original: &'a str, folded: &'a str, abbreviate: bool) -> Self {
        Self {
            original,
            folded,
            abbreviate,
            letters: None,
        }
    }

    fn letters(&mut self) -> &Label {
        self.letters
            .get_or_insert_with(|| Label::new(self.original))
    }

    fn mark(&mut self, start: usize, term: &str, ranges: &mut Vec<Range<usize>>) {
        let folded = self.folded;
        self.letters().mark_literal(folded, start, term, ranges);
    }
}

impl Query {
    pub fn new(input: &str) -> Self {
        let folded = input.to_lowercase();
        Self::from_tokens(tokenize(&folded), |_| true, Syntax::Text)
    }

    pub fn within_window(input: &str) -> Option<(Option<u64>, String, Self)> {
        let (positions, ranking, terms) = Self::by_position(input, SearchLevel::Window)?;
        Some((positions.window, ranking, terms))
    }

    /// Bare position pairs constrain the entire query. Escaping the space
    /// or using a quote or anchor searches the text of a title instead.
    pub fn by_position(input: &str, level: SearchLevel) -> Option<(Positions, String, Self)> {
        let folded = input.to_lowercase();
        let mut tokens = tokenize(&folded).peekable();
        let mut positions = Positions::default();
        let mut terms = Vec::new();
        while let Some(token) = tokens.next() {
            let bare = |name: &str| token.iter().copied().eq(name.chars().map(|ch| (ch, false)));
            let scope = if bare("window") {
                Some(&mut positions.window)
            } else if level != SearchLevel::Window && bare("tab") {
                Some(&mut positions.tab)
            } else if level == SearchLevel::Pane && bare("pane") {
                Some(&mut positions.pane)
            } else {
                None
            };
            if let Some(slot) = scope
                && let Some(number) = tokens.peek()
                && number
                    .iter()
                    .all(|(ch, escaped)| !escaped && ch.is_ascii_digit())
            {
                let id = numeric_id(number)?;
                tokens.next();
                if slot.replace(id).is_some_and(|previous| previous != id) {
                    return None;
                }
            } else {
                terms.push(token);
            }
        }
        let ranking = terms
            .iter()
            .map(|token| token.iter().map(|&(ch, _)| ch).collect::<String>())
            .collect::<Vec<_>>()
            .join(" ");
        Some((
            positions,
            ranking,
            Self::from_tokens(
                terms.into_iter(),
                fuzzy::can_abbreviate_name,
                if level == SearchLevel::Tab {
                    Syntax::Tabs
                } else {
                    Syntax::Text
                },
            ),
        ))
    }

    fn from_tokens(
        tokens: impl Iterator<Item = Token>,
        can_fuzz: fn(&str) -> bool,
        syntax: Syntax,
    ) -> Self {
        let mut tokens = tokens.peekable();
        let is_bar = |token: &Token| token.as_slice() == [('|', false)];
        let mut groups = Vec::new();
        while let Some(first) = tokens.next() {
            let mut group = vec![Term::new(&first, syntax)];
            // A standalone bar joins its neighboring terms into one alternative group.
            while tokens.next_if(is_bar).is_some() {
                let Some(next) = tokens.next_if(|token| !is_bar(token)) else {
                    break;
                };
                group.push(Term::new(&next, syntax));
            }
            groups.push(group);
        }
        Self { groups, can_fuzz }
    }

    pub fn names_and_details(input: &str) -> Self {
        Self {
            can_fuzz: fuzzy::can_abbreviate_name,
            ..Self::new(input)
        }
    }

    pub fn group_runs(input: &str) -> Self {
        let folded = input.to_lowercase();
        Self::from_tokens(tokenize(&folded), fuzzy::can_abbreviate_name, Syntax::Runs)
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn has_exclusions(&self) -> bool {
        self.groups.iter().flatten().any(|term| term.excluded)
    }

    pub fn rank(&self, label: &str, folded_label: &str, folded_chord: &str) -> Option<Rank> {
        self.rank_fields([(label, folded_label, true), ("", folded_chord, false)])
    }

    pub fn rank_fields<const N: usize>(&self, fields: [(&str, &str, bool); N]) -> Option<Rank> {
        self.match_fields(
            &mut fields.map(|(text, folded, abbreviate)| Field::new(text, folded, abbreviate)),
            None,
            None,
        )
        .map(|(rank, _)| rank)
    }

    pub fn rank_text_fields<T: AsRef<str>>(
        &self,
        fields: impl Iterator<Item = (T, bool)>,
    ) -> Option<Rank> {
        self.rank_scoped_fields(fields, None).map(|(rank, _)| rank)
    }

    /// Include a literal detail in filtering. Return whether a positive term
    /// used it so a picker can explain the match without cluttering other rows.
    pub fn rank_with_detail<'a>(
        &self,
        fields: impl Iterator<Item = (&'a str, bool)>,
        detail: &'a str,
    ) -> Option<(Rank, bool)> {
        self.rank_scoped_fields(fields.chain(std::iter::once((detail, false))), None)
    }

    pub fn rank_group_run<const N: usize>(
        &self,
        run: u64,
        fields: [(&str, bool); N],
    ) -> Option<Rank> {
        self.rank_scoped_fields(fields.into_iter(), Some(Subject::Run(run)))
            .map(|(rank, _)| rank)
    }

    fn rank_scoped_fields<T: AsRef<str>>(
        &self,
        fields: impl Iterator<Item = (T, bool)>,
        subject: Option<Subject<'_>>,
    ) -> Option<(Rank, bool)> {
        if self.is_empty() {
            return Some(Default::default());
        }
        let fields: Vec<_> = fields
            .map(|(text, abbreviate)| {
                let folded = text.as_ref().to_lowercase();
                (text, folded, abbreviate)
            })
            .collect();
        let mut fields: Vec<_> = fields
            .iter()
            .map(|(text, folded, abbreviate)| Field::new(text.as_ref(), folded, *abbreviate))
            .collect();
        self.match_fields(&mut fields, None, subject)
    }

    pub fn highlights(&self, label: &str, chord: &str) -> Highlights {
        self.highlight_fields([(label, true), (chord, false)])
    }

    pub fn highlight_fields<const N: usize>(
        &self,
        fields: [(&str, bool); N],
    ) -> [Vec<Range<usize>>; N] {
        self.highlight_scoped_fields(fields, None)
    }

    fn highlight_scoped_fields<const N: usize>(
        &self,
        fields: [(&str, bool); N],
        subject: Option<Subject<'_>>,
    ) -> [Vec<Range<usize>>; N] {
        let mut ranges = [const { Vec::new() }; N];
        let folded = fields.map(|(text, _)| text.to_lowercase());
        let mut fields = std::array::from_fn::<_, N, _>(|index| {
            let (text, abbreviate) = fields[index];
            Field::new(text, &folded[index], abbreviate)
        });
        let result = self.match_fields(&mut fields, Some(&mut ranges), subject);
        if result.is_some() {
            ranges
        } else {
            [const { Vec::new() }; N]
        }
    }

    fn match_fields(
        &self,
        fields: &mut [Field<'_>],
        mut ranges: Option<&mut [Vec<Range<usize>>]>,
        subject: Option<Subject<'_>>,
    ) -> Option<(Rank, bool)> {
        let mut fuzzy_terms = 0;
        let mut total_score = 0;
        let mut used_last_field = false;
        for group in &self.groups {
            let (term, matched) = group
                .iter()
                .filter_map(|term| {
                    Some((
                        term,
                        term.find(fields, (self.can_fuzz)(&term.text), subject)?,
                    ))
                })
                .min_by_key(|(_, matched)| match matched {
                    Match::Literal { .. } => (0, Reverse(0)),
                    Match::Constraint => (1, Reverse(0)),
                    Match::Fuzzy { score, .. } => (2, Reverse(*score)),
                })?;
            match matched {
                Match::Literal { column, .. } => used_last_field |= column + 1 == fields.len(),
                Match::Fuzzy { score, column } => {
                    used_last_field |= column + 1 == fields.len();
                    fuzzy_terms += 1;
                    total_score += score;
                }
                Match::Constraint => {}
            }
            if let Some(ranges) = ranges.as_deref_mut() {
                match matched {
                    Match::Literal { column, start } => {
                        fields[column].mark(start, &term.text, &mut ranges[column])
                    }
                    Match::Fuzzy { column, .. } => {
                        let _ = fields[column]
                            .letters()
                            .score(&term.text, Some(&mut ranges[column]));
                    }
                    Match::Constraint => (),
                }
            }
        }
        Some(((fuzzy_terms, Reverse(total_score)), used_last_field))
    }
}

fn numeric_id(token: &[(char, bool)]) -> Option<u64> {
    if token.iter().any(|&(_, escaped)| escaped) {
        return None;
    }
    token
        .iter()
        .map(|&(ch, _)| ch)
        .collect::<String>()
        .parse()
        .ok()
}

impl Term {
    fn new(original: &[(char, bool)], syntax: Syntax) -> Self {
        let excluded = original.starts_with(&[('!', false)]);
        let token = if excluded { &original[1..] } else { original };
        if syntax == Syntax::Runs
            && let Some(id) = token.strip_prefix(&[('#', false)]).and_then(numeric_id)
        {
            return Self {
                text: String::new(),
                mode: MatchMode::RunId(id),
                excluded,
            };
        }
        if matches!(
            syntax,
            Syntax::Commands
                | Syntax::Tabs
                | Syntax::Alerts
                | Syntax::Profiles
                | Syntax::Workspaces
        ) && token.contains(&(':', false))
            && !token.iter().any(|(_, escaped)| *escaped)
        {
            let text = token.iter().map(|&(c, _)| c).collect::<String>();
            if syntax == Syntax::Profiles
                && let Some((filter, value)) = profile::AddressFilter::parse(&text)
            {
                return Self {
                    text: value.to_owned(),
                    mode: MatchMode::ProfileAddress(filter),
                    excluded,
                };
            }
            let mode = match syntax {
                Syntax::Commands => command::Filter::parse(&text).map(MatchMode::Command),
                Syntax::Tabs => tab::Filter::parse(&text).map(MatchMode::Tab),
                Syntax::Alerts => alert::Filter::parse(&text).map(MatchMode::Alert),
                Syntax::Profiles => profile::Filter::parse(&text).map(MatchMode::Profile),
                Syntax::Workspaces => workspace::Filter::parse(&text).map(MatchMode::Workspace),
                _ => None,
            };
            if let Some(mode) = mode {
                return Self {
                    text: String::new(),
                    mode,
                    excluded,
                };
            }
        }
        let (mode, text) = if let Some(quoted) = token.strip_prefix(&[('\'', false)]) {
            if let Some(word) = quoted.strip_suffix(&[('\'', false)]) {
                (MatchMode::Word, word)
            } else {
                (MatchMode::Contains, quoted)
            }
        } else {
            let prefixed = token.strip_prefix(&[('^', false)]);
            let body = prefixed.unwrap_or(token);
            let suffixed = body.strip_suffix(&[('$', false)]);
            let mode = match (prefixed.is_some(), suffixed.is_some(), excluded) {
                (true, true, _) => MatchMode::Whole,
                (true, false, _) => MatchMode::Prefix,
                (false, true, _) => MatchMode::Suffix,
                (false, false, true) => MatchMode::Contains,
                (false, false, false) => MatchMode::Fuzzy,
            };
            (mode, suffixed.unwrap_or(body))
        };
        // A partially entered operator stays searchable as literal punctuation.
        if text.is_empty() {
            return Self {
                text: original.iter().map(|&(character, _)| character).collect(),
                mode: MatchMode::Contains,
                excluded: false,
            };
        }
        Self {
            text: text.iter().map(|&(character, _)| character).collect(),
            mode,
            excluded,
        }
    }

    fn find(
        &self,
        fields: &mut [Field<'_>],
        can_fuzz: bool,
        subject: Option<Subject<'_>>,
    ) -> Option<Match> {
        if let MatchMode::RunId(id) = self.mode {
            return (matches!(subject,Some(Subject::Run(run)) if run == id) != self.excluded)
                .then_some(Match::Constraint);
        }
        if let MatchMode::Command(filter) = self.mode {
            return (matches!(subject, Some(Subject::Command(state)) if filter.matches(state))
                != self.excluded)
                .then_some(Match::Constraint);
        }
        if let MatchMode::Tab(filter) = self.mode {
            return (matches!(subject,Some(Subject::Tab(tab)) if filter.matches(tab))
                != self.excluded)
                .then_some(Match::Constraint);
        }
        if let MatchMode::Workspace(filter) = self.mode {
            return (matches!(subject, Some(Subject::Workspace(state)) if filter.matches(state))
                != self.excluded)
                .then_some(Match::Constraint);
        }
        if let MatchMode::Profile(filter) = self.mode {
            return (matches!(subject, Some(Subject::Profile(state)) if filter.matches(state))
                != self.excluded)
                .then_some(Match::Constraint);
        }
        if let MatchMode::ProfileAddress(filter) = self.mode {
            let Subject::Profile(profile) = subject? else {
                return None;
            };
            let matched = filter.find(profile, fields.get(1)?.folded, &self.text);
            return if self.excluded {
                matched.is_none().then_some(Match::Constraint)
            } else {
                matched
            };
        }
        if let MatchMode::Alert(filter) = self.mode {
            return (matches!(subject,Some(Subject::Alert(row)) if filter.matches(row))
                != self.excluded)
                .then_some(Match::Constraint);
        }
        let literal = fields.iter().enumerate().find_map(|(column, field)| {
            let start = self.mode.literal(field.folded, &self.text)?;
            Some(Match::Literal { column, start })
        });
        if self.excluded {
            return literal.is_none().then_some(Match::Constraint);
        }
        literal.or_else(|| {
            if self.mode == MatchMode::Fuzzy && can_fuzz {
                fields
                    .iter_mut()
                    .enumerate()
                    .filter(|(_, field)| field.abbreviate)
                    .filter_map(|(column, field)| {
                        Some((column, field.letters().score(&self.text, None)?))
                    })
                    .max_by_key(|&(column, score)| (score, Reverse(column)))
                    .map(|(column, score)| Match::Fuzzy { column, score })
            } else {
                None
            }
        })
    }
}

impl MatchMode {
    fn literal(self, field: &str, text: &str) -> Option<usize> {
        match self {
            Self::Fuzzy | Self::Contains => field.find(text),
            Self::Prefix => field.starts_with(text).then_some(0),
            Self::Suffix => field.strip_suffix(text).map(str::len),
            Self::Whole => (field == text).then_some(0),
            Self::RunId(_)
            | Self::Command(_)
            | Self::Tab(_)
            | Self::Workspace(_)
            | Self::Alert(_)
            | Self::Profile(_)
            | Self::ProfileAddress(_) => None,
            Self::Word => field.match_indices(text).find_map(|(start, matched)| {
                let end = start + matched.len();
                let word = |c: char| c.is_alphanumeric() || c == '_';
                let after = field[end..].chars().next();
                let before = field[..start].chars().next_back();
                (!before.is_some_and(word) && !after.is_some_and(word)).then_some(start)
            }),
        }
    }
}

fn tokenize(input: &str) -> impl Iterator<Item = Token> + '_ {
    let mut input = input.chars().peekable();
    std::iter::from_fn(move || {
        let mut token = Token::new();
        while let Some(character) = input.next() {
            if character == '\\'
                && let Some(escaped) = input.next_if(|next| {
                    next.is_whitespace() || matches!(next, '\\' | '\'' | '!' | '^' | '$' | '|')
                })
            {
                token.push((escaped, true));
            } else if character.is_whitespace() {
                if !token.is_empty() {
                    break;
                }
            } else {
                token.push((character, false));
            }
        }
        (!token.is_empty()).then_some(token)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_filters_are_exact_and_limited_to_the_picker() {
        let (positions, rest, _) =
            Query::by_position("Window 2 dev Tab 10 !ci PANE 3", SearchLevel::Pane).unwrap();
        assert_eq!(positions.window, Some(2));
        assert_eq!(positions.tab, Some(10));
        assert_eq!(positions.pane, Some(3));
        assert_eq!(rest, "dev !ci");
        for text in ["Tab 1 tab 10", "Pane 1 pane 10", "Tab 18446744073709551616"] {
            assert!(Query::by_position(text, SearchLevel::Pane).is_none());
        }
        let (positions, rest, _) =
            Query::by_position("Pane 4 Tab 2 tab 02", SearchLevel::Tab).unwrap();
        assert_eq!(rest, "pane 4");
        assert_eq!(positions.tab, Some(2));
        assert_eq!(positions.pane, None);
        assert_eq!(Query::within_window("Tab 12").unwrap().1, "tab 12");
        for literal in [
            r"tab\ 1", "'pane 4", "^tab 2", "tab 2$", "pane 3x", "tab 1.2",
        ] {
            let (positions, _, terms) = Query::by_position(literal, SearchLevel::Pane).unwrap();
            assert!(
                positions == Positions::default() && !terms.is_empty(),
                "{literal}"
            );
        }
    }

    #[test]
    fn extra_detail_is_only_revealed_when_it_supplies_a_positive_term() {
        let rank = |query: &str| {
            Query::names_and_details(query)
                .rank_with_detail([("Build log", true)].into_iter(), "/srv/build/bld")
                .map(|(_, used)| used)
        };
        assert_eq!(rank("build"), Some(false));
        assert_eq!(rank("build !staging"), Some(false));
        assert_eq!(rank("bld"), Some(true));
        assert_eq!(rank("log srv"), Some(true));
        assert_eq!(rank("log !srv"), None);
        assert_eq!(rank("srvbld"), None);
        assert_eq!(rank(""), Some(false));
    }

    fn matches(query: &str, label: &str, chord: &str) -> bool {
        Query::new(query)
            .rank(label, &label.to_lowercase(), &chord.to_lowercase())
            .is_some()
    }

    #[test]
    fn matches_literal_words_and_anchors_independently() {
        assert!(matches("rst", "Restart pane", ""));
        assert!(!matches("'rst", "Restart pane", ""));
        assert!(matches("'tab", "Tabular view", ""));
        assert!(!matches("'tab'", "Tabular view", ""));
        assert!(matches("'tab'", "Open tab menu", ""));
        assert!(!matches("'tab'", "Open tab_contents", ""));
        assert!(matches(r"^rename\ tab$", "Rename tab", "F8"));
        assert!(!matches(r"^rename\ tab$", "Rename tab title", "F8"));
        assert!(matches("^rename f8$", "Rename tab", "Ctrl+F8"));
    }

    #[test]
    fn alternatives_bind_adjacent_terms_and_exclusions_are_literal() {
        let query = "^open tab$ | pane$ !closed";
        assert!(matches(query, "Open pane", ""));
        assert!(matches(query, "Open tab", ""));
        assert!(!matches(query, "Close pane", ""));
        assert!(!matches(query, "Open closed tab", ""));
        assert!(matches("!^close !pane$", "Open editor", ""));
        assert!(!matches("!^close", "Close editor", ""));
        assert!(!matches("!pane$", "Open pane", ""));
        assert!(matches("!rst", "Restart pane", ""));
        assert!(!matches("!shift", "Open tab", "Ctrl+Shift+N"));
    }

    #[test]
    fn group_run_numbers_match_ids_independently_of_shell_and_alert_text() {
        let fields = [
            ("Fleet East", true),
            ("deploy probe #30", true),
            ("^READY$", false),
        ];
        let rank = |query, run| Query::group_runs(query).rank_group_run(run, fields);
        assert!(rank("fltes prb #3 !#30", 3).is_some());
        assert!(rank("fltes prb #3 !#30", 30).is_none());
        assert!(rank("#30", 3).is_none());
        assert!(rank("'#30", 3).is_some());
        assert!(rank("#3 | #30 ^deploy", 30).is_some());
        assert!(rank("#3 | #30 ^deploy", 4).is_none());
        assert!(rank(r"^deploy !#8 \^ready\$", 3).is_some());
        assert!(rank(r"^deploy !#8 \^ready\$", 8).is_none());
        assert!(
            rank("rdy", 3).is_none(),
            "alert patterns remain literal fields"
        );
        assert!(
            Query::names_and_details("#30")
                .rank_text_fields(fields.into_iter())
                .is_some()
        );
    }

    #[test]
    fn additional_fields_keep_names_fuzzy_and_address_and_position_literal() {
        let fields = [
            ("Operations", true),
            ("Nightly Build", true),
            ("ops@fleet.example:2222", false),
            ("Tab 3", false),
        ];
        let rank = |input| Query::names_and_details(input).rank_text_fields(fields.into_iter());
        assert!(rank(r"oprtns 'build' ^ops@ :2222$ ^tab\ 3$ !scratch").is_some());
        assert!(rank("oprtns").unwrap() > rank("operations").unwrap());
        assert!(rank("fletexmpl").is_none());
        assert!(rank("tab3").is_none());
        assert!(rank("^operations !:2222$").is_none());
        assert!(rank(r"^operations !^tab\ 3$").is_none());
    }

    #[test]
    fn escaped_characters_stay_literal_and_unfinished_queries_are_safe() {
        assert!(matches(r"^send\ \!$", "Send !", ""));
        assert!(matches(r"\|", "A | B", ""));
        assert!(!matches(r"\|", "A or B", ""));
        assert!(matches("open |", "Open pane", ""));
        assert!(matches("!", "Send !", ""));
        assert!(!matches("!", "Open pane", ""));
        assert!(matches(r"'c:\work", r"Open C:\work", ""));
    }

    #[test]
    fn highlights_the_best_alternative_and_skips_negative_terms() {
        let label = "Paste raw";
        let chord = "Ctrl+Shift+V";
        let query = Query::new("pstrw | 'raw !copy shift+v$");
        let [label_hit, chord_hit] = query.highlights(label, chord);
        let marked = |source: &str, ranges: Vec<Range<usize>>| {
            ranges
                .into_iter()
                .map(|range| &source[range])
                .collect::<String>()
        };
        assert_eq!(
            query.rank(label, &label.to_lowercase(), &chord.to_lowercase()),
            Some((0, Reverse(0)))
        );
        assert_eq!(marked(label, label_hit), "raw");
        assert_eq!(marked(chord, chord_hit), "Shift+V");
    }
}
