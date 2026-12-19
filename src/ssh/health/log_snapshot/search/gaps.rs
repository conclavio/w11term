//! Bounded ranking of gaps between consecutive matches in file order.
use super::{DateTime, Serialize, Utc, leading_timestamp, local_time};
use std::{cmp::Reverse, collections::BinaryHeap};

#[derive(Default, Serialize)]
pub struct GapReport {
    pub measured: usize,
    pub missing_timestamps: usize,
    pub reversed_timestamps: usize,
    pub interrupted: usize,
    pub longest: Vec<Gap>,
}

#[derive(Serialize)]
pub struct Gap {
    pub from_match: usize,
    pub from_line: usize,
    pub to_line: usize,
    pub from_time: String,
    pub to_time: String,
    pub elapsed_ms: i64,
}

// Higher duration first, then earlier source line. Defer formatting timestamps
// until the final ranking so an input with millions of matches stays cheap.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Ranked {
    elapsed_ms: i64,
    from_line: Reverse<usize>,
    to_line: usize,
    from_match: usize,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

pub struct GapTracker {
    limit: usize,
    top: BinaryHeap<Reverse<Ranked>>,
    report: GapReport,
    previous: Option<(usize, Option<DateTime<Utc>>)>,
    interrupted: bool,
    count: usize,
}

impl GapTracker {
    pub fn new(limit: usize) -> Self {
        Self {
            limit: limit.min(super::super::timeline_report::MAX_HITS),
            top: BinaryHeap::new(),
            report: GapReport::default(),
            previous: None,
            interrupted: false,
            count: 0,
        }
    }

    /// A skipped, oversized record might itself have been a match.
    pub fn interrupt(&mut self) {
        self.interrupted = true;
    }

    /// Record the original line number and unmodified contents of one match.
    pub fn record(&mut self, line: usize, bytes: &[u8]) {
        let instant = leading_timestamp(bytes).map(|time| time.to_utc());
        self.record_time(line, instant);
    }

    /// Record a timestamp already parsed from a saved entry. Its message
    /// can be clipped or start with a different clock than the event.
    pub fn record_time(&mut self, line: usize, instant: Option<DateTime<Utc>>) {
        self.count += 1;
        let interrupted = std::mem::take(&mut self.interrupted);
        let Some((from_line, previous)) = self.previous.replace((line, instant)) else {
            return;
        };
        if interrupted {
            self.report.interrupted += 1;
            return;
        }
        let (Some(start), Some(end)) = (previous, instant) else {
            self.report.missing_timestamps += 1;
            return;
        };
        if end < start {
            self.report.reversed_timestamps += 1;
            return;
        }
        self.report.measured += 1;
        let item = Ranked {
            elapsed_ms: (end - start).num_milliseconds(),
            from_line: Reverse(from_line),
            to_line: line,
            from_match: self.count - 1,
            start,
            end,
        };
        if self.top.len() < self.limit {
            self.top.push(Reverse(item));
        } else if let Some(mut smallest) = self.top.peek_mut()
            && item > smallest.0
        {
            *smallest = Reverse(item);
        }
    }

    pub fn finish(mut self) -> GapReport {
        self.report.longest = self
            .top
            .into_sorted_vec()
            .into_iter()
            .map(|Reverse(item)| Gap {
                from_match: item.from_match,
                from_line: item.from_line.0,
                to_line: item.to_line,
                from_time: local_time(item.start),
                to_time: local_time(item.end),
                elapsed_ms: item.elapsed_ms,
            })
            .collect();
        self.report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_by_duration_and_original_position_with_bounded_storage() {
        let mut tracker = GapTracker::new(2);
        for i in 0..10_000 {
            let second = [0, 1, 6, 11, 18][i % 5];
            tracker.record(
                i + 1,
                format!("2026-05-01T00:00:{second:02}Z tick").as_bytes(),
            );
            assert!(tracker.top.len() <= 2);
        }
        let report = tracker.finish();
        assert_eq!(report.measured, 8000);
        assert_eq!(report.reversed_timestamps, 1999);
        assert_eq!(report.longest[0].from_line, 4);
        assert_eq!(report.longest[1].from_line, 9);
        assert_eq!(report.longest[0].elapsed_ms, 7000);
    }
}
