use super::*;
use crate::app::log_index::MatchLines;
use anyhow::{Context, Result, ensure};

// One line number per 1,024 matches lets the reader jump to an arbitrary
// result page without walking all earlier matches or storing their text.
const STRIDE: usize = 1024;

pub(super) struct Filtered {
    // History only records a validated search, even if the current draft failed.
    pub(super) query: Query,
    hits: MatchLines,
    anchors: Vec<usize>,
    pattern: regex::Regex,
    timestamps: TimestampFormat,
}

impl Filtered {
    pub(super) fn search(
        lines: &Lines,
        query: &Query,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        ensure!(!cancel.is_cancelled(), "Log search cancelled");
        let (hits, pattern) = match lines {
            Lines::Indexed(snapshot) => {
                let matches = snapshot.find(query, timestamps, cancel)?;
                (matches.lines, matches.pattern)
            }
            Lines::InMemory(rows) => {
                let pattern = query.compile().context("Invalid log search")?;
                let mut hits = MatchLines::new(rows.len());
                for (line, text) in rows.iter().enumerate() {
                    ensure!(!cancel.is_cancelled(), "Log search cancelled");
                    if pattern.is_match(&timestamps.for_line(text)) {
                        hits.insert(line);
                    }
                }
                (hits, pattern)
            }
        };
        let mut anchors = Vec::with_capacity(hits.len().div_ceil(STRIDE));
        for line in
            std::iter::successors(hits.first(), |&line| hits.adjacent(line, true)).step_by(STRIDE)
        {
            ensure!(!cancel.is_cancelled(), "Log search cancelled");
            anchors.push(line);
        }
        ensure!(!cancel.is_cancelled(), "Log search cancelled");
        Ok(Self {
            query: query.clone(),
            hits,
            anchors,
            pattern,
            timestamps,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.hits.len()
    }

    /// Resolve a zero-based match rank in the retained snapshot. Even for the
    /// last result, walk fewer than one stride from its nearest anchor.
    pub(super) fn line_at(&self, rank: usize) -> Option<usize> {
        if rank >= self.len() {
            return None;
        }
        let mut line = self.anchors[rank / STRIDE];
        for _ in 0..rank % STRIDE {
            line = self.hits.adjacent(line, true)?;
        }
        Some(line)
    }

    /// Resolve the first match on the worker, before clipping changes anchors.
    pub(super) fn match_range(&self, displayed: &str) -> Option<std::ops::Range<usize>> {
        self.pattern.find(displayed).map(|hit| hit.range())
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
        let cursors =
            std::iter::successors(self.line_at(first), |&line| self.hits.adjacent(line, true))
                .take(count)
                .enumerate()
                .map(|(i, line)| results::Cursor {
                    index: first + i,
                    line,
                    byte: 0,
                });
        let mut rows = Vec::with_capacity(count);
        let mut show = |cursor: results::Cursor, line: &str| -> Result<()> {
            ensure!(!cancel.is_cancelled(), "Log search cancelled");
            let text = self.timestamps.for_line(line);
            let hit = self
                .match_range(&text)
                .context("The matching log line is unavailable")?;
            rows.push(Row::new(cursor.line, text, Some(hit)));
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
        ensure!(
            rows.len() == count,
            "The matching log lines are unavailable"
        );
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
