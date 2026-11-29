use super::{Target, triage};
use anyhow::{Context, Result, bail, ensure};
use std::{borrow::Cow, cmp::Reverse, collections::BTreeMap, fmt::Write, time::Duration};
use tokio::sync::oneshot;

const PROBE: &str = include_str!("../health-disk-probe.sh");
const DEADLINE: Duration = Duration::from_secs(9);
const MAX_BODY: usize = 512 * 1024;
const MAX_ROWS: usize = 1025;
const HEADER: &[u8] = b"w11term-health-disk-v1\0";
const COMPLETE: &[u8] = b"\0disk-end=complete\0";
const PARTIAL: &[u8] = b"\0disk-end=partial\0";

/// An absolute, normalized Linux path. Preserve the original bytes even if it
/// can only be displayed with replacement characters on Windows.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RemotePath(Vec<u8>);

impl RemotePath {
    fn new(bytes: Vec<u8>) -> Result<Self> {
        ensure!(
            bytes.starts_with(b"/") && !bytes.contains(&0),
            "Invalid Linux path"
        );
        ensure!(
            bytes == b"/"
                || bytes[1..]
                    .split(|&byte| byte == b'/')
                    .all(|part| !part.is_empty() && part != b"." && part != b".."),
            "Linux path is not normalized"
        );
        Ok(Self(bytes))
    }

    pub(super) fn mount(encoded: &[u8]) -> Result<Self> {
        let mut bytes = Vec::with_capacity(encoded.len());
        let mut source = encoded;
        while let Some((&first, rest)) = source.split_first() {
            let decoded = source.get(..4).and_then(|escape| match escape {
                b"\\040" => Some(b' '),
                b"\\011" => Some(b'\t'),
                b"\\012" => Some(b'\n'),
                b"\\134" => Some(b'\\'),
                _ => None,
            });
            if let Some(byte) = decoded {
                bytes.push(byte);
                source = &source[4..];
            } else {
                bytes.push(first);
                source = rest;
            }
        }
        Self::new(bytes)
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0 == b"/"
    }

    pub fn display(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(self.as_bytes())
    }

    pub fn name(&self) -> Cow<'_, str> {
        let start = self.0.iter().rposition(|&byte| byte == b'/').unwrap_or(0);
        String::from_utf8_lossy(if self.is_root() {
            b"/"
        } else {
            &self.0[start + 1..]
        })
    }

    pub fn parent(&self) -> Option<Self> {
        if self.is_root() {
            return None;
        }
        let index = self.0.iter().rposition(|&byte| byte == b'/')?;
        Some(Self(self.0[..index.max(1)].to_vec()))
    }
}

#[derive(Debug)]
pub struct Directory {
    pub path: RemotePath,
    pub allocated_bytes: u64,
}

#[derive(Debug)]
pub struct Usage {
    pub total: Option<u64>,
    pub directories: Vec<Directory>,
    pub partial: bool,
}

impl Target {
    pub fn disk_usage_blocking(
        self,
        mount_id: u32,
        directory: RemotePath,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Usage> {
        self.disk_usage(None, mount_id, directory, cancel)
    }

    pub fn disk_usage_on_device_blocking(
        self,
        mount_id: u32,
        device: (u32, u32),
        directory: RemotePath,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Usage> {
        self.disk_usage(Some(device), mount_id, directory, cancel)
    }

    fn disk_usage(
        self,
        device: Option<(u32, u32)>,
        mount_id: u32,
        directory: RemotePath,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Usage> {
        ensure!(
            directory.as_bytes().len() < 4096,
            "The disk scan path is too long"
        );
        let mut escaped = String::with_capacity(directory.as_bytes().len() * 5);
        for byte in directory.as_bytes() {
            write!(escaped, "\\0{byte:03o}").expect("writing octal path to a string");
        }
        let device = device.map_or_else(String::new, |(major, minor)| format!(" {major}:{minor}"));
        let command = format!(
            "/bin/bash -c {} w11term-health-disk {mount_id} {}{device}",
            triage::quote(PROBE),
            triage::quote(&escaped)
        );
        let output = self.read_blocking(
            "SSH disk scan",
            command,
            DEADLINE,
            MAX_BODY + HEADER.len() + COMPLETE.len().max(PARTIAL.len()),
            cancel,
        )?;
        parse(&output, &directory)
    }
}

fn parse(output: &[u8], directory: &RemotePath) -> Result<Usage> {
    let output = output
        .strip_prefix(HEADER)
        .context("Missing disk scan header")?;
    let (body, cut_short) = if let Some(body) = output.strip_suffix(COMPLETE) {
        (body, false)
    } else if let Some(body) = output.strip_suffix(PARTIAL) {
        (body, true)
    } else {
        bail!("Missing disk scan status");
    };
    ensure!(body.len() <= MAX_BODY, "Disk scan exceeds its byte limit");
    let cut_short = cut_short || body.len() == MAX_BODY;
    // The byte budget can end in the middle of a name. A truncated name is
    // never a valid target for a subsequent drill-down.
    let records = if body.ends_with(&[0]) || body.is_empty() {
        body
    } else {
        ensure!(cut_short, "An incomplete disk scan row");
        body.iter()
            .rposition(|&byte| byte == 0)
            .map_or(&[][..], |index| &body[..=index])
    };
    let records = records.strip_suffix(&[0]).unwrap_or(records);
    let mut total = None;
    let mut directories = BTreeMap::new();
    for (index, row) in records
        .split(|&byte| byte == 0)
        .filter(|row| !row.is_empty())
        .enumerate()
    {
        ensure!(index < MAX_ROWS, "Disk scan exceeds its row limit");
        let tab = row
            .iter()
            .position(|&byte| byte == b'\t')
            .context("Invalid disk scan row")?;
        let value = std::str::from_utf8(&row[..tab])?.parse()?;
        let path = RemotePath::new(row[tab + 1..].to_vec())?;
        if &path == directory {
            ensure!(total.replace(value).is_none(), "Duplicate disk scan total");
        } else {
            ensure!(
                path.parent().as_ref() == Some(directory),
                "Disk scan row is outside the requested directory"
            );
            ensure!(
                directories.insert(path, value).is_none(),
                "Duplicate directory in disk scan"
            );
        }
    }
    let partial = cut_short || (total.is_none() && directories.len() == MAX_ROWS);
    ensure!(total.is_some() || partial, "Missing disk scan total");
    let mut directories: Vec<_> = directories
        .into_iter()
        .map(|(path, allocated_bytes)| Directory {
            path,
            allocated_bytes,
        })
        .collect();
    directories.sort_unstable_by(|a, b| {
        (Reverse(a.allocated_bytes), &a.path).cmp(&(Reverse(b.allocated_bytes), &b.path))
    });
    Ok(Usage {
        total,
        directories,
        partial,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(body: &[u8], ending: &[u8]) -> Vec<u8> {
        [HEADER, body, ending].concat()
    }

    #[test]
    fn sorts_allocated_bytes_with_stable_names_and_preserves_linux_path_bytes() {
        let root = RemotePath::mount(b"/media/a\\040b").unwrap();
        let output = reply(
            &[
                b"2\t/media/a b/low\0".as_slice(),
                b"9\t/media/a b/raw\xff\tname\n\0",
                b"9\t/media/a b/alpha\0",
                b"13\t/media/a b\0",
            ]
            .concat(),
            COMPLETE,
        );
        let disk = parse(&output, &root).unwrap();
        assert_eq!(disk.total, Some(13));
        assert!(!disk.partial);
        assert_eq!(disk.directories[0].path.name(), "alpha");
        assert_eq!(
            disk.directories[1].path.as_bytes(),
            b"/media/a b/raw\xff\tname\n"
        );
        assert_eq!(disk.directories[1].path.parent(), Some(root));
        assert_eq!(disk.directories[2].allocated_bytes, 2);
    }

    #[test]
    fn partial_results_discard_an_incomplete_path_and_refuse_outside_rows() {
        let directory = RemotePath::mount(b"/tmp/test").unwrap();
        let records = [b"1024\t/tmp/test/valid\0".as_slice(), b"2\t/tmp/test/half"].concat();
        let disk = parse(&reply(&records, PARTIAL), &directory).unwrap();
        assert!(disk.partial);
        assert!(disk.total.is_none());
        assert_eq!(disk.directories[0].path.name(), "valid");
        for outside in [
            b"1\t/tmp/test/../outside\0".as_slice(),
            b"1\t/tmp/outside\0",
            b"1\t/tmp/test/deep/child\0",
        ] {
            assert!(parse(&reply(outside, PARTIAL), &directory).is_err());
        }
        assert!(parse(&reply(b"1\t/tmp/test/incomplete", COMPLETE), &directory).is_err());
    }
}
