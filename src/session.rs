use crate::{
    clipboard::{RemoteClipboardAccess, RemoteClipboardPolicy},
    demo,
    events::{RunningCommandTarget, ShellPrompt},
    options::{ColorScheme, Source},
    recorder::{RawView, WorkspaceRecordingMode},
    ssh,
    terminal::{self, FrameStore, Snapshot, TransportInput},
};
use anyhow::Context as _;
use std::{path::Path, sync::Arc, thread};
use termwiz::surface::CursorShape;
use tokio::sync::mpsc;
use wezterm_term::{KeyCode, KeyModifiers, MouseEvent, TerminalSize};
#[cfg(test)]
mod clear_scrollback_tests;
mod clipboard;
mod colors;
mod folder_comparison;
mod group_prompt;
mod launch;
#[cfg(test)]
mod recording_tests;
pub use clipboard::{ClipboardPaste, ClipboardReply, PastePreview, PendingPaste};
pub use folder_comparison::{
    FolderComparisonSide, compare_remote_folder_sides, copy_missing_folder_file,
};
#[cfg(test)]
mod pane_search_tests;
mod presentation;
mod range_scroll;
pub use range_scroll::{RangeScroll, RangeScrollRequest};
#[cfg(test)]
mod synchronized_capture;
#[cfg(test)]
mod test_worker;
mod timed_replay;
use launch::Phase;
use presentation::Presentation;
pub use timed_replay::{ReplayAction, ReplayState, ReplayStatus};

#[derive(Debug)]
pub struct ClaimedRestart {
    pub(crate) token: u64,
    pub(crate) login_permits: Option<Arc<tokio::sync::Semaphore>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextView {
    #[default]
    Screen,
    Viewport,
}

#[derive(Debug)]
pub struct TextFrame {
    pub frame: Arc<Snapshot>,
    pub updates: FrameStore,
}

#[derive(Clone, Debug)]
pub enum BookmarkChange {
    Rename(Option<crate::tabs::TabTitle>),
    Remove,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkRangeOutput {
    Clipboard,
    TextFile,
    Analysis,
}

impl BookmarkRangeOutput {
    pub(crate) fn limit(self) -> (usize, &'static str) {
        match self {
            Self::Clipboard => (
                crate::clipboard::MAX_TEXT,
                "Bookmark range exceeds the 1 MiB clipboard limit. Save the range as text or choose closer bookmarks.",
            ),
            Self::TextFile => (
                terminal::TEXT_EXPORT_LIMIT,
                "Bookmark range exceeds the 32 MiB file limit. Choose closer bookmarks.",
            ),
            Self::Analysis => (
                crate::openrouter::HARD_INPUT,
                "Bookmark range exceeds the 1 MiB Analysis limit. Choose closer bookmarks.",
            ),
        }
    }
}

#[derive(Debug)]
pub enum Command {
    /// Additional keyboard destination, bound to the connection that opted in.
    MirroredKeyboard(MirroredKeyboard),
    /// The caller claims this exited launch through Events::restart_exited.
    RestartExited(ClaimedRestart),
    /// Ordered with both native input and control-pipe writes on this pane.
    SetReadOnly(bool),
    NotificationReply(crate::events::NotificationResponse),
    /// Change the local display defaults without sending input to the transport.
    SetColorScheme(ColorScheme),
    SetDefaultCursorShape(CursorShape),
    /// Input method committed text has no corresponding physical key presses.
    Composed(String),
    Observe(tokio::sync::oneshot::Sender<tokio::sync::broadcast::Receiver<Vec<u8>>>),
    Record {
        path: Option<std::path::PathBuf>,
        timed: bool,
        reply: tokio::sync::oneshot::Sender<Result<serde_json::Value, String>>,
    },
    /// Recheck the pane after the native save picker returns.
    StartTimedRecordingIfLive {
        path: std::path::PathBuf,
        reply: tokio::sync::oneshot::Sender<Result<serde_json::Value, String>>,
    },
    /// The menu captures the recording ID when it offers Stop.
    StopRecordingIfCurrent {
        id: u64,
        reply: tokio::sync::oneshot::Sender<Result<serde_json::Value, String>>,
    },
    Authenticate(crate::options::Authentication),
    Events(tokio::sync::oneshot::Sender<crate::events::Events>),
    Frames(tokio::sync::oneshot::Sender<FrameStore>),
    DescribePane(tokio::sync::oneshot::Sender<PaneDescription>),
    TriageTarget {
        generation: Option<std::num::NonZeroU64>,
        reply: tokio::sync::oneshot::Sender<Result<ssh::TriageTarget, String>>,
    },
    SshHealthTarget {
        generation: Option<std::num::NonZeroU64>,
        reply: tokio::sync::oneshot::Sender<Result<ssh::health::Target, String>>,
    },
    RustmushTuiTarget {
        generation: Option<std::num::NonZeroU64>,
        reply: tokio::sync::oneshot::Sender<Result<ssh::health::Target, String>>,
    },
    Inspect(bool),
    WatchRunningCommand(RunningCommandTarget, bool),
    WatchFind(
        crate::events::MatchWatch,
        Option<crate::events::MatchInterval>,
    ),
    WatchOutput(
        crate::events::OutputWatch,
        Option<crate::events::OutputTrigger>,
    ),
    ReadRunningOutput(
        u64,
        tokio::sync::oneshot::Sender<Result<RunningCommandSample, &'static str>>,
    ),
    WaitRunningOutput {
        start_token: u64,
        pattern: regex::Regex,
        reply: tokio::sync::oneshot::Sender<crate::events::RunningOutputResult>,
    },
    WaitCommandCapture {
        start_token: u64,
        reply: tokio::sync::oneshot::Sender<crate::events::CommandCompletionResult>,
    },
    PruneCommandWaits,
    /// One read of the live model and its connection generation, even between paints.
    ReadModes(tokio::sync::oneshot::Sender<PaneInspection>),
    Replay {
        action: ReplayAction,
        reply: tokio::sync::oneshot::Sender<Result<ReplayStatus, String>>,
    },
    Sftp(crate::sftp::Job),
    Key {
        key: KeyCode,
        modifiers: KeyModifiers,
        down: bool,
        repeat: bool,
    },
    DetailedKey {
        key: KeyCode,
        details: terminal::KeyDetails,
        modifiers: KeyModifiers,
        down: bool,
        repeat: bool,
    },
    Paste(String),
    ClipboardPaste(ClipboardPaste, ClipboardReply),
    Text(String),
    Raw(Vec<u8>, tokio::sync::oneshot::Sender<Result<(), String>>),
    ScopedRaw {
        connection: u64,
        bytes: Vec<u8>,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
    SendGroupCommand {
        prompt: crate::events::PromptToken,
        text: Arc<str>,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
        execution: tokio::sync::watch::Sender<crate::events::GroupExecution>,
        transcript: crate::events::GroupTranscriptHost,
    },
    /// A local pane setting, ordered with input and prompt authorization.
    SetGroupPrompt {
        expected: Option<crate::options::GroupPromptPattern>,
        replacement: Option<crate::options::GroupPromptPattern>,
        reply: tokio::sync::oneshot::Sender<Result<(), &'static str>>,
    },
    InterruptGroupCommand {
        target: crate::events::GroupInterruptTarget,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
    InterruptCommand {
        start_token: u64,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
    DisconnectSshShell {
        connection: u64,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
    Capture(tokio::sync::oneshot::Sender<(Snapshot, TerminalSize)>),
    /// Capture immutable UTF-8 text on this worker. The caller owns all file I/O.
    ExportText {
        generation: Option<std::num::NonZeroU64>,
        reply: tokio::sync::oneshot::Sender<Result<String, &'static str>>,
    },
    TextFrame {
        view: TextView,
        reply: tokio::sync::oneshot::Sender<Result<TextFrame, &'static str>>,
    },
    Resize(TerminalSize),
    Scroll(isize),
    /// Discard only the offscreen rows of the primary buffer on this worker.
    ClearScrollback,
    ScrollTo(isize),
    RevealMatch(u64, crate::search::MatchLocation),
    RevealCommand {
        connection: u64,
        command: u64,
        reply: tokio::sync::oneshot::Sender<Result<(), &'static str>>,
    },
    ScrollViewport(crate::terminal::ScrollbackTarget),
    JumpViewport(crate::terminal::ScrollbackTarget),
    JumpEdge(bool),
    JumpHistory {
        view: crate::terminal::ScrollbackView,
        forward: bool,
    },
    ToggleScrollbackBookmark(crate::terminal::BookmarkTarget),
    ToggleCopyBookmark(
        crate::terminal::BookmarkTarget,
        tokio::sync::oneshot::Sender<bool>,
    ),
    ToggleMatchBookmark {
        target: crate::search::MatchBookmark,
        query: String,
        options: crate::search::SearchOptions,
    },
    ReadScrollbackBookmarks {
        screen: crate::terminal::BookmarkScreen,
        reply: tokio::sync::oneshot::Sender<Option<Vec<crate::terminal::BookmarkEntry>>>,
    },
    ReadBookmarkLine {
        screen: crate::terminal::BookmarkScreen,
        key: crate::terminal::BookmarkKey,
        observed: crate::terminal::BookmarkRevision,
        reply: tokio::sync::oneshot::Sender<Result<String, &'static str>>,
    },
    ReadBookmarkRange {
        output: BookmarkRangeOutput,
        screen: crate::terminal::BookmarkScreen,
        endpoints: [(
            crate::terminal::BookmarkKey,
            crate::terminal::BookmarkRevision,
        ); 2],
        reply: tokio::sync::oneshot::Sender<Result<String, &'static str>>,
    },
    RevealScrollbackBookmark {
        screen: crate::terminal::BookmarkScreen,
        key: crate::terminal::BookmarkKey,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    EditScrollbackBookmark {
        screen: crate::terminal::BookmarkScreen,
        key: crate::terminal::BookmarkKey,
        change: BookmarkChange,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    ScrollRange(RangeScrollRequest),
    StepCopyMatch {
        screen: crate::copy_mode::ScreenId,
        lifetime: std::sync::Weak<()>,
        from: crate::search::CopyLookup,
        direction: isize,
        reply: tokio::sync::oneshot::Sender<Result<crate::search::CopyMatch, &'static str>>,
    },
    CopyWord {
        screen: crate::copy_mode::ScreenId,
        cursor: crate::interaction::Point,
        action: crate::copy_mode::WordAction,
        count: u16,
        delimiters: String,
        reply: tokio::sync::oneshot::Sender<Option<crate::copy_mode::WordTarget>>,
    },
    SelectAll {
        screen: crate::copy_mode::ScreenId,
        reply: tokio::sync::oneshot::Sender<Result<crate::copy_mode::CopyMode, &'static str>>,
    },
    CopyRange {
        screen: crate::copy_mode::ScreenId,
        selection: crate::interaction::Selection,
        trim_block: bool,
        reply: tokio::sync::oneshot::Sender<Result<String, &'static str>>,
    },
    CompareSelection(
        Box<crate::interaction::ComparisonSelection>,
        tokio::sync::oneshot::Sender<Result<String, &'static str>>,
    ),
    ScrollEdge(bool),
    Prompt(isize),
    Search {
        query: String,
        sensitive: bool,
        regex: bool,
        whole_word: bool,
    },
    SearchNavigate(isize),
    SearchMark {
        view: crate::terminal::ScrollbackView,
        row: isize,
        painted: Arc<[isize]>,
    },
    SearchEdge {
        newest: bool,
    },
    FindSelection(
        std::sync::Arc<crate::interaction::FindSelection>,
        tokio::sync::oneshot::Sender<Option<String>>,
    ),
    SearchClose,
    SearchReturn,
    SearchCommand {
        target: crate::search::LineTarget,
        link: crate::events::CommandLink,
        reply: tokio::sync::oneshot::Sender<Option<std::ops::Range<usize>>>,
    },
    SearchReadCounts {
        target: crate::search::LineTarget,
        group: usize,
        reply: tokio::sync::oneshot::Sender<Result<Vec<crate::search::ValueCount>, &'static str>>,
    },
    SearchReadLines {
        target: crate::search::LineTarget,
        request: crate::search::LineRequest,
        with_context: bool,
        reply: tokio::sync::oneshot::Sender<Result<String, &'static str>>,
    },
    WatchPaneSearch {
        expected: crate::events::MatchWatch,
        query: std::sync::Arc<crate::search::PaneSearchQuery>,
        repeat: Option<crate::events::MatchInterval>,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    SearchPreview {
        query: crate::search::PaneSearchQuery,
        reply: tokio::sync::oneshot::Sender<crate::search::PaneSearchPreview>,
    },
    RefreshSearchPreview {
        anchor: std::sync::Arc<crate::search::PaneSearchAnchor>,
        reply: tokio::sync::oneshot::Sender<crate::search::PaneSearchPreview>,
    },
    SearchPreviewAt {
        anchor: crate::search::PaneSearchAnchor,
        index: usize,
        reply: tokio::sync::oneshot::Sender<Option<(String, crate::search::PaneSearchAnchor)>>,
    },
    SearchPreviewContext {
        anchor: crate::search::PaneSearchAnchor,
        radius: u8,
        reply: tokio::sync::oneshot::Sender<Result<Vec<crate::search::ContextLine>, &'static str>>,
    },
    SearchPreviewPage {
        anchor: crate::search::PaneSearchAnchor,
        target: crate::search::PaneSearchTarget,
        total: usize,
        size: usize,
        reply: tokio::sync::oneshot::Sender<Option<crate::search::PaneSearchBatch>>,
    },
    SearchReveal {
        query: String,
        anchor: crate::search::PaneSearchAnchor,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    Wheel(isize, KeyModifiers),
    Mouse(MouseEvent),
    MouseLeave {
        connection: u64,
        modifiers: KeyModifiers,
    },
    Focus(bool),
    ReloadDemo,
    Shutdown,
}

fn contain_worker_failure(
    frames: &FrameStore,
    events: &crate::events::Events,
    work: impl FnOnce(),
) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
        events.close_restart();
        events.command_stream(None);
        events.notification_stream(None);
        events.set_terminal_activity(wezterm_term::Progress::None, None);
        // Never resume a possibly inconsistent terminal engine after unwinding.
        let mut frame = (*frames.load()).clone();
        frame.generation += 1;
        frame.status = "Terminal engine failed; close and reopen this tab to reconnect".into();
        frame.prompt = None;
        frames.publish(frame);
        events.push(
            "session-error",
            serde_json::json!({"reason":"terminal worker panicked","recoverable_by_reopen":true}),
        );
    }
}

#[derive(Debug)]
pub struct MirroredKeyboard {
    connection: u64,
    input: Box<Command>,
}

impl Command {
    pub fn mirrored_keyboard(&self, connection: u64) -> Option<Self> {
        let input = match self {
            Self::Key {
                key,
                modifiers,
                down,
                repeat,
            } => Self::Key {
                key: *key,
                modifiers: *modifiers,
                down: *down,
                repeat: *repeat,
            },
            Self::DetailedKey {
                key,
                details,
                modifiers,
                down,
                repeat,
            } => Self::DetailedKey {
                key: *key,
                details: details.clone(),
                modifiers: *modifiers,
                down: *down,
                repeat: *repeat,
            },
            Self::Text(text) => Self::Text(text.clone()),
            Self::Composed(text) => Self::Composed(text.clone()),
            _ => return None,
        };
        Some(Self::MirroredKeyboard(MirroredKeyboard {
            connection,
            input: Box::new(input),
        }))
    }
}

#[derive(Debug)]
pub struct PaneDescription {
    pub(crate) frame: Arc<Snapshot>,
    pub(crate) activity: crate::events::activity::Snapshot,
    pub(crate) watches: crate::events::PaneWatches,
    pub(crate) connection: crate::events::SshConnectionSnapshot,
    pub(crate) ssh_interruption: Option<crate::events::SshInterruption>,
    pub(crate) ssh_transport_id: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneInspection {
    pub connection_generation: u64,
    pub watches: crate::events::PaneWatches,
    pub modes: terminal::TerminalModes,
    /// Live parser hint. This can precede the displayed frame and is not a
    /// verified filesystem location or the running command's starting folder.
    pub reported_directory: Option<Arc<str>>,
    pub running_command: Option<wezterm_term::RunningCommand>,
    pub running_baseline: Option<crate::command_timing::RunBaseline>,
    pub ssh: Option<Arc<ssh::VerifiedSshRoute>>,
    pub ssh_transport: Option<Arc<ssh::SshTransport>>,
    pub ssh_connection: Option<crate::events::SshConnectionPhase>,
    pub ssh_interruption: Option<crate::events::SshInterruption>,
    pub ssh_setup: Option<crate::events::ssh_setup::SshSetup>,
    pub ssh_progress: Option<Arc<ssh::ConnectionProgress>>,
}

impl PaneInspection {
    fn read(
        terminal: &wezterm_term::Terminal,
        connection_generation: u64,
        ssh: &ssh::ShareSlot,
        events: &crate::events::Events,
        progress: Option<&Arc<ssh::ConnectionProgress>>,
        baseline: &std::cell::OnceCell<Option<crate::command_timing::RunBaseline>>,
    ) -> (Self, Option<ssh::TransportWatch>) {
        use crate::events::SshConnectionPhase::*;
        let (route, ssh_transport, transport_watch) = ssh
            .inspect_transport(connection_generation)
            .map_or((None, None, None), |(route, transport, watch)| {
                (Some(route), Some(transport), Some(watch))
            });
        let crate::events::Inspection {
            ssh_connection,
            ssh_interruption,
            ssh_setup,
            watches,
        } = events.inspection();
        let ssh_setup = ssh_setup.filter(|setup| {
            route.is_some() && setup.connection_generation == connection_generation
        });
        let ssh_progress = match ssh_connection {
            Some(Connecting | Reconnecting { .. } | Failed(_)) => progress.cloned(),
            _ => None,
        };
        let (reported_directory, running_command) =
            if events.shell_generation() == Some(connection_generation) {
                (
                    terminal.reported_current_dir().cloned(),
                    terminal.running_command(),
                )
            } else {
                (None, None)
            };
        let running_baseline = running_command.as_ref().and_then(|command| {
            *baseline.get_or_init(|| {
                terminal::Snapshot::running_baseline(terminal.command_history(), command)
            })
        });
        (
            Self {
                connection_generation,
                modes: terminal::TerminalModes::read(terminal),
                watches,
                reported_directory,
                running_command,
                running_baseline,
                ssh: route,
                ssh_transport,
                ssh_connection,
                ssh_interruption,
                ssh_setup,
                ssh_progress,
            },
            transport_watch,
        )
    }
}

pub struct Session {
    /// Process-local identity used by external clients across reconnects and layout changes.
    pub pane_id: u64,
    pub prompts: crate::prompts::Prompts,
    pub events: crate::events::Events,
    pub player: Arc<std::sync::RwLock<crate::options::PlayerOptions>>,
    pub input: mpsc::UnboundedSender<Command>,
    pub frames: FrameStore,
    live_frames: FrameStore,
    pub remote_clipboard: Arc<RemoteClipboardAccess>,
    ssh_connection: ssh::ShareSlot,
    direct_ssh_shell: bool,
    durable: Option<Arc<ssh::DurableControl>>,
    shutdown_requested: Arc<std::sync::atomic::AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

#[derive(Clone, Copy)]
pub struct PanePreferences {
    pub clipboard_policy: RemoteClipboardPolicy,
    pub default_cursor_shape: CursorShape,
}

impl From<RemoteClipboardPolicy> for PanePreferences {
    fn from(clipboard_policy: RemoteClipboardPolicy) -> Self {
        Self {
            clipboard_policy,
            default_cursor_shape: CursorShape::Default,
        }
    }
}

impl From<bool> for PanePreferences {
    fn from(clipboard_enabled: bool) -> Self {
        Self::from(RemoteClipboardPolicy::from(clipboard_enabled))
    }
}

struct Services {
    colors: colors::PaneColors,
    prompts: crate::prompts::Prompts,
    events: crate::events::Events,
    player: Arc<std::sync::RwLock<crate::options::PlayerOptions>>,
    notices: mpsc::Receiver<crate::sound::Notice>,
    shutdown_requested: Arc<std::sync::atomic::AtomicBool>,
    live_frames: FrameStore,
    sharing: ssh::Sharing,
    durable: Option<Arc<ssh::DurableControl>>,
    replay_ready: bool,
}

fn has_cell_pixels(size: TerminalSize) -> bool {
    size.cols > 0
        && size.rows > 0
        && size.pixel_width >= size.cols
        && size.pixel_height >= size.rows
}

#[derive(Debug, serde::Serialize)]
pub struct RunningCommandSample {
    pub id: u64,
    pub start_token: u64,
    pub connection_generation: u64,
    #[serde(flatten)]
    pub output: RunningCommandOutput,
}

#[derive(Debug, serde::Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum RunningCommandOutput {
    Unavailable,
    Updating,
    AlternateScreen,
    #[serde(rename = "ready")]
    Text {
        text: String,
        earlier_omitted: bool,
    },
}

impl Session {
    /// Read the newest committed screen even while the pane shows scrollback.
    pub fn live_snapshot(&self) -> Arc<Snapshot> {
        self.live_frames.load()
    }

    pub fn running_command_snapshot(&self) -> Option<(u64, wezterm_term::RunningCommand)> {
        let (generation, command) = self.live_frames.running_command()?;
        if self.events.shell_generation() != Some(generation) {
            return None;
        }
        Some((generation, command))
    }

    pub fn restart_exited(&self, token: u64) -> anyhow::Result<()> {
        self.events.restart_exited(&self.input, token)
    }

    pub fn restart_group_ssh(
        &self,
        token: u64,
        login_permits: Arc<tokio::sync::Semaphore>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(self.is_direct_ssh_shell(), "Pane is not a direct SSH shell");
        self.events
            .queue_restart(&self.input, token, Some(login_permits))
    }

    /// Claim the reviewed exit before immediately removing the SSH pane.
    pub fn claim_exited_ssh_for_close(&self, token: u64) -> bool {
        self.is_direct_ssh_shell() && self.events.close_if_exited(token)
    }

    pub fn start(source: Source) -> Self {
        Self::start_sized(source, TerminalSize::default())
    }

    pub fn start_sized(source: Source, size: TerminalSize) -> Self {
        Self::start_configured(source, size, true)
    }
    pub fn start_configured(
        source: Source,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
    ) -> Self {
        Self::start_configured_with_connection(source, size, preferences, None)
    }

    /// Snapshot the authenticated connection of a ready SSH pane, for an
    /// explicit split of that pane. Ordinary profile opens are independent.
    pub fn ssh_connection(&self) -> Option<ssh::ConnectionShare> {
        self.ssh_connection.current()
    }
    /// Require the same authenticated transport generation as a pane snapshot.
    pub fn ssh_connection_at(&self, generation: u64) -> Option<ssh::ConnectionShare> {
        self.ssh_connection.connection_at(generation)
    }
    pub fn ssh_connection_generation(&self) -> Option<u64> {
        self.ssh_connection
            .generation()
            .map(|(generation, _)| generation)
    }
    pub fn ssh_connection_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.ssh_connection.subscribe()
    }

    pub fn health_connection_generation(&self) -> Option<u64> {
        if self.player.read().unwrap().rustmush {
            return None;
        }
        self.ssh_connection_generation()
    }

    pub fn health_target(&self, generation: u64) -> anyhow::Result<ssh::health::Target> {
        anyhow::ensure!(
            !self.player.read().unwrap().rustmush,
            "SSH Health requires a Linux pane outside a game session"
        );
        ssh::health::Target::new(&self.ssh_connection, generation)
    }

    pub fn triage_target(&self) -> anyhow::Result<ssh::TriageTarget> {
        anyhow::ensure!(
            !self.player.read().unwrap().rustmush,
            "Linux performance diagnostics require an SSH pane outside a game session"
        );
        let generation = self
            .ssh_connection_generation()
            .context("Select a connected Linux SSH pane")?;
        ssh::TriageTarget::new(&self.ssh_connection, generation)
    }

    /// Bind the local listener to this pane's current authenticated SSH shell lifetime.
    pub fn start_local_forward(
        &self,
        generation: u64,
        local_port: u16,
        remote_port: u16,
    ) -> anyhow::Result<ssh::LocalForward> {
        ssh::LocalForward::start(&self.ssh_connection, generation, local_port, remote_port)
    }
    /// The program launched in this remote PTY, independent of edits to its saved recipe.
    pub fn is_direct_ssh_shell(&self) -> bool {
        self.direct_ssh_shell && !self.player.read().unwrap().rustmush
    }

    pub fn profile_folders(
        &self,
        scope: crate::folder_grants::FolderScope,
    ) -> crate::folder_grants::PaneShares {
        crate::folder_grants::PaneShares::new(self.pane_id, self.ssh_connection.clone(), scope)
    }

    pub fn start_configured_with_connection(
        source: Source,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
        connection: Option<ssh::ConnectionShare>,
    ) -> Self {
        let initial_grid = match &source {
            Source::WorkspaceRecording(recording) if !recording.mode().is_timed() => {
                has_cell_pixels(size).then_some(size)
            }
            _ => Some(size),
        };
        Self::start_worker(
            source,
            initial_grid,
            preferences.into(),
            connection.map(ssh::ConnectionOffer::Prefer),
            None,
            None,
            None,
        )
    }

    /// Open a shell on this authenticated transport. A refusal or loss of the
    /// transport ends this launch. A later manual restart starts a fresh login.
    pub fn start_ssh_on_connection(
        options: crate::options::SshOptions,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
        connection: ssh::ConnectionShare,
    ) -> Self {
        Self::start_worker(
            Source::Ssh(options),
            Some(size),
            preferences.into(),
            Some(ssh::ConnectionOffer::Require(connection)),
            None,
            None,
            None,
        )
    }

    /// Run an explicit startup on the caller's authenticated SSH transport.
    pub fn start_ssh_on_connection_with_startup(
        options: crate::options::SshOptions,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
        startup: crate::workspace::SshStartup,
        connection: ssh::ConnectionShare,
    ) -> Self {
        Self::start_worker(
            Source::Ssh(options),
            Some(size),
            preferences.into(),
            Some(ssh::ConnectionOffer::Require(connection)),
            None,
            Some(startup),
            None,
        )
    }

    pub fn start_group_ssh(
        options: crate::options::SshOptions,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
        launch_gate: Arc<tokio::sync::Semaphore>,
    ) -> Self {
        Self::start_worker(
            Source::Ssh(options),
            Some(size),
            preferences.into(),
            None,
            None,
            None,
            Some(launch_gate),
        )
    }

    /// A GUI pane can be created before layout assigns it a grid and pixel size.
    pub fn start_view_recording_pane(path: std::path::PathBuf, size: TerminalSize) -> Self {
        Self::start_view_recording_pane_with_preferences(
            path,
            size,
            RemoteClipboardPolicy::Disabled,
        )
    }

    pub fn start_view_recording_pane_with_preferences(
        path: std::path::PathBuf,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
    ) -> Self {
        Self::start_worker(
            Source::ViewRecording(path),
            has_cell_pixels(size).then_some(size),
            preferences.into(),
            None,
            None,
            None,
            None,
        )
    }

    pub fn start_replay_pane(
        path: std::path::PathBuf,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
    ) -> Self {
        Self::start_worker(
            Source::Replay(path),
            has_cell_pixels(size).then_some(size),
            preferences.into(),
            None,
            None,
            None,
            None,
        )
    }

    pub fn start_workspace_ssh(
        options: crate::options::SshOptions,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
        startup: crate::workspace::SshStartup,
    ) -> Self {
        Self::start_ssh_with_startup(options, size, preferences, startup, None)
    }

    pub fn start_ssh_with_startup(
        options: crate::options::SshOptions,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
        startup: crate::workspace::SshStartup,
        connection: Option<ssh::ConnectionShare>,
    ) -> Self {
        Self::start_worker(
            Source::Ssh(options),
            Some(size),
            preferences.into(),
            connection.map(ssh::ConnectionOffer::Prefer),
            None,
            Some(startup),
            None,
        )
    }

    pub fn start_durable(
        source: Source,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
        connection: Option<ssh::ConnectionShare>,
        saved: Option<crate::durable::DurableReference>,
    ) -> Self {
        Self::start_worker(
            source,
            Some(size),
            preferences.into(),
            connection.map(ssh::ConnectionOffer::Prefer),
            Some(ssh::DurableStart::Attach(saved)),
            None,
            None,
        )
    }

    /// Discover existing PTYs without creating a remote shell or a saved workspace reference.
    pub fn discover_durable(
        mut options: crate::options::SshOptions,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
    ) -> Self {
        options.enable_discovery();
        Self::start_worker(
            Source::Ssh(options),
            Some(size),
            preferences.into(),
            None,
            Some(ssh::DurableStart::Discover),
            None,
            None,
        )
    }

    /// Explicit opt-in: hc connect can start the user's Herdr Core daemon.
    pub fn discover_herdr(
        mut options: crate::options::SshOptions,
        size: TerminalSize,
        preferences: impl Into<PanePreferences>,
    ) -> Self {
        options.enable_discovery();
        Self::start_worker(
            Source::Ssh(options),
            Some(size),
            preferences.into(),
            None,
            Some(ssh::DurableStart::DiscoverHerdr),
            None,
            None,
        )
    }

    pub fn durable_state(&self) -> Option<ssh::DurableState> {
        self.durable.as_ref().map(|control| control.state())
    }

    pub fn durable_action(&self, action: ssh::DurableAction) -> anyhow::Result<()> {
        self.durable
            .as_ref()
            .context("This pane does not manage a durable SSH shell")?
            .action(action, None)
    }

    pub fn durable_action_for_listing(
        &self,
        revision: u64,
        action: ssh::DurableAction,
    ) -> anyhow::Result<()> {
        self.durable
            .as_ref()
            .context("This pane does not manage a durable SSH shell")?
            .action(action, Some(revision))
    }

    fn start_worker(
        source: Source,
        initial_grid: Option<TerminalSize>,
        preferences: PanePreferences,
        connection: Option<ssh::ConnectionOffer>,
        saved: Option<ssh::DurableStart>,
        startup: Option<crate::workspace::SshStartup>,
        launch_gate: Option<Arc<tokio::sync::Semaphore>>,
    ) -> Self {
        static NEXT_PANE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let pane_id = NEXT_PANE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (commands, input) = mpsc::unbounded_channel();
        let prompts = crate::prompts::Prompts::default();
        let direct_ssh_shell = direct_ssh_shell(&source, saved.is_some(), startup.as_ref());
        let group_prompt_pattern = match &source {
            Source::Ssh(ssh) if direct_ssh_shell => ssh.group_prompt.clone(),
            _ => None,
        };
        let events = crate::events::Events::for_pane(
            group_prompt_pattern,
            source.command_notifications(),
            source.long_command_seconds(),
        );
        if matches!(source, Source::Ssh(_) | Source::Local(_)) {
            events.track_pane_process();
        }
        if let Source::Ssh(ssh) = &source {
            // Seed once, before the first login. Restarts and profile edits
            // must not overwrite the live pane's notification choice.
            events.set_ssh_disconnect_notifications(ssh.player.notify_on_disconnect);
            let phase = if launch_gate.is_some() {
                crate::events::SshConnectionPhase::Queued
            } else {
                crate::events::SshConnectionPhase::Connecting
            };
            events.set_ssh_connection_phase(phase);
        }
        let player = Arc::new(std::sync::RwLock::new(match &source {
            Source::Ssh(ssh) => ssh.player.clone(),
            _ => Default::default(),
        }));
        let worker_player = player.clone();
        let (notice_tx, notice_rx) = mpsc::channel(64);
        let (writer, transport_input) = mpsc::unbounded_channel();
        let colors =
            colors::PaneColors::new(source.color_scheme(), crate::windows_appearance::subscribe);
        let mut terminal = terminal::create_with_palette(
            initial_grid.unwrap_or_default(),
            writer.clone(),
            source.scrollback_lines(),
            colors.effective(),
        );
        terminal.set_default_cursor_shape(preferences.default_cursor_shape);
        let output_viewer = source.recording_mode().is_some();
        let remote_clipboard = Arc::new(RemoteClipboardAccess::new(if output_viewer {
            RemoteClipboardPolicy::Disabled
        } else {
            preferences.clipboard_policy
        }));
        match &source {
            Source::Local(shell) if shell.wsl_distribution().is_some() => {
                terminal.enable_wsl_directory_reports();
            }
            Source::Local(_) => terminal.enable_conemu_directory_reports(),
            Source::Ssh(ssh) if direct_ssh_shell => {
                terminal.enable_iterm_directory_reports(&ssh.user, &ssh.host);
            }
            _ => {}
        }
        if output_viewer {
            terminal::configure_output_viewer(&mut terminal, &events);
        } else {
            let clipboard: Arc<dyn wezterm_term::Clipboard> =
                Arc::new(crate::clipboard::RemoteClipboard(remote_clipboard.clone()));
            terminal.set_clipboard(&clipboard);
            terminal.set_notification_handler(Box::new(crate::sound::Alerts {
                events: events.clone(),
                notices: notice_tx,
                player: player.clone(),
            }));
        }
        let frames = FrameStore::new(Snapshot::capture(
            &terminal,
            None,
            1,
            0,
            "Starting…".into(),
            0,
        ));
        let worker_frames = frames.clone();
        let live_frames = FrameStore::new((*frames.load()).clone());
        let worker_live_frames = live_frames.clone();
        let worker_prompts = prompts.clone();
        let worker_events = events.clone();
        let ssh_connection = ssh::ShareSlot::for_pane(pane_id);
        let (durable, lifecycle) = saved
            .filter(|_| matches!(source, Source::Ssh(_)))
            .map(ssh::DurableControl::new)
            .unzip();
        let durable = durable.map(Arc::new);
        let worker_durable = durable.clone();
        let mut sharing = ssh::Sharing::new(
            ssh_connection.clone(),
            connection.filter(|_| matches!(source, Source::Ssh(_))),
            lifecycle,
            startup,
        );
        sharing.launch_gate = launch_gate.map(|permits| ssh::LoginGate {
            permits,
            admitted_phase: crate::events::SshConnectionPhase::Connecting,
        });
        let shutdown_requested = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_shutdown = shutdown_requested.clone();
        let worker = thread::Builder::new()
            .name("terminal-session".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("creating terminal runtime");
                let failure_frames = worker_frames.clone();
                let failure_events = worker_events.clone();
                contain_worker_failure(&failure_frames, &failure_events, || {
                    runtime.block_on(run(
                        source,
                        terminal,
                        input,
                        writer,
                        transport_input,
                        worker_frames,
                        Services {
                            durable: worker_durable,
                            colors,
                            prompts: worker_prompts,
                            events: worker_events,
                            player: worker_player,
                            notices: notice_rx,
                            shutdown_requested: worker_shutdown,
                            live_frames: worker_live_frames,
                            sharing,
                            replay_ready: initial_grid.is_some(),
                        },
                    ))
                });
            })
            .expect("starting terminal worker");
        Self {
            pane_id,
            prompts,
            events,
            player,
            input: commands,
            frames,
            live_frames,
            remote_clipboard,
            ssh_connection,
            direct_ssh_shell,
            durable,
            shutdown_requested,
            worker: Some(worker),
        }
    }

    /// Begin irreversible teardown without joining the worker yet. Signal all
    /// panes being closed together before dropping the first session.
    pub fn request_shutdown(&self) {
        if self
            .shutdown_requested
            .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            return;
        }
        self.remote_clipboard
            .set_policy(RemoteClipboardPolicy::Disabled);
        self.events.close_restart();
        self.events.command_stream(None);
        self.events.notification_stream(None);
        let _ = self.input.send(Command::Shutdown);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.request_shutdown();
        // Finish recordings and transport cleanup before the owner goes away.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

async fn run(
    source: Source,
    mut terminal: wezterm_term::Terminal,
    mut commands: mpsc::UnboundedReceiver<Command>,
    mut writer: mpsc::UnboundedSender<TransportInput>,
    mut transport_input: mpsc::UnboundedReceiver<TransportInput>,
    frames: FrameStore,
    services: Services,
) {
    let Services {
        durable,
        mut colors,
        prompts,
        events,
        player,
        mut notices,
        shutdown_requested,
        live_frames,
        sharing,
        mut replay_ready,
    } = services;
    let mut size = terminal.get_size();
    let scrollback_lines = source.scrollback_lines();
    let mut applied_scheme = colors.effective();
    // A theme change between capturing the initial frame and starting this worker
    // must be reflected before we parse a peer's first color-scheme query.
    colors.sample();
    let (output_tx, mut output) = mpsc::channel(32);
    let is_demo = matches!(source, Source::Demo);
    let is_ssh = matches!(source, Source::Ssh(_));
    let is_timed_replay = source.is_timed_replay();
    let start_paused = source.recording_mode() == Some(WorkspaceRecordingMode::Paused);
    let interactive = is_ssh || matches!(source, Source::Local(_));
    // A durable backend may reconstruct an old screen at any time. Its OSC
    // 133 bytes cannot be used to announce a newly completed command.
    let live_commands = sharing.durable.is_none() && can_watch_commands(&source);
    let group_shell =
        direct_ssh_shell(&source, sharing.durable.is_some(), sharing.startup.as_ref());
    // Local drafts require the same input invalidation as SSH. Keep group
    // dispatch and reviewed assistant insertions restricted to direct SSH.
    let draft_shell = group_shell || (live_commands && integrated_powershell(&source));
    let mut prompt_matcher = events
        .group_prompt_pattern()
        .map(group_prompt::Matcher::new);
    terminal.set_track_primary_prints(prompt_matcher.is_some());
    let restartable = can_restart(live_commands, sharing.startup.as_ref());
    let published_ssh = sharing.published.clone();
    let mut launch =
        launch::Launcher::new(source.clone(), sharing, prompts.clone(), events.clone());
    let mut launch_id = 1u64;
    let mut phase = Phase::Running;
    let mut ssh_exit = None;
    let mut ssh_progress = None;
    let mut queued_before_connection = 0usize;
    let mut show_progress = interactive;
    let endpoint = match &source {
        Source::Ssh(options) => format!("{}@{}:{}", options.user, options.host, options.port),
        _ => String::new(),
    };
    let assets = crate::assets::Store::default();
    let sounds = crate::sound::worker(
        player.clone(),
        assets.clone(),
        events.clone(),
        shutdown_requested,
    );
    let mut asset_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut pending_pack = crate::assets::PendingPack::default();
    let mut status;
    let mut total_bytes = 0u64;
    let mut scroll_offset = 0usize;
    let mut read_only = false;
    let mut last_mouse = MouseEvent {
        kind: wezterm_term::MouseEventKind::Move,
        x: 0,
        y: 0,
        x_pixel_offset: 0,
        y_pixel_offset: 0,
        button: wezterm_term::MouseButton::None,
        modifiers: KeyModifiers::NONE,
    };
    let mut demo_loaded = false;
    let mut replay = None;
    let mut playback = None;
    let mut prepare_raw = |path: &Path, capture: anyhow::Result<RawView>| match capture {
        Ok(capture) => {
            replay = Some(capture);
            format!("Replay · {}", path.display())
        }
        Err(error) => format!("Replay: {error:#}"),
    };
    let mut transports = tokio::task::JoinSet::new();
    match source {
        Source::Local(_) | Source::Ssh(_) => {
            status = launch.start(&mut transports, size, transport_input, output_tx, None);
        }
        Source::Replay(ref path) | Source::ViewRecording(ref path) => {
            let capture = if matches!(source, Source::ViewRecording(_)) {
                RawView::open(path)
            } else {
                RawView::open_replay(path)
            };
            status = prepare_raw(path, capture);
            // Keep consuming engine replies; replay has no peer to answer them.
            transports.spawn(async move { while transport_input.recv().await.is_some() {} });
        }
        Source::TimedReplay(path) | Source::PausedReplay(path) => {
            let reader = timed_replay::Playback::open(path, start_paused);
            status = reader.label();
            playback = Some(reader);
            transports.spawn(async move { while transport_input.recv().await.is_some() {} });
        }
        Source::WorkspaceRecording(recording) => {
            let path = recording.path();
            if is_timed_replay {
                let reader = timed_replay::Playback::open_workspace(path.to_owned(), start_paused);
                status = reader.label();
                playback = Some(reader);
            } else {
                status = prepare_raw(path, recording.open_raw());
            }
            transports.spawn(async move { while transport_input.recv().await.is_some() {} });
        }
        Source::Demo => {
            status = "Terminal lab · F5 reload · Shift+PageUp/PageDown scroll · Ctrl+Shift+V paste"
                .into();
            transports.spawn(async move { while transport_input.recv().await.is_some() {} });
        }
    };
    let mut presentation = Presentation::new(frames.clone(), live_frames.clone());
    let mut copy_mark_reply: Option<tokio::sync::oneshot::Sender<bool>> = None;
    let mut search = crate::search::Search::default();
    let mut before_find = None;
    let mut find_moved = false;
    let mut search_origin = Arc::new(());
    let mut search_dirty = false;
    let mut search_refresh = tokio::time::Instant::now();
    let mut connection_generation = 0;
    let mut recorder: Option<crate::recorder::Recorder> = None;
    let mut inspecting = false;
    let mut published_running = None;
    // Compute timing statistics only on inspection, once per running capture.
    // A late command line, new capture or reconnect invalidates them below.
    let mut inspected_baseline = std::cell::OnceCell::new();
    let mut published_prompt = None;
    let mut waiting_for_output = false;
    let mut replay_label = None;
    let clipboard_origin = Arc::new(());
    let (observed, _) = tokio::sync::broadcast::channel::<Vec<u8>>(32);
    let notification_evictions = events.notification_evictions();
    loop {
        if replay_ready && let Some(capture) = replay.take() {
            if let Some((cols, rows)) = capture.grid {
                // v1 stores only the cell grid. Use the actual pane's cell
                // dimensions to lay out inline graphics on the first parse.
                size = TerminalSize {
                    cols,
                    rows,
                    pixel_width: size.pixel_width.saturating_mul(cols) / size.cols.max(1),
                    pixel_height: size.pixel_height.saturating_mul(rows) / size.rows.max(1),
                    ..size
                };
                resize_model(&mut terminal, size, &mut scroll_offset);
            }
            total_bytes = capture.bytes.len() as u64;
            scroll_offset = presentation.advance(
                &mut terminal,
                capture.bytes,
                scroll_offset,
                &status,
                total_bytes,
            );
        }
        if colors.effective() != applied_scheme {
            applied_scheme = colors.effective();
            terminal::set_color_scheme(&mut terminal, scrollback_lines, applied_scheme);
            presentation.dirty = true;
        }
        if let Some(version) = pending_pack.next(
            asset_task.is_some(),
            is_ssh && player.read().unwrap().sync_assets_enabled(),
            &assets.version(),
        ) {
            let input = writer.clone();
            let endpoint = endpoint.clone();
            let assets = assets.clone();
            let events = events.clone();
            asset_task = Some(tokio::spawn(async move {
                events.push(
                    "assets-syncing",
                    serde_json::json!({"pack_version":version}),
                );
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(1800),
                    crate::assets::sync(input, endpoint, version.clone(), assets),
                )
                .await;
                match result {
                    Ok(Ok(fetched)) => events.push(
                        "assets-ready",
                        serde_json::json!({"pack_version":version,"downloaded":fetched}),
                    ),
                    other => events.push(
                        "assets-error",
                        serde_json::json!({"pack_version":version,"error":format!("{other:?}")}),
                    ),
                }
            }));
        }
        if let Some(reader) = &playback
            && !reader.in_group
            && replay_label != Some(reader.label_key())
        {
            if replay_label.is_none_or(|(state, _)| state != reader.state) {
                events.set_replay_state(reader.state);
            }
            replay_label = Some(reader.label_key());
            status = reader.label();
        }
        if playback.as_ref().is_none_or(|reader| !reader.in_group) {
            let prompt = prompts.current();
            let prompt_id = prompt.as_ref().map(|p| p.id);
            presentation.publish(
                &terminal,
                scroll_offset,
                presentation::Metadata {
                    status: &status,
                    bytes: total_bytes,
                    search: &search,
                    prompt,
                    connection: connection_generation,
                },
            );
            // A queued bookmark jump must see the result of the preceding
            // toggle. Only acknowledge it once the new snapshot is readable.
            if let Some(reply) = copy_mark_reply.take() {
                let _ = reply.send(true);
            }
            if live_commands && !terminal.synchronized_output() {
                events.publish_review_change();
            }
            if prompt_id != published_prompt {
                published_prompt = prompt_id;
                events.ssh_prompt_changed();
            }
            if let Some(reader) = &mut playback {
                reader.published();
            }
        }
        if phase == Phase::PublishingExit {
            phase = Phase::Exited;
            let ssh_phase = is_ssh.then(|| {
                ssh_exit
                    .take()
                    .unwrap_or(crate::events::SshConnectionPhase::Disconnected)
            });
            events.pane_exited(launch_id, ssh_phase, restartable);
        }
        if live_commands {
            let running = terminal
                .running_command()
                .map(|command| (connection_generation, command));
            if running != published_running {
                inspected_baseline = std::cell::OnceCell::new();
                events.retain_running_capture(
                    running.as_ref().map(|(generation, command)| {
                        RunningCommandTarget::new(*generation, command)
                    }),
                );
                live_frames.set_running_command(running.clone());
                published_running = running;
            }
        }
        let mut inspected_transport = if inspecting {
            let (inspection, transport) = PaneInspection::read(
                &terminal,
                connection_generation,
                &published_ssh,
                &events,
                ssh_progress.as_ref(),
                &inspected_baseline,
            );
            frames.set_inspection(Some(inspection));
            transport
        } else {
            None
        };
        let (notification_expiry, watching_output) = events.notification_schedule();
        let animation_deadline = presentation.animation_deadline(&terminal);
        let replay_deadline = animation_deadline
            .into_iter()
            .chain(presentation.deadline)
            .min();
        tokio::select! {
            _ = async {
                if let Some(transport) = &mut inspected_transport {
                    let _ = transport.changed().await;
                }
            }, if inspected_transport.is_some() => {},
            step = async { playback.as_mut().unwrap().next(replay_deadline).await }, if playback.is_some() => {
                use crate::recorder::ReplayEvent;
                use timed_replay::Update;
                match step {
                    Update::Event(now, ReplayEvent::Output(bytes)) => {
                        presentation.replay_time(&mut terminal, now);
                        let anchor = (scroll_offset > 0 && !terminal.is_alt_screen_active()).then(||
                            terminal.screen().visible_row_to_stable_row(0) - scroll_offset as isize);
                        total_bytes += bytes.len() as u64;
                        scroll_offset = presentation.advance_at(&mut terminal, bytes, scroll_offset, &status, total_bytes, now);
                        presentation.replay_time(&mut terminal, now);
                        if let Some(anchor) = anchor && !terminal.is_alt_screen_active() {
                            scroll_offset = (terminal.screen().visible_row_to_stable_row(0) - anchor)
                                .clamp(0, crate::search::max_offset(&terminal) as isize) as usize;
                        }
                    }
                    Update::Event(now, ReplayEvent::Resize(new_size)) => {
                        presentation.replay_time(&mut terminal, now);
                        size = new_size;
                        resize_model(&mut terminal, size, &mut scroll_offset);
                        presentation.dirty = true;
                    }
                    Update::Clock(now) => presentation.replay_time(&mut terminal, now),
                    Update::State => {}
                }
                if search.open && !search_dirty {
                    search_dirty = true;
                    search_refresh = tokio::time::Instant::now() + std::time::Duration::from_millis(150);
                }
            }
            _ = colors.changed() => {},
            _ = notification_evictions.notified() => {
                if let Some(response) = events.expire_notifications() {
                    send_notification_reply(&writer, connection_generation, response);
                }
            },
            _ = async {
                if let Some(deadline) = notification_expiry {
                    tokio::time::sleep_until(deadline).await;
                }
            }, if notification_expiry.is_some() => {
                if watching_output {
                    events.check_output_watch(false);
                }
                if let Some(response) = events.expire_notifications() {
                    send_notification_reply(&writer, connection_generation, response);
                }
            },
            _ = async { if let Some(deadline)=animation_deadline {tokio::time::sleep_until(deadline).await;} }, if !is_timed_replay && animation_deadline.is_some() => {
                presentation.dirty |= terminal.advance_kitty_animations(std::time::Instant::now());
            },
            _=tokio::time::sleep_until(presentation.deadline.unwrap_or_else(||tokio::time::Instant::now()+std::time::Duration::from_secs(86400))),if !is_timed_replay && presentation.deadline.is_some()=>{
                let seq_before = terminal.current_seqno();
                presentation.expire(&mut terminal);
                if let Some(matcher) = &mut prompt_matcher
                    && connection_generation != 0
                    && prompts.current().is_none()
                {
                    matcher.observe_output(&terminal, seq_before, &events);
                }
            },
            _=prompts.changed()=>{},
            Some(notice)=notices.recv()=>match notice {
                crate::sound::Notice::Play(name) => sounds.submit(name),
                crate::sound::Notice::Pack(version)=> { pending_pack.announce(version); }
            },
            _ = async { if let Some(task)=asset_task.as_mut() { let _=task.await; } }, if asset_task.is_some() => { asset_task=None; },
            _ = tokio::time::sleep_until(search_refresh), if search.open && search_dirty => {
                search.refresh(&terminal, scroll_offset);
                search_dirty = false;
                presentation.dirty=true;
            }
            command = commands.recv() => {
                let queued_offline = queued_before_connection > 0;
                queued_before_connection = queued_before_connection.saturating_sub(1);
                let command = match command {
                    Some(Command::MirroredKeyboard(input)) => {
                        if input.connection != connection_generation
                            || events.shell_generation() != Some(input.connection)
                        {
                            continue;
                        }
                        Some(*input.input)
                    }
                    command => command,
                };
                let command = if phase != Phase::Running || queued_offline {
                    match command {
                        Some(Command::ClipboardPaste(_, reply)) => { let _ = reply.send(Err("No active terminal connection; clipboard text was not sent".into())); continue; }
                        Some(Command::SendGroupCommand { transcript, reply, .. }) => {
                            let reason = "The host is disconnected.";
                            transcript.reject_delivery(reason);
                            let _ = reply.send(Err(reason.into()));
                            continue;
                        }
                        Some(Command::InterruptGroupCommand { reply, .. }) => { let _ = reply.send(Err("The host is disconnected.".into())); continue; }
                        Some(Command::InterruptCommand { reply, .. }) => { let _ = reply.send(Err("No active terminal connection; Ctrl+C was not sent.".into())); continue; }
                        Some(Command::Raw(_, reply) | Command::ScopedRaw { reply, .. }) => { let _ = reply.send(Err("No active terminal connection; input was not sent".into())); continue; }
                        Some(Command::Sftp(job)) => { let _ = job.reply.send(Err("No active terminal connection; SFTP operation was not started".into())); continue; }
                        Some(Command::TriageTarget { reply, .. }) => { let _ = reply.send(Err("An active SSH connection is required for Linux performance diagnostics".into())); continue; }
                        Some(Command::SshHealthTarget { reply, .. }) => { let _ = reply.send(Err("An active SSH connection is required for SSH Health".into())); continue; }
                        Some(Command::RustmushTuiTarget { reply, .. }) => { let _ = reply.send(Err("An active SSH connection is required for RustMUSH TUI snapshots".into())); continue; }
                        Some(Command::NotificationReply(_)) => continue,
                        Some(Command::Focus(focused)) => { terminal.set_focus_without_reporting(focused); continue; }
                        Some(Command::Key {..} | Command::DetailedKey {..} | Command::Composed(_) | Command::Text(_) | Command::Paste(_) | Command::Mouse(_) | Command::MouseLeave { .. }) => continue,
                        Some(Command::Wheel(lines, _)) => Some(Command::Scroll(lines)),
                        other => other,
                    }
                } else { command };
                let command = if read_only {
                    match command {
                        Some(Command::Sftp(job)) if matches!(job.operation, crate::sftp::Operation::PutGroupFile { .. }) => {
                            let _ = job.reply.send(Err("Pane is read-only; upload was not started".into()));
                            continue;
                        }
                        Some(Command::ClipboardPaste(_, reply)) => { let _ = reply.send(Err("Pane input is read-only".into())); continue; }
                        Some(Command::SendGroupCommand { transcript, reply, .. }) => {
                            let reason = "Pane input is read-only.";
                            transcript.reject_delivery(reason);
                            let _ = reply.send(Err(reason.into()));
                            continue;
                        }
                        Some(Command::InterruptGroupCommand { reply, .. } | Command::InterruptCommand { reply, .. }) => { let _ = reply.send(Err("Pane input is read-only.".into())); continue; }
                        Some(Command::Raw(_, reply) | Command::ScopedRaw { reply, .. }) => {
                            let _ = reply.send(Err("Pane input is read-only".into()));
                            continue;
                        }
                        Some(Command::Key { .. } | Command::DetailedKey { .. } | Command::Mouse(_) | Command::MouseLeave { .. }
                            | Command::Text(_) | Command::Paste(_) | Command::Composed(_)) => continue,
                        Some(Command::Wheel(lines, _)) => Some(Command::Scroll(lines)),
                        other => other,
                    }
                } else { command };
                let command = match command {
                    Some(Command::ScopedRaw { connection, reply, .. })
                        if !interactive || connection != connection_generation =>
                    {
                        let reason = if interactive {
                            terminal::ScopedInput::Raw.stale_error()
                        } else {
                            "raw input requires an SSH or local shell"
                        };
                        let _ = reply.send(Err(reason.into()));
                        continue;
                    }
                    other => other,
                };
                if draft_shell && (prompt_matcher.is_some() || matches!(events.shell_prompt(), Some(
                    ShellPrompt::Ready(_) | ShellPrompt::Matched(_) | ShellPrompt::Opening
                ))) && match &command {
                    Some(Command::Key { key, modifiers, down, repeat }) =>
                        terminal::encode_key_input(&terminal, *key, *modifiers, *down, *repeat, &Default::default())
                            .is_ok_and(|wire| !wire.is_empty()),
                    Some(Command::DetailedKey { key, modifiers, down, repeat, details }) =>
                        terminal::encode_key_input(&terminal, *key, *modifiers, *down, *repeat, details)
                            .is_ok_and(|wire| !wire.is_empty()),
                    Some(Command::Paste(text) | Command::Text(text) | Command::Composed(text)) => !text.is_empty(),
                    Some(Command::Raw(bytes, _) | Command::ScopedRaw { bytes, .. }) => !bytes.is_empty(),
                    Some(Command::Mouse(_) | Command::MouseLeave { .. } | Command::Wheel(..)) => terminal.is_mouse_grabbed(),
                    // ConPTY requests focus notifications for the console itself.
                    // Focusing the local editor does not edit PSReadLine's buffer.
                    Some(Command::Focus(_)) => group_shell && terminal.focus_tracking_enabled(),
                    _ => false,
                } {
                    events.invalidate_shell_prompt();
                    if let Some(matcher) = &mut prompt_matcher { matcher.input_sent(); }
                }
                let mut changes_screen = matches!(&command,Some(Command::Resize(_) | Command::Key {..} | Command::DetailedKey {..} | Command::Paste(_) | Command::Text(_) | Command::Composed(_) | Command::ReloadDemo));
                let old_offset=scroll_offset;
                let discrete_jump = !search.open && matches!(&command, Some(
                    Command::JumpViewport(_) | Command::JumpEdge(_) | Command::Prompt(_)
                    | Command::RevealScrollbackBookmark { .. } | Command::RevealMatch(..)
                    | Command::RevealCommand { .. }
                ));
                let publish_jump = matches!(&command, Some(Command::RevealCommand { .. }));
                let find_step = matches!(&command, Some(
                    Command::Search { .. } | Command::SearchNavigate(_) | Command::SearchEdge { .. }
                    | Command::SearchMark { .. } | Command::SearchReveal { .. }
                ));
                presentation.dirty|=matches!(&command,Some(Command::Scroll(_) | Command::ScrollEdge(_) | Command::Wheel(..) | Command::Prompt(_) | Command::Search{..} | Command::SearchNavigate(_) | Command::SearchEdge { .. } | Command::SearchMark { .. } | Command::SearchClose | Command::SearchReturn | Command::ReloadDemo)) || (is_demo && changes_screen);
                let result = match command {
                    Some(Command::MirroredKeyboard(_)) => unreachable!("mirrored input was unwrapped above"),
                    Some(Command::SetGroupPrompt { expected, replacement, reply }) => {
                        let updated = if group_shell {
                            group_prompt::configure(&mut terminal, &mut prompt_matcher, &events, expected.as_ref(), replacement)
                        } else {
                            Err("Prompt setup requires a direct SSH pane.")
                        };
                        let _ = reply.send(updated);
                        Ok(())
                    }
                    Some(Command::SendGroupCommand { prompt, text, reply, execution, mut transcript }) => {
                        let kind = terminal::ScopedInput::GroupCommand(transcript.require_delivery());
                        let ready = match events.shell_prompt() {
                            Some(ShellPrompt::Ready(current)) => current == prompt && terminal.at_shell_input_start(),
                            Some(ShellPrompt::Matched(current)) => current == prompt && prompt_matcher
                                .as_ref().is_some_and(|matcher| matcher.still_matches(&terminal)),
                            _ => false,
                        };
                        let rejected = if !group_shell || player.read().unwrap().rustmush {
                            Some("Group commands require a direct SSH shell.")
                        } else if connection_generation != prompt.connection {
                            Some(kind.stale_error())
                        } else if prompts.current().is_some() {
                            Some("The host requires authentication.")
                        } else if terminal.is_alt_screen_active() {
                            Some("The host is on the alternate screen.")
                        } else if !crate::saved_commands::valid_command_text(&text) {
                            Some("Enter one command line of up to 4096 bytes.")
                        } else if !ready || !events.claim_shell_prompt(prompt) {
                            Some("The verified prompt changed before the command was sent.")
                        } else {
                            None
                        };
                        if let Some(reason) = rejected {
                            kind.reject(reply, reason);
                            continue;
                        }
                        match terminal::group_command_bytes(&terminal, &text) {
                            Ok(bytes) => {
                                if write_scoped_input(&writer, prompt.connection, bytes, reply, kind) {
                                    events.observe_group_command(prompt.connection, text, execution, transcript);
                                }
                            }
                            Err(error) => kind.reject(reply, &error.to_string()),
                        }
                        Ok(())
                    }
                    Some(Command::InterruptGroupCommand { target, reply }) => {
                        let kind = terminal::ScopedInput::GroupInterrupt(target);
                        let bytes = if !group_shell || player.read().unwrap().rustmush {
                            Err("Group interrupts require a direct SSH shell.".into())
                        } else if connection_generation != target.generation {
                            Err(kind.stale_error().into())
                        } else if prompts.current().is_some() {
                            Err("The host requires authentication.".into())
                        } else if !events.group_command_running(target) {
                            Err(terminal::GROUP_COMMAND_ENDED.into())
                        } else {
                            terminal::interrupt_bytes(&terminal).map_err(|error| error.to_string())
                        };
                        match bytes {
                            Ok(bytes) => { write_scoped_input(&writer, target.generation, bytes, reply, kind); }
                            Err(error) => { let _ = reply.send(Err(error)); }
                        }
                        Ok(())
                    }
                    Some(Command::InterruptCommand { start_token, reply }) => {
                        if !reply.is_closed() {
                            let dispatch = if prompts.current().is_some() {
                                Err("The host requires authentication.".into())
                            } else {
                                prepare_command_interrupt(&terminal, &events, connection_generation, start_token)
                            };
                            match dispatch {
                                Ok((bytes, permit)) => {
                                    write_scoped_input(
                                        &writer, connection_generation, bytes, reply,
                                        terminal::ScopedInput::CommandInterrupt(permit),
                                    );
                                }
                                Err(reason) => { let _ = reply.send(Err(reason)); }
                            }
                        }
                        Ok(())
                    }
                    Some(Command::DisconnectSshShell { connection, reply }) => {
                        let request = TransportInput::DisconnectShell { connection, reply };
                        if !group_shell || player.read().unwrap().rustmush {
                            request.reject_input("Disconnect requires a direct SSH shell.");
                        } else if phase != Phase::Running || connection_generation != connection {
                            request.reject_input("The SSH shell changed before disconnect.");
                        } else if let Err(error) = writer.send(request) {
                            error.0.reject_input("The SSH shell already closed.");
                        }
                        Ok(())
                    }
                    Some(Command::ClipboardPaste(request, reply)) => {
                        use clipboard::Decision;
                        if let ClipboardPaste::InsertDraft { prompt, text } = &request
                            && (!draft_shell || player.read().unwrap().rustmush
                                || reply.is_closed()
                                || prompts.current().is_some()
                                || !clipboard::claim_draft_prompt(
                                    &terminal, &events, connection_generation, *prompt, text,
                                ))
                        {
                            let _ = reply.send(Err("A fresh, empty shell prompt is required. The draft was not inserted.".into()));
                            continue;
                        }
                        if let ClipboardPaste::InsertReviewed { prompt, text } = &request {
                            // Never fall back to an inferred prompt. Validate in the
                            // input queue, after any edits or transport changes.
                            if !group_shell || player.read().unwrap().rustmush
                                || reply.is_closed()
                                || connection_generation != prompt.connection
                                || prompts.current().is_some()
                                || !ClipboardPaste::reviewable_line(text)
                                || events.shell_prompt() != Some(ShellPrompt::Ready(*prompt))
                                || !terminal.at_shell_input_start()
                                || !events.claim_reviewed_prompt(*prompt, text)
                            {
                                let _ = reply.send(Err("The original SSH prompt changed or is busy. No command was inserted.".into()));
                                continue;
                            }
                        }
                        if let ClipboardPaste::InsertHistory { connection, .. }
                            | ClipboardPaste::InsertArguments { connection, .. }
                            | ClipboardPaste::RecallHistory { connection, .. } = &request {
                            if !events.idle_shell(*connection)
                                || prompts.current().is_some()
                                || terminal.is_alt_screen_active()
                            {
                                let _ = reply.send(Err("The receiving pane needs an idle shell before it can insert a command.".into()));
                                continue;
                            }
                            if let ClipboardPaste::InsertHistory { command, text, .. } = &request
                                && !terminal.command_history().iter().any(|entry| entry.id == *command && entry.command.as_ref() == Some(text)) {
                                let _ = reply.send(Err("This command has left the source pane’s history.".into()));
                                continue;
                            }
                        }
                        if interactive && connection_generation == 0 {
                            let _ = reply.send(Err("The terminal is still connecting. Paste again when it is ready.".into()));
                            continue;
                        }
                        let action = request.evaluate(&clipboard_origin, connection_generation, terminal.bracketed_paste_enabled());
                        match action {
                            Err(error) => { let _ = reply.send(Err(error)); }
                            Ok(Decision::Confirm(pending)) => { let _ = reply.send(Ok(Some(pending))); }
                            Ok(Decision::Send { text, .. }) if text.is_empty() => { let _ = reply.send(Ok(None)); }
                            Ok(Decision::Send { text, raw }) if interactive => {
                                if draft_shell {
                                    events.invalidate_shell_prompt();
                                    if let Some(matcher) = &mut prompt_matcher { matcher.input_sent(); }
                                }
                                let bytes = if raw { text.into_bytes() } else {
                                    scroll_offset = 0;
                                    terminal.encode_paste(&text).into_bytes()
                                };
                                clipboard::write(&writer, connection_generation, bytes, reply);
                            }
                            Ok(Decision::Send { text, raw: false }) if is_demo => {
                                changes_screen = true;
                                scroll_offset = 0;
                                presentation.advance(&mut terminal, text.replace('\n', "\r\n"), 0, &status, total_bytes);
                                let _ = reply.send(Ok(None));
                            }
                            Ok(Decision::Send { .. }) => { let _ = reply.send(Err("Clipboard input requires an interactive terminal".into())); }
                        }
                        Ok(())
                    }
                    Some(Command::RestartExited(ClaimedRestart { token, login_permits })) => {
                        if phase == Phase::Exited && restartable && token == launch_id {
                            launch_id += 1;
                            ssh_progress = None;
                            phase = Phase::Restarting { reset: true };
                            search_origin = Arc::new(());
                            terminal.reset_connection();
                            events.set_terminal_activity(wezterm_term::Progress::None, None);
                            scroll_offset = 0;
                            last_mouse.button = wezterm_term::MouseButton::None;
                            let (tx, rx) = mpsc::unbounded_channel();
                            terminal::replace_transport(&mut terminal, tx.clone());
                            writer = tx;
                            let (output_tx, new_output) = mpsc::channel(32);
                            output = new_output;
                            let gate = login_permits.map(|permits| ssh::LoginGate {
                                permits,
                                admitted_phase: crate::events::SshConnectionPhase::Reconnecting { attempt: None },
                            });
                            status = launch.start(&mut transports, size, rx, output_tx, gate);
                            presentation.dirty = true;
                            search.refresh(&terminal, scroll_offset);
                        }
                        Ok(())
                    }
                    Some(Command::Shutdown) | None => break,
                    Some(Command::SetColorScheme(scheme)) => {
                        colors.choose(scheme);
                        Ok(())
                    }
                    Some(Command::SetDefaultCursorShape(shape)) => {
                        presentation.dirty |= terminal.set_default_cursor_shape(shape);
                        Ok(())
                    }
                    Some(Command::SetReadOnly(enabled)) => {
                        read_only = enabled;
                        if enabled {
                            events.cancel_command_interrupt();
                        }
                        if enabled && matches!(last_mouse.button, wezterm_term::MouseButton::Left | wezterm_term::MouseButton::Middle | wezterm_term::MouseButton::Right)
                            && last_mouse.kind != wezterm_term::MouseEventKind::Release {
                            let release = MouseEvent { kind: wezterm_term::MouseEventKind::Release, ..last_mouse };
                            last_mouse.button = wezterm_term::MouseButton::None;
                            terminal.mouse_event(release)
                        } else { Ok(()) }
                    }
                    Some(Command::Observe(reply))=>{let _=reply.send(observed.subscribe());Ok(())},
                    Some(Command::Record { path, timed, reply }) => {
                        let result = change_recording(&mut recorder, &events, path, size, interactive, timed);
                        let _ = reply.send(result.map_err(|e| format!("{e:#}")));
                        Ok(())
                    }
                    Some(Command::StartTimedRecordingIfLive { path, reply }) => {
                        let durable_phase = durable.as_ref().map(|d| d.state().phase);
                        let result = if can_start_native_recording(interactive, phase, durable_phase) {
                            change_recording(&mut recorder, &events, Some(path), size, interactive, true)
                        } else {
                            Err(anyhow::anyhow!("Pane has no live shell to record"))
                        };
                        let _ = reply.send(result.map_err(|e| format!("{e:#}")));
                        Ok(())
                    }
                    Some(Command::StopRecordingIfCurrent { id, reply }) => {
                        let result = stop_recording(&mut recorder, &events, Some(id));
                        let _ = reply.send(result.map_err(|e| format!("{e:#}")));
                        Ok(())
                    }
                    Some(Command::Authenticate(auth))=>{launch.set_authentication(auth.clone());let _=writer.send(TransportInput::Authenticate(auth));Ok(())},
                    Some(Command::Events(reply))=>{let _=reply.send(events.clone());Ok(())},
                    Some(Command::Frames(reply))=>{let _=reply.send(live_frames.clone());Ok(())},
                    Some(Command::DescribePane(reply)) => {
                        let frame = live_frames.load();
                        let ssh_transport_id = published_ssh.connection_at(frame.connection_generation)
                            .map(|link| link.transport_id());
                        let (connection, ssh_interruption) = events.connection_with_interruption();
                        let _ = reply.send(PaneDescription {
                            frame,
                            activity: events.activity_snapshot(),
                            watches: events.pane_watches(),
                            connection,
                            ssh_interruption,
                            ssh_transport_id,
                        });
                        Ok(())
                    }
                    Some(Command::TriageTarget { generation, reply }) => {
                        let result = (|| -> anyhow::Result<_> {
                            anyhow::ensure!(is_ssh && !player.read().unwrap().rustmush,
                                "Linux triage requires an SSH pane outside a game session");
                            let generation = generation.map_or(connection_generation, std::num::NonZeroU64::get);
                            ssh::TriageTarget::new(&published_ssh, generation)
                        })();
                        let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                        Ok(())
                    }
                    Some(Command::SshHealthTarget { generation, reply }) => {
                        let result = (|| -> anyhow::Result<_> {
                            anyhow::ensure!(is_ssh && !player.read().unwrap().rustmush,
                                "SSH Health requires a Linux SSH pane outside a game session");
                            let generation = generation.map_or(connection_generation, std::num::NonZeroU64::get);
                            ssh::health::Target::new(&published_ssh, generation)
                        })();
                        let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                        Ok(())
                    }
                    Some(Command::RustmushTuiTarget { generation, reply }) => {
                        let result = (|| -> anyhow::Result<_> {
                            anyhow::ensure!(is_ssh,
                                "RustMUSH TUI snapshot requires an active SSH pane");
                            let generation = generation.map_or(connection_generation, std::num::NonZeroU64::get);
                            ssh::health::Target::new(&published_ssh, generation)
                        })();
                        let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                        Ok(())
                    }
                    Some(Command::Inspect(enabled))=>{
                        inspecting=enabled;
                        if !enabled { frames.set_inspection(None); }
                        Ok(())
                    },
                    Some(Command::WatchOutput(expected, trigger)) => {
                        events.set_output_watch(expected, trigger);
                        Ok(())
                    }
                    Some(Command::WatchFind(expected, repeat)) => {
                        search.toggle_watch(&mut terminal, &events, expected, repeat);
                        Ok(())
                    }
                    Some(Command::WatchRunningCommand(target, armed)) => {
                        if terminal.running_command().is_some_and(|command| {
                            target == RunningCommandTarget::new(connection_generation, &command)
                        }) {
                            events.set_running_command_watch(target, armed);
                        }
                        Ok(())
                    }
                    Some(Command::ReadRunningOutput(start_token, reply)) => {
                        if !reply.is_closed() {
                            let _ = reply.send(read_running_output(
                                &terminal, &events, connection_generation, start_token,
                            ));
                        }
                        Ok(())
                    }
                    Some(Command::WaitRunningOutput { start_token, pattern, reply }) => {
                        if !reply.is_closed() {
                            match find_running_command(&terminal, &events, connection_generation, start_token) {
                                Ok(command) => {
                                    events.watch_running_output(
                                        RunningCommandTarget::new(connection_generation, &command),
                                        pattern, reply,
                                    );
                                    terminal.notify_running_shell_output();
                                    waiting_for_output = events.prune_command_waits();
                                }
                                Err(reason) => { let _ = reply.send(Err(reason)); }
                            }
                        }
                        Ok(())
                    }
                    Some(Command::WaitCommandCapture { start_token, reply }) => {
                        wait_for_capture(&terminal, &events, connection_generation, live_commands, start_token, reply);
                        Ok(())
                    }
                    Some(Command::PruneCommandWaits) => {
                        waiting_for_output = events.prune_command_waits();
                        Ok(())
                    }
                    Some(Command::ReadModes(reply)) => {
                        if !reply.is_closed() {
                            let (inspection, _) = PaneInspection::read(
                                &terminal, connection_generation, &published_ssh, &events, ssh_progress.as_ref(),
                                &inspected_baseline,
                            );
                            let _ = reply.send(inspection);
                        }
                        Ok(())
                    }
                    Some(Command::Replay { action, reply }) => {
                        if let Some(reader) = &mut playback {
                            if let Some(now) = reader.control(action, reply) {
                                presentation.replay_time(&mut terminal, now);
                            }
                        } else { let _ = reply.send(Err("Playback controls require a timed replay pane".into())); }
                        Ok(())
                    }
                    Some(Command::Sftp(job)) => {
                        if is_ssh {
                            if let Err(error) = writer.send(TransportInput::Sftp(job))
                                && let TransportInput::Sftp(job) = error.0 { let _ = job.reply.send(Err("SSH connection is closed".into())); }
                        } else { let _ = job.reply.send(Err("SFTP requires an SSH session".into())); }
                        Ok(())
                    }
                    Some(Command::Raw(bytes, reply)) => {
                        if interactive {
                            if let Err(error) = writer.send(TransportInput::Raw(bytes, reply))
                                && let TransportInput::Raw(_, reply) = error.0 { let _ = reply.send(Err("Terminal connection is closed".into())); }
                        } else { let _ = reply.send(Err("raw input requires an SSH or local shell".into())); }
                        Ok(())
                    }
                    Some(Command::ScopedRaw { connection, bytes, reply }) => {
                        let input = TransportInput::Scoped {
                            connection,
                            bytes,
                            reply,
                            kind: terminal::ScopedInput::Raw,
                        };
                        if let Err(error) = writer.send(input) {
                            error.0.reject_input("Terminal connection is closed");
                        }
                        Ok(())
                    }
                    Some(Command::Capture(reply)) => {
                        let _ = reply.send(presentation.capture());
                        Ok(())
                    }
                    Some(Command::TextFrame { view, reply }) => {
                        let updates = match view {
                            TextView::Screen => &live_frames,
                            TextView::Viewport => &frames,
                        };
                        let frame = updates.load();
                        let result = if prompts.current().is_some() || frame.prompt.is_some() {
                            Err("Cannot capture text during a credential or trust prompt")
                        } else if frame.connection_generation != connection_generation {
                            Err("The pane connection changed before capture")
                        } else {
                            Ok(TextFrame { frame, updates: updates.clone() })
                        };
                        let _ = reply.send(result);
                        Ok(())
                    }
                    Some(Command::ExportText { generation, reply }) => {
                        if !reply.is_closed() {
                            let result = if generation.is_some_and(|g| g.get() != connection_generation) {
                                Err("The pane connection changed before capture")
                            } else {
                                terminal::export_text(&terminal)
                            };
                            let _ = reply.send(result);
                        }
                        Ok(())
                    }
                    Some(Command::Key { key, modifiers, down,repeat }) => {
                        // Bare modifiers and key releases send nothing, so they keep the scrolled view.
                        if is_demo || terminal::encode_key_input(&terminal, key, modifiers, down, repeat, &Default::default())
                            .map_or(true, |wire| !wire.is_empty()) { scroll_offset = 0; }
                        if is_demo && down { demo_key(&mut terminal, key, modifiers); Ok(()) }
                        else { terminal::send_key_event(&mut terminal, &writer, key, modifiers, down,repeat) }
                    }
                    Some(Command::DetailedKey {key,details,modifiers,down,repeat}) => {
                        if is_demo || terminal::encode_key_input(&terminal, key, modifiers, down, repeat, &details)
                            .map_or(true, |wire| !wire.is_empty()) { scroll_offset = 0; }
                        if is_demo && down { if let Some(text)=details.text { scroll_offset = presentation.advance(&mut terminal,text,scroll_offset,&status,total_bytes); } else { demo_key(&mut terminal,key,modifiers); } Ok(()) }
                        else { terminal::send_key_event_detailed(&mut terminal,&writer,key,modifiers,down,repeat,&details) }
                    }
                    Some(Command::Paste(text)) => {
                        scroll_offset = 0;
                        if is_demo { scroll_offset = presentation.advance(&mut terminal,text.replace('\n', "\r\n"),scroll_offset,&status,total_bytes); Ok(()) } else { terminal.send_paste(&text) }
                    }
                    Some(Command::Text(text)) => {
                        scroll_offset = 0;
                        let mut result = Ok(());
                        for c in text.chars() {
                            if is_demo { demo_key(&mut terminal, KeyCode::Char(c), KeyModifiers::NONE); }
                            else if let Err(error) = terminal::send_key(&mut terminal, &writer, KeyCode::Char(c), KeyModifiers::NONE, true) { result = Err(error); break; }
                        }
                        result
                    }
                    Some(Command::Composed(text)) => {
                        scroll_offset = 0;
                        if is_demo {
                            for c in text.chars() {demo_key(&mut terminal,KeyCode::Char(c),KeyModifiers::NONE);}
                            Ok(())
                        } else {
                            writer.send(TransportInput::Data(text.into_bytes())).map_err(|_|anyhow::anyhow!("terminal transport closed"))
                        }
                    }
                    Some(Command::Resize(_)) if is_timed_replay => continue,
                    Some(Command::Resize(new_size)) => {
                        replay_ready |= has_cell_pixels(new_size);
                        if size != new_size || (is_demo && !demo_loaded) {
                            presentation.dirty=true;
                            size = new_size;
                            // Apply the PTY resize before its in-band notification reaches the peer.
                            let _ = writer.send(TransportInput::Resize(size));
                            let matched_before = prompt_matcher.as_ref()
                                .is_some_and(|matcher| matcher.still_matches(&terminal));
                            resize_model(&mut terminal, size, &mut scroll_offset);
                            if let Some(matcher) = &mut prompt_matcher {
                                matcher.resized(&terminal, matched_before, &events);
                            }
                            update_recording(&mut recorder, &events, |active| active.resize(size));
                            if is_demo && !demo_loaded {
                                let bytes = demo::bytes();
                                total_bytes += bytes.len() as u64;
                                scroll_offset = presentation.advance(&mut terminal,bytes,scroll_offset,&status,total_bytes);
                                demo_loaded = true;
                            }
                        }
                        Ok(())
                    }
                    Some(Command::Scroll(lines)) => {
                        if !terminal.is_alt_screen_active() { scroll_offset = scroll_offset.saturating_add_signed(lines).min(crate::search::max_offset(&terminal)); }
                        Ok(())
                    }
                    Some(Command::ClearScrollback) => {
                        if !terminal.is_alt_screen_active() && crate::search::max_offset(&terminal) > 0 {
                            terminal.erase_scrollback();
                            scroll_offset = 0;
                            search.refresh(&terminal, scroll_offset);
                            search_dirty = false;
                            presentation.scrollback_cleared(terminal.screen().visible_row_to_stable_row(0));
                        }
                        Ok(())
                    }
                    Some(Command::StepCopyMatch { screen, lifetime, from, direction, reply }) => {
                        let cancelled = || lifetime.strong_count() == 0 || reply.is_closed();
                        if !cancelled() {
                            let hit = if playback.as_ref().is_some_and(|reader| reader.in_group) {
                                Err("Terminal output is updating · Try again")
                            } else {
                                from.resolve(&search, &terminal, connection_generation, screen, direction, cancelled)
                            };
                            let _ = reply.send(hit);
                        }
                        continue;
                    }
                    Some(Command::CopyWord { screen, cursor, action, count, delimiters, reply }) => {
                        if !reply.is_closed() {
                            let target = if playback.as_ref().is_some_and(|reader| reader.in_group) {
                                None
                            } else {
                                action.resolve(&terminal, connection_generation, screen, cursor, count, &delimiters)
                            };
                            let _ = reply.send(target);
                        }
                        Ok(())
                    }
                    Some(Command::FindSelection(target, reply)) => {
                        if !reply.is_closed() {
                            let seed = if playback.as_ref().is_some_and(|reader| reader.in_group) {
                                None
                            } else {
                                target.read(&terminal, connection_generation)
                            };
                            let _ = reply.send(seed);
                        }
                        continue;
                    }
                    Some(Command::CompareSelection(target, reply)) => {
                        if !reply.is_closed() {
                            let result = if playback.as_ref().is_some_and(|reader| reader.in_group) {
                                Err("Terminal output is updating. Try again after the frame finishes.")
                            } else {
                                target.read(&terminal, connection_generation)
                            };
                            let _ = reply.send(result);
                        }
                        continue;
                    }
                    Some(Command::CopyRange { screen, selection, trim_block, reply }) => {
                        if !reply.is_closed() {
                            let result = if playback.as_ref().is_some_and(|reader| reader.in_group) {
                                Err("Terminal output is updating; try again after the frame finishes")
                            } else {
                                crate::copy_mode::selected_text(&terminal, connection_generation, screen, selection, trim_block)
                            };
                            let _ = reply.send(result);
                        }
                        Ok(())
                    }
                    Some(Command::SelectAll { screen, reply }) => {
                        if !reply.is_closed() {
                            let result = if playback.as_ref().is_some_and(|reader| reader.in_group) {
                                Err("Terminal output is updating; try again after the frame finishes")
                            } else {
                                crate::copy_mode::CopyMode::select_all(&terminal, connection_generation, screen, &frames.load())
                            };
                            let _ = reply.send(result);
                        }
                        Ok(())
                    }
                    Some(Command::ScrollRange(request)) => {
                        if request.available()
                            && let Some(offset) = request.offset(&terminal, connection_generation, scroll_offset)
                        {
                            let view = (offset != scroll_offset).then(||
                                presentation.scrolled_view(&terminal, offset, &search));
                            request.commit(|| {
                                if let Some(view) = view {
                                    scroll_offset = offset;
                                    presentation.publish_scroll(view);
                                }
                            });
                        }
                        // The viewport was already published before acknowledging UIA.
                        continue;
                    }
                    Some(Command::ScrollViewport(target) | Command::JumpViewport(target)) => {
                        if let Some(offset) = target.offset(&terminal, connection_generation) {
                            scroll_offset = offset;
                        }
                        Ok(())
                    }
                    Some(Command::JumpHistory { view, forward }) => {
                        if !search.open && let Some(offset) = presentation.jumps.navigate(
                            &terminal, connection_generation, scroll_offset, view, forward
                        ) {
                            scroll_offset = offset;
                        }
                        Ok(())
                    }
                    Some(Command::ToggleMatchBookmark { target, query, options }) => {
                        if search_dirty && search.open && !terminal.synchronized_output() {
                            search.refresh(&terminal, scroll_offset);
                            search_dirty = false;
                            presentation.dirty = true;
                        }
                        presentation.dirty |= target.toggle(&search, &mut terminal, connection_generation, &query, options);
                        Ok(())
                    }
                    Some(Command::ToggleScrollbackBookmark(target)) => {
                        presentation.dirty |= target.toggle(&mut terminal, connection_generation);
                        Ok(())
                    }
                    Some(Command::ToggleCopyBookmark(target, reply)) => {
                        if playback.as_ref().is_none_or(|reader| !reader.in_group)
                            && target.toggle(&mut terminal, connection_generation)
                        {
                            presentation.dirty = true;
                            copy_mark_reply = Some(reply);
                        } else {
                            let _ = reply.send(false);
                        }
                        Ok(())
                    }
                    Some(Command::ReadScrollbackBookmarks { screen, reply }) => {
                        if !reply.is_closed() {
                            let _ = reply.send(screen.list(&terminal, connection_generation));
                        }
                        Ok(())
                    }
                    Some(Command::ReadBookmarkLine { screen, key, observed, reply }) => {
                        if !reply.is_closed() {
                            let _ = reply.send(screen.line_text(&terminal, connection_generation, key, observed));
                        }
                        Ok(())
                    }
                    Some(Command::ReadBookmarkRange { screen, endpoints, output, reply }) => {
                        if !reply.is_closed() {
                            let _ = reply.send(screen.range_text(&terminal, connection_generation, endpoints, output));
                        }
                        Ok(())
                    }
                    Some(Command::EditScrollbackBookmark { screen, key, change, reply }) => {
                        let valid = screen.offset(&terminal, connection_generation, key).is_some();
                        if reply.send(valid).is_ok() && valid {
                            match change {
                                BookmarkChange::Rename(label) => {
                                    terminal.screen_mut().set_scrollback_bookmark_label(key.id, label.map(|s| s.as_str().to_owned()));
                                }
                                BookmarkChange::Remove => {
                                    presentation.dirty |= terminal.screen_mut().remove_scrollback_bookmark(key.id);
                                }
                            }
                        }
                        Ok(())
                    }
                    Some(Command::RevealScrollbackBookmark { screen, key, reply }) => {
                        let offset = screen.offset(&terminal, connection_generation, key);
                        if reply.send(offset.is_some()).is_ok() && let Some(offset) = offset {
                            scroll_offset = offset;
                        }
                        Ok(())
                    }
                    Some(Command::RevealMatch(generation, location)) => {
                        if generation == connection_generation && matches!(phase, Phase::Running)
                            && let Some(offset) = location.offset(&terminal, scroll_offset)
                        {
                            scroll_offset = offset;
                        }
                        Ok(())
                    }
                    Some(Command::ScrollTo(top)) => {
                        if !terminal.is_alt_screen_active() {
                            scroll_offset = terminal.screen().visible_row_to_stable_row(0).saturating_sub(top).max(0) as usize;
                            scroll_offset = scroll_offset.min(crate::search::max_offset(&terminal));
                        }
                        Ok(())
                    }
                    Some(Command::RevealCommand { connection, command, reply }) => {
                        let row = if connection != connection_generation {
                            Err("The pane has reconnected.")
                        } else if terminal.is_alt_screen_active() {
                            Err("Leave the alternate screen to show command output.")
                        } else if terminal.synchronized_output() {
                            Err("Terminal output is updating. Try again after the frame finishes.")
                        } else {
                            terminal.command_output_row(command).ok_or("This command’s output location is no longer available.")
                        };
                        match row {
                            Ok(row) => {
                                let top = terminal.screen().visible_row_to_stable_row(0);
                                let offset = top.saturating_sub(row).max(0) as usize;
                                if reply.send(Ok(())).is_ok() && offset != scroll_offset {
                                    scroll_offset = offset;
                                }
                            }
                            Err(error) => { let _ = reply.send(Err(error)); }
                        }
                        Ok(())
                    }
                    Some(Command::ScrollEdge(oldest) | Command::JumpEdge(oldest)) => { if !terminal.is_alt_screen_active() {scroll_offset = if oldest {crate::search::max_offset(&terminal)}else{0};} Ok(()) }
                    Some(Command::Prompt(direction)) => {scroll_offset = crate::search::prompt_offset(&mut terminal,scroll_offset,direction);Ok(())}
                    Some(Command::Search { query, sensitive, regex, whole_word }) => {
                        if !search.open {
                            before_find = crate::terminal::ScrollbackTarget::position(&terminal, connection_generation, scroll_offset);
                        }
                        let options = crate::search::SearchOptions { sensitive, regex, whole_word };
                        scroll_offset = search.configure_with_options(query, options, &terminal, scroll_offset);
                        search_dirty = false;
                        Ok(())
                    }
                    Some(Command::SearchNavigate(direction)) => {
                        if search_dirty {search.refresh(&terminal,scroll_offset);search_dirty=false;}
                        scroll_offset=search.navigate(direction,&terminal,scroll_offset);Ok(())
                    }
                    Some(Command::SearchMark { view, row, painted }) => {
                        if search.open && view.max_offset(&terminal, connection_generation).is_some() {
                            if search_dirty {search.refresh(&terminal,scroll_offset);search_dirty=false;}
                            scroll_offset = search.select_mark(row, &painted, &terminal, scroll_offset);
                        }
                        Ok(())
                    }
                    Some(Command::SearchEdge { newest }) => {
                        if search_dirty {search.refresh(&terminal,scroll_offset);search_dirty=false;}
                        scroll_offset=search.jump_to_edge(newest,&terminal,scroll_offset);Ok(())
                    }
                    Some(close @ (Command::SearchClose | Command::SearchReturn)) => {
                        if let Some(target) = before_find.take() && search.open {
                            if matches!(close, Command::SearchReturn) {
                                if let Some(offset) = target.offset(&terminal, connection_generation) {
                                    scroll_offset = offset;
                                }
                            } else if find_moved {
                                presentation.jumps.record(target, &terminal, connection_generation, scroll_offset);
                            }
                        }
                        find_moved = false;
                        search.open = false;
                        Ok(())
                    }
                    Some(Command::SearchCommand { target, link, reply }) => {
                        if !reply.is_closed() {
                            let range = if connection_generation == link.generation {
                                search.command_output_range(&terminal, target, link.id)
                            } else {
                                None
                            };
                            let _ = reply.send(range);
                        }
                        Ok(())
                    }
                    Some(Command::SearchReadCounts { target, group, reply }) => {
                        if !reply.is_closed() {
                            let result = search.inspect_values(&terminal, target, group, || reply.is_closed());
                            let _ = reply.send(result);
                        }
                        Ok(())
                    }
                    Some(Command::SearchReadLines { target, request, with_context, reply }) => {
                        if !reply.is_closed() {
                            let result = search.matching_lines(&terminal, target, request, with_context, || reply.is_closed());
                            let _ = reply.send(result);
                        }
                        Ok(())
                    }
                    Some(Command::WatchPaneSearch { expected, query, repeat, reply }) => {
                        if !reply.is_closed() {
                            let _ = reply.send(query.watch_lines(&mut terminal, &events, expected, repeat));
                        }
                        Ok(())
                    }
                    Some(Command::SearchPreview { query, reply }) => {
                        let preview = crate::search::PaneSearchPreview::scan(&terminal, &search_origin, query, || reply.is_closed());
                        let _ = reply.send(preview);
                        Ok(())
                    }
                    Some(Command::RefreshSearchPreview { anchor, reply }) => {
                        let preview = anchor.refresh(&terminal, &search_origin, || reply.is_closed());
                        let _ = reply.send(preview);
                        Ok(())
                    }
                    Some(Command::SearchPreviewAt { anchor, index, reply }) => {
                        let hit = anchor.preview_at(&terminal, &search_origin, index, || reply.is_closed());
                        let _ = reply.send(hit);
                        Ok(())
                    }
                    Some(Command::SearchPreviewContext { anchor, radius, reply }) => {
                        let lines = anchor.context_lines(&terminal, &search_origin, radius, || reply.is_closed());
                        let _ = reply.send(lines);
                        Ok(())
                    }
                    Some(Command::SearchPreviewPage { anchor, target, total, size, reply }) => {
                        let hits = anchor.browse_page(&terminal, &search_origin, target, total, size, || reply.is_closed());
                        let _ = reply.send(hits);
                        Ok(())
                    }
                    Some(Command::SearchReveal { query, anchor, reply }) => {
                        let prepared = anchor.prepare_reveal(&terminal, &search_origin, query, scroll_offset, || reply.is_closed());
                        if let Some((next, offset)) = prepared {
                            if reply.send(true).is_ok() {
                                if !search.open {
                                    before_find = crate::terminal::ScrollbackTarget::position(&terminal, connection_generation, scroll_offset);
                                }
                                search = next;
                                search_dirty = false;
                                scroll_offset = offset;
                                presentation.dirty = true;
                            }
                        } else {
                            let _ = reply.send(false);
                        }
                        Ok(())
                    }
                    Some(Command::Wheel(lines, modifiers)) => {
                        terminal::scroll_wheel(&mut terminal,&mut scroll_offset,last_mouse,lines,modifiers,player.read().unwrap().alternate_scroll_enabled())
                    }
                    Some(Command::Mouse(event)) => { last_mouse = event; terminal.mouse_event(event) },
                    Some(Command::MouseLeave { connection, modifiers }) => {
                        if connection == connection_generation { terminal.mouse_left(modifiers) } else { Ok(()) }
                    }
                    Some(Command::NotificationReply(response)) => {
                        send_notification_reply(&writer, connection_generation, response);
                        Ok(())
                    }
                    Some(Command::Focus(focused)) => { terminal.focus_changed(focused); Ok(()) }
                    Some(Command::ReloadDemo) => { if is_demo { scroll_offset = presentation.advance(&mut terminal,demo::bytes(),scroll_offset,&status,total_bytes); } Ok(()) }
                };
                if let Err(error) = result { status = format!("Input: {error:#}"); }
                if scroll_offset != old_offset {
                    find_moved |= find_step && search.open;
                    if discrete_jump && let Some(origin) = crate::terminal::ScrollbackTarget::position(
                        &terminal, connection_generation, old_offset
                    ) {
                        presentation.jumps.record(origin, &terminal, connection_generation, scroll_offset);
                    }
                    if publish_jump {
                        presentation.publish_scroll(presentation.scrolled_view(&terminal, scroll_offset, &search));
                    }
                    presentation.dirty = true;
                }
                if changes_screen && search.open && !search_dirty {search_dirty=true;search_refresh=tokio::time::Instant::now()+std::time::Duration::from_millis(150);}
            }
            event = output.recv(), if interactive && phase != Phase::Exited => {
                let Some(event) = event else {
                    // All sender clones are gone and every final Data/Status was processed.
                    // A transient disconnect with a scheduled reconnect never closes this queue.
                    terminal.clear_color_scheme_subscription();
                    terminal.clear_resize_subscription();
                    let joined = transports.join_next().await;
                    prompts.cancel();
                    terminal.set_line_observer(None);
                    events.command_stream(None);
                    events.notification_stream(None);
                    let program = if show_progress {
                        terminal.retire_running_program_statuses();
                        terminal.program_status().cloned()
                    } else {
                        None
                    };
                    events.set_terminal_activity(wezterm_term::Progress::None, program);
                    if let Some(task) = asset_task.take() { task.abort(); }
                    pending_pack = Default::default();
                    while let Ok(notice) = notices.try_recv() {
                        if let crate::sound::Notice::Play(name) = notice {
                            sounds.submit(name);
                        }
                    }
                    if let Some(Err(error)) = joined {
                        status = format!("Terminal transport failed: {error}");
                        if is_ssh {
                            ssh_exit = Some(crate::events::SshConnectionPhase::Failed(
                                crate::events::display_field(&status).into(),
                            ));
                        }
                    }
                    // A peer that exits halfway through a synchronized update
                    // cannot deliver an end marker. Publish its final image
                    // before making the restart token visible.
                    if terminal.synchronized_output() { presentation.expire(&mut terminal); }
                    presentation.dirty = true;
                    phase = Phase::PublishingExit;
                    continue;
                };
                let anchor = (scroll_offset>0 && !terminal.is_alt_screen_active()).then(||terminal.screen().visible_row_to_stable_row(0)-scroll_offset as isize);
                // Preserve mode transitions and data order even when the first paint
                // and a connection event arrive together in a single snapshot batch.
                let ready = std::iter::from_fn(|| output.try_recv().ok());
                for event in std::iter::once(event).chain(ready).take(8) {
                    match event {
                        ssh::Event::HerdrViewer => {
                            show_progress = false;
                            events.set_terminal_activity(wezterm_term::Progress::None, None);
                            terminal::configure_output_viewer(&mut terminal, &events);
                        }
                        ssh::Event::Disconnected => {
                            if is_ssh {
                                events.set_ssh_connection_phase(crate::events::SshConnectionPhase::Disconnected);
                            }
                            if let Some(matcher) = &mut prompt_matcher { matcher.reset(); }
                            terminal.clear_color_scheme_subscription();
                            terminal.clear_resize_subscription();
                            if let Phase::Restarting { reset } = &mut phase { *reset = false; }
                            terminal.set_line_observer(None);
                            events.command_stream(None);
                            events.notification_stream(None);
                            let program = if show_progress {
                                terminal.retire_running_program_statuses();
                                terminal.program_status().cloned()
                            } else {
                                None
                            };
                            events.set_terminal_activity(wezterm_term::Progress::None, program);
                            show_progress = interactive;
                        }
                        ssh::Event::Reconnecting(attempt) => {
                            ssh_progress = None;
                            events.set_ssh_connection_phase(crate::events::SshConnectionPhase::Reconnecting {
                                attempt: Some(attempt),
                            });
                        }
                        ssh::Event::ConnectionFailed(reason) => {
                            ssh_exit = Some(crate::events::SshConnectionPhase::Failed(
                                crate::events::display_field(&reason).into(),
                            ));
                            status = format!("SSH: {reason}");
                            log::info!("{status}");
                        }
                        ssh::Event::ConnectionStopped => {
                            ssh_progress = None;
                            ssh_exit = Some(crate::events::SshConnectionPhase::Stopped);
                            status = "SSH connection attempt stopped".into();
                        }
                        ssh::Event::ConnectionProgress(progress) => {
                            if ssh_progress.as_ref() != Some(&progress) {
                                events.push("ssh-step", serde_json::json!(progress.as_ref()));
                                ssh_progress = Some(progress);
                            }
                        }
                        ssh::Event::Data(bytes) => {
                            if watching_output && !bytes.is_empty() {
                                events.check_output_watch(true);
                            }
                            if observed.receiver_count() > 0 {
                                let _ = observed.send(bytes.clone());
                            }
                            update_recording(&mut recorder, &events, |active| active.write(&bytes));
                            total_bytes += bytes.len() as u64;
                            let before = terminal.get_progress();
                            let program_before = terminal.program_status().cloned();
                            let seq_before = terminal.current_seqno();
                            scroll_offset = presentation.advance(&mut terminal, bytes, scroll_offset, &status, total_bytes);
                            if group_shell || waiting_for_output {
                                terminal.notify_running_shell_output();
                                if waiting_for_output {
                                    waiting_for_output = events.prune_command_waits();
                                }
                            }
                            if let Some(matcher) = &mut prompt_matcher
                                && connection_generation != 0
                                && prompts.current().is_none()
                            {
                                matcher.observe_output(&terminal, seq_before, &events);
                            }
                            if draft_shell && !terminal.at_shell_input_start()
                                && matches!(events.shell_prompt(), Some(ShellPrompt::Ready(_)))
                            {
                                events.invalidate_shell_prompt();
                            }
                            if show_progress && (before != terminal.get_progress()
                                || program_before.as_ref() != terminal.program_status())
                            {
                                events.set_terminal_activity(terminal.get_progress(), terminal.program_status().cloned());
                            }
                        }
                        ssh::Event::Status(message) => {
                            log::info!("{message}");
                            status = message;
                        }
                        ssh::Event::SessionListUpdated(message) => {
                            status = message;
                            presentation.refresh_view = true;
                        }
                        ssh::Event::Connected(generation) => {
                            ssh_progress = None;
                            if let Some(matcher) = &mut prompt_matcher { matcher.reset(); }
                            search_origin = Arc::new(());
                            if matches!(phase, Phase::Restarting { .. }) {
                                // Anything already waiting in this FIFO predates the ready frame.
                                // Apply local configuration, but never deliver its queued user input.
                                queued_before_connection = commands.len();
                            }
                            if generation > 1 && !matches!(phase, Phase::Restarting { reset: true }) {
                                terminal.reset_connection();
                                events.set_terminal_activity(wezterm_term::Progress::None, None);
                                scroll_offset = 0;
                            }
                            presentation.dirty = true;
                            connection_generation = generation;
                            phase = Phase::Running;
                            terminal.set_line_observer(None);
                            events.command_stream(live_commands.then_some(generation));
                            events.notification_stream(interactive.then_some(generation));
                            events.terminal_connected(generation, is_ssh);
                        }
                    }
                }
                if let Some(anchor)=anchor && !terminal.is_alt_screen_active() {scroll_offset=(terminal.screen().visible_row_to_stable_row(0)-anchor).max(0).min(crate::search::max_offset(&terminal) as isize) as usize;}
                if search.open && !search_dirty {search_dirty=true;search_refresh=tokio::time::Instant::now()+std::time::Duration::from_millis(150);}
            }
        }
    }
    events.command_stream(None);
    events.notification_stream(None);
    drop(output);
    transports.shutdown().await;
    if let Some(task) = asset_task {
        task.abort();
    }
    if let Some(recorder) = recorder {
        let _ = finish_recording(recorder, &events);
    }
}

fn wait_for_capture(
    terminal: &wezterm_term::TerminalState,
    events: &crate::events::Events,
    generation: u64,
    live_commands: bool,
    start_token: u64,
    reply: tokio::sync::oneshot::Sender<crate::events::CommandCompletionResult>,
) {
    if reply.is_closed() {
        return;
    }
    if !live_commands {
        let _ = reply.send(Err("command start tokens require a live shell"));
        return;
    }
    if let Some(command) = terminal
        .command_history()
        .iter()
        .find(|command| command.start_token == Some(start_token))
    {
        let _ = reply.send(Ok(crate::events::CommandCompletionCapture {
            connection_generation: generation,
            command: command.clone(),
        }));
    } else if let Ok(command) = find_running_command(terminal, events, generation, start_token) {
        events.watch_command_completion(RunningCommandTarget::new(generation, &command), reply);
    } else {
        let _ = reply.send(Err(
            "that command capture is no longer running or retained in this pane",
        ));
    }
}

fn prepare_command_interrupt(
    terminal: &wezterm_term::Terminal,
    events: &crate::events::Events,
    generation: u64,
    start_token: u64,
) -> Result<(Vec<u8>, crate::events::CommandInterruptPermit), String> {
    let running = find_running_command(terminal, events, generation, start_token)?;
    let bytes = terminal::interrupt_bytes(terminal).map_err(|error| error.to_string())?;
    let permit = events
        .arm_command_interrupt(RunningCommandTarget::new(generation, &running))
        .ok_or(terminal::COMMAND_INTERRUPT_EXPIRED)?;
    Ok((bytes, permit))
}

fn read_running_output(
    terminal: &wezterm_term::TerminalState,
    events: &crate::events::Events,
    generation: u64,
    start_token: u64,
) -> Result<RunningCommandSample, &'static str> {
    let running = find_running_command(terminal, events, generation, start_token)?;
    Ok(RunningCommandSample {
        id: running.id,
        start_token,
        connection_generation: generation,
        output: sample_running_output(terminal),
    })
}

fn find_running_command(
    terminal: &wezterm_term::TerminalState,
    events: &crate::events::Events,
    generation: u64,
    start_token: u64,
) -> Result<wezterm_term::RunningCommand, &'static str> {
    terminal
        .running_command()
        .filter(|command| command.start_token == start_token)
        .filter(|_| events.shell_generation() == Some(generation))
        .ok_or("that command capture is no longer running in this pane")
}

fn sample_running_output(terminal: &wezterm_term::TerminalState) -> RunningCommandOutput {
    use RunningCommandOutput::*;
    if terminal.synchronized_output() {
        return Updating;
    }
    if terminal.is_alt_screen_active() {
        return AlternateScreen;
    }
    let Some(batch) = terminal.recent_running_command_output() else {
        return Unavailable;
    };
    let mut text = String::new();
    for (index, line) in batch.lines.iter().enumerate() {
        if index != 0 {
            text.push('\n');
        }
        text.push_str(&line.text);
        if line.shortened {
            text.push('…');
        }
    }
    Text {
        text,
        earlier_omitted: batch.gap,
    }
}

fn send_notification_reply(
    writer: &mpsc::UnboundedSender<TransportInput>,
    generation: u64,
    response: crate::events::NotificationResponse,
) {
    if response.connection == generation && !response.wire.is_empty() {
        let (reply, _) = tokio::sync::oneshot::channel();
        let _ = writer.send(TransportInput::Scoped {
            connection: generation,
            bytes: response.wire.concat().into_bytes(),
            reply,
            kind: terminal::ScopedInput::Notification,
        });
    }
}

fn write_scoped_input(
    writer: &mpsc::UnboundedSender<TransportInput>,
    connection: u64,
    bytes: Vec<u8>,
    reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    kind: terminal::ScopedInput,
) -> bool {
    match writer.send(TransportInput::Scoped {
        connection,
        bytes,
        reply,
        kind,
    }) {
        Ok(()) => true,
        Err(error) => {
            error.0.reject_input("The host connection closed.");
            false
        }
    }
}

fn can_watch_commands(source: &Source) -> bool {
    match source {
        Source::Ssh(options) => !options.durable,
        Source::Local(_) => true,
        Source::Replay(_)
        | Source::ViewRecording(_)
        | Source::TimedReplay(_)
        | Source::PausedReplay(_)
        | Source::WorkspaceRecording(_)
        | Source::Demo => false,
    }
}

fn can_restart(live_shell: bool, startup: Option<&crate::workspace::SshStartup>) -> bool {
    live_shell && startup.is_none_or(|recipe| recipe.command.is_empty())
}

pub fn integrated_powershell(source: &Source) -> bool {
    let Source::Local(local) = source else {
        return false;
    };
    local.powershell_integration
        && crate::options::LocalOptions::supports_powershell_integration(
            &local.executable,
            &local.args,
        )
}

fn direct_ssh_shell(
    source: &Source,
    managed: bool,
    startup: Option<&crate::workspace::SshStartup>,
) -> bool {
    !managed
        && matches!(source, Source::Ssh(ssh) if !ssh.durable && !ssh.player.rustmush)
        && startup.is_none_or(|launch| launch.command.is_empty())
}

fn resize_model(
    terminal: &mut wezterm_term::Terminal,
    size: TerminalSize,
    scroll_offset: &mut usize,
) {
    // Zooming a hidden pane resizes it immediately after a bookmark jump.
    // A fixed distance from the bottom would move the selected line.
    let mut top = (*scroll_offset != 0 && !terminal.is_alt_screen_active()).then(|| {
        terminal
            .screen()
            .visible_row_to_stable_row(0)
            .saturating_sub_unsigned(*scroll_offset)
    });
    terminal.resize_with_viewport(size, &mut top);
    terminal.notify_running_shell_output();
    if !terminal.is_alt_screen_active() {
        let live = terminal.screen().visible_row_to_stable_row(0);
        *scroll_offset = top
            .map_or(*scroll_offset, |row| {
                live.saturating_sub(row).max(0) as usize
            })
            .min(crate::search::max_offset(terminal));
    }
}

fn can_start_native_recording(
    interactive: bool,
    phase: Phase,
    durable: Option<ssh::DurablePhase>,
) -> bool {
    interactive
        && !matches!(phase, Phase::PublishingExit | Phase::Exited)
        && matches!(
            durable,
            None | Some(ssh::DurablePhase::Attached | ssh::DurablePhase::Direct)
        )
}

fn change_recording(
    recorder: &mut Option<crate::recorder::Recorder>,
    events: &crate::events::Events,
    path: Option<std::path::PathBuf>,
    size: TerminalSize,
    interactive: bool,
    timed: bool,
) -> anyhow::Result<serde_json::Value> {
    let Some(path) = path else {
        return stop_recording(recorder, events, None);
    };
    anyhow::ensure!(recorder.is_none(), "pane is already recording");
    let started = if timed {
        anyhow::ensure!(
            interactive,
            "timed recording requires an SSH or local shell"
        );
        crate::recorder::Recorder::start_timed(&path, size)?
    } else {
        crate::recorder::Recorder::start(&path, size)?
    };
    *recorder = Some(started);
    let id = events.recording_started(&path);
    Ok(serde_json::json!({"recording":true,"path":path,"id":id}))
}

fn stop_recording(
    recorder: &mut Option<crate::recorder::Recorder>,
    events: &crate::events::Events,
    expected: Option<u64>,
) -> anyhow::Result<serde_json::Value> {
    if let Some(id) = expected {
        anyhow::ensure!(events.recording() == Some(id), "recording has changed");
    }
    finish_recording(recorder.take().context("pane is not recording")?, events)
}

fn finish_recording(
    recorder: crate::recorder::Recorder,
    events: &crate::events::Events,
) -> anyhow::Result<serde_json::Value> {
    let bytes = recorder.bytes;
    let path = recorder.path.clone();
    recorder
        .finish()
        .inspect_err(|error| events.recording_error(format!("{error:#}")))?;
    events.recording_stopped(bytes);
    Ok(serde_json::json!({"recording":false,"path":path,"bytes":bytes}))
}

fn update_recording(
    recorder: &mut Option<crate::recorder::Recorder>,
    events: &crate::events::Events,
    action: impl FnOnce(&mut crate::recorder::Recorder) -> anyhow::Result<()>,
) {
    if let Some(active) = recorder
        && let Err(error) = action(active)
    {
        events.recording_error(error.to_string());
        if let Some(stopped) = recorder.take() {
            let _ = stopped.finish();
        }
    }
}

fn demo_key(terminal: &mut wezterm_term::Terminal, key: KeyCode, modifiers: KeyModifiers) {
    match key {
        KeyCode::Char('l') if modifiers.contains(KeyModifiers::CTRL) => {
            terminal.advance_bytes(b"\x1b[2J\x1b[Hlab> ")
        }
        KeyCode::Char('\r') => terminal.advance_bytes(b"\r\nlab> "),
        KeyCode::Char('\u{8}') => terminal.advance_bytes(b"\x08 \x08"),
        KeyCode::Char(c) if !c.is_control() && !modifiers.contains(KeyModifiers::CTRL) => {
            let mut buffer = [0; 4];
            terminal.advance_bytes(c.encode_utf8(&mut buffer).as_bytes());
        }
        _ => {}
    }
}

pub fn benchmark() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let mut terminal = terminal::create(
        TerminalSize {
            rows: 40,
            cols: 120,
            ..TerminalSize::default()
        },
        tx,
    );
    let line = b"\x1b[38;2;126;204;250m2026-10-21\x1b[0m parser / scrollback / ANSI benchmark: 0123456789 abcdefghijklmnopqrstuvwxyz\r\n";
    let block: Vec<u8> = line.repeat(512);
    let started = std::time::Instant::now();
    for _ in 0..256 {
        terminal.advance_bytes(&block);
    }
    let bytes = block.len() * 256;
    let elapsed = started.elapsed();
    println!(
        "Engine-only replay: {:.1} MiB in {:.3}s ({:.1} MiB/s). Excludes SSH, snapshots, and rendering.",
        bytes as f64 / 1048576.0,
        elapsed.as_secs_f64(),
        bytes as f64 / 1048576.0 / elapsed.as_secs_f64()
    );
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    #[test]
    fn directory_splits_require_an_interactive_direct_ssh_launch() {
        let mut ssh: crate::options::SshOptions = serde_json::from_value(
            serde_json::json!({"user":"user","host":"localhost","auth":"none"}),
        )
        .unwrap();
        let directory =
            crate::workspace::SshStartup::new(&ssh, "/work".into(), String::new()).unwrap();
        let command =
            crate::workspace::SshStartup::new(&ssh, "/work".into(), "tail -f log".into()).unwrap();
        let ordinary = Source::Ssh(ssh.clone());
        assert!(direct_ssh_shell(&ordinary, false, None));
        assert!(direct_ssh_shell(&ordinary, false, Some(&directory)));
        assert!(!direct_ssh_shell(&ordinary, false, Some(&command)));
        assert!(!direct_ssh_shell(&ordinary, true, None));
        assert!(!direct_ssh_shell(&Source::Demo, false, None));
        ssh.durable = true;
        assert!(!direct_ssh_shell(&Source::Ssh(ssh.clone()), false, None));
        ssh.durable = false;
        ssh.player.rustmush = true;
        assert!(!direct_ssh_shell(&Source::Ssh(ssh), false, None));
    }

    #[test]
    fn local_drafts_require_opted_in_interactive_powershell_without_enabling_ssh_actions() {
        let mut shell: crate::options::LocalOptions =
            serde_json::from_value(serde_json::json!({"executable": "pwsh"})).unwrap();
        assert!(!integrated_powershell(&Source::Local(shell.clone())));
        shell.powershell_integration = true;
        shell.args.push("-NoProfile".into());
        assert!(integrated_powershell(&Source::Local(shell.clone())));
        assert!(!direct_ssh_shell(
            &Source::Local(shell.clone()),
            false,
            None
        ));
        shell.args.push("-Command".into());
        assert!(!integrated_powershell(&Source::Local(shell.clone())));
        shell.args.clear();
        shell.executable = "cmd.exe".into();
        assert!(!integrated_powershell(&Source::Local(shell)));
    }

    #[test]
    fn exact_completion_can_read_retained_results_after_the_shell_exits() {
        let (writer, _) = mpsc::unbounded_channel();
        let mut terminal = terminal::create(TerminalSize::default(), writer);
        let events = crate::events::Events::default();
        terminal.advance_bytes(b"\x1b]133;C\x07saved");
        let original = terminal.running_command().unwrap();
        terminal.advance_bytes(b"\x1b]133;D;6\x07");
        let fetch = |live, token| {
            let (reply, mut response) = tokio::sync::oneshot::channel();
            wait_for_capture(&terminal, &events, 4, live, token, reply);
            response.try_recv().unwrap()
        };
        let found = fetch(true, original.start_token).unwrap();
        assert_eq!(found.connection_generation, 4);
        assert_eq!(found.command.exit_code, Some(6));
        assert_eq!(found.command.output.as_deref().unwrap(), "saved");
        assert!(fetch(true, original.start_token + 1).is_err());
        assert!(fetch(false, original.start_token).is_err());
    }

    #[test]
    fn running_output_reads_only_the_selected_capture_and_bounds_the_tail() {
        use RunningCommandOutput::{AlternateScreen, Text, Updating};
        let (writer, _) = mpsc::unbounded_channel();
        let mut terminal = terminal::create(
            TerminalSize {
                cols: 12,
                rows: 4,
                ..Default::default()
            },
            writer,
        );
        let events = crate::events::Events::default();
        events.command_stream(Some(8));
        terminal.advance_bytes(b"$ build\r\n\x1b]133;C\x07abcdefghijklmno\r\npartial");
        let start_token = terminal.running_command().unwrap().start_token;
        let read = |terminal: &wezterm_term::Terminal| {
            read_running_output(terminal, &events, 8, start_token).map(|sample| sample.output)
        };
        assert!(matches!(
            read(&terminal),
            Ok(Text { text, earlier_omitted: false }) if text == "abcdefghijklmno\npartial"
        ));

        terminal.advance_bytes(b"\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\nlast");
        assert!(matches!(
            read(&terminal),
            Ok(Text { text, earlier_omitted: true }) if text == "3\n4\n5\n6\n7\nlast"
        ));
        terminal.advance_bytes(b"\x1b[?2026h-new");
        assert!(matches!(read(&terminal), Ok(Updating)));
        terminal.advance_bytes(b"\x1b[?2026l");
        assert!(matches!(read(&terminal), Ok(Text { text, .. }) if text.ends_with("last-new")));

        terminal.advance_bytes(b"\x1b[?1049hTUI");
        assert!(matches!(read(&terminal), Ok(AlternateScreen)));
        terminal.advance_bytes(b"\x1b[?1049l");
        assert!(matches!(read(&terminal), Ok(Text { text, .. }) if text.ends_with("last-new")));
        events.command_stream(Some(9));
        assert!(read(&terminal).is_err());
        events.command_stream(Some(8));
        let old_id = terminal.running_command().unwrap().id;
        terminal.advance_bytes(b"\x1b]133;C\x07replacement");
        let replacement = terminal.running_command().unwrap();
        assert_eq!(replacement.id, old_id);
        assert_ne!(replacement.start_token, start_token);
        assert!(read(&terminal).is_err());
        assert!(matches!(
            read_running_output(&terminal, &events, 8, replacement.start_token).unwrap().output,
            Text { text, .. } if text == "replacement"
        ));
        terminal.advance_bytes(b"\x1b]133;D;0\x07\x1b]133;C\x07other");
        assert!(read(&terminal).is_err());
    }

    #[test]
    fn command_watch_accepts_live_shells_and_excludes_reconstructed_streams() {
        let mut ssh: crate::options::SshOptions = serde_json::from_value(
            serde_json::json!({"user":"user","host":"localhost","auth":"none"}),
        )
        .unwrap();
        assert!(can_watch_commands(&Source::Ssh(ssh.clone())));
        let directory =
            crate::workspace::SshStartup::new(&ssh, "/work".into(), String::new()).unwrap();
        let command =
            crate::workspace::SshStartup::new(&ssh, "/work".into(), "build".into()).unwrap();
        assert!(can_restart(true, None) && can_restart(true, Some(&directory)));
        assert!(!can_restart(true, Some(&command)) && !can_restart(false, None));
        ssh.durable = true;
        assert!(!can_watch_commands(&Source::Ssh(ssh)));
        assert!(can_watch_commands(&Source::Local(
            crate::options::LocalOptions {
                executable: "pwsh".into(),
                args: Vec::new(),
                cwd: None,
                powershell_integration: false,
                command_notifications: Default::default(),
                long_command_seconds: Default::default(),
                scrollback_lines: Default::default(),
                color_scheme: Default::default(),
                font_size: None,
                tab_color: Default::default(),
            }
        )));
        assert!(!can_watch_commands(&Source::Demo));
        assert!(!can_watch_commands(&Source::Replay("history.vt".into())));
    }

    #[test]
    fn panic_publishes_a_visible_failure_and_preserves_last_committed_pixels() {
        let (writer, _) = mpsc::unbounded_channel();
        let terminal = terminal::create(Default::default(), writer);
        let frames = FrameStore::new(Snapshot::capture(&terminal, None, 1, 0, "ready".into(), 0));
        let events = crate::events::Events::default();
        let before = frames.load();
        contain_worker_failure(&frames, &events, || panic!("injected engine failure"));
        let after = frames.load();
        assert_eq!(events.since(0).events[0].kind, "session-error");
        assert!(after.status.contains("Terminal engine failed"));
        assert_eq!(after.generation, before.generation + 1);
        assert_eq!(after.rows, before.rows);
    }
}
