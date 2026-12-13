//! Directory and file access for paths discovered while reading OpenSSH config.
use anyhow::Result;
use std::{fs::File, os::windows::io::AsRawHandle, path::Path};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetFileInformationByHandle,
    },
};

pub(super) fn open(path: &Path, directory: bool) -> Result<Option<File>> {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    if directory {
        crate::local_files::open_directory(path, share)
    } else {
        crate::local_files::open_read_only(path, share)
    }
}

pub(super) fn file_id(file: &File) -> Result<(u32, u64)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }?;
    Ok((
        info.dwVolumeSerialNumber,
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}
