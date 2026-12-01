use super::text::{read_line, split_timestamp};
use crate::sftp::TransferCancel;
use anyhow::{Result, bail};
use chrono::{DateTime, Local, Utc};
use std::io::BufRead;

// The longest supported leading timestamp, including its delimiter, fits here.
const PREFIX_BYTES: usize = 64;

/// Resolve a timestamp to its zero-based position in the captured body.
pub fn find_entry(
    reader: &mut impl BufRead,
    requested: DateTime<Utc>,
    cancel: &TransferCancel,
) -> Result<(usize, DateTime<Utc>)> {
    let mut prefix = Vec::new();
    let mut line = 0;
    let mut best = None;
    let mut latest = None;
    while !reader.fill_buf()?.is_empty() {
        read_line(reader, &mut prefix, PREFIX_BYTES, cancel)?;
        if let (_, Some(stamp)) = split_timestamp(&String::from_utf8_lossy(&prefix)) {
            let instant = stamp.to_utc();
            if instant == requested {
                return Ok((line, instant));
            }
            if instant > requested && best.is_none_or(|(_, current)| instant < current) {
                best = Some((line, instant));
            }
            latest = Some(latest.map_or(instant, |current: DateTime<Utc>| current.max(instant)));
        }
        line += 1;
    }
    if let Some(entry) = best {
        return Ok(entry);
    }
    if let Some(latest) = latest {
        bail!(
            "No timestamped entry at or after {}. Latest captured timestamp is {}.",
            requested.with_timezone(&Local).to_rfc3339(),
            latest.with_timezone(&Local).to_rfc3339()
        );
    }
    bail!("The SSH log snapshot has no entries with a recognized timestamp and UTC offset");
}

#[cfg(test)]
mod tests {
    use super::*;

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
