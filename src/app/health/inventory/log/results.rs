use super::*;
use crate::app::log_results::Row;
use anyhow::{Context, Result};

pub(super) use crate::app::log_results::{Cursor, Page};

#[derive(Default)]
pub(super) struct List {
    pub(super) visible: bool,
    pub(super) gaps_open: bool,
    pub(super) page: Option<Page>,
    pub(super) request: Option<Pending>,
    pub(super) error: Option<String>,
}

pub(super) fn load(
    first: Cursor,
    hits: &SearchHits,
    lines: &Lines,
    timestamps: TimestampFormat,
    cancel: &TransferCancel,
) -> Result<Page> {
    Page::read(
        first,
        match hits {
            SearchHits::InMemory(hits) => hits.gaps.clone(),
            SearchHits::Indexed(hits) => hits.gaps.clone(),
        },
        |cursor, forward| hits.adjacent(cursor, forward),
        |cursors| match (hits, lines) {
            (SearchHits::InMemory(..), Lines::InMemory(lines)) => cursors
                .iter()
                .map(|&cursor| {
                    let line = lines
                        .get(cursor.line)
                        .context("The matching log line is unavailable")?;
                    Ok(Row::new(cursor, &timestamps.for_line(line), cursor.byte))
                })
                .collect(),
            (SearchHits::Indexed(hits), Lines::Indexed(snapshot)) => {
                let mut rows = Vec::with_capacity(cursors.len());
                snapshot.visit_matching_lines(
                    cursors.iter().copied(),
                    cancel,
                    |cursor, line| {
                        let text = timestamps.for_line(line);
                        let matched = hits
                            .pattern
                            .find(&text)
                            .context("The matching log line is unavailable")?;
                        rows.push(Row::new(cursor, &text, matched.start()));
                        Ok(())
                    },
                )?;
                Ok(rows)
            }
            _ => anyhow::bail!("The log search results are unavailable"),
        },
    )
}

pub(super) fn view(
    document: &Document,
    count: usize,
    save_allowed: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let results = &document.results;
    let visit = document.visit.clone();
    let dispatch = move |action| message(super::super::Action::Document(visit.clone(), action));
    let button = |label: &str, enabled, action: Action| {
        let send = dispatch.clone();
        Button::new()
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| send(action.clone())))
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
                button(
                    "Save with context…",
                    save_allowed,
                    Action::Save(SaveKind::MatchContext),
                ),
            )),
    )];
    if let Some(page) = &results.page {
        let open = dispatch.clone();
        let change_page = dispatch.clone();
        let expand = dispatch.clone();
        body.push(KeyedView::new(
            "result-page",
            page.view(
                crate::app::log_results::PageState {
                    count,
                    dropped: document.snapshot.first,
                    idle: results.request.is_none(),
                    gaps_open: results.gaps_open,
                },
                ctx.callback(move |expanded| expand(Action::ExpandGaps(expanded))),
                move |index| open(Action::OpenMatchResult(index)),
                move |forward| change_page(Action::MatchResultsPage(forward)),
                ctx,
            ),
        ));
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
    StackPanel::new().spacing(5.0).keyed_children(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_links_can_open_another_page_with_the_original_match_byte() -> Result<()> {
        let text = (0..26)
            .map(|i| {
                format!(
                    "2026-08-01T00:00:{:02}Z 雪 tick",
                    if i < 23 { i } else { i + 30 }
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let snapshot = Snapshot::new(&text);
        let cancel = TransferCancel::default();
        let stamps = TimestampFormat::Server;
        let hits = snapshot.lines.find(
            &Query {
                text: "tick".into(),
                ..Default::default()
            },
            stamps,
            &cancel,
        )?;
        let first = load(
            hits.first().unwrap(),
            &hits,
            &snapshot.lines,
            stamps,
            &cancel,
        )?;
        let cursor = first
            .cursor(23)
            .expect("gap endpoint outside the first page");
        assert_eq!(cursor.index, 23);
        assert_eq!(cursor.line, 23);
        assert_eq!(cursor.byte, "2026-08-01T00:00:53Z 雪 ".len());
        assert_eq!(hits.adjacent(cursor, false).unwrap().line, 22);
        assert!(first.cursor(17).is_none());
        Ok(())
    }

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
        let read = |cursor| load(cursor, &hits, &snapshot.lines, timestamps, &cancel);
        let first = read(hits.first().unwrap())?;
        assert!(first.adjacent(false).is_none());
        assert_eq!(first.cursor(11).unwrap().line, 22);
        assert!(first.cursor(12).is_none());
        let second = read(first.adjacent(true).unwrap())?;
        assert_eq!(second.cursor(12).unwrap().line, 24);
        assert_eq!(second.adjacent(false).unwrap().index, 0);
        let last = read(second.adjacent(true).unwrap())?;
        assert_eq!(last.cursor(24).unwrap().line, 48);
        assert!(last.cursor(25).is_none());
        assert!(last.adjacent(true).is_none());
        assert_eq!(last.adjacent(false).unwrap().index, 12);
        Ok(())
    }
}
