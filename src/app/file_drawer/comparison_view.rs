use super::*;
use crate::app::text_diff::{ChangePosition, Edit, FileChanges};
use std::fmt::Write as _;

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
        position: ChangePosition,
        go: impl Fn(ChangePosition) -> Message + Clone + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let diff = self.difference;
        let side = |edit| match edit {
            Edit::Removed => self.labels.0,
            Edit::Added => self.labels.1,
        };
        let mut sections = Vec::new();
        let mut text = String::new();
        let changes = diff.lines(self.before, self.after, position);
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
            .horizontal_scroll_bar_visibility(if self.wrap {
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
                    .text_wrapping(if self.wrap {
                        TextWrapping::Wrap
                    } else {
                        TextWrapping::NoWrap
                    })
                    .text(text),
            );
        sections.push(KeyedView::new(format!("changes-{position:?}"), scroll));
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
