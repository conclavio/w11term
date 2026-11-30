use super::Target;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Datelike, Duration, SecondsFormat, Utc};
use std::fs::File;
use tokio::{
    io::{AsyncWriteExt, BufWriter},
    sync::oneshot,
};

pub const LOG_RANGE_MAX_BYTES: usize = 128 * 1024 * 1024;
const DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// The start is inclusive and the end is exclusive, at whole-second resolution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogRange {
    from: DateTime<Utc>,
    until: DateTime<Utc>,
}

impl LogRange {
    pub fn new(from: DateTime<Utc>, until: DateTime<Utc>) -> Result<Self> {
        ensure!(from < until, "From must be earlier than Before");
        ensure!(
            from.timestamp() >= 0
                && until.year() <= 9999
                && from.timestamp_subsec_nanos() == 0
                && until.timestamp_subsec_nanos() == 0,
            "Use dates from 1970 through 9999 and whole seconds"
        );
        Ok(Self { from, until })
    }

    pub fn bounds(self) -> (DateTime<Utc>, DateTime<Utc>) {
        (self.from, self.until)
    }

    pub(super) fn journal_options(self) -> String {
        // journalctl includes the upper bound and has microsecond precision.
        format!(
            "--since=@{} --until=@{}.999999",
            self.from.timestamp(),
            (self.until - Duration::seconds(1)).timestamp(),
        )
    }

    pub(super) fn docker_options(self) -> String {
        // Do not set --tail. Docker can take the tail before filtering by time.
        format!(
            "--since={} --until={}",
            self.from.to_rfc3339_opts(SecondsFormat::Secs, true),
            (self.until - Duration::nanoseconds(1)).to_rfc3339_opts(SecondsFormat::Nanos, true),
        )
    }
}

impl Target {
    pub(super) fn read_log_range(
        self,
        operation: &'static str,
        command: String,
        cancel: &mut oneshot::Receiver<()>,
        combined: bool,
    ) -> Result<File> {
        let file = tempfile::tempfile().context("Creating local SSH log storage")?;
        super::super::NETWORK.block_on(async {
            let mut output = BufWriter::with_capacity(64 * 1024, tokio::fs::File::from_std(file));
            let read = async {
                self.read_on_connection_into(
                    operation,
                    command,
                    DEADLINE,
                    LOG_RANGE_MAX_BYTES,
                    combined,
                    &mut output,
                )
                .await?;
                output
                    .flush()
                    .await
                    .context("Writing local SSH log storage")?;
                Ok(output.into_inner().into_std().await)
            };
            tokio::select! {
                biased;
                _ = cancel => bail!("{operation} was canceled"),
                result = read => result,
            }
        })
    }
}

impl super::triage::DiagnosticStdout for BufWriter<tokio::fs::File> {
    async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.write_all(bytes)
            .await
            .context("Writing local SSH log storage")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_absolute_half_open_windows_without_a_tail() {
        let range = LogRange::new(
            DateTime::from_timestamp(1_767_225_900, 0).unwrap(),
            DateTime::from_timestamp(1_767_226_200, 0).unwrap(),
        )
        .unwrap();
        assert_eq!(
            range.journal_options(),
            "--since=@1767225900 --until=@1767226199.999999"
        );
        assert_eq!(
            range.docker_options(),
            "--since=2026-01-01T00:05:00Z --until=2026-01-01T00:09:59.999999999Z"
        );
        let (from, until) = range.bounds();
        assert!(LogRange::new(until, from).is_err());
        assert!(LogRange::new(from, from).is_err());
        assert!(LogRange::new(from + Duration::milliseconds(1), until).is_err());
    }
}
