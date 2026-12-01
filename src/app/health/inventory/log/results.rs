use super::*;
use anyhow::{Context, Result};
use windows_reactor::TextTrimming;

const ROWS_PER_PAGE: usize = 12;
const PREVIEW_COLUMNS: usize = 128;
const PREVIEW_CONTEXT: usize = 20;

#[derive(Clone, Copy)]
pub(super) struct Cursor {
    pub(super) index: usize,
    pub(super) hit: Hit,
}

#[derive(Default)]
pub(super) struct List {
    pub(super) visible: bool,
    pub(super) page: Option<Page>,
    pub(super) request: Option<Pending>,
    pub(super) error: Option<String>,
}

#[derive(Clone)]
pub struct Page {
    rows: Arc<[Row]>,
    previous: Option<Cursor>,
    next: Option<Cursor>,
}

struct Row {
    cursor: Cursor,
    preview: String,
}

impl Page {
    pub(super) fn load(
        first: Cursor,
        hits: &SearchHits,
        lines: &Lines,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let mut next = Some(first);
        let cursors = (0..ROWS_PER_PAGE).map_while(|_| {
            let cursor = next?;
            next = hits.adjacent(cursor, true);
            Some(cursor)
        });
        let mut rows = Vec::with_capacity(ROWS_PER_PAGE);
        match (hits, lines) {
            (SearchHits::InMemory(_), Lines::InMemory(lines)) => {
                for cursor in cursors {
                    let line = lines
                        .get(cursor.hit.line)
                        .context("The matching log line is unavailable")?;
                    rows.push(Row::new(
                        cursor,
                        &timestamps.for_line(line),
                        cursor.hit.byte,
                    ));
                }
            }
            (SearchHits::Indexed(hits), Lines::Indexed(snapshot)) => {
                snapshot.visit_matching_lines(cursors, cancel, |cursor, line| {
                    let text = timestamps.for_line(line);
                    let matched = hits
                        .pattern
                        .find(&text)
                        .context("The matching log line is unavailable")?;
                    rows.push(Row::new(cursor, &text, matched.start()));
                    Ok(())
                })?;
            }
            _ => anyhow::bail!("The log search results are unavailable"),
        }
        let previous = (0..ROWS_PER_PAGE).try_fold(first, |cursor, _| hits.adjacent(cursor, false));
        Ok(Self {
            rows: rows.into(),
            previous,
            next,
        })
    }

    pub(super) fn adjacent(&self, forward: bool) -> Option<Cursor> {
        if forward { self.next } else { self.previous }
    }

    pub(super) fn cursor(&self, index: usize) -> Option<Cursor> {
        let first = self.rows.first()?.cursor.index;
        self.rows
            .get(index.checked_sub(first)?)
            .map(|row| row.cursor)
    }
}

impl Row {
    fn new(cursor: Cursor, line: &str, byte: usize) -> Self {
        if line.char_indices().nth(PREVIEW_COLUMNS).is_none() {
            return Self {
                cursor,
                preview: line.to_owned(),
            };
        }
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
        let mut preview = String::new();
        if start > 0 {
            preview.push('…');
        }
        preview.push_str(end.map_or(excerpt, |end| &excerpt[..end]));
        if end.is_some() {
            preview.push('…');
        }
        Self { cursor, preview }
    }

    fn view(&self, document: &Document, ctx: &ViewContext<TerminalApp>) -> View {
        let number = document.snapshot.first + self.cursor.hit.line + 1;
        let index = self.cursor.index;
        let visit = document.visit.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(format!("Open matching line {number}"))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .is_enabled(document.results.request.is_none())
            .on_click(ctx.callback(move |_| {
                message(super::super::Action::Document(
                    visit.clone(),
                    Action::OpenMatchResult(index),
                ))
            }))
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
            .into()
    }
}

pub(super) fn view(
    document: &Document,
    count: usize,
    save_allowed: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let results = &document.results;
    let button = |label: &str, enabled, action: Action| {
        let visit = document.visit.clone();
        Button::new()
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| {
                message(super::super::Action::Document(
                    visit.clone(),
                    action.clone(),
                ))
            }))
            .content(label)
    };
    let mut body = vec![KeyedView::new(
        "result-actions",
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(6.0)
            .children((
                button("Back to log", true, Action::CloseMatchResults),
                document.save_button(SaveKind::Matches, save_allowed, ctx),
            )),
    )];
    if let Some(page) = &results.page
        && let (Some(first), Some(last)) = (page.rows.first(), page.rows.last())
    {
        let start = first.cursor.index + 1;
        let end = last.cursor.index + 1;
        let idle = results.request.is_none();
        body.extend([
            KeyedView::new(
                "result-range",
                caption(&format!("Matches {start}–{end} of {count}")),
            ),
            KeyedView::new(
                format!("result-rows-{start}"),
                ScrollViewer::new().max_height(290.0).content(
                    StackPanel::new().spacing(2.0).keyed_children(
                        page.rows
                            .iter()
                            .map(|row| {
                                KeyedView::new(
                                    row.cursor.index.to_string(),
                                    row.view(document, ctx),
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
                        button(
                            "Previous results",
                            idle && page.previous.is_some(),
                            Action::MatchResultsPage(false),
                        ),
                        button(
                            "Next results",
                            idle && page.next.is_some(),
                            Action::MatchResultsPage(true),
                        ),
                    )),
            ),
        ]);
    }
    if let Some(status) = results
        .error
        .as_deref()
        .or(results.request.as_ref().map(|_| "Reading matching lines…"))
    {
        body.push(KeyedView::new("result-status", caption(status)));
        if results.page.is_none() && results.request.is_none() {
            body.push(KeyedView::new(
                "result-retry",
                button("Retry", true, Action::ShowMatchResults),
            ));
        }
    }
    StackPanel::new().spacing(5.0).keyed_children(body).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_matching_lines_in_order_and_returns_to_the_same_page() -> Result<()> {
        let lines = (0..49)
            .map(|i| if i % 2 == 0 { "NOTE worker" } else { "skip" })
            .collect::<Vec<_>>()
            .join("\n");
        let snapshot = Snapshot::new(&lines);
        let cancel = TransferCancel::default();
        let timestamps = TimestampFormat::Server;
        let query = Query {
            text: "note".into(),
            ..Query::default()
        };
        let hits = snapshot.lines.find(&query, timestamps, &cancel)?;
        assert_eq!(hits.len(), 25);
        let load = |cursor| Page::load(cursor, &hits, &snapshot.lines, timestamps, &cancel);
        let first = load(hits.first().unwrap())?;
        assert_eq!(first.rows.len(), 12);
        assert!(first.adjacent(false).is_none());
        assert_eq!(first.cursor(11).unwrap().hit.line, 22);
        assert!(first.cursor(12).is_none());

        let second = load(first.adjacent(true).unwrap())?;
        assert_eq!(second.cursor(12).unwrap().hit.line, 24);
        assert_eq!(second.rows[0].preview, "NOTE worker");
        assert_eq!(second.adjacent(false).unwrap().index, 0);
        let last = load(second.adjacent(true).unwrap())?;
        assert_eq!(last.rows.len(), 1);
        assert_eq!(last.cursor(24).unwrap().hit.line, 48);
        assert!(last.adjacent(true).is_none());
        assert_eq!(last.adjacent(false).unwrap().index, 12);
        Ok(())
    }

    #[test]
    fn match_previews_keep_short_lines_and_clip_long_unicode_at_character_boundaries() {
        let cursor = Cursor {
            index: 0,
            hit: Hit::at_line(9),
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
