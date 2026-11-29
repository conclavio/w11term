use super::{text_preview::check_preview_cancel, *};

const NAME: &str = "Remote log";
const LOG_LIMIT: u64 = 256 * 1024 * 1024;
const HEAD_BYTES: u64 = 256;
const TAIL_BYTES: u64 = 2048;

pub type LogOutput = Arc<std::sync::OnceLock<Arc<std::fs::File>>>;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LogVersion {
    pub bytes: u64,
    head: [u8; 32],
    tail: [u8; 32],
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LogChange {
    Initial,
    Unchanged,
    Appended,
    Truncated,
    Replaced,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct LogReport {
    pub change: LogChange,
    pub bytes: u64,
    pub version: Option<LogVersion>,
}

impl Engine {
    pub(super) async fn capture_log(
        &self,
        path: &str,
        previous: Option<&LogVersion>,
        output: Option<LogOutput>,
        cancel: Option<&TransferCancel>,
    ) -> Result<LogReport> {
        let (handle, size) = self.open_preview_file(path, NAME, None, cancel).await?;
        let read = async {
            let size = size.context("The SFTP server did not report the log size")?;
            let change = if let Some(previous) = previous {
                if size < previous.bytes {
                    LogChange::Truncated
                } else if !self.matches_log_version(&handle, previous, cancel).await? {
                    LogChange::Replaced
                } else if size == previous.bytes {
                    LogChange::Unchanged
                } else {
                    LogChange::Appended
                }
            } else {
                LogChange::Initial
            };
            let mut report = LogReport {
                change,
                bytes: size,
                version: None,
            };
            if let Some(output) = output
                && change != LogChange::Unchanged
            {
                ensure!(
                    size <= LOG_LIMIT,
                    "The log is over the 256 MiB viewer limit. Use Tail text file for recent output."
                );
                let previous = previous.filter(|_| change == LogChange::Appended);
                let first = previous.map_or(0, |version| version.bytes);
                let version = self.log_version(&handle, size, cancel).await?;
                let file = tokio::task::spawn_blocking(tempfile::tempfile).await??;
                let mut file = tokio::fs::File::from_std(file);
                // Capture the prefix or suffix that existed at open. Further
                // appends belong to the next poll.
                let mut offset = first;
                while offset < size {
                    let len = (size - offset).min(self.read_size as u64) as u32;
                    let data = self.read_log_chunk(&handle, offset, len, cancel).await?;
                    offset += data.len() as u64;
                    file.write_all(&data).await?;
                }
                file.flush().await?;
                ensure!(
                    self.matches_log_version(&handle, &version, cancel).await?,
                    "The log changed during the read."
                );
                if let Some(previous) = previous {
                    ensure!(
                        self.matches_log_version(&handle, previous, cancel).await?,
                        "The log changed during the read."
                    );
                }
                output.set(Arc::new(file.into_std().await))
                    .map_err(|_| anyhow::anyhow!("The log output was already assigned"))?;
                report.version = Some(version);
            }
            Ok(report)
        }
        .await;
        self.raw.close(handle).await?;
        check_preview_cancel(cancel, NAME)?;
        read
    }

    async fn matches_log_version(
        &self,
        handle: &str,
        version: &LogVersion,
        cancel: Option<&TransferCancel>,
    ) -> Result<bool> {
        let present = self.log_version(handle, version.bytes, cancel).await?;
        Ok(version.head == present.head && version.tail == present.tail)
    }

    async fn log_version(
        &self,
        handle: &str,
        bytes: u64,
        cancel: Option<&TransferCancel>,
    ) -> Result<LogVersion> {
        let head = self
            .log_digest(handle, 0, bytes.min(HEAD_BYTES), cancel)
            .await?;
        let tail = if bytes <= HEAD_BYTES {
            head
        } else {
            self.log_digest(handle, bytes.saturating_sub(TAIL_BYTES), bytes, cancel)
                .await?
        };
        Ok(LogVersion { bytes, head, tail })
    }

    async fn log_digest(
        &self,
        handle: &str,
        mut offset: u64,
        end: u64,
        cancel: Option<&TransferCancel>,
    ) -> Result<[u8; 32]> {
        let mut hash = Sha256::new();
        while offset < end {
            let len = (end - offset).min(self.read_size as u64) as u32;
            let data = self.read_log_chunk(handle, offset, len, cancel).await?;
            offset += data.len() as u64;
            hash.update(data);
        }
        Ok(hash.finalize().into())
    }

    async fn read_log_chunk(
        &self,
        handle: &str,
        offset: u64,
        len: u32,
        cancel: Option<&TransferCancel>,
    ) -> Result<Vec<u8>> {
        check_preview_cancel(cancel, NAME)?;
        let data = match self.raw.read(handle, offset, len).await {
            Ok(reply) => reply.data,
            Err(error) if eof(&error) => bail!("The log was shortened during the read."),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            !data.is_empty() && data.len() <= len as usize,
            "The SFTP server returned an invalid log response"
        );
        check_preview_cancel(cancel, NAME)?;
        Ok(data)
    }
}
