use super::*;
use sha2::{Digest, Sha256};
use tokio::{sync::mpsc, task::JoinSet};
use w11term::sftp::{DEFAULT_TIMEOUT, Job, Operation, normalize_sha256};

use w11term::sftp::group_file_report::HASH_LIMIT;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Text,
    Sha256,
}

impl Mode {
    pub(super) fn description(self, hosts: usize) -> String {
        match self {
            Self::Text => "Read one UTF-8 file up to 256 KiB per host over SFTP. Line endings count. No files are saved.".into(),
            Self::Sha256 => format!("Stream up to 64 MiB per host over SFTP ({} MiB total). Only file sizes and SHA-256 digests are kept.", hosts as u64 * HASH_LIMIT / (1024 * 1024)),
        }
    }

    fn timeout(self) -> Duration {
        Duration::from_secs(match self {
            Self::Text => 30,
            Self::Sha256 => DEFAULT_TIMEOUT,
        })
    }

    fn operation(self, path: String) -> Operation {
        match self {
            Self::Text => Operation::PreviewText { path },
            Self::Sha256 => Operation::Sha256 {
                path,
                max_bytes: Some(HASH_LIMIT),
            },
        }
    }

    fn parse(self, mut reply: serde_json::Value) -> Result<Snapshot, String> {
        match self {
            Self::Text => match reply.get_mut("text").map(serde_json::Value::take) {
                Some(serde_json::Value::String(text)) => Ok(Snapshot::from_text(text.into())),
                _ => Err("No text returned".into()),
            },
            Self::Sha256 => {
                let digest = reply["sha256"]
                    .as_str()
                    .and_then(|digest| normalize_sha256(digest).ok())
                    .ok_or("Missing or invalid SHA-256 digest")?;
                let bytes = reply["bytes"]
                    .as_u64()
                    .filter(|bytes| *bytes <= HASH_LIMIT)
                    .ok_or("Missing or invalid SHA-256 byte count")?;
                Ok(Snapshot::Hash {
                    digest: digest.into(),
                    bytes,
                })
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Snapshot {
    Text { text: Arc<str>, digest: Arc<str> },
    Hash { digest: Arc<str>, bytes: u64 },
}

pub(super) fn text_digest(text: &str) -> String {
    format!(
        "{:x}",
        bytes::Bytes::copy_from_slice(&Sha256::digest(text.as_bytes()))
    )
}

impl Snapshot {
    pub(super) fn from_text(text: Arc<str>) -> Self {
        // Hash the exact captured bytes once, on the reader thread. Refreshes and
        // exports can then reuse the digest without hashing text during redraws.
        let digest = text_digest(&text);
        Self::Text {
            text,
            digest: digest.into(),
        }
    }

    pub(super) fn sha256(&self) -> &str {
        match self {
            Self::Text { digest, .. } | Self::Hash { digest, .. } => digest,
        }
    }

    pub(super) fn bytes(&self) -> u64 {
        match self {
            Self::Text { text, .. } => text.len() as u64,
            Self::Hash { bytes, .. } => *bytes,
        }
    }

    pub(super) fn text(&self) -> Option<Arc<str>> {
        match self {
            Self::Text { text, .. } => Some(text.clone()),
            Self::Hash { .. } => None,
        }
    }

    pub(super) fn hash_only(&self) -> Option<&str> {
        match self {
            Self::Text { .. } => None,
            Self::Hash { digest, .. } => Some(digest),
        }
    }
}

#[cfg(test)]
impl From<&str> for Snapshot {
    fn from(value: &str) -> Self {
        Self::from_text(value.into())
    }
}

pub(super) struct Reader {
    pub(super) generation: u64,
    pub(super) input: mpsc::UnboundedSender<Command>,
}

impl Reader {
    async fn read(
        self,
        path: String,
        mode: Mode,
        cancel: TransferCancel,
    ) -> Result<Snapshot, String> {
        if cancel.is_cancelled() {
            return Err("Cancelled".into());
        }
        let (reply, receive) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + mode.timeout();
        let job = Job {
            expected_generation: Some(self.generation),
            operation: mode.operation(path),
            deadline,
            reply,
            progress: None,
            cancel: Some(cancel),
        };
        self.input
            .send(Command::Sftp(job))
            .map_err(|_| "SSH pane closed")?;
        let reply = tokio::time::timeout_at(deadline, receive)
            .await
            .map_err(|_| "Read timed out")?
            .map_err(|_| "SSH connection closed")?
            .map_err(|error| approval_text_preview(&error, 240))?;
        mode.parse(reply)
    }
}

pub(super) fn read_group(
    readers: Vec<Result<Reader, &'static str>>,
    path: String,
    mode: Mode,
    cancel: TransferCancel,
) -> Result<Report, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|_| "Could not start file comparison.")?;
    runtime.block_on(collect_group(readers, path, mode, cancel))
}

pub(super) async fn collect_group(
    readers: Vec<Result<Reader, &'static str>>,
    path: String,
    mode: Mode,
    cancel: TransferCancel,
) -> Result<Report, String> {
    let mut active = JoinSet::new();
    let mut reads = vec![Err("Read interrupted".to_owned()); readers.len()];
    let mut pending = readers.into_iter().enumerate();
    loop {
        while active.len() < run::PARALLEL_HOSTS
            && let Some((index, reader)) = pending.next()
        {
            if cancel.is_cancelled() {
                return Err("Cancelled".into());
            }
            match reader {
                Err(reason) => reads[index] = Err(reason.to_owned()),
                Ok(reader) => {
                    let path = path.clone();
                    let cancel = cancel.clone();
                    active.spawn(async move { (index, reader.read(path, mode, cancel).await) });
                }
            }
        }
        let Some(result) = active.join_next().await else {
            break;
        };
        if let Ok((index, read)) = result {
            reads[index] = read;
        }
    }
    Ok(Report::from_reads(reads))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn binary_checks_require_full_digests_and_enforce_the_reviewed_size_limit() {
        assert!(matches!(
            Mode::Sha256.operation("/app".into()),
            Operation::Sha256 {
                max_bytes: Some(HASH_LIMIT),
                ..
            }
        ));
        let digest = "A".repeat(64);
        let read = |size| Mode::Sha256.parse(json!({"sha256":digest,"bytes":size}));
        assert!(read(HASH_LIMIT + 1).is_err());
        assert!(
            Mode::Sha256
                .parse(json!({"sha256": "abcd", "bytes": 0}))
                .is_err()
        );
        assert!(Mode::Sha256.parse(json!({"sha256": digest})).is_err());
        let snapshot = read(HASH_LIMIT).unwrap();
        assert_eq!(snapshot.bytes(), HASH_LIMIT);
        assert_eq!(snapshot.hash_only(), Some(digest.to_lowercase().as_str()));
        assert!(snapshot.text().is_none());
        let report = Report::from_reads(vec![read(0), read(0), read(1), read(1)]);
        assert_eq!(report.summary(), "2 versions across 4 files");
    }
}
