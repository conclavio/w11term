use super::{Target, triage};
use anyhow::{Context, Result, bail, ensure};
use std::{borrow::Cow, cmp::Reverse, collections::BTreeMap, fmt::Write, time::Duration};
use tokio::sync::oneshot;

const PROBE: &str = include_str!("../health-disk-probe.sh");
const DEADLINE: Duration = Duration::from_secs(9);
const MAX_BODY: usize = 512 * 1024;
const MAX_ROWS: usize = 1025;
const HEADER: &[u8] = b"w11term-health-disk-v1\0";
const INODE_HEADER: &[u8] = b"w11term-health-inodes-v1\0";
const FILE_HEADER: &[u8] = b"w11term-health-files-v1\0device=";
const COMPLETE: &[u8] = b"\0disk-end=complete\0";
const PARTIAL: &[u8] = b"\0disk-end=partial\0";
const TIMEOUT: &[u8] = b"\0disk-end=timeout\0";

/// An absolute, normalized Linux path. Preserve the original bytes even if it
/// can only be displayed with replacement characters on Windows.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RemotePath(Vec<u8>);

impl RemotePath {
    /// A literal mount point from a control client, not an escaped mountinfo field.
    pub fn from_utf8(path: &str) -> Result<Self> {
        ensure!(
            path.len() < 4096 && !path.chars().any(char::is_control),
            "Use a Linux mount path under 4096 bytes without control characters"
        );
        Self::new(path.as_bytes().to_vec())
    }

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

    pub fn as_bytes(&self) -> &[u8] {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskUnit {
    Space,
    Inodes,
}

impl DiskUnit {
    fn header(self) -> &'static [u8] {
        match self {
            Self::Space => HEADER,
            Self::Inodes => INODE_HEADER,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskBudget {
    Quick,
    Extended,
}

enum Scan {
    Directories(DiskUnit, DiskBudget),
    Files,
}

#[derive(Debug)]
pub struct Directory {
    pub path: RemotePath,
    /// Allocated bytes or inode count, as specified by Usage::unit.
    pub amount: u64,
}

#[derive(Debug)]
pub struct Usage {
    pub unit: DiskUnit,
    pub total: Option<u64>,
    pub directories: Vec<Directory>,
    pub partial: bool,
    pub timed_out: Option<DiskBudget>,
}

#[derive(Debug)]
pub struct FileEntry {
    pub path: RemotePath,
    pub allocated_bytes: u64,
    pub size: u64,
}

#[derive(Debug)]
pub struct FileUsage {
    pub files: Vec<FileEntry>,
    pub partial: bool,
}

impl Target {
    pub fn disk_usage_blocking(
        self,
        mount_id: u32,
        directory: RemotePath,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Usage> {
        self.disk_directories_blocking(None, mount_id, directory, DiskUnit::Space, cancel)
    }

    pub fn disk_usage_on_device_blocking(
        self,
        mount_id: u32,
        device: (u32, u32),
        directory: RemotePath,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Usage> {
        self.disk_directories_blocking(Some(device), mount_id, directory, DiskUnit::Space, cancel)
    }

    pub fn disk_directories_blocking(
        self,
        device: Option<(u32, u32)>,
        mount_id: u32,
        directory: RemotePath,
        unit: DiskUnit,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Usage> {
        self.disk_directories_with_budget_blocking(
            device,
            mount_id,
            directory,
            unit,
            DiskBudget::Quick,
            cancel,
        )
    }

    pub fn disk_directories_with_budget_blocking(
        self,
        device: Option<(u32, u32)>,
        mount_id: u32,
        directory: RemotePath,
        unit: DiskUnit,
        budget: DiskBudget,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Usage> {
        let output = self.scan(
            device,
            mount_id,
            &directory,
            Scan::Directories(unit, budget),
            cancel,
        )?;
        parse_directories(&output, &directory, unit, budget)
    }

    pub fn disk_files_blocking(
        self,
        device: Option<(u32, u32)>,
        mount_id: u32,
        directory: RemotePath,
        cancel: oneshot::Receiver<()>,
    ) -> Result<FileUsage> {
        let output = self.scan(device, mount_id, &directory, Scan::Files, cancel)?;
        parse_files(&output, &directory)
    }

    fn scan(
        self,
        device: Option<(u32, u32)>,
        mount_id: u32,
        directory: &RemotePath,
        scan: Scan,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<u8>> {
        ensure!(
            directory.as_bytes().len() < 4096,
            "The disk scan path is too long"
        );
        let mut escaped = String::with_capacity(directory.as_bytes().len() * 5);
        for byte in directory.as_bytes() {
            write!(escaped, "\\0{byte:03o}").expect("writing octal path to a string");
        }
        let mut args =
            device.map_or_else(String::new, |(major, minor)| format!(" {major}:{minor}"));
        let (suffix, header, deadline) = match scan {
            Scan::Directories(unit, budget) => {
                let suffix = match (unit, budget) {
                    (DiskUnit::Space, DiskBudget::Quick) => "",
                    (DiskUnit::Inodes, DiskBudget::Quick) => " inodes",
                    (DiskUnit::Space, DiskBudget::Extended) => " space extended",
                    (DiskUnit::Inodes, DiskBudget::Extended) => " inodes extended",
                };
                // Allow the same six seconds for mount checks and transport.
                let deadline = match budget {
                    DiskBudget::Quick => DEADLINE,
                    DiskBudget::Extended => Duration::from_secs(26),
                };
                (suffix, unit.header().len(), deadline)
            }
            // A file scan adds a decimal u64 device ID and its NUL terminator.
            Scan::Files => (" files", FILE_HEADER.len() + 21, DEADLINE),
        };
        if !suffix.is_empty() {
            if device.is_none() {
                args.push_str(" ''");
            }
            args.push_str(suffix);
        }
        let command = format!(
            "/bin/bash -c {} w11term-health-disk {mount_id} {}{args}",
            triage::quote(PROBE),
            triage::quote(&escaped)
        );
        self.read_blocking(
            "SSH disk scan",
            command,
            deadline,
            MAX_BODY + header + COMPLETE.len().max(PARTIAL.len()),
            cancel,
        )
    }
}

fn scan_records(output: &[u8], timeout_allowed: bool) -> Result<(&[u8], bool)> {
    let (body, cut_short) = if let Some(body) = output.strip_suffix(COMPLETE) {
        (body, false)
    } else if let Some(body) = output.strip_suffix(PARTIAL) {
        (body, true)
    } else if timeout_allowed && let Some(body) = output.strip_suffix(TIMEOUT) {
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
    Ok((records.strip_suffix(&[0]).unwrap_or(records), cut_short))
}

fn parse_files(output: &[u8], directory: &RemotePath) -> Result<FileUsage> {
    fn number(value: &[u8]) -> Result<u64> {
        ensure!(
            value.len() <= 20 && value.iter().all(u8::is_ascii_digit),
            "Invalid file measurement"
        );
        Ok(std::str::from_utf8(value)?.parse()?)
    }
    let output = output
        .strip_prefix(FILE_HEADER)
        .context("Missing file scan header")?;
    let end = output
        .iter()
        .position(|&byte| byte == 0)
        .context("Missing file scan device")?;
    let device = number(&output[..end])?;
    let (records, mut partial) = scan_records(&output[end + 1..], false)?;
    let mut entries = BTreeMap::new();
    for (index, row) in records
        .split(|&byte| byte == 0)
        .filter(|row| !row.is_empty())
        .enumerate()
    {
        ensure!(index < MAX_ROWS, "File scan exceeds its row limit");
        partial |= index + 1 == MAX_ROWS;
        let mut fields = row.splitn(4, |&byte| byte == b'\t');
        let [Some(source), Some(blocks), Some(size), Some(path)] =
            std::array::from_fn(|_| fields.next())
        else {
            bail!("Invalid file scan row");
        };
        let path = RemotePath::new(path.to_vec())?;
        ensure!(
            path.parent().as_ref() == Some(directory),
            "File scan row is outside the requested directory"
        );
        // find -xdev doesn't descend into foreign mounts, but a mounted
        // regular file can still appear in its output.
        if number(source)? != device {
            continue;
        }
        let allocated = number(blocks)?
            .checked_mul(512)
            .context("File allocation overflow")?;
        ensure!(
            entries.insert(path, (allocated, number(size)?)).is_none(),
            "Duplicate file in disk scan"
        );
    }
    let mut files: Vec<_> = entries
        .into_iter()
        .map(|(path, (allocated_bytes, size))| FileEntry {
            path,
            allocated_bytes,
            size,
        })
        .collect();
    files.sort_unstable_by(|a, b| {
        (Reverse(a.allocated_bytes), &a.path).cmp(&(Reverse(b.allocated_bytes), &b.path))
    });
    Ok(FileUsage { files, partial })
}

fn parse_directories(
    output: &[u8],
    directory: &RemotePath,
    unit: DiskUnit,
    budget: DiskBudget,
) -> Result<Usage> {
    let timed_out = output.ends_with(TIMEOUT).then_some(budget);
    let (records, cut_short) = scan_records(
        output
            .strip_prefix(unit.header())
            .context("Unexpected disk scan measurement")?,
        true,
    )?;
    ensure!(
        unit != DiskUnit::Inodes || timed_out.is_some() || !records.is_empty(),
        "No inode counts returned. Check directory access and support for du --inodes, or retry."
    );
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
        .map(|(path, amount)| Directory { path, amount })
        .collect();
    directories
        .sort_unstable_by(|a, b| (Reverse(a.amount), &a.path).cmp(&(Reverse(b.amount), &b.path)));
    Ok(Usage {
        unit,
        total,
        directories,
        partial,
        timed_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(output: &[u8], directory: &RemotePath, unit: DiskUnit) -> Result<Usage> {
        parse_directories(output, directory, unit, DiskBudget::Quick)
    }

    #[test]
    fn timeouts_retain_whole_rows_and_distinguish_empty_counts_from_missing_inode_support() {
        let root = RemotePath::mount(b"/").unwrap();
        for unit in [DiskUnit::Space, DiskUnit::Inodes] {
            let empty = parse(&[unit.header(), TIMEOUT].concat(), &root, unit).unwrap();
            assert!(empty.partial && empty.total.is_none() && empty.directories.is_empty());
            assert_eq!(empty.timed_out, Some(DiskBudget::Quick));
            let output = [unit.header(), b"5\t/done\x001\t/unfinished", TIMEOUT].concat();
            let usage = parse_directories(&output, &root, unit, DiskBudget::Extended).unwrap();
            assert_eq!(usage.timed_out, Some(DiskBudget::Extended));
            assert!(usage.partial && usage.total.is_none());
            assert_eq!(usage.directories.len(), 1);
            assert_eq!(usage.directories[0].path.name(), "done");
        }
        assert!(files(b"", TIMEOUT).is_err());
    }

    fn reply(body: &[u8], ending: &[u8]) -> Vec<u8> {
        [HEADER, body, ending].concat()
    }

    fn files(body: &[u8], ending: &[u8]) -> Result<FileUsage> {
        let output = [FILE_HEADER, b"91\0", body, ending].concat();
        parse_files(&output, &RemotePath::mount(b"/logs").unwrap())
    }

    #[test]
    fn files_rank_allocations_and_keep_apparent_size_and_raw_names() {
        let body = [
            b"91\t0\t1073741824\t/logs/sparse\0".as_slice(),
            b"91\t8\t6\t/logs/\xff\tnew\n\0",
            b"92\t5000\t128\t/logs/foreign\0",
            b"91\t8\t1\t/logs/a\0",
        ]
        .concat();
        let result = files(&body, COMPLETE).unwrap();
        assert!(!result.partial);
        assert_eq!(result.files.len(), 3);
        assert_eq!(result.files[0].path.name(), "a");
        assert_eq!(result.files[1].path.as_bytes(), b"/logs/\xff\tnew\n");
        assert_eq!(result.files[1].allocated_bytes, 4096);
        assert_eq!(result.files[2].size, 1 << 30);
        assert_eq!(result.files[2].allocated_bytes, 0);
        assert!(files(b"", COMPLETE).unwrap().files.is_empty());
    }

    #[test]
    fn file_scans_drop_partial_records_and_check_paths_counts_and_sizes() {
        let rows = b"91\t1\t4\t/logs/a\x0091\t0\t4\t/logs/part";
        let result = files(rows, PARTIAL).unwrap();
        assert!(result.partial);
        assert_eq!(result.files.len(), 1);
        assert!(files(rows, COMPLETE).is_err());
        for body in [
            b"91\t18446744073709551615\t4\t/logs/x\0".as_slice(),
            b"91\t0\t4\t/logs\0",
            b"91\t0\t4\t/logs/../a\0",
            b"91\t0\t4\t/logs/a/b\0",
            b"91\t0\t4\t/other/a\0",
            b"91\t0\t4\t/logs/a\x0091\t0\t4\t/logs/a\0",
        ] {
            assert!(files(body, COMPLETE).is_err());
        }
        let mut many = (0..MAX_ROWS)
            .map(|i| format!("91\t1\t4\t/logs/{i}\0"))
            .collect::<String>();
        assert!(files(many.as_bytes(), COMPLETE).unwrap().partial);
        many.push_str("91\t1\t4\t/logs/over\0");
        assert!(files(many.as_bytes(), PARTIAL).is_err());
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
        let disk = parse(&output, &root, DiskUnit::Space).unwrap();
        assert_eq!(disk.unit, DiskUnit::Space);
        assert_eq!(disk.total, Some(13));
        assert!(!disk.partial);
        assert_eq!(disk.directories[0].path.name(), "alpha");
        assert_eq!(
            disk.directories[1].path.as_bytes(),
            b"/media/a b/raw\xff\tname\n"
        );
        assert_eq!(disk.directories[1].path.parent(), Some(root));
        assert_eq!(disk.directories[2].amount, 2);
    }

    #[test]
    fn partial_results_discard_an_incomplete_path_and_refuse_outside_rows() {
        let directory = RemotePath::mount(b"/tmp/test").unwrap();
        let records = [b"1024\t/tmp/test/valid\0".as_slice(), b"2\t/tmp/test/half"].concat();
        let disk = parse(&reply(&records, PARTIAL), &directory, DiskUnit::Space).unwrap();
        assert!(disk.partial);
        assert!(disk.total.is_none());
        assert_eq!(disk.directories[0].path.name(), "valid");
        for outside in [
            b"1\t/tmp/test/../outside\0".as_slice(),
            b"1\t/tmp/outside\0",
            b"1\t/tmp/test/deep/child\0",
        ] {
            assert!(parse(&reply(outside, PARTIAL), &directory, DiskUnit::Space).is_err());
        }
        assert!(
            parse(
                &reply(b"1\t/tmp/test/incomplete", COMPLETE),
                &directory,
                DiskUnit::Space
            )
            .is_err()
        );
    }

    #[test]
    fn inode_scans_sort_counts_check_units_and_keep_only_complete_children() {
        let root = RemotePath::mount(b"/").unwrap();
        let body = b"2\t/tmp\x0012\t/var\x002\t/etc\x0017\t/\0";
        let payload = [INODE_HEADER, body, COMPLETE].concat();
        let disk = parse(&payload, &root, DiskUnit::Inodes).unwrap();
        assert_eq!(disk.unit, DiskUnit::Inodes);
        assert_eq!(disk.total, Some(17));
        assert!(!disk.partial);
        assert_eq!(disk.directories[0].amount, 12);
        assert_eq!(disk.directories[0].path.name(), "var");
        assert_eq!(disk.directories[1].path.name(), "etc");
        assert!(parse(&payload, &root, DiskUnit::Space).is_err());
        assert!(parse(&reply(body, COMPLETE), &root, DiskUnit::Inodes).is_err());

        let partial = |rows: &[u8]| {
            parse(
                &[INODE_HEADER, rows, PARTIAL].concat(),
                &root,
                DiskUnit::Inodes,
            )
        };
        let result = partial(b"5\t/done\x001\t/cut").unwrap();
        assert!(result.partial && result.total.is_none());
        assert_eq!(result.directories.len(), 1);
        assert_eq!(result.directories[0].path.name(), "done");
        assert!(
            partial(b"")
                .unwrap_err()
                .to_string()
                .contains("du --inodes")
        );
        assert!(partial(b"5\t/deep/child\0").is_err());
        assert!(partial(b"18446744073709551616\t/overflow\0").is_err());
    }
}
