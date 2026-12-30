//! Publish a staged report without replacing another export.
use super::{check_type, rename_by_handle};
use anyhow::{Context, Result, ensure};
use std::{fs::OpenOptions, io, os::windows::fs::OpenOptionsExt, path::Path, time::Duration};
use windows::{
    Wdk::Storage::FileSystem::{
        FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    },
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
            RtlNtStatusToDosError,
        },
        Storage::FileSystem::{
            DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FILE_TRAVERSE,
        },
    },
};

pub(crate) fn publish_new_directory(
    source: &Path,
    destination: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    publish(
        source,
        destination,
        cancelled,
        crate::stored_json::wait_before_retry,
    )
}

fn publish(
    source: &Path,
    destination: &Path,
    cancelled: impl Fn() -> bool,
    mut wait: impl FnMut(Duration),
) -> Result<()> {
    let parent = destination
        .parent()
        .context("Missing output folder parent")?;
    ensure!(
        destination.is_absolute() && source.parent() == Some(parent),
        "The staged folder must be beside its destination"
    );
    let stage_name = source
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid staging name")?;
    let name = destination
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid output folder name")?;

    // Acquire both handles once, without delete sharing. A delayed attempt must
    // rename the original stage into the same parent, never a new path occupant.
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
    let parent = OpenOptions::new()
        .access_mode((FILE_TRAVERSE | FILE_READ_ATTRIBUTES).0)
        .share_mode(share.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(parent)?;
    let stage = crate::windows_dirs::open_relative(
        &parent,
        stage_name,
        DELETE,
        share,
        FILE_OPEN,
        FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    )
    .map_err(|status| {
        io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
    })?;
    check_type(&stage, true)?;

    // NTFS can report access denied while a reader holds a file inside the
    // stage. Retry only the final no-replace rename, never the writes.
    let mut delays = [10, 25, 50].map(Duration::from_millis).into_iter();
    loop {
        ensure!(!cancelled(), "Saving the output folder was canceled");
        let Err(error) = rename_by_handle(&stage, &parent, name, false) else {
            return Ok(());
        };
        let Some(delay) = delays.next().filter(|_| busy(&error)) else {
            return Err(error);
        };
        wait(delay);
    }
}

fn busy(error: &anyhow::Error) -> bool {
    let code = error
        .downcast_ref::<io::Error>()
        .and_then(io::Error::raw_os_error);
    [
        ERROR_ACCESS_DENIED,
        ERROR_SHARING_VIOLATION,
        ERROR_LOCK_VIOLATION,
    ]
    .into_iter()
    .any(|err| code == Some(err.0 as i32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs, fs::File, path::PathBuf};

    struct Batch {
        reader: Option<File>,
        stage: PathBuf,
        output: PathBuf,
        _root: tempfile::TempDir,
    }

    impl Batch {
        fn held() -> Result<Self> {
            let root = tempfile::tempdir()?;
            let stage = root.path().join(".staging");
            let output = root.path().join("saved");
            fs::create_dir(&stage)?;
            let child = stage.join("summary.json");
            fs::write(&child, b"complete")?;
            let reader = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ.0)
                .open(child)?;
            Ok(Self {
                reader: Some(reader),
                stage,
                output,
                _root: root,
            })
        }
    }

    #[test]
    fn publishes_after_a_reader_closes_without_reopening_the_staging_path() -> Result<()> {
        let mut batch = Batch::held()?;
        publish(
            &batch.stage,
            &batch.output,
            || false,
            |_| {
                assert!(!batch.output.exists());
                drop(batch.reader.take());
                assert!(fs::rename(&batch.stage, batch.stage.with_file_name("moved")).is_err());
            },
        )?;
        assert!(batch.reader.is_none());
        assert!(!batch.stage.exists());
        assert_eq!(fs::read(batch.output.join("summary.json"))?, b"complete");
        Ok(())
    }

    #[test]
    fn never_replaces_a_destination_created_during_the_wait() -> Result<()> {
        let mut batch = Batch::held()?;
        let result = publish(
            &batch.stage,
            &batch.output,
            || false,
            |_| {
                if let Some(reader) = batch.reader.take() {
                    fs::create_dir(&batch.output).unwrap();
                    fs::write(batch.output.join("original"), b"keep").unwrap();
                    drop(reader);
                }
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(batch.output.join("original"))?, b"keep");
        assert!(!batch.output.join("summary.json").exists());
        assert!(batch.stage.join("summary.json").exists());
        Ok(())
    }

    #[test]
    fn checks_for_cancellation_before_trying_again() -> Result<()> {
        let mut batch = Batch::held()?;
        let cancelled = Cell::new(false);
        let result = publish(
            &batch.stage,
            &batch.output,
            || cancelled.get(),
            |_| {
                drop(batch.reader.take());
                cancelled.set(true);
            },
        );
        assert!(result.unwrap_err().to_string().contains("canceled"));
        assert!(!batch.output.exists());
        assert!(batch.stage.exists());
        Ok(())
    }

    #[test]
    fn a_persistent_lock_returns_the_windows_error_after_bounded_waits() -> Result<()> {
        let mut batch = Batch::held()?;
        let mut waits = Vec::new();
        let error = publish(
            &batch.stage,
            &batch.output,
            || false,
            |delay| waits.push(delay),
        )
        .unwrap_err();
        drop(batch.reader.take());
        assert!(busy(&error));
        assert_eq!(waits, [10, 25, 50].map(Duration::from_millis));
        assert!(!batch.output.exists());
        assert!(batch.stage.exists());
        Ok(())
    }
}
