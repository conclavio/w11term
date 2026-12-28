use super::Target;
use anyhow::{Context, Result, bail, ensure};
use russh::{Channel, ChannelMsg, Sig, client};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{oneshot, watch},
    time::{Instant, MissedTickBehavior},
};

mod owner;
mod pause;
mod project;

const START_TIMEOUT: Duration = Duration::from_secs(7);
const STOP_TIMEOUT: Duration = Duration::from_millis(500);
const PUBLISH_INTERVAL: Duration = Duration::from_millis(200);
const MAX_INPUT_PER_SECOND: usize = 1024 * 1024;
const MAX_LINE: usize = 16 * 1024;
const MAX_LINES: usize = 2_000;
const MAX_TEXT: usize = 256 * 1024;
const MAX_DIAGNOSTIC: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogFollowState {
    Starting,
    Following,
    Ended,
    Failed(String),
}

#[derive(Clone)]
pub struct LogFollowSnapshot {
    /// Zero-based offset of the first retained line in this follow session.
    pub first: usize,
    pub lines: Arc<[Arc<str>]>,
    pub shortened: bool,
}

#[derive(Clone)]
pub struct LogFollowUpdate {
    pub state: LogFollowState,
    pub snapshot: Option<LogFollowSnapshot>,
    /// Per-container state in the order requested by the project log view.
    pub sources: Option<Arc<[LogFollowState]>>,
}

/// Dropping a follow request stops its sibling SSH channels.
pub struct LogFollow {
    _cancel: oneshot::Sender<()>,
    owner: Option<owner::Owner>,
    updates: watch::Receiver<LogFollowUpdate>,
    pause: watch::Sender<Option<Arc<pause::Rule>>>,
}

#[derive(Clone, Copy)]
enum FollowMode {
    Text { combined: bool },
    NewEntries { docker: bool },
    DockerEvents,
}

impl LogFollow {
    /// Transfer all channels in this follow to another open shell of
    /// the same authenticated connection. Never opens a channel.
    pub fn move_to_sibling(&self, target: Target) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|owner| owner.transfer(target.link.transport_id(), target.lease))
    }

    pub fn poll(&mut self) -> Option<LogFollowUpdate> {
        match self.updates.has_changed() {
            Ok(false) => None,
            Ok(true) => Some(self.updates.borrow_and_update().clone()),
            Err(_) => {
                let mut last = self.updates.borrow_and_update().clone();
                if matches!(
                    last.state,
                    LogFollowState::Starting | LogFollowState::Following
                ) {
                    last.state =
                        LogFollowState::Failed("The log follower stopped unexpectedly".into());
                }
                Some(last)
            }
        }
    }
}

impl Target {
    pub(super) fn follow_log(
        self,
        operation: &'static str,
        command: String,
        combined: bool,
    ) -> LogFollow {
        self.follow_stream(operation, command, FollowMode::Text { combined }, None)
    }

    pub(super) fn follow_docker_events(
        self,
        operation: &'static str,
        command: String,
    ) -> LogFollow {
        self.follow_stream(operation, command, FollowMode::DockerEvents, None)
    }

    fn follow_stream(
        self,
        operation: &'static str,
        command: String,
        mode: FollowMode,
        group: Option<(&owner::Owner, Arc<Mutex<Rate>>)>,
    ) -> LogFollow {
        let (mut follow, canceled, mut output) = Output::channel();
        let mut control = owner::Control::new(canceled);
        let rate = if let Some((owner, rate)) = group {
            control.observe(owner);
            Some(rate)
        } else {
            follow.owner = Some(control.track(self.link.transport_id(), self.lease.clone()));
            None
        };
        super::super::NETWORK.spawn(async move {
            let result = self
                .run_follow(operation, command, mode, control, &mut output, rate)
                .await;
            let state = match result {
                Ok(()) => LogFollowState::Ended,
                Err(error) => LogFollowState::Failed(format!("{error:#}")),
            };
            output.publish(Some(state));
        });
        follow
    }

    async fn run_follow(
        self,
        operation: &'static str,
        command: String,
        mode: FollowMode,
        control: owner::Control,
        output: &mut Output,
        rate: Option<Arc<Mutex<Rate>>>,
    ) -> Result<()> {
        let Self { link, lease, .. } = self;
        // A verified handoff can happen while the channel is still opening.
        // Use the same cancellation future throughout the request.
        let stopped = control.stopped(lease);
        tokio::pin!(stopped);
        let deadline = Instant::now() + START_TIMEOUT;
        let mut session = tokio::select! {
            biased;
            result = &mut stopped => return result,
            // The shared opener closes a channel if the peer confirms it after this request ends.
            opened = tokio::time::timeout_at(deadline, link.open_shell()) => {
                opened.with_context(|| format!("Opening SSH channel for {operation} timed out"))??
            }
        };
        let channel = session.channel();
        let (interrupted, result) = tokio::select! {
            biased;
            result = &mut stopped => (true, result),
            result = stream(channel, operation, command, mode, deadline, output, rate.as_deref()) => (false, result),
        };
        if interrupted || result.is_err() {
            // Stop a quiet server-side process as well as retiring the SSH channel.
            let _ = tokio::time::timeout(STOP_TIMEOUT, channel.signal(Sig::TERM)).await;
        }
        // The session guard sends close when it is dropped.
        result
    }
}

async fn stream(
    channel: &mut Channel<client::Msg>,
    operation: &str,
    command: String,
    mode: FollowMode,
    start_deadline: Instant,
    output: &mut Output,
    shared_rate: Option<&Mutex<Rate>>,
) -> Result<()> {
    tokio::time::timeout_at(start_deadline, channel.exec(true, command))
        .await
        .with_context(|| format!("Starting {operation} follow timed out"))??;
    let mut tick = tokio::time::interval(PUBLISH_INTERVAL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut started = false;
    let mut exit_status = None;
    let mut eof = false;
    let mut rate = Rate::new();
    let mut stdout = LineBuffer {
        json_lines: matches!(mode, FollowMode::DockerEvents),
        ..LineBuffer::default()
    };
    // Project streams show timestamped Docker stderr as log data. Untimestamped
    // CLI diagnostics are reported through that container's follow status.
    let mut stderr = LineBuffer {
        require_timestamp: shared_rate.is_some()
            || matches!(mode, FollowMode::NewEntries { docker: true }),
        ..LineBuffer::default()
    };
    let mut diagnostic = Vec::new();
    loop {
        let message = tokio::select! {
            biased;
            _ = tokio::time::sleep_until(start_deadline), if !started => bail!("Starting {operation} follow timed out"),
            _ = tick.tick() => {
                output.publish(None);
                continue;
            }
            message = channel.wait() => message,
        };
        match message {
            Some(ChannelMsg::Success) if !started => {
                started = true;
                output.publish(Some(LogFollowState::Following));
            }
            Some(ChannelMsg::Data { data }) => {
                rate.consume(shared_rate, data.len())?;
                stdout.input(&data, &mut output.tail);
            }
            Some(ChannelMsg::ExtendedData { data, .. }) => {
                rate.consume(shared_rate, data.len())?;
                diagnostic
                    .extend_from_slice(&data[..data.len().min(MAX_DIAGNOSTIC - diagnostic.len())]);
                if matches!(
                    mode,
                    FollowMode::Text { combined: true } | FollowMode::NewEntries { docker: true }
                ) {
                    stderr.input(&data, &mut output.tail);
                }
            }
            Some(ChannelMsg::Failure) => {
                bail!("The server rejected the SSH exec request for {operation} follow")
            }
            Some(ChannelMsg::ExitStatus {
                exit_status: status,
            }) => exit_status = Some(status),
            Some(ChannelMsg::Eof) => eof = true,
            Some(ChannelMsg::Close) | None => break,
            _ => {}
        }
        if eof && exit_status.is_some() {
            break;
        }
    }
    stdout.complete(&mut output.tail);
    stderr.complete(&mut output.tail);
    let status = exit_status
        .with_context(|| format!("{operation} follow channel closed without a status"))?;
    check_exit(mode, operation, status, &diagnostic)
}

fn check_exit(mode: FollowMode, operation: &str, status: u32, diagnostic: &[u8]) -> Result<()> {
    if status == 0 {
        return Ok(());
    }
    let message = String::from_utf8_lossy(diagnostic);
    // Only the events feed has a dedicated Docker diagnostic stream.
    // Container logs can include application output on stderr.
    if matches!(mode, FollowMode::DockerEvents)
        && let Some(hint) = super::docker::availability_hint(Some(status), &message)
    {
        bail!("{hint} ({operation}, exit {status})");
    }
    let message = message.trim();
    if message.is_empty() {
        bail!("{operation} follow failed (exit {status})");
    }
    bail!("{operation} follow failed (exit {status}). {message}")
}

struct Rate {
    window: Instant,
    bytes: usize,
}

impl Rate {
    fn new() -> Self {
        Self {
            window: Instant::now(),
            bytes: 0,
        }
    }

    fn consume(&mut self, shared: Option<&Mutex<Self>>, input: usize) -> Result<()> {
        match shared {
            Some(shared) => shared.lock().expect("live log rate lock").charge(input),
            None => self.charge(input),
        }
    }

    fn charge(&mut self, input: usize) -> Result<()> {
        if self.window.elapsed() >= Duration::from_secs(1) {
            *self = Self::new();
        }
        ensure!(
            input <= MAX_INPUT_PER_SECOND - self.bytes,
            "Log follow stopped after exceeding 1 MiB of SSH output in one second"
        );
        self.bytes += input;
        Ok(())
    }
}

struct Output {
    sender: watch::Sender<LogFollowUpdate>,
    tail: Tail,
    last_count: usize,
}

impl Output {
    fn channel() -> (LogFollow, oneshot::Receiver<()>, Self) {
        let (cancel, canceled) = oneshot::channel();
        let (pause, observer) = watch::channel(None);
        let (sender, updates) = watch::channel(LogFollowUpdate {
            state: LogFollowState::Starting,
            snapshot: None,
            sources: None,
        });
        let mut output = Self::new(sender);
        output.tail.observer = Some(observer);
        (
            LogFollow {
                _cancel: cancel,
                owner: None,
                updates,
                pause,
            },
            canceled,
            output,
        )
    }

    fn new(sender: watch::Sender<LogFollowUpdate>) -> Self {
        Self {
            sender,
            tail: Tail::default(),
            last_count: 0,
        }
    }

    fn publish(&mut self, state: Option<LogFollowState>) {
        self.publish_sources(state, None);
    }

    fn publish_sources(
        &mut self,
        state: Option<LogFollowState>,
        sources: Option<Arc<[LogFollowState]>>,
    ) {
        if state.is_none() && sources.is_none() && self.last_count == self.tail.count() {
            return;
        }
        self.sender.send_modify(|update| {
            if let Some(state) = state {
                update.state = state;
            }
            if let Some(sources) = sources {
                update.sources = Some(sources);
            }
            if self.last_count != self.tail.count() {
                update.snapshot = Some(self.tail.snapshot());
                self.last_count = self.tail.count();
            }
        });
    }
}

#[derive(Default)]
struct LineBuffer {
    bytes: Vec<u8>,
    shortened: bool,
    require_timestamp: bool,
    json_lines: bool,
}

impl LineBuffer {
    fn input(&mut self, data: &[u8], tail: &mut Tail) {
        for part in data.split_inclusive(|&byte| byte == b'\n') {
            let (line, newline) = part
                .strip_suffix(b"\n")
                .map_or((part, false), |line| (line, true));
            let count = line.len().min(MAX_LINE - self.bytes.len());
            self.bytes.extend_from_slice(&line[..count]);
            self.shortened |= count != line.len();
            if newline {
                self.push(tail);
            }
        }
    }

    fn complete(&mut self, tail: &mut Tail) {
        if !self.bytes.is_empty() {
            self.push(tail);
        }
    }

    fn push(&mut self, tail: &mut Tail) {
        let line = self.bytes.strip_suffix(b"\r").unwrap_or(&self.bytes);
        if self.json_lines {
            // Structured output is sanitized after decoding. Text escaping here
            // could insert escapes that are invalid within JSON strings.
            match std::str::from_utf8(line) {
                Ok(text) if !self.shortened => tail.push(text.into(), false),
                _ => tail.push(Arc::from(""), true),
            }
        } else if !self.require_timestamp
            || super::log_snapshot::text::leading_timestamp(line).is_some()
        {
            let line = String::from_utf8_lossy(line);
            let mut text = crate::triage_comparison::display_output(&line);
            if self.shortened {
                text.push('…');
            }
            tail.push(text.into(), self.shortened);
        }
        self.bytes.clear();
        self.shortened = false;
    }
}

#[derive(Default)]
struct Tail {
    observer: Option<watch::Receiver<Option<Arc<pause::Rule>>>>,
    lines: VecDeque<Arc<str>>,
    first: usize,
    bytes: usize,
    shortened: bool,
}

impl Tail {
    fn count(&self) -> usize {
        self.first + self.lines.len()
    }

    fn push(&mut self, line: Arc<str>, shortened: bool) {
        let rule = self.observer.as_ref().and_then(|rx| rx.borrow().clone());
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        self.shortened |= shortened;
        while self.lines.len() > MAX_LINES || self.bytes > MAX_TEXT {
            let removed = self
                .lines
                .pop_front()
                .expect("tail contains the appended line");
            self.bytes -= removed.len() + 1;
            self.first += 1;
        }
        if !shortened && let Some(rule) = rule {
            rule.observe(self);
        }
    }

    fn snapshot(&self) -> LogFollowSnapshot {
        LogFollowSnapshot {
            first: self.first,
            lines: self.lines.iter().cloned().collect(),
            shortened: self.shortened,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_event_failures_explain_known_exits_without_misreading_logs() {
        let mode = FollowMode::DockerEvents;
        let operation = "Docker event wait";
        let diagnostic = b"env: 'docker': No such file or directory\nenv: use -[v]S ...";
        let missing = check_exit(mode, operation, 127, diagnostic)
            .unwrap_err()
            .to_string();
        assert!(missing.contains("Docker CLI unavailable"));
        assert!(missing.contains("PATH"));
        assert!(missing.contains("exit 127"));
        assert!(!missing.contains("env:"));
        let denied = b"permission denied";
        assert!(
            check_exit(mode, operation, 1, denied)
                .unwrap_err()
                .to_string()
                .contains("Docker access denied")
        );
        assert!(check_exit(mode, operation, 0, denied).is_ok());
        assert!(
            check_exit(mode, operation, 1, b"unknown flag")
                .unwrap_err()
                .to_string()
                .contains("unknown flag")
        );
        for other in [
            FollowMode::Text { combined: true },
            FollowMode::NewEntries { docker: false },
            FollowMode::NewEntries { docker: true },
        ] {
            let failure = check_exit(other, "SSH log", 1, denied)
                .unwrap_err()
                .to_string();
            assert_eq!(failure, "SSH log follow failed (exit 1). permission denied");
        }
    }

    #[test]
    fn preserves_split_utf8_and_keeps_partial_output_streams_separate() {
        let mut tail = Tail::default();
        let mut stdout = LineBuffer::default();
        let mut stderr = LineBuffer::default();
        stdout.input(&[0xe9, 0x9b], &mut tail);
        stderr.input(b"stderr\n", &mut tail);
        stdout.input(&[0xaa, b'\r', b'\n'], &mut tail);
        stdout.input(b"\nlast", &mut tail);
        stdout.complete(&mut tail);
        assert_eq!(
            tail.lines.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            ["stderr", "雪", "", "last"]
        );
    }

    #[test]
    fn bounds_long_lines_and_retained_text_without_resetting_line_numbers() {
        let mut buffer = LineBuffer::default();
        let mut tail = Tail::default();
        buffer.input(&vec![b'x'; 3 * MAX_LINE], &mut tail);
        buffer.input(b"\n", &mut tail);
        assert_eq!(tail.lines[0].len(), MAX_LINE + '…'.len_utf8());
        assert!(tail.shortened);
        for _ in 0..(MAX_LINES * 2) {
            buffer.input(b"line\n", &mut tail);
        }
        assert_eq!(tail.lines.len(), MAX_LINES);
        assert_eq!(tail.first, MAX_LINES + 1);
        buffer.input(&vec![b'a'; MAX_LINE], &mut tail);
        for _ in 0..24 {
            buffer.input(b"\n", &mut tail);
            buffer.input(&vec![b'a'; MAX_LINE], &mut tail);
        }
        buffer.complete(&mut tail);
        assert!(tail.bytes <= MAX_TEXT);
        assert_eq!(tail.first + tail.lines.len(), 4_026);
    }

    #[test]
    fn input_rate_limit_allows_a_new_window_but_reports_an_overrun() {
        let mut rate = Rate::new();
        assert!(rate.charge(MAX_INPUT_PER_SECOND).is_ok());
        assert!(rate.charge(1).is_err());
        rate.window -= Duration::from_secs(2);
        assert!(rate.charge(7).is_ok());
        assert_eq!(rate.bytes, 7);
    }

    #[test]
    fn json_lines_keep_wire_text_and_mark_invalid_utf8_or_oversized_records() {
        let record = "{\"name\":\"test\u{202e}event\"}";
        let mut tail = Tail::default();
        let mut buffer = LineBuffer {
            json_lines: true,
            ..LineBuffer::default()
        };
        let (start, end) = record.as_bytes().split_at(15);
        buffer.input(start, &mut tail);
        assert!(tail.lines.is_empty());
        buffer.input(end, &mut tail);
        buffer.input(b"\r\n\xff\n", &mut tail);
        buffer.input(&vec![b'a'; MAX_LINE + 1], &mut tail);
        buffer.input(b"\n", &mut tail);
        assert_eq!(
            tail.lines.iter().map(AsRef::as_ref).collect::<Vec<&str>>(),
            [record, "", ""]
        );
        assert!(tail.shortened);
    }
}
