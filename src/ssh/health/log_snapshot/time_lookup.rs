use super::{
    context::{EXCERPT_TEXT_LIMIT, excerpt_text},
    text::{TIMESTAMP_PREFIX_BYTES, leading_timestamp, log_line, read_line},
};
use crate::sftp::TransferCancel;
use anyhow::{Result, bail, ensure};
use chrono::{DateTime, Local, Utc};
use std::io::BufRead;

/// Resolve a timestamp to its zero-based position in the captured body.
pub fn find_entry(
    reader: &mut impl BufRead,
    requested: DateTime<Utc>,
    cancel: &TransferCancel,
) -> Result<(usize, DateTime<Utc>)> {
    scan(
        reader,
        Lookup::new(requested),
        cancel,
        TIMESTAMP_PREFIX_BYTES,
        |_, _| {},
    )
    .and_then(Lookup::finish)
}

/// Search the captured body on both sides of a Health observation. Entries
/// can arrive out of order. On a tie prefer the earlier timestamp, then the
/// first row in the file. Continue to bound each read to its timestamp prefix.
pub fn find_nearest_entry(
    reader: &mut impl BufRead,
    requested: DateTime<Utc>,
    cancel: &TransferCancel,
) -> Result<(usize, DateTime<Utc>)> {
    let lookup = Lookup::nearest(requested);
    scan(reader, lookup, cancel, TIMESTAMP_PREFIX_BYTES, |_, _| {}).and_then(Lookup::finish)
}

/// Track the entry closest to a requested instant while the caller indexes
/// chunks of a log. Only the timestamp prefix crosses a chunk boundary.
pub struct NearestEntry {
    lookup: Lookup,
    line: usize,
    prefix: Vec<u8>,
}

impl NearestEntry {
    pub fn new(requested: DateTime<Utc>) -> Self {
        Self {
            lookup: Lookup::nearest(requested),
            line: 0,
            prefix: Vec::with_capacity(TIMESTAMP_PREFIX_BYTES),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        for part in bytes.split_inclusive(|&byte| byte == b'\n') {
            if self
                .lookup
                .best
                .is_some_and(|(_, time)| time == self.lookup.requested)
            {
                return;
            }
            let remaining = TIMESTAMP_PREFIX_BYTES - self.prefix.len();
            let content = part.strip_suffix(b"\n").unwrap_or(part);
            self.prefix
                .extend_from_slice(&content[..content.len().min(remaining)]);
            if part.ends_with(b"\n") {
                self.record();
                self.prefix.clear();
                self.line += 1;
            }
        }
    }

    fn record(&mut self) {
        let line = self.prefix.strip_suffix(b"\r").unwrap_or(&self.prefix);
        self.lookup.record(self.line, line);
    }

    pub fn finish(mut self) -> Option<usize> {
        if !self.prefix.is_empty() {
            self.record();
        }
        self.lookup.best.map(|(line, _)| line)
    }
}

pub(super) enum ExcerptLookup {
    Found {
        index: usize,
        timestamp: DateTime<Utc>,
        text: String,
        shortened: bool,
    },
    NoEntry {
        latest: Option<DateTime<Utc>>,
    },
}

pub(super) fn find_excerpt(
    reader: &mut impl BufRead,
    requested: DateTime<Utc>,
    cancel: &TransferCancel,
) -> Result<ExcerptLookup> {
    let mut excerpt = (String::new(), false);
    let lookup = scan(
        reader,
        Lookup::new(requested),
        cancel,
        EXCERPT_TEXT_LIMIT,
        |bytes, clipped| {
            excerpt = excerpt_text(&log_line(bytes), clipped);
        },
    )?;
    let Some((index, timestamp)) = lookup.best else {
        return Ok(ExcerptLookup::NoEntry {
            latest: lookup.latest,
        });
    };
    let (text, shortened) = excerpt;
    Ok(ExcerptLookup::Found {
        index,
        timestamp,
        text,
        shortened,
    })
}

fn scan(
    reader: &mut impl BufRead,
    mut lookup: Lookup,
    cancel: &TransferCancel,
    limit: usize,
    mut keep: impl FnMut(&[u8], bool),
) -> Result<Lookup> {
    let mut prefix = Vec::new();
    let mut line = 0;
    while !reader.fill_buf()?.is_empty() {
        let clipped = read_line(reader, &mut prefix, limit, cancel)?;
        if let Some(instant) = lookup.record(line, &prefix) {
            keep(&prefix, clipped);
            if instant == lookup.requested {
                break;
            }
        }
        line += 1;
    }
    Ok(lookup)
}

/// Resolve the same timestamp against a retained, in-memory capture.
pub fn find_in_lines<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    requested: DateTime<Utc>,
    cancel: &TransferCancel,
) -> Result<(usize, DateTime<Utc>)> {
    let mut lookup = Lookup::new(requested);
    for (line, text) in lines.into_iter().enumerate() {
        ensure!(!cancel.is_cancelled(), "Log request cancelled");
        if lookup.record(line, text.as_bytes()) == Some(requested) {
            break;
        }
    }
    lookup.finish()
}

struct Lookup {
    requested: DateTime<Utc>,
    nearest: bool,
    best: Option<(usize, DateTime<Utc>)>,
    latest: Option<DateTime<Utc>>,
}

impl Lookup {
    fn nearest(requested: DateTime<Utc>) -> Self {
        Self {
            nearest: true,
            ..Self::new(requested)
        }
    }

    fn new(requested: DateTime<Utc>) -> Self {
        Self {
            requested,
            nearest: false,
            best: None,
            latest: None,
        }
    }

    fn record(&mut self, line: usize, text: &[u8]) -> Option<DateTime<Utc>> {
        let instant = leading_timestamp(text)?.to_utc();
        if self.nearest {
            let rank = |stamp: DateTime<Utc>| ((stamp - self.requested).abs(), stamp);
            if self
                .best
                .is_some_and(|(_, current)| rank(instant) >= rank(current))
            {
                return None;
            }
        } else {
            self.latest = Some(self.latest.map_or(instant, |current| current.max(instant)));
            if instant < self.requested || self.best.is_some_and(|(_, current)| instant >= current)
            {
                return None;
            }
        }
        self.best = Some((line, instant));
        Some(instant)
    }

    fn finish(self) -> Result<(usize, DateTime<Utc>)> {
        if let Some(entry) = self.best {
            return Ok(entry);
        }
        if let Some(latest) = self.latest {
            bail!(
                "No timestamped entry at or after {}. Latest captured timestamp is {}.",
                self.requested.with_timezone(&Local).to_rfc3339(),
                latest.with_timezone(&Local).to_rfc3339()
            );
        }
        bail!("The SSH log snapshot has no entries with a recognized timestamp and UTC offset");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexing_matches_nearest_lookup_across_split_timestamps_and_unterminated_lines() {
        let at = "2026-11-01T09:00:00Z".parse().unwrap();
        let mut rows = format!(
            "{}\r\n\n2026-11-01T01:00:00.250-08:00 after\r\n2026-11-01T01:59:59.750-07:00 before",
            "x".repeat(701)
        );
        for line in [3, 4] {
            assert_eq!(
                find_nearest_entry(&mut rows.as_bytes(), at, &TransferCancel::default())
                    .unwrap()
                    .0,
                line
            );
            for size in [1, 7, 64, 257, 4096] {
                let mut nearest = NearestEntry::new(at);
                for chunk in rows.as_bytes().chunks(size) {
                    nearest.push(chunk);
                    assert!(nearest.prefix.len() <= TIMESTAMP_PREFIX_BYTES);
                }
                assert_eq!(nearest.finish(), Some(line));
            }
            rows.push_str("\n2026-11-01T09:00:00Z\r\n2026-11-01T09:00:00Z repeat\n");
        }
        let mut untimed = NearestEntry::new(at);
        untimed.push(b"unknown\r\nmore");
        assert_eq!(untimed.finish(), None);
    }

    #[test]
    fn nearest_entry_checks_both_sides_across_offsets_and_keeps_first_tie() -> Result<()> {
        let stamp = |time| DateTime::parse_from_rfc3339(time).unwrap().to_utc();
        let target = stamp("2026-11-01T09:00:00.000Z");
        let rows = concat!(
            "2026-11-01T01:00:00.250-08:00 just after\n",
            "no timestamp\n",
            "2026-11-01T01:59:59.750-07:00 just before\n",
            "2026-11-01T08:59:59.750Z duplicate\n",
            "2026-11-01T08:50:00Z stale\n"
        );
        let cancel = TransferCancel::default();
        let nearest = |when| find_nearest_entry(&mut rows.as_bytes(), when, &cancel);
        assert_eq!(nearest(target)?, (2, stamp("2026-11-01T08:59:59.750Z")));
        assert_eq!(find_entry(&mut rows.as_bytes(), target, &cancel)?.0, 0);
        assert_eq!(nearest(stamp("2026-11-01T09:00:00.001Z"))?.0, 0);
        assert_eq!(nearest(stamp("2026-11-01T09:05:00Z"))?.0, 0);
        assert_eq!(nearest(stamp("2026-11-01T08:50:00Z"))?.0, 4);
        assert!(find_nearest_entry(&mut b"no time\n".as_slice(), target, &cancel).is_err());
        cancel.cancel();
        assert!(nearest(target).is_err());
        Ok(())
    }

    #[test]
    fn resolves_out_of_order_entries_and_distinguishes_a_repeated_hour() -> Result<()> {
        let stamp = |time| DateTime::parse_from_rfc3339(time).unwrap().to_utc();
        let capture = concat!(
            "2026-11-01T01:30:00-08:00 second occurrence\n",
            "[2026-11-01 01:30:00.25-0700] first occurrence\n",
            "2026-11-01T08:31:00Z later than the first occurrence\n",
            "2026-11-01T01:30:00.250-07:00 duplicate\n",
            "2026-11-01 01:30:02 local with no offset",
        );
        let find = |time| {
            find_entry(
                &mut capture.as_bytes(),
                stamp(time),
                &TransferCancel::default(),
            )
        };
        assert_eq!(
            find("2026-11-01T01:30:00-07:00")?,
            (1, stamp("2026-11-01T08:30:00.25Z"))
        );
        assert_eq!(find("2026-11-01T08:30:00.25Z")?.0, 1);
        assert_eq!(find("2026-11-01T01:30:00-08:00")?.0, 0);
        assert_eq!(find("2026-11-01T08:30:00.251Z")?.0, 2);
        assert_eq!(
            find_in_lines(
                capture.lines(),
                stamp("2026-11-01T08:30:00.251Z"),
                &TransferCancel::default()
            )?,
            find("2026-11-01T08:30:00.251Z")?
        );
        assert!(
            find("2026-11-01T10:00:00Z")
                .unwrap_err()
                .to_string()
                .contains("Latest captured timestamp")
        );
        Ok(())
    }

    #[test]
    fn reads_only_timestamp_prefixes_on_oversized_lines() -> Result<()> {
        let time = DateTime::parse_from_rfc3339("2026-12-01T10:30:00Z")?.to_utc();
        let capture = format!("no stamp\n2026-12-01T10:30:00Z {}", "雪".repeat(100_000));
        let cancel = TransferCancel::default();
        assert_eq!(
            find_entry(&mut capture.as_bytes(), time, &cancel)?,
            (1, time)
        );
        assert!(
            find_entry(&mut b"just a message\n".as_slice(), time, &cancel)
                .unwrap_err()
                .to_string()
                .contains("no entries")
        );
        cancel.cancel();
        assert!(find_entry(&mut capture.as_bytes(), time, &cancel).is_err());
        Ok(())
    }
}
