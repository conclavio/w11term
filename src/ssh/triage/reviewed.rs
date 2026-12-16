//! Explicitly reviewed SSH execs on the live triage connection. No PTY,
//! prompt injection, retries or command input. Dropping the channel stops
//! collection, but cannot guarantee termination of a remote command.
use super::Target;
use crate::session::ClipboardPaste;
use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::future::join_all;
use russh::ChannelMsg;
use std::{
    collections::VecDeque, future::poll_fn, pin::pin, sync::Arc, task::Poll, time::Duration,
};
use tokio::{
    sync::{oneshot, watch},
    time::{self, Instant},
};

const DEADLINE: Duration = Duration::from_secs(180);
// Reviewed checks are independent of the fixed automatic triage report format.
const MIN_STREAM_BYTES: usize = 16 * 1024;
const MAX_STREAM_BYTES: usize = 1024 * 1024;
const TAIL_BYTES: usize = 2048;
// Up to three leading bytes may belong to a scalar spanning the tail boundary.
const RING_BYTES: usize = TAIL_BYTES + 3;
const STREAM_GAP: &str = "\n[Middle of stream omitted]\n";
const PROGRESS_PERIOD: Duration = Duration::from_millis(100);

/// A preview of the latest output, including bytes beyond a retained prefix.
/// Counters and truncation flags refer to raw received bytes. Each lossy UTF-8
/// tail is at most 2 KiB and still needs escaping before display.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewedProgress {
    pub stdout_bytes: usize,
    pub stderr_bytes: usize,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub stdout_tail: String,
    pub stderr_tail: String,
}

#[derive(Debug)]
pub struct ReviewedCheck {
    /// Client time at the end of this collection, including a partial keep.
    pub collected_unix_ms: u64,
    /// Monotonic collection time including channel setup, independent of siblings.
    pub elapsed_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// True only when an explicit Keep request ended collection early.
    pub partial: bool,
    /// Always None for a partial capture, even if the server sent a status before EOF.
    pub exit_status: Option<u32>,
}

impl ReviewedCheck {
    pub const MAX_GROUP: usize = 3;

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

struct Prepared<'a> {
    command: &'a str,
    capture: Capture,
    keep: oneshot::Receiver<()>,
}

impl<'a> Prepared<'a> {
    fn new(command: &'a str, limit: usize, keep: oneshot::Receiver<()>) -> Result<Self> {
        ReviewedCheck::validate(command)?;
        Ok(Self {
            command,
            capture: Capture::new(limit)?,
            keep,
        })
    }

    fn group(
        commands: &'a [Arc<str>],
        limit: usize,
        keep: Vec<oneshot::Receiver<()>>,
    ) -> Result<Vec<Self>> {
        ensure!(
            (1..=ReviewedCheck::MAX_GROUP).contains(&commands.len()),
            "Choose between one and {} reviewed SSH checks.",
            ReviewedCheck::MAX_GROUP
        );
        ensure!(
            commands.len() == keep.len(),
            "Each reviewed SSH check needs its own collection control."
        );
        // Collect eagerly: a malformed last command must prevent the first exec.
        commands
            .iter()
            .zip(keep)
            .enumerate()
            .map(|(index, (command, signal))| {
                Self::new(command, limit, signal)
                    .with_context(|| format!("Checking SSH command {}", index + 1))
            })
            .collect()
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
        self.run_reviewed_check_with_progress(command, limit, cancelled, |_| {})
    }

    /// Publish changed previews on the worker at most every 100 ms, then
    /// flush any remaining output on completion. The callback must be quick.
    pub fn run_reviewed_check_with_progress(
        &self,
        command: &str,
        limit: usize,
        cancelled: impl Fn() -> bool,
        progress: impl FnMut(ReviewedProgress),
    ) -> Result<ReviewedCheck> {
        let (_, keep) = oneshot::channel();
        self.run_reviewed_check_with_keep(command, limit, cancelled, progress, keep)
    }

    /// Sending on the one-shot ends collection and returns the captured output.
    /// Dropping its sender does nothing. Cancellation still discards the result.
    /// Closing the SSH channel cannot guarantee the remote command has stopped.
    pub fn run_reviewed_check_with_keep(
        &self,
        command: &str,
        limit: usize,
        cancelled: impl Fn() -> bool,
        progress: impl FnMut(ReviewedProgress),
        keep: oneshot::Receiver<()>,
    ) -> Result<ReviewedCheck> {
        let job = Prepared::new(command, limit, keep)?;
        let _busy = self.link.try_lock_diagnostic()?;
        super::super::NETWORK.block_on(self.run_prepared(
            job,
            &cancelled,
            progress,
            Instant::now() + DEADLINE,
        ))
    }

    /// Run one approved group on a worker thread. Each command has its own
    /// channel and per-stream limit. Progress uses zero-based command indices.
    /// A channel failure leaves sibling results intact, in review order.
    pub fn run_reviewed_group(
        &self,
        commands: &[Arc<str>],
        limit: usize,
        cancelled: impl Fn() -> bool,
        progress: impl Fn(usize, ReviewedProgress),
        keep: Vec<oneshot::Receiver<()>>,
    ) -> Result<Vec<Result<ReviewedCheck>>> {
        let jobs = Prepared::group(commands, limit, keep)?;
        // One transport-wide diagnostic reservation covers the whole group.
        // No sibling competes for it, and unrelated captures remain excluded.
        let _busy = self.link.try_lock_diagnostic()?;
        let deadline = Instant::now() + DEADLINE;
        let report = &progress;
        let futures = jobs.into_iter().enumerate().map(|(index, job)| {
            self.run_prepared(
                job,
                &cancelled,
                move |sample| report(index, sample),
                deadline,
            )
        });
        Ok(super::super::NETWORK.block_on(join_all(futures)))
    }

    async fn run_prepared(
        &self,
        job: Prepared<'_>,
        cancelled: &dyn Fn() -> bool,
        progress: impl FnMut(ReviewedProgress),
        deadline: Instant,
    ) -> Result<ReviewedCheck> {
        let Prepared {
            command,
            capture,
            keep,
        } = job;
        let mut guard = Guard {
            lease: self.lease.clone(),
            cancelled,
            deadline,
        };
        let mut session = guard
            .wait_with_keep(self.link.open_session(), Some(&keep))
            .await?
            .context("Opening an SSH channel for the reviewed command")?;
        let channel = session.channel();
        guard
            .wait_with_keep(channel.exec(true, command), Some(&keep))
            .await?
            .context("Queueing the reviewed SSH command")?;
        let sent = "The SSH check was sent. The remote command may still be running";
        guard
            .wait_with_keep(channel.eof(), Some(&keep))
            .await
            .context(sent)?
            .context("Closing stdin for the SSH check")?;
        guard
            .wait(capture.collect(async || channel.wait().await, progress, keep))
            .await
            .context(sent)?
    }
}

struct Guard<'a> {
    lease: watch::Receiver<()>,
    cancelled: &'a dyn Fn() -> bool,
    deadline: Instant,
}

impl Guard<'_> {
    async fn wait<T>(&mut self, operation: impl Future<Output = T>) -> Result<T> {
        self.wait_with_keep(operation, None).await
    }

    async fn wait_with_keep<T>(
        &mut self,
        operation: impl Future<Output = T>,
        keep: Option<&oneshot::Receiver<()>>,
    ) -> Result<T> {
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
            // Another channel may already have output when the user keeps
            // the group. Avoid dispatching a late command after that request.
            // A sender dropped without a signal is still empty.
            if keep.is_some_and(|signal| !signal.is_empty()) {
                return Poll::Ready(Err(anyhow!("No SSH output to keep.")));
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

#[derive(Default)]
struct Output {
    received: usize,
    prefix: Vec<u8>,
    overflow: VecDeque<u8>,
}

impl Output {
    fn push(&mut self, data: &[u8], limit: usize) {
        self.received += data.len();
        let keep = data.len().min(limit - self.prefix.len());
        self.prefix.extend_from_slice(&data[..keep]);
        if keep == data.len() {
            return;
        }
        // Before overflow the prefix doubles as the tail. Once full, keep
        // a fixed-size ring so single-byte packets never shift a whole tail.
        if self.overflow.is_empty() {
            self.overflow = VecDeque::from(self.prefix[limit - RING_BYTES..].to_vec());
        }
        let newest = &data[keep.max(data.len().saturating_sub(RING_BYTES))..];
        self.overflow.drain(..newest.len());
        self.overflow.extend(newest);
    }

    fn truncated(&self) -> bool {
        self.received > self.prefix.len()
    }

    fn tail(&mut self) -> String {
        let recent = if self.overflow.is_empty() {
            &self.prefix[self.prefix.len().saturating_sub(RING_BYTES)..]
        } else {
            self.overflow.make_contiguous()
        };
        let decoded = String::from_utf8_lossy(recent);
        let start = decoded.len().saturating_sub(TAIL_BYTES);
        decoded[decoded.ceil_char_boundary(start)..].to_owned()
    }

    fn finish(mut self, limit: usize) -> (String, bool) {
        // Keep the last lines the user saw during collection, including a
        // diagnostic after a large table. The marker and tail share the
        // original per-stream budget. Never join two fragments as one line.
        let recent = self.truncated().then(|| self.tail());
        let decoded = String::from_utf8_lossy(&self.prefix);
        if recent.is_none() && decoded.len() <= limit {
            return (decoded.into_owned(), false);
        }
        // Invalid UTF-8 can exceed the text limit even without raw overflow.
        let tail = recent
            .as_deref()
            .unwrap_or_else(|| &decoded[decoded.ceil_char_boundary(decoded.len() - TAIL_BYTES)..]);
        let end = decoded.floor_char_boundary(limit - STREAM_GAP.len() - tail.len());
        let mut result = String::with_capacity(limit);
        result.push_str(&decoded[..end]);
        result.push_str(STREAM_GAP);
        result.push_str(tail);
        (result, true)
    }
}

struct Capture {
    started: Instant,
    limit: usize,
    stdout: Output,
    stderr: Output,
    eof: bool,
    exited: bool,
    exit_status: Option<u32>,
}

impl Capture {
    fn new(limit: usize) -> Result<Self> {
        ensure!(
            (MIN_STREAM_BYTES..=MAX_STREAM_BYTES).contains(&limit),
            "Choose between 16 KiB and 1 MiB per SSH output stream."
        );
        Ok(Self {
            started: Instant::now(),
            limit,
            stdout: Output::default(),
            stderr: Output::default(),
            eof: false,
            exited: false,
            exit_status: None,
        })
    }

    async fn collect(
        mut self,
        next: impl AsyncFnMut() -> Option<ChannelMsg>,
        progress: impl FnMut(ReviewedProgress),
        keep: oneshot::Receiver<()>,
    ) -> Result<ReviewedCheck> {
        // The outer Guard checks lease, cancellation and deadline first. Keep
        // can wake an idle read, but a dropped sender only disables its branch.
        // The read borrows the sole capture so stopping it never copies output.
        let partial = tokio::select! {
            biased;
            Ok(()) = keep => true,
            result = self.read(next, progress) => {
                result?;
                false
            }
        };
        ensure!(
            !partial || self.received() != 0,
            "No SSH output to keep. The remote command may still be running."
        );
        Ok(self.finish(partial))
    }

    async fn read(
        &mut self,
        mut next: impl AsyncFnMut() -> Option<ChannelMsg>,
        mut progress: impl FnMut(ReviewedProgress),
    ) -> Result<()> {
        let mut timer = time::interval_at(Instant::now() + PROGRESS_PERIOD, PROGRESS_PERIOD);
        timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        let mut published = 0;
        loop {
            // Keep a pending read alive across timer ticks. A single message
            // followed by a quiet command must still reach the preview.
            let mut read = pin!(next());
            let message = loop {
                tokio::select! {
                    biased;
                    _ = timer.tick() => self.publish(&mut published, &mut progress),
                    message = &mut read => break message,
                }
            };
            let Some(message) = message else { break };
            if self.push(message)? {
                break;
            }
        }
        self.publish(&mut published, &mut progress);
        Ok(())
    }

    fn received(&self) -> usize {
        self.stdout.received + self.stderr.received
    }

    fn publish(&mut self, published: &mut usize, progress: &mut impl FnMut(ReviewedProgress)) {
        if *published != self.received() {
            *published = self.received();
            progress(ReviewedProgress {
                stdout_bytes: self.stdout.received,
                stderr_bytes: self.stderr.received,
                stdout_truncated: self.stdout.truncated(),
                stderr_truncated: self.stderr.truncated(),
                stdout_tail: self.stdout.tail(),
                stderr_tail: self.stderr.tail(),
            });
        }
    }

    fn push(&mut self, message: ChannelMsg) -> Result<bool> {
        match message {
            ChannelMsg::Data { data } => self.stdout.push(&data, self.limit),
            ChannelMsg::ExtendedData { data, .. } => self.stderr.push(&data, self.limit),
            ChannelMsg::Failure => bail!("The server rejected the reviewed SSH command"),
            ChannelMsg::Close => return Ok(true),
            ChannelMsg::Eof => self.eof = true,
            ChannelMsg::ExitStatus { exit_status } => {
                self.exit_status = Some(exit_status);
                self.exited = true;
            }
            ChannelMsg::ExitSignal { .. } => self.exited = true,
            _ => {}
        }
        // Allow another two streams' worth of overflow for a late error and
        // exit status, without draining an endless stream until the deadline.
        Ok((self.eof && self.exited) || self.received() > 4 * self.limit)
    }

    fn finish(self, partial: bool) -> ReviewedCheck {
        // Stamp each channel here. The caller waits for the slowest sibling
        // before returning the whole group to the UI in review order.
        let elapsed_ms = self.started.elapsed().as_millis() as u64;
        let collected_unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let (stdout, stdout_truncated) = self.stdout.finish(self.limit);
        let (stderr, stderr_truncated) = self.stderr.finish(self.limit);
        ReviewedCheck {
            collected_unix_ms,
            elapsed_ms,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
            partial,
            exit_status: if partial { None } else { self.exit_status },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, future::pending};

    #[test]
    fn all_commands_and_matching_controls_are_required_before_group_dispatch() {
        let signals = |n| (0..n).map(|_| oneshot::channel().1).collect::<Vec<_>>();
        let mut commands = ["first", "second", "third", "fourth"].map(Arc::<str>::from);
        for len in [0, 4] {
            assert!(Prepared::group(&commands[..len], MIN_STREAM_BYTES, signals(len)).is_err());
        }
        for len in 1..=ReviewedCheck::MAX_GROUP {
            let jobs = Prepared::group(&commands[..len], MAX_STREAM_BYTES, signals(len)).unwrap();
            assert_eq!(jobs.len(), len);
            for (job, command) in jobs.iter().zip(&commands) {
                assert_eq!(job.command, &**command);
                assert_eq!(job.capture.limit, MAX_STREAM_BYTES);
            }
            for wrong in [len - 1, len + 1] {
                assert!(
                    Prepared::group(&commands[..len], MIN_STREAM_BYTES, signals(wrong)).is_err()
                );
            }
        }
        assert!(Prepared::group(&commands[..3], MAX_STREAM_BYTES + 1, signals(3)).is_err());
        commands[2] = "hidden\u{202e}direction".into();
        let error = Prepared::group(&commands[..3], MIN_STREAM_BYTES, signals(3))
            .err()
            .unwrap();
        assert!(error.to_string().contains("command 3"));
    }

    #[tokio::test(start_paused = true)]
    async fn keep_during_setup_preempts_late_dispatch_but_dropping_the_sender_does_not() {
        let (_tx, lease) = watch::channel(());
        let mut guard = Guard {
            lease,
            cancelled: &|| false,
            deadline: Instant::now() + DEADLINE,
        };
        let (sender, keep) = oneshot::channel();
        let opening = guard.wait_with_keep(pending::<()>(), Some(&keep));
        let (result, ()) = tokio::join!(opening, async {
            time::sleep(Duration::from_millis(10)).await;
            sender.send(()).unwrap();
        });
        assert!(result.unwrap_err().to_string().contains("No SSH output"));
        let queued: Result<()> = guard
            .wait_with_keep(async { panic!("sent after Keep") }, Some(&keep))
            .await;
        assert!(queued.is_err());
        let (sender, keep) = oneshot::channel();
        drop(sender);
        guard.wait_with_keep(async {}, Some(&keep)).await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn group_keep_preserves_completed_and_partial_siblings_when_one_has_no_output() {
        let commands = ["slow", "quiet", "fast"].map(Arc::<str>::from);
        let (senders, signals): (Vec<_>, Vec<_>) =
            commands.iter().map(|_| oneshot::channel()).unzip();
        let jobs = Prepared::group(&commands, MIN_STREAM_BYTES, signals).unwrap();
        let group = join_all(jobs.into_iter().map(|mut job| async move {
            if job.command != "quiet" {
                job.capture.push(ChannelMsg::Data {
                    data: job.command.as_bytes().to_vec().into(),
                })?;
            }
            job.capture
                .collect(
                    async || {
                        if job.command == "fast" {
                            Some(ChannelMsg::Close)
                        } else {
                            pending().await
                        }
                    },
                    |_| {},
                    job.keep,
                )
                .await
        }));
        let (checks, ()) = tokio::join!(group, async {
            time::sleep(PROGRESS_PERIOD).await;
            for sender in senders {
                let _ = sender.send(());
            }
        });
        let mut results = checks.into_iter();
        let partial = results.next().unwrap().unwrap();
        assert!(partial.partial);
        assert_eq!(partial.stdout, "slow");
        let empty = results.next().unwrap().unwrap_err();
        assert!(empty.to_string().contains("No SSH output"));
        let complete = results.next().unwrap().unwrap();
        assert!(!complete.partial);
        assert_eq!(complete.stdout, "fast");
        assert_eq!(complete.elapsed_ms, 0);
        assert!(partial.elapsed_ms >= PROGRESS_PERIOD.as_millis() as u64);
        assert!(complete.collected_unix_ms > 0 && partial.collected_unix_ms > 0);
    }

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
            let result = capture.finish(false);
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
            let result = capture.finish(false);
            assert_eq!(result.stdout.len(), limit);
            assert_eq!(result.stderr.len(), limit);
            assert!(result.stdout_truncated && !result.stderr_truncated);
            assert_eq!(result.exit_status, Some(7));
        }
    }

    #[test]
    fn oversized_streams_keep_the_end_within_the_reviewed_limit_even_for_split_utf8() {
        let limit = MIN_STREAM_BYTES;
        let ascii = "a".repeat(limit);
        for (text, truncated) in [
            (ascii.clone(), false),
            (ascii + "!", true),
            ("雪".repeat(limit / 3) + "🙂", true),
            (
                "a".repeat(limit) + "drop this" + &"雪".repeat(750) + "finished",
                true,
            ),
        ] {
            for size in [1, 17, limit * 2] {
                let mut stream = Output::default();
                for packet in text.as_bytes().chunks(size) {
                    stream.push(packet, limit);
                }
                let preview = stream.tail();
                let (saved, cut) = stream.finish(limit);
                assert_eq!(cut, truncated);
                assert!(saved.len() <= limit);
                assert!(saved.ends_with(&preview));
                assert!(!saved.contains('�') && !saved.contains("drop this"));
                if cut {
                    let (first, last) = saved.split_once(STREAM_GAP).unwrap();
                    assert!(text.starts_with(first) && text.ends_with(last));
                    assert_eq!(last, preview);
                } else {
                    assert_eq!(saved, text);
                }
            }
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
        assert!(!capture.stdout.truncated());
        assert!(!capture.push(stdout(1)).unwrap());
        assert!(capture.stdout.truncated());
        assert!(
            !capture
                .push(ChannelMsg::ExtendedData {
                    ext: 1,
                    data: vec![0xff; limit].into(),
                })
                .unwrap()
        );
        assert!(capture.push(stdout(2 * limit)).unwrap());
        let result = capture.finish(false);
        assert_eq!(result.stdout.len(), limit);
        let (first, last) = result.stderr.split_once(STREAM_GAP).unwrap();
        assert!(
            first
                .chars()
                .chain(last.chars())
                .all(|c| c == char::REPLACEMENT_CHARACTER)
        );
        assert!((limit - 2..=limit).contains(&result.stderr.len()));
        assert!(result.stdout_truncated && result.stderr_truncated);
        assert_eq!(result.exit_status, None);
        let mut closed = Capture::new(limit).unwrap();
        assert!(closed.push(ChannelMsg::Close).unwrap());
        assert_eq!(closed.finish(false).exit_status, None);
        assert!(
            Capture::new(limit)
                .unwrap()
                .push(ChannelMsg::Failure)
                .is_err()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn quiet_commands_publish_once_while_waiting_then_flush_the_last_change() {
        let (tx, mut incoming) = tokio::sync::mpsc::unbounded_channel();
        let (report, mut samples) = tokio::sync::mpsc::unbounded_channel();
        let worker = Capture::new(MIN_STREAM_BYTES).unwrap().collect(
            async || incoming.recv().await,
            |sample| report.send(sample).unwrap(),
            oneshot::channel().1,
        );
        let remote = async {
            tx.send(ChannelMsg::Data {
                data: b"waiting".to_vec().into(),
            })
            .unwrap();
            let sample = time::timeout(PROGRESS_PERIOD * 4, samples.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(sample.stdout_tail, "waiting");
            assert_eq!(sample.stdout_bytes, 7);
            time::sleep(PROGRESS_PERIOD * 3).await;
            assert!(samples.try_recv().is_err());
            tx.send(ChannelMsg::ExtendedData {
                ext: 1,
                data: b"done".to_vec().into(),
            })
            .unwrap();
            tx.send(ChannelMsg::Close).unwrap();
        };
        let (result, ()) = tokio::join!(worker, remote);
        let sample = samples.try_recv().unwrap();
        assert_eq!(sample.stdout_tail, "waiting");
        assert_eq!(sample.stderr_tail, "done");
        assert_eq!(sample.stderr_bytes, 4);
        assert!(samples.try_recv().is_err());
        assert_eq!(result.unwrap().stderr, "done");
    }

    #[tokio::test(start_paused = true)]
    async fn small_packets_coalesce_and_live_tails_move_past_retained_prefixes() {
        let limit = MIN_STREAM_BYTES;
        let text = "雪".repeat(TAIL_BYTES);
        let mut messages = [
            ChannelMsg::Data {
                data: vec![b'x'; limit].into(),
            },
            ChannelMsg::ExtendedData {
                ext: 1,
                data: vec![0xff; limit + 12].into(),
            },
        ]
        .into_iter()
        .chain(text.bytes().map(|byte| ChannelMsg::Data {
            data: vec![byte].into(),
        }));
        let mut samples = Vec::new();
        let result = Capture::new(limit)
            .unwrap()
            .collect(
                async || messages.next(),
                |sample| samples.push(sample),
                oneshot::channel().1,
            )
            .await
            .unwrap();
        assert_eq!(samples.len(), 1);
        let sample = &samples[0];
        assert_eq!(sample.stdout_bytes, limit + text.len());
        assert_eq!(sample.stderr_bytes, limit + 12);
        assert!(sample.stdout_truncated && sample.stderr_truncated);
        assert_eq!(sample.stdout_tail, "雪".repeat(TAIL_BYTES / 3));
        assert_eq!(sample.stderr_tail, "�".repeat(TAIL_BYTES / 3));
        assert!(result.stdout.starts_with('x') && result.stdout.ends_with(&sample.stdout_tail));
        assert!(result.stderr.ends_with(&sample.stderr_tail));
        assert!(result.stdout.contains(STREAM_GAP) && result.stderr.contains(STREAM_GAP));
        assert!(result.stdout_truncated && result.stderr_truncated);
    }

    #[tokio::test(start_paused = true)]
    async fn keep_wakes_a_quiet_read_and_returns_both_ends_without_an_early_exit_code() {
        let limit = MIN_STREAM_BYTES;
        let mut capture = Capture::new(limit).unwrap();
        for message in [
            ChannelMsg::Data {
                data: vec![b'x'; limit].into(),
            },
            ChannelMsg::Data {
                data: b"last diagnostic".to_vec().into(),
            },
            ChannelMsg::ExtendedData {
                ext: 1,
                data: vec![0xe9, 0x9b].into(),
            },
            ChannelMsg::ExtendedData {
                ext: 1,
                data: vec![0xaa].into(),
            },
            ChannelMsg::ExitStatus { exit_status: 0 },
        ] {
            assert!(!capture.push(message).unwrap());
        }
        let (sender, keep) = oneshot::channel();
        let mut samples = Vec::new();
        let worker = capture.collect(async || pending().await, |s| samples.push(s), keep);
        let request = async {
            time::sleep(PROGRESS_PERIOD + Duration::from_millis(25)).await;
            sender.send(()).unwrap();
        };
        let (result, ()) =
            time::timeout(PROGRESS_PERIOD * 3, async { tokio::join!(worker, request) })
                .await
                .unwrap();
        assert_eq!(samples.len(), 1);
        assert!(samples[0].stdout_tail.ends_with("last diagnostic"));
        let check = result.unwrap();
        assert!(check.partial);
        assert_eq!(check.exit_status, None);
        assert!(check.stdout.ends_with(&samples[0].stdout_tail));
        assert_eq!(check.stdout.len(), limit);
        assert_eq!(check.stderr, "雪");
        assert!(check.stdout_truncated && !check.stderr_truncated);
    }

    #[tokio::test(start_paused = true)]
    async fn keep_needs_bytes_and_only_an_explicit_signal_wins_over_ready_eof() {
        let (sender, keep) = oneshot::channel();
        sender.send(()).unwrap();
        let empty = Capture::new(MIN_STREAM_BYTES)
            .unwrap()
            .collect(async || None, |_| {}, keep)
            .await;
        assert!(empty.unwrap_err().to_string().contains("No SSH output"));

        for explicit in [false, true] {
            let mut capture = Capture::new(MIN_STREAM_BYTES).unwrap();
            capture
                .push(ChannelMsg::ExtendedData {
                    ext: 1,
                    data: b"diagnostic".to_vec().into(),
                })
                .unwrap();
            capture
                .push(ChannelMsg::ExitStatus { exit_status: 0 })
                .unwrap();
            let (sender, keep) = oneshot::channel();
            if explicit {
                sender.send(()).unwrap();
            } else {
                drop(sender);
            }
            let check = capture
                .collect(async || Some(ChannelMsg::Eof), |_| {}, keep)
                .await
                .unwrap();
            assert_eq!(check.partial, explicit);
            assert_eq!(check.exit_status, (!explicit).then_some(0));
            assert_eq!(check.stderr, "diagnostic");
            assert!(check.stdout.is_empty());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn cancellation_stale_lease_and_deadline_preempt_a_ready_keep() {
        for (cancel, stale, expected) in [
            (true, false, "Stopped"),
            (false, true, "changed"),
            (false, false, "deadline"),
        ] {
            let (tx, lease) = watch::channel(());
            if stale {
                tx.send_replace(());
            }
            let mut guard = Guard {
                lease,
                cancelled: &|| cancel,
                deadline: if cancel || stale {
                    Instant::now() + DEADLINE
                } else {
                    Instant::now()
                },
            };
            let mut capture = Capture::new(MIN_STREAM_BYTES).unwrap();
            capture
                .push(ChannelMsg::Data {
                    data: b"private".to_vec().into(),
                })
                .unwrap();
            let (sender, keep) = oneshot::channel();
            sender.send(()).unwrap();
            let result = guard
                .wait(capture.collect(async || None, |_| {}, keep))
                .await;
            assert!(result.unwrap_err().to_string().contains(expected));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn previews_never_repeat_or_outlive_the_connection_lease() {
        let (tx, lease) = watch::channel(());
        let mut guard = Guard {
            lease,
            cancelled: &|| false,
            deadline: Instant::now() + DEADLINE,
        };
        let mut capture = Capture::new(MIN_STREAM_BYTES).unwrap();
        capture
            .push(ChannelMsg::Data {
                data: b"one".to_vec().into(),
            })
            .unwrap();
        let mut samples = Vec::new();
        let worker = guard.wait(capture.collect(
            async || pending().await,
            |sample| samples.push(sample),
            oneshot::channel().1,
        ));
        let (result, ()) = tokio::join!(worker, async {
            time::sleep(PROGRESS_PERIOD * 3).await;
            tx.send_replace(());
        });
        assert!(result.unwrap_err().to_string().contains("changed"));
        assert_eq!(samples.len(), 1);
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
