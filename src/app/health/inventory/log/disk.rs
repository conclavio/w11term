use super::{MATCH_CONTEXT, PAGE_LINES, Query, TimestampFormat, triage};
use crate::app::log_index::{Index, LINE_LIMIT};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use std::{
    borrow::Cow,
    fs::File,
    io::{self, BufRead, Read, Write},
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;
use w11term::sftp::TransferCancel;

const WORD_BITS: usize = u64::BITS as usize;

pub(super) struct Snapshot {
    index: Mutex<Index>,
    pub(super) len: usize,
    pub(super) long_lines: usize,
    pub(super) initial: Page,
}

#[derive(Clone)]
pub struct Page {
    pub(super) first: usize,
    pub(super) lines: Arc<[String]>,
}

impl Snapshot {
    pub(super) fn build(file: File, cancel: &mut oneshot::Receiver<()>) -> Result<Self> {
        let mut check = || match cancel.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => Ok(()),
            _ => bail!("SSH log range was canceled"),
        };
        let index = Index::build_log_range(Arc::new(file), 0, &mut check)?;
        let snapshot = Self::prepare(index, None, &TransferCancel::default())?;
        check()?;
        Ok(snapshot)
    }

    pub(super) fn reopen(
        file: File,
        start: u64,
        entry: Option<usize>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let index = Index::build_log_range(Arc::new(file), start, || {
            anyhow::ensure!(
                !cancel.is_cancelled(),
                "Opening the log snapshot was canceled"
            );
            Ok(())
        })?;
        Self::prepare(index, entry, cancel)
    }

    fn prepare(index: Index, entry: Option<usize>, cancel: &TransferCancel) -> Result<Self> {
        let stats = index.stats();
        let first = if let Some(entry) = entry {
            ensure!(entry < stats.lines, "The saved log entry is out of range");
            entry.saturating_sub(MATCH_CONTEXT)
        } else {
            stats.lines.saturating_sub(PAGE_LINES)
        };
        let initial = read_page(&index, first, cancel)?;
        Ok(Self {
            index: Mutex::new(index),
            len: stats.lines,
            long_lines: stats.long_lines,
            initial,
        })
    }

    pub(super) fn page(&self, first: usize, cancel: &TransferCancel) -> Result<Page> {
        let index = self
            .index
            .lock()
            .map_err(|_| anyhow::anyhow!("Log index unavailable"))?;
        read_page(&index, first, cancel)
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
        let mut matches = Matches {
            words: vec![0; self.len.div_ceil(WORD_BITS)],
            count: 0,
            pattern,
        };
        index.visit_lines(0..self.len, LINE_LIMIT, cancel, |line, bytes, clipped| {
            if !clipped
                && matches
                    .pattern
                    .is_match(&timestamps.for_line(&log_line(bytes)))
            {
                matches.words[line / WORD_BITS] |= 1 << (line % WORD_BITS);
                matches.count += 1;
            }
            Ok(())
        })?;
        Ok(matches)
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
                    if matches.contains(line) {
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
        if written != matches.count {
            return Err(io::Error::other("The original log matches are unavailable"));
        }
        Ok(())
    }
}

pub struct Matches {
    // A broad search can match every line. Keep one bit per line and recover
    // the byte offset only for the match currently being displayed.
    words: Vec<u64>,
    pub(super) count: usize,
    pub(super) pattern: Regex,
}

impl Matches {
    fn contains(&self, line: usize) -> bool {
        self.words
            .get(line / WORD_BITS)
            .is_some_and(|word| word & (1 << (line % WORD_BITS)) != 0)
    }

    pub(super) fn first(&self) -> Option<usize> {
        self.next_from(0)
    }

    pub(super) fn adjacent(&self, line: usize, forward: bool) -> Option<usize> {
        if forward {
            return self.next_from(line + 1);
        }
        let before = line.checked_sub(1)?;
        let block = before / WORD_BITS;
        let mask = u64::MAX >> (WORD_BITS - 1 - before % WORD_BITS);
        let word = self.words[block] & mask;
        if word != 0 {
            return Some(block * WORD_BITS + (WORD_BITS - 1 - word.leading_zeros() as usize));
        }
        self.words[..block]
            .iter()
            .rposition(|word| *word != 0)
            .map(|block| {
                block * WORD_BITS + (WORD_BITS - 1 - self.words[block].leading_zeros() as usize)
            })
    }

    fn next_from(&self, start: usize) -> Option<usize> {
        let block = start / WORD_BITS;
        let word = self.words.get(block)? & (u64::MAX << (start % WORD_BITS));
        if word != 0 {
            return Some(block * WORD_BITS + word.trailing_zeros() as usize);
        }
        let next = block + 1;
        self.words[next..]
            .iter()
            .position(|word| *word != 0)
            .map(|offset| next + offset)
            .map(|block| block * WORD_BITS + self.words[block].trailing_zeros() as usize)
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

fn log_line(bytes: &[u8]) -> Cow<'_, str> {
    let text = String::from_utf8_lossy(bytes);
    if bytes
        .iter()
        .all(|&byte| matches!(byte, b'\t' | b' '..=b'~'))
    {
        text
    } else {
        Cow::Owned(triage::display_output(&text))
    }
}

fn write_log(
    mut input: impl BufRead,
    output: &mut impl Write,
    timestamps: TimestampFormat,
) -> io::Result<()> {
    let mut chunk = Vec::with_capacity(LINE_LIMIT);
    let mut first = true;
    loop {
        let allowance = (LINE_LIMIT - chunk.len()) as u64;
        let read = (&mut input).take(allowance).read_until(b'\n', &mut chunk)?;
        if read == 0 {
            if !chunk.is_empty() {
                write_segment(output, &chunk, timestamps, first)?;
            }
            if !first || !chunk.is_empty() {
                output.write_all(b"\n")?;
            }
            return Ok(());
        }
        if chunk.last() == Some(&b'\n') {
            chunk.pop();
            if chunk.last() == Some(&b'\r') {
                chunk.pop();
            }
            write_segment(output, &chunk, timestamps, first)?;
            output.write_all(b"\n")?;
            chunk.clear();
            first = true;
        } else {
            let end = complete_segment(&chunk);
            write_segment(output, &chunk[..end], timestamps, first)?;
            chunk.drain(..end);
            first = false;
        }
    }
}

fn complete_segment(bytes: &[u8]) -> usize {
    // Carry an incomplete UTF-8 character or a possible CRLF into the next read.
    if bytes.last() == Some(&b'\r') {
        return bytes.len() - 1;
    }
    let suffix = bytes
        .utf8_chunks()
        .last()
        .map_or(&[][..], |chunk| chunk.invalid());
    if matches!(std::str::from_utf8(suffix), Err(error) if error.error_len().is_none()) {
        bytes.len() - suffix.len()
    } else {
        bytes.len()
    }
}

fn write_segment(
    output: &mut impl Write,
    bytes: &[u8],
    timestamps: TimestampFormat,
    first: bool,
) -> io::Result<()> {
    let text = log_line(bytes);
    if first {
        output.write_all(timestamps.for_line(&text).as_bytes())
    } else {
        output.write_all(text.as_bytes())
    }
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
        let snapshot = Snapshot::build(file, &mut canceled)?;
        assert_eq!(snapshot.len, LINES);
        assert_eq!(snapshot.initial.first, LINES - PAGE_LINES);
        assert_eq!(snapshot.initial.lines.last().unwrap(), "WARNING keep 雪");

        let cancel = TransferCancel::default();
        assert_eq!(snapshot.page(60, &cancel)?.lines[3], "WARNING keep 雪");
        let query = Query {
            text: "^WARNING .*雪$".into(),
            regex: true,
            match_case: true,
        };
        let matches = snapshot.find(&query, TimestampFormat::Windows, &cancel)?;
        assert_eq!(matches.count, 4);
        assert_eq!(matches.first(), Some(63));
        assert_eq!(matches.adjacent(63, true), Some(64));
        assert_eq!(matches.adjacent(64, true), Some(516_129));
        assert_eq!(matches.adjacent(516_129, true), Some(LINES - 1));
        assert_eq!(matches.adjacent(LINES - 1, true), None);
        assert_eq!(matches.adjacent(516_129, false), Some(64));
        assert_eq!(matches.adjacent(64, false), Some(63));
        assert_eq!(matches.adjacent(63, false), None);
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
