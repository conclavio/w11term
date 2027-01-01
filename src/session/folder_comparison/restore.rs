use super::*;
use crate::sftp::{
    FolderEntry, MISSING_FILE_MAX_BYTES, valid_comparison_file_path, valid_folder_comparison_root,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use tokio::sync::watch;

/// Finish the read before submitting the write. Either pane may own the
/// shared SSH transport, including both sides using the very same worker.
pub fn copy_missing_folder_file(
    reference: FolderComparisonSide<'_>,
    current: FolderComparisonSide<'_>,
    relative: String,
    expected: FolderEntry,
    folders: Vec<String>,
    mut source_login: watch::Receiver<()>,
    cancel: TransferCancel,
) -> Result<Reply> {
    let size = expected
        .size
        .filter(|&size| expected.is_file() && size <= MISSING_FILE_MAX_BYTES)
        .context("Select a regular file no larger than 32 MiB")?;
    anyhow::ensure!(
        valid_comparison_file_path(&relative)
            && valid_folder_comparison_root(&reference.root)
            && valid_folder_comparison_root(&current.root),
        "Invalid comparison path"
    );
    anyhow::ensure!(
        matches!(source_login.has_changed(), Ok(false)) && !cancel.is_cancelled(),
        "Reference no longer available"
    );
    let (reply, source) = oneshot::channel();
    reference
        .input
        .send(Command::Sftp(Job {
            expected_generation: Some(reference.generation),
            operation: Operation::ReadMissingSource {
                root: reference.root,
                relative: relative.clone(),
                size,
                mtime: expected.mtime,
            },
            deadline: Instant::now() + Duration::from_secs(TRANSFER_TIMEOUT),
            reply,
            progress: None,
            cancel: Some(cancel.clone()),
        }))
        .map_err(|_| anyhow::anyhow!("The reference pane closed"))?;
    let destination = current.input.downgrade();
    let (done, receiver) = oneshot::channel();
    ssh::NETWORK.spawn(async move {
        let relay = async {
            let encoded = data(source, "reference").await?;
            if encoded.len() != (size as usize).div_ceil(3) * 4 {
                return Err("Unexpected file size from the reference pane".into());
            }
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| "Invalid reference file reply")?;
            if bytes.len() as u64 != size {
                return Err("The reference file size changed".into());
            }
            let target = destination.upgrade().ok_or("The destination pane closed")?;
            if cancel.is_cancelled()
                || done.is_closed()
                || !matches!(source_login.has_changed(), Ok(false))
            {
                return Err("Copy canceled before writing the destination".into());
            }
            let (reply, mut write) = oneshot::channel();
            target
                .send(Command::Sftp(Job {
                    expected_generation: Some(current.generation),
                    operation: Operation::CreateMissingFile {
                        root: current.root,
                        relative,
                        folders,
                        bytes,
                    },
                    deadline: Instant::now() + Duration::from_secs(TRANSFER_TIMEOUT),
                    reply,
                    progress: None,
                    cancel: Some(cancel.clone()),
                }))
                .map_err(|_| "The destination pane closed")?;
            drop(target);
            tokio::select! {
                result = &mut write => result,
                _ = source_login.changed() => {
                    cancel.cancel();
                    // Publication may already have succeeded. Report the actual result.
                    write.await
                }
            }
            .map_err(|_| "The destination session ended. Check the remote file before retrying.")?
        };
        let result = relay.await;
        let _ = done.send(result);
    });
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn side<'a>(
        input: &'a mpsc::UnboundedSender<Command>,
        generation: u64,
        root: &str,
    ) -> FolderComparisonSide<'a> {
        FolderComparisonSide {
            input,
            generation,
            root: root.into(),
        }
    }

    #[tokio::test]
    async fn one_worker_gets_sequential_jobs_with_the_reviewed_login_and_binary_bytes() {
        let (input, mut jobs) = mpsc::unbounded_channel();
        let (_login, changes) = watch::channel(());
        let bytes = [0, 255, 42, 0];
        let request = copy_missing_folder_file(
            side(&input, 21, "/a"),
            side(&input, 21, "/b"),
            "nested/item".into(),
            FolderEntry::measured_file(4),
            vec!["nested".to_owned()],
            changes,
            TransferCancel::default(),
        )
        .unwrap();
        let Command::Sftp(read) = jobs.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!(read.expected_generation, Some(21));
        assert!(
            matches!(read.operation, Operation::ReadMissingSource {root, relative, size:4, ..}
            if root == "/a" && relative == "nested/item")
        );
        assert!(jobs.try_recv().is_err());
        read.reply
            .send(Ok(Value::String(STANDARD.encode(bytes))))
            .unwrap();
        let Some(Command::Sftp(write)) = jobs.recv().await else {
            panic!()
        };
        assert_eq!(write.expected_generation, Some(21));
        assert!(
            matches!(write.operation, Operation::CreateMissingFile {root, relative, folders, bytes: body}
            if root == "/b" && relative == "nested/item" && folders == ["nested"] && body == bytes)
        );
        write.reply.send(Ok(Value::Bool(true))).unwrap();
        assert_eq!(request.await.unwrap().unwrap(), Value::Bool(true));
    }

    #[tokio::test]
    async fn interrupted_or_invalid_reads_cannot_start_a_write() {
        for case in ["cancel", "reconnect", "truncated", "read failure"] {
            let (first, mut source) = mpsc::unbounded_channel();
            let (second, mut target) = mpsc::unbounded_channel();
            let (login, changes) = watch::channel(());
            let cancel = TransferCancel::default();
            let result = copy_missing_folder_file(
                side(&first, 2, "/a"),
                side(&second, 3, "/b"),
                "file".into(),
                FolderEntry::measured_file(3),
                vec![],
                changes,
                cancel.clone(),
            )
            .unwrap();
            let Command::Sftp(job) = source.try_recv().unwrap() else {
                panic!()
            };
            match case {
                "cancel" => cancel.cancel(),
                "reconnect" => login.send(()).unwrap(),
                _ => {}
            }
            if case != "read failure" {
                let text = if case == "truncated" { "ab" } else { "abc" };
                job.reply
                    .send(Ok(Value::String(STANDARD.encode(text))))
                    .unwrap();
            } else {
                drop(job);
            }
            assert!(result.await.unwrap().is_err());
            assert!(target.try_recv().is_err());
        }
    }
}
