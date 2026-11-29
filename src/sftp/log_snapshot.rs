use super::{text_preview::check_preview_cancel, *};

const NAME: &str = "Log snapshot";
const LOG_SNAPSHOT_LIMIT: u64 = 256 * 1024 * 1024;

impl Engine {
    pub(super) async fn capture_log(
        &self,
        path: &str,
        output: &std::fs::File,
        cancel: Option<&TransferCancel>,
    ) -> Result<()> {
        let mut output = tokio::fs::File::from_std(output.try_clone()?);
        let (handle, size) = self.open_preview_file(path, NAME, None, cancel).await?;
        let read = async {
            // Read the prefix that existed at open time. Append activity does not
            // move the end of this capture or make the operation run indefinitely.
            let size = size.context("The SFTP server did not report the log size")?;
            ensure!(
                size <= LOG_SNAPSHOT_LIMIT,
                "The log is over the 256 MiB snapshot limit. Use Tail text file for recent output."
            );
            let mut offset = 0;
            while offset < size {
                check_preview_cancel(cancel, NAME)?;
                let len = (size - offset).min(self.read_size as u64) as u32;
                let data = match self.raw.read(&handle, offset, len).await {
                    Ok(reply) => reply.data,
                    Err(error) if eof(&error) => {
                        bail!("The log was truncated during the capture. Reopen it to try again.")
                    }
                    Err(error) => return Err(error.into()),
                };
                ensure!(
                    !data.is_empty() && data.len() <= len as usize,
                    "The SFTP server returned an invalid log response"
                );
                check_preview_cancel(cancel, NAME)?;
                output.write_all(&data).await?;
                offset += data.len() as u64;
            }
            output.flush().await?;
            Ok(())
        }
        .await;
        self.raw.close(handle).await?;
        check_preview_cancel(cancel, NAME)?;
        read
    }
}
