use super::Target;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDateTime, Utc};
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::oneshot;

const COMMAND: &str = "LC_ALL=C TZ=UTC0 SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --list-boots --no-pager --quiet --full --lines=64";
const MAX_BYTES: usize = 128 * 1024;
const MAX_BOOTS: usize = 64;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct JournalBootId(String);

impl JournalBootId {
    pub fn from_kernel_id(value: &str) -> Option<Self> {
        crate::linux_boot::valid_boot_id(value).then(|| Self(value.replace('-', "")))
    }

    pub(super) fn parse(value: &str) -> Result<Self> {
        ensure!(
            value.len() == 32
                && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                && value.bytes().any(|byte| byte != b'0'),
            "Invalid journal boot ID"
        );
        Ok(Self(value.to_ascii_lowercase()))
    }

    pub(super) fn parse_input(value: &str) -> Result<Self> {
        if value.len() == 36
            && let Some(id) = Self::from_kernel_id(&value.to_ascii_lowercase())
        {
            return Ok(id);
        }
        Self::parse(value)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug)]
pub struct JournalBoot {
    pub id: JournalBootId,
    pub index: i32,
    pub first: DateTime<Utc>,
    pub last: DateTime<Utc>,
}

impl Target {
    pub fn journal_boots_blocking(self, cancel: oneshot::Receiver<()>) -> Result<Vec<JournalBoot>> {
        let bytes = self.read_blocking(
            "SSH system journal boot list",
            COMMAND.to_owned(),
            Duration::from_secs(7),
            MAX_BYTES,
            cancel,
        )?;
        parse(std::str::from_utf8(&bytes).context("Invalid UTF-8 in system journal boot list")?)
    }
}

fn parse(text: &str) -> Result<Vec<JournalBoot>> {
    let mut indices = BTreeSet::new();
    let mut boots = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        // Older journalctl versions print an em dash directly between the timestamps.
        let mut columns = line
            .split(|character: char| character.is_ascii_whitespace() || character == '—')
            .filter(|column| !column.is_empty());
        let index: i32 = columns
            .next()
            .context("Missing system journal boot index")?
            .parse()
            .context("Invalid system journal boot index")?;
        let id = JournalBootId::parse(columns.next().context("Missing system journal boot ID")?)?;
        let first = timestamp(&mut columns)?;
        let last = timestamp(&mut columns)?;
        ensure!(
            index <= 0 && columns.next().is_none(),
            "Invalid system journal boot row"
        );
        ensure!(indices.insert(index), "Duplicate system journal boot index");
        boots.push(JournalBoot {
            id,
            index,
            first,
            last,
        });
    }
    let mut ids = BTreeSet::new();
    ensure!(
        boots.iter().all(|boot| ids.insert(&boot.id)),
        "Duplicate system journal boot ID"
    );
    boots.sort_unstable_by_key(|boot| std::cmp::Reverse(boot.index));
    boots.truncate(MAX_BOOTS);
    Ok(boots)
}

fn timestamp<'a>(columns: &mut impl Iterator<Item = &'a str>) -> Result<DateTime<Utc>> {
    let weekday = columns.next().context("Missing system journal boot date")?;
    let date = columns.next().context("Missing system journal boot date")?;
    let time = columns.next().context("Missing system journal boot time")?;
    ensure!(
        columns.next() == Some("UTC"),
        "Invalid system journal boot time zone"
    );
    NaiveDateTime::parse_from_str(&format!("{weekday} {date} {time}"), "%a %Y-%m-%d %H:%M:%S")
        .map(|time| time.and_utc())
        .context("Invalid system journal boot timestamp")
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLDER: &str = " -1 123456789abcdef0123456789abcdef0 Tue 2026-06-30 00:05:00 UTC—Tue 2026-06-30 00:10:00 UTC";
    const NEWER: &str = "  0 abcdef0123456789abcdef0123456789 Wed 2026-07-01 00:05:00 UTC Wed 2026-07-01 00:10:00 UTC";

    #[test]
    fn reads_tabular_and_older_dash_separated_boots_newest_first() {
        let boots = parse(&format!("{OLDER}\n{NEWER}\n")).unwrap();
        assert_eq!(boots.len(), 2);
        assert_eq!(boots[0].index, 0);
        assert_eq!(boots[0].id.as_str(), "abcdef0123456789abcdef0123456789");
        assert_eq!(boots[1].index, -1);
        assert_eq!(boots[1].first.to_rfc3339(), "2026-06-30T00:05:00+00:00");
        assert_eq!((boots[1].last - boots[1].first).num_minutes(), 5);
        assert!(parse("").unwrap().is_empty());
    }

    #[test]
    fn rejects_ambiguous_rows_and_caps_the_picker_to_recent_boots() {
        assert!(parse(&format!("{OLDER}\n{OLDER}\n")).is_err());
        assert!(parse(&OLDER.replace("UTC", "PDT")).is_err());
        assert!(parse(&format!("{OLDER} extra")).is_err());
        assert!(JournalBootId::parse(&"0".repeat(32)).is_err());
        assert!(JournalBootId::parse("$(uname)").is_err());
        let text = (0..80)
            .map(|number| {
                format!(
                    "-{number} {:032x} Wed 2026-07-01 00:05:00 UTC Wed 2026-07-01 00:10:00 UTC\n",
                    number + 1,
                )
            })
            .collect::<String>();
        let boots = parse(&text).unwrap();
        assert_eq!(boots.len(), MAX_BOOTS);
        assert_eq!(boots.last().unwrap().index, -63);
    }
}
