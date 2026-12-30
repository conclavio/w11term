use super::*;
use crate::app::text_diff::{ChangePosition, Edit, FileChanges};
use std::fmt::Write as _;
use w11term::sftp::{TextComparison, comparison_lines};

#[derive(Clone)]
pub enum Action {
    Go(u64, ChangePosition),
    Step(u64, bool),
    Filter(String),
    IgnoreEndings(u64, bool),
    IgnoreTimestamps(u64, bool),
}

// Determine all useful alignments on the reader thread. A changed timestamp
// plus a changed separator may match only when both options are on.
#[derive(PartialEq, Eq)]
struct Alignments {
    with_endings: FileChanges,
    without_endings: Option<FileChanges>,
}

impl Alignments {
    fn new(before: &str, after: &str, ignore_timestamps: bool) -> Self {
        let compare = |ignore_line_endings| {
            FileChanges::with_options(
                before,
                after,
                TextComparison {
                    ignore_line_endings,
                    ignore_timestamps,
                },
            )
        };
        let with_endings = if ignore_timestamps {
            compare(false)
        } else {
            FileChanges::compare(before, after)
        };
        let without_endings = (!with_endings.is_empty())
            .then(|| compare(true))
            .filter(|changes| *changes != with_endings);
        Self {
            with_endings,
            without_endings,
        }
    }
}

pub(super) struct Differences {
    original: Alignments,
    without_timestamps: Option<Alignments>,
}

impl Differences {
    pub(super) fn new(before: &str, after: &str) -> Self {
        let original = Alignments::new(before, after, false);
        let without_timestamps = (!original.with_endings.is_empty()
            && comparison_lines(before)
                .chain(comparison_lines(after))
                .any(crate::app::text_diff::has_timestamp))
        .then(|| Alignments::new(before, after, true))
        .filter(|changes| *changes != original);
        Self {
            original,
            without_timestamps,
        }
    }

    fn can_ignore_endings(&self) -> bool {
        self.original.without_endings.is_some()
            || self
                .without_timestamps
                .as_ref()
                .is_some_and(|a| a.without_endings.is_some())
    }

    pub(super) fn selected(&self, state: &State) -> &FileChanges {
        let alignment = self
            .without_timestamps
            .as_ref()
            .filter(|_| state.options.ignore_timestamps)
            .unwrap_or(&self.original);
        alignment
            .without_endings
            .as_ref()
            .filter(|_| state.options.ignore_line_endings)
            .unwrap_or(&alignment.with_endings)
    }

    pub(super) fn toggle(
        &self,
        state: &State,
        enabled: bool,
        inspect: impl Fn(Action) -> Message + Clone + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let id = state.id;
        let option = |name: &'static str, checked: bool, choice: fn(u64, bool) -> Action| {
            let send = inspect.clone();
            CheckBox::new()
                .automation_name(name)
                .is_enabled(enabled)
                .is_checked(checked)
                .on_is_checked_changed(context.callback(move |value| send(choice(id, value))))
                .content(name)
        };
        let endings = self.can_ignore_endings().then(|| {
            option(
                "Ignore line endings",
                state.options.ignore_line_endings,
                Action::IgnoreEndings,
            )
        });
        let timestamps = self.without_timestamps.as_ref().map(|_| {
            option(
                "Ignore timestamps",
                state.options.ignore_timestamps,
                Action::IgnoreTimestamps,
            )
        });
        match (endings, timestamps) {
            (Some(a), Some(b)) => StackPanel::new().children((a, b)),
            (Some(toggle), None) | (None, Some(toggle)) => toggle,
            (None, None) => View::empty(),
        }
    }
}

struct Filter {
    query: String,
    restore: ChangePosition,
    matches: Result<FileChanges, &'static str>,
}

pub(super) struct State {
    pub(super) position: ChangePosition,
    pub(super) options: TextComparison,
    id: u64,
    revision: u64,
    filter: Option<Filter>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            position: ChangePosition::FIRST,
            options: TextComparison::default(),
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
                    && choices.can_ignore_endings()
                    && self.options.ignore_line_endings != ignore =>
            {
                self.options.ignore_line_endings = ignore;
                self.refreshed(choices, before, after);
            }
            Action::IgnoreTimestamps(id, ignore)
                if id == self.id
                    && choices.without_timestamps.is_some()
                    && self.options.ignore_timestamps != ignore =>
            {
                self.options.ignore_timestamps = ignore;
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

    // The comparison itself survives a visit to Analysis. Old keyboard events
    // and page buttons must still belong to the dialog that issued them.
    pub(super) fn renew_controls(&mut self) {
        self.id = next_comparison_id();
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn refreshed(&mut self, choices: &Differences, before: &str, after: &str) {
        self.options.ignore_line_endings &= choices.can_ignore_endings();
        self.options.ignore_timestamps &= choices.without_timestamps.is_some();
        let old = self.filter.take();
        self.renew_controls();
        self.position = ChangePosition::FIRST;
        if let Some(old) = old
            && !choices.original.with_endings.is_empty()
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

/// The UI and Analysis use the same bounded page or single-side context.
struct Displayed {
    heading: Option<String>,
    count: usize,
    text: String,
    wrap: bool,
}

impl Snapshots<'_> {
    /// Resolve the actual changed line in the selected alignment and filter.
    /// A position in the change list is not a source line number.
    pub(super) fn context_change(&self, state: &State) -> Option<(Edit, usize)> {
        let diff = state.visible(self.difference).ok()?;
        if !state.position.is_context() || !state.position.valid(diff.len()) {
            return None;
        }
        diff.source_at(state.position.index())
    }

    fn displayed(&self, diff: &FileChanges, position: ChangePosition) -> Displayed {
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
        let heading = if position.is_context()
            && let Some(change) = changes.first()
        {
            text = change.file_context(self.before, self.after);
            Some(format!("{} line {}", side(change.edit), change.line))
        } else {
            for change in &changes {
                let _ = writeln!(
                    text,
                    "{} line {} · {}",
                    side(change.edit),
                    change.line,
                    change.text
                );
            }
            None
        };
        Displayed {
            heading,
            text,
            count: changes.len(),
            wrap,
        }
    }

    pub(super) fn can_analyze(&self, state: &State) -> bool {
        state
            .visible(self.difference)
            .is_ok_and(|diff| state.position.valid(diff.len()))
    }

    pub(super) fn analysis_text(&self, state: &State) -> Option<String> {
        self.analysis_with_heading(state, "File comparison")
    }

    pub(super) fn analysis_with_heading(
        &self,
        state: &State,
        title: &'static str,
    ) -> Option<String> {
        let diff = state.visible(self.difference).ok()?;
        let position = state.position;
        if !position.valid(diff.len()) {
            return None;
        }
        let page = self.displayed(diff, position);
        let first = position.index() + 1;
        let mut heading = if let Some(side) = page.heading {
            format!(
                "{title} · {side} with context · change {first} of {}",
                diff.len()
            )
        } else {
            format!(
                "{title} · changes {first}–{} of {}",
                position.index() + page.count,
                diff.len()
            )
        };
        if state.filter.is_some() {
            heading.push_str(" · filtered");
        }
        if state.options.ignore_timestamps {
            heading.push_str(" · timestamps ignored for alignment");
        }
        if state.options.ignore_line_endings {
            heading.push_str(" · line endings ignored for alignment");
        }
        if diff.unaligned {
            heading.push_str(" · sections too large to align");
        }
        heading.push('\n');
        heading.push_str(&page.text);
        Some(heading)
    }

    pub(super) fn changes(
        &self,
        state: &State,
        send: impl Fn(Action) -> Message + Clone + 'static,
        source: View,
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
        let Displayed {
            heading,
            count: shown,
            text,
            wrap,
        } = self.displayed(diff, position);
        if let Some(heading) = heading {
            sections.push(KeyedView::new(
                "context-heading",
                change_navigation(heading, position, diff.len(), go, source, context),
            ));
        } else if position.previous().is_some() || position.next(diff.len()).is_some() {
            sections.push(KeyedView::new(
                "pages",
                pages(position, diff.len(), shown, go, context),
            ));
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
    jump: View,
    context: &ViewContext<TerminalApp>,
) -> View {
    let step = |name: &'static str, glyph: &'static str, target: Option<ChangePosition>| {
        let go = go.clone();
        title_tools::button(name)
            .is_enabled(target.is_some())
            .on_click(context.callback(move |_| go(target.unwrap_or(position))))
            .content(FontIcon::new().glyph(glyph))
    };
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .column_spacing(6.0)
        .children((
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .children((
                    step("Previous change", "\u{e70e}", position.previous()),
                    step("Next change", "\u{e70d}", position.next(total)),
                )),
            TextBlock::new()
                .grid_column(1)
                .text_wrapping(TextWrapping::Wrap)
                .vertical_alignment(VerticalAlignment::Center)
                .text(format!("{} of {total} · {source}", position.index() + 1)),
            Border::new().grid_column(2).content(jump),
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
    fn analysis_uses_only_the_visible_page_or_single_side_including_clipping() {
        let before = format!(
            "private first\n{}{}hidden tail\nlast",
            "old\n".repeat(255),
            "x".repeat(2050)
        );
        let after = "";
        let differences = Differences::new(&before, after);
        let mut state = State::default();
        let snapshots = Snapshots {
            before: &before,
            after,
            labels: ("− Reference", "+ Current"),
            difference: differences.selected(&state),
            wrap: false,
        };
        let first = snapshots.analysis_text(&state).unwrap();
        assert!(first.contains("changes 1–256 of 258") && first.contains("private first"));
        assert!(!first.contains("hidden tail"));
        state.position = ChangePosition::List(256);
        let second = snapshots.analysis_text(&state).unwrap();
        assert!(second.contains("− Reference line 257") && second.contains('…'));
        assert!(!second.contains("private first") && !second.contains("hidden tail"));
        state.position = ChangePosition::Context(256);
        let context = snapshots.analysis_text(&state).unwrap();
        assert!(context.contains("− Reference line 257 with context"));
        assert!(context.contains("hidden tail") && context.contains("▶ 257"));
        assert!(!context.contains("private first"));
        state.position = ChangePosition::Context(258);
        assert!(snapshots.analysis_text(&state).is_none());
    }

    #[test]
    fn analysis_respects_alignment_and_does_not_export_queries_or_a_failed_filter() {
        let before = "2026-11-01T10:42:00Z unchanged\r\nprivate\n";
        let after = "2026-11-01T10:45:00Z unchanged\nvisible\n";
        let differences = Differences::new(before, after);
        let mut state = State::default();
        assert!(state.update(
            Action::IgnoreEndings(state.id, true),
            &differences,
            before,
            after
        ));
        assert!(state.update(
            Action::IgnoreTimestamps(state.id, true),
            &differences,
            before,
            after
        ));
        let snapshots = Snapshots {
            before,
            after,
            labels: ("− Remote", "+ Local"),
            difference: differences.selected(&state),
            wrap: false,
        };
        let text = snapshots.analysis_text(&state).unwrap();
        assert!(
            !text.contains("unchanged")
                && text.contains("timestamps ignored")
                && text.contains("line endings ignored")
        );
        assert!(state.update(
            Action::Filter("VISIBLE".into()),
            &differences,
            before,
            after
        ));
        let text = snapshots.analysis_text(&state).unwrap();
        assert!(
            text.contains("+ Local line 2")
                && text.contains("visible")
                && text.contains("filtered")
        );
        assert!(!text.contains("private") && !text.contains("VISIBLE"));
        for query in ["absent", "\n"] {
            assert!(state.update(Action::Filter(query.into()), &differences, before, after));
            assert!(!snapshots.can_analyze(&state));
            assert!(snapshots.analysis_text(&state).is_none());
        }
    }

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
        assert!(!Differences::new("first\n", "second\n").can_ignore_endings());
    }

    #[test]
    fn timestamp_and_line_ending_options_can_be_needed_together() {
        let (before, after) = (
            "[2026-11-01T01:30:00-07:00] ready\r\n",
            "2026-11-01 01:30:00-0800 ready\n",
        );
        let diff = Differences::new(before, after);
        assert!(diff.can_ignore_endings() && diff.without_timestamps.is_some());
        for timestamps_first in [true, false] {
            let mut state = State::default();
            let old = state.id;
            let toggle = |id, timestamps, on| {
                if timestamps {
                    Action::IgnoreTimestamps(id, on)
                } else {
                    Action::IgnoreEndings(id, on)
                }
            };
            assert!(state.update(Action::Filter("ready".into()), &diff, before, after));
            assert!(state.update(toggle(old, timestamps_first, true), &diff, before, after));
            assert_eq!(state.visible(diff.selected(&state)).unwrap().len(), 2);
            assert!(!state.update(toggle(old, !timestamps_first, true), &diff, before, after));
            assert!(state.update(
                toggle(state.id, !timestamps_first, true),
                &diff,
                before,
                after
            ));
            assert!(diff.selected(&state).is_empty() && state.keyboard_field(&diff).is_none());
            assert!(state.update(
                Action::IgnoreTimestamps(state.id, false),
                &diff,
                before,
                after
            ));
            assert_eq!(state.query(), "ready");
            assert_eq!(state.visible(diff.selected(&state)).unwrap().len(), 2);
        }
    }

    #[test]
    fn timestamps_align_only_recognized_prefixes_and_keep_original_changed_lines() {
        let before = "2026-12-05T01:02:03Z ready\n2026-12-05T01:02:04Z old\n";
        let after = "ready\n2026-12-05T01:02:05Z new\n";
        let diff = Differences::new(before, after);
        assert!(!diff.can_ignore_endings());
        let mut state = State::default();
        assert!(state.update(
            Action::IgnoreTimestamps(state.id, true),
            &diff,
            before,
            after
        ));
        let changes = diff.selected(&state);
        assert_eq!(changes.len(), 2);
        assert_eq!(
            changes.matching(before, after, "01:02:04").unwrap().len(),
            1
        );
        let lines = changes.lines(before, after, ChangePosition::FIRST);
        assert_eq!(lines[0].line, 2);
        assert_eq!(lines[0].text, "2026-12-05T01:02:04Z old [LF]");
        assert_eq!(lines[1].text, "2026-12-05T01:02:05Z new [LF]");
        for prefix in [
            "2026-12-05T01:02:03",
            "2026-02-30T01:02:03Z",
            "at 2026-12-05T01:02:03Z",
            "2026-12-05T01:02:03Z ",
        ] {
            let changed = format!("{prefix} ready");
            let next = Differences::new(&changed, "ready");
            state.refreshed(&next, &changed, "ready");
            assert!(!state.options.ignore_timestamps && next.without_timestamps.is_none());
            assert!(!state.update(
                Action::IgnoreTimestamps(state.id, true),
                &next,
                &changed,
                "ready"
            ));
        }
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
        state.renew_controls();
        assert!(!step(&mut state, true));
        assert_eq!(state.position, ChangePosition::Context(1));
        let new_id = state.id;
        assert!(state.update(Action::Step(new_id, true), &diff, before, after));
        state.refreshed(&diff, before, after);
        assert!(!state.update(Action::Step(new_id, true), &diff, before, after));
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
