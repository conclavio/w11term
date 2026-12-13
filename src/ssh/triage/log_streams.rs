use super::DiagnosticStdout;
use anyhow::{Context, Result, ensure};
use std::io::SeekFrom;
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufWriter},
};

const BUFFER_BYTES: usize = 64 * 1024;

pub(super) enum Stream {
    Stdout,
    Stderr,
}

pub(super) struct LogStreams<'a> {
    operation: &'a str,
    limit: usize,
    received: usize,
    stdout: PendingLine,
    stderr: PendingLine,
}

impl<'a> LogStreams<'a> {
    pub(super) fn new(operation: &'a str, limit: usize) -> Self {
        Self {
            operation,
            limit,
            received: 0,
            stdout: PendingLine::default(),
            stderr: PendingLine::default(),
        }
    }

    pub(super) async fn write(
        &mut self,
        stream: Stream,
        data: &[u8],
        output: &mut impl DiagnosticStdout,
    ) -> Result<()> {
        self.charge(data.len())?;
        let line = match stream {
            Stream::Stdout => &mut self.stdout,
            Stream::Stderr => &mut self.stderr,
        };
        if let Some(end) = data.iter().rposition(|&byte| byte == b'\n') {
            line.write_to(output).await?;
            output.write(&data[..=end]).await?;
            line.append(&data[end + 1..]).await
        } else {
            line.append(data).await
        }
    }

    pub(super) async fn finish(mut self, output: &mut impl DiagnosticStdout) -> Result<()> {
        // Match live follow's stdout-before-stderr flush for unterminated tails.
        let separator = self.stdout.is_pending() && self.stderr.is_pending();
        self.charge(usize::from(separator))?;
        self.stdout.write_to(output).await?;
        if separator {
            output.write(b"\n").await?;
        }
        self.stderr.write_to(output).await
    }

    fn charge(&mut self, count: usize) -> Result<()> {
        ensure!(
            count <= self.limit - self.received,
            "Remote {} output exceeds its byte limit",
            self.operation
        );
        self.received += count;
        Ok(())
    }
}

#[derive(Default)]
struct PendingLine {
    bytes: Vec<u8>,
    spill: Option<BufWriter<File>>,
}

impl PendingLine {
    fn is_pending(&self) -> bool {
        !self.bytes.is_empty() || self.spill.is_some()
    }

    async fn append(&mut self, data: &[u8]) -> Result<()> {
        if let Some(spill) = &mut self.spill {
            spill
                .write_all(data)
                .await
                .context("Staging an SSH log line")?;
        } else if data.len() <= BUFFER_BYTES - self.bytes.len() {
            self.bytes.extend_from_slice(data);
        } else {
            // Range captures can contain a large single line. Spill only while
            // waiting for its delimiter so the SSH read stays memory bounded.
            let file = tokio::task::spawn_blocking(tempfile::tempfile)
                .await
                .context("Opening SSH log line storage task")?
                .context("Creating local SSH log line storage")?;
            let mut spill = BufWriter::with_capacity(BUFFER_BYTES, File::from_std(file));
            spill
                .write_all(&self.bytes)
                .await
                .context("Staging an SSH log line")?;
            spill
                .write_all(data)
                .await
                .context("Staging an SSH log line")?;
            self.bytes.clear();
            self.spill = Some(spill);
        }
        Ok(())
    }

    async fn write_to(&mut self, output: &mut impl DiagnosticStdout) -> Result<()> {
        if let Some(mut spill) = self.spill.take() {
            spill.flush().await.context("Staging an SSH log line")?;
            let mut file = spill.into_inner();
            file.seek(SeekFrom::Start(0))
                .await
                .context("Rewinding a staged SSH log line")?;
            let mut buffer = vec![0; BUFFER_BYTES];
            loop {
                let count = file
                    .read(&mut buffer)
                    .await
                    .context("Reading a staged SSH log line")?;
                if count == 0 {
                    break;
                }
                output.write(&buffer[..count]).await?;
            }
        } else if !self.bytes.is_empty() {
            output.write(&self.bytes).await?;
            self.bytes.clear();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn emits_completed_records_and_keeps_both_unterminated_tails() {
        let mut output = Vec::new();
        let expected =
            b"first\nstderr whole\r\nstdout \xe9\x9b\xaa\r\nlast stdout\nstderr partial end";
        let mut logs = LogStreams::new("test logs", expected.len());
        logs.write(Stream::Stdout, b"first\nstdout \xe9\x9b", &mut output)
            .await
            .unwrap();
        logs.write(
            Stream::Stderr,
            b"stderr whole\r\nstderr partial",
            &mut output,
        )
        .await
        .unwrap();
        logs.write(Stream::Stdout, b"\xaa\r\nlast stdout", &mut output)
            .await
            .unwrap();
        logs.write(Stream::Stderr, b" end", &mut output)
            .await
            .unwrap();
        assert_eq!(output, b"first\nstderr whole\r\nstdout \xe9\x9b\xaa\r\n");
        logs.finish(&mut output).await.unwrap();
        assert_eq!(output, expected);
    }

    #[tokio::test]
    async fn a_lone_unterminated_tail_does_not_gain_a_newline() {
        for stream in [Stream::Stdout, Stream::Stderr] {
            let mut output = Vec::new();
            let mut logs = LogStreams::new("test logs", 6);
            logs.write(stream, b"\nlast\r", &mut output).await.unwrap();
            logs.finish(&mut output).await.unwrap();
            assert_eq!(output, b"\nlast\r");
        }
    }

    #[tokio::test]
    async fn the_byte_limit_counts_both_streams_and_the_eof_separator() {
        let mut output = Vec::new();
        let mut logs = LogStreams::new("test logs", 6);
        logs.write(Stream::Stdout, b"out", &mut output)
            .await
            .unwrap();
        let error = logs
            .write(Stream::Stderr, b"long", &mut output)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("exceeds its byte limit"));
        logs.write(Stream::Stderr, b"err", &mut output)
            .await
            .unwrap();
        let error = logs.finish(&mut output).await.unwrap_err();
        assert!(error.to_string().contains("exceeds its byte limit"));
        assert!(output.is_empty());
    }

    #[tokio::test]
    async fn only_oversized_unfinished_lines_spill_and_keep_all_bytes() {
        let mut output = Vec::new();
        let record = vec![0xff; BUFFER_BYTES];
        let mut logs = LogStreams::new("test logs", 3 * BUFFER_BYTES);
        let mut complete = record.clone();
        complete.extend_from_slice(b"\r\n");
        logs.write(Stream::Stdout, &complete, &mut output)
            .await
            .unwrap();
        assert!(!logs.stdout.is_pending());
        assert_eq!(output, complete);

        logs.write(Stream::Stdout, &record, &mut output)
            .await
            .unwrap();
        assert!(logs.stdout.spill.is_none());
        logs.write(Stream::Stdout, b" tail", &mut output)
            .await
            .unwrap();
        assert!(logs.stdout.spill.is_some());
        assert!(logs.stdout.bytes.is_empty());
        logs.write(Stream::Stderr, b"ready\n", &mut output)
            .await
            .unwrap();
        assert_eq!(&output[complete.len()..], b"ready\n");
        logs.write(Stream::Stdout, b"\r\nagain", &mut output)
            .await
            .unwrap();
        assert!(logs.stdout.spill.is_none());
        logs.finish(&mut output).await.unwrap();
        let start = complete.len() + b"ready\n".len();
        assert_eq!(&output[start..start + record.len()], record.as_slice());
        assert_eq!(&output[start + record.len()..], b" tail\r\nagain");
    }
}
