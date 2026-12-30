use super::{MATCH_CONTEXT, PAGE_LINES, Query, TimestampFormat, results::Cursor};
use crate::app::{
    log_index::{Index, LINE_LIMIT, MatchLines},
    log_results::Gaps,
    log_text,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use regex::Regex;
use std::{
    fs::File,
    io::{self, Write},
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;
use w11term::{
    options::LogLocation,
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        bookmarks,
        comparison::message_key,
        context::MatchContext,
        grouping,
        text::{log_line, write_log},
        time_lookup,
    },
};

pub(super) struct Snapshot {
    index: Arc<Mutex<Index>>,
    pub(super) len: usize,
    pub(super) long_lines: usize,
    pub(super) initial: Page,
}

#[derive(Clone)]
pub struct Page {
    pub(super) first: usize,
    pub(super) lines: Arc<[String]>,
}

pub(super) struct ResolvedEntry {
    pub(super) index: usize,
    pub(super) timestamp: Option<DateTime<Utc>>,
}

impl Snapshot {
    pub(super) fn build(
        file: File,
        cancel: &mut oneshot::Receiver<()>,
        event: Option<DateTime<Utc>>,
    ) -> Result<(Self, Option<usize>)> {
        let mut check = || match cancel.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => Ok(()),
            _ => bail!("SSH log range was canceled"),
        };
        let mut nearest = event.map(time_lookup::NearestEntry::new);
        let index = Index::build_log_range(Arc::new(file), 0, |bytes| {
            check()?;
            if let Some(nearest) = &mut nearest {
                nearest.push(bytes);
            }
            Ok(())
        })?;
        let entry = nearest.and_then(time_lookup::NearestEntry::finish);
        let snapshot = Self::prepare(index, entry, &TransferCancel::default())?;
        check()?;
        Ok((snapshot, entry))
    }

    pub(super) fn reopen(
        file: File,
        start: u64,
        dropped: usize,
        location: Option<LogLocation>,
        expected: Option<bookmarks::Digest>,
        cancel: &TransferCancel,
    ) -> Result<(Self, Option<ResolvedEntry>, bookmarks::Digest)> {
        let (index, digest) = Index::build_saved_log(Arc::new(file), start, || {
            anyhow::ensure!(
                !cancel.is_cancelled(),
                "Opening the log snapshot was canceled"
            );
            Ok(())
        })?;
        ensure!(
            expected.is_none_or(|expected| expected == digest),
            "The snapshot changed since this line was bookmarked."
        );
        let len = index.stats().lines;
        ensure!(
            dropped.checked_add(len).is_some(),
            "The SSH log snapshot line count is out of range"
        );
        let entry = match location {
            None => None,
            Some(LogLocation::Line(number)) => {
                let index = log_text::original_line_index(Some(number.get()), dropped, len)
                    .map_err(anyhow::Error::msg)?;
                Some(ResolvedEntry {
                    index,
                    timestamp: None,
                })
            }
            Some(LogLocation::Time(requested)) => {
                let (index, timestamp) =
                    time_lookup::find_entry(&mut index.reader()?, requested, cancel)?;
                Some(ResolvedEntry {
                    index,
                    timestamp: Some(timestamp),
                })
            }
        };
        Ok((
            Self::prepare(index, entry.as_ref().map(|entry| entry.index), cancel)?,
            entry,
            digest,
        ))
    }

    fn prepare(index: Index, entry: Option<usize>, cancel: &TransferCancel) -> Result<Self> {
        let stats = index.stats();
        let first = if let Some(entry) = entry {
            entry.saturating_sub(MATCH_CONTEXT)
        } else {
            stats.lines.saturating_sub(PAGE_LINES)
        };
        let initial = read_page(&index, first, cancel)?;
        Ok(Self {
            index: Arc::new(Mutex::new(index)),
            len: stats.lines,
            long_lines: stats.long_lines,
            initial,
        })
    }

    pub(super) fn from_sftp(
        index: &Arc<Mutex<Index>>,
        stats: crate::app::log_index::Stats,
        page: &crate::app::log_index::Page,
        focus: Option<usize>,
    ) -> Self {
        // Fit the 48-row SFTP page into the 32-row sidebar. Keep all visible
        // neighbors of the highlighted line, even at either page boundary.
        let last = page.lines.len().saturating_sub(PAGE_LINES);
        let start = match focus {
            Some(line) => (line - page.first).saturating_sub(MATCH_CONTEXT).min(last),
            None if page.first + page.lines.len() == stats.lines => last,
            None => 0,
        };
        let end = (start + PAGE_LINES).min(page.lines.len());
        Self {
            index: index.clone(),
            len: stats.lines,
            long_lines: stats.long_lines,
            initial: Page {
                first: page.first + start,
                lines: page.lines[start..end].into(),
            },
        }
    }

    pub(super) fn page(&self, first: usize, cancel: &TransferCancel) -> Result<Page> {
        let index = self
            .index
            .lock()
            .map_err(|_| anyhow::anyhow!("Log index unavailable"))?;
        read_page(&index, first, cancel)
    }

    // Explicit inspection and copy share a larger limit than previews.
    // Never present a truncated prefix as the full line.
    pub(super) fn full_line(&self, line: usize, cancel: &TransferCancel) -> Result<String> {
        ensure!(line < self.len, "The log entry is unavailable");
        let index = self
            .index
            .lock()
            .map_err(|_| anyhow::anyhow!("Log index unavailable"))?;
        let mut entry = None;
        index.visit_lines(
            line..line + 1,
            w11term::clipboard::MAX_TEXT,
            cancel,
            |_, bytes, clipped| {
                ensure!(!clipped, "The log entry exceeds 1 MiB");
                entry = Some(log_line(bytes).into_owned());
                Ok(())
            },
        )?;
        entry.context("The log entry is unavailable")
    }

    pub(super) fn visit_lines(
        &self,
        range: std::ops::Range<usize>,
        mut visit: impl FnMut(usize, &str, bool) -> io::Result<()>,
    ) -> io::Result<()> {
        let index = self
            .index
            .lock()
            .map_err(|_| io::Error::other("Log index unavailable"))?;
        index
            .visit_lines(
                range,
                LINE_LIMIT,
                &TransferCancel::default(),
                |line, bytes, clipped| {
                    visit(line, &log_line(bytes), clipped)?;
                    Ok(())
                },
            )
            .map_err(io::Error::other)
    }

    pub(super) fn page_at_time(
        &self,
        time: DateTime<Utc>,
        nearest: bool,
        cancel: &TransferCancel,
    ) -> Result<(usize, Page)> {
        let index = self
            .index
            .lock()
            .map_err(|_| anyhow::anyhow!("Log index unavailable"))?;
        let mut reader = index.reader()?;
        let (line, _) = if nearest {
            time_lookup::find_nearest_entry(&mut reader, time, cancel)?
        } else {
            time_lookup::find_entry(&mut reader, time, cancel)?
        };
        let page = read_page(&index, line.saturating_sub(log_text::LINE_CONTEXT), cancel)?;
        Ok((line, page))
    }

    pub(super) fn find(
        &self,
        query: &Query,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> Result<Matches> {
        let pattern = query.compile().context("Invalid log search")?;
        let index = self
            .index
            .lock()
            .map_err(|_| anyhow::anyhow!("Log index unavailable"))?;
        let mut lines = MatchLines::new(self.len);
        let mut anchors = Vec::new();
        let mut gaps = Gaps::tracker();
        index.visit_lines(0..self.len, LINE_LIMIT, cancel, |line, bytes, clipped| {
            if clipped {
                gaps.interrupt();
            } else if pattern.is_match(&timestamps.for_line(&log_line(bytes))) {
                if lines.len().is_multiple_of(MATCH_STRIDE) {
                    anchors.push(line);
                }
                lines.insert(line);
                gaps.record(line + 1, bytes);
            }
            Ok(())
        })?;
        Ok(Matches {
            lines,
            anchors,
            pattern,
            gaps: Gaps::finish(gaps, |_| 0),
        })
    }

    pub(super) fn occurrences(
        &self,
        range: std::ops::RangeInclusive<usize>,
        key: &str,
        grouping: Option<&str>,
        cancel: &TransferCancel,
    ) -> Result<MatchLines> {
        let pattern = grouping.map(grouping::compile).transpose()?;
        let index = self
            .index
            .lock()
            .map_err(|_| anyhow::anyhow!("Log index unavailable"))?;
        ensure!(
            *range.end() < self.len,
            "The compared log lines are unavailable"
        );
        let mut matches = MatchLines::new(self.len);
        index.visit_lines(
            *range.start()..*range.end() + 1,
            LINE_LIMIT,
            cancel,
            |line, bytes, clipped| {
                if !clipped
                    && message_key(&String::from_utf8_lossy(bytes), pattern.as_ref()).0 == key
                {
                    matches.insert(line);
                }
                Ok(())
            },
        )?;
        Ok(matches)
    }

    pub(super) fn visit_matching_lines(
        &self,
        cursors: impl Iterator<Item = Cursor>,
        cancel: &TransferCancel,
        mut visit: impl FnMut(Cursor, &str) -> Result<()>,
    ) -> Result<()> {
        let index = self
            .index
            .lock()
            .map_err(|_| anyhow::anyhow!("Log index unavailable"))?;
        for cursor in cursors {
            let line = cursor.line;
            ensure!(line < self.len, "The matching log line is unavailable");
            index.visit_lines(line..line + 1, LINE_LIMIT, cancel, |_, bytes, clipped| {
                ensure!(!clipped, "A matching log line was shortened");
                visit(cursor, &log_line(bytes))
            })?;
        }
        Ok(())
    }

    pub(super) fn write(
        &self,
        output: &mut impl Write,
        timestamps: TimestampFormat,
    ) -> io::Result<()> {
        let index = self
            .index
            .lock()
            .map_err(|_| io::Error::other("Log index unavailable"))?;
        write_log(
            index.reader().map_err(io::Error::other)?,
            output,
            timestamps,
        )
    }

    pub(super) fn write_matches(
        &self,
        output: &mut impl Write,
        matches: &Matches,
        timestamps: TimestampFormat,
        dropped: usize,
    ) -> io::Result<()> {
        let index = self
            .index
            .lock()
            .map_err(|_| io::Error::other("Log index unavailable"))?;
        let mut written = 0;
        index
            .visit_lines(
                0..self.len,
                LINE_LIMIT,
                &TransferCancel::default(),
                |line, bytes, clipped| {
                    if matches.lines.contains(line) {
                        ensure!(!clipped, "A matching log line was shortened");
                        let text = log_line(bytes);
                        writeln!(
                            output,
                            "{}\t{}",
                            dropped + line + 1,
                            timestamps.for_line(&text)
                        )?;
                        written += 1;
                    }
                    Ok(())
                },
            )
            .map_err(io::Error::other)?;
        if written != matches.lines.len() {
            return Err(io::Error::other("The original log matches are unavailable"));
        }
        Ok(())
    }

    pub(super) fn write_match_context(
        &self,
        output: &mut MatchContext<'_, impl Write>,
        matches: &Matches,
        timestamps: TimestampFormat,
        dropped: usize,
    ) -> io::Result<()> {
        let index = self
            .index
            .lock()
            .map_err(|_| io::Error::other("Log index unavailable"))?;
        index
            .visit_lines(
                0..self.len,
                LINE_LIMIT,
                &TransferCancel::default(),
                |line, bytes, clipped| {
                    let text = log_line(bytes);
                    output.push(
                        dropped + line + 1,
                        &timestamps.for_line(&text),
                        matches.lines.contains(line),
                        clipped,
                    )?;
                    Ok(())
                },
            )
            .map_err(io::Error::other)
    }
}

// Collect ranks during the initial scan so a detached reader can share
// this index and seek by match number without rebuilding it on the UI thread.
pub(super) const MATCH_STRIDE: usize = 1024;

pub struct Matches {
    pub(super) lines: MatchLines,
    anchors: Vec<usize>,
    pub(super) pattern: Regex,
    pub(super) gaps: Arc<Gaps>,
}

impl Matches {
    pub(super) fn rank_of(&self, line: usize) -> Option<usize> {
        if !self.lines.contains(line) {
            return None;
        }
        let anchor = self
            .anchors
            .partition_point(|&start| start <= line)
            .checked_sub(1)?;
        let mut current = self.anchors[anchor];
        let mut rank = anchor * MATCH_STRIDE;
        while current < line {
            current = self.lines.adjacent(current, true)?;
            rank += 1;
        }
        Some(rank)
    }

    pub(super) fn line_at(&self, rank: usize) -> Option<usize> {
        if rank >= self.lines.len() {
            return None;
        }
        let mut line = self.anchors[rank / MATCH_STRIDE];
        for _ in 0..rank % MATCH_STRIDE {
            line = self.lines.adjacent(line, true)?;
        }
        Some(line)
    }
}

fn read_page(index: &Index, first: usize, cancel: &TransferCancel) -> Result<Page> {
    let mut lines = Vec::new();
    index.visit_lines(
        first..first + PAGE_LINES,
        LINE_LIMIT,
        cancel,
        |_, bytes, clipped| {
            let mut line = log_line(bytes).into_owned();
            if clipped {
                line.push('…');
            }
            lines.push(line);
            Ok(())
        },
    )?;
    Ok(Page {
        first,
        lines: lines.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufWriter;

    #[test]
    fn searches_and_exports_a_million_line_range() -> Result<()> {
        const LINES: usize = 1_000_000;
        let mut file = tempfile::tempfile()?;
        let mut expected = Vec::new();
        {
            let mut output = BufWriter::new(&mut file);
            for line in 0..LINES {
                let text = match line {
                    63 | 64 | 516_129 | 999_999 => "WARNING keep 雪\n",
                    _ => "  \n",
                };
                output.write_all(text.as_bytes())?;
                expected.extend_from_slice(text.as_bytes());
            }
            output.flush()?;
        }
        assert!(expected.len() > 1024 * 1024);
        let (_complete, mut canceled) = oneshot::channel();
        let (snapshot, entry) = Snapshot::build(file, &mut canceled, None)?;
        assert_eq!(entry, None);
        assert_eq!(snapshot.len, LINES);
        assert_eq!(snapshot.initial.first, LINES - PAGE_LINES);
        assert_eq!(snapshot.initial.lines.last().unwrap(), "WARNING keep 雪");

        let cancel = TransferCancel::default();
        assert_eq!(snapshot.page(60, &cancel)?.lines[3], "WARNING keep 雪");
        let query = Query {
            text: "^WARNING .*雪$".into(),
            regex: true,
            match_case: true,
            whole_word: false,
        };
        let matches = snapshot.find(&query, TimestampFormat::Windows, &cancel)?;
        assert_eq!(matches.lines.len(), 4);
        assert_eq!(matches.lines.first(), Some(63));
        assert_eq!(matches.lines.adjacent(63, true), Some(64));
        assert_eq!(matches.lines.adjacent(64, true), Some(516_129));
        assert_eq!(matches.lines.adjacent(516_129, true), Some(LINES - 1));
        assert_eq!(matches.lines.adjacent(LINES - 1, true), None);
        assert_eq!(matches.lines.adjacent(516_129, false), Some(64));
        assert_eq!(matches.lines.adjacent(64, false), Some(63));
        assert_eq!(matches.lines.adjacent(63, false), None);
        cancel.cancel();
        assert!(
            snapshot
                .find(&query, TimestampFormat::Windows, &cancel)
                .is_err()
        );

        let mut export = Vec::new();
        snapshot.write(&mut export, TimestampFormat::Windows)?;
        assert_eq!(export, expected);
        let mut excerpt = Vec::new();
        snapshot.write_matches(&mut excerpt, &matches, TimestampFormat::Windows, 0)?;
        assert_eq!(
            String::from_utf8(excerpt)?,
            "64\tWARNING keep 雪\n65\tWARNING keep 雪\n516130\tWARNING keep 雪\n1000000\tWARNING keep 雪\n"
        );
        Ok(())
    }

    #[test]
    fn streams_long_lines_across_utf8_and_crlf_boundaries() -> Result<()> {
        let mut input = vec![b'a'; LINE_LIMIT - 1];
        input.extend_from_slice("雪\0\r\n".as_bytes());
        input.extend(std::iter::repeat_n(b'b', LINE_LIMIT - 1));
        input.extend_from_slice(b"\r\n");
        input.extend_from_slice(b"2026-07-01T00:05:00Z last");
        let mut output = Vec::new();
        write_log(input.as_slice(), &mut output, TimestampFormat::Windows)?;
        let output = String::from_utf8(output)?;
        let mut lines = output.lines();
        assert_eq!(
            lines.next().unwrap(),
            format!("{}雪\\u{{0}}", "a".repeat(LINE_LIMIT - 1))
        );
        assert_eq!(lines.next().unwrap(), "b".repeat(LINE_LIMIT - 1));
        assert_eq!(
            lines.next().unwrap(),
            TimestampFormat::Windows.for_line("2026-07-01T00:05:00Z last"),
        );
        assert!(lines.next().is_none());
        assert!(output.ends_with('\n'));
        Ok(())
    }
}
