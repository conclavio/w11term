use super::{JournalBootId, LogRange, QUERY_DEADLINE, ServiceUnit, Target};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::collections::BTreeSet;
use tokio::sync::oneshot;

const MAX_ENTRIES: usize = 2048;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const COREDUMP_ID: &str = "fc2e22bc6ee647b6b90729ab34a250b1";

pub struct JournalServices {
    pub units: Vec<ServiceUnit>,
    pub scanned: usize,
    pub capped: bool,
}

impl Target {
    pub fn journal_services_blocking(
        self,
        range: LogRange,
        boot: Option<JournalBootId>,
        cancel: oneshot::Receiver<()>,
    ) -> Result<JournalServices> {
        let mut command = format!(
            "LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --no-pager --quiet --reverse --output=json --output-fields=_SYSTEMD_UNIT,UNIT,OBJECT_SYSTEMD_UNIT,COREDUMP_UNIT,_PID,_UID,MESSAGE_ID --lines={} {}",
            MAX_ENTRIES + 1,
            range.journal_options(),
        );
        if let Some(boot) = boot {
            command.push_str(" --boot=");
            command.push_str(boot.as_str());
        }
        let bytes = self.read_blocking(
            "Read SSH journal services",
            command,
            QUERY_DEADLINE,
            MAX_BYTES,
            cancel,
        )?;
        parse(&bytes, MAX_ENTRIES)
    }
}

fn strings(field: Option<&Value>) -> impl Iterator<Item = &str> {
    field.and_then(Value::as_str).into_iter().chain(
        field
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    )
}

fn parse(bytes: &[u8], limit: usize) -> Result<JournalServices> {
    let mut names = BTreeSet::new();
    let mut records = std::str::from_utf8(bytes)
        .context("Invalid UTF-8 in SSH journal entries")?
        .lines()
        .filter(|line| !line.trim().is_empty());
    let mut scanned = 0;
    for line in records.by_ref().take(limit) {
        let entry: Value = serde_json::from_str(line).context("Invalid SSH journal JSON entry")?;
        ensure!(entry.is_object(), "Invalid SSH journal entry");
        scanned += 1;
        let field = |name| strings(entry.get(name));
        let from_pid_one = entry.get("_PID").and_then(Value::as_str) == Some("1");
        let from_root = entry.get("_UID").and_then(Value::as_str) == Some("0");
        let is_coredump = field("MESSAGE_ID").any(|id| id == COREDUMP_ID);
        let keys = [
            ("_SYSTEMD_UNIT", true),
            ("UNIT", from_pid_one),
            ("OBJECT_SYSTEMD_UNIT", from_root),
            ("COREDUMP_UNIT", from_root && is_coredump),
        ];
        for unit in keys
            .into_iter()
            .filter(|(_, include)| *include)
            .flat_map(|(key, _)| field(key))
            .filter_map(|name| ServiceUnit::parse(name).ok())
            .filter(ServiceUnit::has_journal)
        {
            names.insert(unit);
        }
    }
    Ok(JournalServices {
        units: names.into_iter().collect(),
        scanned,
        capped: records.next().is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_literal_services_from_bounded_journal_records() {
        let result = parse(
            br#"
{"_SYSTEMD_UNIT":["retired@west.service","retired@west.service","user.slice","fake.*.service","template@.service", [235,1]],"UNIT":"spoof.service","_PID":"25"}
{"_PID":"1","UNIT":"manager-only.service"}
{"_UID":"0","OBJECT_SYSTEMD_UNIT":"delegated.service","COREDUMP_UNIT":"wrong.service","MESSAGE_ID":"fake"}
{"_UID":"0","COREDUMP_UNIT":"crashed.service","MESSAGE_ID":"fc2e22bc6ee647b6b90729ab34a250b1"}
{"_UID":"1000","COREDUMP_UNIT":"user.service","OBJECT_SYSTEMD_UNIT":"other.service","MESSAGE_ID":"fc2e22bc6ee647b6b90729ab34a250b1"}
{"_SYSTEMD_UNIT":"outside-cap.service"}
"#,
            5,
        )
        .unwrap();
        assert_eq!(result.scanned, 5);
        assert!(result.capped);
        let names: Vec<_> = result.units.iter().map(ServiceUnit::name).collect();
        assert_eq!(
            names,
            [
                "crashed.service",
                "delegated.service",
                "manager-only.service",
                "retired@west.service"
            ]
        );
    }

    #[test]
    fn distinguishes_empty_journal_output_from_bad_records() {
        let empty = parse(b"", MAX_ENTRIES).unwrap();
        assert!(empty.units.is_empty());
        assert!(!empty.capped);
        assert!(parse(b"[]", MAX_ENTRIES).is_err());
        assert!(parse(b"{", MAX_ENTRIES).is_err());
    }
}
