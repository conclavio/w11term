//! Exact binary byte counts for file searches and storage alerts.
use anyhow::{Context, Result, bail};

const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

pub(crate) fn parse(text: &str) -> Result<Option<u64>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let boundary = text.bytes().take_while(u8::is_ascii_digit).count();
    let (number, suffix) = text.split_at(boundary);
    let value: u64 = number
        .parse()
        .context("Expected a whole, nonnegative size")?;
    let suffix = suffix.trim();
    let unit = if suffix.is_empty() {
        0
    } else if let Some(index) = UNITS
        .iter()
        .position(|unit| suffix.eq_ignore_ascii_case(unit))
    {
        index
    } else {
        bail!("Use bytes or a binary unit such as KiB, MiB, or GiB");
    };
    value
        .checked_mul(1 << (unit * 10))
        .map(Some)
        .context("Size is too large")
}

/// Never round a threshold, particularly at the one-byte boundary.
pub(crate) fn exact(value: u64) -> String {
    let unit = if value == 0 {
        0
    } else {
        value.trailing_zeros() as usize / 10
    };
    format!("{} {}", value >> (unit * 10), UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_whole_bytes_in_the_largest_exact_unit() {
        assert_eq!(exact(0), "0 B");
        assert_eq!(exact(1025), "1025 B");
        assert_eq!(exact(2 << 30), "2 GiB");
        for n in [0, 1, 1023, 1024, 1 << 50, 3 << 60, 1 << 63, u64::MAX] {
            assert_eq!(parse(&exact(n)).unwrap(), Some(n));
        }
        assert_eq!(parse(" 2mIb ").unwrap(), Some(2 << 20));
        assert_eq!(parse(" ").unwrap(), None);
        for bad in ["16 EiB", "1.5 GiB", "123 MB", "-1", "B", "1%"] {
            assert!(parse(bad).is_err());
        }
    }
}
