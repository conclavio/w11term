use super::log_snapshot::text::leading_timestamp;
use crate::ssh::triage::DiagnosticStdout;
use anyhow::Result;
use chrono::{DateTime, Utc};
use std::collections::VecDeque;

pub(super) const RETAINED_BYTES: usize = 256 * 1024;
pub(super) const WIRE_BYTES: usize = 16 * 1024 * 1024;
const TIMESTAMP_PREFIX_BYTES: usize = 64;

#[derive(Debug)]
pub struct RecentLogSnapshot {
    pub text: String,
    /// Complete lines omitted before the retained suffix.
    pub dropped: usize,
    /// Incomplete or oversized lines were omitted after the retained lines.
    pub shortened: bool,
}

pub(super) struct Tail {
    limit: usize,
    row_limit: Option<usize>,
    retained: VecDeque<u8>,
    rows: usize,
    pending: Vec<u8>,
    oversized: bool,
    skipped_trailing: usize,
    dropped: usize,
    timestamps: Option<Timestamps>,
}

#[derive(Default)]
struct Timestamps {
    // Aligns only with retained rows; parse a prefix once when it arrives.
    retained: VecDeque<Option<DateTime<Utc>>>,
    last_retained: Option<DateTime<Utc>>,
    last_skipped_trailing: Option<DateTime<Utc>>,
    prior: Option<DateTime<Utc>>,
}

impl Tail {
    pub(super) fn new(limit: usize, row_limit: Option<usize>, track_timestamp: bool) -> Self {
        debug_assert!(row_limit != Some(0));
        Self {
            limit,
            row_limit,
            retained: VecDeque::new(),
            rows: 0,
            pending: Vec::new(),
            oversized: false,
            skipped_trailing: 0,
            dropped: 0,
            timestamps: track_timestamp.then(Timestamps::default),
        }
    }

    fn input(&mut self, data: &[u8]) {
        for part in data.split_inclusive(|&byte| byte == b'\n') {
            let complete = part.last() == Some(&b'\n');
            if self.oversized || part.len() > self.limit - self.pending.len() {
                self.oversized = true;
                if self.timestamps.is_some() {
                    self.pending.truncate(TIMESTAMP_PREFIX_BYTES);
                    let missing = TIMESTAMP_PREFIX_BYTES - self.pending.len();
                    self.pending
                        .extend_from_slice(&part[..part.len().min(missing)]);
                } else {
                    self.pending.clear();
                }
                if complete {
                    if let Some(timestamps) = &mut self.timestamps {
                        timestamps.last_skipped_trailing =
                            row_timestamp(&self.pending, &[]).or(timestamps.last_skipped_trailing);
                    }
                    self.pending.clear();
                    self.skipped_trailing += 1;
                    self.oversized = false;
                }
                continue;
            }
            if complete {
                self.retain(part);
            } else {
                self.pending.extend_from_slice(part);
            }
        }
    }

    fn retain(&mut self, part: &[u8]) {
        if self.skipped_trailing != 0 {
            // A new retainable row starts a contiguous suffix after the gap.
            self.dropped += self.rows + self.skipped_trailing;
            self.rows = 0;
            self.retained.clear();
            self.skipped_trailing = 0;
            if let Some(timestamps) = &mut self.timestamps {
                timestamps.prior = timestamps
                    .last_skipped_trailing
                    .take()
                    .or(timestamps.last_retained)
                    .or(timestamps.prior);
                timestamps.last_retained = None;
                timestamps.retained.clear();
            }
        }
        let row_len = self.pending.len() + part.len();
        while self.retained.len() + row_len > self.limit
            || self.row_limit.is_some_and(|limit| self.rows >= limit)
        {
            let end = self
                .retained
                .iter()
                .position(|&byte| byte == b'\n')
                .expect("retained row");
            self.retained.drain(..=end);
            self.rows -= 1;
            self.dropped += 1;
            if let Some(timestamps) = &mut self.timestamps
                && let Some(timestamp) = timestamps.retained.pop_front().flatten()
            {
                timestamps.prior = Some(timestamp);
            }
        }
        if let Some(timestamps) = &mut self.timestamps {
            let stamp = row_timestamp(&self.pending, part);
            timestamps.last_retained = stamp.or(timestamps.last_retained);
            timestamps.retained.push_back(stamp);
        }
        self.retained.extend(self.pending.drain(..));
        self.retained.extend(part.iter().copied());
        self.rows += 1;
    }

    pub(super) fn finish(self) -> RecentLogSnapshot {
        RecentLogSnapshot {
            text: String::from_utf8(self.retained.into())
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
            dropped: self.dropped,
            shortened: self.oversized || !self.pending.is_empty() || self.skipped_trailing != 0,
        }
    }

    pub(super) fn finish_docker(mut self) -> (RecentLogSnapshot, Option<DateTime<Utc>>) {
        if !self.oversized && !self.pending.is_empty() {
            // Docker's SSH framing delivers the last record without synthesizing a newline.
            self.retain(&[]);
        }
        let prior = self
            .timestamps
            .as_ref()
            .and_then(|timestamps| timestamps.prior);
        (self.finish(), prior)
    }
}

fn row_timestamp(prefix: &[u8], remainder: &[u8]) -> Option<DateTime<Utc>> {
    let mut bytes = [0; TIMESTAMP_PREFIX_BYTES];
    let first = prefix.len().min(bytes.len());
    let last = remainder.len().min(bytes.len() - first);
    bytes[..first].copy_from_slice(&prefix[..first]);
    bytes[first..first + last].copy_from_slice(&remainder[..last]);
    let row = &bytes[..first + last];
    let row = row.strip_suffix(b"\n").unwrap_or(row);
    let row = row.strip_suffix(b"\r").unwrap_or(row);
    leading_timestamp(row).map(|instant| instant.to_utc())
}

impl DiagnosticStdout for Tail {
    async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.input(bytes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_newest_complete_records_at_every_packet_boundary() {
        let input = "older\n\n雪\r\nnew\n";
        let expected = "\n雪\r\nnew\n";
        for boundary in 0..=input.len() {
            let mut tail = Tail::new(expected.len(), None, false);
            let (before, after) = input.as_bytes().split_at(boundary);
            tail.input(before);
            tail.input(after);
            let output = tail.finish();
            assert_eq!(output.text, expected, "packet boundary {boundary}");
            assert_eq!(output.dropped, 1);
            assert!(!output.shortened);
        }
    }

    #[test]
    fn oversized_completed_line_drops_the_prefix_and_keeps_later_records() {
        let mut tail = Tail::new(9, None, false);
        tail.input(b"one\ntwo\n000000000");
        tail.input(b"long line\nnew\n");
        let output = tail.finish();
        assert_eq!(output.text, "new\n");
        assert_eq!(output.dropped, 3);
        assert!(!output.shortened);

        let mut tail = Tail::new(8, None, false);
        tail.input(b"one\nnewest is too long\ncut");
        let output = tail.finish();
        assert_eq!(output.text, "one\n");
        assert_eq!(output.dropped, 0);
        assert!(output.shortened);
    }

    #[test]
    fn unterminated_fragments_never_evict_complete_rows() {
        for tail_fragment in [b"cut".as_slice(), b"too long to keep"] {
            let mut tail = Tail::new(8, None, false);
            tail.input(b"one\ntwo\n");
            tail.input(tail_fragment);
            let output = tail.finish();
            assert_eq!(output.text, "one\ntwo\n");
            assert_eq!(output.dropped, 0);
            assert!(output.shortened);
        }
    }

    #[test]
    fn retained_and_unfinished_bytes_stay_bounded_during_large_replies() {
        let mut tail = Tail::new(RETAINED_BYTES, None, false);
        let chunk = vec![b'x'; RETAINED_BYTES];
        for _ in 0..WIRE_BYTES / RETAINED_BYTES {
            tail.input(&chunk);
            assert!(tail.retained.len() <= RETAINED_BYTES);
            assert!(tail.pending.len() <= RETAINED_BYTES);
        }
        tail.input(b"\n\xff\n");
        let output = tail.finish();
        assert_eq!(output.text, "\u{fffd}\n");
        assert_eq!(output.dropped, 1);
        assert!(!output.shortened);
    }

    #[test]
    fn docker_final_line_keeps_its_bytes_and_counts_toward_both_caps() {
        for (bytes, rows) in [(24, Some(2)), (13, None)] {
            let mut tail = Tail::new(bytes, rows, false);
            tail.input(b"earlier\nstd");
            tail.input(b"out\nstderr");
            let (output, prior) = tail.finish_docker();
            assert_eq!(output.text, "stdout\nstderr");
            assert_eq!(output.dropped, 1);
            assert!(!output.shortened);
            assert!(prior.is_none());
        }
    }

    #[test]
    fn compose_retained_continuation_keeps_evicted_timestamp() {
        let stamp = "2026-10-21T12:00:00.123456789Z";
        let mut tail = Tail::new(80, Some(2), true);
        tail.input(format!("{stamp} first\n").as_bytes());
        tail.input(b"continued\nnewest");
        let (output, prior) = tail.finish_docker();
        assert_eq!(output.text, "continued\nnewest");
        assert_eq!(output.dropped, 1);
        assert_eq!(
            prior,
            Some(DateTime::parse_from_rfc3339(stamp).unwrap().to_utc())
        );
    }

    #[test]
    fn compose_oversized_omission_keeps_timestamp_of_the_gap() {
        let stamp = "2026-10-21T12:00:01.000000001Z";
        let mut tail = Tail::new(36, Some(100), true);
        tail.input(b"2026-10-21T12:00:00Z earlier\n");
        tail.input(&stamp.as_bytes()[..12]);
        tail.input(&stamp.as_bytes()[12..]);
        tail.input(b" one line is too long for this budget\n");
        tail.input(b"continuation without timestamp\n");
        let (output, prior) = tail.finish_docker();
        assert_eq!(output.text, "continuation without timestamp\n");
        assert_eq!(output.dropped, 2);
        assert_eq!(
            prior,
            Some(DateTime::parse_from_rfc3339(stamp).unwrap().to_utc())
        );
    }

    #[test]
    fn timestamp_only_evicted_line_matches_compose_line_parsing() {
        let stamp = "2026-10-21T12:00:00.123456789Z";
        let mut tail = Tail::new(64, Some(1), true);
        tail.input(format!("{stamp}\r\ncontinued\n").as_bytes());
        let (output, prior) = tail.finish_docker();
        assert_eq!(output.text, "continued\n");
        assert_eq!(
            prior,
            Some(DateTime::parse_from_rfc3339(stamp).unwrap().to_utc())
        );
    }
}
