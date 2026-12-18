use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    time::Duration,
};
use windows::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION},
    Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT},
    UI::WindowsAndMessaging::IsGUIThread,
};

pub(crate) fn update<T: Serialize>(
    path: &Path,
    label: &str,
    edit: impl FnOnce() -> Result<T>,
) -> Result<T> {
    locked(path, label, |directory| {
        write(directory, path, label, edit()?)
    })
}

/// For serialized background queues only. Never wait for another process on
/// the UI thread. Read the current value inside the edit after taking the lock.
pub(crate) fn update_waiting<T: Serialize>(
    path: &Path,
    label: &str,
    edit: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let (directory, lock) = open_lock(path, label)?;
    lock.lock()
        .with_context(|| format!("Could not lock {label}"))?;
    write(directory, path, label, edit()?)
}

fn write<T: Serialize>(directory: &Path, path: &Path, label: &str, value: T) -> Result<T> {
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer_pretty(&mut file, &value)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    persist_with_retry(file, path, label, || Ok(()), wait_before_retry)?;
    Ok(value)
}

fn retry_duration(delay: Duration, gui_thread: bool) -> Duration {
    if gui_thread {
        delay.min(Duration::from_millis(2))
    } else {
        delay
    }
}

pub(crate) fn wait_before_retry(delay: Duration) {
    // As with placement saves, keep synchronous WinUI retries brief. Passing
    // false queries the current thread without converting a worker to a GUI thread.
    let gui_thread = unsafe { IsGUIThread(false) }.as_bool();
    std::thread::sleep(retry_duration(delay, gui_thread));
}

fn replacement_delay(path: &Path, error: &io::Error, delay: Duration) -> Option<Duration> {
    let code = error.raw_os_error()?;
    if code == ERROR_SHARING_VIOLATION.0 as i32 {
        return Some(delay);
    }
    if code != ERROR_ACCESS_DENIED.0 as i32 {
        return None;
    }
    // MoveFileEx can report access denied for an open reader, a read-only
    // destination, a directory or an ACL denial. Requesting DELETE access
    // without setting a delete disposition detects a reader denying sharing.
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.permissions().readonly() {
        return None;
    }
    match OpenOptions::new()
        .access_mode(DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
    {
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => Some(delay),
        Err(_) => None,
        // A short-lived reader may already have closed. Revalidate and retry
        // within the original attempt budget, without sleeping.
        Ok(_) => Some(Duration::ZERO),
    }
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
    let mut delays = [10, 25, 50].map(Duration::from_millis).into_iter();
    loop {
        validate()?;
        match file.persist(path) {
            Ok(_) => return Ok(()),
            Err(error) => {
                let Some(delay) = delays
                    .next()
                    .and_then(|delay| replacement_delay(path, &error.error, delay))
                else {
                    // PersistError also owns the prepared file. Release it
                    // under the writer lock, even if the caller keeps the error.
                    return Err(error.error).with_context(|| format!("Saving {label}"));
                };
                file = error.file;
                if !delay.is_zero() {
                    wait(delay);
                }
            }
        }
    }
}

pub(crate) fn locked<T>(
    path: &Path,
    label: &str,
    edit: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let (directory, lock) = open_lock(path, label)?;
    lock.try_lock()
        .with_context(|| format!("Another window is saving {label}. Try again."))?;
    edit(directory)
}

fn open_lock<'a>(path: &'a Path, label: &str) -> Result<(&'a Path, File)> {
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
    Ok((directory, lock))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    #[test]
    fn waiting_writer_shares_the_regular_lock_and_releases_it_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        let result = update_waiting::<()>(&path, "history", || {
            let busy = update::<()>(&path, "history", || panic!("contended edit ran")).unwrap_err();
            assert!(matches!(
                busy.downcast_ref::<fs::TryLockError>(),
                Some(fs::TryLockError::WouldBlock)
            ));
            anyhow::bail!("edit rejected")
        });
        assert_eq!(result.unwrap_err().to_string(), "edit rejected");
        assert!(!path.exists());
        update(&path, "history", || Ok(42)).unwrap();
    }

    #[test]
    fn gui_retries_stay_short_without_shortening_worker_retries() {
        let delays = [10, 25, 50].map(Duration::from_millis);
        assert_eq!(delays.map(|delay| retry_duration(delay, false)), delays);
        assert_eq!(
            delays.map(|delay| retry_duration(delay, true)),
            [Duration::from_millis(2); 3]
        );
    }

    #[test]
    fn access_denied_waits_only_while_a_reader_blocks_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        fs::write(&path, b"original").unwrap();
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .unwrap();
        let denied = io::Error::from_raw_os_error(ERROR_ACCESS_DENIED.0 as i32);
        let delay = Duration::from_millis(10);
        assert_eq!(replacement_delay(&path, &denied, delay), Some(delay));
        drop(reader);
        assert_eq!(
            replacement_delay(&path, &denied, delay),
            Some(Duration::ZERO)
        );
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }

    #[test]
    fn permanent_failures_do_not_wait_or_keep_the_prepared_file_alive() {
        for directory in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            if directory {
                fs::create_dir(&path).unwrap();
            } else {
                fs::write(&path, b"original").unwrap();
            }
            let original = fs::metadata(&path).unwrap().permissions();
            if !directory {
                let mut readonly = original.clone();
                readonly.set_readonly(true);
                fs::set_permissions(&path, readonly).unwrap();
            }
            let file = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            let prepared = file.path().to_owned();
            let error = persist_with_retry(
                file,
                &path,
                "settings",
                || Ok(()),
                |_| panic!("a permanent failure should not sleep"),
            )
            .unwrap_err();
            if !directory {
                fs::set_permissions(&path, original).unwrap();
                assert_eq!(fs::read(&path).unwrap(), b"original");
            } else {
                assert!(path.is_dir());
            }
            assert!(!prepared.try_exists().unwrap());
            assert_eq!(error.to_string(), "Saving settings");
            assert!(error.downcast_ref::<io::Error>().is_some());
        }
    }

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
                let error = result.unwrap_err();
                assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
                assert_eq!(error.to_string(), "Saving history");
                assert_eq!(waits, [10, 25, 50].map(Duration::from_millis));
                assert_eq!(fs::read(&path).unwrap(), b"[]");
            }
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }
}
