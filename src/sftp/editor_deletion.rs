//! Handle-relative removal of individual registered editor files.
use crate::{local_files, windows_dirs};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{self, Read},
    os::windows::io::AsRawHandle,
    path::Path,
};
use windows::{
    Wdk::Storage::FileSystem::{
        FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
        FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_OPTIONS,
    },
    Win32::{
        Foundation::{HANDLE, NTSTATUS, RtlNtStatusToDosError},
        Storage::FileSystem::*,
    },
};

pub struct DeleteDirectory(File);

impl DeleteDirectory {
    pub fn open(path: &Path) -> Result<Self> {
        let file = local_files::open_directory(path, FILE_SHARE_READ | FILE_SHARE_WRITE)?
            .context("The local editor working-copy root is missing")?;
        Ok(Self(file))
    }

    pub fn child(&self, name: &str, deletable: bool) -> Result<Self> {
        let access = if deletable {
            FILE_LIST_DIRECTORY | FILE_TRAVERSE | DELETE
        } else {
            FILE_TRAVERSE
        };
        let file = open_child(
            &self.0,
            name,
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_DIRECTORY_FILE,
        )?
        .context("A registered working-copy directory is missing")?;
        let info = file_info(&file)?;
        ensure!(
            info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
            "Expected an ordinary working-copy directory"
        );
        Ok(Self(file))
    }

    pub fn file(&self, name: &str) -> Result<Option<DeleteFile>> {
        let Some(file) = open_child(
            &self.0,
            name,
            FILE_READ_DATA | DELETE,
            FILE_SHARE_MODE(0),
            FILE_NON_DIRECTORY_FILE,
        )?
        else {
            return Ok(None);
        };
        let file = DeleteFile(file);
        file.verify()?;
        Ok(Some(file))
    }

    pub fn expect_entries(&self, expected: &[&str]) -> Result<()> {
        let mut remaining = expected
            .iter()
            .map(|name| name.encode_utf16().collect::<Vec<_>>())
            .collect::<Vec<_>>();
        windows_dirs::names(&self.0, |name| {
            let index = remaining
                .iter()
                .position(|expected| expected == name)
                .context("The archived version contains unexpected files or directories")?;
            remaining.swap_remove(index);
            Ok(())
        })?;
        ensure!(
            remaining.is_empty(),
            "The archived version changed while checking its files"
        );
        Ok(())
    }
}

fn open_child(
    parent: &File,
    name: &str,
    rights: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
    kind: NTCREATEFILE_CREATE_OPTIONS,
) -> Result<Option<File>> {
    local_files::validate_component(name, false)?;
    match windows_dirs::open_relative(
        parent,
        name,
        rights,
        share,
        FILE_OPEN,
        FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT | kind,
    ) {
        Ok(file) => Ok(Some(file)),
        Err(status) => {
            let error = win32_error(status);
            if error.kind() == io::ErrorKind::NotFound {
                return Ok(None);
            }
            Err(error).context("Opening a pinned entry in the archived working copy")
        }
    }
}

fn win32_error(status: NTSTATUS) -> io::Error {
    io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
}

fn file_info(file: &File) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle, &mut info) }?;
    ensure!(
        unsafe { GetFileType(handle) } == FILE_TYPE_DISK
            && info.dwFileAttributes & (FILE_ATTRIBUTE_DEVICE | FILE_ATTRIBUTE_REPARSE_POINT).0
                == 0,
        "The archived working copy contains an unsupported file or directory"
    );
    Ok(info)
}

pub struct DeleteFile(File);

impl DeleteFile {
    fn verify(&self) -> Result<()> {
        let info = file_info(&self.0)?;
        ensure!(
            info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 && info.nNumberOfLinks == 1,
            "The archived working copy contains a non-regular or linked file"
        );
        ensure!(
            info.dwFileAttributes & FILE_ATTRIBUTE_READONLY.0 == 0,
            "The archived working copy contains a read-only file"
        );
        Ok(())
    }

    pub fn byte_len(&self) -> Result<u64> {
        Ok(self.0.metadata()?.len())
    }

    pub fn read_limited(&mut self, limit: usize) -> Result<Vec<u8>> {
        let len = self.byte_len()?;
        ensure!(
            len <= limit as u64,
            "A working-copy record exceeds the size limit"
        );
        let mut bytes = Vec::with_capacity(len as usize);
        (&mut self.0)
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == len,
            "A working-copy record changed while reading"
        );
        Ok(bytes)
    }
}

pub fn commit(files: Vec<DeleteFile>, directories: [DeleteDirectory; 2]) -> Result<()> {
    for file in &files {
        file.verify()?;
    }
    for (index, file) in files.iter().enumerate() {
        // Windows only removes the file on close. Leave every handle pinned
        // until all the deletions are accepted so a failed one can be rolled back.
        if let Err(error) = set_delete(&file.0, true) {
            let mut rollback_error = None;
            for earlier in files[..index].iter().rev() {
                if let Err(error) = set_delete(&earlier.0, false) {
                    rollback_error.get_or_insert(error);
                }
            }
            if let Some(rollback) = rollback_error {
                return Err(error).context(format!(
                    "The deletion could not be rolled back completely ({rollback})"
                ));
            }
            return Err(error).context("Deleting the archived working copy");
        }
    }
    for file in files {
        drop(file);
    }
    // Work directory first, draft second. The kernel refuses nonempty
    // directories, so no user-created file can be removed by this cleanup.
    for directory in directories {
        if let Err(error) = set_delete(&directory.0, true) {
            log::warn!("Could not remove a leftover archived working-copy directory: {error}");
        }
    }
    Ok(())
}

fn set_delete(file: &File, delete: bool) -> windows::core::Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: delete };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            size_of_val(&disposition) as u32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_a_deletion_mark_before_closing_the_pinned_handle() -> Result<()> {
        let temporary = tempfile::tempdir()?;
        let path = temporary.path().join("working.txt");
        std::fs::write(&path, b"saved copy")?;
        let directory = DeleteDirectory::open(temporary.path())?;
        let file = directory
            .file("working.txt")?
            .context("missing test copy")?;

        set_delete(&file.0, true)?;
        set_delete(&file.0, false)?;
        drop(file);

        assert_eq!(std::fs::read(path)?, b"saved copy");
        Ok(())
    }
}
