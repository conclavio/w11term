//! Bind final folder publication to the completed stage and its selected parent.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows::{
    Wdk::Storage::FileSystem::{
        FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
        FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    },
    Win32::{
        Foundation::{HANDLE, RtlNtStatusToDosError},
        Storage::FileSystem::*,
    },
};

const SHARE_IN_PLACE: FILE_SHARE_MODE = FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0);
const SHARE_ALL: FILE_SHARE_MODE = FILE_SHARE_MODE(SHARE_IN_PLACE.0 | FILE_SHARE_DELETE.0);

pub(super) struct Publication {
    parent: File,
    parent_path: PathBuf,
    parent_id: DirectoryIdentity,
    stage_name: String,
    stage_id: DirectoryIdentity,
    // Keep the original directory object alive even if its name is removed.
    _stage_reference: File,
}

impl Publication {
    /// The caller pins the selected canonical parent before creating the stage.
    pub(super) fn create(parent: File, stage: &Path) -> Result<Self> {
        ensure!(
            stage.is_absolute(),
            "The staged folder path must be absolute"
        );
        let parent_path = stage
            .parent()
            .context("The staged folder has no publication parent")?
            .to_owned();
        let stage_name = stage
            .file_name()
            .and_then(|name| name.to_str())
            .context("The staged folder has no Windows filename")?
            .to_owned();
        let parent_id = DirectoryIdentity::read(&parent)?;
        verify_parent(&parent_path, &parent_id)?;
        // Bind the identity returned by the exclusive create itself. A later
        // lookup by name could observe a different directory.
        let stage_reference = crate::windows_dirs::open_relative(
            &parent,
            &stage_name,
            FILE_READ_ATTRIBUTES,
            SHARE_ALL,
            FILE_CREATE,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        )
        .map_err(win32_error)?;
        let stage_id = DirectoryIdentity::read(&stage_reference)?;
        Ok(Self {
            parent,
            parent_path,
            parent_id,
            stage_name,
            stage_id,
            _stage_reference: stage_reference,
        })
    }

    pub(super) fn verify(&self) -> Result<()> {
        verify_parent(&self.parent_path, &self.parent_id)?;
        self.checked_stage(FILE_READ_ATTRIBUTES, SHARE_ALL)?;
        Ok(())
    }

    pub(super) fn pin_for_download(&self) -> Result<File> {
        let pin = self.checked_stage(FILE_TRAVERSE, SHARE_IN_PLACE)?;
        verify_parent(&self.parent_path, &self.parent_id)?;
        Ok(pin)
    }

    pub(super) fn remove(&self) -> Result<()> {
        let root =
            self.checked_stage(DELETE | FILE_LIST_DIRECTORY | FILE_TRAVERSE, SHARE_IN_PLACE)?;
        verify_parent(&self.parent_path, &self.parent_id)?;
        let mut remaining = super::MAX_ENTRIES;
        remove_directory(root, 0, &mut remaining)
    }

    pub(super) fn publish(&self, destination: &Path) -> Result<()> {
        let name = destination
            .file_name()
            .and_then(|name| name.to_str())
            .context("The folder destination has no Windows filename")?;
        super::validate_download_name(name)?;
        ensure!(
            destination.parent() == Some(self.parent_path.as_path())
                && super::WindowsName(name.encode_utf16().collect())
                    != super::WindowsName(self.stage_name.encode_utf16().collect()),
            "The folder destination must be a new name in the selected parent"
        );
        // DELETE authority belongs to the originally verified object during the
        // rename. With delete sharing denied, that object cannot be swapped.
        let stage = self.checked_stage(DELETE, SHARE_IN_PLACE)?;
        verify_parent(&self.parent_path, &self.parent_id)?;
        crate::local_files::rename_by_handle(&stage, &self.parent, name, false)
    }

    fn checked_stage(&self, access: FILE_ACCESS_RIGHTS, share: FILE_SHARE_MODE) -> Result<File> {
        let file = crate::windows_dirs::open_relative(
            &self.parent,
            &self.stage_name,
            access,
            share,
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        )
        .map_err(win32_error)
        .context("Opening the staged folder by its original name")?;
        ensure!(
            DirectoryIdentity::read(&file)? == self.stage_id,
            "The staged folder was moved or replaced"
        );
        Ok(file)
    }
}

fn verify_parent(path: &Path, expected: &DirectoryIdentity) -> Result<()> {
    let directory = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(SHARE_ALL.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)
        .context("Opening the selected folder download parent")?;
    ensure!(
        DirectoryIdentity::read(&directory)? == *expected,
        "The selected folder download parent was moved or replaced"
    );
    Ok(())
}

fn win32_error(status: windows::Win32::Foundation::NTSTATUS) -> io::Error {
    io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
}

fn remove_directory(directory: File, depth: usize, remaining: &mut usize) -> Result<()> {
    // A depth-limit failure can leave the just-created, empty child one
    // level past the download limit. Never recurse through a reparse point.
    ensure!(depth <= super::MAX_DEPTH + 1, "Staging tree is too deep");
    let mut entries = Vec::new();
    crate::windows_dirs::entries(&directory, |entry| {
        ensure!(*remaining > 0, "Too many entries in the staging tree");
        *remaining -= 1;
        ensure!(
            entry.attributes.0 & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE).0 == 0,
            "Unexpected reparse point or device in the staging tree"
        );
        let name = String::from_utf16(entry.name)?;
        super::validate_download_name(&name)?;
        entries.push((name, entry.attributes.contains(FILE_ATTRIBUTE_DIRECTORY)));
        Ok(())
    })?;
    for (name, is_dir) in entries {
        let (rights, kind) = if is_dir {
            (
                DELETE | FILE_LIST_DIRECTORY | FILE_TRAVERSE,
                FILE_DIRECTORY_FILE,
            )
        } else {
            (DELETE, FILE_NON_DIRECTORY_FILE)
        };
        let child = crate::windows_dirs::open_relative(
            &directory,
            &name,
            rights,
            SHARE_IN_PLACE,
            FILE_OPEN,
            kind | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        )
        .map_err(win32_error)?;
        let handle = HANDLE(child.as_raw_handle());
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(handle, &mut info)? };
        ensure!(
            unsafe { GetFileType(handle) } == FILE_TYPE_DISK
                && info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE).0
                    == 0
                && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) == is_dir,
            "Staged entry changed during cleanup"
        );
        if is_dir {
            remove_directory(child, depth + 1, remaining)?;
        } else {
            unlink(child)?;
        }
    }
    unlink(directory)
}

fn unlink(file: File) -> Result<()> {
    let handle = HANDLE(file.as_raw_handle());
    // A canceled Tokio write may still hold a delete-sharing handle. Unlink
    // the name immediately so its containing directory can also be removed.
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0,
        ),
    };
    if unsafe {
        SetFileInformationByHandle(
            handle,
            FileDispositionInfoEx,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    }
    .is_err()
    {
        // Some filesystems support only the original handle-based disposition.
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        unsafe {
            SetFileInformationByHandle(
                handle,
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )?
        }
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct DirectoryIdentity {
    id: FileId,
    created: u64,
}

#[derive(PartialEq, Eq)]
enum FileId {
    Full(u64, [u8; 16]),
    Legacy(u32, u64),
}

impl DirectoryIdentity {
    fn read(file: &File) -> Result<Self> {
        let handle = HANDLE(file.as_raw_handle());
        let mut basic = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(handle, &mut basic)? };
        let attrs = FILE_FLAGS_AND_ATTRIBUTES(basic.dwFileAttributes);
        ensure!(
            unsafe { GetFileType(handle) } == FILE_TYPE_DISK
                && attrs.contains(FILE_ATTRIBUTE_DIRECTORY)
                && attrs.0 & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE).0 == 0,
            "Expected an ordinary folder without a reparse point"
        );

        let mut full = FILE_ID_INFO::default();
        let result = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&raw mut full).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        };
        let id = if result.is_ok()
            && full.VolumeSerialNumber != 0
            && full.FileId.Identifier != [0; 16]
        {
            FileId::Full(full.VolumeSerialNumber, full.FileId.Identifier)
        } else {
            // Some volumes and redirectors expose only the older file index.
            let index = (u64::from(basic.nFileIndexHigh) << 32) | u64::from(basic.nFileIndexLow);
            ensure!(
                index != 0,
                "Windows did not provide a reliable folder identifier"
            );
            FileId::Legacy(basic.dwVolumeSerialNumber, index)
        };
        let created = (u64::from(basic.ftCreationTime.dwHighDateTime) << 32)
            | u64::from(basic.ftCreationTime.dwLowDateTime);
        Ok(Self { id, created })
    }
}
