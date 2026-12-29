use crate::app::log_text::{self, TimestampFormat};
use anyhow::{Result, ensure};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Take, Write},
    ops::Range,
    sync::Arc,
};
pub(super) use w11term::ssh::health::log_snapshot::text::LINE_LIMIT;
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{file::scan_snapshot, text::read_line},
};

const STRIDE: usize = 256;
pub(super) const PAGE_LINES: usize = 48;
const DISPLAY_LIMIT: usize = 2048;

pub(super) struct Index {
    // The capture and each subsequent request have exclusive use of the
    // underlying file cursor. Each new reader starts with an explicit seek.
    source: Arc<File>,
    offsets: Vec<u64>,
    scan: Scan,
}

#[derive(Clone, Copy)]
pub(super) struct Stats {
    pub(super) lines: usize,
    pub(super) long_lines: usize,
}

#[derive(Clone, Copy, Default)]
struct Scan {
    complete: usize,
    long: usize,
    line_start: u64,
    bytes: u64,
}

type LogReader = Take<BufReader<File>>;

mod matches;
pub(super) use matches::MatchLines;

impl Scan {
    fn at(start: u64) -> Self {
        Self {
            bytes: start,
            line_start: start,
            ..Self::default()
        }
    }

    fn consume(&mut self, bytes: &[u8], offsets: &mut Vec<u64>, reject_nul: bool) -> Result<()> {
        for (i, &byte) in bytes.iter().enumerate() {
            if byte == b'\n' {
                let newline = self.bytes + i as u64;
                self.long += usize::from(newline - self.line_start > LINE_LIMIT as u64);
                self.line_start = newline + 1;
                self.complete += 1;
                if self.complete.is_multiple_of(STRIDE) {
                    offsets.push(self.line_start);
                }
            } else if byte == 0 && reject_nul {
                anyhow::bail!("The remote file contains NUL bytes");
            }
        }
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    fn stats(self) -> Stats {
        Stats {
            lines: self.complete + usize::from(self.bytes > self.line_start),
            long_lines: self.long + usize::from(self.bytes - self.line_start > LINE_LIMIT as u64),
        }
    }
}

#[derive(Clone)]
pub struct Page {
    pub(super) first: usize,
    pub(super) lines: Vec<String>,
    pub(super) matched: Option<usize>,
    pub(super) selection_clipped: bool,
    pub(super) focus_byte: Option<usize>,
}

impl Page {
    pub(super) fn displayed(
        &self,
        timestamps: TimestampFormat,
    ) -> impl Iterator<Item = std::borrow::Cow<'_, str>> {
        self.lines.iter().enumerate().map(move |(offset, line)| {
            let focus = if self.matched == Some(self.first + offset) {
                self.focus_byte
            } else {
                None
            };
            log_text::preview(timestamps.for_line(line), focus)
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Direction {
    First,
    Last,
    Next,
    Previous,
}

fn check_cancel(cancel: &TransferCancel) -> Result<()> {
    ensure!(!cancel.is_cancelled(), "Log request cancelled");
    Ok(())
}

impl Index {
    pub(super) fn build(source: Arc<File>, cancel: &TransferCancel) -> Result<Self> {
        Self::build_checked(source, 0, true, |_| check_cancel(cancel))
    }

    pub(super) fn build_log_range(
        source: Arc<File>,
        start: u64,
        check: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<Self> {
        Self::build_checked(source, start, false, check)
    }

    pub(super) fn build_saved_log(
        source: Arc<File>,
        start: u64,
        check: impl FnMut() -> Result<()>,
    ) -> Result<(Self, [u8; 32])> {
        let mut offsets = vec![start];
        let mut scan = Scan::at(start);
        let digest = scan_snapshot(&source, start, check, |bytes| {
            scan.consume(bytes, &mut offsets, false)
        })?;
        let index = Self {
            source,
            offsets,
            scan,
        };
        Ok((index, digest))
    }

    fn build_checked(
        source: Arc<File>,
        start: u64,
        reject_nul: bool,
        mut check: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<Self> {
        let end = source.metadata()?.len();
        ensure!(start <= end, "The log header extends beyond the file");
        let mut reader = BufReader::with_capacity(64 * 1024, source.try_clone()?);
        reader.seek(SeekFrom::Start(start))?;
        let mut reader = reader.take(end - start);
        let mut offsets = vec![start];
        let mut scan = Scan::at(start);
        loop {
            let bytes = reader.fill_buf()?;
            check(bytes)?;
            if bytes.is_empty() {
                break;
            }
            scan.consume(bytes, &mut offsets, reject_nul)?;
            let consumed = bytes.len();
            reader.consume(consumed);
        }
        ensure!(scan.bytes == end, "The log became shorter while indexing");
        Ok(Self {
            source,
            offsets,
            scan,
        })
    }

    pub(super) fn append(&mut self, data: &File, size: u64, cancel: &TransferCancel) -> Result<()> {
        let mut source = BufReader::with_capacity(64 * 1024, data.try_clone()?);
        source.seek(SeekFrom::Start(0))?;
        let mut output = self.source.try_clone()?;
        output.seek(SeekFrom::Start(self.scan.bytes))?;
        let mut scan = self.scan;
        let mut offsets = Vec::new();
        loop {
            check_cancel(cancel)?;
            let bytes = source.fill_buf()?;
            if bytes.is_empty() {
                break;
            }
            scan.consume(bytes, &mut offsets, true)?;
            ensure!(
                scan.bytes <= size,
                "Log update exceeded the reported length"
            );
            output.write_all(bytes)?;
            let written = bytes.len();
            source.consume(written);
        }
        ensure!(
            scan.bytes == size,
            "Log update did not match the reported length"
        );
        check_cancel(cancel)?;
        // Only publish offsets after the entire update is on disk. Readers are
        // bounded by scan.bytes, so even a partial write leaves the old view valid.
        self.offsets.extend(offsets);
        self.scan = scan;
        Ok(())
    }

    pub(super) fn stats(&self) -> Stats {
        self.scan.stats()
    }

    pub(super) fn complete_lines(&self) -> usize {
        self.scan.complete
    }

    pub(super) fn first_complete_match(
        &self,
        start: usize,
        pattern: &regex::Regex,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> Result<Option<usize>> {
        // A trailing fragment is displayable but can still change. Search
        // it once, when a later append supplies its newline.
        self.scan(
            start..self.complete_lines(),
            false,
            |bytes| pattern.is_match(&timestamps.for_line(&String::from_utf8_lossy(bytes))),
            cancel,
        )
    }

    pub(super) fn visit_lines(
        &self,
        range: Range<usize>,
        limit: usize,
        cancel: &TransferCancel,
        mut visit: impl FnMut(usize, &[u8], bool) -> Result<()>,
    ) -> Result<()> {
        let end = range.end.min(self.stats().lines);
        if range.start >= end {
            return Ok(());
        }
        let mut reader = self.reader_at(range.start, cancel)?;
        let mut bytes = Vec::new();
        for line in range.start..end {
            let clipped = read_line(&mut reader, &mut bytes, limit, cancel)?;
            visit(line, &bytes, clipped)?;
        }
        Ok(())
    }

    pub(super) fn reader(&self) -> Result<impl BufRead> {
        self.reader_prefix(self.scan.bytes)
    }

    pub(super) fn reader_prefix(&self, end: u64) -> Result<LogReader> {
        let start = self.offsets[0];
        ensure!(
            (start..=self.scan.bytes).contains(&end),
            "The captured log prefix is unavailable"
        );
        let mut file = self.source.try_clone()?;
        file.seek(SeekFrom::Start(start))?;
        Ok(BufReader::with_capacity(64 * 1024, file).take(end - start))
    }

    pub(super) fn visit_matching_prefix(
        &self,
        end: u64,
        pattern: &regex::Regex,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
        mut visit: impl FnMut(usize, &str) -> Result<()>,
    ) -> Result<()> {
        self.visit_prefix(end, cancel, |line, bytes, clipped| {
            if !clipped {
                let decoded = String::from_utf8_lossy(bytes);
                let text = timestamps.for_line(&decoded);
                if pattern.is_match(&text) {
                    visit(line, &text)?;
                }
            }
            Ok(())
        })
    }

    pub(super) fn visit_prefix(
        &self,
        end: u64,
        cancel: &TransferCancel,
        mut visit: impl FnMut(usize, &[u8], bool) -> Result<()>,
    ) -> Result<()> {
        let mut reader = self.reader_prefix(end)?;
        let mut bytes = Vec::new();
        let mut line = 0;
        while !reader.fill_buf()?.is_empty() {
            line += 1;
            let clipped = read_line(&mut reader, &mut bytes, LINE_LIMIT, cancel)?;
            visit(line, &bytes, clipped)?;
        }
        Ok(())
    }

    fn reader_at(&self, line: usize, cancel: &TransferCancel) -> Result<LogReader> {
        let block = line / STRIDE;
        let mut reader = BufReader::with_capacity(64 * 1024, self.source.try_clone()?);
        let offset = self.offsets[block];
        reader.seek(SeekFrom::Start(offset))?;
        let mut reader = reader.take(self.scan.bytes - offset);
        let mut skipped = Vec::new();
        for _ in block * STRIDE..line {
            read_line(&mut reader, &mut skipped, 0, cancel)?;
        }
        Ok(reader)
    }

    pub(super) fn last_page(&self) -> usize {
        self.stats().lines.saturating_sub(1) / PAGE_LINES * PAGE_LINES
    }

    pub(super) fn page(
        &self,
        line: usize,
        selection: Option<usize>,
        cancel: &TransferCancel,
    ) -> Result<Page> {
        self.read_page(line, selection, None, cancel)
    }

    pub(super) fn matched_page(
        &self,
        line: usize,
        pattern: &regex::Regex,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> Result<Page> {
        self.read_page(
            line.saturating_sub(log_text::LINE_CONTEXT),
            Some(line),
            Some((pattern, timestamps)),
            cancel,
        )
    }

    fn read_page(
        &self,
        line: usize,
        selection: Option<usize>,
        search: Option<(&regex::Regex, TimestampFormat)>,
        cancel: &TransferCancel,
    ) -> Result<Page> {
        let first = line.min(self.stats().lines.saturating_sub(1));
        let mut reader = self.reader_at(first, cancel)?;
        let mut bytes = Vec::new();
        let mut lines = Vec::new();
        let mut selection_clipped = false;
        let mut focus_byte = None;
        for number in first..self.stats().lines.min(first + PAGE_LINES) {
            // Only the selected row needs full text for copying and match context.
            let selected = Some(number) == selection;
            let limit = if selected { LINE_LIMIT } else { DISPLAY_LIMIT };
            let clipped = read_line(&mut reader, &mut bytes, limit, cancel)?;
            // Replace stray non-UTF-8 and control bytes for display. Search
            // uses the source bytes decoded as UTF-8 with the same replacement.
            let text = String::from_utf8_lossy(&bytes);
            if selected {
                selection_clipped = clipped;
                if let Some((pattern, timestamps)) = search {
                    let displayed = timestamps.for_line(&text);
                    if let Some(hit) = pattern.find(&displayed) {
                        // A control character can turn into a multi-byte replacement glyph.
                        focus_byte = Some(log_text::visible_text(&displayed[..hit.start()]).len());
                    }
                }
            }
            let mut row = super::log_text::visible_text(&text);
            if clipped {
                row.push('…');
            }
            lines.push(row);
        }
        Ok(Page {
            first,
            lines,
            matched: search.and(selection),
            focus_byte,
            selection_clipped,
        })
    }

    pub(super) fn find(
        &self,
        regex: &regex::Regex,
        direction: Direction,
        position: usize,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> Result<Option<usize>> {
        let matches =
            |bytes: &[u8]| regex.is_match(&timestamps.for_line(&String::from_utf8_lossy(bytes)));
        let position = position.min(self.stats().lines.saturating_sub(1));
        match direction {
            Direction::First => self.scan(0..self.stats().lines, false, matches, cancel),
            Direction::Last => self.scan(0..self.stats().lines, true, matches, cancel),
            Direction::Next => {
                match self.scan(position + 1..self.stats().lines, false, matches, cancel)? {
                    Some(hit) => Ok(Some(hit)),
                    None => self.scan(0..position, false, matches, cancel),
                }
            }
            Direction::Previous => match self.scan(0..position, true, matches, cancel)? {
                Some(hit) => Ok(Some(hit)),
                None => self.scan(position + 1..self.stats().lines, true, matches, cancel),
            },
        }
    }

    fn scan(
        &self,
        range: Range<usize>,
        reverse: bool,
        matches: impl Fn(&[u8]) -> bool,
        cancel: &TransferCancel,
    ) -> Result<Option<usize>> {
        if range.is_empty() {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        if reverse {
            // Search backward by sparse-index block. Within a block retain
            // only its last match, without buffering all the lines.
            for block in (range.start / STRIDE..=(range.end - 1) / STRIDE).rev() {
                let start = range.start.max(block * STRIDE);
                let end = range.end.min((block + 1) * STRIDE);
                let mut reader = self.reader_at(start, cancel)?;
                let mut last = None;
                for line in start..end {
                    if !read_line(&mut reader, &mut bytes, LINE_LIMIT, cancel)? && matches(&bytes) {
                        last = Some(line);
                    }
                }
                if last.is_some() {
                    return Ok(last);
                }
            }
        } else {
            let mut reader = self.reader_at(range.start, cancel)?;
            for line in range {
                if !read_line(&mut reader, &mut bytes, LINE_LIMIT, cancel)? && matches(&bytes) {
                    return Ok(Some(line));
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::log_text::Query;
    use sha2::{Digest, Sha256};
    use std::io::{BufWriter, Write};

    #[test]
    fn snapshot_index_excludes_the_header_from_pages_and_reads() -> Result<()> {
        let header = b"saved log header\n\n";
        let body = b"first record\r\nsecond record\n";
        let mut file = tempfile::tempfile()?;
        file.write_all(header)?;
        file.write_all(body)?;
        let (index, digest) =
            Index::build_saved_log(Arc::new(file), header.len() as u64, || Ok(()))?;
        let expected: [u8; 32] =
            Sha256::digest([header.as_slice(), body.as_slice()].concat()).into();
        assert_eq!(digest, expected);
        let cancel = TransferCancel::default();
        assert_eq!(index.stats().lines, 2);
        assert_eq!(
            index.page(0, None, &cancel)?.lines,
            ["first record", "second record"]
        );
        let mut contents = Vec::new();
        index.reader()?.read_to_end(&mut contents)?;
        assert_eq!(contents, body);
        Ok(())
    }

    #[test]
    fn indexes_a_million_lines_and_searches_outside_the_last_page() -> Result<()> {
        let output = Arc::new(tempfile::tempfile()?);
        let mut write = BufWriter::new(output.try_clone()?);
        for line in 1..=1_000_000 {
            match line {
                200 => write.write_all(b"ERROR [overheat]\r\n")?,
                999_999 => write.write_all(b"ERROR [overheat]\n")?,
                1_000_000 => write.write_all("last 雪".as_bytes())?,
                _ => writeln!(write, "heartbeat {line}")?,
            }
        }
        write.flush()?;
        drop(write);

        let cancel = TransferCancel::default();
        let index = Index::build(output, &cancel)?;
        assert_eq!(index.stats().lines, 1_000_000);
        assert_eq!(index.offsets.len(), 1_000_000 / STRIDE + 1);
        let page = index.page(index.last_page(), None, &cancel)?;
        assert_eq!(page.lines.last().map(String::as_str), Some("last 雪"));
        assert!(page.lines.len() <= PAGE_LINES);
        let literal = Query {
            text: "[OVERHEAT]".into(),
            ..Default::default()
        };
        let regex = Query {
            text: r"^ERROR \[overheat\]$".into(),
            regex: true,
            match_case: true,
            whole_word: false,
        };
        let timestamps = TimestampFormat::Windows;
        let literal = literal.compile()?;
        let regex = regex.compile()?;
        assert_eq!(
            index.find(&literal, Direction::First, 0, timestamps, &cancel)?,
            Some(199)
        );
        assert_eq!(
            index.find(&literal, Direction::Last, 0, timestamps, &cancel)?,
            Some(999_998)
        );
        assert_eq!(
            index.find(&regex, Direction::Next, 199, timestamps, &cancel)?,
            Some(999_998)
        );
        assert_eq!(
            index.find(&regex, Direction::Previous, 199, timestamps, &cancel)?,
            Some(999_998)
        );
        assert_eq!(
            index.find(&regex, Direction::Next, 999_998, timestamps, &cancel)?,
            Some(199)
        );
        let mut hits = Vec::new();
        index.visit_matching_prefix(index.scan.bytes, &regex, timestamps, &cancel, |line, _| {
            hits.push(line);
            Ok(())
        })?;
        assert_eq!(hits, [200, 999_999]);
        cancel.cancel();
        assert!(
            index
                .find(&regex, Direction::First, 0, timestamps, &cancel)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn matching_prefix_keeps_the_captured_end_and_skips_oversized_lines() -> Result<()> {
        let cancel = TransferCancel::default();
        let mut file = tempfile::tempfile()?;
        file.write_all(b"hit one\n")?;
        writeln!(file, "hit {}", "x".repeat(LINE_LIMIT))?;
        file.write_all(b"hit partial")?;
        let end = file.metadata()?.len();
        let mut index = Index::build(Arc::new(file), &cancel)?;
        let mut append = tempfile::tempfile()?;
        let suffix = b" completed\nhit appended\n";
        append.write_all(suffix)?;
        index.append(&append, end + suffix.len() as u64, &cancel)?;

        let query = Query {
            text: "hit".into(),
            ..Default::default()
        };
        let mut rows = Vec::new();
        index.visit_matching_prefix(
            end,
            &query.compile()?,
            TimestampFormat::Server,
            &cancel,
            |line, text| {
                rows.push((line, text.to_owned()));
                Ok(())
            },
        )?;
        assert_eq!(rows, [(1, "hit one".into()), (3, "hit partial".into())]);
        Ok(())
    }

    #[test]
    fn follow_checks_only_new_complete_lines_and_skips_oversized_prefixes() -> Result<()> {
        let cancel = TransferCancel::default();
        let mut file = tempfile::tempfile()?;
        file.write_all(b"old hit\npart")?;
        let mut index = Index::build(Arc::new(file), &cancel)?;
        let start = index.complete_lines();
        let pattern = regex::Regex::new("hit")?;
        let check = |index: &Index, from| {
            index.first_complete_match(from, &pattern, TimestampFormat::Server, &cancel)
        };
        let append = |index: &mut Index, text: &str| {
            let mut file = tempfile::tempfile()?;
            file.write_all(text.as_bytes())?;
            index.append(&file, index.scan.bytes + text.len() as u64, &cancel)
        };
        append(&mut index, "ial hit\r")?;
        assert_eq!(check(&index, start)?, None);
        append(&mut index, "\nnoise\n")?;
        assert_eq!(check(&index, start)?, Some(1));
        let start = index.complete_lines();
        append(
            &mut index,
            &format!(
                "hit{}\nhit\nhit\n{}",
                "x".repeat(LINE_LIMIT),
                "more\n".repeat(PAGE_LINES * 2)
            ),
        )?;
        assert_eq!(check(&index, start)?, Some(4));
        assert_eq!(check(&index, index.complete_lines())?, None);
        Ok(())
    }

    #[test]
    fn extends_an_unterminated_line_and_keeps_the_last_good_index_on_failed_append() -> Result<()> {
        let cancel = TransferCancel::default();
        let output = Arc::new(tempfile::tempfile()?);
        let mut initial = output.try_clone()?;
        for _ in 0..STRIDE - 1 {
            initial.write_all(b"row\n")?;
        }
        initial.write_all(b"incomplete ")?;
        let size = initial.metadata()?.len();
        let mut index = Index::build(output, &cancel)?;

        let mut invalid = tempfile::tempfile()?;
        invalid.write_all(&vec![b'x'; 64 * 1024])?;
        invalid.write_all(b"\0")?;
        assert!(
            index
                .append(&invalid, size + 64 * 1024 + 1, &cancel)
                .is_err()
        );
        let previous = index.page(STRIDE - 1, None, &cancel)?;
        assert_eq!(previous.lines, ["incomplete "]);

        let mut valid = tempfile::tempfile()?;
        let suffix = "雪\nnext line\n".as_bytes();
        valid.write_all(suffix)?;
        index.append(&valid, size + suffix.len() as u64, &cancel)?;
        assert_eq!(index.stats().lines, STRIDE + 1);
        assert_eq!(index.offsets, [0, size + 4]);
        assert_eq!(
            index.page(STRIDE - 1, None, &cancel)?.lines,
            ["incomplete 雪", "next line"]
        );
        assert_eq!(index.page(STRIDE, None, &cancel)?.lines, ["next line"]);
        Ok(())
    }

    #[test]
    fn focused_pages_keep_full_selected_text_and_show_matches_after_the_preview() -> Result<()> {
        let cancel = TransferCancel::default();
        let prefix = "雪".repeat(DISPLAY_LIMIT + 40);
        let row = format!(
            "2026-07-01T00:05:00Z {prefix}\u{7}important marker {}",
            "x".repeat(DISPLAY_LIMIT)
        );
        let neighbor = "n".repeat(DISPLAY_LIMIT + 500);
        let mut file = tempfile::tempfile()?;
        writeln!(file, "{neighbor}\n{row}\n{neighbor}")?;
        let index = Index::build(Arc::new(file), &cancel)?;
        let pattern = regex::Regex::new("important marker")?;
        for clock in [TimestampFormat::Windows, TimestampFormat::Server] {
            let page = index.matched_page(1, &pattern, clock, &cancel)?;
            assert_eq!(page.matched, Some(1));
            assert!(!page.selection_clipped);
            assert_eq!(page.lines[1], log_text::visible_text(&row));
            let shown = page.displayed(clock).nth(1).unwrap();
            assert!(shown.starts_with('…') && shown.ends_with('…'));
            assert!(shown.contains("雪�important marker"));
            assert!(shown.chars().count() <= log_text::DISPLAY_COLUMNS + 2);
            assert!(page.lines[0].ends_with('…') && page.lines[2].ends_with('…'));
        }
        let page = index.page(0, Some(1), &cancel)?;
        assert!(page.matched.is_none());
        assert_eq!(page.lines[1], log_text::visible_text(&row));
        assert!(
            page.displayed(TimestampFormat::Server)
                .nth(1)
                .unwrap()
                .starts_with("2026-")
        );
        Ok(())
    }

    #[test]
    fn indexes_long_and_blank_lines_without_matching_a_truncated_prefix() -> Result<()> {
        let output = Arc::new(tempfile::tempfile()?);
        let mut file = output.try_clone()?;
        file.write_all(b"\n")?;
        file.write_all(&vec![b'x'; LINE_LIMIT * 3])?;
        file.write_all(b"\r\nxx\r\n")?;
        drop(file);

        let cancel = TransferCancel::default();
        let index = Index::build(output, &cancel)?;
        assert_eq!(index.stats().lines, 3);
        assert_eq!(index.stats().long_lines, 1);
        let page = index.page(0, None, &cancel)?;
        assert_eq!(page.lines[0], "");
        assert_eq!(page.lines[1].chars().count(), DISPLAY_LIMIT + 1);
        assert!(page.lines[1].ends_with('…'));
        assert_eq!(page.lines[2], "xx");
        let selected = index.page(0, Some(1), &cancel)?;
        assert!(selected.selection_clipped);
        assert_eq!(selected.lines[1].chars().count(), LINE_LIMIT + 1);
        let pattern = Query {
            text: "^x+$".into(),
            regex: true,
            match_case: true,
            whole_word: false,
        };
        let timestamps = TimestampFormat::Windows;
        let pattern = pattern.compile()?;
        assert_eq!(
            index.find(&pattern, Direction::First, 0, timestamps, &cancel)?,
            Some(2)
        );
        assert_eq!(
            index.find(&pattern, Direction::Next, 2, timestamps, &cancel)?,
            None
        );
        Ok(())
    }
}
