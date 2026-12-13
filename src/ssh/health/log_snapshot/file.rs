use super::{Header, MAX_BYTES};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FILE_FLAG_SEQUENTIAL_SCAN, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_DELETE,
        FILE_SHARE_READ, ReOpenFile, SYNCHRONIZE,
    },
};

pub fn open_snapshot_file(path: &Path) -> anyhow::Result<(File, Header)> {
    let file = open_read_only(path).context("Opening the SSH log snapshot")?;
    read_snapshot_header(file)
}

/// Open a snapshot named by a saved timeline using a pinned local file handle.
pub fn open_linked_snapshot_file(path: &Path) -> Result<(File, Header)> {
    read_snapshot_header(open_linked_file(path)?)
}

pub(super) fn open_linked_file(path: &Path) -> Result<File> {
    const GUIDANCE: &str =
        "The saved timeline file is unavailable as a local file. Locate and relink the snapshot.";
    crate::local_files::open_read_only(path, FILE_SHARE_READ | FILE_SHARE_DELETE)
        .context(GUIDANCE)?
        .context(GUIDANCE)
}

fn read_snapshot_header(file: File) -> Result<(File, Header)> {
    let metadata = file.metadata()?;
    anyhow::ensure!(metadata.is_file(), "Choose a regular SSH log snapshot file");
    anyhow::ensure!(
        metadata.len() <= MAX_BYTES,
        "The SSH log snapshot exceeds its byte limit"
    );
    let header = Header::read(&mut BufReader::new(&file))?;
    Ok((file, header))
}

/// Hash the complete open snapshot and visit only the bytes after its header.
pub fn scan_snapshot(
    file: &File,
    body_offset: u64,
    check: impl FnMut() -> Result<()>,
    visit: impl FnMut(&[u8]) -> Result<()>,
) -> Result<super::bookmarks::Digest> {
    scan_region(file, 0..file.metadata()?.len(), body_offset, check, visit)
}

/// Hash exactly one snapshot, including its header, without consuming adjacent members.
pub(super) fn scan_region(
    file: &File,
    region: std::ops::Range<u64>,
    body_offset: u64,
    mut check: impl FnMut() -> Result<()>,
    mut visit: impl FnMut(&[u8]) -> Result<()>,
) -> Result<super::bookmarks::Digest> {
    let length = region
        .end
        .checked_sub(region.start)
        .context("Invalid log snapshot bounds")?;
    ensure!(
        body_offset <= length,
        "The log header extends beyond the file"
    );
    let mut input = file.try_clone()?;
    input.seek(SeekFrom::Start(region.start))?;
    let mut reader = BufReader::with_capacity(64 * 1024, input.take(length));
    let mut header_left = body_offset;
    let mut digest = Sha256::new();
    loop {
        check()?;
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        digest.update(bytes);
        let header_bytes = header_left.min(bytes.len() as u64) as usize;
        header_left -= header_bytes as u64;
        let body = &bytes[header_bytes..];
        if !body.is_empty() {
            visit(body)?;
        }
        let consumed = bytes.len();
        reader.consume(consumed);
    }
    ensure!(
        reader.get_ref().limit() == 0,
        "The log became shorter while indexing"
    );
    Ok(digest.finalize().into())
}

pub(in crate::ssh::health) fn open_read_only(path: &Path) -> std::io::Result<File> {
    // Allow renames while preventing changes to the file being read.
    OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .open(path)
}

pub fn reopen_snapshot_source(file: &File) -> anyhow::Result<File> {
    // Readers of the captured object each need an independent cursor.
    let handle = unsafe {
        ReOpenFile(
            HANDLE(file.as_raw_handle()),
            (FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE).0,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            FILE_FLAG_SEQUENTIAL_SCAN,
        )
    }
    .context("Opening the original SSH log snapshot")?;
    // ReOpenFile transfers ownership of a new file handle.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}
