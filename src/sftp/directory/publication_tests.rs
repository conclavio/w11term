use super::{PublicationOutcome, StagedDirectory, TransferCancel, pin_directory, publish};
use anyhow::Result;
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Waker};
use std::time::Duration;
use tokio::time::{Instant, advance};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

const PAYLOAD: &[u8] = b"complete download";

fn locked_download(parent: &Path) -> Result<(StagedDirectory, File)> {
    let stage = StagedDirectory::new(parent)?;
    let child = stage.path().join("payload");
    fs::write(&child, PAYLOAD)?;
    // An open descendant without delete sharing blocks NTFS directory rename.
    let handle = OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .open(&child)?;
    Ok((stage, handle))
}

fn expect_retry(future: Pin<&mut impl Future>) {
    assert!(
        future
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending(),
        "publication should wait while the staging tree is locked"
    );
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

#[test]
fn parent_and_active_download_root_deny_delete_access_until_released() -> Result<()> {
    fn delete_handle(path: &Path) -> std::io::Result<File> {
        OpenOptions::new()
            .access_mode(DELETE.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)
    }
    let parent = tempfile::tempdir()?;
    drop(delete_handle(parent.path())?);
    let stage = StagedDirectory::new(parent.path())?;
    assert!(delete_handle(parent.path()).is_err());
    let write_pin = stage.publication.pin_for_download()?;
    assert!(delete_handle(stage.path()).is_err());
    drop(write_pin);
    drop(delete_handle(stage.path())?);
    stage.close()?;
    drop(delete_handle(parent.path())?);
    Ok(())
}

#[test]
fn cleanup_refuses_a_replacement_at_the_staging_name() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let stage = StagedDirectory::new(parent.path())?;
    let original = stage.path().to_owned();
    let moved = parent.path().join("moved");
    fs::write(original.join("payload"), PAYLOAD)?;
    fs::rename(&original, &moved)?;
    fs::create_dir(&original)?;
    fs::write(original.join("other"), b"untouched")?;
    assert!(stage.publication.pin_for_download().is_err());
    assert!(stage.close().is_err());
    assert_eq!(fs::read(original.join("other"))?, b"untouched");
    assert_eq!(fs::read(moved.join("payload"))?, PAYLOAD);
    Ok(())
}

#[test]
fn cleanup_removes_nested_unicode_entries_and_preserves_siblings() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let sibling = parent.path().join("sibling");
    fs::write(&sibling, b"outside")?;
    let stage = StagedDirectory::new(parent.path())?;
    let folder = stage.path().join("報告");
    fs::create_dir(&folder)?;
    for name in ["sibling", "雪.txt", "partial.zip"] {
        fs::write(folder.join(name), PAYLOAD)?;
    }
    stage.close()?;
    assert_eq!(fs::read(&sibling)?, b"outside");
    assert_eq!(fs::read_dir(parent.path())?.count(), 1);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn releasing_the_child_publishes_the_complete_download() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let destination = parent.path().join("download");
    let (stage, lock) = locked_download(parent.path())?;
    let mut request = Box::pin(publish(&stage, &destination, deadline(), None));
    expect_retry(request.as_mut());
    assert!(!destination.try_exists()?);

    drop(lock);
    assert!(matches!(request.await?, PublicationOutcome::Published));
    assert_eq!(fs::read(destination.join("payload"))?, PAYLOAD);
    assert!(!stage.path().try_exists()?);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn dropping_a_request_blocked_by_a_root_lock_never_publishes_later() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let destination = parent.path().join("download");
    let stage = StagedDirectory::new(parent.path())?;
    fs::write(stage.path().join("payload"), PAYLOAD)?;
    let lock = pin_directory(stage.path(), FILE_SHARE_READ | FILE_SHARE_WRITE)?;
    let mut request = Box::pin(publish(&stage, &destination, deadline(), None));
    expect_retry(request.as_mut());

    drop(request);
    drop(lock);
    advance(Duration::from_secs(10)).await;
    assert!(!destination.try_exists()?);
    assert_eq!(fs::read(stage.path().join("payload"))?, PAYLOAD);
    stage.close()?;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn cancelling_between_attempts_prevents_publication_after_unlock() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let destination = parent.path().join("download");
    let (stage, lock) = locked_download(parent.path())?;
    let cancel = TransferCancel::default();
    let mut request = Box::pin(publish(&stage, &destination, deadline(), Some(&cancel)));
    expect_retry(request.as_mut());

    cancel.cancel();
    drop(lock);
    assert!(matches!(request.await?, PublicationOutcome::Cancelled));
    assert!(!destination.try_exists()?);
    assert_eq!(fs::read(stage.path().join("payload"))?, PAYLOAD);
    stage.close()?;
    assert_eq!(fs::read_dir(parent.path())?.count(), 0);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn an_expired_job_cannot_publish_after_unlock() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let destination = parent.path().join("download");
    let (stage, lock) = locked_download(parent.path())?;
    let remaining = Duration::from_millis(5);
    let mut request = Box::pin(publish(
        &stage,
        &destination,
        Instant::now() + remaining,
        None,
    ));
    expect_retry(request.as_mut());

    advance(remaining).await;
    drop(lock);
    let Err(error) = request.await else {
        panic!("an expired publication must fail");
    };
    assert!(
        error.to_string().contains("expired before publication"),
        "{error:#}"
    );
    assert!(!destination.try_exists()?);
    assert_eq!(fs::read(stage.path().join("payload"))?, PAYLOAD);
    stage.close()?;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_destination_created_before_retry_survives_and_the_download_is_recoverable() -> Result<()>
{
    let parent = tempfile::tempdir()?;
    let destination = parent.path().join("download");
    let (stage, lock) = locked_download(parent.path())?;
    let mut request = Box::pin(publish(&stage, &destination, deadline(), None));
    expect_retry(request.as_mut());

    // An empty directory tests the no-replace guarantee even on filesystems
    // where replacing a populated destination directory always fails.
    fs::create_dir(&destination)?;
    drop(lock);
    let PublicationOutcome::Unpublished(error) = request.await? else {
        panic!("a destination created between attempts must survive");
    };
    let original = stage.path().to_owned();
    let report = stage.recover(error);
    let chain = format!("{report:#}");
    assert!(
        chain.contains("local destination already exists"),
        "{chain}"
    );
    assert_eq!(
        report.to_string(),
        format!("Completed download kept at {}", original.display())
    );
    assert_eq!(fs::read(original.join("payload"))?, PAYLOAD);
    assert_eq!(fs::read_dir(destination)?.count(), 0);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_persistently_locked_child_exhausts_only_the_publication_retry_budget() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let destination = parent.path().join("download");
    let (stage, lock) = locked_download(parent.path())?;
    let limit = deadline();
    let mut request = Box::pin(publish(&stage, &destination, limit, None));
    expect_retry(request.as_mut());
    let PublicationOutcome::Unpublished(error) = request.await? else {
        panic!("the locked download must be recoverable when publication retries run out");
    };
    assert!(Instant::now() < limit);
    assert!(!destination.try_exists()?);
    let original = stage.path().to_owned();
    let report = stage.recover(error);
    assert_eq!(
        report.to_string(),
        format!("Completed download kept at {}", original.display())
    );
    drop(lock);
    assert_eq!(fs::read(original.join("payload"))?, PAYLOAD);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn replacing_the_staging_directory_preserves_both_trees_and_refuses_recovery() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let stage = StagedDirectory::new(parent.path())?;
    let original = stage.path().to_owned();
    let moved = parent.path().join("moved");
    let destination = parent.path().join("download");
    fs::write(original.join("payload"), PAYLOAD)?;
    fs::rename(&original, &moved)?;
    fs::create_dir(&original)?;
    fs::write(original.join("unrelated"), b"existing data")?;

    let PublicationOutcome::Unpublished(error) =
        publish(&stage, &destination, deadline(), None).await?
    else {
        panic!("publication must verify that the name still identifies the original stage");
    };
    let report = stage.recover(error);
    let description = report.to_string();
    assert!(
        description.starts_with("Left the unverified staging path untouched"),
        "{description}"
    );
    assert!(!destination.try_exists()?);
    assert_eq!(fs::read(original.join("unrelated"))?, b"existing data");
    assert_eq!(fs::read(moved.join("payload"))?, PAYLOAD);
    Ok(())
}
