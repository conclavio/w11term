use super::{Message, TerminalApp};
use anyhow::{Result, ensure};
use std::sync::Arc;
use windows_reactor::{
    AutomationExt, Button, ButtonStyle, Callback, ChildrenControl, ContentControl, Grid,
    GridChildExt, GridLength, HorizontalAlignment, KeyedView, LayoutControl, Orientation,
    ScrollViewer, StackPanel, TextBlock, TextTrimming, View, ViewContext,
};

mod gaps;
pub(super) use gaps::Gaps;

const ROWS_PER_PAGE: usize = 12;
const PREVIEW_COLUMNS: usize = 128;
const PREVIEW_CONTEXT: usize = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Cursor {
    pub(super) index: usize,
    pub(super) line: usize,
    pub(super) byte: usize,
}

impl Cursor {
    pub(super) fn adjacent(
        self,
        forward: bool,
        next: impl FnOnce(usize) -> Option<(usize, usize)>,
    ) -> Option<Self> {
        let index = if forward {
            self.index + 1
        } else {
            self.index.checked_sub(1)?
        };
        let (line, byte) = next(index)?;
        Some(Self { index, line, byte })
    }
}

#[derive(Clone)]
pub struct Page {
    rows: Arc<[Row]>,
    gaps: Arc<Gaps>,
    previous: Option<Cursor>,
    next: Option<Cursor>,
}

pub(super) struct Row {
    cursor: Cursor,
    preview: String,
}

pub(super) struct PageState {
    pub(super) count: usize,
    pub(super) dropped: usize,
    pub(super) idle: bool,
    pub(super) gaps_open: bool,
}

impl Page {
    pub(super) fn read(
        first: Cursor,
        gaps: Arc<Gaps>,
        adjacent: impl Fn(Cursor, bool) -> Option<Cursor>,
        read_rows: impl FnOnce(&[Cursor]) -> Result<Vec<Row>>,
    ) -> Result<Self> {
        let mut next = Some(first);
        let cursors: Vec<_> = (0..ROWS_PER_PAGE)
            .map_while(|_| {
                let cursor = next?;
                next = adjacent(cursor, true);
                Some(cursor)
            })
            .collect();
        let rows = read_rows(&cursors)?;
        ensure!(
            rows.len() == cursors.len(),
            "The matching log lines are unavailable"
        );
        let previous = (0..ROWS_PER_PAGE).try_fold(first, |cursor, _| adjacent(cursor, false));
        Ok(Self {
            rows: rows.into(),
            gaps,
            previous,
            next,
        })
    }

    pub(super) fn adjacent(&self, forward: bool) -> Option<Cursor> {
        if forward { self.next } else { self.previous }
    }

    pub(super) fn cursor(&self, index: usize) -> Option<Cursor> {
        let first = self.rows.first()?.cursor.index;
        index
            .checked_sub(first)
            .and_then(|offset| self.rows.get(offset))
            .map(|row| row.cursor)
            .or_else(|| self.gaps.cursor(index))
    }

    pub(super) fn view(
        &self,
        state: PageState,
        on_gaps: Callback<bool>,
        open: impl Fn(usize) -> Message + Clone + 'static,
        move_page: impl Fn(bool) -> Message + Clone + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let PageState {
            count,
            dropped,
            idle,
            gaps_open,
        } = state;
        let start = self.rows[0].cursor.index + 1;
        let end = start + self.rows.len() - 1;
        let previous = move_page.clone();
        StackPanel::new().spacing(6.0).keyed_children([
            KeyedView::new(
                "result-range",
                TextBlock::new().text(format!("Matches {start}–{end} of {count}")),
            ),
            KeyedView::new(
                "result-gaps",
                self.gaps
                    .view(dropped, idle, gaps_open, on_gaps, open.clone(), ctx),
            ),
            KeyedView::new(
                format!("result-rows-{start}"),
                ScrollViewer::new().max_height(290.0).content(
                    StackPanel::new().spacing(2.0).keyed_children(
                        self.rows
                            .iter()
                            .map(|row| {
                                let open = open.clone();
                                let index = row.cursor.index;
                                KeyedView::new(
                                    index.to_string(),
                                    row.view(dropped, idle, ctx.callback(move |_| open(index))),
                                )
                            })
                            .collect::<Vec<_>>(),
                    ),
                ),
            ),
            KeyedView::new(
                "result-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(idle && self.previous.is_some())
                            .on_click(ctx.callback(move |_| previous(false)))
                            .content("Previous results"),
                        Button::new()
                            .is_enabled(idle && self.next.is_some())
                            .on_click(ctx.callback(move |_| move_page(true)))
                            .content("Next results"),
                    )),
            ),
        ])
    }
}

impl Row {
    pub(super) fn new(cursor: Cursor, line: &str, byte: usize) -> Self {
        let preview = if line.char_indices().nth(PREVIEW_COLUMNS).is_none() {
            super::log_text::visible_text(line)
        } else {
            let start = line[..byte]
                .char_indices()
                .rev()
                .nth(PREVIEW_CONTEXT - 1)
                .map_or(0, |(start, _)| start);
            let excerpt = &line[start..];
            let end = excerpt
                .char_indices()
                .nth(PREVIEW_COLUMNS)
                .map(|(end, _)| end);
            format!(
                "{}{}{}",
                if start > 0 { "…" } else { "" },
                super::log_text::visible_text(end.map_or(excerpt, |end| &excerpt[..end])),
                if end.is_some() { "…" } else { "" },
            )
        };
        Self { cursor, preview }
    }

    fn view(&self, dropped: usize, enabled: bool, on_click: Callback<()>) -> View {
        let number = dropped + self.cursor.line + 1;
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(format!("Open matching line {number}"))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .is_enabled(enabled)
            .on_click(on_click)
            .content(
                Grid::new()
                    .column_spacing(8.0)
                    .columns([GridLength::Auto, GridLength::Star(1.0)])
                    .children((
                        TextBlock::new().font_size(13.0).text(number.to_string()),
                        TextBlock::new()
                            .grid_column(1)
                            .font_size(13.0)
                            .text_trimming(TextTrimming::CharacterEllipsis)
                            .text(&self.preview),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_previews_keep_short_lines_and_clip_long_unicode_at_character_boundaries() {
        let cursor = Cursor {
            index: 0,
            line: 9,
            byte: 0,
        };
        let short = "2026-12-01T01:00:00-08:00 WARN disk";
        assert_eq!(
            Row::new(cursor, short, short.find("disk").unwrap()).preview,
            short
        );
        let long = format!("{}WARN disk{}", "雪".repeat(500), "🛠".repeat(500));
        let row = Row::new(cursor, &long, long.find("WARN").unwrap());
        assert!(
            row.preview
                .starts_with(&format!("…{}WARN disk", "雪".repeat(PREVIEW_CONTEXT)))
        );
        assert!(row.preview.ends_with('…'));
        assert_eq!(row.preview.chars().count(), PREVIEW_COLUMNS + 2);
    }
}
