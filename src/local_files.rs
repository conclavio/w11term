use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    mem::{align_of, offset_of, size_of},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
};
use windows::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_RENAME_INFORMATION,
            FILE_SYNCHRONOUS_IO_NONALERT, FileRenameInformation, NtCreateFile,
            NtSetInformationFile,
        },
    },
    Win32::{
        Foundation::{
            HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, STATUS_SUCCESS,
            UNICODE_STRING,
        },
        Storage::FileSystem::*,
        System::IO::IO_STATUS_BLOCK,
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

/// Publish a staged directory on the same volume without replacing a destination.
pub(crate) fn publish_new_directory(
    source: &Path,
    destination: &Path,
) -> windows::core::Result<()> {
    unsafe {
        MoveFileExW(
            &HSTRING::from(source.as_os_str()),
            &HSTRING::from(destination.as_os_str()),
            MOVE_FILE_FLAGS(0),
        )
    }
}

/// Rename the open object (DELETE access) within a pinned destination directory.
/// Only the leaf is resolved, without converting the parent back to a path.
pub(crate) fn rename_by_handle(
    file: &File,
    parent: &File,
    name: &str,
    overwrite: bool,
) -> Result<()> {
    validate_component(name, false)?;
    crate::windows_dirs::require_synchronous_io(file)?;
    let wide: Vec<_> = name.encode_utf16().collect();
    let name_bytes = size_of_val(wide.as_slice());
    let bytes = offset_of!(FILE_RENAME_INFORMATION, FileName) + name_bytes;
    const { assert!(align_of::<u64>() >= align_of::<FILE_RENAME_INFORMATION>()) };
    // The validated name has at most 255 UTF-16 units. Align the native record
    // and keep both handles, the record and the IOSB live through the rename.
    let words = bytes
        .max(size_of::<FILE_RENAME_INFORMATION>())
        .div_ceil(size_of::<u64>());
    let mut buffer = vec![0u64; words];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    let mut ios = IO_STATUS_BLOCK::default();
    let status = unsafe {
        (*info).Anonymous.ReplaceIfExists = overwrite;
        (*info).RootDirectory = HANDLE(parent.as_raw_handle());
        (*info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            (&raw mut (*info).FileName).cast::<u16>(),
            wide.len(),
        );
        NtSetInformationFile(
            HANDLE(file.as_raw_handle()),
            &mut ios,
            info.cast(),
            size_of_val(buffer.as_slice()) as u32,
            FileRenameInformation,
        )
    };
    if status != STATUS_SUCCESS {
        return Err(
            io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32).into(),
        );
    }
    Ok(())
}

/// Open a regular file named by local data without following any reparse points.
pub(crate) fn open_read_only(path: &Path, share: FILE_SHARE_MODE) -> Result<Option<File>> {
    open(path, share, false)
}

/// Open a local directory whose entries can be enumerated from the checked handle.
pub(crate) fn open_directory(path: &Path, share: FILE_SHARE_MODE) -> Result<Option<File>> {
    open(path, share, true)
}

/// Check a file-supplied path's local drive syntax without touching the disk.
pub(crate) fn validate_drive_path(path: &Path, directory: bool) -> Result<()> {
    let (_, tail) = drive_relative(path)?;
    ensure!(directory || !tail.is_empty(), "Expected a local file path");
    Ok(())
}

fn open(path: &Path, share: FILE_SHARE_MODE, directory: bool) -> Result<Option<File>> {
    let (drive, mut tail) = drive_relative(path)?;
    ensure!(directory || !tail.is_empty(), "Expected a local file path");
    ensure!(
        matches!(unsafe { GetDriveTypeW(PCWSTR(drive.as_ptr())) }, 2 | 3),
        "The path requires a local fixed or removable drive"
    );

    let mut access = FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    if tail.is_empty() {
        access |= FILE_LIST_DIRECTORY;
    }
    let root = OpenOptions::new()
        .access_mode(access.0)
        .share_mode(if tail.is_empty() {
            share.0
        } else {
            (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0
        })
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(OsString::from_wide(&drive[..3]))?;
    check_type(&root, true)?;
    let raw = HANDLE(root.as_raw_handle());
    // Network redirectors cannot identify a local volume GUID. Check the
    // opened root instead of relying solely on its drive-letter mapping.
    let mut volume = [0u16; 64];
    let length = unsafe { GetFinalPathNameByHandleW(raw, &mut volume, VOLUME_NAME_GUID) } as usize;
    let volume = volume
        .get(..length)
        .and_then(|s| String::from_utf16(s).ok());
    let guid = volume
        .as_deref()
        .and_then(|v| v.strip_prefix(r"\\?\Volume{"))
        .and_then(|v| v.strip_suffix(r"}\"));
    ensure!(
        guid.is_some_and(|g| g.len() == 36 && g.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')),
        "The path requires a local volume root"
    );
    if tail.is_empty() {
        return Ok(Some(root));
    }

    let bytes = u16::try_from(tail.len() * 2).context("Local path is too long")?;
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: PWSTR(tail.as_mut_ptr()),
    };
    let attrs = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: raw,
        ObjectName: &name,
        Attributes: OBJ_DONT_REPARSE | OBJ_CASE_INSENSITIVE,
        ..Default::default()
    };
    let mut file = HANDLE::default();
    let mut ios = IO_STATUS_BLOCK::default();
    let status = unsafe {
        NtCreateFile(
            &mut file,
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            &attrs,
            &mut ios,
            None,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            share,
            FILE_OPEN,
            FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT,
            None,
            0,
        )
    };
    if status != STATUS_SUCCESS {
        let error = io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32);
        if error.kind() == io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(error.into());
    }
    let file = unsafe { File::from_raw_handle(file.0) };
    check_type(&file, directory)?;
    Ok(Some(file))
}

fn check_type(file: &File, directory: bool) -> Result<()> {
    let meta = file.metadata()?;
    ensure!(
        unsafe { GetFileType(HANDLE(file.as_raw_handle())) } == FILE_TYPE_DISK
            && meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE).0
                == 0,
        "Expected an ordinary local file or directory without reparse points"
    );
    ensure!(
        if directory {
            meta.is_dir()
        } else {
            meta.is_file()
        },
        "Unexpected local path type"
    );
    Ok(())
}

fn drive_relative(path: &Path) -> Result<([u16; 4], Vec<u16>)> {
    let text = path.to_str().context("Expected a Unicode local path")?;
    let verbatim = text.strip_prefix(r"\\?\");
    let dos = verbatim.unwrap_or(text);
    let [letter, b':', separator, ..] = dos.as_bytes() else {
        anyhow::bail!("Expected an absolute local drive path");
    };
    ensure!(
        letter.is_ascii_alphabetic()
            && (*separator == b'\\' || (verbatim.is_none() && *separator == b'/')),
        "Expected an absolute local drive path"
    );
    let names = &dos[3..];
    ensure!(
        verbatim.is_none() || !names.contains('/'),
        "Expected Windows separators in the extended local drive path"
    );
    let mut tail = Vec::new();
    for name in names.split(['\\', '/']).filter(|name| !name.is_empty()) {
        validate_component(name, false)?;
        if !tail.is_empty() {
            tail.push(u16::from(b'\\'));
        }
        tail.extend(name.encode_utf16());
        ensure!(
            tail.len() <= (u16::MAX as usize) / 2,
            "Local path is too long"
        );
    }
    Ok((
        [u16::from(*letter), u16::from(b':'), u16::from(b'\\'), 0],
        tail,
    ))
}

pub(crate) fn validate_component(name: &str, allow_glob: bool) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.ends_with(['.', ' '])
            && name.encode_utf16().count() <= 255
            && !name
                .chars()
                .any(|c| c.is_control() || r#"<>:"|\/"#.contains(c))
            && (allow_glob || !name.contains(['*', '?'])),
        "unsupported path component (globs are supported only in filenames)"
    );
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|digit| {
            matches!(
                digit,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    ensure!(!reserved, "device names are unsupported");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn local_file_opens_both_dos_forms_and_preserves_share_mode() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("snapshot.txt");
        std::fs::write(&path, "local snapshot")?;
        let canonical = path.canonicalize()?;
        let share = FILE_SHARE_READ | FILE_SHARE_DELETE;
        for path in [&path, &canonical] {
            let mut file = open_read_only(path, share)?.context("Missing fixture file")?;
            let mut text = String::new();
            file.read_to_string(&mut text)?;
            assert_eq!(text, "local snapshot");
            assert!(OpenOptions::new().write(true).open(path).is_err());
        }
        Ok(())
    }

    #[test]
    fn local_path_opens_only_the_expected_type() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = directory.path();
        let share = FILE_SHARE_READ | FILE_SHARE_DELETE;
        assert!(open_directory(paths, share)?.is_some());
        assert!(open_read_only(paths, share).is_err());
        assert!(open_read_only(&paths.join("missing.txt"), share)?.is_none());
        assert!(drive_relative(Path::new("relative.txt")).is_err());
        Ok(())
    }
}
