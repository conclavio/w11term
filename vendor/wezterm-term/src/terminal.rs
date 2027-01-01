use super::*;
use crate::terminalstate::performer::Performer;
use std::sync::Arc;
pub use wezterm_escape_parser::osc::{FinalTermPromptKind, FinalTermSemanticPrompt};
use wezterm_escape_parser::parser::Parser;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "use_serde", derive(Serialize, Deserialize))]
pub enum ClipboardSelection {
    Clipboard,
    PrimarySelection,
}

pub trait Clipboard: Send + Sync {
    /// Whether clipboard writes are a configured capability of this terminal.
    fn writes_enabled(&self) -> bool {
        true
    }

    fn set_contents(
        &self,
        selection: ClipboardSelection,
        data: Option<String>,
    ) -> anyhow::Result<()>;
}

impl Clipboard for Box<dyn Clipboard> {
    fn writes_enabled(&self) -> bool {
        self.as_ref().writes_enabled()
    }

    fn set_contents(
        &self,
        selection: ClipboardSelection,
        data: Option<String>,
    ) -> anyhow::Result<()> {
        self.as_ref().set_contents(selection, data)
    }
}

pub trait DeviceControlHandler: Send + Sync {
    fn handle_device_control(&mut self, _control: wezterm_escape_parser::DeviceControlMode);
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "use_serde", derive(Serialize, Deserialize))]
pub enum Progress {
    #[default]
    None,
    Percentage(u8),
    Error(u8),
    Paused(u8),
    Indeterminate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "use_serde", derive(Serialize, Deserialize))]
pub enum Alert {
    /// Application extension; names-only sound/asset commands are validated by the host.
    W11termOsc440(Vec<Vec<u8>>),
    Bell,
    ToastNotification {
        /// The title text for the notification.
        title: Option<String>,
        /// The message body
        body: String,
        /// Whether clicking on the notification should focus the
        /// window/tab/pane that generated it
        focus: bool,
    },
    CurrentWorkingDirectoryChanged,
    IconTitleChanged(Option<String>),
    WindowTitleChanged(String),
    TabTitleChanged(Option<String>),
    /// When the color palette has been updated
    PaletteChanged,
    /// A UserVar has changed value
    SetUserVar {
        name: String,
        value: String,
    },
    /// When something bumps the seqno in the terminal model and
    /// the terminal is not focused
    OutputSinceFocusLost,
    /// A change to the progress bar state
    Progress(Progress),
}

pub struct ShellCommandCompletion<'a> {
    pub command: &'a Arc<crate::CompletedCommand>,
    pub had_output_start: bool,
}

pub trait AlertHandler: Send + Sync {
    fn alert(&mut self, alert: Alert);

    /// A Kitty OSC 99 request. The embedding decides how to display notifications.
    fn kitty_notification(&mut self, _metadata: &[u8], _payload: &[u8]) -> Vec<String> {
        Vec::new()
    }

    /// Live primary-screen markers and the command capture they opened or completed.
    fn semantic_prompt(
        &mut self,
        _marker: &FinalTermSemanticPrompt,
        _started: Option<(u64, Option<&str>)>,
        _completed: Option<ShellCommandCompletion<'_>>,
    ) {
    }
    /// A resize repeated the input marker at the same primary-screen input
    /// boundary. Return true only if the host still owns an unused prompt.
    /// Otherwise this marker follows the normal semantic_prompt path.
    fn refresh_shell_input(&mut self) -> bool {
        false
    }
    /// The first output start marker for the current primary-screen command.
    fn shell_command_started(&mut self, _id: u64, _start_token: u64, _started_unix_ms: u64) {}
    /// A shell may report the command line after marking the start of its output.
    fn shell_command_line(&mut self, _id: u64, _label: Option<&str>) {}
    fn live_shell_output(
        &mut self,
        _id: u64,
        _label: Option<&str>,
        _start_token: Option<u64>,
        _output: crate::LiveCommandOutput<'_>,
    ) {
    }
    fn terminal_reset(&mut self) {}
}

pub trait DownloadHandler: Send + Sync {
    fn save_to_downloads(&self, name: Option<String>, data: Vec<u8>);
}

/// Represents an instance of a terminal emulator.
pub struct Terminal {
    /// The terminal model/state
    state: TerminalState,
    /// Baseline terminal escape sequence parser
    parser: Parser,
}

impl Deref for Terminal {
    type Target = TerminalState;

    fn deref(&self) -> &TerminalState {
        &self.state
    }
}

impl DerefMut for Terminal {
    fn deref_mut(&mut self) -> &mut TerminalState {
        &mut self.state
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, FromDynamic, ToDynamic)]
#[cfg_attr(feature = "use_serde", derive(Serialize, Deserialize))]
pub struct TerminalSize {
    pub rows: usize,
    pub cols: usize,
    pub pixel_width: usize,
    pub pixel_height: usize,
    pub dpi: u32,
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
            dpi: 0,
        }
    }
}

impl Terminal {
    /// Begin a new remote transport without interpreting an unfinished escape
    /// sequence from the old connection. Primary scrollback is retained.
    pub fn reset_connection(&mut self) {
        self.parser = Parser::new();
        self.state.reset_connection();
    }

    /// Construct a new Terminal.
    /// `physical_rows` and `physical_cols` describe the dimensions
    /// of the visible portion of the terminal display in terms of
    /// the number of text cells.
    ///
    /// `pixel_width` and `pixel_height` describe the dimensions of
    /// that same visible area but in pixels.
    ///
    /// `term_program` and `term_version` are required to identify
    /// the host terminal program; they are used to respond to the
    /// terminal identification sequence `\033[>q`.
    ///
    /// `writer` is anything that implements `std::io::Write`; it
    /// is used to send input to the connected program; both keyboard
    /// and mouse input is encoded and written to that stream, as
    /// are answerback responses to a number of escape sequences.
    pub fn new(
        size: TerminalSize,
        config: Arc<dyn TerminalConfiguration + Send + Sync>,
        term_program: &str,
        term_version: &str,
        // writing to the writer sends data to input of the pty
        writer: Box<dyn std::io::Write + Send>,
    ) -> Terminal {
        Terminal {
            state: TerminalState::new(size, config, term_program, term_version, writer),
            parser: Parser::new(),
        }
    }

    /// Construct a terminal whose sink already enqueues writes without blocking.
    /// Input and device replies enter that queue before the calling operation returns.
    pub fn with_nonblocking_writer(
        size: TerminalSize,
        config: Arc<dyn TerminalConfiguration + Send + Sync>,
        term_program: &str,
        term_version: &str,
        writer: Box<dyn std::io::Write + Send>,
    ) -> Terminal {
        Terminal {
            state: TerminalState::with_nonblocking_writer(
                size,
                config,
                term_program,
                term_version,
                writer,
            ),
            parser: Parser::new(),
        }
    }

    /// Feed the terminal parser a slice of bytes from the output
    /// of the associated program.
    /// The slice is not required to be a complete sequence of escape
    /// characters; it is valid to feed in chunks of data as they arrive.
    /// The output is parsed and applied to the terminal model.
    pub fn advance_bytes<B: AsRef<[u8]>>(&mut self, bytes: B) {
        self.advance_bytes_with_sync(bytes, |_, _| {});
    }

    /// Notify the embedding at parsed synchronized-output boundaries. Text is
    /// flushed by Performer before a mode action, so this state is complete.
    pub fn advance_bytes_with_sync<B: AsRef<[u8]>>(
        &mut self,
        bytes: B,
        mut boundary: impl FnMut(&TerminalState, bool),
    ) {
        self.state.increment_seqno();
        self.state.swap_parser_writer();
        {
            let bytes = bytes.as_ref();

            let mut performer = Performer::new(&mut self.state);

            self.parser.parse(bytes, |action| {
                let before = performer.synchronized_output();
                performer.perform(action);
                let after = performer.synchronized_output();
                if before != after {
                    boundary(&performer, after);
                    // Separate row revisions across boundaries in the same read.
                    performer.increment_seqno();
                }
            });
        }
        self.state.swap_parser_writer();
        self.trigger_unseen_output_notif();
    }

    pub fn perform_actions(&mut self, actions: Vec<wezterm_escape_parser::Action>) {
        self.state.increment_seqno();
        self.state.swap_parser_writer();
        {
            let mut performer = Performer::new(&mut self.state);
            for action in actions {
                performer.perform(action);
            }
        }
        self.state.swap_parser_writer();
        self.trigger_unseen_output_notif();
    }
}
