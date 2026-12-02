use super::{Header, MAX_BYTES};
use anyhow::Context;
use std::{
    fs::{File, OpenOptions},
    io::BufReader,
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
    let metadata = file.metadata()?;
    anyhow::ensure!(metadata.is_file(), "Choose a regular SSH log snapshot file");
    anyhow::ensure!(
        metadata.len() <= MAX_BYTES,
        "The SSH log snapshot exceeds its byte limit"
    );
    let header = Header::read(&mut BufReader::new(&file))?;
    Ok((file, header))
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
