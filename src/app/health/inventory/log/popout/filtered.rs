use super::*;
use anyhow::{Context, Result, ensure};

pub(super) struct Filtered {
    // History only records a validated search, even if the current draft failed.
    pub(super) query: Query,
    hits: SearchHits,
    timestamps: TimestampFormat,
}

impl Filtered {
    pub(super) fn new(query: Query, hits: SearchHits, timestamps: TimestampFormat) -> Self {
        Self {
            query,
            hits,
            timestamps,
        }
    }

    pub(super) fn search(
        lines: &Lines,
        query: &Query,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        ensure!(!cancel.is_cancelled(), "Log search cancelled");
        let hits = lines.find(query, timestamps, cancel)?;
        ensure!(!cancel.is_cancelled(), "Log search cancelled");
        Ok(Self::new(query.clone(), hits, timestamps))
    }

    pub(super) fn len(&self) -> usize {
        self.hits.len()
    }

    pub(super) fn gaps(&self) -> &crate::app::log_results::Gaps {
        self.hits.gaps()
    }

    /// Resolve a zero-based match rank in the retained snapshot. Even for the
    /// last result, walk fewer than one stride from its nearest anchor.
    pub(super) fn line_at(&self, rank: usize) -> Option<usize> {
        match &self.hits {
            SearchHits::InMemory(hits) => hits.rows.get(rank).map(|hit| hit.line),
            SearchHits::Indexed(hits) => hits.line_at(rank),
        }
    }

    /// Resolve the first match before clipping changes anchors.
    pub(super) fn match_range(&self, displayed: &str) -> Option<std::ops::Range<usize>> {
        let pattern = match &self.hits {
            SearchHits::InMemory(hits) => &hits.pattern,
            SearchHits::Indexed(hits) => &hits.pattern,
        };
        pattern.find(displayed).map(|hit| hit.range())
    }

    /// The caller pages by match rank. Each returned line number remains
    /// relative to the retained snapshot, before the dropped prefix is added.
    pub(super) fn page(
        &self,
        lines: &Lines,
        first: usize,
        cancel: &TransferCancel,
    ) -> Result<Rows> {
        ensure!(!cancel.is_cancelled(), "Log search cancelled");
        if first >= self.len() {
            return Ok(Vec::new());
        }
        let count = PAGE.min(self.len() - first);
        let mut rows = Vec::with_capacity(count);
        self.visit(lines, first, count, cancel, |cursor, text| {
            let hit = self
                .match_range(&text)
                .context("The matching log line is unavailable")?;
            rows.push(Row::new(cursor.line, text, Some(hit)));
            Ok(())
        })?;
        Ok(rows)
    }

    /// Walk the existing hit index in source order. The visitor receives each
    /// complete matching line with its chosen clock, before preview clipping.
    pub(super) fn visit(
        &self,
        lines: &Lines,
        first: usize,
        count: usize,
        cancel: &TransferCancel,
        mut visit: impl FnMut(results::Cursor, std::borrow::Cow<'_, str>) -> Result<()>,
    ) -> Result<()> {
        ensure!(!cancel.is_cancelled(), "Log search cancelled");
        let start = self.line_at(first).map(|line| results::Cursor {
            index: first,
            line,
            byte: 0,
        });
        let cursors =
            std::iter::successors(start, |&cursor| self.hits.adjacent(cursor, true)).take(count);
        let mut visited = 0;
        let mut show = |cursor: results::Cursor, line: &str| -> Result<()> {
            ensure!(!cancel.is_cancelled(), "Log search cancelled");
            visit(cursor, self.timestamps.for_line(line))?;
            visited += 1;
            Ok(())
        };
        match lines {
            Lines::Indexed(snapshot) => snapshot.visit_matching_lines(cursors, cancel, show)?,
            Lines::InMemory(lines) => {
                for cursor in cursors {
                    let line = lines
                        .get(cursor.line)
                        .context("The matching log line is unavailable")?;
                    show(cursor, line)?;
                }
            }
        }
        ensure!(visited == count, "The matching log lines are unavailable");
        ensure!(!cancel.is_cancelled(), "Log search cancelled");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use disk::MATCH_STRIDE as STRIDE;
    use std::io::Write as _;

    fn sources(text: &str) -> Result<[Lines; 2]> {
        let mut file = tempfile::tempfile()?;
        file.write_all(text.as_bytes())?;
        let (_tx, mut rx) = tokio::sync::oneshot::channel();
        Ok([
            Snapshot::new(text).lines,
            Snapshot::from_file(file, &mut rx)?.lines,
        ])
    }

    #[test]
    fn rank_lookup_uses_retained_line_numbers_across_anchors() -> Result<()> {
        let count = 2 * STRIDE + 3;
        let text = "skip\n雪 needle needle\nskip\n".repeat(count);
        let query = Query {
            text: "needle".into(),
            ..Query::default()
        };
        for lines in sources(&text)? {
            let hits = Filtered::search(
                &lines,
                &query,
                TimestampFormat::Server,
                &TransferCancel::default(),
            )?;
            for rank in [0, STRIDE - 1, STRIDE, STRIDE + 1, 2 * STRIDE, count - 1] {
                assert_eq!(hits.line_at(rank), Some(rank * 3 + 1));
            }
            assert_eq!(hits.line_at(count), None);
            assert_eq!(hits.line_at(usize::MAX), None);
            assert_eq!(
                hits.match_range("雪 needle needle"),
                Some("雪 ".len().."雪 needle".len())
            );
            assert_eq!(hits.match_range("skip"), None);
        }
        Ok(())
    }

    #[test]
    fn pages_by_rank_across_the_snapshot_with_original_line_numbers() -> Result<()> {
        let count = STRIDE + 3;
        let text = "skipped\nWARNING 雪\n".repeat(count);
        let query = Query {
            text: "^warning 雪$".into(),
            regex: true,
            match_case: false,
            whole_word: false,
        };
        let cancel = TransferCancel::default();
        for lines in sources(&text)? {
            let matches = Filtered::search(&lines, &query, TimestampFormat::Server, &cancel)?;
            assert_eq!(matches.len(), count);
            for start in [STRIDE, STRIDE - 2, 0, PAGE + 1, count - 1, count] {
                let page = matches.page(&lines, start, &cancel)?;
                assert_eq!(page.len(), PAGE.min(count - start));
                for (i, row) in page.iter().enumerate() {
                    assert_eq!(row.line, 2 * (start + i) + 1);
                    assert_eq!(row.text, "WARNING 雪");
                    assert_eq!(row.highlight, Some(0..row.text.len()));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn filters_displayed_local_time_and_centers_late_unicode_hits() -> Result<()> {
        let raw = "2026-07-01T00:05:00Z worker";
        let timestamps = TimestampFormat::Windows;
        let displayed = timestamps.for_line(raw);
        let text = format!(
            "{raw}\n{}échec 雪\n",
            "界".repeat(log_text::DISPLAY_COLUMNS + 40)
        );
        let cancel = TransferCancel::default();
        for lines in sources(&text)? {
            let search = |text: &str| {
                Filtered::search(
                    &lines,
                    &Query {
                        text: text.into(),
                        ..Query::default()
                    },
                    timestamps,
                    &cancel,
                )
            };
            assert_eq!(
                search(&displayed)?.page(&lines, 0, &cancel)?,
                vec![Row {
                    line: 0,
                    time: timing::stamp(&displayed),
                    text: displayed.to_string(),
                    highlight: Some(0..displayed.len())
                }]
            );
            assert_eq!(search(raw)?.len(), 0);
            let rows = search("ÉCHEC")?.page(&lines, 0, &cancel)?;
            assert_eq!(rows[0].line, 1);
            assert!(rows[0].text.starts_with('…'));
            assert!(rows[0].text.ends_with("échec 雪"));
            assert_eq!(&rows[0].text[rows[0].highlight.clone().unwrap()], "échec");
        }
        Ok(())
    }

    #[test]
    fn rejects_cancelled_searches_and_reads_even_on_empty_results() -> Result<()> {
        let query = Query {
            text: "needle".into(),
            ..Query::default()
        };
        for lines in sources("haystack\n")? {
            let cancel = TransferCancel::default();
            let search = || Filtered::search(&lines, &query, TimestampFormat::Server, &cancel);
            let empty = search()?;
            assert_eq!(empty.len(), 0);
            assert_eq!(empty.line_at(0), None);
            assert!(empty.page(&lines, 0, &cancel)?.is_empty());
            cancel.cancel();
            assert!(search().is_err());
            assert!(empty.page(&lines, 0, &cancel).is_err());
        }
        Ok(())
    }
}
