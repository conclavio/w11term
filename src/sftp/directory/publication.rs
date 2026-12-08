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
        FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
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
    pub(super) fn bind(parent: File, stage: &Path) -> Result<Self> {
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
        let stage_reference = open_stage(&parent, &stage_name, FILE_READ_ATTRIBUTES, SHARE_ALL)?;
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
        crate::local_files::rename_by_handle(&stage, destination.as_os_str(), false)
    }

    fn checked_stage(&self, access: FILE_ACCESS_RIGHTS, share: FILE_SHARE_MODE) -> Result<File> {
        let file = open_stage(&self.parent, &self.stage_name, access, share)?;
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

fn open_stage(
    parent: &File,
    name: &str,
    rights: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
) -> Result<File> {
    crate::windows_dirs::open_relative(
        parent,
        name,
        rights,
        share,
        FILE_OPEN,
        FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )
    .map_err(|status| io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32))
    .context("Opening the staged folder by its original name")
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
