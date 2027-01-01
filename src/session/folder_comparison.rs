use super::*;
use crate::sftp::{
    ComparedFolderText, ComparedRemoteContent, DEFAULT_TIMEOUT, Job, Operation, TRANSFER_TIMEOUT,
    TransferCancel, VerifiedFolderFile,
};
use anyhow::Result;
use serde_json::Value;
use std::time::Duration;
use tokio::{sync::oneshot, time::Instant};

type Reply = oneshot::Receiver<Result<Value, String>>;

mod restore;
pub use restore::copy_missing_folder_file;

pub struct FolderComparisonSide<'a> {
    pub input: &'a mpsc::UnboundedSender<Command>,
    pub generation: u64,
    pub root: String,
}

impl FolderComparisonSide<'_> {
    fn read(
        self,
        relative: String,
        mode: ComparedRemoteContent,
        deadline: Instant,
        cancel: TransferCancel,
    ) -> Result<Reply> {
        let (reply, receiver) = oneshot::channel();
        self.input
            .send(Command::Sftp(Job {
                expected_generation: Some(self.generation),
                operation: Operation::ReadComparedRemoteContent {
                    root: self.root,
                    relative,
                    mode,
                },
                deadline,
                reply,
                progress: None,
                cancel: Some(cancel),
            }))
            .map_err(|_| anyhow::anyhow!("The SSH pane has closed"))?;
        Ok(receiver)
    }
}

/// Read one live file through each pane's original authenticated connection.
pub fn compare_remote_folder_sides(
    reference: FolderComparisonSide<'_>,
    current: FolderComparisonSide<'_>,
    relative: String,
    mode: ComparedRemoteContent,
    cancel: TransferCancel,
) -> Result<Reply> {
    let timeout = match mode {
        ComparedRemoteContent::Text => DEFAULT_TIMEOUT,
        ComparedRemoteContent::Sha256 => TRANSFER_TIMEOUT,
    };
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let reference = reference
        .read(relative.clone(), mode, deadline, cancel.clone())
        .context("Could not start reading the reference file")?;
    let current = current
        .read(relative, mode, deadline, cancel)
        .context("Could not start reading the current file")?;
    let (done, receiver) = oneshot::channel();
    ssh::NETWORK.spawn(async move {
        let result = match tokio::try_join!(data(reference, "reference"), data(current, "current"),)
        {
            Ok((reference, current)) => match mode {
                ComparedRemoteContent::Text => {
                    serde_json::to_value(ComparedFolderText { reference, current })
                }
                ComparedRemoteContent::Sha256 => serde_json::to_value(VerifiedFolderFile {
                    reference_sha256: reference,
                    current_sha256: current,
                }),
            }
            .map_err(|error| error.to_string()),
            Err(error) => Err(error),
        };
        let _ = done.send(result);
    });
    Ok(receiver)
}

async fn data(reply: Reply, side: &str) -> Result<String, String> {
    let value = reply
        .await
        .map_err(|_| format!("The {side} SSH pane closed before its file could be read"))?
        .map_err(|error| format!("Could not read the {side} file. {error}"))?;
    match value {
        Value::String(data) => Ok(data),
        _ => Err(format!("Invalid SFTP reply for the {side} file")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn reads_are_bound_to_each_panes_generation_and_joined_by_side() -> Result<()> {
        let (before_input, mut before) = mpsc::unbounded_channel();
        let (after_input, mut after) = mpsc::unbounded_channel();
        let started = Instant::now();
        let mut paired = compare_remote_folder_sides(
            FolderComparisonSide {
                input: &before_input,
                generation: 11,
                root: "/reference".into(),
            },
            FolderComparisonSide {
                input: &after_input,
                generation: 27,
                root: "/current".into(),
            },
            "nested/config".into(),
            ComparedRemoteContent::Text,
            TransferCancel::default(),
        )?;
        let Some(Command::Sftp(before_job)) = before.try_recv().ok() else {
            panic!("Missing the reference request");
        };
        let Some(Command::Sftp(after_job)) = after.try_recv().ok() else {
            panic!("Missing the current request");
        };
        for (job, generation, root) in [
            (&before_job, 11, "/reference"),
            (&after_job, 27, "/current"),
        ] {
            assert_eq!(job.expected_generation, Some(generation));
            assert_eq!(job.deadline, started + Duration::from_secs(DEFAULT_TIMEOUT));
            assert!(matches!(
                &job.operation,
                Operation::ReadComparedRemoteContent {
                    root: path, relative, mode: ComparedRemoteContent::Text
                } if path == root && relative == "nested/config"
            ));
        }
        after_job
            .reply
            .send(Ok(Value::String("after".into())))
            .unwrap();
        assert!(matches!(
            paired.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        before_job
            .reply
            .send(Ok(Value::String("before".into())))
            .unwrap();
        let result = paired.await?.map_err(anyhow::Error::msg)?;
        let text: ComparedFolderText = serde_json::from_value(result)?;
        assert_eq!(text.reference, "before");
        assert_eq!(text.current, "after");
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn both_panes_get_the_long_deadline_for_cancellable_checksums() -> Result<()> {
        let (before_input, mut before) = mpsc::unbounded_channel();
        let (after_input, mut after) = mpsc::unbounded_channel();
        let cancel = TransferCancel::default();
        let started = Instant::now();
        let _paired = compare_remote_folder_sides(
            FolderComparisonSide {
                input: &before_input,
                generation: 11,
                root: "/reference".into(),
            },
            FolderComparisonSide {
                input: &after_input,
                generation: 27,
                root: "/current".into(),
            },
            "nested/config".into(),
            ComparedRemoteContent::Sha256,
            cancel.clone(),
        )?;
        cancel.cancel();
        for job in [before.try_recv()?, after.try_recv()?] {
            let Command::Sftp(job) = job else {
                panic!("Expected a checksum request");
            };
            assert_eq!(
                job.deadline,
                started + Duration::from_secs(TRANSFER_TIMEOUT)
            );
            assert!(job.cancel.unwrap().is_cancelled());
            assert!(matches!(
                job.operation,
                Operation::ReadComparedRemoteContent {
                    mode: ComparedRemoteContent::Sha256,
                    ..
                }
            ));
        }
        Ok(())
    }
}
