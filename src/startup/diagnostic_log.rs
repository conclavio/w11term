use std::{
    fs::OpenOptions,
    io::{self, ErrorKind, Seek, SeekFrom, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    time::SystemTime,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        FILE_TYPE_DISK, GetFileInformationByHandle, GetFileType,
    },
};

const MAX_LOG_BYTES: u64 = 256 * 1024;
const MAX_RECORD_BYTES: usize = 32 * 1024;

pub(super) fn write(path: &Path, text: &str) -> io::Result<()> {
    // Deny overlapping writers and deletion while checking, rotating, and
    // appending. A conflicting open fails instead of waiting on an app lock.
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle, &mut info) }.map_err(io::Error::from)?;
    let excluded = FILE_ATTRIBUTE_DEVICE | FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT;
    if unsafe { GetFileType(handle) } != FILE_TYPE_DISK
        || info.dwFileAttributes & excluded.0 != 0
        || info.nNumberOfLinks != 1
    {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "diagnostic log requires an ordinary single-link file",
        ));
    }

    let timestamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut record = format!("[{timestamp}] ");
    let separator = "\n\n";
    let text_limit = MAX_RECORD_BYTES - record.len() - separator.len();
    if text.len() > text_limit {
        let marker = '…';
        let end = text.floor_char_boundary(text_limit - marker.len_utf8());
        record.push_str(&text[..end]);
        record.push(marker);
    } else {
        record.push_str(text);
    }
    record.push_str(separator);

    if file.metadata()?.len() > MAX_LOG_BYTES - record.len() as u64 {
        file.set_len(0)?;
    }
    file.seek(SeekFrom::End(0))?;
    file.write_all(record.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;

    #[test]
    fn appends_timestamped_records_and_rotates_before_crossing_the_file_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("startup.log");
        write(&path, "first").unwrap();
        write(&path, "second").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let records: Vec<_> = text.trim_end().split("\n\n").collect();
        assert_eq!(records.len(), 2);
        for (record, expected) in records.into_iter().zip(["first", "second"]) {
            let (timestamp, message) = record.split_once("] ").unwrap();
            assert!(timestamp.strip_prefix('[').unwrap().parse::<u64>().is_ok());
            assert_eq!(message, expected);
        }
        assert!(text.ends_with("\n\n"));

        fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize - 1]).unwrap();
        write(&path, "after rotation").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.len() < MAX_LOG_BYTES as usize);
        assert!(text.starts_with('[') && text.ends_with("after rotation\n\n"));
    }

    #[test]
    fn caps_large_utf8_records_without_splitting_characters() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("panic.log");
        let text = "🦀".repeat(MAX_RECORD_BYTES);
        write(&path, &text).unwrap();
        let record = fs::read_to_string(&path).unwrap();
        let (_, message) = record.split_once("] ").unwrap();
        let captured = message.strip_suffix("…\n\n").unwrap();
        assert!(record.len() <= MAX_RECORD_BYTES);
        assert!(!captured.is_empty() && text.starts_with(captured));
    }

    #[test]
    fn rejects_a_hardlinked_log_without_overwriting_the_original() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("existing.txt");
        let path = directory.path().join("panic.log");
        let initial = vec![b'x'; MAX_LOG_BYTES as usize];
        fs::write(&original, &initial).unwrap();
        fs::hard_link(&original, &path).unwrap();
        assert_eq!(
            write(&path, "panic").unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(fs::read(&original).unwrap(), initial);
    }

    #[test]
    fn leaves_the_existing_log_intact_when_another_writer_holds_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("panic.log");
        let initial = vec![b'x'; MAX_LOG_BYTES as usize];
        fs::write(&path, &initial).unwrap();
        let held = OpenOptions::new()
            .write(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .unwrap();
        assert_eq!(
            write(&path, "panic").unwrap_err().raw_os_error(),
            Some(ERROR_SHARING_VIOLATION.0 as i32),
        );
        drop(held);
        assert_eq!(fs::read(&path).unwrap(), initial);
    }
}
