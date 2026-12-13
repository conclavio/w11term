use super::*;
use crate::app::text_diff::{ChangePosition, Edit, FileChanges};
use std::fmt::Write as _;

#[derive(Clone)]
pub enum Action {
    Go(u64, ChangePosition),
    Step(u64, bool),
    Filter(String),
    IgnoreEndings(u64, bool),
}

pub(super) const MATCH_WITHOUT_ENDINGS: &str =
    "The captured text matches when line endings are ignored.";

/// Compute both alignments on the reader thread and retain the alternative
/// only when it changes which lines the user can inspect.
pub(super) struct Differences {
    exact: FileChanges,
    without_endings: Option<FileChanges>,
}

impl Differences {
    pub(super) fn new(before: &str, after: &str) -> Self {
        let exact = FileChanges::compare(before, after);
        let without_endings = (!exact.is_empty())
            .then(|| FileChanges::ignoring_line_endings(before, after))
            .filter(|changes| *changes != exact);
        Self {
            exact,
            without_endings,
        }
    }

    pub(super) fn selected(&self, state: &State) -> &FileChanges {
        self.without_endings
            .as_ref()
            .filter(|_| state.ignore_endings)
            .unwrap_or(&self.exact)
    }

    pub(super) fn toggle(
        &self,
        state: &State,
        enabled: bool,
        inspect: impl Fn(Action) -> Message + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        if self.without_endings.is_none() {
            return View::empty();
        }
        let id = state.id;
        CheckBox::new()
            .automation_name("Ignore line endings")
            .is_enabled(enabled)
            .is_checked(state.ignore_endings)
            .on_is_checked_changed(
                context.callback(move |checked| inspect(Action::IgnoreEndings(id, checked))),
            )
            .content("Ignore line endings")
    }
}

struct Filter {
    query: String,
    restore: ChangePosition,
    matches: Result<FileChanges, &'static str>,
}

pub(super) struct State {
    pub(super) position: ChangePosition,
    pub(super) ignore_endings: bool,
    id: u64,
    revision: u64,
    filter: Option<Filter>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            position: ChangePosition::FIRST,
            ignore_endings: false,
            id: next_comparison_id(),
            revision: 0,
            filter: None,
        }
    }
}

impl State {
    pub(super) fn keyboard_field(&self, choices: &Differences) -> Option<SearchField> {
        (!choices.selected(self).is_empty()).then_some(SearchField::FileChanges(self.id))
    }

    fn query(&self) -> &str {
        self.filter.as_ref().map_or("", |f| &f.query)
    }

    fn visible<'a>(&'a self, all: &'a FileChanges) -> Result<&'a FileChanges, &'static str> {
        match &self.filter {
            Some(filter) => filter.matches.as_ref().map_err(|e| *e),
            None => Ok(all),
        }
    }

    pub(super) fn update(
        &mut self,
        action: Action,
        choices: &Differences,
        before: &str,
        after: &str,
    ) -> bool {
        let all = choices.selected(self);
        match action {
            Action::IgnoreEndings(id, ignore)
                if id == self.id
                    && choices.without_endings.is_some()
                    && self.ignore_endings != ignore =>
            {
                self.ignore_endings = ignore;
                self.refreshed(choices, before, after);
            }
            Action::Step(id, forward) if id == self.id => {
                let total = self.visible(all).map_or(0, FileChanges::len);
                let Some(position) = self.position.step(forward, total) else {
                    return false;
                };
                self.position = position;
            }
            Action::Go(revision, position)
                if revision == self.revision
                    && self.visible(all).is_ok_and(|d| position.valid(d.len())) =>
            {
                self.position = position;
            }
            Action::Filter(query) if self.query() != query => {
                self.revision = self.revision.wrapping_add(1);
                let restore = self.filter.take().map_or(self.position, |f| f.restore);
                if query.is_empty() {
                    self.position = restore;
                } else {
                    self.position = ChangePosition::FIRST;
                    self.filter = Some(Filter {
                        matches: all.matching(before, after, &query),
                        query,
                        restore,
                    });
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn refreshed(&mut self, choices: &Differences, before: &str, after: &str) {
        self.ignore_endings &= choices.without_endings.is_some();
        let old = self.filter.take();
        self.id = next_comparison_id();
        self.revision = self.revision.wrapping_add(1);
        self.position = ChangePosition::FIRST;
        if let Some(old) = old
            && !choices.exact.is_empty()
        {
            self.update(Action::Filter(old.query), choices, before, after);
        }
    }
}

pub(super) struct Snapshots<'a> {
    pub before: &'a str,
    pub after: &'a str,
    pub labels: (&'a str, &'a str),
    pub difference: &'a FileChanges,
    pub wrap: bool,
}

impl Snapshots<'_> {
    pub(super) fn changes(
        &self,
        state: &State,
        send: impl Fn(Action) -> Message + Clone + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let revision = state.revision;
        let position = state.position;
        let visible = state.visible(self.difference);
        let count = visible.map_or(0, FileChanges::len);
        let filter = send.clone();
        let go = move |target| send(Action::Go(revision, target));
        let show = go.clone();
        let (caption, target) = position.toggle();
        let tools = Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .children((
                TextBox::new()
                    .automation_name("Filter changed lines")
                    .automation_id(crate::input::FILE_CHANGE_QUERY_TAG)
                    .placeholder_text("Filter changed lines")
                    .text(state.query())
                    .on_text_changed(context.callback(move |query| filter(Action::Filter(query)))),
                Border::new().grid_column(1).content(
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .is_enabled(count > 0)
                        .on_click(context.callback(move |_| show(target)))
                        .content(caption),
                ),
            ));
        let mut sections = vec![KeyedView::new("filter", tools)];
        let diff = match visible {
            Ok(diff) if !diff.is_empty() => diff,
            other => {
                let status = other.err().unwrap_or("No matching changed lines");
                sections.push(KeyedView::new(
                    "notice",
                    TextBlock::new()
                        .text(status)
                        .text_wrapping(TextWrapping::Wrap),
                ));
                return StackPanel::new().spacing(6.0).keyed_children(sections);
            }
        };
        if state.filter.is_some() {
            sections.push(KeyedView::new(
                "filtered",
                TextBlock::new().text(format!(
                    "{} of {} changed lines match",
                    count,
                    self.difference.len()
                )),
            ));
        }
        let side = |edit| match edit {
            Edit::Removed => self.labels.0,
            Edit::Added => self.labels.1,
        };
        let mut text = String::new();
        let changes = diff.lines(self.before, self.after, position);
        let wrap = self.wrap
            || (position.is_context()
                && changes
                    .first()
                    .is_some_and(|change| change.omitted_bytes > 0));
        if position.is_context()
            && let Some(change) = changes.first()
        {
            sections.push(KeyedView::new(
                "context-heading",
                change_navigation(
                    format!("{} line {}", side(change.edit), change.line),
                    position,
                    diff.len(),
                    go,
                    context,
                ),
            ));
            text = change.file_context(self.before, self.after);
        } else {
            if position.previous().is_some() || position.next(diff.len()).is_some() {
                sections.push(KeyedView::new(
                    "pages",
                    pages(position, diff.len(), changes.len(), go, context),
                ));
            }
            for change in &changes {
                let _ = writeln!(
                    text,
                    "{} line {} · {}",
                    side(change.edit),
                    change.line,
                    change.text
                );
            }
        }
        let scroll = ScrollViewer::new()
            .max_height(350.0)
            .horizontal_scroll_bar_visibility(if wrap {
                ScrollBarVisibility::Disabled
            } else {
                ScrollBarVisibility::Auto
            })
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(
                TextBlock::new()
                    .automation_name("Text differences")
                    .automation_id("sftp-text-differences")
                    .is_text_selection_enabled(true)
                    .text_wrapping(if wrap {
                        TextWrapping::Wrap
                    } else {
                        TextWrapping::NoWrap
                    })
                    .text(text),
            );
        sections.push(KeyedView::new(
            format!("changes-{revision}-{position:?}"),
            scroll,
        ));
        if diff.unaligned {
            sections.push(KeyedView::new(
                "unaligned",
                TextBlock::new()
                    .text("The changed sections are too large to align. Lines are shown by file.")
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        StackPanel::new().spacing(6.0).keyed_children(sections)
    }
}

fn change_navigation(
    source: String,
    position: ChangePosition,
    total: usize,
    go: impl Fn(ChangePosition) -> Message + Clone + 'static,
    context: &ViewContext<TerminalApp>,
) -> View {
    let step = |name: &'static str, glyph: &'static str, target: Option<ChangePosition>| {
        let go = go.clone();
        title_tools::button(name)
            .is_enabled(target.is_some())
            .on_click(context.callback(move |_| go(target.unwrap_or(position))))
            .content(FontIcon::new().glyph(glyph))
    };
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(6.0)
        .children((
            step("Previous change", "\u{e70e}", position.previous()),
            step("Next change", "\u{e70d}", position.next(total)),
            TextBlock::new()
                .vertical_alignment(VerticalAlignment::Center)
                .text(format!("{} of {total} · {source}", position.index() + 1)),
        ))
}

fn pages(
    position: ChangePosition,
    total: usize,
    count: usize,
    go: impl Fn(ChangePosition) -> Message + Clone + 'static,
    context: &ViewContext<TerminalApp>,
) -> View {
    let button = |name: &'static str, caption: &'static str, target: Option<ChangePosition>| {
        let go = go.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(name)
            .padding(6.0)
            .is_enabled(target.is_some())
            .on_click(context.callback(move |_| go(target.unwrap_or(position))))
            .content(caption)
    };
    let start = position.index();
    let previous = position.previous();
    let next = position.next(total);
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(4.0)
        .children((
            button(
                "First change page",
                "First",
                previous.map(|_| ChangePosition::FIRST),
            ),
            button("Previous change page", "‹", previous),
            TextBlock::new()
                .vertical_alignment(VerticalAlignment::Center)
                .text(format!(
                    "Changes {}–{} of {total}",
                    start + 1,
                    start + count
                )),
            button("Next change page", "›", next),
            button(
                "Last change page",
                "Last",
                next.map(|_| ChangePosition::containing(total - 1)),
            ),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ending_switch_reindexes_filtered_changes_and_rejects_stale_events() {
        let before = "first\r\nlast\r\n";
        let after = "first\nlast";
        let diff = Differences::new(before, after);
        let mut state = State::default();
        let old = state.id;
        assert!(state.update(Action::Filter("last".into()), &diff, before, after));
        assert_eq!(state.visible(diff.selected(&state)).unwrap().len(), 2);
        assert!(state.update(Action::IgnoreEndings(old, true), &diff, before, after));
        assert!(state.keyboard_field(&diff).is_none());
        assert!(!state.update(Action::IgnoreEndings(old, false), &diff, before, after));
        assert!(state.update(Action::IgnoreEndings(state.id, false), &diff, before, after));
        assert_eq!(state.query(), "last");
        assert_eq!(state.visible(diff.selected(&state)).unwrap().len(), 2);
        assert!(
            Differences::new("first\n", "second\n")
                .without_endings
                .is_none()
        );
    }

    #[test]
    fn only_the_current_filter_can_step_through_matching_changes() {
        let (before, after) = ("before\n", "first\nsecond\n");
        let diff = Differences::new(before, after);
        let mut state = State::default();
        let id = state.id;
        let step = |state: &mut State, forward| {
            state.update(Action::Step(id, forward), &diff, before, after)
        };
        state.update(Action::Filter("second".into()), &diff, before, after);
        assert!(step(&mut state, true));
        assert_eq!(state.position, ChangePosition::Context(0));
        assert!(!step(&mut state, true));
        state.update(Action::Filter("absent".into()), &diff, before, after);
        assert!(!step(&mut state, true));
        state.update(Action::Filter(String::new()), &diff, before, after);
        assert!(step(&mut state, false));
        assert_eq!(state.position, ChangePosition::Context(2));
        assert!(step(&mut state, false));
        assert_eq!(state.position, ChangePosition::Context(1));
        state.refreshed(&diff, before, after);
        assert!(!step(&mut state, true));
        assert_eq!(state.position, ChangePosition::FIRST);
    }

    #[test]
    fn filters_restore_the_previous_location_and_reject_stale_navigation() {
        let before = "old\n";
        let after = "new\n".repeat(520);
        let diff = Differences::new(before, &after);
        let mut state = State::default();
        let original = ChangePosition::Context(512);
        assert!(state.update(Action::Go(0, original), &diff, before, &after));
        assert!(state.update(Action::Filter("old".into()), &diff, before, &after));
        assert_eq!(state.position, ChangePosition::FIRST);
        assert_eq!(state.visible(diff.selected(&state)).unwrap().len(), 1);
        assert!(!state.update(
            Action::Go(0, ChangePosition::Context(0)),
            &diff,
            before,
            &after
        ));
        assert!(!state.update(
            Action::Go(1, ChangePosition::Context(1)),
            &diff,
            before,
            &after
        ));
        state.update(Action::Filter("missing".into()), &diff, before, &after);
        assert!(state.visible(diff.selected(&state)).unwrap().is_empty());
        state.update(Action::Filter(String::new()), &diff, before, &after);
        assert_eq!(state.position, original);
        assert_eq!(state.visible(diff.selected(&state)).unwrap().len(), 521);
        state.update(Action::Filter("new".into()), &diff, before, &after);
        let new_diff = Differences::new(before, "newer");
        state.refreshed(&new_diff, before, "newer");
        assert_eq!(state.query(), "new");
        assert_eq!(state.visible(new_diff.selected(&state)).unwrap().len(), 1);
        state.update(Action::Filter(String::new()), &new_diff, before, "newer");
        assert_eq!(state.position, ChangePosition::FIRST);
    }
}
