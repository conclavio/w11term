//! Two headerless /proc/diskstats snapshots. A partition, a mapped volume
//! and its backing disk may account for the same I/O, so never sum devices.
use super::counter;
use std::collections::{BTreeMap, BTreeSet};

const MAX_DEVICES: usize = 512;
const MAX_LINE: usize = 512;

struct Reading<'a> {
    id: (u32, u32),
    name: &'a str,
    counters: [u64; 17],
    width: usize,
    line: usize,
}

fn reading(line: usize, text: &str) -> Option<Reading<'_>> {
    if text.len() > MAX_LINE || text.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
        return None;
    }
    let mut fields = text.split_ascii_whitespace();
    let major = u32::try_from(counter(fields.next()?)?).ok()?;
    let minor = u32::try_from(counter(fields.next()?)?).ok()?;
    let name = fields.next()?;
    if name.len() > 63
        || !name.as_bytes().first()?.is_ascii_alphanumeric()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    {
        return None;
    }
    // The original eleven counters can be followed by four discard and
    // two flush counters. https://docs.kernel.org/admin-guide/iostats.html
    let mut counters = [0; 17];
    let mut width = 0;
    for field in fields {
        *counters.get_mut(width)? = counter(field)?;
        width += 1;
    }
    matches!(width, 11 | 15 | 17).then_some(Reading {
        id: (major, minor),
        name,
        counters,
        width,
        line,
    })
}

pub(super) fn summarize(text: &str) -> Option<super::Observation> {
    // Both reads must have the same device set. Split at the midpoint
    // rather than guessing a boundary from a repeated device name.
    if !text.ends_with('\n') || text.len() > 2 * MAX_DEVICES * (MAX_LINE + 2) {
        return None;
    }
    let count = text.lines().count();
    if !count.is_multiple_of(2) || count > 2 * MAX_DEVICES {
        return None;
    }
    let mut rows = text.lines().enumerate().map(|(i, s)| reading(i + 1, s));
    let mut before = BTreeMap::new();
    let mut names = BTreeSet::new();
    for row in rows.by_ref().take(count / 2) {
        let row = row?;
        if !names.insert(row.name) || before.insert(row.id, row).is_some() {
            return None;
        }
    }
    let mut best = (0, 0);
    let mut summary = None;
    for row in rows {
        let row = row?;
        let prior = before.remove(&row.id)?;
        if prior.name != row.name || prior.width != row.width {
            return None;
        }
        let mut delta = row.counters;
        for (index, value) in delta.iter_mut().enumerate() {
            if index != 8 {
                // Field 9 is a gauge of outstanding I/Os and may fall.
                *value = value.checked_sub(prior.counters[index])?;
            }
        }
        let [reads, _, read_sectors, _, writes, _, written_sectors, ..] = delta;
        let rank = (
            read_sectors.checked_add(written_sectors)?,
            reads.checked_add(writes)?,
        );
        if rank > best {
            best = rank;
            let counts = format!(
                "Read sectors {read_sectors} · Written sectors {written_sectors} · Completed reads {reads} · Completed writes {writes}"
            );
            summary = Some(
                super::Observation::named(
                    None,
                    format!(
                        "Most sectors read + written · {} · {counts} · stdout lines {} and {}",
                        row.name, prior.line, row.line
                    ),
                    format!("Most sectors read + written · {counts}"),
                )
                .paired([[prior.line, row.line]]),
            );
        }
    }
    Some(summary.unwrap_or_else(|| {
        super::Observation::plain(
            None,
            "No change in completed reads, writes or sector counts on any listed device",
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "8 0 sda 10 2 40 4 20 6 80 8 3 10 11\n";

    #[test]
    fn matches_reordered_rows_and_ranks_devices_by_sectors_without_adding_layers() {
        let text = concat!(
            "259 0 nvme0n1 10 2 40 4 20 6 80 8 3 10 11 0 0 0 0 0 0\n",
            "259 1 nvme0n1p1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
            "253 0 dm-0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
            "259 1 nvme0n1p1 8 0 72 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
            "253 0 dm-0 10 0 72 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
            "259 0 nvme0n1 12 3 112 5 21 8 88 9 0 11 12 0 0 0 0 0 0\n",
        );
        let observation = summarize(text).unwrap();
        assert_eq!(observation.pairs, [[1, 6]]);
        assert_eq!(
            observation.value,
            "Most sectors read + written · nvme0n1 · Read sectors 72 · Written sectors 8 · Completed reads 2 · Completed writes 1 · stdout lines 1 and 6"
        );
    }

    #[test]
    fn unchanged_reads_and_writes_do_not_imply_an_idle_disk() {
        let before = BASE.replace('\n', " 0 0 0 0\r\n");
        let after = BASE.replace('\n', " 4 0 128 6\r\n");
        let observation = summarize(&format!("{before}{after}")).unwrap();
        assert!(observation.pairs.is_empty());
        let result = observation.value;
        assert!(result.starts_with("No change in completed reads"));
        assert!(!result.contains("sda"));
    }

    #[test]
    fn rejects_unknown_or_ambiguous_snapshots_and_counter_resets() {
        let other = BASE.replace("8 0 sda", "8 1 sda1");
        for text in [
            BASE.into(),
            BASE.repeat(4),
            format!("{BASE}{other}{BASE}{BASE}"),
            format!("{BASE}{other}"),
            format!("{BASE}{}", BASE.replace("sda", "sdb")),
            format!("{BASE}{}", BASE.replace("8 0", "8 1")),
            format!("{BASE}{}", BASE.replace("40", "39")),
            format!("{BASE}{}", BASE.replace(" 11", " invalid")),
            format!("{BASE}{}", BASE.replace('\n', " 0 0 0 0\n")),
            format!("{BASE}{}", BASE.trim_end()),
            BASE.repeat(2).replace("sda", "x\u{202e}y"),
            BASE.repeat(2).replace("11\n", "11 0\n"),
            BASE.repeat(2).replace("40", "18446744073709551616"),
            "8 0 sda 1 1 1 1\n".repeat(2),
            "8 0 sda 0 0 0 0 0 0 0 0 0 0 0\n8 0 sda 1 0 18446744073709551615 0 1 0 1 0 0 0 0\n"
                .into(),
        ] {
            assert!(summarize(&text).is_none(), "{text:?}");
        }
    }
}
