use crate::ssh::triage::DiagnosticStdout;
use anyhow::Result;
use std::collections::VecDeque;

pub(super) const RETAINED_BYTES: usize = 256 * 1024;
pub(super) const WIRE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub struct JournalSnapshot {
    pub text: String,
    /// Complete lines omitted before the retained suffix.
    pub dropped: usize,
    /// Incomplete or oversized lines were omitted after the retained lines.
    pub shortened: bool,
}

pub(super) struct Tail {
    limit: usize,
    retained: VecDeque<u8>,
    rows: usize,
    pending: Vec<u8>,
    oversized: bool,
    skipped_trailing: usize,
    dropped: usize,
}

impl Tail {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            retained: VecDeque::new(),
            rows: 0,
            pending: Vec::new(),
            oversized: false,
            skipped_trailing: 0,
            dropped: 0,
        }
    }

    fn input(&mut self, data: &[u8]) {
        for part in data.split_inclusive(|&byte| byte == b'\n') {
            let complete = part.last() == Some(&b'\n');
            if self.oversized || part.len() > self.limit - self.pending.len() {
                self.pending.clear();
                self.oversized = true;
                if complete {
                    self.skipped_trailing += 1;
                    self.oversized = false;
                }
                continue;
            }
            if complete {
                if self.skipped_trailing != 0 {
                    // A new retainable row starts a contiguous suffix after the gap.
                    self.dropped += self.rows + self.skipped_trailing;
                    self.rows = 0;
                    self.retained.clear();
                    self.skipped_trailing = 0;
                }
                let row_len = self.pending.len() + part.len();
                while self.retained.len() + row_len > self.limit {
                    let end = self
                        .retained
                        .iter()
                        .position(|&byte| byte == b'\n')
                        .expect("retained row");
                    self.retained.drain(..=end);
                    self.rows -= 1;
                    self.dropped += 1;
                }
                self.retained.extend(self.pending.drain(..));
                self.retained.extend(part.iter().copied());
                self.rows += 1;
            } else {
                self.pending.extend_from_slice(part);
            }
        }
    }

    pub(super) fn finish(self) -> JournalSnapshot {
        JournalSnapshot {
            text: String::from_utf8(self.retained.into())
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
            dropped: self.dropped,
            shortened: self.oversized || !self.pending.is_empty() || self.skipped_trailing != 0,
        }
    }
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
            let mut tail = Tail::new(expected.len());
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
        let mut tail = Tail::new(9);
        tail.input(b"one\ntwo\n000000000");
        tail.input(b"long line\nnew\n");
        let output = tail.finish();
        assert_eq!(output.text, "new\n");
        assert_eq!(output.dropped, 3);
        assert!(!output.shortened);

        let mut tail = Tail::new(8);
        tail.input(b"one\nnewest is too long\ncut");
        let output = tail.finish();
        assert_eq!(output.text, "one\n");
        assert_eq!(output.dropped, 0);
        assert!(output.shortened);
    }

    #[test]
    fn unterminated_fragments_never_evict_complete_rows() {
        for tail_fragment in [b"cut".as_slice(), b"too long to keep"] {
            let mut tail = Tail::new(8);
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
        let mut tail = Tail::new(RETAINED_BYTES);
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
}
