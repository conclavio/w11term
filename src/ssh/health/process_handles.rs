use super::{Target, triage};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    num::{NonZeroU32, NonZeroU64},
    str,
    time::Duration,
};
use tokio::sync::oneshot;

mod compare;
mod reveal;
pub mod saved;
mod sockets;
pub use compare::{HandleChange, HandleRow};
pub use reveal::HandleLocation;
pub use sockets::SocketDetails;

const PROBE: &str = concat!(
    "# w11term-health-process-handles-v4\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-process-handles.sh"),
);
const MAX_HANDLES: usize = 256;
const MAX_TARGET: usize = 4096;
const MAX_RESPONSE: usize = MAX_HANDLES * (MAX_TARGET + 224) + 192;

pub struct ProcessHandles {
    pub entries: Vec<ProcessHandle>,
    pub boot_id: Option<String>,
    pub limited: bool,
    pub sockets_limited: bool,
    pub capture_namespace: Option<NonZeroU64>,
}

impl ProcessHandles {
    pub fn different_boot(&self, other: &Self) -> bool {
        self.boot_id
            .as_deref()
            .zip(other.boot_id.as_deref())
            .is_some_and(|(left, right)| left != right)
    }
}

pub struct ProcessHandle {
    pub number: u32,
    pub target: Vec<u8>,
    pub offset: Option<i64>,
    pub flags: Option<u64>,
    pub mount_id: Option<u64>,
    pub inode: Option<u64>,
    pub socket: Option<SocketDetails>,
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
    let boot_id = match fields.next() {
        Some(b"w11term-health-process-handles-v4") => {
            let value = fields.next().context("Missing boot identity field")?;
            if value.is_empty() {
                None
            } else {
                let value = str::from_utf8(value).context("Invalid Linux boot ID")?;
                validate_boot_id(value)?;
                Some(value.to_owned())
            }
        }
        Some(b"w11term-health-process-handles-v3") => None,
        _ => anyhow::bail!("Invalid process handle header"),
    };
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let limited = loop {
        let id = fields
            .next()
            .context("Missing process handle snapshot end")?;
        if id == b"end" {
            break scope(fields.next())?;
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
            socket: None,
        });
    };
    let (sockets_limited, capture_namespace) = sockets::attach(fields, &mut entries)?;
    entries.sort_unstable_by_key(|handle| handle.number);
    Ok(ProcessHandles {
        entries,
        boot_id,
        limited,
        sockets_limited,
        capture_namespace,
    })
}

fn validate_boot_id(value: &str) -> Result<()> {
    ensure!(
        crate::linux_boot::valid_kernel_id(value)
            && value.bytes().any(|byte| byte != b'0' && byte != b'-'),
        "Invalid Linux boot ID"
    );
    Ok(())
}

fn scope(field: Option<&[u8]>) -> Result<bool> {
    match field {
        Some(b"complete") => Ok(false),
        Some(b"limited") => Ok(true),
        _ => anyhow::bail!("Invalid process handle snapshot scope"),
    }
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
        let payload = [
            b"w11term-health-process-handles-v3\x0012\x00socket:[90]\x000:02:7:90".as_slice(),
            b"\x003\x00/tmp/file-\xff\n\x0012:0100000:20:22\x002\x00\x00:::",
            b"\x00end\x00limited\x00little\x0042\x00tcp|90|0100007F:0016|00000000:0000|0A\x00end\x00limited\x00",
        ].concat();
        let snapshot = parse(&payload)?;
        assert!(snapshot.boot_id.is_none());
        assert!(snapshot.limited);
        assert!(snapshot.sockets_limited);
        assert_eq!(snapshot.capture_namespace.unwrap().get(), 42);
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
        assert_eq!(
            snapshot.entries[2].socket.unwrap().local.to_string(),
            "127.0.0.1:22"
        );
        assert_eq!(snapshot.entries[2].socket.unwrap().state, Some("Listening"));
        Ok(())
    }

    #[test]
    fn reads_the_optional_boot_id_and_rejects_a_malformed_one() -> Result<()> {
        let capture = |boot| {
            let response = format!(
                "w11term-health-process-handles-v4\0{boot}\0end\0complete\0none\0\0end\0complete\0"
            );
            parse(response.as_bytes())
        };
        let boot = "90a364b8-a5d7-405f-8d04-920a94650d99";
        assert_eq!(capture(boot)?.boot_id.as_deref(), Some(boot));
        assert!(capture("")?.boot_id.is_none());
        assert!(capture("invalid").is_err());
        assert!(capture("00000000-0000-0000-0000-000000000000").is_err());
        Ok(())
    }

    #[test]
    fn rejects_unfinished_duplicate_and_corrupt_rows() {
        for payload in [
            "2\0/path\0:::",
            "2\0/path\0:::\0",
            "2\0/path\0:::\x002\0/path\0:::\0end\0complete\0none\0end\0complete\0",
            "2\0/path\0:019::\0end\0complete\0none\0end\0complete\0",
            "end\0complete\0extra\0",
            "end\0complete\0little\0\0tcp|9|0100007F:0016|00000000:0000|0A\0end\0complete\0",
            "2\0socket:[9]\0:::10\0end\0complete\0little\0\0tcp|9|0100007F:0016|00000000:0000|0A\0end\0complete\0",
        ] {
            assert!(
                parse(format!("w11term-health-process-handles-v3\0{payload}").as_bytes()).is_err()
            );
        }
    }
}
