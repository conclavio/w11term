use super::{Target, triage};
use anyhow::{Context, Result, ensure};
use std::{collections::HashSet, num::NonZeroU32, str, time::Duration};
use tokio::sync::oneshot;

const PROBE: &str = concat!(
    "# w11term-health-process-handles-v1\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-process-handles.sh"),
);
const MAX_HANDLES: usize = 256;
const MAX_TARGET: usize = 4096;
const MAX_RESPONSE: usize = MAX_HANDLES * (MAX_TARGET + 96) + 128;

pub struct ProcessHandles {
    pub entries: Vec<ProcessHandle>,
    pub limited: bool,
}

pub struct ProcessHandle {
    pub number: u32,
    pub target: Vec<u8>,
    pub offset: Option<i64>,
    pub flags: Option<u64>,
    pub mount_id: Option<u64>,
    pub inode: Option<u64>,
}

impl Target {
    pub fn process_handles_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ProcessHandles> {
        let response = self.read_blocking(
            "SSH process handles",
            format!(
                "/bin/sh -c {} w11term-health-process-handles {pid} {started} {MAX_HANDLES}",
                triage::quote(PROBE),
            ),
            Duration::from_secs(7),
            MAX_RESPONSE,
            cancel,
        )?;
        parse(&response)
    }
}

fn parse(output: &[u8]) -> Result<ProcessHandles> {
    let output = output
        .strip_suffix(&[0])
        .context("Incomplete process handle snapshot")?;
    let mut fields = output.split(|&byte| byte == 0);
    ensure!(
        fields.next() == Some(b"w11term-health-process-handles-v1"),
        "Invalid process handle header"
    );
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let limited = loop {
        let id = fields
            .next()
            .context("Missing process handle snapshot end")?;
        if id == b"end" {
            let limited = match fields.next() {
                Some(b"complete") => false,
                Some(b"limited") => true,
                _ => anyhow::bail!("Invalid process handle snapshot scope"),
            };
            ensure!(
                fields.next().is_none(),
                "Unexpected process handle data after snapshot"
            );
            break limited;
        }
        ensure!(entries.len() < MAX_HANDLES, "Too many process handles");
        let number = str::from_utf8(id)?
            .parse::<u32>()
            .context("Invalid file descriptor")?;
        ensure!(seen.insert(number), "Duplicate file descriptor");
        let target = fields.next().context("Missing file descriptor target")?;
        ensure!(
            target.len() <= MAX_TARGET,
            "File descriptor target exceeds 4 KiB"
        );
        let metadata = str::from_utf8(fields.next().context("Missing file descriptor metadata")?)?;
        let parts: Vec<_> = metadata.split(':').collect();
        let [offset, flags, mount_id, inode] = parts.as_slice() else {
            anyhow::bail!("Invalid file descriptor metadata");
        };
        entries.push(ProcessHandle {
            number,
            target: target.into(),
            offset: optional(offset, str::parse::<i64>)?,
            flags: optional(flags, |value| u64::from_str_radix(value, 8))?,
            mount_id: optional(mount_id, str::parse::<u64>)?,
            inode: optional(inode, str::parse::<u64>)?,
        });
    };
    entries.sort_unstable_by_key(|handle| handle.number);
    Ok(ProcessHandles { entries, limited })
}

fn optional<T>(
    value: &str,
    parse: impl FnOnce(&str) -> Result<T, std::num::ParseIntError>,
) -> Result<Option<T>> {
    (!value.is_empty())
        .then(|| parse(value).context("Invalid numeric file descriptor metadata"))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_literal_targets_and_optional_metadata() -> Result<()> {
        let snapshot = parse(b"w11term-health-process-handles-v1\x0012\x00socket:[90]\x000:02:7:90\x003\x00/tmp/file-\xff\n\x0012:0100000:20:22\x002\x00\x00:::\x00end\x00limited\x00")?;
        assert!(snapshot.limited);
        assert_eq!(
            snapshot
                .entries
                .iter()
                .map(|fd| fd.number)
                .collect::<Vec<_>>(),
            [2, 3, 12]
        );
        assert!(snapshot.entries[0].target.is_empty());
        assert_eq!(snapshot.entries[0].flags, None);
        assert_eq!(snapshot.entries[1].target, b"/tmp/file-\xff\n");
        assert_eq!(snapshot.entries[1].offset, Some(12));
        assert_eq!(snapshot.entries[1].flags, Some(0o100000));
        assert_eq!(snapshot.entries[1].mount_id, Some(20));
        assert_eq!(snapshot.entries[1].inode, Some(22));
        assert_eq!(snapshot.entries[2].target, b"socket:[90]");
        Ok(())
    }

    #[test]
    fn rejects_unfinished_duplicate_and_corrupt_rows() {
        for payload in [
            "2\0/path\0:::",
            "2\0/path\0:::\0",
            "2\0/path\0:::\x002\0/path\0:::\0end\0complete\0",
            "2\0/path\0:019::\0end\0complete\0",
            "end\0complete\0extra\0",
        ] {
            assert!(
                parse(format!("w11term-health-process-handles-v1\0{payload}").as_bytes()).is_err()
            );
        }
    }
}
