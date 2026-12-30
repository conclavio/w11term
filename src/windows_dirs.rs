//! Directory enumeration and child opens anchored to a Windows directory handle.
use anyhow::{Result, bail};
use std::{
    fs::File,
    io,
    mem::{offset_of, size_of},
    os::windows::io::{AsRawHandle, FromRawHandle},
};
use windows::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_DIRECTORY_INFORMATION, FILE_MODE_INFORMATION, FILE_NAMES_INFORMATION,
            FILE_SYNCHRONOUS_IO_NONALERT, FileDirectoryInformation, FileModeInformation,
            FileNamesInformation, NtCreateFile, NtQueryDirectoryFile, NtQueryInformationFile,
        },
    },
    Win32::{
        Foundation::{
            HANDLE, NTSTATUS, OBJ_DONT_REPARSE, RtlNtStatusToDosError, STATUS_NAME_TOO_LONG,
            STATUS_NO_MORE_FILES, STATUS_NO_SUCH_FILE, STATUS_OBJECT_NAME_INVALID, STATUS_SUCCESS,
            UNICODE_STRING,
        },
        Storage::FileSystem::*,
        System::IO::IO_STATUS_BLOCK,
    },
    core::PWSTR,
};

const MAX_COMPONENT_UNITS: usize = 255;
const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;
const FILETIME_TICKS_PER_SECOND: u64 = 10_000_000;

pub(crate) fn filetime_unix_seconds(ticks: u64) -> Option<u32> {
    u32::try_from(ticks.checked_sub(FILETIME_UNIX_EPOCH)? / FILETIME_TICKS_PER_SECOND).ok()
}

fn encode_relative_name(name: &str) -> Result<(Vec<u16>, u16), NTSTATUS> {
    let wide: Vec<u16> = name.encode_utf16().take(MAX_COMPONENT_UNITS + 1).collect();
    if wide.len() > MAX_COMPONENT_UNITS {
        return Err(STATUS_NAME_TOO_LONG);
    }
    if matches!(name, "" | "." | "..") || name.contains(['/', '\\', ':', '\0']) {
        return Err(STATUS_OBJECT_NAME_INVALID);
    }
    let byte_length =
        u16::try_from(size_of_val(wide.as_slice())).map_err(|_| STATUS_NAME_TOO_LONG)?;
    Ok((wide, byte_length))
}

pub(crate) fn open_relative(
    parent: &File,
    name: &str,
    rights: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
    disposition: windows::Wdk::Storage::FileSystem::NTCREATEFILE_CREATE_DISPOSITION,
    options: windows::Wdk::Storage::FileSystem::NTCREATEFILE_CREATE_OPTIONS,
) -> Result<File, NTSTATUS> {
    let (mut wide, length) = encode_relative_name(name)?;
    let unicode = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: PWSTR(wide.as_mut_ptr()),
    };
    let object = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: HANDLE(parent.as_raw_handle()),
        ObjectName: &unicode,
        Attributes: OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut opened = HANDLE::default();
    let mut status = IO_STATUS_BLOCK::default();
    // The parent, name, IOSB and out handle remain live through NtCreateFile.
    let result = unsafe {
        NtCreateFile(
            &mut opened,
            rights | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            &object,
            &mut status,
            None,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            share,
            disposition,
            options,
            None,
            0,
        )
    };
    if result != STATUS_SUCCESS {
        return Err(result);
    }
    Ok(unsafe { File::from_raw_handle(opened.0) })
}

// FileModeInformation queries the open file object's mode synchronously. Check
// once before lending stack storage to native I/O. A Rust File can also wrap
// an overlapped handle, where NtQueryDirectoryFile can return STATUS_PENDING.
pub(crate) fn require_synchronous_io(file: &File) -> Result<()> {
    let mut ios = IO_STATUS_BLOCK::default();
    let mut mode = FILE_MODE_INFORMATION::default();
    let status = unsafe {
        NtQueryInformationFile(
            HANDLE(file.as_raw_handle()),
            &mut ios,
            (&raw mut mode).cast(),
            size_of::<FILE_MODE_INFORMATION>() as u32,
            FileModeInformation,
        )
    };
    if status != STATUS_SUCCESS {
        return Err(
            io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32).into(),
        );
    }
    if mode.Mode & FILE_SYNCHRONOUS_IO_NONALERT.0 == 0 {
        bail!("Expected a synchronous non-alertable Windows handle");
    }
    Ok(())
}

pub(crate) fn names(dir: &File, mut visit: impl FnMut(&[u16]) -> Result<()>) -> Result<()> {
    #[repr(C, align(8))]
    struct Record {
        next: u32,
        index: u32,
        length: u32,
        name: [u16; 256],
    }
    const {
        assert!(offset_of!(Record, name) == offset_of!(FILE_NAMES_INFORMATION, FileName));
    }
    require_synchronous_io(dir)?;
    let mut record = Record {
        next: 0,
        index: 0,
        length: 0,
        name: [0; 256],
    };
    let mut first = true;
    loop {
        let mut ios = IO_STATUS_BLOCK::default();
        let status = unsafe {
            NtQueryDirectoryFile(
                HANDLE(dir.as_raw_handle()),
                None,
                None,
                None,
                &mut ios,
                (&raw mut record).cast(),
                size_of::<Record>() as u32,
                FileNamesInformation,
                true,
                None,
                first,
            )
        };
        if status == STATUS_NO_MORE_FILES || (first && status == STATUS_NO_SUCH_FILE) {
            return Ok(());
        }
        if status != STATUS_SUCCESS {
            return Err(io::Error::from_raw_os_error(
                unsafe { RtlNtStatusToDosError(status) } as i32
            )
            .into());
        }
        first = false;
        let bytes = record.length as usize;
        if record.next != 0
            || !bytes.is_multiple_of(2)
            || bytes > size_of_val(&record.name)
            || ios.Information < offset_of!(Record, name) + bytes
        {
            bail!("invalid local directory record");
        }
        let name = &record.name[..bytes / 2];
        if !matches!(name, [46] | [46, 46]) {
            visit(name)?;
        }
    }
}

pub(crate) struct DirectoryEntry<'a> {
    pub name: &'a [u16],
    pub attributes: FILE_FLAGS_AND_ATTRIBUTES,
    pub size: Option<u64>,
    pub last_write_time: u64,
}

pub(crate) fn entries(
    dir: &File,
    mut visit: impl FnMut(DirectoryEntry<'_>) -> Result<()>,
) -> Result<()> {
    #[repr(C, align(8))]
    #[derive(Default)]
    struct RecordHeader {
        next: u32,
        index: u32,
        created: i64,
        accessed: i64,
        written: i64,
        changed: i64,
        end_of_file: i64,
        allocated: i64,
        attributes: u32,
        name_bytes: u32,
    }
    #[repr(C, align(8))]
    struct Record {
        header: RecordHeader,
        name: [u16; 256],
    }
    const {
        assert!(offset_of!(Record, name) == offset_of!(FILE_DIRECTORY_INFORMATION, FileName));
        assert!(
            offset_of!(RecordHeader, written)
                == offset_of!(FILE_DIRECTORY_INFORMATION, LastWriteTime)
        );
        assert!(
            offset_of!(RecordHeader, end_of_file)
                == offset_of!(FILE_DIRECTORY_INFORMATION, EndOfFile)
        );
        assert!(
            offset_of!(RecordHeader, attributes)
                == offset_of!(FILE_DIRECTORY_INFORMATION, FileAttributes)
        );
        assert!(
            offset_of!(RecordHeader, name_bytes)
                == offset_of!(FILE_DIRECTORY_INFORMATION, FileNameLength)
        );
    }
    require_synchronous_io(dir)?;
    let mut record = Record {
        header: RecordHeader::default(),
        name: [0; 256],
    };
    let mut first = true;
    loop {
        let mut ios = IO_STATUS_BLOCK::default();
        // Return one record at a time. The borrowed name is used before the buffer is reused.
        let status = unsafe {
            NtQueryDirectoryFile(
                HANDLE(dir.as_raw_handle()),
                None,
                None,
                None,
                &mut ios,
                (&raw mut record).cast(),
                size_of::<Record>() as u32,
                FileDirectoryInformation,
                true,
                None,
                first,
            )
        };
        if status == STATUS_NO_MORE_FILES || (first && status == STATUS_NO_SUCH_FILE) {
            return Ok(());
        }
        if status != STATUS_SUCCESS {
            return Err(io::Error::from_raw_os_error(
                unsafe { RtlNtStatusToDosError(status) } as i32
            )
            .into());
        }
        first = false;
        let bytes = record.header.name_bytes as usize;
        if record.header.next != 0
            || bytes == 0
            || !bytes.is_multiple_of(2)
            || bytes > size_of_val(&record.name)
            || ios.Information < offset_of!(Record, name) + bytes
        {
            bail!("invalid local directory record");
        }
        let name = &record.name[..bytes / 2];
        if !matches!(name, [46] | [46, 46]) {
            visit(DirectoryEntry {
                name,
                attributes: FILE_FLAGS_AND_ATTRIBUTES(record.header.attributes),
                size: u64::try_from(record.header.end_of_file).ok(),
                last_write_time: record.header.written.cast_unsigned(),
            })?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, os::windows::fs::OpenOptionsExt};
    use windows::Wdk::Storage::FileSystem::{FILE_NON_DIRECTORY_FILE, FILE_OPEN};

    #[test]
    fn enumeration_requires_synchronous_directory_handles() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        std::fs::write(fixture.path().join("sample"), b"entry")?;
        for overlapped in [false, true] {
            let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
            if overlapped {
                flags |= FILE_FLAG_OVERLAPPED;
            }
            let dir = File::options()
                .read(true)
                .custom_flags(flags.0)
                .open(fixture.path())?;
            let mut seen = Vec::new();
            let by_name = names(&dir, |name| {
                seen.push(String::from_utf16(name)?);
                Ok(())
            });
            let by_entry = entries(&dir, |entry| {
                seen.push(String::from_utf16(entry.name)?);
                Ok(())
            });
            if overlapped {
                for result in [by_name, by_entry] {
                    assert!(result.unwrap_err().to_string().contains("synchronous"));
                }
                assert!(seen.is_empty());
            } else {
                by_name?;
                by_entry?;
                assert_eq!(seen, ["sample", "sample"]);
            }
        }
        Ok(())
    }

    #[test]
    fn windows_timestamps_fit_the_sftp_v3_range() {
        assert_eq!(filetime_unix_seconds(0), None);
        assert_eq!(filetime_unix_seconds(FILETIME_UNIX_EPOCH - 1), None);
        assert_eq!(filetime_unix_seconds(FILETIME_UNIX_EPOCH + 1), Some(0));
        let limit = FILETIME_UNIX_EPOCH + u64::from(u32::MAX) * FILETIME_TICKS_PER_SECOND;
        assert_eq!(
            filetime_unix_seconds(limit + FILETIME_TICKS_PER_SECOND - 1),
            Some(u32::MAX)
        );
        assert_eq!(
            filetime_unix_seconds(limit + FILETIME_TICKS_PER_SECOND),
            None
        );
    }

    #[test]
    fn encodes_one_native_component_without_normalizing_its_name() {
        for name in [".config", "trailing.", "報告 #2", "folder "] {
            let (wide, length) = encode_relative_name(name).unwrap();
            assert_eq!(String::from_utf16(&wide).unwrap(), name);
            assert_eq!(usize::from(length), size_of_val(wide.as_slice()));
        }
        for name in ["", ".", "..", "/root", r"a\b", "x/y", "x:stream", "x\0y"] {
            assert_eq!(encode_relative_name(name), Err(STATUS_OBJECT_NAME_INVALID));
        }
    }

    #[test]
    fn limits_component_length_in_utf16_units_before_the_native_call() {
        for name in [
            "a".repeat(255),
            "界".repeat(255),
            format!("{}x", "🗃".repeat(127)),
        ] {
            let (wide, length) = encode_relative_name(&name).unwrap();
            assert_eq!(wide.len(), 255);
            assert_eq!(length, 510);
        }
        for name in ["a".repeat(256), "🗃".repeat(128), "a".repeat(32_768)] {
            assert_eq!(encode_relative_name(&name), Err(STATUS_NAME_TOO_LONG));
        }
    }

    #[test]
    fn opens_the_literal_child_under_a_windows_directory_handle() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let name = "報告 🗃.txt";
        std::fs::write(fixture.path().join(name), b"child fixture")?;
        let parent = crate::local_files::open_directory(
            fixture.path(),
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )?
        .expect("fixture directory exists");
        let mut child = open_relative(
            &parent,
            name,
            FILE_READ_DATA,
            FILE_SHARE_READ,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
        )
        .expect("open the fixture child");
        let mut bytes = Vec::new();
        child.read_to_end(&mut bytes)?;
        assert_eq!(bytes, b"child fixture");
        Ok(())
    }
}
