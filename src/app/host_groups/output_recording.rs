use super::*;
use anyhow::Context;
use std::{
    fs::File,
    io::{self, BufWriter, Seek, Write},
    path::{Path, PathBuf},
};
use tokio::sync::broadcast::{
    self,
    error::{RecvError, TryRecvError},
};
use w11term::control::{MAX_SSH_GROUP_RECORDING_BYTES, MIN_SSH_GROUP_RECORDING_BYTES};
use w11term::events::{
    GroupRecordingEnd, GroupRecordingMode, GroupRecordingOutcome, GroupRecordingSummary,
    GroupTranscriptLine, GroupTranscriptRecording, GroupTranscriptSnapshot, GroupTranscriptStream,
};

pub(super) mod saved;

const SIZE_NOTICE: &str = "[Recording size limit reached; further output omitted]\r\n";
const FOOTER_NOTICE: &str = "[Some final recording details were omitted at the size limit]\r\n";
const MAX_FOOTER_RESERVE: u64 = 1024 * 1024;

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Picking,
    Writing {
        path: PathBuf,
        worker: watch::Receiver<WriterStatus>,
        recording: Option<GroupTranscriptRecording>,
    },
    Failed(String),
}

pub(super) enum WriterStatus {
    Opening,
    Recording,
    AwaitingOutcomes,
    Finished(Result<bool, String>),
}

pub(super) struct SavedRecording {
    path: PathBuf,
    limit_reached: bool,
}

pub(super) struct ControlRecording {
    path: PathBuf,
    worker: watch::Receiver<WriterStatus>,
}

impl ControlRecording {
    pub(super) fn finished(&self) -> bool {
        matches!(*self.worker.borrow(), WriterStatus::Finished(_))
            || self.worker.has_changed().is_err()
    }

    pub(super) fn snapshot(&self) -> serde_json::Value {
        use serde_json::json;

        let status = self.worker.borrow();
        let (state, error, limit_reached) = match &*status {
            WriterStatus::Finished(Ok(limit_reached)) => ("saved", None, *limit_reached),
            WriterStatus::Finished(Err(error)) => ("failed", Some(error.as_str()), false),
            _ if self.worker.has_changed().is_err() => (
                "failed",
                Some("The file writer stopped unexpectedly"),
                false,
            ),
            WriterStatus::Opening => ("opening", None, false),
            WriterStatus::Recording => ("recording", None, false),
            WriterStatus::AwaitingOutcomes => ("awaiting_outcomes", None, true),
        };
        let mut snapshot =
            json!({ "path": self.path.to_string_lossy(), "state": state, "error": error });
        if limit_reached {
            snapshot["limit_reached"] = json!(true);
        }
        snapshot
    }
}

impl State {
    pub(super) fn control_watcher(&self) -> Option<ControlRecording> {
        let Self::Writing { path, worker, .. } = self else {
            return None;
        };
        Some(ControlRecording {
            path: path.clone(),
            worker: worker.clone(),
        })
    }

    pub(super) fn start(
        path: PathBuf,
        transcript: &GroupTranscript,
        header: String,
        names: BTreeMap<u64, String>,
        mode: GroupRecordingMode,
        max_bytes: u64,
        open: impl FnOnce(&Path) -> anyhow::Result<File> + Send + 'static,
    ) -> Result<Self, String> {
        let (recording, stream) = transcript
            .start_recording(mode)
            .ok_or("This output already has a recorder")?;
        let mut finish_at_settlement = Some(recording.finish_at_settlement_on_limit());
        let (status, worker) = watch::channel(WriterStatus::Opening);
        let destination = path.clone();
        // Keep long-running writes off the bounded Reactor worker pool.
        std::thread::Builder::new()
            .name("w11term group output recorder".into())
            .spawn(move || {
                let result = open(&destination).and_then(|file| {
                    write_file(
                        file,
                        &destination,
                        &header,
                        &names,
                        stream,
                        max_bytes,
                        |stage| {
                            if matches!(stage, WriterStatus::AwaitingOutcomes)
                                && let Some(finish_at_settlement) = finish_at_settlement.take()
                            {
                                finish_at_settlement();
                            }
                            status.send_replace(stage);
                        },
                    )
                });
                status.send_replace(WriterStatus::Finished(
                    result.map_err(|error| format!("{error:#}")),
                ));
            })
            .map_err(|error| format!("Could not start the file writer · {error}"))?;
        Ok(Self::Writing {
            path,
            worker,
            recording: Some(recording),
        })
    }

    pub(super) fn poll(&mut self) -> Option<SavedRecording> {
        let Self::Writing { path, worker, .. } = self else {
            return None;
        };
        let closed = worker.has_changed().is_err();
        let result = match &*worker.borrow() {
            WriterStatus::Finished(result) => {
                Some(result.clone().map(|limit_reached| SavedRecording {
                    path: path.clone(),
                    limit_reached,
                }))
            }
            _ if closed => Some(Err("The file writer stopped unexpectedly".into())),
            _ => None,
        };
        match result? {
            Ok(recording) => {
                *self = Self::Idle;
                Some(recording)
            }
            Err(error) => {
                *self = Self::Failed(error);
                None
            }
        }
    }

    fn status_view(&self) -> View {
        let text = match self {
            Self::Idle => return View::empty(),
            Self::Picking => "Choosing an output file…".into(),
            Self::Writing {
                recording: None, ..
            } => "Finishing the output recording…".into(),
            Self::Writing { path, worker, .. }
                if matches!(*worker.borrow(), WriterStatus::AwaitingOutcomes) =>
            {
                format!(
                    "Recording size limit reached for {}. Waiting for host outcomes.",
                    path.display()
                )
            }
            Self::Writing { path, worker, .. }
                if matches!(*worker.borrow(), WriterStatus::Recording) =>
            {
                format!("Recording live output to {}", path.display())
            }
            Self::Writing { .. } => "Opening the output file…".into(),
            Self::Failed(error) => format!("Could not record live output · {error}"),
        };
        TextBlock::new()
            .text(text)
            .text_wrapping(TextWrapping::Wrap)
            .into()
    }
}

pub struct PreparedFile {
    path: PathBuf,
    file: File,
    max_bytes: u64,
}

impl PreparedFile {
    pub(super) fn open(path: PathBuf) -> anyhow::Result<Self> {
        Self::open_with_limit(path, MAX_SSH_GROUP_RECORDING_BYTES)
    }

    pub(super) fn open_with_limit(path: PathBuf, max_bytes: u64) -> anyhow::Result<Self> {
        anyhow::ensure!(
            (MIN_SSH_GROUP_RECORDING_BYTES..=MAX_SSH_GROUP_RECORDING_BYTES).contains(&max_bytes),
            "Invalid SSH group recording size limit"
        );
        let mut file = create_file(&path)?;
        // If the approved scope changes before dispatch, leave a clear status
        // at the chosen destination. Only a dispatched run replaces it.
        file.write_all(b"[No command was sent]\r\n")
            .context("Preparing the output recording")?;
        Ok(Self {
            path,
            file,
            max_bytes,
        })
    }

    pub(super) fn start(
        mut self,
        transcript: &GroupTranscript,
        header: String,
        names: BTreeMap<u64, String>,
    ) -> Result<State, String> {
        State::start(
            self.path,
            transcript,
            header,
            names,
            GroupRecordingMode::UntilSettled,
            self.max_bytes,
            move |_| {
                self.file
                    .rewind()
                    .context("Starting the output recording")?;
                self.file
                    .set_len(0)
                    .context("Starting the output recording")?;
                Ok(self.file)
            },
        )
    }
}

pub enum Action {
    Pick,
    Picked(Result<Option<PathBuf>, String>),
    Stop,
    Saved(saved::Action),
}

pub(super) fn status_view(
    id: TabId,
    submission: &Submission,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    StackPanel::new().children((
        submission.recording.status_view(),
        submission.saved_recordings.view(id, submission.id, ctx),
    ))
}

fn ready(submission: &Submission) -> bool {
    submission
        .results
        .iter()
        .any(|delivery| matches!(delivery.status, DeliveryStatus::Sent))
        && submission.results.iter().all(|delivery| {
            !matches!(
                delivery.status,
                DeliveryStatus::Queued(_) | DeliveryStatus::Pending(..)
            )
        })
}

pub(super) fn names<'a>(targets: impl Iterator<Item = &'a Target>) -> BTreeMap<u64, String> {
    targets
        .map(|target| (target.pane, target.name.replace(['\r', '\n'], " ")))
        .collect()
}

pub(super) fn button(id: TabId, submission: &Submission, ctx: &ViewContext<TerminalApp>) -> View {
    let run = submission.id;
    match &submission.recording {
        State::Writing { recording, .. } => Button::new()
            .is_enabled(recording.is_some())
            .on_click(ctx.callback(move |_| {
                Message::HostGroup(super::Action::RecordOutput(id, run, Action::Stop))
            }))
            .content("Stop recording"),
        state => Button::new()
            .is_enabled(!matches!(state, State::Picking) && ready(submission))
            .on_click(ctx.callback(move |_| {
                Message::HostGroup(super::Action::RecordOutput(id, run, Action::Pick))
            }))
            .content("Record output…"),
    }
}

struct RecordingWriter<'a, W> {
    file: &'a mut W,
    remaining: u64,
}

impl<W: Write> RecordingWriter<'_, W> {
    fn record(&mut self, text: &str, reserve: u64) -> io::Result<bool> {
        let bytes = text.len() as u64;
        if bytes > self.remaining.saturating_sub(reserve) {
            return Ok(false);
        }
        self.file.write_all(text.as_bytes())?;
        self.remaining -= bytes;
        Ok(true)
    }

    fn required(&mut self, text: &str) -> io::Result<()> {
        if !self.record(text, 0)? {
            return Err(io::Error::other(
                "The recording has no room for its size or end marker",
            ));
        }
        Ok(())
    }
}

fn write_line(
    writer: &mut RecordingWriter<'_, impl Write>,
    names: &BTreeMap<u64, String>,
    line: GroupTranscriptLine,
    reserve: u64,
) -> io::Result<bool> {
    let Some(host) = names.get(&line.pane) else {
        return Ok(true);
    };
    let suffix = if line.shortened {
        " [line shortened]"
    } else {
        ""
    };
    writer.record(&format!("{host} · {}{suffix}\r\n", line.text), reserve)
}

fn write_outcomes(
    writer: &mut RecordingWriter<'_, impl Write>,
    names: &BTreeMap<u64, String>,
    summary: GroupRecordingSummary,
    output_limited: bool,
) -> io::Result<bool> {
    let ending = match summary.end {
        GroupRecordingEnd::Settled => "[Group run settled]\r\n",
        GroupRecordingEnd::Stopped => "[Recording stopped]\r\n",
    };
    let reserve = (ending.len() + FOOTER_NOTICE.len()) as u64;
    let queue = queue_activity::text(&summary.queue_activity);
    // Keep the original order in uncapped recordings. At the cap, prioritize
    // the actual recipient outcomes over the optional queue activity.
    let mut omitted = !output_limited && !writer.record(&queue, reserve)?;
    if !summary.hosts.is_empty() {
        omitted |= !writer.record("[Host outcomes]\r\n", reserve)?;
    }
    for (pane, outcome) in summary.hosts {
        let Some(host) = names.get(&pane) else {
            continue;
        };
        let status = match outcome {
            GroupRecordingOutcome::AwaitingDelivery => "Awaiting delivery".into(),
            GroupRecordingOutcome::DeliveryUnconfirmed => "Delivery unconfirmed".into(),
            GroupRecordingOutcome::Rejected(reason) => format!("Not sent · {reason}"),
            GroupRecordingOutcome::Skipped => "Skipped before sending".into(),
            GroupRecordingOutcome::Sent(None) => "Sent to SSH channel · result unavailable".into(),
            GroupRecordingOutcome::Sent(Some(execution)) => {
                format!("Sent to SSH channel · {}", execution_caption(&execution))
            }
        };
        if !writer.record(&format!("{host} · {status}\r\n"), reserve)? {
            writer.record(&format!("Pane {pane} · {status}\r\n"), reserve)?;
            omitted = true;
        }
    }
    if output_limited {
        omitted |= !writer.record(&queue, reserve)?;
    }
    if omitted {
        writer.required(FOOTER_NOTICE)?;
    }
    writer.required(ending)?;
    Ok(omitted)
}

fn write_body(
    writer: &mut RecordingWriter<'_, impl Write>,
    header: &str,
    names: &BTreeMap<u64, String>,
    history: GroupTranscriptSnapshot,
    incoming: &mut broadcast::Receiver<GroupTranscriptLine>,
    reserve: u64,
    status: &mut impl FnMut(WriterStatus),
) -> io::Result<bool> {
    if !writer.record(header, reserve)? {
        return Ok(true);
    }
    if history.omitted > 0
        && !writer.record(
            &format!(
                "[{} earlier output lines were no longer in the live view]\r\n",
                history.omitted
            ),
            reserve,
        )?
    {
        return Ok(true);
    }
    for line in history.lines {
        if !write_line(writer, names, line, reserve)? {
            return Ok(true);
        }
    }
    if writer.remaining == reserve {
        return Ok(true);
    }
    writer.file.flush()?;
    status(WriterStatus::Recording);
    loop {
        let next = match incoming.try_recv() {
            Ok(line) => Ok(line),
            Err(TryRecvError::Empty) => {
                writer.file.flush()?;
                incoming.blocking_recv()
            }
            Err(TryRecvError::Lagged(count)) => Err(RecvError::Lagged(count)),
            Err(TryRecvError::Closed) => Err(RecvError::Closed),
        };
        let wrote = match next {
            Ok(line) => write_line(writer, names, line, reserve)?,
            Err(RecvError::Lagged(count)) => writer.record(
                &format!("[Recording writer skipped {count} output lines]\r\n"),
                reserve,
            )?,
            Err(RecvError::Closed) => return Ok(false),
        };
        if !wrote || writer.remaining == reserve {
            return Ok(true);
        }
    }
}

fn write_output(
    file: &mut impl Write,
    header: &str,
    names: &BTreeMap<u64, String>,
    stream: GroupTranscriptStream,
    max_bytes: u64,
    mut status: impl FnMut(WriterStatus),
) -> io::Result<bool> {
    let GroupTranscriptStream {
        history,
        mut incoming,
        ended,
    } = stream;
    let mut writer = RecordingWriter {
        file,
        remaining: max_bytes,
    };
    let reserve = (max_bytes / 4).min(MAX_FOOTER_RESERVE) + SIZE_NOTICE.len() as u64;
    let output_limited = write_body(
        &mut writer,
        header,
        names,
        history,
        &mut incoming,
        reserve,
        &mut status,
    )?;
    drop(incoming);
    if output_limited {
        writer.required(SIZE_NOTICE)?;
        writer.file.flush()?;
        status(WriterStatus::AwaitingOutcomes);
    }
    let summary = ended.blocking_recv().unwrap_or(GroupRecordingSummary {
        end: GroupRecordingEnd::Stopped,
        hosts: Vec::new(),
        queue_activity: Default::default(),
    });
    let footer_limited = write_outcomes(&mut writer, names, summary, output_limited)?;
    writer.file.flush()?;
    Ok(output_limited || footer_limited)
}

fn create_file(path: &Path) -> anyhow::Result<File> {
    File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("Creating a new file at {}", path.display()))
}

fn write_file(
    file: File,
    path: &Path,
    header: &str,
    names: &BTreeMap<u64, String>,
    stream: GroupTranscriptStream,
    max_bytes: u64,
    status: impl FnMut(WriterStatus),
) -> anyhow::Result<bool> {
    let mut file = BufWriter::new(file);
    let limit_reached = write_output(&mut file, header, names, stream, max_bytes, status)
        .with_context(|| format!("Writing {}. The file may be incomplete", path.display()))?;
    file.get_ref()
        .sync_all()
        .with_context(|| format!("Saving {}", path.display()))?;
    Ok(limit_reached)
}

impl TerminalApp {
    fn output_recording_submission(&mut self, id: TabId, run: u64) -> Option<&mut Submission> {
        let Page::HostGroup(page) = &mut self.tabs.get_mut(id)?.page else {
            return None;
        };
        page.submissions
            .iter_mut()
            .find(|submission| submission.id == run)
    }

    pub(super) fn handle_group_output_recording(
        &mut self,
        id: TabId,
        run: u64,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Pick => self.pick_group_output_recording(id, run, ctx),
            Action::Picked(result) => {
                let Some(submission) = self
                    .output_recording_submission(id, run)
                    .filter(|submission| matches!(submission.recording, State::Picking))
                else {
                    return;
                };
                match result {
                    Ok(Some(path)) => self.start_group_output_writer(id, run, path),
                    Ok(None) => submission.recording = State::Idle,
                    Err(error) => submission.recording = State::Failed(error),
                }
            }
            Action::Stop if self.tabs.active_id() == Some(id) => {
                if let Some(submission) = self.output_recording_submission(id, run)
                    && let State::Writing { recording, .. } = &mut submission.recording
                {
                    *recording = None;
                }
            }
            Action::Stop => {}
            Action::Saved(action) => self.handle_saved_recording(id, run, action, ctx),
        }
    }

    fn pick_group_output_recording(&mut self, id: TabId, run: u64, ctx: &ComponentContext<Self>) {
        if self.host_group_mut(id).is_none_or(|page| {
            page.viewing != run
                || page
                    .live_output
                    .as_ref()
                    .is_none_or(|output| output.submission != run)
        }) {
            return;
        }
        let owner = self.keyboard.hwnd().map(|owner| owner.0 as usize);
        let Some(submission) = self
            .output_recording_submission(id, run)
            .filter(|submission| {
                matches!(submission.recording, State::Idle | State::Failed(_)) && ready(submission)
            })
        else {
            return;
        };
        let Some(owner) = owner else {
            submission.recording = State::Failed("The window is unavailable".into());
            return;
        };
        submission.recording = State::Picking;
        let reply = move |result| {
            Message::HostGroup(super::Action::RecordOutput(id, run, Action::Picked(result)))
        };
        ctx.spawn_background_with_rejection(
            move |cancel| {
                if cancel.is_cancelled() {
                    return reply(Ok(None));
                }
                let selected = file_picker::pick(
                    owner,
                    file_picker::Purpose::GroupLiveRecording(format!("ssh-group-output-{run}.txt")),
                );
                reply(
                    selected
                        .map(|file| file.map(|file| file.path))
                        .map_err(|error| format!("{error:#}")),
                )
            },
            reply(Err("File picker unavailable".into())),
        );
    }

    fn start_group_output_writer(&mut self, id: TabId, run: u64, path: PathBuf) {
        let Some(submission) = self.output_recording_submission(id, run) else {
            return;
        };
        let targets = submission.results.iter().map(|delivery| &delivery.target);
        submission.recording = State::start(
            path,
            &submission.transcript,
            dispatch_policy::report_heading(
                submission.content.label(),
                submission.dispatch_policy.as_ref(),
            ),
            names(targets),
            GroupRecordingMode::Manual,
            MAX_SSH_GROUP_RECORDING_BYTES,
            create_file,
        )
        .unwrap_or_else(State::Failed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_body_limit_closes_the_output_stream_and_leaves_room_for_final_outcomes() {
        let max_bytes: u64 = 1024;
        let header = "Submitted · show\r\n";
        let prefix = "東 · ";
        let suffix = " [line shortened]\r\n";
        let available = (max_bytes - max_bytes / 4) as usize - SIZE_NOTICE.len();
        let filler = available - header.len() - prefix.len() - "尾".len() - suffix.len();
        let text = format!("{}尾", "x".repeat(filler));
        let (sender, incoming) = broadcast::channel(2);
        sender
            .send(GroupTranscriptLine {
                id: 1,
                pane: 1,
                elapsed_ms: 0,
                text: text.as_str().into(),
                shortened: true,
            })
            .unwrap();
        drop(sender);
        let (finish, ended) = oneshot::channel();
        finish
            .send(GroupRecordingSummary {
                end: GroupRecordingEnd::Settled,
                queue_activity: Default::default(),
                hosts: vec![
                    (
                        1,
                        GroupRecordingOutcome::Sent(Some(GroupExecution::PromptReturned)),
                    ),
                    (2, GroupRecordingOutcome::Skipped),
                ],
            })
            .unwrap();
        let stream = GroupTranscriptStream {
            history: GroupTranscriptSnapshot {
                omitted: 0,
                lines: Default::default(),
            },
            incoming,
            ended,
        };
        let names = [(1, "東".into()), (2, "長".repeat(400))].into();
        let mut bytes = Vec::new();
        let mut capped = false;
        let limited = write_output(&mut bytes, header, &names, stream, max_bytes, |status| {
            capped |= matches!(status, WriterStatus::AwaitingOutcomes);
        })
        .unwrap();
        assert!(capped && limited);
        assert!(bytes.len() as u64 <= max_bytes);
        let output = String::from_utf8(bytes).unwrap();
        assert!(output.starts_with(&format!("{header}{prefix}{text}{suffix}{SIZE_NOTICE}")));
        assert_eq!(output.matches(SIZE_NOTICE).count(), 1);
        assert!(output.contains("東 · Sent to SSH channel · Prompt returned"));
        assert!(output.contains("Pane 2 · Skipped before sending\r\n"));
        assert!(output.ends_with(&format!("{FOOTER_NOTICE}[Group run settled]\r\n")));
    }

    #[test]
    fn writes_host_order_gaps_and_a_stop_marker_and_preserves_existing_files() {
        let line = |id, pane, text, shortened| GroupTranscriptLine {
            id,
            pane,
            elapsed_ms: 0,
            text: Arc::from(text),
            shortened,
        };
        let (sender, incoming) = broadcast::channel(2);
        for entry in [
            line(5, 1, "discarded", false),
            line(6, 3, "unacknowledged host", false),
            line(7, 2, "尾", true),
        ] {
            sender.send(entry).unwrap();
        }
        drop(sender);
        let (finish, ended) = oneshot::channel();
        finish
            .send(GroupRecordingSummary {
                end: GroupRecordingEnd::Stopped,
                queue_activity: Default::default(),
                hosts: vec![
                    (1, GroupRecordingOutcome::DeliveryUnconfirmed),
                    (
                        2,
                        GroupRecordingOutcome::Sent(Some(GroupExecution::PromptReturned)),
                    ),
                ],
            })
            .unwrap();
        let stream = GroupTranscriptStream {
            history: GroupTranscriptSnapshot {
                omitted: 2,
                lines: [
                    line(3, 2, "west first", false),
                    line(4, 1, "east next", false),
                ]
                .into(),
            },
            incoming,
            ended,
        };
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("output.txt");
        let names = [(1, "East".into()), (2, "West".into())].into();
        let limited = write_file(
            create_file(&path).unwrap(),
            &path,
            &dispatch_policy::report_heading("show", None),
            &names,
            stream,
            MAX_SSH_GROUP_RECORDING_BYTES,
            |_| {},
        )
        .unwrap();
        assert!(!limited);
        let recorded = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            recorded,
            concat!(
                "Submitted · show\r\n[2 earlier output lines were no longer in the live view]\r\n",
                "West · west first\r\nEast · east next\r\n[Recording writer skipped 1 output lines]\r\n",
                "West · 尾 [line shortened]\r\n[Host outcomes]\r\nEast · Delivery unconfirmed\r\n",
                "West · Sent to SSH channel · Prompt returned · exit status unavailable\r\n[Recording stopped]\r\n",
            ),
        );
        assert!(PreparedFile::open(path.clone()).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), recorded);
    }
}
