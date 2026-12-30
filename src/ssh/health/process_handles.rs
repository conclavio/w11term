use super::{Target, triage};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    num::{NonZeroU32, NonZeroU64},
    str,
    time::Duration,
};
use tokio::sync::oneshot;

mod compare;
mod history;
mod record;
mod reveal;
pub mod saved;
mod sockets;
pub use compare::{HandleChange, HandleRow};
pub use history::{DescriptorHistory, DescriptorObservation};
pub use reveal::HandleLocation;
pub use sockets::SocketDetails;

const PROBE: &str = concat!(
    "# w11term-health-process-handles-v5\n",
    include_str!("../health-process-identity.sh"),
    include_str!("../health-process-handles.sh"),
);
const MAX_HANDLES: usize = 256;
const MAX_DESCRIPTOR_SCAN: u32 = 65_536;
const MAX_TARGET: usize = 4096;
const MAX_RESPONSE: usize = MAX_HANDLES * (MAX_TARGET + 224) + 192;
const COUNT_MAX_RESPONSE: usize = 1024;
const DEADLINE: Duration = Duration::from_secs(7);

pub struct ProcessHandles {
    pub entries: Vec<ProcessHandle>,
    pub boot_id: Option<String>,
    pub usage: Option<DescriptorUsage>,
    pub limited: bool,
    pub sockets_limited: bool,
    pub capture_namespace: Option<NonZeroU64>,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
pub struct DescriptorUsage {
    pub count: u32,
    pub complete: bool,
    pub soft_limit: Option<OpenFileLimit>,
    pub hard_limit: Option<OpenFileLimit>,
}

pub struct DescriptorSample {
    pub boot_id: Option<String>,
    pub usage: DescriptorUsage,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum OpenFileLimit {
    Finite(u64),
    Unlimited,
}

impl DescriptorUsage {
    fn validate_count(self) -> Result<()> {
        let maximum = MAX_DESCRIPTOR_SCAN + u32::from(!self.complete);
        ensure!(self.count <= maximum, "Invalid open descriptor count");
        Ok(())
    }

    fn validate(self, entries: usize, limited: bool) -> Result<()> {
        self.validate_count()?;
        ensure!(
            self.count as usize >= entries,
            "Invalid open descriptor count"
        );
        ensure!(
            limited == (!self.complete || self.count as usize > entries),
            "Descriptor list and count coverage disagree"
        );
        Ok(())
    }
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
        self.read_process_handles(pid, started, MAX_HANDLES, MAX_RESPONSE, cancel)
    }

    pub fn process_descriptor_count_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        cancel: oneshot::Receiver<()>,
    ) -> Result<DescriptorSample> {
        let result = self.read_process_handles(pid, started, 0, COUNT_MAX_RESPONSE, cancel)?;
        Self::descriptor_sample(result)
    }

    /// A late watch sample cannot stand in for the next scheduled reading.
    /// Include time waiting for the shared Health channel in this slot.
    pub fn descriptor_watch_slot_blocking(
        self,
        pid: NonZeroU32,
        started: u64,
        deadline: std::time::Instant,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<Option<DescriptorSample>> {
        let command = handle_command(pid, started, 0);
        super::super::NETWORK.block_on(async {
            let read = self.read_on_connection(
                "SSH descriptor count",
                command,
                DEADLINE,
                COUNT_MAX_RESPONSE,
                false,
            );
            let response = tokio::select! {
                biased;
                _ = &mut cancel => anyhow::bail!("SSH descriptor watch was canceled"),
                result = super::record::sample_recording_slot(deadline.into(), read) => result?,
            };
            response
                .map(|bytes| Self::descriptor_sample(parse(&bytes)?))
                .transpose()
        })
    }

    fn descriptor_sample(result: ProcessHandles) -> Result<DescriptorSample> {
        ensure!(
            result.entries.is_empty(),
            "Unexpected process handle details in count response"
        );
        Ok(DescriptorSample {
            boot_id: result.boot_id,
            usage: result.usage.context("Missing open descriptor count")?,
        })
    }

    fn read_process_handles(
        self,
        pid: NonZeroU32,
        started: u64,
        detail_rows: usize,
        response_limit: usize,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ProcessHandles> {
        let response = self.read_blocking(
            "SSH process handles",
            handle_command(pid, started, detail_rows),
            DEADLINE,
            response_limit,
            cancel,
        )?;
        parse(&response)
    }
}

fn handle_command(pid: NonZeroU32, started: u64, detail_rows: usize) -> String {
    format!(
        "/bin/sh -c {} w11term-health-process-handles {pid} {started} {detail_rows} {MAX_DESCRIPTOR_SCAN}",
        triage::quote(PROBE),
    )
}

fn parse(output: &[u8]) -> Result<ProcessHandles> {
    let output = output
        .strip_suffix(&[0])
        .context("Incomplete process handle snapshot")?;
    let mut fields = output.split(|&byte| byte == 0);
    let header = fields.next();
    let boot_id = match header {
        Some(b"w11term-health-process-handles-v4" | b"w11term-health-process-handles-v5") => {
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
    let usage = if header == Some(b"w11term-health-process-handles-v5") {
        let count = str::from_utf8(fields.next().context("Missing open descriptor count")?)?
            .parse()
            .context("Invalid open descriptor count")?;
        let complete = match fields.next() {
            Some(b"complete") => true,
            Some(b"partial") => false,
            _ => anyhow::bail!("Invalid descriptor count coverage"),
        };
        Some(DescriptorUsage {
            count,
            complete,
            soft_limit: parse_limit(fields.next())?,
            hard_limit: parse_limit(fields.next())?,
        })
    } else {
        None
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
    if let Some(usage) = usage {
        usage.validate(entries.len(), limited)?;
    }
    entries.sort_unstable_by_key(|handle| handle.number);
    Ok(ProcessHandles {
        entries,
        boot_id,
        usage,
        limited,
        sockets_limited,
        capture_namespace,
    })
}

fn parse_limit(value: Option<&[u8]>) -> Result<Option<OpenFileLimit>> {
    Ok(match value.context("Missing open-file limit")? {
        b"" => None,
        b"unlimited" => Some(OpenFileLimit::Unlimited),
        value => Some(OpenFileLimit::Finite(
            str::from_utf8(value)?
                .parse()
                .context("Invalid open-file limit")?,
        )),
    })
}

fn validate_boot_id(value: &str) -> Result<()> {
    ensure!(
        crate::linux_boot::valid_boot_id(value),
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
        assert!(snapshot.usage.is_none());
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

    #[test]
    fn descriptor_usage_distinguishes_scan_coverage_from_detail_coverage() -> Result<()> {
        let reply = |count, coverage, details| {
            parse(format!("w11term-health-process-handles-v5\x00\x00{count}\x00{coverage}\x0064\x00unlimited\x003\x00/path\x00:::\x00end\x00{details}\x00none\x00\x00end\x00complete\x00").as_bytes())
        };
        let sample = reply(300, "complete", "limited")?;
        let usage = sample.usage.unwrap();
        assert_eq!(sample.entries.len(), 1);
        assert!(usage.complete);
        assert!(matches!(usage.soft_limit, Some(OpenFileLimit::Finite(64))));
        assert!(matches!(usage.hard_limit, Some(OpenFileLimit::Unlimited)));
        assert_eq!(usage.count, 300);

        let bounded = reply(MAX_DESCRIPTOR_SCAN + 1, "partial", "limited")?
            .usage
            .unwrap();
        assert!(!bounded.complete);
        assert_eq!(bounded.count, MAX_DESCRIPTOR_SCAN + 1);
        assert!(reply(MAX_DESCRIPTOR_SCAN + 1, "complete", "limited").is_err());
        assert!(reply(0, "partial", "limited").is_err());
        assert!(reply(1, "partial", "complete").is_err());
        assert!(reply(300, "complete", "complete").is_err());
        Ok(())
    }
}
