//! One explicitly reviewed SSH exec on the live triage connection. No PTY,
//! prompt injection, retries or command input. Dropping the channel stops
//! collection, but cannot guarantee termination of a remote command.
use super::Target;
use crate::session::ClipboardPaste;
use anyhow::{Context, Result, anyhow, bail, ensure};
use russh::ChannelMsg;
use std::{future::poll_fn, pin::pin, task::Poll, time::Duration};
use tokio::{
    sync::watch,
    time::{self, Instant},
};

const DEADLINE: Duration = Duration::from_secs(180);
// Reviewed checks are independent of the fixed automatic triage report format.
const MIN_STREAM_BYTES: usize = 16 * 1024;
const MAX_STREAM_BYTES: usize = 1024 * 1024;

#[derive(Debug)]
pub struct ReviewedCheck {
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// None if the channel ended or hit the hard limit before an exit status.
    pub exit_status: Option<u32>,
}

impl ReviewedCheck {
    pub fn validate(command: &str) -> Result<()> {
        // Split for validation only. str::lines would hide CR in CRLF pairs.
        // An optional final LF terminates the last line without adding one.
        let mut lines = command.split_terminator('\n');
        ensure!(
            command.len() <= 4096
                && !command.trim().is_empty()
                && lines.clone().count() <= 32
                && lines
                    .all(|line| line.bytes().all(|b| b == b' ')
                        || ClipboardPaste::reviewable_line(line)),
            "Use up to 32 lines and 4096 bytes with LF line breaks and no other controls or hidden formatting."
        );
        Ok(())
    }
}

impl Target {
    /// Run on a worker thread. Send the confirmed bytes exactly once, with
    /// closed stdin and a single deadline covering channel setup and output.
    /// The byte limit applies separately to stdout and stderr.
    pub fn run_reviewed_check(
        &self,
        command: &str,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<ReviewedCheck> {
        ReviewedCheck::validate(command)?;
        let mut capture = Capture::new(limit)?;
        let _busy = self.link.try_lock_diagnostic()?;
        super::super::NETWORK.block_on(async {
            let mut guard = Guard {
                lease: self.lease.clone(),
                cancelled: &cancelled,
                deadline: Instant::now() + DEADLINE,
            };
            let mut session = guard
                .wait(self.link.open_session())
                .await?
                .context("Opening an SSH channel for the reviewed command")?;
            let channel = session.channel();
            guard
                .wait(channel.exec(true, command))
                .await?
                .context("Queueing the reviewed SSH command")?;
            guard
                .wait(async {
                    channel
                        .eof()
                        .await
                        .context("Closing stdin for the SSH check")?;
                    while let Some(message) = channel.wait().await {
                        if capture.push(message)? {
                            break;
                        }
                    }
                    Ok(capture.finish())
                })
                .await
                .context("The SSH check was sent. The remote command may still be running")?
        })
    }
}

struct Guard<'a> {
    lease: watch::Receiver<()>,
    cancelled: &'a dyn Fn() -> bool,
    deadline: Instant,
}

impl Guard<'_> {
    async fn wait<T>(&mut self, operation: impl Future<Output = T>) -> Result<T> {
        let mut operation = pin!(operation);
        let cancelled = self.cancelled;
        let deadline = self.deadline;
        // A callback cannot wake a pending SSH read. Recheck periodically,
        // and before polling the operation even when it is already ready.
        let mut checked = poll_fn(move |cx| {
            if cancelled() {
                return Poll::Ready(Err(anyhow!("Stopped waiting for the SSH check")));
            }
            if Instant::now() >= deadline {
                return Poll::Ready(Err(anyhow!(
                    "The SSH check reached its 180-second deadline"
                )));
            }
            operation.as_mut().poll(cx).map(Ok)
        });
        loop {
            tokio::select! {
                biased;
                _ = self.lease.changed() => bail!("The reviewed SSH connection closed or changed"),
                value = &mut checked => return value,
                _ = time::sleep_until(deadline.min(Instant::now() + Duration::from_millis(50))) => {}
            }
        }
    }
}

struct Capture {
    limit: usize,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    received: usize,
    eof: bool,
    exited: bool,
    exit_status: Option<u32>,
    stdout_truncated: bool,
    stderr_truncated: bool,
}

impl Capture {
    fn new(limit: usize) -> Result<Self> {
        ensure!(
            (MIN_STREAM_BYTES..=MAX_STREAM_BYTES).contains(&limit),
            "Choose between 16 KiB and 1 MiB per SSH output stream."
        );
        Ok(Self {
            limit,
            stdout: Vec::new(),
            stderr: Vec::new(),
            received: 0,
            eof: false,
            exited: false,
            exit_status: None,
            stdout_truncated: false,
            stderr_truncated: false,
        })
    }

    fn push(&mut self, message: ChannelMsg) -> Result<bool> {
        let fragment = match message {
            ChannelMsg::Data { data } => Some((data, &mut self.stdout, &mut self.stdout_truncated)),
            ChannelMsg::ExtendedData { data, .. } => {
                Some((data, &mut self.stderr, &mut self.stderr_truncated))
            }
            ChannelMsg::Failure => bail!("The server rejected the reviewed SSH command"),
            ChannelMsg::Close => return Ok(true),
            ChannelMsg::Eof => {
                self.eof = true;
                None
            }
            ChannelMsg::ExitStatus { exit_status } => {
                self.exit_status = Some(exit_status);
                self.exited = true;
                None
            }
            ChannelMsg::ExitSignal { .. } => {
                self.exited = true;
                None
            }
            _ => None,
        };
        if let Some((data, destination, truncated)) = fragment {
            let keep = data.len().min(self.limit - destination.len());
            destination.extend_from_slice(&data[..keep]);
            *truncated |= data.len() > keep;
            self.received += data.len();
        }
        // Allow another two streams' worth of overflow for a late error and
        // exit status, without draining an endless stream until the deadline.
        Ok((self.eof && self.exited) || self.received > 4 * self.limit)
    }

    fn finish(mut self) -> ReviewedCheck {
        let text = |bytes: &[u8], truncated: &mut bool| {
            let decoded = String::from_utf8_lossy(bytes);
            *truncated |= decoded.len() > self.limit;
            decoded[..decoded.floor_char_boundary(self.limit)].to_string()
        };
        ReviewedCheck {
            stdout: text(&self.stdout, &mut self.stdout_truncated),
            stderr: text(&self.stderr, &mut self.stderr_truncated),
            stdout_truncated: self.stdout_truncated,
            stderr_truncated: self.stderr_truncated,
            exit_status: self.exit_status,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, future::pending};

    #[test]
    fn accepts_reviewed_blocks_with_lf_breaks_and_space_indentation() {
        for command in [
            "printf '%s\\n' 'café' | head -n 2",
            "cat /proc/pressure/cpu\ncat /proc/pressure/memory\ncat /proc/pressure/io",
            "for f in /proc/pressure/*; do\n  cat \"$f\"\n   \n\ndone\n",
            &"x".repeat(4096),
            &"uptime\n".repeat(32),
            &format!("{}\nx", "é".repeat(2047)),
        ] {
            ReviewedCheck::validate(command).unwrap();
        }
    }

    #[test]
    fn rejects_oversized_blocks_and_controls_even_on_otherwise_blank_lines() {
        for command in [
            "",
            " ",
            " \n \n",
            "uptime\r\nid",
            "uptime\r",
            "uptime\n\t\nid",
            "uptime\n\u{200b}\nid",
            "hello\x00",
            "a\u{202e}b",
            "a\u{200b}b",
            "a\u{2028}b",
            "a\u{fe0f}b",
            &"é".repeat(2049),
            &format!("{}\nxx", "é".repeat(2047)),
            &"uptime\n".repeat(33),
            &format!("{}uptime", "\n".repeat(32)),
        ] {
            assert!(ReviewedCheck::validate(command).is_err());
        }
    }

    #[test]
    fn preserves_split_utf8_mixed_streams_and_a_nonzero_exit_in_either_order() {
        for eof_first in [false, true] {
            let mut capture = Capture::new(256 * 1024).unwrap();
            for message in [
                ChannelMsg::Data {
                    data: vec![0xe9, 0x9b].into(),
                },
                ChannelMsg::ExtendedData {
                    ext: 1,
                    data: b"error".to_vec().into(),
                },
                ChannelMsg::Data {
                    data: vec![0xaa].into(),
                },
            ] {
                assert!(!capture.push(message).unwrap());
            }
            let status = ChannelMsg::ExitStatus { exit_status: 7 };
            let [first, second] = if eof_first {
                [ChannelMsg::Eof, status]
            } else {
                [status, ChannelMsg::Eof]
            };
            assert!(!capture.push(first).unwrap());
            assert!(capture.push(second).unwrap());
            let result = capture.finish();
            assert_eq!(result.exit_status, Some(7));
            assert_eq!(result.stdout, "雪");
            assert_eq!(result.stderr, "error");
            assert!(!result.stdout_truncated && !result.stderr_truncated);
        }
    }

    #[test]
    fn invalid_stream_limits_are_rejected_before_dispatch() {
        for limit in [0, MIN_STREAM_BYTES - 1, MAX_STREAM_BYTES + 1, usize::MAX] {
            assert!(Capture::new(limit).is_err());
        }
    }

    #[test]
    fn selected_limits_keep_late_errors_and_exit_status_after_stdout_overflow() {
        for limit in [MIN_STREAM_BYTES, 256 * 1024, MAX_STREAM_BYTES] {
            let mut capture = Capture::new(limit).unwrap();
            for message in [
                ChannelMsg::Data {
                    data: vec![b'x'; 3 * limit].into(),
                },
                ChannelMsg::ExtendedData {
                    ext: 1,
                    data: vec![b'e'; limit].into(),
                },
                ChannelMsg::Eof,
            ] {
                assert!(!capture.push(message).unwrap());
            }
            assert!(
                capture
                    .push(ChannelMsg::ExitStatus { exit_status: 7 })
                    .unwrap()
            );
            let result = capture.finish();
            assert_eq!(result.stdout.len(), limit);
            assert_eq!(result.stderr.len(), limit);
            assert!(result.stdout_truncated && !result.stderr_truncated);
            assert_eq!(result.exit_status, Some(7));
        }
    }

    #[test]
    fn output_and_decoded_size_are_bounded_and_disconnect_is_not_success() {
        let limit = 256 * 1024;
        let mut capture = Capture::new(limit).unwrap();
        let stdout = |n| ChannelMsg::Data {
            data: vec![b'x'; n].into(),
        };
        assert!(!capture.push(stdout(limit)).unwrap());
        assert!(!capture.stdout_truncated);
        assert!(!capture.push(stdout(1)).unwrap());
        assert!(capture.stdout_truncated);
        assert!(
            !capture
                .push(ChannelMsg::ExtendedData {
                    ext: 1,
                    data: vec![0xff; limit].into(),
                })
                .unwrap()
        );
        assert!(capture.push(stdout(2 * limit)).unwrap());
        let result = capture.finish();
        assert_eq!(result.stdout.len(), limit);
        assert_eq!(
            result.stderr.len(),
            limit - limit % char::REPLACEMENT_CHARACTER.len_utf8()
        );
        assert!(result.stdout_truncated && result.stderr_truncated);
        assert_eq!(result.exit_status, None);
        let mut closed = Capture::new(limit).unwrap();
        assert!(closed.push(ChannelMsg::Close).unwrap());
        assert_eq!(closed.finish().exit_status, None);
        assert!(
            Capture::new(limit)
                .unwrap()
                .push(ChannelMsg::Failure)
                .is_err()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stale_or_cancelled_checks_never_poll_a_ready_dispatch() {
        for cancel in [false, true] {
            let (tx, lease) = watch::channel(());
            let mut guard = Guard {
                lease,
                cancelled: &|| cancel,
                deadline: Instant::now() + DEADLINE,
            };
            if !cancel {
                tx.send_replace(());
            }
            let result: Result<()> = guard
                .wait(async { panic!("stale command was queued") })
                .await;
            assert!(result.is_err());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn idle_channel_wakes_for_cancellation_and_open_time_counts_toward_deadline() {
        let (_tx, lease) = watch::channel(());
        let stop = Cell::new(false);
        let mut guard = Guard {
            lease,
            cancelled: &|| stop.get(),
            deadline: Instant::now() + DEADLINE,
        };
        let (result, ()) = tokio::join!(guard.wait(pending::<()>()), async {
            time::sleep(Duration::from_millis(10)).await;
            stop.set(true);
        });
        assert!(result.unwrap_err().to_string().contains("Stopped"));
        stop.set(false);
        time::advance(DEADLINE - Duration::from_millis(100)).await;
        assert!(
            guard
                .wait(pending::<()>())
                .await
                .unwrap_err()
                .to_string()
                .contains("deadline")
        );
    }
}
