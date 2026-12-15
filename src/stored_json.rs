use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    time::Duration,
};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

pub(crate) fn update<T: Serialize>(
    path: &Path,
    label: &str,
    edit: impl FnOnce() -> Result<T>,
) -> Result<T> {
    locked(path, label, |directory| {
        let value = edit()?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut file, &value)?;
        file.write_all(b"\n")?;
        file.as_file().sync_all()?;
        persist_with_retry(file, path, label, || Ok(()), std::thread::sleep)?;
        Ok(value)
    })
}

/// A short-lived Windows reader can block replacement without taking our
/// writer lock. The caller keeps the lock while we retry the same prepared
/// file and validate the destination before each replacement attempt.
pub fn persist_with_retry(
    mut file: tempfile::NamedTempFile,
    path: &Path,
    label: &str,
    mut validate: impl FnMut() -> Result<()>,
    mut wait: impl FnMut(Duration),
) -> Result<()> {
    let mut delays_ms = [10, 25, 50].into_iter();
    loop {
        validate()?;
        match file.persist(path) {
            Ok(_) => return Ok(()),
            Err(error) => {
                let retryable = error.error.raw_os_error().is_some_and(|code| {
                    code == ERROR_ACCESS_DENIED.0 as i32 || code == ERROR_SHARING_VIOLATION.0 as i32
                });
                let Some(delay) = delays_ms.next().filter(|_| retryable) else {
                    return Err(error).with_context(|| format!("Saving {label}"));
                };
                file = error.file;
                wait(Duration::from_millis(delay));
            }
        }
    }
}

pub(crate) fn locked<T>(
    path: &Path,
    label: &str,
    edit: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let directory = path
        .parent()
        .with_context(|| format!("Saved {label} path has no parent"))?;
    fs::create_dir_all(directory)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.try_lock()
        .with_context(|| format!("Another window is saving {label}. Try again."))?;
    edit(directory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    #[test]
    fn replacement_keeps_the_writer_lock_and_original_until_the_reader_leaves() {
        for release in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("history.json");
            fs::write(&path, b"[]").unwrap();
            let mut reader = Some(
                OpenOptions::new()
                    .read(true)
                    .share_mode(FILE_SHARE_READ.0)
                    .open(&path)
                    .unwrap(),
            );
            let mut waits = Vec::new();
            let result = locked(&path, "history", |directory| {
                let mut file = tempfile::NamedTempFile::new_in(directory)?;
                file.write_all(b"[1]")?;
                file.as_file().sync_all()?;
                persist_with_retry(
                    file,
                    &path,
                    "history",
                    || Ok(()),
                    |delay| {
                        waits.push(delay);
                        assert_eq!(fs::read(&path).unwrap(), b"[]");
                        assert!(locked(&path, "history", |_| Ok(())).is_err());
                        if release {
                            drop(reader.take().unwrap());
                        }
                    },
                )
            });
            if release {
                result.unwrap();
                assert_eq!(waits, [Duration::from_millis(10)]);
                assert_eq!(fs::read(&path).unwrap(), b"[1]");
            } else {
                assert_eq!(result.unwrap_err().to_string(), "Saving history");
                assert_eq!(waits, [10, 25, 50].map(Duration::from_millis));
                assert_eq!(fs::read(&path).unwrap(), b"[]");
            }
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }
}
