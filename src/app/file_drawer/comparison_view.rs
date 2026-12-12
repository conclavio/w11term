use super::*;
use crate::app::text_diff::{Difference, Edit};
use std::fmt::Write as _;

pub(super) struct Snapshots<'a> {
    pub before: &'a str,
    pub after: &'a str,
    pub labels: (&'a str, &'a str),
    pub difference: &'a Difference,
    pub wrap: bool,
}

impl Snapshots<'_> {
    pub(super) fn changes(
        &self,
        index: Option<usize>,
        go: impl Fn(usize) -> Message + Clone + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let diff = self.difference;
        let side = |edit| match edit {
            Edit::Removed => self.labels.0,
            Edit::Added => self.labels.1,
        };
        let mut sections = Vec::new();
        let mut text = String::new();
        if let Some(index) = index
            && let Some(change) = diff.changes.get(index)
        {
            sections.push(KeyedView::new(
                "context-heading",
                change_navigation(
                    format!("{} line {}", side(change.edit), change.line),
                    index,
                    diff.changes.len(),
                    go,
                    context,
                ),
            ));
            text = change.file_context(self.before, self.after);
        } else {
            for change in &diff.changes {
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
        sections.push(KeyedView::new(format!("changes-{index:?}"), scroll));
        if diff.unaligned {
            sections.push(KeyedView::new(
                "unaligned",
                TextBlock::new()
                    .text("The changed sections are too large to align. Lines are shown by file.")
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if diff.limited {
            sections.push(KeyedView::new(
                "limited",
                TextBlock::new()
                    .text("Additional changed lines are omitted.")
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        StackPanel::new().spacing(6.0).keyed_children(sections)
    }
}

fn change_navigation(
    source: String,
    index: usize,
    total: usize,
    go: impl Fn(usize) -> Message + Clone + 'static,
    context: &ViewContext<TerminalApp>,
) -> View {
    let step = |name: &'static str, glyph: &'static str, target: Option<usize>| {
        let go = go.clone();
        title_tools::button(name)
            .is_enabled(target.is_some())
            .on_click(context.callback(move |_| go(target.unwrap_or(index))))
            .content(FontIcon::new().glyph(glyph))
    };
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(6.0)
        .children((
            step("Previous change", "\u{e70e}", index.checked_sub(1)),
            step(
                "Next change",
                "\u{e70d}",
                (index + 1 < total).then_some(index + 1),
            ),
            TextBlock::new()
                .vertical_alignment(VerticalAlignment::Center)
                .text(format!("{} of {total} · {source}", index + 1)),
        ))
}
