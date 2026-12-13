use super::{
    Header, archive,
    context::excerpt_text,
    file::open_snapshot_file,
    text::{LINE_LIMIT, TimestampFormat, leading_timestamp, log_line, read_line},
    timeline_report::{ContextBlock, ContextLine},
};
use crate::sftp::TransferCancel;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Take},
    ops::RangeInclusive,
    path::Path,
};

pub mod bookmarked;
pub mod gaps;
pub mod timeline;

#[derive(Clone, Copy, Default)]
pub struct TimeWindow {
    pub from: Option<DateTime<Utc>>,
    pub before: Option<DateTime<Utc>>,
}

impl TimeWindow {
    pub fn validate(self) -> Result<()> {
        if let (Some(from), Some(before)) = (self.from, self.before) {
            ensure!(from < before, "--from must be earlier than --before");
        }
        Ok(())
    }

    fn coverage(self) -> TimeCoverage {
        TimeCoverage {
            from: self.from.map(local_time),
            before: self.before.map(local_time),
            lines_in_window: 0,
            untimestamped_lines: 0,
        }
    }

    fn contains(&self, instant: DateTime<Utc>) -> bool {
        self.from.is_none_or(|from| instant >= from)
            && self.before.is_none_or(|before| instant < before)
    }
}

pub(super) fn local_time(instant: DateTime<Utc>) -> String {
    instant.with_timezone(&Local).to_rfc3339()
}

#[derive(Serialize)]
pub struct FileCoverage {
    endpoint: String,
    source: String,
    dropped_lines: usize,
    shortened: bool,
    retained_lines: usize,
    pub(crate) oversized_lines: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    time_window: Option<TimeCoverage>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct TimeCoverage {
    from: Option<String>,
    before: Option<String>,
    lines_in_window: usize,
    untimestamped_lines: usize,
}

struct SnapshotInput {
    reader: Take<BufReader<File>>,
    body_offset: u64,
    body_bytes: u64,
    cancel: TransferCancel,
}

impl SnapshotInput {
    fn rewind(&mut self) -> Result<()> {
        self.reader
            .get_mut()
            .seek(SeekFrom::Start(self.body_offset))?;
        self.reader.set_limit(self.body_bytes);
        Ok(())
    }
}

pub struct SnapshotScan {
    input: SnapshotInput,
    bytes: Vec<u8>,
    window: TimeWindow,
    coverage: FileCoverage,
}

pub struct Entry<'a> {
    pub line: usize,
    pub oversized_before: usize,
    instant: Option<DateTime<Utc>>,
    pub bytes: &'a [u8],
    shortened: bool,
}

impl SnapshotScan {
    pub fn open(
        path: &Path,
        window: TimeWindow,
        timestamp_required: bool,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        ensure!(!cancel.is_cancelled(), "SSH log search canceled");
        let (file, header) = open_snapshot_file(path)?;
        Self::from_snapshot(file, header, window, timestamp_required, cancel)
    }

    pub fn open_archive(
        path: &Path,
        side: archive::Side,
        window: TimeWindow,
        cancel: &TransferCancel,
    ) -> Result<(Self, archive::Member)> {
        ensure!(!cancel.is_cancelled(), "SSH log search canceled");
        let input = archive::open_member(path, side)?;
        let scan = Self::from_region(input.file, input.header, input.body, window, false, cancel)?;
        Ok((scan, input.member))
    }

    fn from_snapshot(
        file: File,
        header: Header,
        window: TimeWindow,
        timestamp_required: bool,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let body = header.body_offset..file.metadata()?.len();
        Self::from_region(file, header, body, window, timestamp_required, cancel)
    }

    fn from_region(
        file: File,
        header: Header,
        body: std::ops::Range<u64>,
        window: TimeWindow,
        timestamp_required: bool,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let mut reader = BufReader::with_capacity(LINE_LIMIT, file);
        reader.seek(SeekFrom::Start(body.start))?;
        let body_bytes = body
            .end
            .checked_sub(body.start)
            .context("Invalid SSH log length")?;
        Ok(Self {
            input: SnapshotInput {
                reader: reader.take(body_bytes),
                body_offset: body.start,
                body_bytes,
                cancel: cancel.clone(),
            },
            bytes: Vec::new(),
            window,
            coverage: FileCoverage {
                endpoint: header.endpoint,
                source: header.source,
                dropped_lines: header.dropped,
                shortened: header.shortened,
                retained_lines: 0,
                oversized_lines: 0,
                time_window: (timestamp_required
                    || window.from.is_some()
                    || window.before.is_some())
                .then(|| window.coverage()),
            },
        })
    }

    pub fn next_entry(&mut self) -> Result<Option<Entry<'_>>> {
        self.next_record(false)
    }

    fn next_record(&mut self, include_oversized: bool) -> Result<Option<Entry<'_>>> {
        let SnapshotInput { reader, cancel, .. } = &mut self.input;
        while !reader.fill_buf()?.is_empty() {
            self.coverage.retained_lines += 1;
            let line = self
                .coverage
                .dropped_lines
                .checked_add(self.coverage.retained_lines)
                .context("The SSH log snapshot line count is out of range")?;
            let oversized = read_line(reader, &mut self.bytes, LINE_LIMIT, cancel)?;
            self.coverage.oversized_lines += usize::from(oversized);
            let instant = if let Some(coverage) = &mut self.coverage.time_window {
                let Some(stamp) = leading_timestamp(&self.bytes).map(|stamp| stamp.to_utc()) else {
                    coverage.untimestamped_lines += 1;
                    continue;
                };
                if !self.window.contains(stamp) {
                    continue;
                }
                coverage.lines_in_window += 1;
                Some(stamp)
            } else {
                None
            };
            if !oversized || include_oversized {
                return Ok(Some(Entry {
                    line,
                    oversized_before: self.coverage.oversized_lines - usize::from(oversized),
                    instant,
                    bytes: &self.bytes,
                    shortened: oversized,
                }));
            }
        }
        Ok(None)
    }

    pub fn context(
        &mut self,
        anchors: &[usize],
        radius: usize,
        timestamps: TimestampFormat,
    ) -> Result<Vec<ContextBlock>> {
        read_context(&mut self.input, &self.coverage, anchors, radius, timestamps)
    }

    pub fn into_coverage(self) -> FileCoverage {
        self.coverage
    }
}

// Anchors are original line numbers in ascending order.
fn context_ranges(
    coverage: &FileCoverage,
    anchors: &[usize],
    radius: usize,
) -> Vec<RangeInclusive<usize>> {
    let mut ranges: Vec<RangeInclusive<usize>> = Vec::new();
    // The initial scan has already checked the last original line number.
    let last = coverage.dropped_lines + coverage.retained_lines;
    for &line in anchors {
        let start = line.saturating_sub(radius).max(coverage.dropped_lines + 1);
        let end = line.saturating_add(radius).min(last);
        if let Some(previous) = ranges.last_mut()
            && start <= previous.end().saturating_add(1)
        {
            *previous = *previous.start()..=end;
        } else {
            ranges.push(start..=end);
        }
    }
    ranges
}

fn read_context(
    input: &mut SnapshotInput,
    coverage: &FileCoverage,
    anchors: &[usize],
    radius: usize,
    timestamps: TimestampFormat,
) -> Result<Vec<ContextBlock>> {
    if anchors.is_empty() {
        return Ok(Vec::new());
    }
    input.rewind()?;
    let SnapshotInput { reader, cancel, .. } = input;
    let mut context = Vec::new();
    let mut bytes = Vec::new();
    let mut consumed = coverage.dropped_lines;
    for range in context_ranges(coverage, anchors, radius) {
        let (first_line, last_line) = range.clone().into_inner();
        for _ in consumed..first_line - 1 {
            read_line(reader, &mut bytes, 0, cancel)?;
        }
        let mut lines = Vec::with_capacity(last_line - first_line + 1);
        for line in range {
            ensure!(
                !reader.fill_buf()?.is_empty(),
                "The captured log context is unavailable"
            );
            let clipped = read_line(reader, &mut bytes, LINE_LIMIT, cancel)?;
            let text = log_line(&bytes);
            let text = timestamps.for_line(&text);
            let (text, shortened) = excerpt_text(&text, clipped);
            lines.push(ContextLine {
                line,
                text,
                matched: anchors.binary_search(&line).is_ok(),
                shortened,
            });
        }
        context.push(ContextBlock {
            first_line,
            last_line,
            lines,
        });
        consumed = last_line;
    }
    Ok(context)
}
