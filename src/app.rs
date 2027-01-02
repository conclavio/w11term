use crate::input::PaneTextFormat;
use crate::{
    input::{
        InView, KeyboardBridge, MarkAction, PickerStage, SearchField, Shortcut, SwitcherInput,
    },
    renderer::{Metrics, PADDING, Renderer, STATUS_HEIGHT},
};
use anyhow::Context as _;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    path::Path,
    rc::Rc,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use w11term::{
    appearance::{Appearance, CursorGuide, DefaultCursorStyle, installed_fonts},
    clipboard::RemoteClipboardAccess,
    control::{Pane, Registry, Server},
    credential_vault::CredentialRef,
    interaction::{
        Link, MultiLinePasteWarning, Point, Selection, TabNumbers, TabPlacement, TabSwitcherMode,
        TabWidth, ToolbarMode, link_at, safe_terminal_url, safe_url,
    },
    options::{
        AgentPipe, Authentication, ColorScheme, CommandNotifications, LocalOptions,
        LongCommandSeconds, ProfileTextSize, Profiles, ScrollbackLines, Source, SshKeepalive,
        SshOptions, TabColor, TerminalType,
    },
    pane_layout::{Arrangement, Axis, Direction},
    profiles::{ProfileSnapshot, ProfileStore},
    session::{Command, PanePreferences, Session},
    shortcuts::Action as KeyAction,
    tabs::{
        BalancedPanes, LayoutDirection, PaneBalance, PaneHistoryTarget, PaneRestore, PaneRotation,
        PaneSwap, TabId, Tabs,
    },
};
use wezterm_term::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind, TerminalSize};
use windows_canvas::{Canvas, Invalidator};
use windows_reactor::*;

const NEW_PROFILE: &str = "New Profile…";
const LAB: &str = "Terminal lab";
const RESTART_EXITED_PANE: &str = "Restart exited pane";
const STOP_SSH_ATTEMPT: &str = "Stop SSH attempt";
const RETRY_SSH_NOW: &str = "Retry SSH now";
const PIN_TAB: &str = "Pin tab";
const UNPIN_TAB: &str = "Unpin tab";

fn tab_pin_command(label: &str) -> Option<bool> {
    match label {
        PIN_TAB => Some(true),
        UNPIN_TAB => Some(false),
        _ => None,
    }
}

mod agent_key_picker;
mod attention;
mod bulk_tab_close;
mod capture_process;
mod clipboard_paste;
mod close_review;
mod command_history;
mod config_import;
mod control_resize;
mod file_drawer;
mod file_picker;
mod find_alert;
mod find_bookmark;
mod find_copy;
mod find_highlights;
mod find_history;
mod folder_revoke;
mod folder_shares;
mod folder_sharing_state;
mod host_groups;
mod identity_picker;
mod keyboard_settings;
mod live_profile;
mod local_forwards;
mod local_profile;
mod pane_drop;
mod pane_text_size;
mod pattern_settings;
mod profile_dotfiles;
mod profile_field;
mod profile_form;
mod profile_forwards;
mod profile_jumps;
mod profile_shortcut;
mod profile_test;
mod profile_tools;
mod saved_commands;
mod settings_search;
mod shell_check;
mod shell_insert;
mod shell_setup;
mod tool_download;
mod tool_profile_audit;
mod vault_forget;
mod word_delimiters;
mod wsl_path;
use file_drawer::{FileAction, FileDrawer};
#[cfg(feature = "ui-smoke")]
mod accessibility_smoke;
mod command_palette;
mod command_reference;
mod command_template;
mod diagnostics;
mod directory_split;
mod disconnect_ssh;
mod durable_view;
mod explorer;
mod explorer_settings;
mod flame_graph;
mod health;
#[cfg(feature = "ui-smoke")]
mod ime_smoke;
mod inspector;
mod keyboard_copy;
mod keyboard_hints;
#[cfg(feature = "ui-smoke")]
mod local_smoke;
mod log_index;
mod log_navigation;
mod log_results;
mod log_text;
mod openrouter_assistance;
mod packet_capture;
mod pane_broadcast;
mod pane_colors;
mod pane_menu;
mod pane_picker;
mod pane_text;
mod pane_view;
mod pointer_links;
mod previous_pane;
mod profile_query;
mod quick_connect;
mod recordings;
mod saved_searches;
mod scrollback_bar;
mod session_browser;
mod sftp_transfers;
mod sidebar_resize;
mod split_map;
#[cfg(feature = "ui-smoke")]
mod split_smoke;
mod ssh_report;
mod ssh_status;
mod syscall_view;
mod tab_caption;
mod tab_colors;
mod tab_header_menu;
mod tab_sidebar;
mod tab_switcher;
mod tab_title;
mod tab_windows;
mod taskbar;
mod text_diff;
mod text_export;
mod text_size;
mod timeline_bundle_job;
mod title_tools;
mod triage;
mod visual_bell;
mod windows_release;
pub use tab_windows::WindowLaunch;
mod workspace_view;
use pane_view::PaneSurface;
use tab_switcher::{TabSwitcher, WindowSwitcher};

#[derive(Clone, Default)]
struct Login {
    answers: Vec<zeroize::Zeroizing<String>>,
    remember_ssh_key: bool,
}

impl Login {
    fn new(prompt: Option<&w11term::prompts::Prompt>) -> Self {
        use w11term::prompts::Question;
        let count = match prompt.map(|p| &p.question) {
            Some(Question::Authentication { challenges, .. }) => challenges.len(),
            Some(Question::IdentityPassphrase { .. }) => 1,
            _ => 0,
        };
        Self {
            answers: vec![zeroize::Zeroizing::new(String::new()); count],
            remember_ssh_key: false,
        }
    }
}

struct LiveTab {
    pane_name: Option<w11term::tabs::TabTitle>,
    forwards: Box<local_forwards::Routes>,
    folder_sharing: Option<w11term::folder_grants::PaneShares>,
    read_only: Rc<Cell<bool>>,
    startup: Option<Box<w11term::workspace::SshStartup>>,
    observed_frame: u64,
    shell_check: Option<shell_check::Watch>,
    files: Box<FileDrawer>,
    discovery: Option<session_browser::Browser>,
    copy_output_unavailable: Option<&'static str>,
    failed_command_jumps: [bool; 2],
    bookmark_actions: [bool; 4],
    can_clear_scrollback: bool,
    split_directory_report: Option<Arc<str>>,
    confirm_end: bool,
    durable_phase: Option<w11term::ssh::DurablePhase>,
    color_scheme: ColorScheme,
    source: Source,
    profile_name: Option<String>,
    pane_font_size: Cell<Option<f32>>,
    surface: PaneSurface,
    device_busy: bool,
    device_message: Option<String>,
    session: Box<Session>,
    last_size: Rc<Cell<Option<TerminalSize>>>,
    error: Option<String>,
    selection: Rc<RefCell<Option<Selection>>>,
    hover: Rc<RefCell<Option<pointer_links::Hover>>>,
    remote_mouse: RemoteMouse,
    // Store the resolved destination only between press and release.
    clicked_link: Option<Box<pointer_links::Click>>,
    last_click: Option<(Instant, Point, u8)>,
    scroll_direction: isize,
    scroll_tick: bool,
    gesture: u64,
    find: Box<Find>,
    draft: Box<pane_picker::CommandDraft>,
    prompt_id: Option<u64>,
    login: Login,
    connection_generation: u64,
}
struct Find {
    open: bool,
    copy_notice: Option<(u64, Option<usize>, &'static str)>,
    copy_serial: u64,
    query: String,
    history: find_history::History,
    highlights: find_highlights::State,
    sensitive: bool,
    regex: bool,
    whole_word: bool,
    pending: bool,
    epoch: u64,
    input: ElementRef<TextBox>,
    focused: bool,
}
enum FindMove {
    Step(isize),
    Edge { newest: bool },
}
#[derive(Clone, Copy)]
pub enum FindOption {
    Case,
    Regex,
    WholeWord,
}
impl LiveTab {
    fn dialog_open(&self) -> bool {
        self.files.entry_dialog_open()
            || self.session.frames.load().prompt.is_some()
            || self.session.prompts.current().is_some()
    }

    fn read_find_selection(
        &self,
        selection: w11term::interaction::FindSelection,
        ctx: &ComponentContext<TerminalApp>,
        ready: impl FnOnce(Arc<w11term::interaction::FindSelection>, String) -> Message + Send + 'static,
    ) {
        let target = Arc::new(selection);
        let (reply, rx) = tokio::sync::oneshot::channel();
        if self
            .session
            .input
            .send(Command::FindSelection(target.clone(), reply))
            .is_ok()
        {
            ctx.spawn_background(move |_| {
                rx.blocking_recv()
                    .ok()
                    .flatten()
                    .map_or(Message::ControlIdle, |seed| ready(target, seed))
            });
        }
    }

    fn close_find(&mut self, restore_view: bool) {
        if self.find.open {
            self.find
                .remember(self.session.frames.load().search.as_ref());
        }
        self.find.open = false;
        self.find.history.reset(false);
        self.find.focused = false;
        self.find.epoch += 1;
        let _ = self.session.input.send(if restore_view {
            Command::SearchReturn
        } else {
            Command::SearchClose
        });
    }

    fn find_available(&self) -> bool {
        !self.device_busy
            && !self.browsing_sessions()
            && self.prompt_id.is_none()
            && self.session.frames.load().prompt.is_none()
            && self.session.prompts.current().is_none()
    }

    fn reconcile_selection(&mut self, frame: &w11term::terminal::Snapshot) -> bool {
        let mut selection = self.selection.borrow_mut();
        if selection.as_mut().is_some_and(|s| {
            s.alternate != frame.alternate
                || s.cols != frame.cols
                || !s.reconcile_scrollback_clear(frame)
        }) {
            selection.take();
            self.scroll_direction = 0;
            return true;
        }
        false
    }

    fn reset_transport_input(&mut self, keyboard: &KeyboardBridge) {
        self.remote_mouse = RemoteMouse::default();
        self.end_pointer_gesture();
        keyboard.reset_keys(&self.session.input);
    }

    fn end_pointer_gesture(&mut self) {
        self.surface.scrollbar.cancel();
        if let Some(release) = self.remote_mouse.release() {
            let _ = self.session.input.send(Command::Mouse(release));
        }
        self.finish_mouse_leave();
        if let Some(selection) = self.selection.borrow_mut().as_mut() {
            selection.finish_drag();
        }
        self.clicked_link = None;
        self.scroll_direction = 0;
        self.scroll_tick = false;
        self.gesture += 1;
    }

    fn mouse_left(&mut self, modifiers: KeyModifiers) {
        let connection = self.session.frames.load().connection_generation;
        self.remote_mouse.pending_leave = Some((connection, modifiers));
        self.finish_mouse_leave();
    }

    fn finish_mouse_leave(&mut self) {
        if self.remote_mouse.held.is_none()
            && let Some((connection, modifiers)) = self.remote_mouse.pending_leave.take()
        {
            let _ = self.session.input.send(Command::MouseLeave {
                connection,
                modifiers,
            });
        }
    }

    fn browsing_sessions(&self) -> bool {
        self.discovery.is_some()
            && self
                .session
                .durable_state()
                .is_some_and(|state| state.phase.is_browser())
    }
}

// The window that received a press also owns its release, even if capture is
// interrupted or the pane's live session moves to another window.
#[derive(Default)]
struct RemoteMouse {
    held: Option<MouseEvent>,
    pending_leave: Option<(u64, KeyModifiers)>,
}

impl RemoteMouse {
    fn event(&mut self, mut event: MouseEvent) -> Option<MouseEvent> {
        match event.kind {
            MouseEventKind::Press if event.button == MouseButton::None => return None,
            MouseEventKind::Press => self.held = Some(event),
            MouseEventKind::Release => event.button = self.held.take()?.button,
            MouseEventKind::Move => {
                if let Some(held) = &mut self.held {
                    *held = MouseEvent {
                        button: held.button,
                        ..event
                    };
                } else if event.button != MouseButton::None {
                    // A drag that began in another pane or transport is not this stream's input.
                    return None;
                }
            }
        }
        Some(event)
    }

    fn release(&mut self) -> Option<MouseEvent> {
        self.held.take().map(|event| MouseEvent {
            kind: MouseEventKind::Release,
            ..event
        })
    }
}

impl Default for Find {
    fn default() -> Self {
        Self {
            open: false,
            copy_notice: None,
            copy_serial: 0,
            query: String::new(),
            history: Default::default(),
            highlights: Default::default(),
            sensitive: false,
            regex: false,
            whole_word: false,
            pending: false,
            epoch: 0,
            input: ElementRef::new(),
            focused: false,
        }
    }
}
impl Find {
    fn options(&self) -> w11term::search::SearchOptions {
        w11term::search::SearchOptions {
            sensitive: self.sensitive,
            regex: self.regex,
            whole_word: self.whole_word,
        }
    }

    fn same_origin(
        requested: Option<clipboard_paste::Origin>,
        current: Option<clipboard_paste::Origin>,
    ) -> bool {
        requested.is_some() && requested == current
    }

    fn accept_selection(&mut self, epoch: u64, seed: String) -> bool {
        if !self.open || self.epoch != epoch {
            return false;
        }
        self.set_literal(seed);
        true
    }

    fn set_literal(&mut self, seed: String) {
        self.history.reset(false);
        self.query = seed;
        self.regex = false;
        self.whole_word = false;
    }

    fn matches(&self, result: &w11term::search::SearchSnapshot) -> bool {
        result.query == self.query
            && result.sensitive == self.sensitive
            && result.regex == self.regex
            && result.whole_word == self.whole_word
    }

    fn apply(&mut self, session: &Session) {
        self.pending = session
            .input
            .send(Command::Search {
                query: self.query.clone(),
                sensitive: self.sensitive,
                regex: self.regex,
                whole_word: self.whole_word,
            })
            .is_err();
    }

    fn limit_query(text: &mut String, regex: bool) {
        let limit = w11term::search::MAX_QUERY_BYTES;
        if text.len() > limit {
            // Keep one overflowing scalar in regex mode so an oversized paste
            // stays invalid until corrected. Literal Find retains its old cap.
            let end = if regex {
                text.ceil_char_boundary(limit + 1)
            } else {
                text.floor_char_boundary(limit)
            };
            text.truncate(end);
        }
    }

    fn status(&self, result: Option<&w11term::search::SearchSnapshot>) -> String {
        if self.query.is_empty() {
            return "Find in scrollback".into();
        }
        let Some(result) = result.filter(|result| self.matches(result)) else {
            return "Searching…".into();
        };
        if let Some(error) = &result.error {
            return if self.regex {
                format!("Invalid regex — {error}. Edit the pattern or turn off Regex.")
            } else {
                error.clone()
            };
        }
        let mut count = if result.total == 0 {
            "No matches".into()
        } else {
            format!(
                "{} / {}{}",
                result.selected.map_or(0, |i| i + 1),
                result.total,
                if result.truncated { "+" } else { "" }
            )
        };
        if result
            .page
            .is_some_and(w11term::search::FindPage::is_middle)
        {
            count.push_str(" · More on both sides");
        } else if result.truncated && result.newest_window {
            count.push_str(" · Newest matches");
        }
        if result.incomplete {
            count.push_str(" · Some long lines were skipped");
        }
        if let Some((epoch, selected, notice)) = self.copy_notice
            && epoch == self.epoch
            && selected == result.selected
            && result.matched_text.is_some()
        {
            count.push_str(" · ");
            count.push_str(notice);
        } else if matches!(
            result.matched_text,
            Some(w11term::search::MatchText::TooLong)
        ) {
            count.push_str(" · Match exceeds the 64 KiB copy limit");
        }
        count
    }
}

#[derive(Clone, Copy)]
pub enum InteractionField {
    VisualBell,
    ApplicationTabTitles,
    TabSidebar,
    RestoreWindowOnTabSwitch,
    FailedCommandMarks,
    StickyCommandContext,
    CopyOnSelect,
    SendCtrlVToTerminal,
    LargePasteWarning,
    TrimBlock,
    TrimPaste,
    Snap,
    ScrollZoom,
    FocusFollowsMouse,
    DetectUrls,
    Osc52,
    Osc52ForegroundOnly,
}

const MULTILINE_PASTE_CHOICES: [(MultiLinePasteWarning, &str); 3] = [
    (MultiLinePasteWarning::Automatic, "Automatic"),
    (MultiLinePasteWarning::Always, "Always"),
    (MultiLinePasteWarning::Never, "Never"),
];

enum SettingsEditor {
    Keyboard(keyboard_settings::KeyboardPage),
    Patterns(pattern_settings::PatternPage),
    SavedCommands(saved_commands::Editor),
    ToolProfileAudit(tool_profile_audit::AuditPage),
    WordDelimiters(word_delimiters::Editor),
}
enum Page {
    LocalForwards(local_forwards::Panel),
    ForwardOverview(String),
    SharedFolders(folder_shares::Panel),
    Attention(attention::AttentionState),
    SftpTransfers(Option<file_drawer::TransferId>),
    CommandHistory(command_history::HistoryPage),
    HostGroup(Box<host_groups::HostGroup>),
    Terminal(LiveTab),
    LocalProfile(local_profile::Draft),
    ImportConfig(config_import::ImportPage),
    SyscallTrace(Box<syscall_view::PageState>),
    OpenRouter(Box<openrouter_assistance::PageState>),
    Workspaces(workspace_view::WorkspacePage),
    Settings(Option<SettingsEditor>),
    NewProfile(Box<ProfileDraft>),
    QuickConnect(quick_connect::Draft),
}
struct AppTab {
    label: String,
    page: Page,
}

impl AppTab {
    fn ssh_profile_copy(base: ProfileSnapshot, name: String, folder: Option<String>) -> Self {
        let label = format!("Duplicate {}", base.name);
        let mut copy = ProfileDraft::from_options(name, &base.copy_options());
        copy.origin = DraftOrigin::Copy(base);
        if let Some(path) = folder {
            copy.remote_starting_directory = path;
            copy.expanded.insert(profile_form::Section::Connection);
        }
        Self {
            label,
            page: Page::NewProfile(Box::new(copy)),
        }
    }

    fn request_shutdown(&self) {
        if let Page::Terminal(live) = &self.page {
            live.session.request_shutdown();
        }
    }

    fn pane_name(&self) -> Option<&w11term::tabs::TabTitle> {
        match &self.page {
            Page::Terminal(live) => live.pane_name.as_ref(),
            _ => None,
        }
    }

    fn exited_pane(&self) -> Option<ExitedPane> {
        let Page::Terminal(live) = &self.page else {
            return None;
        };
        Some(ExitedPane {
            pane: live.session.pane_id,
            token: live.session.events.restart_token()?,
        })
    }

    fn pending_pane_attempt(&self) -> Option<PendingPaneAttempt> {
        let Page::Terminal(live) = &self.page else {
            return None;
        };
        Some(PendingPaneAttempt {
            pane: live.session.pane_id,
            token: live.session.events.pending_ssh_attempt()?,
        })
    }

    fn pending_pane_retry(&self) -> Option<PendingPaneRetry> {
        let Page::Terminal(live) = &self.page else {
            return None;
        };
        Some(PendingPaneRetry {
            pane: live.session.pane_id,
            token: live.session.events.pending_ssh_retry()?,
        })
    }

    fn profile_name(&self) -> Option<&str> {
        match &self.page {
            Page::Terminal(live) => live.profile_name.as_deref(),
            _ => None,
        }
    }

    fn with_profile(mut self, name: Option<String>) -> Self {
        if let Page::Terminal(live) = &mut self.page {
            live.profile_name = name;
        }
        self
    }

    fn ssh_profile_name(&self) -> Option<&str> {
        match &self.page {
            Page::Terminal(live) if matches!(live.source, Source::Ssh(_)) => {
                live.profile_name.as_deref()
            }
            _ => None,
        }
    }

    fn pane_id(&self) -> Option<u64> {
        match &self.page {
            Page::Terminal(tab) => Some(tab.session.pane_id),
            _ => None,
        }
    }

    fn visited_terminal(&self) -> Option<u64> {
        match &self.page {
            Page::Terminal(tab) if !tab.browsing_sessions() => Some(tab.session.pane_id),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
enum DraftOrigin<T = ProfileSnapshot> {
    #[default]
    New,
    Edit(T),
    Copy(T),
}
impl<T> DraftOrigin<T> {
    fn editing(&self) -> Option<&T> {
        match self {
            Self::Edit(base) => Some(base),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct ProfileDraft {
    origin: DraftOrigin,
    expanded: std::collections::BTreeSet<profile_form::Section>,
    reveal: Option<profile_form::FieldTarget>,
    test: profile_test::State,
    folder_revoke: folder_revoke::Editor,
    vault_forget: Box<vault_forget::Editor>,
    confirm_delete: bool,
    proxy_jump: Vec<w11term::options::JumpHost>,
    jump_editor: profile_jumps::Editor,
    local_forwards: Vec<w11term::options::LocalForwardPreset>,
    compact_setup: bool,
    setup_source: Option<(
        profile_dotfiles::account::Section,
        command_reference::ToolPane,
    )>,
    dotfiles: Box<profile_dotfiles::Editor>,
    tool_bundle: Box<profile_tools::Editor>,
    forward_editor: profile_forwards::Editor,
    durable: bool,
    saved: bool,
    name: String,
    host: String,
    user: String,
    port: String,
    connect_timeout: String,
    remote_starting_directory: String,
    keepalive_interval: String,
    keepalive_max: String,
    reconnect_window: String,
    color_scheme: ColorScheme,
    font_size: String,
    tab_color: TabColor,
    command_notifications: CommandNotifications,
    long_command_seconds: String,
    scrollback_lines: String,
    terminal_preset: usize,
    custom_terminal: String,
    identity: String,
    certificate: String,
    agent_fingerprint: String,
    agent_pipe: String,
    credential_ref: Option<CredentialRef>,
    fingerprint: String,
    host_key_alias: String,
    group_prompt: String,
    authentication: usize,
    error: Option<String>,
    player: w11term::options::PlayerOptions,
    device: Option<w11term::keys::DeviceKey>,
    generating: bool,
}

impl Default for ProfileDraft {
    fn default() -> Self {
        let keepalive = SshKeepalive::default();
        let player = w11term::options::PlayerOptions::default();
        Self {
            origin: DraftOrigin::New,
            expanded: Default::default(),
            reveal: None,
            test: Default::default(),
            folder_revoke: Default::default(),
            vault_forget: Default::default(),
            confirm_delete: false,
            proxy_jump: Vec::new(),
            jump_editor: Default::default(),
            local_forwards: Vec::new(),
            setup_source: None,
            compact_setup: false,
            dotfiles: Default::default(),
            tool_bundle: Default::default(),
            forward_editor: Default::default(),
            durable: false,
            saved: false,
            name: String::new(),
            host: String::new(),
            user: String::new(),
            port: "22".into(),
            connect_timeout: String::new(),
            remote_starting_directory: String::new(),
            keepalive_interval: keepalive.interval_seconds.to_string(),
            keepalive_max: keepalive.max_unanswered.to_string(),
            reconnect_window: player.reconnect_window_seconds.to_string(),
            color_scheme: ColorScheme::default(),
            font_size: String::new(),
            tab_color: TabColor::default(),
            command_notifications: Default::default(),
            long_command_seconds: LongCommandSeconds::default().to_string(),
            scrollback_lines: ScrollbackLines::default().to_string(),
            terminal_preset: 0,
            custom_terminal: String::new(),
            identity: String::new(),
            certificate: String::new(),
            agent_fingerprint: String::new(),
            agent_pipe: String::new(),
            credential_ref: None,
            fingerprint: String::new(),
            host_key_alias: String::new(),
            group_prompt: String::new(),
            authentication: 0,
            error: None,
            player,
            device: None,
            generating: false,
        }
    }
}

impl ProfileDraft {
    fn edit(&mut self, field: Field, text: String) {
        let target = match field {
            Field::Name => &mut self.name,
            Field::Host => &mut self.host,
            Field::User => &mut self.user,
            Field::Port => &mut self.port,
            Field::KeepaliveInterval => &mut self.keepalive_interval,
            Field::ConnectTimeout => &mut self.connect_timeout,
            Field::RemoteStartingDirectory => &mut self.remote_starting_directory,
            Field::KeepaliveMax => &mut self.keepalive_max,
            Field::ReconnectWindow => &mut self.reconnect_window,
            Field::ScrollbackLines => &mut self.scrollback_lines,
            Field::LongCommandSeconds => &mut self.long_command_seconds,
            Field::FontSize => &mut self.font_size,
            Field::CustomTerminal => &mut self.custom_terminal,
            Field::Identity => &mut self.identity,
            Field::Certificate => &mut self.certificate,
            Field::AgentFingerprint => &mut self.agent_fingerprint,
            Field::AgentPipe => &mut self.agent_pipe,
            Field::Fingerprint => &mut self.fingerprint,
            Field::HostKeyAlias => &mut self.host_key_alias,
            Field::GroupPrompt => &mut self.group_prompt,
            Field::Bell if text.len() <= 128 => &mut self.player.bell,
            Field::Bell => return,
        };
        let changed = *target != text;
        *target = text;
        if changed {
            match field {
                Field::Name
                | Field::FontSize
                | Field::ScrollbackLines
                | Field::LongCommandSeconds => {
                    self.presentation_changed();
                }
                _ => {
                    self.saved = false;
                    self.clear_feedback();
                }
            }
        }
    }

    fn prepared_connection(&self, catalog: &Path) -> anyhow::Result<SshOptions> {
        let mut options = self.ssh_options()?;
        options.prepare_profile_connection(catalog)?;
        Ok(options)
    }

    fn ssh_options(&self) -> anyhow::Result<SshOptions> {
        if let Some(reason) = self.save_blocker() {
            anyhow::bail!("{reason}");
        }
        let (host, user, port) = parse_ssh_address(&self.host, &self.user, &self.port)?;
        let authentication = ssh_authentication(
            self.authentication,
            &self.identity,
            &self.certificate,
            &self.agent_fingerprint,
            self.credential_ref.as_ref(),
        )?;
        let mut player = self.player.clone();
        match self.reconnect_window.trim().parse() {
            Ok(seconds) => player.reconnect_window_seconds = seconds,
            Err(_) if player.reconnect => {
                return Err(Field::ReconnectWindow
                    .invalid("Enter a positive SSH retry window in whole seconds"));
            }
            Err(_) => {}
        }
        let host_key_alias = self.host_key_alias();
        if let Some(alias) = &host_key_alias {
            w11term::options::validate_host_key_alias(alias)
                .map_err(|e| Field::HostKeyAlias.invalid(e))?;
        }
        if !w11term::assets::name(&player.bell) {
            return Err(Field::Bell.invalid("Enter a bell sound name, system or off"));
        }
        let options = SshOptions {
            host,
            terminal_type: self
                .terminal_type()
                .map_err(|e| Field::CustomTerminal.invalid(e))?,
            color_scheme: self.color_scheme,
            font_size: profile_font_size(&self.font_size)
                .map_err(|e| Field::FontSize.invalid(e))?,
            tab_color: self.tab_color,
            command_notifications: self.command_notifications,
            long_command_seconds: profile_long_command_seconds(
                &self.long_command_seconds,
                self.command_notifications,
                self.durable,
            )
            .map_err(|e| Field::LongCommandSeconds.invalid(e))?,
            scrollback_lines: self
                .scrollback_lines
                .parse()
                .map_err(|e| Field::ScrollbackLines.invalid(e))?,
            user,
            port,
            connect_timeout_seconds: parse_ssh_connect_timeout(&self.connect_timeout)
                .map_err(|e| Field::ConnectTimeout.invalid(e.to_string()))?,
            remote_starting_directory: self.remote_starting_directory.clone(),
            keepalive: SshKeepalive {
                interval_seconds: parse_keepalive_interval(&self.keepalive_interval)
                    .map_err(|e| Field::KeepaliveInterval.invalid(e.to_string()))?,
                max_unanswered: parse_keepalive_max(&self.keepalive_max)
                    .map_err(|e| Field::KeepaliveMax.invalid(e.to_string()))?,
            },
            agent_pipe: ssh_agent_pipe(&authentication, &self.agent_pipe)
                .map_err(|e| Field::AgentPipe.invalid(e))?,
            authentication,
            host_key: (!self.fingerprint.trim().is_empty()).then(|| self.fingerprint.trim().into()),
            host_key_alias,
            player,
            proxy_jump: self.proxy_jump.clone(),
            local_forwards: self
                .local_forwards
                .iter()
                .cloned()
                .map(|mut preset| {
                    preset.name = preset.display_name().map(str::to_owned);
                    preset
                })
                .collect(),
            dotfiles: self.dotfiles.approval(),
            tool_bundle: self.tool_bundle.approval(),
            group_prompt: (!self.group_prompt.trim().is_empty())
                .then(|| self.group_prompt.clone().try_into())
                .transpose()
                .map_err(|e| Field::GroupPrompt.invalid(e))?,
            durable: self.durable,
        };
        options
            .profile_startup()
            .map_err(|e| Field::RemoteStartingDirectory.invalid(e))?;
        Ok(options)
    }

    fn host_key_alias(&self) -> Option<String> {
        let alias = self.host_key_alias.trim();
        (!alias.is_empty()).then(|| alias.to_ascii_lowercase())
    }

    fn terminal_type(&self) -> anyhow::Result<TerminalType> {
        let name = match self.terminal_preset {
            0 => TerminalType::DEFAULT,
            1 => TerminalType::SIXEL,
            _ => &self.custom_terminal,
        };
        TerminalType::try_from(name.to_owned())
    }

    fn from_options(name: String, options: &SshOptions) -> Self {
        let (authentication, identity, certificate, agent_fingerprint) =
            ssh_auth_fields(&options.authentication);
        Self {
            proxy_jump: options.proxy_jump.clone(),
            local_forwards: options.local_forwards.clone(),
            dotfiles: Box::new(profile_dotfiles::Editor::new(options.dotfiles.clone())),
            tool_bundle: Box::new(profile_tools::Editor::new(options.tool_bundle.clone())),
            name,
            durable: options.durable,
            host: options.host.clone(),
            user: options.user.clone(),
            port: options.port.to_string(),
            remote_starting_directory: options.remote_starting_directory.clone(),
            connect_timeout: options
                .connect_timeout_seconds
                .map(|seconds| seconds.to_string())
                .unwrap_or_default(),
            keepalive_interval: options.keepalive.interval_seconds.to_string(),
            keepalive_max: options.keepalive.max_unanswered.to_string(),
            reconnect_window: options.player.reconnect_window_seconds.to_string(),
            color_scheme: options.color_scheme,
            font_size: options
                .font_size
                .map(|size| size.to_string())
                .unwrap_or_default(),
            tab_color: options.tab_color,
            command_notifications: options.command_notifications,
            long_command_seconds: options.long_command_seconds.to_string(),
            scrollback_lines: options.scrollback_lines.to_string(),
            terminal_preset: match options.terminal_type.as_str() {
                TerminalType::DEFAULT => 0,
                TerminalType::SIXEL => 1,
                _ => 2,
            },
            custom_terminal: options.terminal_type.as_str().into(),
            identity,
            certificate,
            agent_fingerprint,
            credential_ref: vault_reference(&options.authentication),
            agent_pipe: options
                .agent_pipe
                .as_ref()
                .map(AgentPipe::as_str)
                .unwrap_or_default()
                .into(),
            fingerprint: options.host_key.clone().unwrap_or_default(),
            host_key_alias: options.host_key_alias.clone().unwrap_or_default(),
            group_prompt: options
                .group_prompt
                .as_ref()
                .map_or("", |pattern| pattern.as_str())
                .into(),
            authentication,
            player: options.player.clone(),
            ..Default::default()
        }
    }
}

const PRIVATE_KEY_AUTH: usize = 1;
const SPECIFIC_AGENT_KEY_AUTH: usize = 5;
const AGENT_CERTIFICATE_AUTH: usize = 6;
const WINDOWS_VAULT_AUTH: usize = 7;
const SSH_AUTH_LABELS: [&str; 8] = [
    "Windows SSH agent",
    "Private key file",
    "None (keyless server)",
    "Password",
    "Keyboard-interactive (password / MFA)",
    "Specific SSH agent key",
    "SSH agent with user certificate",
    "Windows vault password",
];
const WINDOWS_VAULT_HELP: &str = "The first successful password sign-in saves the password in Windows Credential Manager on this PC.";

fn vault_reference(authentication: &Authentication) -> Option<CredentialRef> {
    match authentication {
        Authentication::WindowsVault { credential_ref } => Some(credential_ref.clone()),
        _ => None,
    }
}

fn uses_agent_auth(index: usize) -> bool {
    matches!(index, 0 | SPECIFIC_AGENT_KEY_AUTH | AGENT_CERTIFICATE_AUTH)
}

fn ssh_agent_pipe(
    authentication: &Authentication,
    value: &str,
) -> anyhow::Result<Option<AgentPipe>> {
    if authentication.uses_agent() {
        AgentPipe::optional(value)
    } else {
        Ok(None)
    }
}

fn parse_ssh_address(host: &str, user: &str, port: &str) -> anyhow::Result<(String, String, u16)> {
    let host = host.trim().trim_matches(['[', ']']);
    let user = user.trim();
    for (field, text) in [(Field::Host, host), (Field::User, user)] {
        if text.is_empty() {
            return Err(field.invalid("Enter a host and user"));
        }
        if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(field.invalid("Host and user cannot contain spaces or control characters"));
        }
    }
    w11term::options::validate_ssh_host(host).map_err(|e| Field::Host.invalid(e))?;
    let port = port
        .trim()
        .parse::<std::num::NonZeroU16>()
        .map_err(|_| Field::Port.invalid("Port must be between 1 and 65535"))?
        .get();
    Ok((host.into(), user.into(), port))
}

fn parse_ssh_connect_timeout(value: &str) -> anyhow::Result<Option<std::num::NonZeroU32>> {
    let value = value.trim();
    (!value.is_empty())
        .then(|| value.parse())
        .transpose()
        .context("Enter a positive SSH connection timeout in whole seconds or leave it blank for the default")
}

fn parse_keepalive_interval(value: &str) -> anyhow::Result<u32> {
    value
        .trim()
        .parse()
        .context("Enter the SSH keepalive interval in whole seconds. Use 0 to disable it")
}

fn parse_keepalive_max(value: &str) -> anyhow::Result<std::num::NonZeroU32> {
    value
        .trim()
        .parse()
        .context("Enter a positive whole number of unanswered SSH keepalives")
}

fn ssh_auth_fields(authentication: &Authentication) -> (usize, String, String, String) {
    let empty = |index| (index, String::new(), String::new(), String::new());
    match authentication {
        Authentication::Agent => empty(0),
        Authentication::AgentKey { agent_fingerprint } => (
            SPECIFIC_AGENT_KEY_AUTH,
            String::new(),
            String::new(),
            agent_fingerprint.as_str().into(),
        ),
        Authentication::AgentCertificate {
            certificate,
            agent_fingerprint,
        } => (
            AGENT_CERTIFICATE_AUTH,
            String::new(),
            certificate.to_string_lossy().into_owned(),
            agent_fingerprint
                .as_ref()
                .map(|fingerprint| fingerprint.as_str().to_owned())
                .unwrap_or_default(),
        ),
        Authentication::Identity {
            identity,
            certificate,
        } => (
            PRIVATE_KEY_AUTH,
            identity.to_string_lossy().into_owned(),
            certificate
                .as_deref()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            String::new(),
        ),
        Authentication::None => empty(2),
        Authentication::Password => empty(3),
        Authentication::WindowsVault { .. } => empty(WINDOWS_VAULT_AUTH),
        Authentication::KeyboardInteractive => empty(4),
    }
}

fn ssh_authentication(
    index: usize,
    identity: &str,
    certificate: &str,
    agent_fingerprint: &str,
    credential_ref: Option<&CredentialRef>,
) -> anyhow::Result<Authentication> {
    Ok(match index {
        PRIVATE_KEY_AUTH => {
            let identity = identity.trim();
            let certificate = certificate.trim();
            if identity.is_empty() {
                return Err(Field::Identity.invalid("Enter the private key file path"));
            }
            Authentication::identity(
                identity,
                (!certificate.is_empty()).then(|| certificate.into()),
            )
        }
        2 => Authentication::None,
        3 => Authentication::Password,
        4 => Authentication::KeyboardInteractive,
        WINDOWS_VAULT_AUTH => Authentication::WindowsVault {
            credential_ref: credential_ref
                .cloned()
                .context("Choose Windows vault password in a saved SSH profile")?,
        },
        SPECIFIC_AGENT_KEY_AUTH => Authentication::AgentKey {
            agent_fingerprint: agent_fingerprint
                .parse()
                .map_err(|e| Field::AgentFingerprint.invalid(e))?,
        },
        AGENT_CERTIFICATE_AUTH => {
            let certificate = certificate.trim();
            let fingerprint = agent_fingerprint.trim();
            if certificate.is_empty() {
                return Err(Field::Certificate.invalid("Enter the SSH user certificate file path"));
            }
            Authentication::agent_certificate(
                certificate,
                (!fingerprint.is_empty())
                    .then(|| fingerprint.parse())
                    .transpose()
                    .map_err(|e| Field::AgentFingerprint.invalid(e))?,
            )
        }
        _ => Authentication::Agent,
    })
}

fn color_scheme_editor(id: TabId, scheme: ColorScheme, context: &ViewContext<TerminalApp>) -> View {
    let schemes = ColorScheme::ALL;
    StackPanel::new().spacing(5.0).children((
        TextBlock::new().text("Terminal color scheme"),
        ComboBox::new()
            .automation_name("Terminal color scheme")
            .items_source(schemes.map(ColorScheme::label))
            .selected_index(schemes.iter().position(|s| *s == scheme))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_selection_changed(context.callback(move |index: Option<usize>| {
                index
                    .and_then(|i| schemes.get(i))
                    .map_or(Message::ControlIdle, |&scheme| {
                        Message::ProfileColorScheme(id, scheme)
                    })
            })),
    ))
}

fn profile_long_command_seconds(
    value: &str,
    mode: CommandNotifications,
    durable: bool,
) -> anyhow::Result<LongCommandSeconds> {
    let parsed = value.parse();
    if mode.includes_long() && !durable {
        parsed
    } else {
        // Preserve a valid cutoff for the live toggle. An unfinished edit in
        // a hidden field must never block saving a profile.
        Ok(parsed.unwrap_or_default())
    }
}

fn long_command_editor(input: TextBox, value: &str, changed: Callback<String>) -> View {
    let hint = TextBlock::new()
        .font_size(12.0)
        .text_wrapping(TextWrapping::Wrap);
    let hint = match value.parse::<LongCommandSeconds>() {
        Ok(_) => hint.text("Notify on completion if the command ran at least this long."),
        Err(error) => hint
            .text(error.to_string())
            .foreground(Color::rgb(255, 160, 150)),
    };
    StackPanel::new().spacing(5.0).children((
        TextBlock::new().text("Minimum duration (seconds)"),
        input
            .automation_name("Minimum duration (seconds)")
            .text(value)
            .on_text_changed(changed),
        hint,
    ))
}

fn command_notification_editor(
    id: TabId,
    current: CommandNotifications,
    durable: bool,
    context: &ViewContext<TerminalApp>,
    threshold_editor: impl FnOnce() -> View,
) -> View {
    use CommandNotifications::*;
    let choices = [
        (Off, "Off"),
        (Failed, "Failed commands"),
        (Long, "Long commands"),
        (FailedOrLong, "Failed or long commands"),
    ];
    let hint = if durable {
        "Command alerts are unavailable in durable sessions."
    } else {
        "Requires shell integration."
    };
    let mode = StackPanel::new().spacing(5.0).children((
        TextBlock::new().text("Command notifications"),
        ComboBox::new()
            .automation_name("Command notifications")
            .items_source(choices.map(|(_, label)| label))
            .selected_index(choices.iter().position(|(mode, _)| *mode == current))
            .is_enabled(!durable)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_selection_changed(context.callback(move |index: Option<usize>| {
                index
                    .and_then(|i| choices.get(i))
                    .map_or(Message::ControlIdle, |&(mode, _)| {
                        Message::ProfileCommandNotifications(id, mode)
                    })
            })),
        TextBlock::new()
            .text(hint)
            .font_size(12.0)
            .text_wrapping(TextWrapping::Wrap),
    ));
    let mut fields = vec![KeyedView::new("mode", mode)];
    if current.includes_long() && !durable {
        fields.push(KeyedView::new("threshold", threshold_editor()));
    }
    StackPanel::new().spacing(5.0).keyed_children(fields)
}

fn tab_color_editor(id: TabId, color: TabColor, context: &ViewContext<TerminalApp>) -> View {
    StackPanel::new().spacing(5.0).children((
        TextBlock::new().text("Tab color"),
        ComboBox::new()
            .automation_name("Tab color")
            .items_source(TabColor::ALL.map(TabColor::label))
            .selected_index(TabColor::ALL.iter().position(|value| *value == color))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_selection_changed(context.callback(move |index: Option<usize>| {
                index
                    .and_then(|i| TabColor::ALL.get(i))
                    .map_or(Message::ControlIdle, |&color| {
                        Message::ProfileTabColor(id, color)
                    })
            })),
    ))
}

fn tab_header_content(
    label: String,
    pinned: bool,
    color: TabColor,
    unread: usize,
) -> (String, String) {
    let (header, name) = if let Some(marker) = color.marker() {
        (
            format!("{marker} {label}"),
            format!("{label} ({} tab)", color.label()),
        )
    } else {
        (label.clone(), label)
    };
    let (header, name) = if pinned {
        (format!("📌 {header}"), format!("Pinned: {name}"))
    } else {
        (header, name)
    };
    (unread_label(header, unread), name)
}

fn unread_alerts(unread: usize) -> String {
    let noun = if unread == 1 { "alert" } else { "alerts" };
    format!("{unread} unread {noun}")
}

fn unread_label(header: String, unread: usize) -> String {
    match unread {
        0 => header,
        1..=9 => format!("• {unread}  {header}"),
        _ => format!("• 9+  {header}"),
    }
}

fn scrollback_editor(input: TextBox, value: &str, on_change: Callback<String>) -> View {
    let hint = TextBlock::new().text_wrapping(TextWrapping::Wrap);
    let hint = match value.parse::<ScrollbackLines>() {
        Ok(_) => hint.text(format!(
            "Choose 0 to {} lines for new panes. Set 0 to disable scrollback.",
            ScrollbackLines::MAX
        )),
        Err(error) => hint
            .text(error.to_string())
            .foreground(Color::rgb(255, 160, 150)),
    };
    StackPanel::new().spacing(5.0).children((
        TextBlock::new().text("Scrollback lines"),
        input
            .automation_name("Scrollback lines")
            .text(value)
            .on_text_changed(on_change),
        hint,
    ))
}

fn profile_font_size(value: &str) -> anyhow::Result<Option<ProfileTextSize>> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let size = value.parse::<u8>().with_context(|| {
        format!(
            "Enter a whole text size from {} to {}",
            ProfileTextSize::MIN,
            ProfileTextSize::MAX
        )
    })?;
    size.try_into().map(Some)
}

fn profile_font_size_editor(input: TextBox, value: &str, on_change: Callback<String>) -> View {
    let hint = TextBlock::new().text_wrapping(TextWrapping::Wrap);
    let hint = match profile_font_size(value) {
        Ok(Some(size)) => hint.text(format!("New panes will use text size {size} after saving.")),
        Ok(None) => hint.text(format!(
            "Choose {} to {} for new panes. Leave blank to use the window's text size.",
            ProfileTextSize::MIN,
            ProfileTextSize::MAX
        )),
        Err(error) => hint
            .text(error.to_string())
            .foreground(Color::rgb(255, 160, 150)),
    };
    StackPanel::new().spacing(5.0).children((
        TextBlock::new().text("Terminal text size"),
        input
            .automation_name("Terminal text size")
            .text(value)
            .placeholder_text("Use window text size")
            .on_text_changed(on_change),
        hint,
    ))
}

fn command_menu_item(key: &str, label: impl Into<String>, enabled: bool) -> MenuItem {
    let label = label.into();
    if enabled {
        MenuItem::item(key, label)
    } else {
        MenuItem::disabled(key, label)
    }
}
fn state_menu_item(key: &str, label: &str, state: Option<bool>) -> MenuItem {
    match state {
        Some(state) => MenuItem::item(
            key,
            format!("{label}: {}", if state { "On" } else { "Off" }),
        ),
        None => MenuItem::disabled(key, format!("{label} (select a terminal tab)")),
    }
}
fn tab_menu_message(label: String) -> Message {
    if let Some(window) = tab_windows::menu_all_tabs_window(&label) {
        return Message::MoveAllTerminalTabs(window);
    }
    if let Some(window) = tab_windows::menu_window(&label) {
        return Message::MoveTabToExistingWindow(None, window);
    }
    if let Some(name) = label.strip_prefix("Browse Herdr terminals on ") {
        return Message::Discovery(session_browser::Action::Discover {
            name: name.into(),
            herdr: true,
        });
    }
    if let Some(name) = label.strip_prefix("Find sessions on ") {
        return Message::Discovery(session_browser::Action::Discover {
            name: name.into(),
            herdr: false,
        });
    }
    if let Some(action) = durable_view::menu_action(&label) {
        return Message::Durability(action);
    }
    for (prefix, axis) in [
        ("Split right with ", Axis::Columns),
        ("Split below with ", Axis::Rows),
    ] {
        if let Some(name) = label.strip_prefix(prefix) {
            return Message::SplitPane(axis, Some(name.to_owned()));
        }
    }
    // Menu callbacks return the displayed label, including the current shortcut.
    let command = label
        .split_once("    ")
        .map_or(label.as_str(), |(name, _)| name);
    if let Some(action) = directory_split::SHARED_ACTIONS
        .into_iter()
        .find(|a| a.binding().label == command)
    {
        return Message::Shortcut(Shortcut::from(action));
    }
    match command.split(": ").next().unwrap_or(command) {
        "Terminal inspector" => Message::ToggleInspector,
        command_reference::LABEL => Message::CommandReference(command_reference::Action::Open),
        diagnostics::LABEL => Message::Diagnostics(diagnostics::Action::Open),
        health::LABEL => Message::Health(health::Action::Open),
        triage::LABEL => Message::Triage(triage::Action::Open),
        flame_graph::LABEL => Message::FlameGraph(flame_graph::Action::Open),
        packet_capture::LABEL => Message::PacketCapture(packet_capture::Action::Open),
        syscall_view::LABEL => Message::SyscallView(syscall_view::Action::Show),
        openrouter_assistance::SAVED => {
            Message::OpenRouter(openrouter_assistance::Action::OpenSaved)
        }
        openrouter_assistance::DRAFT => Message::OpenRouter(openrouter_assistance::Action::Show(
            w11term::openrouter::Task::Draft,
        )),
        openrouter_assistance::EXPLAIN => Message::OpenRouter(openrouter_assistance::Action::Show(
            w11term::openrouter::Task::Explain,
        )),
        command_reference::SELECTION => {
            Message::CommandReference(command_reference::Action::Selection(None))
        }
        pane_text_size::INCREASE => Message::PaneTextSize(pane_text_size::Change::Increase),
        pane_text_size::DECREASE => Message::PaneTextSize(pane_text_size::Change::Decrease),
        pane_text_size::RESET => Message::PaneTextSize(pane_text_size::Change::Reset),
        "Attention inbox" => {
            Message::Attention(attention::Action::Open(attention::InboxScope::Window))
        }
        sftp_transfers::LABEL => Message::SftpTransfers(sftp_transfers::Action::Open),
        host_groups::LABEL => Message::HostGroup(host_groups::Action::Open),
        host_groups::NEW_TAB_LABEL => Message::HostGroup(host_groups::Action::NewTab),
        tab_title::RENAME_TAB => Message::Shortcut(Shortcut::RenameTab),
        tab_title::RENAME_PANE => Message::Shortcut(Shortcut::RenamePane),
        tab_title::RENAME_WINDOW => Message::Shortcut(Shortcut::RenameWindow),
        "Duplicate tab layout" => Message::Shortcut(Shortcut::DuplicateTabLayout),
        "Duplicate tab layout in current folders" => {
            Message::Shortcut(Shortcut::DuplicateTabLayoutInCurrentFolders)
        }
        "Duplicate tab layout in new window" => {
            Message::Shortcut(Shortcut::DuplicateTabLayoutInNewWindow)
        }
        "Reopen last closed tab layout" => Message::Shortcut(Shortcut::ReopenClosedTab),
        "Reopen last closed pane" => Message::Shortcut(Shortcut::ReopenClosedPane),
        "Move tab left" => Message::Shortcut(Shortcut::MoveTabLeft),
        "Move tab right" => Message::Shortcut(Shortcut::MoveTabRight),
        "SFTP files" => Message::Files(FileAction::Toggle),
        local_forwards::overview::LABEL => {
            Message::LocalForward(local_forwards::Action::OpenOverview)
        }
        "Workspace startup…" => {
            Message::Workspace(workspace_view::WorkspaceAction::ConfigureStartup)
        }
        directory_split::OPEN_FILES_HERE => Message::Files(FileAction::OpenHere),
        "Copy last command output" => Message::CopyLastCommand,
        command if let Some(setup) = shell_setup::Setup::from_label(command) => {
            Message::CopyShellSetup(setup)
        }
        "Clear scrollback" => Message::Shortcut(Shortcut::ClearScrollback),
        "Command history" => Message::History(command_history::Action::Open),
        "Notify when command finishes" => Message::Attention(attention::Action::WatchCommand(true)),
        "Cancel command notification" => Message::Attention(attention::Action::WatchCommand(false)),
        "Split right" => Message::SplitPane(Axis::Columns, None),
        "Split below" => Message::SplitPane(Axis::Rows, None),
        "Split automatically" => Message::Shortcut(Shortcut::SplitAuto),
        command_palette::SPLIT_RIGHT_PROFILE_LABEL => {
            Message::Shortcut(Shortcut::FindProfileSplit(Axis::Columns))
        }
        command_palette::SPLIT_BELOW_PROFILE_LABEL => {
            Message::Shortcut(Shortcut::FindProfileSplit(Axis::Rows))
        }
        "Split right in current directory" => {
            Message::Shortcut(Shortcut::SplitRightInCurrentDirectory)
        }
        "Split below in current directory" => {
            Message::Shortcut(Shortcut::SplitBelowInCurrentDirectory)
        }
        "New tab in current directory" => Message::Shortcut(Shortcut::NewTabInCurrentDirectory),
        "Copy current directory" => Message::Shortcut(Shortcut::CopyCurrentDirectory),
        "Focus left" => Message::PaneNeighbor(Direction::Left),
        "Focus right" => Message::PaneNeighbor(Direction::Right),
        "Focus above" => Message::PaneNeighbor(Direction::Up),
        "Focus below" => Message::PaneNeighbor(Direction::Down),
        "Focus previous pane" => Message::Shortcut(Shortcut::FocusPreviousPane),
        "Focus last-used split" => Message::Shortcut(Shortcut::FocusLastUsedSplit),
        "Resize left" => Message::Shortcut(Shortcut::ResizePane(Direction::Left)),
        "Resize right" => Message::Shortcut(Shortcut::ResizePane(Direction::Right)),
        "Resize up" => Message::Shortcut(Shortcut::ResizePane(Direction::Up)),
        "Resize down" => Message::Shortcut(Shortcut::ResizePane(Direction::Down)),
        "Swap pane left" => Message::Shortcut(Shortcut::SwapPane(Direction::Left)),
        "Swap with largest split" => Message::Shortcut(Shortcut::SwapWithLargestSplit),
        "Swap pane right" => Message::Shortcut(Shortcut::SwapPane(Direction::Right)),
        "Swap pane up" => Message::Shortcut(Shortcut::SwapPane(Direction::Up)),
        "Swap pane down" => Message::Shortcut(Shortcut::SwapPane(Direction::Down)),
        "Zoom pane" | "Restore panes" => Message::ZoomPane,
        "Rotate split" => Message::Shortcut(Shortcut::RotateSplit),
        "Balance panes" => Message::Shortcut(Shortcut::BalancePanes),
        "Apply pane layout…" => Message::Shortcut(Shortcut::ApplyWorkspaceLayout),
        "Undo pane layout" => Message::Shortcut(Shortcut::UndoPaneLayout),
        "Redo pane layout" => Message::Shortcut(Shortcut::RedoPaneLayout),
        "Arrange panes in a grid" => Message::Shortcut(Shortcut::ArrangePanes(Arrangement::Grid)),
        "Arrange panes in columns" => {
            Message::Shortcut(Shortcut::ArrangePanes(Arrangement::Columns))
        }
        "Arrange panes in rows" => Message::Shortcut(Shortcut::ArrangePanes(Arrangement::Rows)),
        "Close pane" => Message::ClosePane,
        "Enable read-only pane input" => Message::SetPaneReadOnly(true),
        "Disable read-only pane input" => Message::SetPaneReadOnly(false),
        "Move pane to new tab" => Message::MovePaneToTab,
        "Move pane to new window" => Message::Shortcut(Shortcut::MovePaneToNewWindow),
        tab_windows::NEW_WINDOW_LABEL => Message::MoveTabToWindow,
        "Move pane to existing tab…" => Message::Shortcut(Shortcut::MovePaneToExistingTab),
        "Paste" => Message::Paste,
        "Paste raw (no bracketed paste)" => Message::PasteRaw,
        "Fullscreen (F11)" => Message::Shortcut(Shortcut::Fullscreen),
        "Enter focus mode" | "Exit focus mode" => Message::Shortcut(Shortcut::FocusMode),
        "Always on top" => Message::Shortcut(Shortcut::AlwaysOnTop),
        "Mute" => Message::TogglePlayer("mute".into()),
        "Game mode (suppress key repeat)" => Message::TogglePlayer("game_mode".into()),
        "Alternate-screen wheel keys" => Message::TogglePlayer("alternate_scroll".into()),
        "Remote named sounds" => Message::TogglePlayer("remote_sounds".into()),
        "Remote asset synchronization" => Message::TogglePlayer("sync_assets".into()),
        "Edit current profile…" => Message::EditActiveProfile,
        "Enroll this device (at game prompt)" => Message::DeviceAction(false),
        "Forget this device (revoke game key)" => Message::DeviceAction(true),
        "Settings" => Message::SettingsMenu,
        keyboard_settings::SUMMON_SETUP => Message::EditSummon,
        "Workspaces…" => Message::Workspace(workspace_view::WorkspaceAction::Show),
        "Command palette…" => Message::Shortcut(Shortcut::CommandPalette),
        title_tools::FIND_SCROLLBACK => Message::Shortcut(Shortcut::Find),
        "Find pane…" => Message::Shortcut(Shortcut::PanePicker),
        command_palette::FIND_TAB_LABEL => Message::Shortcut(Shortcut::FindTab),
        command_palette::FIND_WINDOW_LABEL => Message::Shortcut(Shortcut::FindWindow),
        command_palette::FIND_CLOSED_TAB_LABEL => Message::Shortcut(Shortcut::FindClosedTab),
        command_palette::FIND_COMMAND_HISTORY_LABEL => {
            Message::Shortcut(Shortcut::FindCommandHistory)
        }
        command_palette::FIND_RUNNING_COMMANDS_LABEL => Message::OpenRunningCommands,
        pane_picker::FIND_TEXT_LABEL => Message::Shortcut(Shortcut::FindAllPanes),
        "Keyboard copy mode" => Message::Shortcut(Shortcut::CopyMode),
        "Select all terminal text" => Message::Shortcut(Shortcut::SelectAll),
        "Copy selection" => Message::Shortcut(Shortcut::Copy),
        "Copy selection as one line" => Message::Shortcut(Shortcut::CopyOneLine),
        "Copy selection as Markdown" => Message::Shortcut(Shortcut::CopySelectionMarkdown),
        text_export::COPY_VIEWPORT_LABEL => {
            Message::Shortcut(Shortcut::CopyPaneText(PaneTextFormat::Plain))
        }
        "Paste as one line…" => Message::Shortcut(Shortcut::PasteOneLine),
        "Keyboard hints" => Message::Shortcut(Shortcut::KeyboardHints),
        _ => Message::ControlIdle,
    }
}

fn bind_tab_action(message: Message, group: Option<TabId>) -> Message {
    match message {
        Message::Shortcut(Shortcut::RenameTab) => group.map_or(Message::ControlIdle, |id| {
            Message::TabTitle(tab_title::Action::ShowGroup(id))
        }),
        Message::MoveTabToExistingWindow(None, window) => group
            .map_or(Message::ControlIdle, |id| {
                Message::MoveTabToExistingWindow(Some(id), window)
            }),
        Message::Shortcut(Shortcut::DuplicateTabLayout) => group
            .map_or(Message::ControlIdle, |group| {
                Message::DuplicateTabLayout(group, DuplicateTabDestination::Tab)
            }),
        Message::Shortcut(Shortcut::DuplicateTabLayoutInCurrentFolders) => group
            .map_or(Message::ControlIdle, |group| {
                Message::DuplicateTabLayout(group, DuplicateTabDestination::CurrentFolders)
            }),
        Message::Shortcut(Shortcut::DuplicateTabLayoutInNewWindow) => group
            .map_or(Message::ControlIdle, |group| {
                Message::DuplicateTabLayout(group, DuplicateTabDestination::Window)
            }),
        Message::Shortcut(Shortcut::MoveTabLeft) => group.map_or(Message::ControlIdle, |id| {
            Message::MoveTab(id, Direction::Left)
        }),
        Message::Shortcut(Shortcut::MoveTabRight) => group.map_or(Message::ControlIdle, |id| {
            Message::MoveTab(id, Direction::Right)
        }),
        Message::Shortcut(Shortcut::MoveTabToPosition) => {
            group.map_or(Message::ControlIdle, Message::ChooseTabPosition)
        }
        message => message,
    }
}

#[derive(Clone, Copy)]
pub enum DuplicateTabDestination {
    Tab,
    CurrentFolders,
    Window,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    Name,
    Host,
    User,
    Port,
    KeepaliveInterval,
    ConnectTimeout,
    RemoteStartingDirectory,
    KeepaliveMax,
    ReconnectWindow,
    ScrollbackLines,
    LongCommandSeconds,
    FontSize,
    CustomTerminal,
    Identity,
    Certificate,
    AgentFingerprint,
    AgentPipe,
    Fingerprint,
    HostKeyAlias,
    GroupPrompt,
    Bell,
}

enum UiWork {
    ProfileTestChanged(TabId),
    SftpLogWriting(u64, u64, u64, text_export::LogSaveKind, Arc<()>),
    FolderAuthority,
    Control(w11term::control::UiRequest),
    AttentionChanged,
    TextSizeChanged,
}

struct CaretMenuBinding {
    output_offer: Option<attention::output::Offer>,
    broadcast: Option<pane_broadcast::Action>,
    close_offers: bulk_tab_close::Offers,
    recordings: recordings::Choices,
    previous: previous_pane::Targets,
    forward: Option<local_forwards::Origin>,
    directory_split: Option<directory_split::Origin>,
    shared_ssh: Option<directory_split::SharedSshOrigin>,
    pane: Option<u64>,
    paste: Option<clipboard_paste::Origin>,
    last_command: Option<openrouter_assistance::CommandTarget>,
    follow_up: Option<openrouter_assistance::FollowUpTarget>,
    reviewed_follow_up: Option<openrouter_assistance::FollowUpTarget>,
    follow_up_selection: Option<openrouter_assistance::ConversationTarget>,
    group: Option<TabId>,
    arrangement: PaneArrangement,
    closed_group: Option<TabId>,
    closed_pane: Option<TabId>,
    exited: Option<ExitedPane>,
    pending_ssh: Option<PendingPaneAttempt>,
    pending_retry: Option<PendingPaneRetry>,
    disconnect_ssh: Option<disconnect_ssh::Target>,
    on_click: Callback<String>,
}

/// Where the layout commands are reachable for this menu invocation.
#[derive(Clone, Copy, PartialEq)]
enum PaneMenu {
    Toolbar,
    Overflow,
    Palette,
}

/// Pane layout actions offered while this menu is visible.
#[derive(Clone, Default, PartialEq)]
struct PaneArrangement {
    auto_split: Option<TabId>,
    balance: Option<PaneBalance>,
    saved: Option<PaneBalance>,
    undo: Option<PaneRestore>,
    redo: Option<PaneRestore>,
    presets: Vec<(Arrangement, PaneBalance)>,
    rotation: Option<PaneRotation>,
    left: Option<PaneSwap>,
    largest: Option<PaneSwap>,
    right: Option<PaneSwap>,
    up: Option<PaneSwap>,
    down: Option<PaneSwap>,
}

impl PaneArrangement {
    const PRESETS: [(Arrangement, KeyAction); 3] = [
        (Arrangement::Grid, KeyAction::ArrangePanesGrid),
        (Arrangement::Columns, KeyAction::ArrangePanesColumns),
        (Arrangement::Rows, KeyAction::ArrangePanesRows),
    ];

    fn for_tab<T>(tabs: &Tabs<T>) -> Self {
        if !matches!(
            tabs.active_layout(),
            Some(w11term::pane_layout::Layout::Split { .. })
        ) {
            return Self::default();
        }
        Self {
            auto_split: None,
            balance: None,
            saved: None,
            presets: Vec::new(),
            undo: None,
            redo: None,
            left: tabs.pane_swap(Direction::Left),
            largest: tabs.largest_split_swap(),
            rotation: tabs.pane_rotation(),
            right: tabs.pane_swap(Direction::Right),
            up: tabs.pane_swap(Direction::Up),
            down: tabs.pane_swap(Direction::Down),
        }
    }

    fn get(&self, direction: Direction) -> Option<PaneSwap> {
        match direction {
            Direction::Left => self.left,
            Direction::Right => self.right,
            Direction::Up => self.up,
            Direction::Down => self.down,
        }
    }

    fn split_auto(&self) -> Message {
        self.auto_split
            .map_or(Message::ControlIdle, Message::SplitAuto)
    }

    fn rotate(&self) -> Message {
        self.rotation
            .clone()
            .map_or(Message::ControlIdle, Message::RotateSplit)
    }

    fn balance(&self) -> Message {
        self.balance.clone().map_or(Message::ControlIdle, |target| {
            Message::BalancePanes(target, None)
        })
    }

    fn saved_layout(&self) -> Message {
        self.saved
            .clone()
            .map_or(Message::ControlIdle, Message::ChoosePaneLayout)
    }

    fn undo(&self) -> Message {
        self.undo
            .clone()
            .map_or(Message::ControlIdle, Message::RestorePaneLayout)
    }

    fn redo(&self) -> Message {
        self.redo
            .clone()
            .map_or(Message::ControlIdle, Message::RestorePaneLayout)
    }

    fn preset(&self, preset: Arrangement) -> Option<&PaneBalance> {
        self.presets
            .iter()
            .find_map(|(kind, target)| (*kind == preset).then_some(target))
    }

    fn arrange(&self, preset: Arrangement) -> Message {
        self.preset(preset).map_or(Message::ControlIdle, |target| {
            Message::BalancePanes(target.clone(), Some(preset))
        })
    }

    fn message(&self, direction: Direction) -> Message {
        self.get(direction)
            .map_or(Message::ControlIdle, Message::SwapPanes)
    }

    fn swap_largest(&self) -> Message {
        self.largest
            .map_or(Message::ControlIdle, Message::SwapPanes)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveDrawer {
    PacketCapture,
    FlameGraph,
    Triage,
    Diagnostics,
    CommandReference,
    Health,
    Files,
}

#[derive(Clone)]
struct CachedHeader {
    bar: View,
    back_enabled: bool,
    has_selection: bool,
    drawer: Option<ActiveDrawer>,
    sidebar: Option<View>,
    connections: Rc<BTreeMap<TabId, String>>,
    search_tabs: Rc<[command_palette::SearchTab]>,
}

pub struct TerminalApp {
    caret_interval: Option<u32>,
    visual_bell_timer: Option<crate::ui_timer::RetryTimer>,
    folder_wake: Arc<dyn Fn() + Send + Sync>,
    folder_panel_timer: Option<(TabId, crate::ui_timer::RetryTimer)>,
    forward_watch: Option<crate::ui_timer::RetryTimer>,
    automatic_forward_watch: Option<local_forwards::AutomaticWatch>,
    taskbar: RefCell<taskbar::Taskbar>,
    inbox: w11term::events::Inbox,
    show_inspector: bool,
    inspection: Option<inspector::Inspection>,
    accessible: crate::accessibility::Bridge,
    active_group: Rc<Cell<Option<TabId>>>,
    windows: Rc<RefCell<crate::window_state::Windows>>,
    window_profile: Option<String>,
    window_restored: bool,
    window_name: Option<w11term::tabs::TabTitle>,
    // Unhook before dropping tabs and shutting down their independent sessions.
    keyboard: KeyboardBridge,
    broadcast_typing: Option<pane_broadcast::Plan>,
    _control: Arc<Server>,
    window_launch: w11term::options::Options,
    opening: Option<Rc<crate::workspace_window::Opening>>,
    child_open_reply: Option<(Rc<tab_windows::WindowControlReply>, serde_json::Value)>,
    child_activation: Option<tab_windows::ChildActivation>,
    reopening_tab_window: Option<Rc<workspace_view::ClosedTabWindow>>,
    incoming: Option<Rc<tab_windows::Transfer>>,
    outgoing: Option<Rc<tab_windows::Transfer>>,
    window_timer: Option<crate::ui_timer::RetryTimer>,
    host_group_timer: Option<crate::ui_timer::RetryTimer>,
    native_bound: bool,
    window_error: Option<String>,
    pending_directory_copy: Option<directory_split::PendingCopy>,
    export: text_export::Export,
    history_reference: Option<command_history::OutputCapture>,
    pane_text: pane_text::State,
    count_reference: Option<Arc<pane_picker::CountSnapshot>>,
    recordings: recordings::Recordings,
    registry: Registry,
    control_rx: Arc<std::sync::Mutex<std::sync::mpsc::Receiver<UiWork>>>,
    ui_wake: std::sync::mpsc::SyncSender<UiWork>,
    control_task: Option<ComponentTask>,
    tabs: Tabs<AppTab>,
    closed_tabs: VecDeque<workspace_view::ClosedTab>,
    closed_panes: VecDeque<workspace_view::ClosedPane>,
    metrics: Rc<Cell<Metrics>>,
    invalidator: Invalidator,
    header: RefCell<Option<CachedHeader>>,
    tab_sidebar: tab_sidebar::State,
    tab_captions: RefCell<tab_caption::Captions>,
    tab_header_bindings: RefCell<tab_header_menu::Bindings>,
    caret_menu_binding: Rc<RefCell<Option<CaretMenuBinding>>>,
    frame_tasks: BTreeMap<TabId, ComponentTask>,
    watcher_retry: Option<crate::ui_timer::RetryTimer>,
    watch_epoch: u64,
    default_source: Source,
    default_label: String,
    default_profile: Option<String>,
    catalog: Profiles,
    store: ProfileStore,
    profile_error: Option<String>,
    profile_action_error: Option<String>,
    saving_profile_shortcut: bool,
    choosing_powershell_folder: bool,
    profile_filter: String,
    profile_filter_watch: std::cell::OnceCell<Arc<()>>,
    profile_search_help: bool,
    settings_filter: String,
    settings_search_help: bool,
    width: f64,
    selection_pending: bool,
    selection_epoch: u64,
    client_size: (f64, f64),
    window_height: f64,
    initial_grid: Rc<crate::window_state::RequestedGrid>,
    appearance: Arc<RwLock<Appearance>>,
    text_size: Option<text_size::Monitor>,
    fonts: Vec<String>,
    appearance_error: Option<String>,
    windows_release: windows_release::Panel,
    explorer_settings: explorer_settings::Panel,
    saved_commands: w11term::saved_commands::Commands,
    palette_check_sets: Vec<Arc<w11term::saved_check_sets::CheckSet>>,
    command_reference: command_reference::Panel,
    diagnostics_open: bool,
    diagnostics_recent: diagnostics::Recent,
    diagnostic_control: diagnostics::ControlOpen,
    health: health::Panel,
    triage: triage::Panel,
    flame_graph: flame_graph::Panel,
    packet_capture: packet_capture::Panel,
    dividers: Rc<RefCell<pane_view::DividerState>>,
    measured_layout: Option<Rc<pane_view::PaneGeometry>>,
    rotation_hover: Option<pane_view::RotationHover>,
    mouse_motion: pane_view::MouseMotion,
    pointer_over: Option<TabId>,
    overlay_visible: Cell<bool>,
    mru_groups: Vec<TabId>,
    switcher: Option<WindowSwitcher>,
    picker: Option<pane_picker::Picker>,
    last_picker_reconnect: std::collections::BTreeSet<u64>,
    recent_palette_actions: command_palette::RecentActions,
    pinned_palette_actions: command_palette::PinnedActions,
    palette_available_only: bool,
    closed_sftp_transfers: sftp_transfers::ClosedTransfers,
    running_interrupt_pending: Option<pane_picker::PendingRunningInterrupt>,
    remote_text_reveal: Option<u64>,
    title_editor: Option<tab_title::Editor>,
    disconnect_review: Option<Arc<disconnect_ssh::Review>>,
    close_review: Option<Arc<close_review::Review>>,
    offline_copies: Option<file_drawer::recent_copies::Panel>,
    saved_file_comparison: Option<file_drawer::comparison_archive::Panel>,
    saved_folder_comparison: Option<file_drawer::folder_report::saved::Panel>,
    window_file_reference: Option<Arc<file_drawer::WindowReference>>,
    window_byte_pin: Option<file_drawer::BytePin>,
    window_folder_reference: Option<Arc<file_drawer::WindowFolderReference>>,
    pinned_file: Option<Arc<file_drawer::pinned_copy::SourceFile>>,
    name_edit_serial: u64,
    identity_picker: Option<identity_picker::Pending>,
    clipboard: clipboard_paste::State,
    pane_drop: pane_drop::State,
    focused_osc52: Option<Arc<RemoteClipboardAccess>>,
    hints: Rc<RefCell<Option<keyboard_hints::Hints>>>,
    copy_mode: Rc<RefCell<Option<keyboard_copy::ActiveCopy>>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExitedPane {
    pane: u64,
    token: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingPaneAttempt {
    pane: u64,
    token: w11term::events::PendingSshAttempt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingPaneRetry {
    pane: u64,
    token: w11term::events::PendingSshRetry,
}

pub enum Message {
    LocalForward(local_forwards::Action),
    ProfileForward(TabId, profile_forwards::Edit),
    ProfileJump(TabId, profile_jumps::Edit),
    RevealProfileEdit(TabId, profile_form::PendingEdit, profile_form::Reveal),
    FindJumpProfile(TabId),
    ProfileSection(TabId, profile_form::Section, bool),
    FillProfileDestination(TabId, String),
    BrowseSavedProfiles(TabId, String),
    ProfileTestChanged(TabId),
    TestConnection(TabId),
    CheckSyncAccount(
        TabId,
        profile_dotfiles::account::Section,
        profile_dotfiles::account::Home,
    ),
    TestDetailsExpanded(TabId, bool),
    RevealProfileField(TabId, Arc<()>, profile_form::Reveal),
    CancelTest(TabId),
    TestFinished(
        TabId,
        Arc<()>,
        profile_test::Outcome,
        Option<profile_dotfiles::account::CheckedAccount>,
    ),
    FolderAuthority,
    FolderShare(folder_shares::Action),
    FolderRevoke(TabId, u64, folder_revoke::Action),
    ForgetVaultPassword(TabId, Arc<()>, vault_forget::Action),
    RestartExited(ExitedPane),
    StopSshAttempt(PendingPaneAttempt),
    RetrySshNow(PendingPaneRetry),
    DisconnectSsh(disconnect_ssh::Action),
    Export(text_export::Action),
    Recording(recordings::Action),
    ClearScrollback(u64),
    ScrollMark(Option<clipboard_paste::Origin>, MarkAction),
    ScrollVisiblePage(Option<clipboard_paste::Origin>, bool),
    PaneColorScheme(u64, ColorScheme),
    TabTitle(tab_title::Action),
    Attention(attention::Action),
    SftpTransfers(sftp_transfers::Action),
    AttentionChanged,
    VisualBellTick,
    ToggleInspector,
    InspectorTick,
    PaneTextSize(pane_text_size::Change),
    InspectSshRoute(u64, bool),
    PaletteChoose(command_palette::CommandId, pane_picker::CommandAction),
    PaletteTogglePin(Arc<()>),
    PaletteMovePin(Arc<()>, bool, Arc<[w11term::palette_pins::Entry; 2]>),
    PaletteEditBinding(Arc<()>, KeyAction),
    PickerProfilePin(Arc<()>, command_palette::CommandId, bool),
    PickerTestProfile(Arc<()>, command_palette::CommandId),
    PickerDestination(
        Arc<()>,
        command_palette::ProfileDestination,
        command_palette::ProfileDestination,
    ),
    ToggleSftpPin(Arc<()>, command_palette::CommandId),
    PaletteAvailable(Arc<()>, bool),
    PickerQuery(String),
    FindCounts(pane_picker::CountAction),
    SavedFind(pane_picker::SavedFindAction),
    HighlightsReady(find_highlights::Ready),
    SavedCommandValues(Arc<()>, command_template::Action),
    ReviewSavedCommandValues(Arc<()>, String),
    ComposeSavedCommandValues(Arc<()>, String),
    OpenRunningCommands,
    RunningCommandsTick(Arc<()>),
    PickerFuzzy(Arc<()>, bool),
    RunningInterrupt(pane_picker::RunningInterruptAction),
    WatchRunningCommand(Arc<()>, u64, w11term::events::RunningCommandTarget, bool),
    WatchMatchingCommands(Arc<pane_picker::WatchBatch>, bool),
    CopyRunningCommand(Arc<()>, u64, w11term::events::RunningCommandTarget),
    RunningDirectory(pane_picker::RunningDirectoryAction),
    WindowHistory(pane_picker::WindowHistoryAction),
    Compose(Option<clipboard_paste::Origin>),
    Draft(pane_picker::DraftAction),
    PaneText(pane_picker::TextAction),
    StartRemoteText(Arc<pane_picker::RemoteReveal>),
    FinishRemoteText(
        Arc<pane_picker::RemoteReveal>,
        Option<w11term::copy_mode::ScreenId>,
    ),
    PickerHover(u64),
    PickerFrame(u64, u64),
    BookmarksRead(Arc<()>, Option<pane_picker::BookmarkReport>),
    BookmarkRevealed(pane_picker::Reveal, bool),
    StartBookmarkRange(Arc<pane_picker::BookmarkCopy>),
    ClearBookmarkRange(Arc<()>),
    CopyBookmark(Arc<pane_picker::BookmarkCopy>),
    BookmarkCopied(Arc<pane_picker::BookmarkCopy>, Result<String, &'static str>),
    BookmarkLabel(pane_picker::BookmarkLabel),
    SavedManualsRead(
        Arc<()>,
        Result<command_reference::SavedManualLookup, String>,
    ),
    SavedLogBookmarksRead(Arc<()>, Result<health::log_bookmarks::Lookup, String>),
    WorkspaceSearch(pane_picker::WorkspaceSearchAction),
    PaneLayoutsLoaded(pane_picker::LoadedLayouts),
    PickerChoose(u64),
    PickerCopyAddress(u64, String),
    PickerCompare(Arc<()>, pane_picker::Pair),
    PickerRecoverSsh(Arc<()>, pane_picker::Recovery),
    StopLineAlerts(Arc<pane_picker::StopLineAlerts>),
    PickerBatch(pane_picker::BatchChange),
    PickerReconnectReport(Arc<()>, String),
    RunPickerRecovery(pane_picker::Recovery, Option<Arc<tokio::sync::Semaphore>>),
    PickerCopyTabAddress(command_palette::TabAddress),
    PlacePane(TabId, pane_picker::PlacementTarget, Direction),
    PickerFocus(u8),
    PickerFromMenu(Shortcut),
    SetTitleFiles(u64, bool),
    PickerFocusAfterMenu(Arc<()>),
    LocalProfile(local_profile::Action),
    Files(FileAction),
    OfflineSftpCopies(file_drawer::recent_copies::Action),
    SavedFileComparison(file_drawer::comparison_archive::Action),
    PaneTextCaptured(u64, Result<Option<pane_text::Capture>, String>),
    PaneReaderCaptured(clipboard_paste::Origin, Result<pane_text::Capture, String>),
    SavedFolderComparison(file_drawer::folder_report::saved::Action),
    ResumeFileReview(file_drawer::analysis::LiveReview),
    HintRevealed(Arc<()>, Result<(), String>),
    AccessibleSelection(crate::accessibility::SelectionRequest),
    SplitPane(Axis, Option<String>),
    OpenInDirectory(directory_split::Destination, directory_split::Origin),
    SaveFolderShortcut(directory_split::Origin),
    DuplicateProfileInFolder(directory_split::Origin),
    OpenOnSshConnection(
        directory_split::Destination,
        directory_split::SharedSshOrigin,
    ),
    OpenExplorer(directory_split::Origin),
    CopyCurrentDirectory(directory_split::Origin),
    DirectoryCopyReady(Arc<()>, Result<String, String>),
    ExplorerOpened(Result<(), String>),
    PaneNeighbor(Direction),
    FocusPreviousPane(previous_pane::Target),
    FollowPaneHistory(PaneHistoryTarget),
    SwapPanes(PaneSwap),
    SplitAuto(TabId),
    RotateSplit(PaneRotation),
    BalancePanes(PaneBalance, Option<Arrangement>),
    ChoosePaneLayout(PaneBalance),
    RestorePaneLayout(PaneRestore),
    ZoomPane,
    ClosePane,
    MovePaneToTab,
    MovePaneToNewWindow(Option<u64>),
    MoveTabToWindow,
    MoveTabToExistingWindow(Option<TabId>, u64),
    MoveAllTerminalTabs(u64),
    DuplicateTabLayout(TabId, DuplicateTabDestination),
    ReopenClosedTab(Option<TabId>),
    PickerReopenSeparately(pane_picker::ClosedItem),
    PickerReopenInFolders(pane_picker::ClosedItem),
    PickerForgetClosedItem(pane_picker::ClosedItem),
    ClosedTabWindowFinished(TabId, Arc<()>, bool),
    ReopenClosedPane(Option<TabId>),
    MoveTab(TabId, Direction),
    ChooseTabPosition(TabId),
    PlaceTab(w11term::tabs::TabMove),
    SetTabPinned(TabId, bool),
    TabHeaderMenu(TabId, Option<pane_menu::Offer>, String),
    SetTabColor(TabId, Option<TabColor>),
    CloseTabs(bulk_tab_close::Offer),
    CloseReviewed(Arc<close_review::Review>, ContentDialogResult),
    WindowTick,
    WindowTargetsChanged,
    WindowSearchChanged,
    PaneActivityChanged,
    FocusWindowResult(u64, tab_windows::SearchTarget),
    WindowFocusFailed(&'static str),
    DismissWindowError,
    ShellCheck(u64, shell_check::Action),
    ProfileShortcutFinished(Result<(), String>),
    PowerShellFolderPicked(Result<Option<Box<LocalOptions>>, String>),
    TransferRequest(u64, u64),
    TransferReady(u64),
    TransferClaim(u64),
    TransferDone(u64),
    TransferCanceled(u64),
    PaneFocus(TabId),
    SetPaneReadOnly(bool),
    BroadcastTyping(pane_broadcast::Action),
    PaneRatio(u64, Vec<bool>, f64),
    HoverPane(TabId),
    DividerPress(u64, Vec<bool>, f64),
    DividerEnd(u64, Vec<bool>),
    DeviceAction(bool),
    DeviceDone(TabId, bool, Result<String, String>),
    RestoreWindow(Option<TabId>),
    TogglePlayer(String),
    ControlIdle,
    WatchRejected,
    RetryWatchers,
    Control(w11term::control::UiRequest),
    ControlResizeDone(control_resize::Completion),
    PromptEdit(TabId, u64, usize, String),
    PromptRememberSshKey(TabId, u64, bool),
    PromptReply(TabId, u64, ContentDialogResult),
    GenerateKey(TabId),
    KeyGenerated(TabId, Result<w11term::keys::DeviceKey, String>),
    CopyPublicKey(TabId),
    CopyLastCommand,
    CopyShellSetup(shell_setup::Setup),
    History(command_history::Action),
    HostGroup(host_groups::Action),
    DraftPlayer(TabId, String, bool),
    Durability(durable_view::Action),
    Discovery(session_browser::Action),
    FrameReady(TabId, u64),
    JumpToCommandContext(TabId, w11term::terminal::ScrollbackTarget),
    ScrollbackJump(
        TabId,
        w11term::terminal::ScrollbackView,
        pane_view::FooterJump,
    ),
    RequestWindowClose,
    CloseWindow,
    Select(Option<usize>, u64, bool),
    CloseTab(String),
    CancelConnectionForm(TabId),
    SetupForm(TabId, profile_form::SetupAction),
    Reorder(Vec<String>, Option<TabId>, u64),
    SyncSelection(u64),
    Shortcut(Shortcut),
    ProfileMenu(String),
    QuickConnect(quick_connect::Action),
    SshIdentity(identity_picker::Action),
    ProfileDotfiles(TabId, profile_dotfiles::Action),
    ProfileTools(TabId, profile_tools::Action),
    ToolProfileAudit(TabId, tool_profile_audit::Action),
    MoveProfile(String, isize, Arc<[String]>),
    SetProfilePin(String, bool),
    FilterProfiles(String),
    ToggleProfileSearchHelp,
    FilterSettings(String),
    ToggleSettingsSearchHelp,
    StartupProfile(String),
    ClearStartupWorkspace,
    WindowActivation(bool),
    SettingsMenu,
    EditSummon,
    Keyboard(keyboard_settings::Edit),
    KeyboardFile(keyboard_settings::transfer::Action),
    Patterns(pattern_settings::Edit),
    SavedCommands(saved_commands::Edit),
    CommandReference(command_reference::Action),
    Diagnostics(diagnostics::Action),
    Health(health::Action),
    Triage(triage::Action),
    FlameGraph(flame_graph::Action),
    PacketCapture(packet_capture::Action),
    SyscallView(syscall_view::Action),
    OpenRouter(openrouter_assistance::Action),
    WindowsRelease(windows_release::Action),
    ExplorerSettings(explorer_settings::Action),
    WordDelimiters(word_delimiters::Edit),
    Workspace(workspace_view::WorkspaceAction),
    ImportConfig(config_import::Action),
    Font(Option<usize>),
    DefaultCursorStyle(Option<usize>),
    CursorGuide(Option<usize>),
    Ligatures(bool),
    FollowWindowsTextSize(bool),
    WindowsTextSizeChanged,
    Interaction(InteractionField, bool),
    MultilinePasteWarning(Option<usize>),
    TabMode(Option<usize>),
    TabPlacement(Option<usize>),
    TabWidth(Option<usize>),
    TabNumbers(Option<usize>),
    ToolbarMode(Option<usize>),
    PickTab(TabId),
    ChooseSplit(Arc<()>, TabId),
    SelectSidebarTab(TabId),
    ExpandSidebarTab(TabId, bool),
    SidebarPane(tab_sidebar::Target, tab_sidebar::PaneAction),
    DragTabSidebar(u64, sidebar_resize::Motion),
    RevealSidebarTab(TabId),
    CaptureLost(TabId),
    FinalizeCapture(TabId, u64),
    PointerExit(TabId),
    DragScroll(TabId),
    PasteRaw,
    Paste,
    Clipboard(clipboard_paste::Action),
    PaneDrop(pane_drop::Action),
    CopyResult(TabId, u64, Result<(), String>),
    SelectAll(Option<clipboard_paste::Origin>),
    OpenSshHealth(Option<clipboard_paste::Origin>),
    ToggleSftpFiles(Option<clipboard_paste::Origin>),
    PaneFind(Option<clipboard_paste::Origin>, Shortcut),
    CopyFind(Option<clipboard_paste::Origin>, u64, Arc<str>),
    SelectFindMatch(find_copy::Offer),
    CopyFindLines(find_copy::Action),
    BookmarkFind(
        Option<clipboard_paste::Origin>,
        u64,
        w11term::search::MatchBookmark,
    ),
    WatchFind(find_alert::Offer, Option<w11term::events::MatchInterval>),
    CopySelection(Option<clipboard_paste::Origin>, keyboard_copy::Format),
    SelectAllResult(
        TabId,
        u64,
        Result<w11term::copy_mode::CopyMode, &'static str>,
    ),
    CopyWordResult(TabId, u64, Option<w11term::copy_mode::WordTarget>),
    CopyMatchResult(TabId, u64, Result<w11term::search::CopyMatch, &'static str>),
    CopyMarkResult(TabId, u64, bool),
    Pointer(TabId, PointerEventInfo, MouseEventKind),
    RenderError(TabId, String),
    RetryRender(TabId),
    Edit(TabId, Field, String),
    Auth(TabId, Option<usize>),
    TerminalPreset(TabId, Option<usize>),
    ProfileColorScheme(TabId, ColorScheme),
    ProfileTabColor(TabId, TabColor),
    ProfileCommandNotifications(TabId, CommandNotifications),
    SaveProfile(TabId),
    SaveProfileOnly(TabId),
    ConnectOnce(TabId),
    EditProfile(String),
    EditActiveProfile,
    DuplicateProfile(TabId),
    DeleteProfile(TabId),
    ConfirmDeleteProfile(TabId, bool),
    WindowSize(WindowSize),
    Geometry {
        client: (f64, f64),
        scale: f32,
        delta: (f64, f64),
        epoch: u64,
        first: bool,
    },
    PaneMeasured(TabId),
    GridFallback(u64),
    FindEdit(TabId, String),
    FindSeed(
        TabId,
        u64,
        u64,
        Arc<w11term::interaction::FindSelection>,
        String,
    ),
    FindOption(TabId, FindOption, bool),
    FindApply(TabId, u64),
    FindFocus(TabId, u64, u8),
    FindFocusResult(TabId, u64, bool),
    #[cfg(feature = "ui-smoke")]
    Smoke(u8),
}

fn live_tab(label: String, source: Source, preferences: impl Into<PanePreferences>) -> AppTab {
    live_tab_sized(
        label,
        source,
        TerminalSize::default(),
        preferences,
        None,
        None,
    )
}
fn live_tab_sized(
    label: String,
    source: Source,
    size: TerminalSize,
    preferences: impl Into<PanePreferences>,
    connection: Option<w11term::ssh::ConnectionShare>,
    saved: Option<w11term::durable::DurableReference>,
) -> AppTab {
    let session = if matches!(&source, Source::Ssh(ssh) if ssh.durable) {
        Session::start_durable(source.clone(), size, preferences, connection, saved)
    } else if let Source::Replay(path) = &source {
        Session::start_replay_pane(path.clone(), size, preferences)
    } else if let Source::ViewRecording(path) = &source {
        Session::start_view_recording_pane_with_preferences(path.clone(), size, preferences)
    } else {
        Session::start_configured_with_connection(source.clone(), size, preferences, connection)
    };
    live_tab_for_session(label, source, session)
}

fn live_tab_for_session(label: String, source: Source, session: Session) -> AppTab {
    AppTab {
        label,
        page: Page::Terminal(LiveTab {
            pane_name: None,
            forwards: Box::new(local_forwards::Routes::new(&session)),
            folder_sharing: None,
            startup: None,
            observed_frame: 0,
            shell_check: None,
            files: Box::default(),
            discovery: None,
            copy_output_unavailable: Some("waiting for shell markers"),
            failed_command_jumps: [false; 2],
            bookmark_actions: [false; 4],
            can_clear_scrollback: false,
            split_directory_report: None,
            color_scheme: source.color_scheme(),
            source,
            confirm_end: false,
            durable_phase: None,
            profile_name: None,
            pane_font_size: Cell::new(None),
            surface: PaneSurface::default(),
            device_busy: false,
            read_only: Rc::default(),
            device_message: None,
            session: Box::new(session),
            last_size: Rc::new(Cell::new(None)),
            error: None,
            selection: Rc::new(RefCell::new(None)),
            hover: Rc::new(RefCell::new(None)),
            remote_mouse: Default::default(),
            clicked_link: None,
            last_click: None,
            scroll_direction: 0,
            scroll_tick: false,
            gesture: 0,
            find: Box::default(),
            draft: Box::default(),
            prompt_id: None,
            login: Login::default(),
            connection_generation: 0,
        }),
    }
}

fn source_label(source: &Source) -> String {
    match source {
        Source::Local(shell) if let Some(distro) = shell.wsl_distribution() => {
            format!("WSL: {distro}")
        }
        Source::Local(shell) => shell
            .executable
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        Source::Demo => LAB.into(),
        Source::Replay(path) | Source::ViewRecording(path) => {
            format!("Replay · {}", path.display())
        }
        Source::TimedReplay(path) | Source::PausedReplay(path) => {
            format!("Timed replay · {}", path.display())
        }
        Source::WorkspaceRecording(recording) => {
            let kind = if source.is_timed_replay() {
                "Timed replay"
            } else {
                "Replay"
            };
            format!("{kind} · {}", recording.path().display())
        }
        Source::Ssh(ssh) => format!("{}@{}:{}", ssh.user, ssh.host, ssh.port),
    }
}

fn profile_pin_action(name: &str, pinned: bool) -> (String, &'static str) {
    if pinned {
        (format!("Unpin {name} from New Tab"), "\u{e77a}")
    } else {
        (format!("Pin {name} to New Tab"), "\u{e718}")
    }
}

fn profile_label(name: &str, ssh: &SshOptions) -> String {
    format!("{name}    {}@{}:{}", ssh.user, ssh.host, ssh.port)
}

// The native + flyout returns the full label. Saved SSH profiles also use
// four spaces before their address, so only strip a real shortcut suffix.
fn profile_menu_shortcut(label: &str) -> Option<Shortcut> {
    let command = label
        .rsplit_once("    ")
        .filter(|(_, suffix)| suffix.parse::<w11term::shortcuts::Chord>().is_ok())
        .map_or(label, |(command, _)| command);
    match command {
        quick_connect::LABEL => Some(Shortcut::QuickConnect),
        NEW_PROFILE => Some(Shortcut::NewProfile),
        command_palette::FIND_PROFILE_LABEL => Some(Shortcut::FindProfile),
        command_palette::WINDOW_PROFILE_LABEL => Some(Shortcut::OpenProfileInNewWindow),
        _ => None,
    }
}

impl TerminalApp {
    fn watch_control(&mut self, context: &ComponentContext<Self>) {
        let receiver = self.control_rx.clone();
        self.control_task = Some(context.spawn_background_with_rejection(
            move |cancel| {
                loop {
                    if cancel.is_cancelled() {
                        return Message::ControlIdle;
                    }
                    match receiver
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_millis(200))
                    {
                        Ok(UiWork::Control(request)) => return Message::Control(request),
                        Ok(UiWork::ProfileTestChanged(id)) => {
                            return Message::ProfileTestChanged(id);
                        }
                        Ok(UiWork::SftpLogWriting(pane, generation, serial, kind, ticket)) => {
                            return Message::Files(FileAction::Log(
                                pane,
                                generation,
                                serial,
                                file_drawer::log_document::Action::ExportWriting(kind, ticket),
                            ));
                        }
                        Ok(UiWork::AttentionChanged) => return Message::AttentionChanged,
                        Ok(UiWork::FolderAuthority) => return Message::FolderAuthority,
                        Ok(UiWork::TextSizeChanged) => return Message::WindowsTextSizeChanged,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(_) => return Message::ControlIdle,
                    }
                }
            },
            Message::WatchRejected,
        ));
    }
    fn active_profile_editor(&self) -> Option<TabId> {
        self.tabs.active()?.page.connection_test()?;
        self.tabs.active_id()
    }
    fn can_use_profile_catalog(&self) -> bool {
        self.profile_error.is_none() && self.can_open_window_dialog()
    }

    fn can_open_window_dialog(&self) -> bool {
        self.title_editor.is_none() && self.can_show_title_editor()
    }

    // A title edit can queue another rename until its own Closed callback.
    // No other active dialog may be bypassed, even while a prompt is pending.
    fn can_show_title_editor(&self) -> bool {
        !self.choosing_powershell_folder
            && !self.saving_profile_shortcut
            && !self.keyboard_file_pending()
            && self.offline_copies.is_none()
            && self.saved_file_comparison.is_none()
            && self.saved_folder_comparison.is_none()
            && self.disconnect_review.is_none()
            && self.close_review.is_none()
            && !self.clipboard.is_open()
            && match self.tabs.active().map(|tab| &tab.page) {
                Some(Page::Terminal(tab)) => !tab.dialog_open(),
                Some(page) => !page
                    .connection_test()
                    .and_then(|state| state.running.as_ref())
                    .is_some_and(|test| test.prompt.is_some() || test.prompts.current().is_some()),
                _ => true,
            }
    }

    fn connection_ui(&mut self, id: TabId) {
        let active = self.tabs.active_id() == Some(id);
        let health_filter = self.health.inventory_filter(self);
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let frame = tab.session.frames.load();
        tab.observe_file_connection(frame.connection_generation, active);
        let prompt_id = frame.prompt.as_ref().map(|p| p.id);
        if self.hints.borrow().as_ref().is_some_and(|h| {
            h.pane == id
                && (prompt_id.is_some()
                    || h.frame.connection_generation != frame.connection_generation
                    || h.frame.cols != frame.cols
                    || h.frame.rows.len() != frame.rows.len())
        }) {
            self.hints.borrow_mut().take();
            self.keyboard.set_hints(false);
            tab.surface.invalidator.invalidate();
        }
        if prompt_id.is_some() && self.picker.take().is_some() {
            self.keyboard.set_picker(None);
        }
        let changed = prompt_id != tab.prompt_id;
        self.keyboard
            .set_game_mode(tab.session.player.read().unwrap().game_mode);
        if changed {
            tab.login = Login::new(frame.prompt.as_ref());
            tab.prompt_id = prompt_id;
        }
        if tab.connection_generation != frame.connection_generation {
            self.header.borrow_mut().take();
            tab.connection_generation = frame.connection_generation;
            *tab.draft = Default::default();
            if active && self.picker.as_ref().is_some_and(|p| p.composing()) {
                self.picker = None;
                self.keyboard.set_picker(None);
            }
            self.clipboard.input_origin.update(|origin| {
                origin.map(|mut origin| {
                    if origin.pane == tab.session.pane_id {
                        origin.connection = frame.connection_generation;
                    }
                    origin
                })
            });
            tab.reset_transport_input(&self.keyboard);
        }
        if prompt_id.is_some() {
            self.title_editor = None;
            self.disconnect_review = None;
            if active {
                self.close_review = None;
                self.offline_copies = None;
                if let Some(panel) = self.saved_file_comparison.take() {
                    self.diagnostic_control.cancel(&panel.ticket());
                }
                self.saved_folder_comparison = None;
            }
            tab.files.cancel_entry_dialog();
            tab.files.end_filter_edit();
        }
        let editing_files =
            !self.health.open && (tab.files.entry_dialog_open() || tab.files.filter_editing());
        self.clipboard.connection_changed(
            tab.session.pane_id,
            frame.connection_generation,
            prompt_id.is_some()
                || tab.read_only.get()
                || editing_files
                || self.offline_copies.is_some()
                || self.saved_file_comparison.is_some()
                || self.saved_folder_comparison.is_some(),
        );
        let discovery = tab
            .discovery
            .as_ref()
            .and_then(|_| tab.session.durable_state());
        let search_field = if let Some(panel) = &self.saved_file_comparison {
            panel.keyboard_field()
        } else {
            tab.discovery
                .as_ref()
                .zip(discovery.as_ref())
                .filter(|(_, state)| state.phase.is_browser() && prompt_id.is_none())
                .map(|(browser, state)| {
                    SearchField::Sessions(id, state.listing_revision, browser.query_revision)
                })
                .or_else(|| {
                    self.triage
                        .keyboard_search()
                        .filter(|_| prompt_id.is_none())
                })
                .or_else(|| {
                    tab.files
                        .keyboard_search(tab.session.pane_id)
                        .filter(|_| prompt_id.is_none() && !self.health.open)
                })
                .or(health_filter.filter(|_| prompt_id.is_none()))
        };
        self.keyboard.watch_search_field(search_field);
        // A browser can pass through Connecting or Failed after Choose. Keep
        // keyboard input local until the verified remote PTY is attached.
        let can_send_keys = prompt_id.is_none()
            && !tab.device_busy
            && (tab.discovery.is_none()
                || discovery.is_some_and(|state| {
                    matches!(
                        state.phase,
                        w11term::ssh::DurablePhase::Attached | w11term::ssh::DurablePhase::Direct
                    )
                }));
        if changed || (tab.discovery.is_some() && self.keyboard.has_target() != can_send_keys) {
            self.keyboard.set_target(if can_send_keys {
                Some((
                    tab.session.input.clone(),
                    tab.session.frames.clone(),
                    tab.read_only.clone(),
                ))
            } else {
                None
            });
            self.keyboard
                .set_search(prompt_id.is_none() && tab.find.open);
        } else if tab.discovery.is_none() && !can_send_keys {
            self.keyboard.set_target(None);
        }
        self.keyboard
            .set_modal(editing_files || !self.can_open_window_dialog());
    }
    fn login_for(
        &mut self,
        id: TabId,
        prompt_id: u64,
    ) -> Option<(&w11term::prompts::Prompts, &mut Login)> {
        let (prompts, login) = match &mut self.tabs.get_mut(id)?.page {
            Page::Terminal(tab) => {
                if tab.prompt_id != Some(prompt_id) {
                    return None;
                }
                (&tab.session.prompts, &mut tab.login)
            }
            page => {
                let test = page.connection_test_mut()?.running.as_mut()?;
                (&test.prompts, &mut test.login)
            }
        };
        (prompts.current()?.id == prompt_id).then_some((prompts, login))
    }

    fn prompt_view(
        &self,
        id: TabId,
        login: &Login,
        can_remember: bool,
        prompt: &w11term::prompts::Prompt,
        context: &ViewContext<Self>,
    ) -> View {
        use w11term::prompts::Question;
        let prompt_id = prompt.id;
        let (title,primary,children):(String,&str,Vec<View>)=match &prompt.question {
            Question::HostKey{host,port,host_key_alias,algorithm,fingerprint}=>("Trust this SSH host?".into(),"Accept and save",vec![
                TextBlock::new().text(match host_key_alias {
                    Some(alias) => format!("Connecting to {host}:{port}\nSave the host key as {alias}"),
                    None => format!("First connection to {host}:{port}"),
                }).text_wrapping(TextWrapping::Wrap).into(),
                TextBlock::new().text(format!("{algorithm}\n{fingerprint}")).text_wrapping(TextWrapping::Wrap).into(),
                TextBlock::new().text("Verify this fingerprint with the server owner. Accepting saves it in your OpenSSH known_hosts file.").text_wrapping(TextWrapping::Wrap).into(),
            ]),
            Question::Authentication{endpoint,instructions,challenges,..}=> {
                let mut children:Vec<View>=vec![
                    TextBlock::new().text(format!("Server · {}", endpoint.address())).text_wrapping(TextWrapping::Wrap).into(),
                    TextBlock::new().text(format!("Account · {}", endpoint.account())).text_wrapping(TextWrapping::Wrap).into(),
                    TextBlock::new().text(instructions).text_wrapping(TextWrapping::Wrap).into(),
                ];
                for (index,challenge) in challenges.iter().enumerate(){
                    children.push(TextBlock::new().text(&challenge.label).text_wrapping(TextWrapping::Wrap).into());
                    let value=login.answers.get(index).map_or("",|v|v.as_str());
                    children.push(if challenge.echo {
                        TextBox::new().text(value).automation_name(&challenge.label).on_text_changed(context.callback(move |value|Message::PromptEdit(id,prompt_id,index,value))).into()
                    }else{
                        PasswordBox::new().password(value).automation_name(&challenge.label).password_reveal_mode(PasswordRevealMode::Hidden).on_password_changed(context.callback(move |value|Message::PromptEdit(id,prompt_id,index,value))).into()
                    });
                }
                let heading = if endpoint.additional_factor() { "Verify SSH sign-in" } else { "SSH sign-in" };
                (heading.into(),"Sign in",children)
            }
            Question::IdentityPassphrase { identity, retry } => {
                let instructions = if *retry {
                    "Could not unlock this key. Try the passphrase again."
                } else {
                    "Enter the passphrase to unlock this private key on this device."
                };
                let value = login.answers.first().map_or("", |value| value.as_str());
                let field = PasswordBox::new()
                    .password(value)
                    .automation_name("Key passphrase")
                    .password_reveal_mode(PasswordRevealMode::Hidden)
                    .on_password_changed(context.callback(move |value| {
                        Message::PromptEdit(id, prompt_id, 0, value)
                    }));
                (
                    "Unlock SSH private key".into(),
                    "Unlock",
                    vec![
                        TextBlock::new().text(identity).text_wrapping(TextWrapping::Wrap).into(),
                        TextBlock::new().text(instructions).text_wrapping(TextWrapping::Wrap).into(),
                        field.into(),
                        if can_remember { CheckBox::new()
                            .automation_name("Keep this key unlocked for reconnects")
                            .is_checked(login.remember_ssh_key)
                            .on_is_checked_changed(context.callback(move |remember| {
                                Message::PromptRememberSshKey(id, prompt_id, remember)
                            }))
                            .content("Keep this key unlocked for reconnects") } else { View::empty() },
                    ],
                )
            }
        };
        ContentDialog::new()
            .is_open(true)
            .title(title)
            .primary_button_text(primary)
            .close_button_text("Cancel")
            .on_closed(context.callback(move |result| Message::PromptReply(id, prompt_id, result)))
            .content(
                ScrollViewer::new().max_height(360.0).content(
                    StackPanel::new()
                        .max_width(500.0)
                        .spacing(12.0)
                        .keyed_children(
                            children
                                .into_iter()
                                .enumerate()
                                .map(|(i, v)| KeyedView::new(i.to_string(), v)),
                        ),
                ),
            )
    }
    fn find_selection(&self) -> Option<w11term::interaction::FindSelection> {
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        if tab.find.open || !tab.find_available() {
            return None;
        }
        tab.selection
            .borrow()
            .as_ref()?
            .find_target(&tab.session.frames.load())
    }

    fn find(&mut self, close: bool, direction: Option<FindMove>, context: &ComponentContext<Self>) {
        let opening = !close
            && direction.is_none()
            && matches!(self.tabs.active(), Some(AppTab { page: Page::Terminal(tab), .. }) if !tab.find.open);
        if opening && self.request_copy_mode_find(keyboard_copy::FindTarget::Pane, context) {
            return;
        }
        let selection = opening.then(|| self.find_selection()).flatten();
        self.show_find(close, direction, selection, context);
    }

    fn show_find(
        &mut self,
        close: bool,
        direction: Option<FindMove>,
        selection: Option<w11term::interaction::FindSelection>,
        context: &ComponentContext<Self>,
    ) {
        self.close_copy_mode();
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        if !close && !tab.find_available() {
            self.keyboard.set_search(false);
            return;
        }
        let configure = !tab.find.open
            || tab.find.pending
            || tab
                .session
                .frames
                .load()
                .search
                .as_ref()
                .is_none_or(|s| !tab.find.matches(s));
        if close {
            tab.close_find(false);
            self.keyboard.set_search(false);
        } else {
            if tab.find.open && direction.is_some() {
                tab.find.remember(tab.session.frames.load().search.as_ref());
            }
            tab.find.open = true;
            tab.find.epoch += 1;
            self.keyboard.set_search(true);
            if let Some(selection) = selection {
                let epoch = tab.find.epoch;
                let view = self.watch_epoch;
                tab.read_find_selection(selection, context, move |target, seed| {
                    Message::FindSeed(id, epoch, view, target, seed)
                });
            }
            if configure {
                tab.find.apply(&tab.session);
            }
            if let Some(direction) = direction {
                let command = match direction {
                    FindMove::Step(n) => Command::SearchNavigate(n),
                    FindMove::Edge { newest } => Command::SearchEdge { newest },
                };
                let _ = tab.session.input.send(command);
            }
            let epoch = tab.find.epoch;
            context.spawn_background(move |_| {
                std::thread::sleep(Duration::from_millis(20));
                Message::FindFocus(id, epoch, 0)
            });
        }
        self.invalidator.invalidate();
    }
    fn apply_find(&mut self, id: TabId, epoch: u64) {
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
            && tab.find.open
            && tab.find.epoch == epoch
        {
            tab.find.apply(&tab.session);
        }
    }
    fn find_view(&self, id: TabId, tab: &LiveTab, context: &ViewContext<Self>) -> View {
        let frame = tab.session.frames.load();
        let scale = self
            .text_size
            .as_ref()
            .and_then(text_size::Monitor::current)
            .unwrap_or(1.0);
        let width = (self.width - 16.0).clamp(300.0, 640.0);
        let wrap_flags = width < 530.0 * scale;
        let wrap_status = width < 630.0 * scale;
        let origin = self.paste_origin();
        let epoch = tab.find.epoch;
        let status = tab.find.status(frame.search.as_ref());
        let matches = frame
            .search
            .as_ref()
            .filter(|result| tab.find.matches(result) && result.selected.is_some());
        let preview = matches.is_some_and(|result| result.total == 1);
        let expand_hint = self
            .appearance
            .read()
            .unwrap()
            .shortcuts
            .get(KeyAction::FindAllPanes.binding())
            .map_or_else(
                || "Find in all panes".to_owned(),
                |key| format!("Find in all panes ({key})"),
            );
        Border::new()
            .grid_row(1)
            .horizontal_alignment(HorizontalAlignment::Right)
            .vertical_alignment(VerticalAlignment::Top)
            .margin(8.0)
            .padding(8.0)
            .corner_radius(6.0)
            .background(Color::rgb(40, 42, 48))
            .width(width)
            .content(
                Grid::new()
                    .rows([GridLength::Auto, GridLength::Auto])
                    .row_spacing(4.0)
                    .columns([
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .children((
                        TextBox::new()
                            .element_ref(&tab.find.input)
                            .automation_id(self.keyboard.find_tag())
                            .text(&tab.find.query)
                            .placeholder_text("Find · ↑↓ history · Enter next · Esc close")
                            .automation_name("Find in scrollback")
                            .on_text_changed(
                                context.callback(move |text| Message::FindEdit(id, text)),
                            ),
                        Button::new()
                            .grid_column(1)
                            .style(ButtonStyle::Subtle)
                            .automation_name("Previous match (Shift+Enter)")
                            .on_click(context.callback(move |_| {
                                Message::PaneFind(origin, Shortcut::FindPrevious)
                            }))
                            .content(TextBlock::new().text("↑"))
                            .tooltip_with(title_tools::below(
                                "Previous match · Shift+Enter\nOldest match · Ctrl+Up",
                            )),
                        Button::new()
                            .grid_column(2)
                            .style(ButtonStyle::Subtle)
                            .automation_name("Next match (Enter)")
                            .on_click(
                                context.callback(move |_| {
                                    Message::PaneFind(origin, Shortcut::FindNext)
                                }),
                            )
                            .content(TextBlock::new().text("↓"))
                            .tooltip_with(title_tools::below(
                                "Next match · Enter\nNewest match · Ctrl+Down",
                            )),
                        title_tools::button("Saved terminal searches")
                            .grid_column(3)
                            .is_enabled(self.picker.is_none())
                            .height(32.0)
                            .on_click(context.callback(move |_| {
                                Message::SavedFind(pane_picker::SavedFindAction::Open(origin, epoch))
                            }))
                            .content(FontIcon::new().glyph("\u{e734}"))
                            .tooltip_with(title_tools::below("Saved searches and pane highlights")),
                        title_tools::button("Search this query in all panes")
                            .grid_column(4)
                            .height(32.0)
                            .on_click(context.callback(move |_| {
                                Message::PaneFind(origin, Shortcut::FindAllPanes)
                            }))
                            .content(FontIcon::new().glyph("\u{e7c4}"))
                            .tooltip_with(title_tools::below(expand_hint)),
                        Button::new()
                            .grid_column(5)
                            .style(ButtonStyle::Subtle)
                            .automation_name("Close find (Escape)")
                            .on_click(
                                context.callback(move |_| {
                                    Message::PaneFind(origin, Shortcut::FindClose)
                                }),
                            )
                            .content(TextBlock::new().text("×"))
                            .tooltip_with(title_tools::below(
                                "Esc closes Find here. Shift+Esc returns to your starting position.",
                            )),
                        Grid::new()
                            .grid_row(1)
                            .grid_column_span(6)
                            .rows([GridLength::Auto, GridLength::Auto, GridLength::Auto])
                            .columns([
                                GridLength::Auto,
                                GridLength::Auto,
                                GridLength::Auto,
                                GridLength::STAR,
                                GridLength::Auto,
                            ])
                            .column_spacing(12.0)
                            .children((
                                CheckBox::new()
                                    .min_width(0.0)
                                    .automation_name("Match case")
                                    .is_checked(tab.find.sensitive)
                                    .on_is_checked_changed(context.callback(move |v| {
                                        Message::FindOption(id, FindOption::Case, v)
                                    }))
                                    .content("Match case"),
                                CheckBox::new()
                                    .grid_column(1)
                                    .min_width(0.0)
                                    .automation_name("Regular expression")
                                    .is_checked(tab.find.regex)
                                    .on_is_checked_changed(context.callback(move |v| {
                                        Message::FindOption(id, FindOption::Regex, v)
                                    }))
                                    .content("Regex"),
                                CheckBox::new()
                                    .grid_row(i32::from(wrap_flags))
                                    .grid_column(if wrap_flags { 0 } else { 2 })
                                    .min_width(0.0)
                                    .automation_name("Whole word")
                                    .is_checked(tab.find.whole_word)
                                    .on_is_checked_changed(context.callback(move |v| {
                                        Message::FindOption(id, FindOption::WholeWord, v)
                                    }))
                                    .content("Whole word"),
                                if matches.is_some() {
                                    let hint = match (preview, self.keyboard.find_preview_key_available()) {
                                        (true, true) => "Preview surrounding lines · F4",
                                        (true, false) => "Preview surrounding lines",
                                        (false, true) => "List matches in this pane · Ctrl+Enter\nPreview surrounding lines · F4",
                                        (false, false) => "List matches in this pane · Ctrl+Enter",
                                    };
                                    Button::new()
                                        .style(ButtonStyle::Subtle)
                                        .padding(Thickness::new(5.0, 0.0, 5.0, 0.0))
                                        .grid_row(i32::from(wrap_status) + i32::from(wrap_flags))
                                        .grid_column(if wrap_status { 0 } else { 3 })
                                        .grid_column_span(if wrap_status { 5 } else { 1 })
                                        .horizontal_alignment(HorizontalAlignment::Left)
                                        .automation_id("find-status")
                                        .automation_name(status.clone())
                                        .on_click(context.callback(move |_| {
                                            Message::PaneFind(origin, Shortcut::FindList { preview })
                                        }))
                                        .content(
                                            TextBlock::new()
                                                .text(status)
                                                .text_wrapping(TextWrapping::Wrap),
                                        )
                                        .tooltip_with(title_tools::below(hint))
                                } else {
                                    TextBlock::new()
                                        .grid_row(i32::from(wrap_status) + i32::from(wrap_flags))
                                        .grid_column(if wrap_status { 0 } else { 3 })
                                        .grid_column_span(if wrap_status { 5 } else { 1 })
                                        .vertical_alignment(VerticalAlignment::Center)
                                        .automation_id("find-status")
                                        .text(status)
                                        .text_wrapping(TextWrapping::Wrap)
                                        .into()
                                },
                                StackPanel::new()
                                    .grid_column(if wrap_flags { 1 } else { 4 })
                                    .grid_column_span(if wrap_flags { 4 } else { 1 })
                                    .grid_row(i32::from(wrap_flags))
                                    .horizontal_alignment(HorizontalAlignment::Right)
                                    .orientation(Orientation::Horizontal)
                                    .children((
                                        self.find_copy_button(tab, &frame, context),
                                        self.find_bookmark_button(tab, &frame, context),
                                        self.find_bell(tab, &frame, context),
                                    )),
                            )),
                    )),
            )
    }
    fn active_selection(&self) -> bool {
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
        else {
            return false;
        };
        let frame = tab.session.frames.load();
        self.copy_mode.borrow().as_ref().is_some_and(|mode| {
            Some(mode.pane) == self.tabs.active_id()
                && mode.state.valid(&frame)
                && mode.state.selection().is_some()
        }) || tab
            .selection
            .borrow()
            .as_ref()
            .is_some_and(|selection| selection.can_copy(&frame))
    }

    fn terminal_selection(
        &self,
        tab: &LiveTab,
        frame: &w11term::terminal::Snapshot,
    ) -> Option<Selection> {
        self.copy_mode
            .borrow()
            .as_ref()
            .and_then(|mode| {
                (Some(mode.pane) == self.tabs.active_id() && mode.state.valid(frame))
                    .then(|| mode.state.selection())
                    .flatten()
            })
            .or_else(|| tab.selection.borrow().clone())
            .filter(|selection| selection.can_copy(frame))
    }
    fn clear_selection(&mut self) {
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active_id().and_then(|id| self.tabs.get_mut(id))
        {
            tab.selection.borrow_mut().take();
            tab.scroll_direction = 0;
        }
        self.keyboard.set_selection(false);
        self.invalidator.invalidate();
    }
    fn copy_plain_selection(&self) {
        if let Err(error) = self.copy_selection(keyboard_copy::Format::Original) {
            log::warn!("Copy: {error:#}");
        }
    }

    fn copy_selection(&self, format: keyboard_copy::Format) -> anyhow::Result<()> {
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
            && let Some(selection) = tab.selection.borrow().as_ref()
        {
            let sequence = w11term::clipboard::sequence();
            // Joining rows can shrink a selection. Other formats must fit the
            // clipboard before allocating any extra space for formatting.
            let limit = if format == keyboard_copy::Format::OneLine {
                usize::MAX
            } else {
                w11term::clipboard::MAX_TEXT
            };
            let text = selection
                .text_bounded(
                    &tab.session.frames.load(),
                    self.appearance
                        .read()
                        .unwrap()
                        .interaction
                        .trim_block_selection,
                    limit,
                )
                .map_err(anyhow::Error::msg)?;
            if !text.is_empty() {
                format.write(&text, sequence)?;
            }
        }
        Ok(())
    }
    fn switch_tabs(&mut self, delta: isize, context: &ComponentContext<Self>) {
        if let Some(WindowSwitcher::Splits(map)) = &mut self.switcher {
            map.step(delta);
            return;
        }
        let mode = self
            .appearance
            .read()
            .unwrap()
            .interaction
            .tab_switcher_mode;
        if mode == TabSwitcherMode::Disabled {
            self.tabs.cycle(delta);
            self.activate(context);
            return;
        }
        if self.switcher.is_none() {
            self.switcher =
                TabSwitcher::open(&self.tabs, mode, &self.mru_groups).map(WindowSwitcher::Tabs);
        }
        if let Some(WindowSwitcher::Tabs(switcher)) = &mut self.switcher {
            switcher.step(delta);
        }
        self.sync_switcher_input();
    }
    fn sync_switcher_input(&self) {
        self.keyboard.set_switcher(match self.switcher {
            Some(WindowSwitcher::Tabs(_)) => SwitcherInput::Tabs,
            Some(WindowSwitcher::Splits(_)) => SwitcherInput::Splits,
            None => SwitcherInput::Closed,
        });
    }
    fn finish_switcher(&mut self, commit: bool, context: &ComponentContext<Self>) {
        if commit
            && let Some(WindowSwitcher::Splits(map)) = &self.switcher
            && map.valid(&self.tabs)
            && map.destination().is_none()
        {
            return;
        }
        let switcher = self.switcher.take();
        self.sync_switcher_input();
        if !commit {
            return;
        }
        match switcher {
            Some(WindowSwitcher::Tabs(switcher)) => {
                if let Some(target) = switcher.target(&self.tabs) {
                    self.select_switched_group(target, context);
                }
            }
            Some(WindowSwitcher::Splits(map)) if map.valid(&self.tabs) => {
                if let Some(target) = map.destination() {
                    self.apply_split_choice(map.mode(), target, context);
                }
            }
            _ => {}
        }
    }
    fn select_switched_group(&mut self, group: TabId, context: &ComponentContext<Self>) {
        if let Some(focused) = tab_title::switcher_leaf(&self.tabs.headers(), group) {
            self.tabs.select(focused);
            self.activate(context);
        }
    }
    fn pointer(
        &mut self,
        id: TabId,
        pointer: PointerEventInfo,
        kind: MouseEventKind,
        context: &ComponentContext<Self>,
    ) {
        self.pointer_with_modifiers(id, pointer, kind, crate::input::modifiers(), context);
    }

    fn pointer_with_modifiers(
        &mut self,
        id: TabId,
        pointer: PointerEventInfo,
        kind: MouseEventKind,
        modifiers: KeyModifiers,
        context: &ComponentContext<Self>,
    ) {
        if !self.tabs.visible(id) {
            return;
        }
        // Consume even blocked motion, including scrollbar gestures. Releasing
        // a key or finishing a drag must not replay it as a focus request.
        let follow = self
            .appearance
            .read()
            .unwrap()
            .interaction
            .focus_follows_mouse;
        let movement = self.mouse_motion.observe(
            if follow {
                crate::input::cursor_screen()
            } else {
                None
            },
            kind,
            &pointer,
            modifiers,
        );
        let keyboard_navigation = self
            .copy_mode
            .borrow()
            .as_ref()
            .is_some_and(|m| m.pane == id)
            || self.hints.borrow().as_ref().is_some_and(|h| h.pane == id);
        // Scrolling a background pane preserves the active pane's keyboard route and editors.
        if !keyboard_navigation
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get_mut(id)
            && tab.remote_mouse.held.is_none()
            && tab.clicked_link.is_none()
            && !tab.selection.borrow().as_ref().is_some_and(|s| s.dragging)
            && tab.surface.scrollbar.pointer(
                pointer,
                kind,
                |mark| {
                    let frame = tab.session.frames.load();
                    let retained = match mark {
                        Some(scrollback_bar::ScrollMark::FailedCommand(row)) => {
                            frame.failed_command_rows.contains(row)
                        }
                        Some(scrollback_bar::ScrollMark::Bookmark(row)) => {
                            frame.scrollback_bookmarks.binary_search(row).is_ok()
                        }
                        Some(scrollback_bar::ScrollMark::Find(_, painted)) => {
                            tab.find.open
                                && !tab.find.pending
                                && frame.search.as_ref().is_some_and(|result| {
                                    tab.find.matches(result)
                                        && Arc::ptr_eq(painted, &result.match_rows)
                                })
                        }
                        None => true,
                    };
                    if !retained {
                        return None;
                    }
                    frame.scrollback_view()
                },
                |view, action| {
                    use scrollback_bar::{ScrollAction, ScrollMark};
                    let _ = tab.session.input.send(match action {
                        ScrollAction::Position(row) => view.scroll_to(row),
                        ScrollAction::Mark(
                            ScrollMark::FailedCommand(row) | ScrollMark::Bookmark(row),
                        ) => view.jump_to(Some(row)),
                        ScrollAction::Mark(ScrollMark::Find(row, painted)) => {
                            Command::SearchMark { view, row, painted }
                        }
                    });
                },
            )
        {
            if kind == MouseEventKind::Press {
                tab.gesture += 1;
            }
            if tab.hover.borrow_mut().take().is_some() {
                tab.surface.invalidator.invalidate();
            }
            if let Some(inspector) = &mut self.inspection {
                inspector.clear_pointer();
            }
            return;
        }
        if kind != MouseEventKind::Move {
            self.header.borrow_mut().take();
        }
        if kind == MouseEventKind::Press {
            // Move native focus off the editor too. Otherwise clicking back
            // into the same TextBox may not send another GettingFocus event.
            self.keyboard.focus_canvas();
        }
        if kind == MouseEventKind::Press
            && let Some(active) = self.tabs.active_id()
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get_mut(active)
            && tab.files.filter_editing()
        {
            tab.files.end_filter_edit();
            self.connection_ui(active);
        }
        if keyboard_navigation {
            return;
        }
        if self.tabs.active_id() != Some(id)
            && (kind == MouseEventKind::Press
                || movement.is_some_and(|point| self.can_follow_pointer(id, point)))
        {
            self.header.borrow_mut().take();
            self.focus_pane(id, context);
        }
        self.keyboard.hover_pane(id);
        let active = self.tabs.active_id() == Some(id);
        let preferences = self.appearance.read().unwrap().interaction.clone();
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let metrics = tab.surface.metrics.get();
        let frame = tab.session.frames.load();
        if tab.reconcile_selection(&frame) && active {
            self.keyboard.set_selection(false);
        }
        let hit = metrics.hit(pointer.x, pointer.y);
        let (x, y) = (hit.col, hit.row);
        let point = hit.point(&frame);
        let target =
            pointer_links::target(tab, &frame, &hit, point, preferences.detect_urls, modifiers);
        if let Some(inspector) = &mut self.inspection {
            if inspector.pane == tab.session.pane_id {
                inspector.observe_pointer((pointer.x, pointer.y), &hit, &frame, target.url());
            } else {
                inspector.clear_pointer();
            }
        }
        let origin = target
            .url()
            .filter(|_| {
                !pointer.is_left_button_pressed
                    && !pointer.is_middle_button_pressed
                    && !pointer.is_right_button_pressed
            })
            .and_then(|link| pointer_links::web_origin(&link.uri));
        let (link, spans) = target.into_parts(tab, &frame, modifiers);
        let hover = spans.map(|spans| {
            pointer_links::Hover::new(spans, origin, &frame, &hit, preferences.detect_urls)
        });
        let previous = tab.hover.replace(hover);
        if previous.as_ref().map(|h| (&h.spans, h.origin()))
            != tab.hover.borrow().as_ref().map(|h| (&h.spans, h.origin()))
        {
            tab.surface.invalidator.invalidate();
        }
        let button = if pointer.is_left_button_pressed {
            MouseButton::Left
        } else if pointer.is_right_button_pressed {
            MouseButton::Right
        } else if pointer.is_middle_button_pressed {
            MouseButton::Middle
        } else {
            MouseButton::None
        };
        if kind == MouseEventKind::Press {
            tab.gesture += 1;
        }
        let local_drag = tab.selection.borrow().as_ref().is_some_and(|s| s.dragging)
            || tab.clicked_link.is_some();
        if frame.mouse_grabbed
            && !tab.read_only.get()
            && !local_drag
            && !modifiers.contains(KeyModifiers::SHIFT)
            && !(modifiers.contains(KeyModifiers::CTRL) && link.is_some())
        {
            if let Some(event) = tab.remote_mouse.event(MouseEvent {
                kind,
                x,
                y: y as i64,
                x_pixel_offset: crate::input::cell_pixel_offset(
                    pointer.x as f32 - PADDING,
                    metrics.cell_width,
                    metrics.scale,
                ),
                y_pixel_offset: crate::input::cell_pixel_offset(
                    pointer.y as f32 - PADDING,
                    metrics.cell_height,
                    metrics.scale,
                ),
                button,
                modifiers,
            }) {
                let _ = tab.session.input.send(Command::Mouse(event));
                if kind == MouseEventKind::Release {
                    tab.finish_mouse_leave();
                }
            }
            return;
        }
        let mut should_copy = false;
        let mut should_paste = false;
        let mut open = None;
        match kind {
            MouseEventKind::Press if button == MouseButton::Middle => {
                if !local_drag && modifiers.is_empty() {
                    tab.clicked_link =
                        pointer_links::Click::command(tab.session.pane_id, &frame, &hit)
                            .map(Box::new);
                }
            }
            MouseEventKind::Press if button == MouseButton::Right => {
                if !preferences.copy_on_select
                    && tab.selection.borrow().as_ref().is_some_and(|s| s.active)
                {
                    should_copy = true;
                } else {
                    should_paste = true;
                }
            }
            MouseEventKind::Press if button == MouseButton::Left => {
                if modifiers.contains(KeyModifiers::CTRL)
                    && let Some(link) = link
                {
                    tab.clicked_link = Some(Box::new(link));
                } else {
                    let clicks = tab
                        .last_click
                        .filter(|(time, p, _)| {
                            time.elapsed() < Duration::from_millis(500) && *p == point
                        })
                        .map_or(1, |(_, _, count)| count % 3 + 1);
                    tab.last_click = Some((Instant::now(), point, clicks));
                    let mut selection = if modifiers.contains(KeyModifiers::SHIFT) {
                        tab.selection.borrow().clone().unwrap_or_else(|| {
                            Selection::new(
                                point,
                                modifiers.contains(KeyModifiers::ALT),
                                frame.alternate,
                            )
                        })
                    } else {
                        Selection::new(
                            point,
                            modifiers.contains(KeyModifiers::ALT),
                            frame.alternate,
                        )
                    };
                    selection.begin_drag(&frame, point, clicks, &preferences.word_delimiters);
                    selection.observe(&frame);
                    *tab.selection.borrow_mut() = Some(selection);
                    tab.surface.invalidator.invalidate();
                }
            }
            MouseEventKind::Move if pointer.is_left_button_pressed => {
                if let Some(selection) = tab.selection.borrow_mut().as_mut().filter(|s| s.dragging)
                {
                    selection.drag_to(&frame, point);
                    selection.observe(&frame);
                }
                tab.scroll_direction = if pointer.y < PADDING as f64 {
                    2
                } else if pointer.y > (PADDING + metrics.rows as f32 * metrics.cell_height) as f64 {
                    -2
                } else {
                    0
                };
                if tab.scroll_direction != 0 && !tab.scroll_tick {
                    tab.scroll_tick = true;
                    context.spawn_background(move |_| {
                        std::thread::sleep(Duration::from_millis(40));
                        Message::DragScroll(id)
                    });
                }
                tab.surface.invalidator.invalidate();
            }
            MouseEventKind::Release => {
                tab.scroll_direction = 0;
                let pressed = tab.clicked_link.take().map(|click| *click);
                let released = if matches!(pressed, Some(pointer_links::Click::Command { .. })) {
                    pointer_links::Click::command(tab.session.pane_id, &frame, &hit)
                } else {
                    link
                };
                open = pressed.filter(|press| released.as_ref() == Some(press));
                if let Some(selection) = tab.selection.borrow_mut().as_mut().filter(|s| s.dragging)
                {
                    selection.finish_drag();
                    selection.observe(&frame);
                    should_copy = preferences.copy_on_select && selection.active;
                }
                tab.surface.invalidator.invalidate();
            }
            _ => {}
        }
        let selected = tab.selection.borrow().as_ref().is_some_and(|s| s.active);
        if self.tabs.active_id() == Some(id) {
            self.keyboard.set_selection(selected);
        }
        if should_copy {
            self.copy_plain_selection();
            if kind == MouseEventKind::Press
                && button == MouseButton::Right
                && !preferences.copy_on_select
            {
                self.clear_selection();
            }
        }
        if should_paste {
            self.paste(false, context);
        }
        if let Some(click) = open {
            click.open(self, context);
        }
    }

    fn open_terminal_link(uri: &str) {
        if safe_terminal_url(uri) {
            Self::open_link(uri);
        }
    }

    fn open_link(uri: &str) {
        if safe_url(uri) {
            use windows::{
                Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
                core::PCWSTR,
            };
            let uri: Vec<_> = uri.encode_utf16().chain(Some(0)).collect();
            let result = unsafe {
                ShellExecuteW(
                    None,
                    windows::core::w!("open"),
                    PCWSTR(uri.as_ptr()),
                    None,
                    None,
                    SW_SHOWNORMAL,
                )
            };
            if result.0 as isize <= 32 {
                log::warn!("Could not open URL");
            }
        }
    }
    fn save_preferences(&mut self, appearance: Appearance) {
        let previous = self.appearance.read().unwrap().clone();
        let cursor_changed = previous.default_cursor_style != appearance.default_cursor_style;
        self.keyboard
            .set_preferences(appearance.interaction.clone());
        for entry in self.tabs.entries() {
            if let Page::Terminal(tab) = &entry.value.page {
                tab.session
                    .remote_clipboard
                    .set_policy(appearance.interaction.remote_clipboard_policy());
                if previous.interaction.detect_urls != appearance.interaction.detect_urls
                    && tab.hover.borrow_mut().take().is_some()
                {
                    tab.surface.invalidator.invalidate();
                }
                if cursor_changed {
                    let _ = tab.session.input.send(Command::SetDefaultCursorShape(
                        appearance.default_cursor_style.shape(),
                    ));
                }
            }
        }
        *self.appearance.write().unwrap() = appearance.clone();
        self.refresh_remote_clipboard_focus();
        self.persist_preferences(&previous, &appearance);
    }
    fn persist_preferences(&mut self, previous: &Appearance, updated: &Appearance) {
        self.appearance_error = Appearance::path()
            .and_then(|path| previous.save_changes(&path, updated))
            .err()
            .map(|e| format!("Settings could not be saved: {e:#}"));
    }
    fn remeasure_terminal_font(&mut self, appearance: &Appearance) -> bool {
        let panes = self
            .tabs
            .entries()
            .iter()
            .filter_map(|entry| match &entry.value.page {
                Page::Terminal(tab) => Some(tab),
                _ => None,
            });
        let pane_size = |tab: &LiveTab| appearance.terminal_font_size_for(tab.font_size_override());
        let sizes =
            std::iter::once(appearance.terminal_font_size()).chain(panes.clone().map(pane_size));
        let mut renderers = BTreeMap::new();
        for size in sizes {
            if let std::collections::btree_map::Entry::Vacant(entry) =
                renderers.entry(size.to_bits())
            {
                match Renderer::with_size(&appearance.font_family, appearance.ligatures, size) {
                    Ok(renderer) => {
                        entry.insert(renderer);
                    }
                    Err(error) => {
                        self.appearance_error = Some(format!("Unable to use font: {error}"));
                        return false;
                    }
                }
            }
        }
        for tab in panes {
            tab.remeasure_font(renderers.get_mut(&pane_size(tab).to_bits()).unwrap());
        }
        self.keyboard.set_selection(false);
        self.invalidator.invalidate();
        true
    }

    fn apply_appearance(&mut self, appearance: Appearance, context: &ComponentContext<Self>) {
        if self.remeasure_terminal_font(&appearance) {
            self.save_preferences(appearance);
            self.refresh_picker_font(context);
        }
    }

    fn update_windows_text_size(&mut self, factor: f64, context: &ComponentContext<Self>) {
        self.header.borrow_mut().take();
        let mut appearance = self.appearance.read().unwrap().clone();
        let previous_size = appearance.terminal_font_size();
        appearance.set_windows_text_scale(factor);
        let remeasure = previous_size != appearance.terminal_font_size();
        if !remeasure || self.remeasure_terminal_font(&appearance) {
            *self.appearance.write().unwrap() = appearance;
            if remeasure {
                self.refresh_picker_font(context);
            }
        }
    }

    fn settings_startup_profile(&self, context: &ViewContext<Self>) -> View {
        let mut profiles = Vec::new();
        let order: Arc<[String]> = self.catalog.profile_order.as_slice().into();
        let startup = self.catalog.startup_profile.as_deref();
        let startup_choices: Vec<_> = std::iter::once((None, LAB.to_owned()))
            .chain(order.iter().map(|name| {
                let backend = if self.catalog.profiles.contains_key(name) {
                    "SSH"
                } else {
                    "Local"
                };
                (Some(name.as_str()), format!("{name} · {backend}"))
            }))
            .collect();
        let startup_label = startup_choices
            .iter()
            .find(|(name, _)| *name == startup)
            .map_or(LAB, |(_, label)| label.as_str());
        let startup_items = startup_choices
            .iter()
            .enumerate()
            .map(|(index, (_, label))| {
                MenuItem::item(format!("startup-profile-{index}"), label.clone())
            })
            .collect::<Vec<_>>();
        let startup_heading = if self.catalog.startup_workspace.is_some() {
            "Fallback startup profile"
        } else {
            "Startup profile"
        };
        profiles.push(KeyedView::new(
            "heading",
            TextBlock::new().text(startup_heading),
        ));
        profiles.push(KeyedView::new(
            "startup-profile",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name(format!("{startup_heading}, {startup_label}"))
                .is_enabled(self.profile_error.is_none())
                .content(
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            TextBlock::new().text(startup_label),
                            FontIcon::new().glyph("\u{e70d}"),
                        )),
                )
                // A stable callback keeps the flyout mounted across Settings redraws.
                .menu(Menu::new(
                    startup_items,
                    context.callback(Message::StartupProfile),
                )),
        ));
        if self.catalog.startup_workspace.is_some() {
            profiles.push(KeyedView::new(
                "clear-workspace",
                Button::new()
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(self.profile_error.is_none())
                    .on_click(context.callback(|_| Message::ClearStartupWorkspace))
                    .content("Clear startup workspace"),
            ));
        }
        StackPanel::new().spacing(8.0).keyed_children(profiles)
    }

    fn settings_saved_profiles(&self, context: &ViewContext<Self>) -> View {
        let order: Arc<[String]> = self.catalog.profile_order.as_slice().into();
        let mut profiles = Vec::new();
        profiles.push(KeyedView::new(
            "profile-filter",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBox::new()
                        .automation_name("Filter profiles")
                        .placeholder_text("Filter by profile name or SSH address")
                        .text(&self.profile_filter)
                        .on_text_changed(context.callback(Message::FilterProfiles)),
                    command_palette::search_help_button(
                        "profile",
                        self.profile_search_help,
                        false,
                        context.callback(|_| Message::ToggleProfileSearchHelp),
                    ),
                )),
        ));
        if self.profile_search_help {
            profiles.push(KeyedView::new(
                "profile-filter-help",
                command_palette::search_help(
                    124.0,
                    command_palette::Search::Profiles(command_palette::ProfileDestination::Tab),
                ),
            ));
        }
        let query = command_palette::query::Query::profiles(&self.profile_filter);
        let counts = query.needs_profile_panes().then(|| {
            if self.picker.is_none() {
                self.watch_window_search(
                    tab_windows::SearchScope::Panes,
                    self.profile_filter_watch.get_or_init(|| Arc::new(())),
                );
            }
            self.profile_pane_counts()
        });
        let has_filter = !query.is_empty();
        let mut rows = Vec::with_capacity(order.len());
        for (index, name) in order.iter().enumerate() {
            let ssh = self.catalog.profiles.get(name);
            let endpoint = ssh.map(profile_query::display_address);
            let details = endpoint.as_deref().unwrap_or("Local");
            let mut state = command_palette::query::ProfileState::new(&self.catalog, name);
            state.open_panes = counts
                .as_ref()
                .and_then(|counts| counts.get(name))
                .copied()
                .unwrap_or_default();
            if has_filter && query.rank_profile(state, name, details).is_none() {
                continue;
            }
            let edit_name = name.clone();
            let edit = if ssh.is_some() {
                Button::new()
                    .automation_name(format!("Edit profile {name}"))
                    .on_click(context.callback(move |_| Message::EditProfile(edit_name.clone())))
            } else {
                Button::new()
                    .automation_name(format!("Edit local profile {name}"))
                    .on_click(context.callback(move |_| {
                        Message::LocalProfile(local_profile::Action::Open(Some(edit_name.clone())))
                    }))
            };
            let movement = |direction, glyph, delta, enabled| {
                let order = order.clone();
                let name = name.clone();
                title_tools::button(&format!("Move {name} {direction}"))
                    .is_enabled(enabled)
                    .on_click(context.callback(move |_| {
                        Message::MoveProfile(name.clone(), delta, order.clone())
                    }))
                    .content(TextBlock::new().font_size(16.0).text(glyph).tooltip_with(
                        title_tools::below(format!("Move {direction} in profile order")),
                    ))
            };
            let pinned = self.catalog.pinned_profiles.contains(name);
            let (pin_action, pin_glyph) = profile_pin_action(name, pinned);
            let pin_name = name.clone();
            let pin = title_tools::button(&pin_action)
                .is_enabled(self.profile_error.is_none())
                .on_click(
                    context.callback(move |_| Message::SetProfilePin(pin_name.clone(), !pinned)),
                )
                .content(FontIcon::new().glyph(pin_glyph))
                .tooltip_with(title_tools::below(pin_action));
            let mut label = format!("{name} · {details}");
            if state.open_panes > 0 {
                label.push_str(&format!(" · {} open", state.open_panes));
            }
            for tag in query.profile_labels(state) {
                label.push_str(" · ");
                label.push_str(&tag);
            }
            rows.push(KeyedView::new(
                name.clone(),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBlock::new()
                            .text(&label)
                            .vertical_alignment(VerticalAlignment::Center)
                            .text_trimming(TextTrimming::CharacterEllipsis)
                            .tooltip_with(title_tools::below(label)),
                        StackPanel::new()
                            .grid_column(1)
                            .orientation(Orientation::Horizontal)
                            .spacing(2.0)
                            .children((
                                edit.content("Edit…"),
                                pin,
                                movement("up", "↑", -1, index > 0),
                                movement("down", "↓", 1, index + 1 < order.len()),
                            )),
                    )),
            ));
        }
        if rows.is_empty() {
            profiles.push(KeyedView::new(
                "no-profiles",
                TextBlock::new().text(if has_filter {
                    "No profiles match this filter."
                } else {
                    "No saved profiles yet."
                }),
            ));
        } else {
            if has_filter {
                profiles.push(KeyedView::new(
                    "profile-count",
                    TextBlock::new().text(format!(
                        "Showing {} of {} profiles",
                        rows.len(),
                        order.len()
                    )),
                ));
            }
            profiles.push(KeyedView::new(
                "profile-rows",
                StackPanel::new().spacing(8.0).keyed_children(rows),
            ));
        }
        StackPanel::new().spacing(8.0).keyed_children(profiles)
    }

    fn publish_panes(&self) {
        self.publish_pane_search_entries();
        let titles = tab_title::followed_headers(
            &self.tabs,
            self.appearance
                .read()
                .unwrap()
                .interaction
                .application_tab_titles,
            |tab| tab.pane_name().is_some(),
        );
        self.registry
            .replace(self.tabs.entries().iter().filter_map(|entry| {
                let Page::Terminal(tab) = &entry.value.page else {
                    return None;
                };
                tab.session.frames.watch_header(
                    &self.inbox,
                    tab.session.pane_id,
                    w11term::terminal::HeaderWatch {
                        title: titles.contains(&entry.id),
                        directory: matches!(tab.source, Source::Ssh(_) | Source::Local(_))
                            && self.tabs.group_focus(entry.group_id()) == Some(entry.id),
                    },
                );
                tab.session.events.connect_inbox(
                    tab.session.pane_id,
                    &entry.value.label,
                    &self.inbox,
                );
                Some(Pane {
                    id: tab.session.pane_id,
                    tab_id: self.tabs.group_id(entry.id)?,
                    pane_name: tab.pane_name.as_ref().map(|name| name.as_str().to_owned()),
                    tab_title: self
                        .tabs
                        .title_for(entry.id)
                        .map(|title| title.as_str().to_owned()),
                    visible: self.tabs.visible(entry.id),
                    read_only: tab.read_only.get(),
                    label: entry.value.label.clone(),
                    active: self.tabs.active_id() == Some(entry.id),
                    input: tab.session.input.clone(),
                    capture: tab
                        .font_size_override()
                        .map(|size| pane_text_size::capture(self.appearance.clone(), Some(size))),
                })
            }));
    }
    fn tab_for_pane(&self, pane: u64) -> Option<TabId> {
        self.tabs
            .entries()
            .iter()
            .find(|tab| tab.value.pane_id() == Some(pane))
            .map(|tab| tab.id)
    }

    fn request_pane_restart(
        &mut self,
        exit: ExitedPane,
        permits: Option<Arc<tokio::sync::Semaphore>>,
    ) {
        if let Err(error) = self.restart_exited_pane(exit, permits) {
            self.window_error = Some(format!("Could not restart pane {}: {error:#}", exit.pane));
        }
        self.refresh_open_commands();
    }

    fn restart_exited_pane(
        &mut self,
        exit: ExitedPane,
        login_permits: Option<Arc<tokio::sync::Semaphore>>,
    ) -> anyhow::Result<bool> {
        let Some(id) = self.tab_for_pane(exit.pane) else {
            return Ok(false);
        };
        let Some(Page::Terminal(live)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return Ok(false);
        };
        if live.session.events.restart_token() != Some(exit.token) {
            return Ok(false);
        }
        if let Some(permits) = login_permits {
            live.session.restart_group_ssh(exit.token, permits)?;
        } else {
            live.session.restart_exited(exit.token)?;
        }
        self.clipboard.connection_changed(exit.pane, 0, true);
        live.reset_transport_input(&self.keyboard);
        Ok(true)
    }
    fn sync_selection(&mut self, context: &ComponentContext<Self>) {
        self.profile_filter_watch.take();
        if let Some(switcher) = &mut self.switcher
            && !switcher.reconcile(&self.tabs)
        {
            self.finish_switcher(false, context);
        }
        self.publish_pane_search_entries();
        self.watch_automatic_forwards(context);
        // Native collection resets can select the first item during mounting.
        // Render the pending callbacks even if this message normally reuses the header.
        self.header.borrow_mut().take();
        self.selection_pending = true;
        self.selection_epoch += 1;
    }

    fn change_pointer_pane(&mut self, next: Option<TabId>) {
        if self.pointer_over == next {
            return;
        }
        if let Some(old) = std::mem::replace(&mut self.pointer_over, next)
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get_mut(old)
        {
            tab.mouse_left(crate::input::modifiers());
        }
        if let Some(next) = next
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get_mut(next)
        {
            tab.remote_mouse.pending_leave = None;
        }
    }

    fn active_terminal_group(&self) -> Option<TabId> {
        match &self.tabs.active()?.page {
            Page::Terminal(_) => self.tabs.active_group_id(),
            _ => None,
        }
    }

    fn active_tab_is_pinned(&self) -> bool {
        self.tabs
            .active_group_id()
            .is_some_and(|group| self.tabs.group_is_pinned(group))
    }

    fn can_close_active_pane(&self) -> bool {
        self.active_terminal_group().is_some()
            && (!self.active_tab_is_pinned()
                || matches!(
                    self.tabs.active_layout(),
                    Some(w11term::pane_layout::Layout::Split { .. })
                ))
    }

    fn cancel_frame_tasks(&mut self) {
        self.watch_epoch += 1;
        self.rotation_hover = None;
        self.dividers.borrow_mut().invalidate();
        for (_, task) in std::mem::take(&mut self.frame_tasks) {
            task.cancel();
        }
    }

    fn watch_frames(&mut self, context: &ComponentContext<Self>) {
        for entry in self.tabs.entries() {
            let id = entry.id;
            if !self.tabs.visible(id) || self.frame_tasks.contains_key(&id) {
                continue;
            }
            let Page::Terminal(tab) = &entry.value.page else {
                continue;
            };
            let frames = tab.session.frames.clone();
            let generation = tab.observed_frame;
            tab.find.highlights.schedule(id, tab, context);
            let inspected = self
                .inspection
                .as_ref()
                .filter(|inspector| inspector.pane == tab.session.pane_id)
                .map(|inspector| inspector.current.clone());
            let epoch = self.watch_epoch;
            self.frame_tasks.insert(
                id,
                context.spawn_background_with_rejection(
                    move |cancel| {
                        frames.wait_for_view(generation, inspected, || cancel.is_cancelled());
                        Message::FrameReady(id, epoch)
                    },
                    Message::WatchRejected,
                ),
            );
        }
    }

    fn refresh_notification_visibility(&self) {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, IsIconic, IsWindowVisible,
        };
        let (foreground, shown) = self.keyboard.hwnd().map_or((false, false), |hwnd| unsafe {
            (
                GetForegroundWindow() == hwnd,
                IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool(),
            )
        });
        for entry in self.tabs.entries() {
            if let Page::Terminal(tab) = &entry.value.page {
                let visible = shown && self.tabs.visible(entry.id);
                let focused = visible && foreground && self.tabs.active_id() == Some(entry.id);
                tab.session
                    .events
                    .set_notification_visibility(focused, visible);
            }
        }
    }

    fn refresh_remote_clipboard_focus(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

        let active = self.keyboard.hwnd().and_then(|hwnd| {
            let Page::Terminal(tab) = &self.tabs.active()?.page else {
                return None;
            };
            (unsafe { GetForegroundWindow() } == hwnd)
                .then(|| (tab.session.remote_clipboard.clone(), hwnd.0 as usize))
        });
        if let Some(previous) = self.focused_osc52.take()
            && active
                .as_ref()
                .is_none_or(|(access, _)| !Arc::ptr_eq(&previous, access))
        {
            previous.set_focused_window(None);
        }
        if let Some((access, window)) = active {
            access.set_focused_window(Some(window));
            self.focused_osc52 = Some(access);
        }
    }

    // Files may remain open beneath a temporary tool. Layout, focus and the
    // title bar must all describe the same topmost drawer.
    fn active_drawer(&self) -> Option<ActiveDrawer> {
        if self.packet_capture.open {
            Some(ActiveDrawer::PacketCapture)
        } else if self.flame_graph.open {
            Some(ActiveDrawer::FlameGraph)
        } else if self.triage.open {
            Some(ActiveDrawer::Triage)
        } else if self.diagnostics_open {
            Some(ActiveDrawer::Diagnostics)
        } else if self.command_reference.open {
            Some(ActiveDrawer::CommandReference)
        } else if self.health.open && !self.process_review_covers_health() {
            Some(ActiveDrawer::Health)
        } else if matches!(self.tabs.active().map(|tab| &tab.page),
            Some(Page::Terminal(tab)) if tab.files.open && matches!(tab.source, Source::Ssh(_)))
        {
            Some(ActiveDrawer::Files)
        } else {
            None
        }
    }

    fn sync_window_drawer(&self, drawer: Option<ActiveDrawer>) {
        self.windows
            .borrow_mut()
            .set_drawer_visible(drawer.is_some(), &self.initial_grid);
        if drawer.is_some() {
            crate::input::clear_grid();
        }
    }

    fn sync_active_window_profile(&mut self, group_changed: bool) {
        let profile = self
            .tabs
            .active()
            .and_then(AppTab::profile_name)
            .filter(|name| {
                matches!(
                    self.tabs.active_layout(),
                    Some(w11term::pane_layout::Layout::Leaf(_))
                ) && (self.catalog.profiles.contains_key(*name)
                    || self.catalog.local.contains_key(*name))
            })
            .map(str::to_owned);
        let profile_changed = profile != self.window_profile;
        if profile_changed {
            if let Some(previous) = self.window_profile.take()
                && let Err(error) = self.windows.borrow_mut().remember(&previous)
            {
                log::warn!("Saving window placement during tab switch: {error:#}");
            }
            self.window_profile = profile;
        }
        // Save the outgoing grid first. Restoration needs the incoming
        // drawer state before the next view or canvas measurement.
        self.sync_window_drawer(self.active_drawer());
        if profile_changed
            && group_changed
            && self
                .appearance
                .read()
                .unwrap()
                .interaction
                .restore_window_on_tab_switch
        {
            self.restore_window();
        }
        let windows = self.windows.clone();
        let profile = self.window_profile.clone();
        self.keyboard.on_close(move || {
            if let Some(name) = &profile {
                let _ = windows.borrow_mut().remember(name);
            }
        });
    }

    fn refresh_wheel_panes(&self) {
        self.keyboard
            .set_wheel_panes(self.tabs.entries().iter().filter_map(|entry| {
                let Page::Terminal(tab) = &entry.value.page else {
                    return None;
                };
                (self.tabs.visible(entry.id) && !tab.browsing_sessions()).then(|| {
                    (
                        entry.id,
                        tab.session.input.clone(),
                        tab.session.frames.clone(),
                    )
                })
            }));
    }

    fn activate(&mut self, context: &ComponentContext<Self>) {
        // An explicit focus change wins until the pointer moves again.
        self.mouse_motion = pane_view::MouseMotion::at_cursor();
        if let Some(active) = self.tabs.active_id()
            && let Some(AppTab {
                page: Page::OpenRouter(page),
                ..
            }) = self.tabs.get_mut(active)
        {
            page.acknowledge_analysis_activity();
        }
        self.update_host_group_timer(context);
        self.watch_automatic_forwards(context);
        if self.pointer_over.is_some_and(|id| !self.tabs.visible(id)) {
            self.change_pointer_pane(None);
        }
        self.pane_drop.cancel();
        self.cancel_directory_copy();
        self.refresh_remote_clipboard_focus();
        self.refresh_notification_visibility();
        self.tabs.record_pane_focus(AppTab::visited_terminal);
        self.clipboard.input_origin.set(self.paste_origin());
        self.discard_inactive_paste();
        self.bind_folder_shares();
        self.activate_folder_panel(context);
        self.watch_forward_panel(context);
        self.title_editor = None;
        self.disconnect_review = None;
        self.close_review = None;
        self.sync_file_dialogs();
        self.close_copy_mode();
        self.close_hints();
        self.sync_inspector();
        if self.picker.take().is_some() {
            self.keyboard.set_picker(None);
        }
        let single = matches!(
            self.tabs.active_layout(),
            Some(w11term::pane_layout::Layout::Leaf(_))
        );
        let group = self.tabs.active_id().and_then(|id| self.tabs.group_id(id));
        let previous_group = self.active_group.replace(group);
        let group_changed = previous_group != group;
        self.initial_grid.prepare_activation(
            self.tabs.active_id(),
            group_changed && previous_group.is_some(),
        );
        if group_changed
            && let Some(previous) = previous_group
            && let Some(tab) = self.tabs.get_mut(previous)
        {
            match &mut tab.page {
                Page::NewProfile(draft) => {
                    draft.reveal = None;
                    draft.folder_revoke.cancel_confirmation();
                    draft.vault_forget.cancel_confirmation();
                }
                Page::HostGroup(group) => group.deactivated(),
                Page::QuickConnect(draft) => draft.deactivate(),
                Page::Settings(Some(SettingsEditor::Keyboard(page))) => page.deactivate(),
                _ => {}
            }
        }
        self.sync_active_window_profile(group_changed);
        if let Some(group) = group {
            self.mru_groups.retain(|g| *g != group);
            self.mru_groups.insert(0, group);
        }
        self.cancel_frame_tasks();
        if !single
            || !matches!(
                self.tabs.active(),
                Some(AppTab {
                    page: Page::Terminal(_),
                    ..
                })
            )
        {
            crate::input::clear_grid();
            self.initial_grid.set(None);
        }
        for entry in self.tabs.entries() {
            if let Page::Terminal(tab) = &entry.value.page {
                if self.tabs.active_id() == Some(entry.id) {
                    self.metrics = tab.surface.metrics.clone();
                    self.invalidator = tab.surface.invalidator.clone();
                } else {
                    tab.surface.pause_cursor();
                }
                if self.tabs.visible(entry.id) {
                    tab.surface.invalidator.invalidate();
                } else {
                    tab.surface.window_hidden();
                }
            }
        }
        let target = match self.tabs.active() {
            Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) => Some((
                tab.session.input.clone(),
                tab.session.frames.clone(),
                tab.read_only.clone(),
            )),
            _ => None,
        };
        if target.is_none() {
            self.keyboard.set_modal(!self.can_open_window_dialog());
            self.keyboard.watch_drawer(None);
            self.keyboard
                .watch_search_field(if let Some(panel) = &self.saved_file_comparison {
                    panel.keyboard_field()
                } else {
                    self.triage
                        .keyboard_search()
                        .or_else(|| self.health.inventory_filter(self))
                });
        }
        let history = self.tabs.active_id().filter(|_| {
            matches!(
                self.tabs.active().map(|tab| &tab.page),
                Some(Page::CommandHistory(_))
            )
        });
        self.keyboard
            .set_editor_targets(self.active_profile_editor(), history);
        self.keyboard.set_target(target);
        self.sync_ime_surface();
        self.refresh_wheel_panes();
        if let Some(id) = self.tabs.active_id() {
            self.connection_ui(id);
            self.discovery_action(session_browser::Action::Focus(id, 0), context);
            if group_changed
                && let Some(Page::QuickConnect(draft)) =
                    self.tabs.get_mut(id).map(|tab| &mut tab.page)
            {
                draft.activate(id, context);
            }
            if let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get_mut(id)
            {
                tab.follow_shell_directory(&tab.session.frames.load(), context);
            }
        }
        self.keyboard.set_search(
            matches!(self.tabs.active(),Some(AppTab{page:Page::Terminal(tab),..}) if tab.find.open && tab.prompt_id.is_none()),
        );
        self.prepare_reviewed_result();
        self.sync_analysis_search();
        if let Some(id) = self.tabs.active_id()
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get_mut(id)
            && tab.find.open
        {
            if tab.find.pending {
                tab.find.apply(&tab.session);
            }
            tab.find.focused = false;
            let epoch = tab.find.epoch;
            context.spawn_background(move |_| {
                std::thread::sleep(Duration::from_millis(20));
                Message::FindFocus(id, epoch, 0)
            });
        }
        self.keyboard
            .set_preferences(self.appearance.read().unwrap().interaction.clone());
        self.keyboard.set_selection(self.active_selection());
        self.invalidator.invalidate();
        self.watch_frames(context);
        self.publish_panes();
    }

    fn restore_window(&self) {
        // A startup placement can arrive after a control resize has already settled.
        if self.incoming.is_some()
            || !self.native_bound
            || self.initial_grid.get().is_some()
            || self.initial_grid.pane().is_some()
        {
            return;
        }
        if let Some(name) = &self.window_profile {
            let mut windows = self.windows.borrow_mut();
            if windows.fixed_layout() {
                return;
            }
            if matches!(windows.restore(name), Ok(true))
                && matches!(self.tabs.active().map(|tab| &tab.page), Some(Page::Terminal(tab))
                    if tab.pane_font_size.get().is_none())
                && let Some(grid) = windows.restore_grid(name)
            {
                self.initial_grid.set(Some(grid));
            }
        }
    }

    fn schedule_grid_fallback(epoch: u64, context: &ComponentContext<Self>) {
        context.spawn_background_with_rejection(
            move |_| {
                std::thread::sleep(Duration::from_millis(750));
                Message::GridFallback(epoch)
            },
            Message::GridFallback(epoch),
        );
    }

    fn close_pane_entry(&mut self, id: TabId, context: &ComponentContext<Self>) {
        if !matches!(
            self.tabs.layout_for(id),
            Some(w11term::pane_layout::Layout::Split { .. })
        ) {
            self.close_tab_with_history(id, context);
            return;
        }
        let selected = self.tabs.active_id() == Some(id);
        let in_active_tab = self.tabs.group_id(id) == self.tabs.active_group_id();
        self.remember_closed_pane(id);
        self.remember_closed_sftp_transfers(id);
        if selected {
            self.keyboard.set_target(None);
        }
        if self.pointer_over == Some(id) {
            self.change_pointer_pane(None);
        }
        self.tabs.remove(id);
        self.sync_selection(context);
        if selected {
            self.activate(context);
        } else if in_active_tab {
            self.refresh_split_layout(context);
        } else {
            self.publish_panes();
            self.refresh_open_commands();
        }
    }

    /// Refresh the selected split's layout while leaving its keyboard target and search in place.
    fn refresh_split_layout(&mut self, context: &ComponentContext<Self>) {
        self.pane_drop.cancel();
        self.cancel_frame_tasks();
        self.sync_active_window_profile(false);
        self.refresh_wheel_panes();
        self.refresh_notification_visibility();
        let panes = self
            .tabs
            .active_layout()
            .expect("the selected tab still has panes")
            .leaves();
        self.panes_rearranged(panes);
        self.watch_frames(context);
        self.refresh_open_commands();
    }

    fn control_close_pane(
        &mut self,
        pane: u64,
        context: &ComponentContext<Self>,
    ) -> anyhow::Result<serde_json::Value> {
        let id = self
            .tab_for_pane(pane)
            .with_context(|| format!("unknown terminal pane {pane}"))?;
        let tab_closed = matches!(
            self.tabs.layout_for(id),
            Some(w11term::pane_layout::Layout::Leaf(_))
        );
        if tab_closed {
            let group = self.tabs.group_id(id).context("the pane has no tab")?;
            anyhow::ensure!(
                !self.tabs.group_is_pinned(group),
                "the pane's tab is pinned"
            );
            anyhow::ensure!(
                self.tabs.entries().len() > 1,
                "Use the window controls to close its last tab"
            );
        }
        if let Some(tab) = self.tabs.get(id) {
            let mut risks = tab.at_risk_drafts();
            match (risks.next(), risks.next()) {
                (Some(_), Some(_)) => anyhow::bail!(
                    "This pane has an unsaved SFTP draft and an unsaved command draft. Use Find unsaved drafts before closing."
                ),
                (Some(close_review::Draft::Command(_)), _) => anyhow::bail!(
                    "This pane has an unsaved command draft. Resume it in Compose command and insert or clear it before closing."
                ),
                (Some(_), _) => anyhow::bail!(
                    "This pane has an unsaved SFTP draft. Resume it in Files and save or discard it before closing."
                ),
                _ => {}
            }
        }
        self.close_pane_entry(id, context);
        Ok(serde_json::json!({"pane":pane,"tab_closed":tab_closed}))
    }

    fn close_tab(&mut self, id: TabId, context: &ComponentContext<Self>) {
        self.close_tabs(std::iter::once(id), context);
    }

    fn close_tabs(
        &mut self,
        entries: impl IntoIterator<Item = TabId>,
        context: &ComponentContext<Self>,
    ) {
        let closing: Vec<_> = entries
            .into_iter()
            .filter_map(|id| Some((id, self.tabs.group_id(id)?)))
            .collect();
        if closing.is_empty() {
            return;
        }
        let active_closed = closing
            .iter()
            .any(|&(_, group)| self.active_group.get() == Some(group));
        if active_closed {
            self.keyboard.set_target(None);
            self.cancel_frame_tasks();
        }
        // remove_group drops its sessions synchronously. Start every selected
        // worker's cleanup first, including hidden splits in zoomed tabs.
        for &(id, _) in &closing {
            if let Some(layout) = self.tabs.layout_for(id) {
                for pane in layout.leaves() {
                    self.remember_closed_sftp_transfers(pane);
                    if let Some(tab) = self.tabs.get(pane) {
                        tab.request_shutdown();
                    }
                }
            }
        }
        for (id, group) in closing {
            self.tabs.remove_group(id);
            self.mru_groups.retain(|g| *g != group);
        }
        self.publish_panes();
        if self.tabs.entries().is_empty() {
            let _ = context.window().request_close();
        } else {
            self.sync_selection(context);
            if active_closed {
                self.activate(context);
            } else {
                self.refresh_open_commands();
            }
        }
    }

    fn open(
        &mut self,
        label: String,
        source: Source,
        profile: Option<String>,
        context: &ComponentContext<Self>,
    ) {
        let tab = self.make_live_tab(label, source, profile);
        self.insert_tab(tab, context);
    }

    fn make_live_tab(&self, label: String, source: Source, profile: Option<String>) -> AppTab {
        live_tab(
            label,
            source,
            self.appearance.read().unwrap().pane_preferences(),
        )
        .with_profile(profile)
    }

    fn insert_tab(&mut self, tab: AppTab, context: &ComponentContext<Self>) {
        self.tabs.insert(tab);
        self.sync_selection(context);
        self.activate(context);
    }

    fn focus_pane(&mut self, id: TabId, context: &ComponentContext<Self>) {
        if self.tabs.visible(id) && self.tabs.active_id() != Some(id) && self.tabs.select(id) {
            self.activate(context);
        }
    }

    fn control_select_pane_view(
        &mut self,
        pane: u64,
        zoom: Option<bool>,
        context: &ComponentContext<Self>,
    ) -> anyhow::Result<serde_json::Value> {
        let entry = self
            .tab_for_pane(pane)
            .with_context(|| format!("unknown pane {pane}"))?;
        let tab_id = self.tabs.group_id(entry).context("the pane has no tab")?;
        let select = zoom != Some(false) && self.tabs.active_id() != Some(entry);
        anyhow::ensure!(
            !select || (self.incoming.is_none() && !self.existing_destination_blocked()),
            "This window is busy. Try again after its current action finishes."
        );
        let zoom_changed = zoom
            .map(|zoomed| {
                self.tabs
                    .set_zoom(entry, zoomed)
                    .context("Only split tabs can be zoomed")
            })
            .transpose()?
            .unwrap_or(false);

        if select {
            self.tabs.select(entry);
            self.sync_selection(context);
            self.activate(context);
        } else if zoom_changed && self.tabs.active_group_id() == Some(tab_id) {
            if zoom == Some(true) {
                self.activate(context);
            } else {
                self.refresh_split_layout(context);
            }
        }

        Ok(serde_json::json!({
            "pane": pane,
            "window_id": self.registry.window_id(),
            "tab_id": tab_id,
            "active": self.tabs.active_id() == Some(entry),
            "zoomed": self.tabs.group_zoomed(tab_id),
        }))
    }

    fn control_tab_layout(&self, pane: u64) -> anyhow::Result<serde_json::Value> {
        use serde_json::json;
        use w11term::pane_layout::Layout;

        let entry = self
            .tab_for_pane(pane)
            .with_context(|| format!("unknown pane {pane}"))?;
        let tab_id = self.tabs.group_id(entry).context("the pane has no tab")?;
        let layout = self
            .tabs
            .group_layout(tab_id)
            .context("the tab is closed")?;
        let pane_id = |entry| {
            self.tabs
                .get(entry)
                .and_then(AppTab::pane_id)
                .context("the tab layout refers to a missing terminal pane")
        };
        let focused = self
            .tabs
            .group_focus(tab_id)
            .context("the tab has no selection")?;

        // Flat child indices keep the wire format usable regardless of split depth.
        let mut pending = vec![layout];
        let mut nodes = Vec::new();
        while let Some(&node) = pending.get(nodes.len()) {
            nodes.push(match node {
                Layout::Leaf(entry) => json!({ "kind": "pane", "pane": pane_id(*entry)? }),
                Layout::Split {
                    axis,
                    ratio,
                    first,
                    second,
                } => {
                    let first_index = pending.len();
                    pending.extend([first.as_ref(), second.as_ref()]);
                    json!({ "kind": "split", "axis": axis, "ratio": ratio,
                        "first": first_index, "second": first_index + 1 })
                }
            });
        }
        let selected = self.tabs.active_group_id() == Some(tab_id);
        let current = if selected && self.incoming.is_none() && self.outgoing.is_none() {
            self.tabs.pane_balance()
        } else {
            None
        };
        let can_restore = |direction| {
            current
                .as_ref()
                .is_some_and(|tree| self.available_restore(tree, direction).is_some())
        };
        Ok(json!({
            "window_id": self.registry.window_id(),
            "tab_id": tab_id,
            "focused_pane": pane_id(focused)?,
            "selected": selected,
            "layout_revision": self.tabs.layout_revision(tab_id),
            "can_undo": can_restore(LayoutDirection::Undo),
            "can_redo": can_restore(LayoutDirection::Redo),
            "zoomed": self.tabs.group_zoomed(tab_id),
            "layout": nodes,
        }))
    }

    fn split_pane(
        &mut self,
        axis: Axis,
        profile: Option<String>,
        context: &ComponentContext<Self>,
    ) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(AppTab {
            label,
            page: Page::Terminal(tab),
        }) = self.tabs.get(id)
        else {
            return;
        };
        let connection = if profile.is_none() {
            tab.session.ssh_connection()
        } else {
            None
        };
        let explicit_profile = profile.is_some();
        let profile_name = profile.or_else(|| tab.profile_name.clone());
        let (label, source) = match &profile_name {
            Some(name) => {
                let source = match self.catalog.source(name) {
                    Some(source) => source,
                    None if !explicit_profile => tab.source.clone(),
                    None => return,
                };
                (name.clone(), source)
            }
            None => (label.clone(), tab.source.clone()),
        };
        let leaf = live_tab_sized(
            label,
            source,
            TerminalSize::default(),
            self.appearance.read().unwrap().pane_preferences(),
            connection,
            None,
        )
        .with_profile(profile_name);
        let _ = self.insert_split(id, leaf, axis, context);
    }

    fn insert_split(
        &mut self,
        id: TabId,
        leaf: AppTab,
        axis: Axis,
        context: &ComponentContext<Self>,
    ) -> Option<TabId> {
        let child = self.tabs.split(id, leaf, axis)?;
        self.initial_grid.set(None);
        self.sync_selection(context);
        self.activate(context);
        Some(child)
    }

    fn insert_control_tab(
        &mut self,
        tab: AppTab,
        activate: bool,
        grid: Option<(usize, usize)>,
        context: &ComponentContext<Self>,
    ) -> (TabId, bool) {
        let previous = self.tabs.active_id();
        let id = self.tabs.insert(tab);
        if !activate && let Some(previous) = previous {
            self.tabs.select(previous);
        }
        self.sync_selection(context);
        let active = activate || previous.is_none();
        if active {
            if let Some(grid) = grid {
                self.initial_grid.set_for_pane(id, grid);
            }
            self.activate(context);
            // Activation saves the outgoing profile with its own last grid.
            if let Some(grid) = grid {
                self.windows.borrow_mut().observe_grid(Some(grid));
            }
        } else {
            self.publish_panes();
        }
        (id, active)
    }

    fn control_split_pane(
        &mut self,
        pane: u64,
        profile: String,
        directory: Option<String>,
        axis: Axis,
        activate: bool,
        context: &ComponentContext<Self>,
    ) -> anyhow::Result<serde_json::Value> {
        let target = self
            .tab_for_pane(pane)
            .with_context(|| format!("unknown terminal pane {pane}"))?;
        let source = self.store.catalog()?.launch_source(&profile, directory)?;
        let leaf = self.make_live_tab(profile.clone(), source, Some(profile));
        let new_pane = leaf.pane_id().expect("new terminal has a pane ID");
        let tab_id = self.insert_control_split(target, leaf, axis, activate, context)?;
        Ok(serde_json::json!({
            "source_pane": pane,
            "pane": new_pane,
            "tab_id": tab_id,
            "window_id": self.registry.window_id(),
            "axis": axis,
            "active": activate,
        }))
    }

    fn insert_control_split(
        &mut self,
        target: TabId,
        leaf: AppTab,
        axis: Axis,
        activate: bool,
        context: &ComponentContext<Self>,
    ) -> anyhow::Result<TabId> {
        let tab_id = self.tabs.group_id(target).context("the pane has no tab")?;
        if activate {
            self.insert_split(target, leaf, axis, context)
                .context("could not split the target pane")?;
        } else {
            let child = self
                .tabs
                .split_background(target, leaf, axis)
                .context("could not split the target pane")?;
            if self.tabs.visible(child) {
                self.initial_grid.set(None);
                self.refresh_split_layout(context);
            } else {
                self.publish_panes();
                self.refresh_open_commands();
            }
        }
        Ok(tab_id)
    }

    fn resize_split(&mut self, id: TabId, cols: usize, rows: usize) -> anyhow::Result<()> {
        use w11term::pane_layout::Layout;
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(id)
        else {
            anyhow::bail!("pane is closed");
        };
        let layout = self.tabs.active_layout().context("no visible layout")?;
        let (width, height, _) = tab
            .surface
            .area
            .get()
            .context("pane has not been drawn yet")?;
        let metrics = tab.surface.metrics.get();
        let mut edits = Vec::new();
        for (axis, current, requested, extent, cell, padding) in [
            (
                Axis::Columns,
                metrics.cols,
                cols,
                width,
                metrics.cell_width,
                2.0 * PADDING,
            ),
            (
                Axis::Rows,
                metrics.rows,
                rows,
                height,
                metrics.cell_height,
                2.0 * PADDING + STATUS_HEIGHT,
            ),
        ] {
            if current == requested {
                continue;
            }
            let (path, node, second_side) = layout.divider_for(id, axis).context(
                "requested grid cannot fit on this axis within the visible split layout",
            )?;
            let Layout::Split { first, second, .. } = node else {
                unreachable!()
            };
            let first_size = self
                .layout_size(first)
                .context("split is still being measured")?;
            let second_size = self
                .layout_size(second)
                .context("split is still being measured")?;
            let (a, b) = match axis {
                Axis::Columns => (first_size.0, second_size.0),
                Axis::Rows => (first_size.1, second_size.1),
            };
            // Aim inside the requested cell to absorb WinUI's physical-pixel rounding.
            let delta = f64::from(padding + (requested as f32 + 0.25) * cell - extent);
            let first_extent = if second_side { a - delta } else { a + delta };
            let available = a + b;
            anyhow::ensure!(
                first_extent >= f64::from(padding + cell)
                    && available - first_extent >= f64::from(padding + cell),
                "requested grid does not fit while keeping both panes visible"
            );
            edits.push((path, first_extent / available));
        }
        self.tabs.resize_dividers(&edits);
        Ok(())
    }

    fn refresh_profiles(&mut self) {
        match self.store.catalog() {
            Ok(catalog) => {
                if self.catalog != catalog || self.profile_error.is_some() {
                    self.catalog = catalog;
                    self.profile_error = None;
                    self.header.borrow_mut().take();
                    self.bind_folder_shares();
                }
            }
            Err(error) => {
                let error = format!("{error:#}");
                if self.profile_error.as_ref() != Some(&error) {
                    self.profile_error = Some(error);
                    self.header.borrow_mut().take();
                }
            }
        }
    }

    fn control_list_profiles(&self) -> anyhow::Result<serde_json::Value> {
        let catalog = self.store.catalog()?;
        let profiles: Vec<_> = catalog
            .profile_order
            .iter()
            .filter_map(|name| {
                let pinned = catalog.pinned_profiles.contains(name);
                if let Some(ssh) = catalog.profiles.get(name) {
                    Some(serde_json::json!({
                        "name": name,
                        "backend": "ssh",
                        "host": ssh.host,
                        "user": ssh.user,
                        "port": ssh.port,
                        "pinned": pinned,
                    }))
                } else {
                    let local = catalog.local.get(name)?;
                    Some(serde_json::json!({
                        "name": name,
                        "backend": "local",
                        "wsl_distribution": local.wsl_distribution(),
                        "pinned": pinned,
                    }))
                }
            })
            .collect();
        Ok(serde_json::json!({ "profiles": profiles, "startup_profile": catalog.startup_profile }))
    }

    fn control_open_profile_window(
        &self,
        name: String,
        window_name: Option<w11term::tabs::TabTitle>,
        directory: Option<String>,
        grid: Option<(usize, usize)>,
        reply: tab_windows::WindowReply,
        context: &ComponentContext<Self>,
    ) {
        let source = match self
            .store
            .catalog()
            .and_then(|catalog| catalog.launch_source(&name, directory))
        {
            Ok(source) => source,
            Err(error) => {
                let _ = reply.send(Err(format!("{error:#}")));
                return;
            }
        };
        self.open_control_child_window(
            tab_windows::ChildLaunch::Profile {
                name,
                source: Box::new(source),
                grid,
            },
            window_name,
            reply,
            context,
        );
    }

    fn open_profile_draft(&mut self, draft: ProfileDraft, context: &ComponentContext<Self>) {
        self.tabs.insert(AppTab {
            label: if draft.one_time_setup() {
                "SSH setup"
            } else {
                "New Profile"
            }
            .into(),
            page: Page::NewProfile(Box::new(draft)),
        });
        self.sync_selection(context);
        self.activate(context);
    }

    fn show_settings(&mut self, context: &ComponentContext<Self>) {
        let existing = self
            .tabs
            .entries()
            .iter()
            .find(|t| matches!(t.value.page, Page::Settings(_)))
            .map(|t| t.id);
        if let Some(id) = existing {
            self.tabs.select(id);
        } else {
            self.settings_filter.clear();
            self.explorer_settings = Default::default();
            self.settings_search_help = false;
            self.profile_search_help = false;
            self.tabs.insert(AppTab {
                label: "Settings".into(),
                page: Page::Settings(None),
            });
            self.sync_selection(context);
        }
        self.activate(context);
    }

    fn profile_editor(&self, name: &str) -> Option<(TabId, &ProfileDraft)> {
        self.tabs
            .entries()
            .iter()
            .find_map(|tab| match &tab.value.page {
                Page::NewProfile(draft)
                    if draft.origin.editing().is_some_and(|base| base.name == name) =>
                {
                    Some((tab.id, draft.as_ref()))
                }
                _ => None,
            })
    }

    fn insert_profile_editor(
        &mut self,
        base: ProfileSnapshot,
        context: &ComponentContext<Self>,
    ) -> TabId {
        let draft = ProfileDraft::from_options(base.name.clone(), &base.options);
        let id = self.tabs.insert(AppTab {
            label: format!("Edit {}", base.name),
            page: Page::NewProfile(Box::new(ProfileDraft {
                origin: DraftOrigin::Edit(base),
                ..draft
            })),
        });
        self.sync_selection(context);
        self.activate(context);
        id
    }

    fn edit_profile(&mut self, name: String, context: &ComponentContext<Self>) {
        if let Some((id, _)) = self.profile_editor(&name) {
            self.tabs.select(id);
            self.activate(context);
            return;
        }
        match self.store.inspect_catalog(&name) {
            Ok((catalog, base)) => {
                self.catalog = catalog;
                self.profile_error = None;
                self.insert_profile_editor(base, context);
            }
            Err(error) => {
                self.profile_error = Some(format!("{error:#}"));
                self.show_settings(context);
            }
        }
    }
    fn duplicate_profile(&mut self, id: TabId, context: &ComponentContext<Self>) {
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let Some(base) = draft.origin.editing() else {
            return;
        };
        let name = self.catalog.copy_name(&base.name);
        self.tabs
            .insert(AppTab::ssh_profile_copy(base.clone(), name, None));
        self.sync_selection(context);
        self.activate(context);
    }

    fn confirm_delete_profile(
        &mut self,
        id: TabId,
        accept: bool,
        context: &ComponentContext<Self>,
    ) {
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        if !std::mem::take(&mut draft.confirm_delete) || !accept {
            return;
        }
        let Some(base) = draft.origin.editing() else {
            return;
        };
        let catalog = match self.store.delete(base).and_then(|_| self.store.catalog()) {
            Ok(catalog) => catalog,
            Err(error) => {
                draft.error = Some(format!("{error:#}"));
                return;
            }
        };
        let name = base.name.clone();
        self.catalog = catalog;
        let linked: Vec<_> = self
            .tabs
            .entries()
            .iter()
            .filter(|tab| tab.value.ssh_profile_name() == Some(&name))
            .map(|tab| tab.id)
            .collect();
        for linked_id in linked {
            if let Some(AppTab {
                page: Page::Terminal(live),
                ..
            }) = self.tabs.get_mut(linked_id)
            {
                live.profile_name = None;
                if let Source::Ssh(options) = &mut live.source {
                    options.player = live.session.player.read().unwrap().clone();
                }
            }
        }
        if self.default_profile.as_ref() == Some(&name)
            && matches!(self.default_source, Source::Ssh(_))
        {
            self.default_profile = None;
            self.default_source = Source::Demo;
            self.default_label = LAB.into();
        }
        self.show_settings(context);
        self.close_tab(id, context);
    }

    fn save_profile(&mut self, id: TabId, context: &ComponentContext<Self>) {
        self.save_profile_action(id, true, context);
    }
    fn connect_once(&mut self, id: TabId, context: &ComponentContext<Self>) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        let Page::NewProfile(draft) = &mut tab.page else {
            return;
        };
        if !matches!(draft.origin, DraftOrigin::New) || draft.generating {
            return;
        }
        let prepared = draft.prepared_connection(self.store.path());
        match prepared {
            Ok(options) => {
                let source = Source::Ssh(options);
                *tab = live_tab(
                    source_label(&source),
                    source,
                    self.appearance.read().unwrap().pane_preferences(),
                );
                self.sync_selection(context);
                self.activate(context);
            }
            Err(error) => draft.report_problem(id, error, context),
        }
    }
    fn save_profile_action(&mut self, id: TabId, connect: bool, context: &ComponentContext<Self>) {
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let draft = draft.clone();
        let result = (|| -> anyhow::Result<ProfileSnapshot> {
            let name = draft.name.trim();
            if name.is_empty() {
                return Err(Field::Name.invalid("Enter a profile name"));
            }
            let options = draft.ssh_options()?;
            match &draft.origin {
                DraftOrigin::New => self.store.add(name, &options)?,
                DraftOrigin::Edit(base) => {
                    self.store.edit(&base.name, name, &options, &base.options)?
                }
                DraftOrigin::Copy(base) => self.store.duplicate(base, name, &options)?,
            }
            let (catalog, saved) = self.store.inspect_catalog(name)?;
            self.catalog = catalog;
            self.profile_error = None;
            Ok(saved)
        })();
        match result {
            Ok(saved) => {
                let options = &saved.options;
                let name = draft.name.trim().to_owned();
                if let Some(base) = draft.origin.editing() {
                    let original = &base.name;
                    if self.default_profile.as_ref() == Some(original)
                        && matches!(self.default_source, Source::Ssh(_))
                    {
                        self.default_label = name.clone();
                        self.default_profile = Some(name.clone());
                        self.default_source = Source::Ssh(options.clone());
                    }
                    let ids: Vec<_> = self
                        .tabs
                        .entries()
                        .iter()
                        .filter(|entry| entry.value.ssh_profile_name() == Some(original.as_str()))
                        .map(|entry| entry.id)
                        .collect();
                    for id in ids {
                        if let Some(tab) = self.tabs.get_mut(id) {
                            tab.label = name.clone();
                            if let Page::Terminal(live) = &mut tab.page {
                                live.profile_name = Some(name.clone());
                                *live.session.player.write().unwrap() = options.player.clone();
                            }
                        }
                    }
                    if original != &name {
                        let mut windows = self.windows.borrow_mut();
                        if let Some(placement) = windows.profiles.remove(original) {
                            windows.profiles.entry(name.clone()).or_insert(placement);
                        }
                    }
                }
                if let Some(tab) = self.tabs.get_mut(id) {
                    if connect {
                        *tab = live_tab(
                            name.clone(),
                            Source::Ssh(options.clone()),
                            self.appearance.read().unwrap().pane_preferences(),
                        )
                        .with_profile(Some(name));
                    } else if let Page::NewProfile(editor) = &mut tab.page {
                        editor.origin = DraftOrigin::Edit(saved);
                        editor.folder_revoke = Default::default();
                        *editor.vault_forget = Default::default();
                        editor.confirm_delete = false;
                        editor.name = name.clone();
                        editor.clear_feedback();
                        editor.saved = true;
                        tab.label = format!("Edit {name}");
                    }
                }
                self.sync_selection(context);
                self.activate(context);
            }
            Err(error) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    draft.report_problem(id, error, context);
                }
            }
        }
    }

    fn caret_menu_callback(
        &self,
        context: &ViewContext<Self>,
        exited: Option<ExitedPane>,
        arrangement: PaneArrangement,
        directory_split: Option<directory_split::Origin>,
        previous: previous_pane::Targets,
        recordings: recordings::Choices,
    ) -> Callback<String> {
        let pane = self.tabs.active().and_then(AppTab::pane_id);
        let pending_ssh = self.tabs.active().and_then(AppTab::pending_pane_attempt);
        let pending_retry = self.tabs.active().and_then(AppTab::pending_pane_retry);
        let disconnect_ssh = self.disconnect_target();
        let paste = self.paste_origin();
        let last_command = self.last_command_target();
        let follow_up = self.follow_up_target(last_command);
        let reviewed_follow_up = self.reviewed_follow_up();
        let follow_up_selection = self.selection_follow_up();
        let group = self.tabs.active_group_id();
        let mut cached = self.caret_menu_binding.borrow_mut();
        let output_offer = self.output_offer();
        let closed_group = self.closed_tabs.back().map(|closed| closed.group);
        let closed_pane = self.closed_panes.back().map(|closed| closed.id);
        let forward = self.forward_origin();
        let shared_ssh = self.shared_ssh_origin();
        let broadcast = self.broadcast_offer();
        let close_offers = self.active_close_offers();
        if let Some(binding) = cached.as_ref()
            && binding.output_offer == output_offer
            && binding.broadcast == broadcast
            && binding.close_offers == close_offers
            && binding.previous == previous
            && binding.forward == forward
            && binding.pane == pane
            && binding.paste == paste
            && binding.last_command == last_command
            && binding.follow_up == follow_up
            && binding.reviewed_follow_up == reviewed_follow_up
            && binding.follow_up_selection == follow_up_selection
            && binding.recordings == recordings
            && binding.group == group
            && binding.closed_group == closed_group
            && binding.closed_pane == closed_pane
            && binding.arrangement == arrangement
            && binding.directory_split == directory_split
            && binding.shared_ssh == shared_ssh
            && binding.exited == exited
            && binding.pending_ssh == pending_ssh
            && binding.pending_retry == pending_retry
            && binding.disconnect_ssh == disconnect_ssh
        {
            return binding.on_click.clone();
        }
        // Reactor replaces a flyout when its callback changes. Keep the same
        // callback while repainting the title bar for the same action target.
        let split_target = directory_split.clone();
        let offered = arrangement.clone();
        let offered_broadcast = broadcast.clone();
        let offered_close = close_offers.clone();
        let on_click = context.callback(move |label: String| match label.as_str() {
            command_reference::SELECTION => {
                Message::CommandReference(command_reference::Action::Selection(paste))
            }
            quick_connect::FROM_SELECTION => {
                Message::QuickConnect(quick_connect::Action::FromSelection(paste))
            }
            openrouter_assistance::EXPLAIN_LAST => last_command
                .map_or(Message::ControlIdle, |target| {
                    Message::OpenRouter(openrouter_assistance::Action::ExplainLast(target))
                }),
            openrouter_assistance::ATTACH_LAST => follow_up
                .map_or(Message::ControlIdle, |target| {
                    Message::OpenRouter(openrouter_assistance::Action::AttachLast(target))
                }),
            openrouter_assistance::ATTACH_REVIEWED => reviewed_follow_up
                .map_or(Message::ControlIdle, |target| {
                    Message::OpenRouter(openrouter_assistance::Action::AttachReviewed(target))
                }),
            openrouter_assistance::ATTACH_SELECTED => follow_up_selection
                .map_or(Message::ControlIdle, |target| {
                    Message::OpenRouter(openrouter_assistance::Action::AttachSelected(target))
                }),
            openrouter_assistance::EXPLAIN_VIEWPORT => {
                paste.map_or(Message::ControlIdle, |origin| {
                    Message::OpenRouter(openrouter_assistance::Action::ExplainViewport(origin))
                })
            }
            label if pane_broadcast::is_label(label) => offered_broadcast
                .clone()
                .filter(|action| action.label() == label)
                .map_or(Message::ControlIdle, Message::BroadcastTyping),
            label if let Some(scheme) = pane_colors::from_menu(label) => pane
                .map_or(Message::ControlIdle, |id| {
                    Message::PaneColorScheme(id, scheme)
                }),
            local_forwards::LABEL => local_forwards::open(forward),
            label if let Some(open) = title_tools::files_visibility(label) => {
                pane.map_or(Message::ControlIdle, |id| Message::SetTitleFiles(id, open))
            }
            label if let Some(kind) = live_profile::Kind::from_label(label) => {
                live_profile::open(kind, paste)
            }
            directory_split::OPEN_EXPLORER => {
                directory_split::explorer_message(split_target.as_ref())
            }
            label if let Some(color) = tab_colors::from_menu(label) => group
                .map_or(Message::ControlIdle, |group| {
                    Message::SetTabColor(group, color)
                }),
            label if let Some(scope) = bulk_tab_close::Scope::from_label(label) => {
                scope.action(&offered_close)
            }
            label if let Some(pinned) = tab_pin_command(label) => {
                group.map_or(Message::ControlIdle, |id| Message::SetTabPinned(id, pinned))
            }
            folder_shares::LABEL => pane.map_or(Message::ControlIdle, |id| {
                Message::FolderShare(folder_shares::Action::Open(id))
            }),
            text_export::SCROLLBACK_LABEL => {
                Message::Export(text_export::Action::StartScrollback(pane))
            }
            label if let Some(destination) = text_export::ImageDestination::from_label(label) => {
                Message::Export(text_export::Action::StartPaneImage(pane, destination))
            }
            value if recordings::is_command(value) => recordings::invoke(recordings.target(value)),
            RESTART_EXITED_PANE => exited.map_or(Message::ControlIdle, Message::RestartExited),
            STOP_SSH_ATTEMPT => pending_ssh.map_or(Message::ControlIdle, Message::StopSshAttempt),
            RETRY_SSH_NOW => pending_retry.map_or(Message::ControlIdle, Message::RetrySshNow),
            disconnect_ssh::LABEL => disconnect_ssh.map_or(Message::ControlIdle, |target| {
                Message::DisconnectSsh(disconnect_ssh::Action::Review(target))
            }),
            "Paste" => clipboard_paste::Mode::Normal.start(paste),
            "Paste raw (no bracketed paste)" => clipboard_paste::Mode::Raw.start(paste),
            label if let Some((rule, enabled)) = attention::command_toggle(label) => {
                attention::set_command_notification(paste, rule, enabled)
            }
            label
                if let Some(enabled) =
                    attention::notification_toggle(label, attention::SSH_DISCONNECTS) =>
            {
                attention::set_ssh_disconnects(pane, enabled)
            }
            label if let Some(choice) = attention::output::choice(label) => {
                attention::output::message(output_offer, choice)
            }
            _ => match tab_menu_message(label) {
                Message::Shortcut(
                    shortcut @ (Shortcut::PanePicker
                    | Shortcut::FindTab
                    | Shortcut::FindWindow
                    | Shortcut::FindProfileSplit(_)
                    | Shortcut::FindClosedTab
                    | Shortcut::FindCommandHistory
                    | Shortcut::FindAllPanes
                    | Shortcut::CommandPalette
                    | Shortcut::MovePaneToExistingTab),
                ) => Message::PickerFromMenu(shortcut),
                Message::Shortcut(Shortcut::ReopenClosedTab) => {
                    Message::ReopenClosedTab(closed_group)
                }
                Message::Shortcut(Shortcut::ReopenClosedPane) => {
                    Message::ReopenClosedPane(closed_pane)
                }
                Message::Shortcut(Shortcut::MovePaneToNewWindow) => {
                    Message::MovePaneToNewWindow(pane)
                }
                Message::Shortcut(Shortcut::FocusPreviousPane) => {
                    previous_pane::message(previous.window)
                }
                Message::Shortcut(Shortcut::FocusLastUsedSplit) => {
                    previous_pane::message(previous.split)
                }
                Message::Shortcut(Shortcut::RenamePane) => tab_title::show_pane(pane.zip(group)),
                Message::Shortcut(Shortcut::SwapPane(direction)) => offered.message(direction),
                Message::Shortcut(Shortcut::SwapWithLargestSplit) => offered.swap_largest(),
                Message::Shortcut(Shortcut::SplitAuto) => offered.split_auto(),
                Message::Shortcut(Shortcut::RotateSplit) => offered.rotate(),
                Message::Shortcut(Shortcut::BalancePanes) => offered.balance(),
                Message::Shortcut(Shortcut::ApplyWorkspaceLayout) => offered.saved_layout(),
                Message::Shortcut(Shortcut::UndoPaneLayout) => offered.undo(),
                Message::Shortcut(Shortcut::RedoPaneLayout) => offered.redo(),
                Message::Shortcut(Shortcut::ArrangePanes(preset)) => offered.arrange(preset),
                Message::Shortcut(shortcut)
                    if let Some(destination) = directory_split::shared_destination(shortcut) =>
                {
                    directory_split::shared_message(destination, shared_ssh)
                }
                Message::Shortcut(shortcut)
                    if let Some(destination) = directory_split::destination(shortcut) =>
                {
                    directory_split::message(destination, split_target.as_ref())
                }
                Message::Shortcut(Shortcut::CopyCurrentDirectory) => {
                    directory_split::copy_message(split_target.as_ref())
                }
                Message::Shortcut(Shortcut::ClearScrollback) => {
                    pane.map_or(Message::ControlIdle, Message::ClearScrollback)
                }
                Message::Shortcut(Shortcut::SelectAll) => Message::SelectAll(paste),
                Message::Shortcut(Shortcut::CopyOneLine) => {
                    Message::CopySelection(paste, keyboard_copy::Format::OneLine)
                }
                Message::Shortcut(Shortcut::CopyPaneText(format)) => {
                    Message::Export(text_export::Action::CopyPaneText(paste, format))
                }
                Message::Shortcut(Shortcut::CopySelectionMarkdown) => {
                    Message::CopySelection(paste, keyboard_copy::Format::Markdown)
                }
                Message::Shortcut(Shortcut::PasteOneLine) => {
                    clipboard_paste::Mode::OneLine.start(paste)
                }
                Message::Shortcut(Shortcut::Copy) => {
                    Message::CopySelection(paste, keyboard_copy::Format::Original)
                }
                message => bind_tab_action(message, group),
            },
        });
        *cached = Some(CaretMenuBinding {
            output_offer,
            broadcast,
            close_offers,
            recordings,
            previous,
            closed_group,
            closed_pane,
            forward,
            directory_split,
            shared_ssh,
            pane,
            paste,
            last_command,
            follow_up,
            reviewed_follow_up,
            follow_up_selection,
            group,
            arrangement,
            exited,
            pending_ssh,
            pending_retry,
            disconnect_ssh,
            on_click: on_click.clone(),
        });
        on_click
    }

    fn recording_title_content(recording: Option<String>) -> View {
        recording.map_or_else(View::empty, |message| {
            TextBlock::new()
                .vertical_alignment(VerticalAlignment::Center)
                .automation_name(&message)
                .text(&message)
                .text_trimming(TextTrimming::CharacterEllipsis)
                .tooltip_with(title_tools::below(message))
        })
    }

    fn header_view(
        &self,
        context: &ViewContext<Self>,
        application_titles: bool,
        active_title: &str,
    ) -> CachedHeader {
        let unread_counts = self.unread_counts();
        let mut indicators = self.tab_sidebar.indicators(&unread_counts.panes);
        let mut connections = ssh_status::Summaries::default();
        let mut reports = taskbar::Reports::default();
        for entry in self.tabs.entries() {
            if let Page::Terminal(pane) = &entry.value.page {
                let group_id = entry.group_id();
                let (next, status) = pane.session.events.terminal_activity();
                let connection = connections.record(group_id, pane);
                indicators.record(group_id, pane, connection, next, status.as_deref());
                reports.record(group_id, entry.id, next, status);
            }
        }
        let search_tabs = self.tab_search_entries(application_titles, &unread_counts, &reports);
        self.publish_tab_search_entries(search_tabs.clone(), &unread_counts);
        if let Some(hwnd) = self.keyboard.hwnd() {
            self.taskbar
                .borrow_mut()
                .show(hwnd, reports.window_progress());
        }
        // The keyboard bridge also reads these targets while the title tools are hidden.
        let exited = self.tabs.active().and_then(AppTab::exited_pane);
        let arrangement = self.pane_arrangement();
        let directory_split = self.directory_split_origin();
        let previous = previous_pane::Targets::new(&self.tabs);
        let recordings = self.recording_choices();
        let menu_callback = self.caret_menu_callback(
            context,
            exited,
            arrangement.clone(),
            directory_split.clone(),
            previous,
            recordings,
        );
        let connections = Rc::new(connections.labels(&self.tabs));
        let recording = self.recording_indicator();
        if self.windows.borrow().focus_mode() {
            let title = self
                .window_name
                .as_ref()
                .map_or(active_title, |name| name.as_str());
            let bar = TitleBar::new()
                .preferred_height(WindowTitleBarHeight::Standard)
                .height(32.0)
                .slots([
                    SlotView::new(
                        TitleBarSlot::Content,
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .vertical_alignment(VerticalAlignment::Center)
                            .spacing(12.0)
                            .children((
                                TextBlock::new()
                                    .max_width(self.width * 0.45)
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .text_trimming(TextTrimming::CharacterEllipsis)
                                    .text(title),
                                Self::recording_title_content(recording),
                            )),
                    ),
                    SlotView::new(
                        TitleBarSlot::RightHeader,
                        Button::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .style(ButtonStyle::Subtle)
                            .on_click(context.callback(|_| Message::Shortcut(Shortcut::FocusMode)))
                            .content("Exit focus mode"),
                    ),
                ]);
            return CachedHeader {
                bar,
                back_enabled: self.toolbar_back().is_some(),
                has_selection: self.active_selection(),
                drawer: self.active_drawer(),
                sidebar: None,
                connections,
                search_tabs,
            };
        }
        let headers = self.tabs.headers();
        let window_items = self.tab_window_items();
        let (layout, numbers, left_only) = {
            let options = &self.appearance.read().unwrap().interaction;
            let left_only =
                self.tab_sidebar.visible() && options.tab_placement() == TabPlacement::Left;
            // While recording, the space after the tabs belongs to the recording indicator.
            let width = match options.tab_width {
                TabWidth::Adaptive if recording.is_some() => TabWidth::Standard,
                width => width,
            };
            (
                title_tools::Layout::new(
                    self.width,
                    if left_only { 0 } else { headers.len() },
                    width,
                    options.toolbar_mode,
                ),
                options.tab_numbers,
                left_only,
            )
        };
        self.tab_header_bindings
            .borrow_mut()
            .refresh(&self.tabs, &headers, context);
        let tab_count = headers.len();
        let mut captions = self.tab_captions.borrow_mut();
        let text_scale = self
            .text_size
            .as_ref()
            .and_then(text_size::Monitor::current)
            .unwrap_or(1.0);
        captions.prepare(if left_only { 0 } else { tab_count }, text_scale);
        let mut sidebar = self.tab_sidebar.rows(&self.tabs, tab_count, text_scale);
        let items = headers
            .into_iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                let group = tab.group_id();
                let pinned = self.tabs.group_is_pinned(group);
                let search_tab = &search_tabs[index];
                debug_assert_eq!(search_tab.group, group);
                let title = search_tab.title.as_str();
                let program = reports.program(group);
                let activity = search_tab.activity.as_ref().filter(|_| {
                    !matches!(tab.value.page, Page::OpenRouter(_))
                        || self.tabs.active_id() != Some(tab.id)
                });
                let label = taskbar::tab_header(title, activity);
                let tooltip = (!left_only).then(|| match program {
                    Some((pane, status)) => taskbar::program_tooltip(&label, *pane, status),
                    None => label.clone(),
                });
                let color = self.effective_tab_color(group, &tab.value.page);
                let unread = unread_counts.tabs.get(&group).copied().unwrap_or_default();
                let (header, name) = tab_header_content(label, pinned, color, unread);
                if let Some(rows) = &mut sidebar {
                    rows.add(tab, title, &header, &name, unread, activity);
                }
                let mut tooltip = tooltip?;
                captions.measure(
                    index,
                    header,
                    title,
                    layout.caption_width(tab_count, pinned),
                    activity,
                );
                let mut item = TabViewItem::new()
                    .automation_name(name)
                    .tag(tab.id.to_string())
                    .is_closable(!pinned);
                if unread > 0 {
                    let status = unread_alerts(unread);
                    tooltip.push('\n');
                    tooltip.push_str(&status);
                    item = item.automation_item_status(status);
                }
                let details_start = tooltip.len();
                if let Some(connection) = connections.get(&group) {
                    tooltip.push('\n');
                    tooltip.push_str(connection);
                }
                tab_title::append_connections(&mut tooltip, &self.tabs, tab, title);
                Some((tab, item, tooltip, details_start))
            })
            .collect::<Vec<_>>();
        let labels = captions.labels(numbers);
        drop(captions);
        let sidebar =
            sidebar.map(|rows| rows.view(self, &window_items, &indicators, &connections, context));
        let tab_strip = if left_only {
            View::empty()
        } else {
            TabView::new()
                .height(44.0)
                .width(layout.tab_width)
                .is_add_tab_button_visible(false)
                .can_reorder_tabs(true)
                .selected_index(if self.selection_pending {
                    None
                } else {
                    self.tabs.active_index()
                })
                .on_selection_changed({
                    let epoch = self.selection_epoch;
                    let pending = self.selection_pending;
                    context.callback(move |index| Message::Select(index, epoch, pending))
                })
                .on_close_requested(context.callback(Message::CloseTab))
                .on_reordered({
                    let selected = self.tabs.active_id();
                    let epoch = self.selection_epoch;
                    let pending = self.selection_pending;
                    context.callback(move |order| {
                        if pending {
                            Message::ControlIdle
                        } else {
                            Message::Reorder(order, selected, epoch)
                        }
                    })
                })
                .collection_slot(
                    TabViewSlot::TabItems,
                    items.into_iter().zip(labels).map(
                        |((tab, mut item, mut tooltip, details_start), (header, position))| {
                            let group = tab.group_id();
                            if let Some(position) = position {
                                tooltip.push_str(&format!("\nTab {position}"));
                            }
                            if let Some(details) = tooltip[details_start..].strip_prefix('\n') {
                                item = item.automation_help_text(details);
                            }
                            KeyedView::new(
                                group.to_string(),
                                item.header(header)
                                    .tooltip_with(Tooltip::rich(
                                        TextBlock::new()
                                            .max_width(420.0)
                                            .text_wrapping(TextWrapping::Wrap)
                                            .text(tooltip),
                                    ))
                                    .menu(self.tab_header_menu(
                                        group,
                                        &tab.value.page,
                                        &window_items,
                                    )),
                            )
                        },
                    ),
                )
        };
        let plus = title_tools::new_tab_button(self.profile_items(), context);
        let more = title_tools::button("Tab menu")
            .automation_id("w11term-title-more")
            .content(
                FontIcon::new()
                    .glyph("\u{e712}")
                    .tooltip_with(title_tools::below("More actions")),
            )
            .menu(Menu::new(
                self.caret_items(
                    exited.is_some(),
                    &arrangement,
                    directory_split.as_ref(),
                    previous,
                    recordings,
                    if layout.has_pane_tools() {
                        PaneMenu::Toolbar
                    } else {
                        PaneMenu::Overflow
                    },
                ),
                menu_callback.clone(),
            ));
        let tools = self.title_tools(&layout, &arrangement, menu_callback, context);
        let right_header = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .vertical_alignment(VerticalAlignment::Center)
            .children((plus, more, tools));
        let dpi = self.keyboard.hwnd().map_or(96, |hwnd| unsafe {
            windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd)
        });
        let content = if left_only {
            let caption = match &self.window_name {
                Some(name) => format!("{} · {active_title}", name.as_str()),
                None => active_title.to_owned(),
            };
            let reserve = if recording.is_some() { 180.0 } else { 0.0 };
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .vertical_alignment(VerticalAlignment::Center)
                .spacing(12.0)
                .children((
                    TextBlock::new()
                        .max_width((layout.content_width - 32.0 - reserve).max(0.0))
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .automation_name(&caption)
                        .text(caption),
                    Self::recording_title_content(recording),
                ))
        } else {
            Self::recording_title_content(recording)
        };
        let bar = TitleBar::new()
            .margin(Thickness::new(
                0.0,
                0.0,
                title_tools::Layout::right_margin(dpi),
                0.0,
            ))
            .preferred_height(WindowTitleBarHeight::Tall)
            .slots([
                // WinUI delivers pointer events throughout its left header.
                SlotView::new(TitleBarSlot::LeftHeader, tab_strip),
                SlotView::new(
                    TitleBarSlot::Content,
                    Border::new()
                        .width(layout.content_width - layout.tab_width)
                        .content(content),
                ),
                SlotView::new(TitleBarSlot::RightHeader, right_header),
            ]);
        CachedHeader {
            bar,
            sidebar,
            back_enabled: self.toolbar_back().is_some(),
            has_selection: self.active_selection(),
            drawer: self.active_drawer(),
            connections,
            search_tabs,
        }
    }

    fn profile_items(&self) -> Vec<MenuItem> {
        let mut menu = vec![
            self.binding_menu(
                "find-profile",
                command_palette::FIND_PROFILE_LABEL,
                KeyAction::FindProfile,
            ),
            self.binding_menu(
                "window-profile",
                command_palette::WINDOW_PROFILE_LABEL,
                KeyAction::OpenProfileInNewWindow,
            ),
            MenuItem::separator("profile-search-end"),
        ];
        let profile_item = |name: &String| {
            if let Some(ssh) = self.catalog.profiles.get(name) {
                MenuItem::item(format!("profile:{name}"), profile_label(name, ssh))
            } else {
                MenuItem::item(format!("local:{name}"), format!("{name} · Local"))
            }
        };
        let (pinned, others): (Vec<_>, Vec<_>) = self
            .catalog
            .profile_order
            .iter()
            .partition(|name| self.catalog.pinned_profiles.contains(*name));
        if pinned.is_empty() {
            menu.extend(others.into_iter().map(profile_item));
        } else {
            menu.extend(pinned.into_iter().map(profile_item));
            if !others.is_empty() {
                menu.push(MenuItem::submenu(
                    "other-profiles",
                    "Other profiles",
                    others.into_iter().map(profile_item),
                ));
            }
        }
        if self.profile_error.is_some() {
            menu.push(MenuItem::disabled("error", "Could not load profiles"));
        }
        menu.extend([
            MenuItem::separator("profiles-end"),
            self.binding_menu(
                "quick-connect",
                quick_connect::LABEL,
                KeyAction::QuickConnect,
            ),
            self.binding_menu("new-profile", NEW_PROFILE, KeyAction::NewProfile),
            MenuItem::item("lab", LAB),
        ]);
        menu
    }

    fn caret_items(
        &self,
        can_restart: bool,
        arrangement: &PaneArrangement,
        directory: Option<&directory_split::Origin>,
        previous: previous_pane::Targets,
        recordings: recordings::Choices,
        surface: PaneMenu,
    ) -> Vec<MenuItem> {
        let close_offers = self.active_close_offers();
        let close_item = |key: &'static str, scope: bulk_tab_close::Scope| {
            command_menu_item(key, scope.label(), scope.offered(&close_offers).is_some())
        };
        let always_on_top = self.windows.borrow().always_on_top();
        let always_on_top_label = if always_on_top == Some(true) {
            "Always on top: On"
        } else {
            "Always on top: Off"
        };
        let player = self.tabs.active().and_then(|tab| match &tab.page {
            Page::Terminal(live) => Some(live.session.player.read().unwrap().clone()),
            _ => None,
        });
        let save_kind = match self.tabs.active().map(|tab| &tab.page) {
            Some(Page::Terminal(live)) if matches!(live.source, Source::Local(_)) => {
                live_profile::Kind::Local
            }
            _ => live_profile::Kind::Ssh,
        };
        let can_edit = self.tabs.active().is_some_and(|tab| {
            tab.profile_name().is_some_and(|name| {
                self.catalog.profiles.contains_key(name) || self.catalog.local.contains_key(name)
            })
        });
        let device_ready = matches!(self.tabs.active().map(|tab| &tab.page), Some(Page::Terminal(live))
            if !live.device_busy && live.session.prompts.current().is_none()
            && live.session.frames.load().connection_generation > 0
            && live.profile_name.as_ref().and_then(|name| self.catalog.profiles.get(name))
                .is_some_and(|profile| profile.player.rustmush && profile.player.device_key.is_some()));
        let workspace_startup = match self.tabs.active().map(|tab| &tab.page) {
            Some(Page::Terminal(live)) if matches!(&live.source, Source::Ssh(ssh) if !ssh.durable && !ssh.player.rustmush) => {
                MenuItem::item("workspace-startup", "Workspace startup…")
            }
            _ => MenuItem::disabled("workspace-startup", "Workspace startup…"),
        };
        vec![
            self.binding_menu(
                "command-palette",
                "Command palette…",
                KeyAction::CommandPalette,
            ),
            self.binding_menu("workspaces", "Workspaces…", KeyAction::Workspaces),
            MenuItem::item("settings", "Settings"),
            MenuItem::separator("window-actions"),
            MenuItem::submenu(
                "search-actions",
                "Find",
                [
                    self.scrollback_find_item(),
                    self.binding_menu("pane-picker", "Find pane…", KeyAction::PanePicker),
                    self.binding_menu(
                        "find-tab",
                        command_palette::FIND_TAB_LABEL,
                        KeyAction::FindTab,
                    ),
                    self.binding_menu(
                        "find-window",
                        command_palette::FIND_WINDOW_LABEL,
                        KeyAction::FindWindow,
                    ),
                    self.binding_menu(
                        "find-all-panes",
                        pane_picker::FIND_TEXT_LABEL,
                        KeyAction::FindAllPanes,
                    ),
                    self.binding_menu(
                        "find-command-history",
                        command_palette::FIND_COMMAND_HISTORY_LABEL,
                        KeyAction::FindCommandHistory,
                    ),
                    MenuItem::item(
                        "find-running-commands",
                        command_palette::FIND_RUNNING_COMMANDS_LABEL,
                    ),
                    self.binding_menu_enabled(
                        "find-closed-tab",
                        command_palette::FIND_CLOSED_TAB_LABEL,
                        KeyAction::FindClosedTab,
                        !self.closed_tabs.is_empty(),
                    ),
                ],
            ),
            MenuItem::submenu(
                "tab-actions",
                "Tabs",
                [
                    self.binding_menu_enabled(
                        "rename-tab",
                        tab_title::RENAME_TAB,
                        KeyAction::RenameTab,
                        self.move_source().is_some(),
                    ),
                    tab_colors::menu(
                        self.active_terminal_group().is_some(),
                        self.tabs
                            .active_group_id()
                            .and_then(|group| self.tabs.group_color(group)),
                    ),
                    command_menu_item(
                        "pin-tab",
                        if self.active_tab_is_pinned() {
                            UNPIN_TAB
                        } else {
                            PIN_TAB
                        },
                        self.active_terminal_group().is_some(),
                    ),
                    self.duplicate_tab_item_for(
                        self.tabs.active_group_id(),
                        DuplicateTabDestination::Tab,
                    ),
                    self.duplicate_tab_item_for(
                        self.tabs.active_group_id(),
                        DuplicateTabDestination::Window,
                    ),
                    self.binding_menu_enabled(
                        "move-tab-left",
                        "Move tab left",
                        KeyAction::MoveTabLeft,
                        self.tabs.can_move_active_tab(Direction::Left),
                    ),
                    self.binding_menu_enabled(
                        "move-tab-right",
                        "Move tab right",
                        KeyAction::MoveTabRight,
                        self.tabs.can_move_active_tab(Direction::Right),
                    ),
                    self.binding_menu_enabled(
                        "reopen_closed_tab",
                        KeyAction::ReopenClosedTab.binding().label,
                        KeyAction::ReopenClosedTab,
                        self.closed_tabs.back().is_some_and(|tab| !tab.is_opening()),
                    ),
                    self.binding_menu_enabled(
                        KeyAction::ReopenClosedPane.binding().id,
                        KeyAction::ReopenClosedPane.binding().label,
                        KeyAction::ReopenClosedPane,
                        !self.closed_panes.is_empty(),
                    ),
                    close_item("close-other-tabs", bulk_tab_close::Scope::Other),
                    close_item("close-tabs-left", bulk_tab_close::Scope::Left),
                    close_item("close-tabs-right", bulk_tab_close::Scope::Right),
                ],
            ),
            self.pane_menu(can_restart, arrangement, directory, previous, surface),
            MenuItem::submenu(
                "window-options",
                "Window",
                [
                    self.binding_menu(
                        "rename-window",
                        tab_title::RENAME_WINDOW,
                        KeyAction::RenameWindow,
                    ),
                    self.existing_window_menu(true),
                    state_menu_item(
                        "fullscreen",
                        "Fullscreen (F11)",
                        Some(self.windows.borrow().fullscreen()),
                    ),
                    self.binding_menu(
                        "focus-mode",
                        if self.windows.borrow().focus_mode() {
                            "Exit focus mode"
                        } else {
                            "Enter focus mode"
                        },
                        KeyAction::FocusMode,
                    ),
                    self.binding_menu_enabled(
                        "always-on-top",
                        always_on_top_label,
                        KeyAction::AlwaysOnTop,
                        always_on_top.is_some(),
                    ),
                ],
            ),
            self.clipboard_menu(),
            MenuItem::separator("profile-actions"),
            self.binding_menu("ssh-health", health::LABEL, KeyAction::SshHealth),
            MenuItem::submenu(
                "ssh-options",
                "SSH & profiles",
                [
                    MenuItem::item("ssh-host-group", host_groups::LABEL),
                    MenuItem::item("new-ssh-group-tab", host_groups::NEW_TAB_LABEL),
                    MenuItem::item("sftp-transfers", sftp_transfers::LABEL),
                    MenuItem::item("active-port-forwards", local_forwards::overview::LABEL),
                    command_menu_item(
                        "local-forward",
                        local_forwards::LABEL,
                        self.forward_origin().is_some(),
                    ),
                    command_menu_item(
                        "shared-folders",
                        folder_shares::LABEL,
                        self.tabs
                            .active()
                            .and_then(AppTab::pane_id)
                            .and_then(|pane| self.folder_authority(pane))
                            .is_some(),
                    ),
                    command_menu_item(
                        "quick-connect-selection",
                        quick_connect::FROM_SELECTION,
                        self.active_selection(),
                    ),
                    if can_edit {
                        MenuItem::item("edit-profile", "Edit current profile…")
                    } else {
                        MenuItem::disabled("edit-profile", "Edit current profile…")
                    },
                    command_menu_item(
                        "save-live-profile",
                        save_kind.label(),
                        self.saveable_profile_origin(save_kind).is_some(),
                    ),
                    workspace_startup,
                    self.discovery_menu(),
                ],
            ),
            MenuItem::item("command-reference", command_reference::LABEL),
            MenuItem::submenu(
                "openrouter-actions",
                "OpenRouter",
                [
                    command_menu_item(
                        "openrouter-explain-viewport",
                        openrouter_assistance::EXPLAIN_VIEWPORT,
                        self.openrouter_viewport().is_some(),
                    ),
                    command_menu_item(
                        "openrouter-explain-last",
                        openrouter_assistance::EXPLAIN_LAST,
                        self.last_command_target().is_some(),
                    ),
                    command_menu_item(
                        "openrouter-attach-reviewed",
                        openrouter_assistance::ATTACH_REVIEWED,
                        self.reviewed_follow_up().is_some(),
                    ),
                    command_menu_item(
                        "openrouter-attach-last",
                        openrouter_assistance::ATTACH_LAST,
                        self.follow_up_target(self.last_command_target()).is_some(),
                    ),
                    command_menu_item(
                        "openrouter-explain",
                        openrouter_assistance::EXPLAIN,
                        self.active_selection(),
                    ),
                    command_menu_item(
                        "openrouter-attach-selection",
                        openrouter_assistance::ATTACH_SELECTED,
                        self.selection_follow_up().is_some(),
                    ),
                    MenuItem::item("openrouter-draft", openrouter_assistance::DRAFT),
                    MenuItem::item("openrouter-saved", openrouter_assistance::SAVED),
                ],
            ),
            diagnostics::menu(),
            MenuItem::submenu(
                "terminal-actions",
                "Terminal",
                [
                    state_menu_item(
                        "inspector",
                        "Terminal inspector",
                        self.tabs
                            .active()
                            .and_then(AppTab::pane_id)
                            .map(|_| self.show_inspector),
                    ),
                    recordings.menu(),
                    command_menu_item(
                        "command-reference-selection",
                        command_reference::SELECTION,
                        self.active_selection(),
                    ),
                    state_menu_item(
                        "alternate-scroll",
                        "Alternate-screen wheel keys",
                        player.as_ref().map(|p| p.alternate_scroll_enabled()),
                    ),
                ],
            ),
            MenuItem::submenu(
                "game-actions",
                "Game",
                [
                    state_menu_item("mute", "Mute", player.as_ref().map(|p| p.mute)),
                    state_menu_item(
                        "game-mode",
                        "Game mode (suppress key repeat)",
                        player.as_ref().map(|p| p.game_mode),
                    ),
                    state_menu_item(
                        "remote-sounds",
                        "Remote named sounds",
                        player.as_ref().map(|p| p.remote_sounds_enabled()),
                    ),
                    state_menu_item(
                        "sync-assets",
                        "Remote asset synchronization",
                        player.as_ref().map(|p| p.sync_assets_enabled()),
                    ),
                    command_menu_item(
                        "enroll",
                        "Enroll this device (at game prompt)",
                        device_ready,
                    ),
                    command_menu_item(
                        "forget-device",
                        "Forget this device (revoke game key)",
                        device_ready,
                    ),
                ],
            ),
        ]
    }

    fn binding_menu(&self, key: &str, label: &str, action: KeyAction) -> MenuItem {
        self.binding_menu_enabled(key, label, action, true)
    }
    fn binding_menu_enabled(
        &self,
        key: &str,
        label: &str,
        action: KeyAction,
        enabled: bool,
    ) -> MenuItem {
        let description = self
            .appearance
            .read()
            .unwrap()
            .shortcuts
            .get(action.binding())
            .map_or_else(|| label.to_owned(), |chord| format!("{label}    {chord}"));
        command_menu_item(key, description, enabled)
    }
    fn duplicate_tab_item_for(
        &self,
        group: Option<TabId>,
        destination: DuplicateTabDestination,
    ) -> MenuItem {
        let action = match destination {
            DuplicateTabDestination::Tab => KeyAction::DuplicateTabLayout,
            DuplicateTabDestination::CurrentFolders => {
                KeyAction::DuplicateTabLayoutInCurrentFolders
            }
            DuplicateTabDestination::Window => KeyAction::DuplicateTabLayoutInNewWindow,
        };
        let binding = action.binding();
        match group
            .context("Select a terminal tab")
            .and_then(|group| self.can_duplicate_tab_layout(group, destination))
        {
            Ok(()) => self.binding_menu(binding.id, binding.label, action),
            Err(reason) => MenuItem::disabled(binding.id, format!("{}: {reason}", binding.label)),
        }
    }
    fn can_swap_splits(&self) -> bool {
        self.active_layout_is_split()
            && !self.tabs.zoomed()
            && self.incoming.is_none()
            && self.outgoing.is_none()
    }

    fn apply_split_choice(
        &mut self,
        mode: split_map::Mode,
        target: TabId,
        context: &ComponentContext<Self>,
    ) {
        match mode {
            split_map::Mode::Focus => {
                self.tabs.select(target);
                self.activate(context);
            }
            split_map::Mode::Swap => {
                if self.can_swap_splits()
                    && let Some(panes) = self.tabs.swap_with_split(target)
                {
                    self.finish_pane_swap(panes);
                }
            }
        }
    }

    fn finish_pane_swap(&mut self, panes: [TabId; 2]) {
        self.rotation_hover = None;
        self.keyboard.panes_swapped(panes);
        self.panes_rearranged(panes);
    }

    fn panes_rearranged(&mut self, panes: impl IntoIterator<Item = TabId>) {
        for id in panes {
            if let Some(AppTab {
                page: Page::Terminal(live),
                ..
            }) = self.tabs.get_mut(id)
            {
                live.end_pointer_gesture();
                live.last_click = None;
                live.hover.borrow_mut().take();
                live.surface.invalidator.invalidate();
            }
        }
        self.dividers.borrow_mut().invalidate();
        self.sync_ime_surface();
        self.publish_panes();
    }

    fn pane_arrangement(&self) -> PaneArrangement {
        if self.incoming.is_some() || self.outgoing.is_some() {
            PaneArrangement::default()
        } else {
            let mut arrangement = PaneArrangement::for_tab(&self.tabs);
            if !self.tabs.zoomed() {
                arrangement.auto_split = self.move_source();
            }
            self.measure_arrangements(&mut arrangement);
            if arrangement.rotation.is_some() && !self.rotation_fits() {
                arrangement.rotation = None;
            }
            arrangement
        }
    }

    fn split_items(&self, arrangement: &PaneArrangement) -> [MenuItem; 5] {
        let can_choose = self.move_source().is_some();
        [
            self.binding_menu("split-right", "Split right", KeyAction::SplitRight),
            self.binding_menu("split-below", "Split below", KeyAction::SplitBelow),
            self.binding_menu_enabled(
                "split-auto",
                "Split automatically",
                KeyAction::SplitAuto,
                arrangement.auto_split.is_some(),
            ),
            self.binding_menu_enabled(
                "find-profile-split-right",
                command_palette::SPLIT_RIGHT_PROFILE_LABEL,
                KeyAction::FindProfileSplitRight,
                can_choose,
            ),
            self.binding_menu_enabled(
                "find-profile-split-below",
                command_palette::SPLIT_BELOW_PROFILE_LABEL,
                KeyAction::FindProfileSplitBelow,
                can_choose,
            ),
        ]
    }

    fn split_arrangement_items(&self, arrangement: &PaneArrangement) -> [MenuItem; 3] {
        let item = |action: KeyAction, enabled| {
            let binding = action.binding();
            self.binding_menu_enabled(binding.id, binding.label, action, enabled)
        };
        [
            item(KeyAction::RotateSplit, arrangement.rotation.is_some()),
            item(KeyAction::BalancePanes, arrangement.balance.is_some()),
            MenuItem::submenu(
                "arrange-panes",
                "Arrange panes",
                PaneArrangement::PRESETS
                    .map(|(preset, action)| item(action, arrangement.preset(preset).is_some()))
                    .into_iter()
                    .chain([
                        item(KeyAction::ApplyWorkspaceLayout, arrangement.saved.is_some()),
                        MenuItem::separator("pane-layout-history"),
                        item(KeyAction::UndoPaneLayout, arrangement.undo.is_some()),
                        item(KeyAction::RedoPaneLayout, arrangement.redo.is_some()),
                    ]),
            ),
        ]
    }

    fn active_layout_is_split(&self) -> bool {
        matches!(
            self.tabs.active_layout(),
            Some(w11term::pane_layout::Layout::Split { .. })
        )
    }

    fn pane_zoom_item(&self) -> MenuItem {
        self.binding_menu(
            "zoom-pane",
            if self.tabs.zoomed() {
                "Restore panes"
            } else {
                "Zoom pane"
            },
            KeyAction::ZoomPane,
        )
    }

    fn rename_pane_item(&self) -> MenuItem {
        self.binding_menu_enabled(
            "rename-pane",
            tab_title::RENAME_PANE,
            KeyAction::RenamePane,
            self.move_source().is_some(),
        )
    }

    fn pane_menu(
        &self,
        can_restart: bool,
        arrangement: &PaneArrangement,
        directory: Option<&directory_split::Origin>,
        previous: previous_pane::Targets,
        surface: PaneMenu,
    ) -> MenuItem {
        let can_focus_previous = previous.window.is_some();
        let binding = KeyAction::FocusPreviousPane.binding();
        let previous_item = self.binding_menu_enabled(
            binding.id,
            binding.label,
            binding.action,
            can_focus_previous,
        );
        let Some(AppTab {
            page: Page::Terminal(live),
            ..
        }) = self.tabs.active()
        else {
            return if can_focus_previous {
                MenuItem::submenu("panes", "Panes", [previous_item])
            } else {
                MenuItem::disabled("panes", "Panes")
            };
        };
        let mut items = Vec::new();
        // Keep a path to the complete toolbar menu on minimal and very narrow windows.
        if surface != PaneMenu::Toolbar {
            items.push(MenuItem::submenu(
                "pane-layout",
                "Pane layout",
                self.pane_layout_items(arrangement),
            ));
        }
        if live.session.is_direct_ssh_shell()
            || matches!(&live.source, Source::Local(shell) if shell.wsl_distribution().is_some())
        {
            items.push(MenuItem::submenu(
                "shell-setup",
                "Shell integration",
                shell_setup::menu_items(),
            ));
        }
        items.push(MenuItem::item("command-history", "Command history"));
        items.push(self.directory_menu(directory));
        if live.session.is_direct_ssh_shell() {
            let available = self.shared_ssh_origin().is_some();
            items.push(MenuItem::submenu(
                "open-shared-ssh",
                "Open on this SSH connection",
                directory_split::SHARED_ACTIONS.map(|action| {
                    let binding = action.binding();
                    self.binding_menu_enabled(binding.id, binding.label, action, available)
                }),
            ));
        }
        if !self.catalog.profile_order.is_empty() {
            for (key, label) in [
                ("right-profile", "Split right with"),
                ("below-profile", "Split below with"),
            ] {
                items.push(MenuItem::submenu(
                    key,
                    format!("{label} profile"),
                    self.catalog
                        .profile_order
                        .iter()
                        .map(|name| MenuItem::item(name.clone(), format!("{label} {name}"))),
                ));
            }
        }
        items.push(self.move_pane_menu(arrangement, surface));
        if self.active_layout_is_split() {
            items.push(self.pane_navigation_menu(previous_item, previous.split.is_some()));
        } else if can_focus_previous || surface == PaneMenu::Palette {
            items.push(previous_item);
        }
        let mut input = vec![
            self.binding_menu("copy-mode", "Keyboard copy mode", KeyAction::CopyMode),
            self.binding_menu("keyboard-hints", "Keyboard hints", KeyAction::KeyboardHints),
            self.broadcast_menu(),
        ];
        if matches!(live.source, Source::Ssh(_) | Source::Local(_)) {
            input.push(MenuItem::item(
                "pane-read-only",
                if live.read_only.get() {
                    "Disable read-only pane input"
                } else {
                    "Enable read-only pane input"
                },
            ));
        }
        items.push(MenuItem::submenu("pane-input", "Input", input));
        if pane_colors::available(live) {
            items.push(pane_colors::menu(live.color_scheme));
        }
        let mut alerts = Vec::new();
        alerts.push(match live.session.events.command_watch() {
            Some(true) => MenuItem::item("command-watch", "Cancel command notification"),
            Some(false) => MenuItem::item("command-watch", "Notify when command finishes"),
            None => MenuItem::disabled("command-watch", "Notify when command finishes"),
        });
        for (rule, key) in attention::COMMAND_RULES {
            let label = attention::command_rule_label(rule);
            alerts.push(match live.session.events.command_notification(rule) {
                Some(enabled) => state_menu_item(key, label, Some(enabled)),
                None => MenuItem::disabled(key, label),
            });
        }
        if let Some(enabled) = attention::ssh_disconnects(live) {
            alerts.push(attention::ssh_disconnect_item(enabled));
        }
        alerts.push(self.output_menu());
        items.push(MenuItem::submenu("pane-alerts", "Notifications", alerts));
        if let Some(menu) = durable_view::pane_menu(live) {
            items.push(menu);
        }
        if matches!(live.source, Source::Ssh(_)) {
            items.push(self.binding_menu("files", "SFTP files", KeyAction::SftpFiles));
        }
        if can_restart || surface == PaneMenu::Palette {
            items.push(command_menu_item(
                "restart-exited",
                RESTART_EXITED_PANE,
                can_restart,
            ));
        }
        if self
            .tabs
            .active()
            .and_then(AppTab::pending_pane_retry)
            .is_some()
        {
            items.push(MenuItem::item("retry-ssh-now", RETRY_SSH_NOW));
        }
        if self
            .tabs
            .active()
            .and_then(AppTab::pending_pane_attempt)
            .is_some()
        {
            items.push(MenuItem::item("stop-ssh-attempt", STOP_SSH_ATTEMPT));
        }
        if self.disconnect_target().is_some() {
            items.push(MenuItem::item(
                "disconnect-ssh-shell",
                disconnect_ssh::LABEL,
            ));
        }
        if self.active_layout_is_split() {
            items.push(self.binding_menu_enabled(
                "close-pane",
                "Close pane",
                KeyAction::ClosePane,
                self.can_close_active_pane(),
            ));
        }
        MenuItem::submenu("panes", "Panes", items)
    }

    fn directory_menu(&self, directory: Option<&directory_split::Origin>) -> MenuItem {
        let can_split_directory = directory.is_some();
        let mut items = vec![
            self.binding_menu_enabled(
                "split-right-here",
                "Split right in current directory",
                KeyAction::SplitRightInCurrentDirectory,
                can_split_directory,
            ),
            self.binding_menu_enabled(
                "split-below-here",
                "Split below in current directory",
                KeyAction::SplitBelowInCurrentDirectory,
                can_split_directory,
            ),
            self.binding_menu_enabled(
                "new-tab-here",
                "New tab in current directory",
                KeyAction::NewTabInCurrentDirectory,
                can_split_directory,
            ),
            self.binding_menu_enabled(
                "copy-current-directory",
                "Copy current directory",
                KeyAction::CopyCurrentDirectory,
                can_split_directory,
            ),
        ];
        if matches!(self.tabs.active(), Some(AppTab { page: Page::Terminal(tab), .. }) if matches!(tab.source, Source::Ssh(_)))
        {
            items.push(MenuItem::item(
                "files-here",
                directory_split::OPEN_FILES_HERE,
            ));
        } else if matches!(self.tabs.active(), Some(AppTab { page: Page::Terminal(tab), .. }) if matches!(tab.source, Source::Local(_)))
        {
            items.push(command_menu_item(
                "open-explorer-folder",
                directory_split::OPEN_EXPLORER,
                self.can_open_explorer(directory),
            ));
        }
        MenuItem::submenu("pane-directory", "Current directory", items)
    }

    fn move_pane_menu(&self, arrangement: &PaneArrangement, surface: PaneMenu) -> MenuItem {
        let action = KeyAction::MovePaneToExistingTab;
        let [new_window, existing_window] = self.tab_window_items();
        let binding = action.binding();
        let move_item = if self.move_source().is_some_and(|source| {
            self.has_sibling_panes()
                || self
                    .tabs
                    .headers()
                    .iter()
                    .any(|tab| tab.id != source && tab.value.pane_id().is_some())
        }) {
            self.binding_menu(binding.id, binding.label, action)
        } else {
            MenuItem::disabled(binding.id, binding.label)
        };
        let mut items = vec![move_item, new_window, existing_window];
        if self.active_layout_is_split() {
            items.push(self.binding_menu("move-pane", "Move pane to new tab", KeyAction::MovePane));
            let detach = KeyAction::MovePaneToNewWindow.binding();
            items.push(self.binding_menu_enabled(
                detach.id,
                detach.label,
                detach.action,
                self.can_detach_pane_to_window(),
            ));
        } else if surface == PaneMenu::Palette {
            items.extend(self.split_arrangement_items(arrangement));
        }
        if self.active_layout_is_split() || surface == PaneMenu::Palette {
            items.push(MenuItem::separator("swap-pane"));
            for (action, target) in [
                (KeyAction::SwapPaneLeft, arrangement.left),
                (KeyAction::SwapPaneRight, arrangement.right),
                (KeyAction::SwapPaneUp, arrangement.up),
                (KeyAction::SwapPaneDown, arrangement.down),
                (KeyAction::SwapWithLargestSplit, arrangement.largest),
            ] {
                let binding = action.binding();
                items.push(if target.is_some() {
                    self.binding_menu(binding.id, binding.label, action)
                } else {
                    MenuItem::disabled(binding.id, binding.label)
                });
            }
        }
        MenuItem::submenu("pane-relocate", "Move and swap", items)
    }

    fn pane_navigation_menu(&self, previous_item: MenuItem, can_focus_split: bool) -> MenuItem {
        let binding = KeyAction::FocusLastUsedSplit.binding();
        let mut items = vec![
            previous_item,
            self.binding_menu_enabled(binding.id, binding.label, binding.action, can_focus_split),
        ];
        for (key, action) in [
            ("left", KeyAction::FocusLeft),
            ("right", KeyAction::FocusRight),
            ("up", KeyAction::FocusUp),
            ("down", KeyAction::FocusDown),
        ] {
            items.push(self.binding_menu(key, action.binding().label, action));
        }
        if !self.tabs.zoomed()
            && let Some(id) = self.tabs.active_id()
            && let Some(layout) = self.tabs.active_layout()
        {
            for (axis, actions) in [
                (
                    Axis::Columns,
                    [KeyAction::ResizeLeft, KeyAction::ResizeRight],
                ),
                (Axis::Rows, [KeyAction::ResizeUp, KeyAction::ResizeDown]),
            ] {
                if layout.divider_for(id, axis).is_some() {
                    for action in actions {
                        let binding = action.binding();
                        items.push(self.binding_menu(binding.id, binding.label, action));
                    }
                }
            }
        }
        MenuItem::submenu("pane-navigation", "Focus and resize", items)
    }
}

impl Component for TerminalApp {
    type Input = WindowLaunch;
    type Message = Message;

    fn create(input: &Self::Input, context: &ComponentContext<Self>) -> Self {
        let options = &input.options;
        let moving = input.transfer.is_some();
        let child = input.child.as_ref();
        let child_launch = child.map(|child| &child.launch);
        let child_control = child.and_then(|child| child.control.as_ref());
        let opening = input.opening.clone().or_else(|| match child_launch {
            Some(tab_windows::ChildLaunch::Workspace { opening, .. }) => Some(opening.clone()),
            _ => None,
        });
        let (grid_source, profile_grid) = match child_launch {
            Some(tab_windows::ChildLaunch::Profile { source, grid, .. }) => {
                (source.as_ref(), *grid)
            }
            _ => (&options.source, None),
        };
        let child_window = moving || child.is_some();
        // Child launches and live transfers clone the original launch options.
        // Window identity, shortcuts and presentation belong to the initial HWND.
        let mut window_launch = options.clone();
        // The name is consumed exactly once. Child launches supply their own
        // explicit name or None, never the name of the source window.
        let window_name = window_launch.window_name.take();
        if child_window {
            window_launch.summon_key = None;
            window_launch.window_flags = Default::default();
            window_launch.drop_down = None;
            window_launch.drop_down_auto_hide = false;
        }
        let workspace_import = options.workspace_import.as_ref().filter(|_| !child_window);
        let sender = context.sender();
        let clipboard = clipboard_paste::State::default();
        let paste_origin = clipboard.input_origin.clone();
        let active_group = Rc::new(Cell::new(None));
        let shortcut_group = active_group.clone();
        let caret_menu_binding: Rc<RefCell<Option<CaretMenuBinding>>> = Rc::default();
        let shortcut_menu = caret_menu_binding.clone();
        let keyboard = KeyboardBridge::install(move |shortcut| {
            sender.send(match shortcut {
                Shortcut::ComposeCommand => Message::Compose(paste_origin.get()),
                Shortcut::Find
                | Shortcut::FindMark
                | Shortcut::FindCopy
                | Shortcut::FindSelect
                | Shortcut::FindInspect(_)
                | Shortcut::FindList { .. }
                | Shortcut::FindNext
                | Shortcut::FindPrevious
                | Shortcut::FindEdge { .. }
                | Shortcut::FindHistory { .. }
                | Shortcut::ToggleSelectionHighlight
                | Shortcut::ClearPaneHighlights
                | Shortcut::FindClose
                | Shortcut::FindReturn => Message::PaneFind(paste_origin.get(), shortcut),
                Shortcut::FindAllPanes if paste_origin.get().is_some() => {
                    Message::PaneFind(paste_origin.get(), shortcut)
                }
                Shortcut::SelectAll => Message::SelectAll(paste_origin.get()),
                Shortcut::SshHealth => Message::OpenSshHealth(paste_origin.get()),
                Shortcut::SftpFiles => Message::ToggleSftpFiles(paste_origin.get()),
                Shortcut::CopyOneLine => {
                    Message::CopySelection(paste_origin.get(), keyboard_copy::Format::OneLine)
                }
                Shortcut::CopyPaneText(format) => Message::Export(
                    text_export::Action::CopyPaneText(paste_origin.get(), format),
                ),
                Shortcut::CopySelectionMarkdown => {
                    Message::CopySelection(paste_origin.get(), keyboard_copy::Format::Markdown)
                }
                Shortcut::PasteOneLine => clipboard_paste::Mode::OneLine.start(paste_origin.get()),
                Shortcut::CommandInView(operation, link) => Message::History(
                    command_history::Action::InView(operation, paste_origin.get().zip(link)),
                ),
                Shortcut::RenamePane => tab_title::show_pane(
                    paste_origin.get().map(|origin| (origin.pane, origin.group)),
                ),
                Shortcut::Paste | Shortcut::PasteRaw => {
                    clipboard_paste::Mode::standard(shortcut == Shortcut::PasteRaw)
                        .start(paste_origin.get())
                }
                Shortcut::SwapPane(direction) => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| {
                        menu.arrangement.message(direction)
                    }),
                Shortcut::SwapWithLargestSplit => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| menu.arrangement.swap_largest()),
                Shortcut::SplitAuto => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| menu.arrangement.split_auto()),
                Shortcut::RotateSplit => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| menu.arrangement.rotate()),
                Shortcut::BalancePanes => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| menu.arrangement.balance()),
                Shortcut::ApplyWorkspaceLayout => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| menu.arrangement.saved_layout()),
                Shortcut::UndoPaneLayout => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| menu.arrangement.undo()),
                Shortcut::RedoPaneLayout => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| menu.arrangement.redo()),
                Shortcut::ArrangePanes(preset) => shortcut_menu
                    .borrow()
                    .as_ref()
                    .map_or(Message::ControlIdle, |menu| {
                        menu.arrangement.arrange(preset)
                    }),
                shortcut
                    if let Some(destination) = directory_split::shared_destination(shortcut) =>
                {
                    directory_split::shared_message(
                        destination,
                        shortcut_menu
                            .borrow()
                            .as_ref()
                            .and_then(|menu| menu.shared_ssh),
                    )
                }
                shortcut if let Some(destination) = directory_split::destination(shortcut) => {
                    let menu = shortcut_menu.borrow();
                    directory_split::message(
                        destination,
                        menu.as_ref().and_then(|m| m.directory_split.as_ref()),
                    )
                }
                Shortcut::CopyCurrentDirectory => {
                    let menu = shortcut_menu.borrow();
                    directory_split::copy_message(
                        menu.as_ref().and_then(|m| m.directory_split.as_ref()),
                    )
                }
                _ => bind_tab_action(Message::Shortcut(shortcut), shortcut_group.get()),
            });
        })
        .expect("installing terminal input adapter");
        // Route WM_CLOSE through the owning component so primary and child
        // windows can review unsaved work before WinUI destroys their panes.
        let close_sender = context.sender();
        keyboard.on_close_request(move || close_sender.send(Message::RequestWindowClose));
        let _native = keyboard.scope().enter();
        let store = ProfileStore::new(options.profiles_path.clone())
            .expect("resolving profile configuration path");
        let (catalog, profile_error) = match store.catalog() {
            Ok(catalog) => (catalog, None),
            Err(error) => (Profiles::default(), Some(format!("{error:#}"))),
        };
        let label = options
            .initial_profile
            .clone()
            .unwrap_or_else(|| source_label(&options.source));
        let mut tabs = Tabs::default();
        let (mut appearance, mut appearance_error) =
            match Appearance::path().and_then(|path| Appearance::load(&path)) {
                Ok(a) => (a, None),
                Err(e) => (
                    Appearance::default(),
                    Some(format!("Unable to load settings: {e:#}")),
                ),
            };
        let fonts = match installed_fonts() {
            Ok(f) => f,
            Err(e) => {
                appearance_error = Some(format!("Unable to enumerate fonts: {e:#}"));
                Vec::new()
            }
        };
        if !fonts.contains(&appearance.font_family) {
            appearance.font_family = fonts
                .iter()
                .find(|font| font.as_str() == "Cascadia Mono")
                .or_else(|| fonts.iter().find(|font| font.as_str() == "Consolas"))
                .or_else(|| fonts.first())
                .cloned()
                .unwrap_or_else(|| "Cascadia Mono".into());
        }
        if !appearance.font_size.is_finite() {
            appearance.font_size = 16.0;
        }
        appearance.font_size = appearance.font_size.clamp(6.0, 72.0);
        let (control_sender, control_rx) = std::sync::mpsc::sync_channel::<UiWork>(8);
        let text_size = text_size::Monitor::open(control_sender.clone())
            .inspect_err(|error| log::warn!("Opening Windows text size settings: {error}"))
            .ok();
        if let Some(factor) = text_size.as_ref().and_then(text_size::Monitor::current) {
            appearance.set_windows_text_scale(factor);
        }
        let renderer = Renderer::with_size(
            &appearance.font_family,
            appearance.ligatures,
            appearance.terminal_font_size_for(
                grid_source.profile_font_size().map(ProfileTextSize::as_f32),
            ),
        )
        .expect("creating DirectWrite formats");
        keyboard.set_shortcuts(
            appearance
                .shortcuts
                .keymap()
                .expect("validated keyboard settings"),
        );
        let appearance = Arc::new(RwLock::new(appearance));
        let grid = profile_grid.or_else(|| {
            (!child_window && (options.cols.is_some() || options.rows.is_some()))
                .then(|| (options.cols.unwrap_or(120), options.rows.unwrap_or(32)))
        });
        let size = grid
            .map(|(cols, rows)| TerminalSize {
                cols,
                rows,
                pixel_width: cols * renderer.metrics.cell_width.ceil() as usize,
                pixel_height: rows * renderer.metrics.cell_height.ceil() as usize,
                ..TerminalSize::default()
            })
            .unwrap_or_default();
        let client_size = grid
            .map(|(cols, rows)| {
                (
                    (cols as f32 * renderer.metrics.cell_width.ceil() + PADDING * 2.0) as f64,
                    (rows as f32 * renderer.metrics.cell_height.ceil()
                        + PADDING * 2.0
                        + STATUS_HEIGHT
                        + 48.0) as f64,
                )
            })
            .unwrap_or((1120.0, 760.0));
        let osc52 = appearance.read().unwrap().pane_preferences();
        let restored_groups = if let Some(workspace) = opening.as_ref().map(|window| &window.layout)
        {
            workspace_view::append_resolved_workspace(
                &mut tabs,
                &workspace.layout,
                workspace.sources.clone(),
                osc52,
            )
        } else {
            if !child_window && options.diagnostic.is_none() && workspace_import.is_none() {
                tabs.insert(
                    live_tab_sized(
                        label.clone(),
                        options.source.clone(),
                        size,
                        osc52,
                        None,
                        None,
                    )
                    .with_profile(options.initial_profile.clone()),
                );
                for name in &options.extra_profiles {
                    if let Some(source) = catalog.source(name) {
                        tabs.insert(
                            live_tab_sized(name.clone(), source, size, osc52, None, None)
                                .with_profile(Some(name.clone())),
                        );
                    }
                }
            }
            Vec::new()
        };
        // The initial cell target sizes the whole window. A split layout derives
        // its individual PTY grids from the measured rectangle of each canvas.
        let grid = grid.filter(|_| {
            profile_grid.is_some()
                || matches!(
                    tabs.active_layout(),
                    Some(w11term::pane_layout::Layout::Leaf(_))
                )
        });
        let new_window = input
            .transfer
            .as_ref()
            .and_then(|transfer| transfer.new_window.as_ref())
            .or_else(|| child.map(|child| child.claim()));
        let registry = new_window.map_or_else(
            || Registry::window(1, opening.as_ref().and_then(|window| window.key.clone())),
            |window| window.registry.clone(),
        );
        let wake = control_sender.clone();
        let ui_wake = control_sender.clone();
        let folder_messages = control_sender.clone();
        let folder_wake = Arc::new(move || {
            let _ = folder_messages.try_send(UiWork::FolderAuthority);
        });
        let inbox = w11term::events::Inbox::new(move || {
            // If full, a control message will already wake the UI to read the latest count.
            let _ = wake.try_send(UiWork::AttentionChanged);
        });
        registry.set_inbox(inbox.clone());
        registry.set_ui(move |request| {
            if let Err(
                std::sync::mpsc::TrySendError::Full(UiWork::Control(request))
                | std::sync::mpsc::TrySendError::Disconnected(UiWork::Control(request)),
            ) = control_sender.try_send(UiWork::Control(request))
            {
                request.fail("GUI control queue is unavailable or full");
            }
        });
        let capture = pane_text_size::capture(appearance.clone(), None);
        registry.set_capture(capture.clone());
        let control = new_window.map_or_else(
            || {
                Arc::new(
                    Server::start(registry.clone(), move |frame, size, path| {
                        capture(frame, size, path)
                    })
                    .expect("starting local control pipe"),
                )
            },
            |window| window.server.clone(),
        );
        let active = registry.clone();
        let sender = context.sender();
        keyboard.on_activation(move |focused| {
            if focused {
                active.activate();
            }
            sender.send(Message::WindowActivation(focused));
        });
        // Use the requested chrome on the first layout, including explicit cell sizes.
        let mut windows = crate::window_state::Windows::load();
        if window_launch.window_flags.focus_mode {
            windows.toggle_focus_mode();
        }
        let mut app = Self {
            caret_interval: crate::cursor_blink::system_interval(),
            visual_bell_timer: None,
            folder_wake,
            inbox,
            taskbar: RefCell::default(),
            accessible: Default::default(),
            active_group,
            windows: Rc::new(RefCell::new(windows)),
            window_profile: None,
            window_restored: child_window || options.cols.is_some() || options.rows.is_some(),
            window_name,
            keyboard,
            broadcast_typing: None,
            _control: control,
            window_launch,
            opening: opening.clone(),
            child_open_reply: None,
            child_activation: child
                .and_then(|child| child.foreground_source)
                .map(tab_windows::ChildActivation::new),
            reopening_tab_window: None,
            incoming: input.transfer.clone(),
            outgoing: None,
            window_timer: None,
            host_group_timer: None,
            native_bound: false,
            window_error: input.warning.clone(),
            pending_directory_copy: None,
            export: Default::default(),
            history_reference: None,
            pane_text: pane_text::State::default(),
            count_reference: None,
            recordings: Default::default(),
            registry,
            control_rx: Arc::new(std::sync::Mutex::new(control_rx)),
            ui_wake,
            control_task: None,
            tabs,
            closed_tabs: VecDeque::new(),
            closed_panes: VecDeque::new(),
            metrics: Rc::new(Cell::new(Metrics::default())),
            invalidator: Invalidator::new(),
            header: RefCell::new(None),
            tab_sidebar: tab_sidebar::State::default(),
            tab_captions: RefCell::default(),
            tab_header_bindings: RefCell::default(),
            caret_menu_binding,
            folder_panel_timer: None,
            forward_watch: None,
            automatic_forward_watch: None,
            frame_tasks: BTreeMap::new(),
            show_inspector: false,
            inspection: None,
            watcher_retry: None,
            watch_epoch: 0,
            default_source: options.source.clone(),
            default_label: label,
            default_profile: options.initial_profile.clone(),
            catalog,
            store,
            profile_error,
            profile_action_error: None,
            saving_profile_shortcut: false,
            choosing_powershell_folder: false,
            profile_filter: String::new(),
            profile_filter_watch: Default::default(),
            profile_search_help: false,
            settings_filter: String::new(),
            settings_search_help: false,
            width: client_size.0,
            window_height: client_size.1,
            client_size,
            initial_grid: Rc::new(crate::window_state::RequestedGrid::new(grid)),
            appearance,
            text_size,
            fonts,
            appearance_error,
            windows_release: Default::default(),
            explorer_settings: Default::default(),
            saved_commands: Default::default(),
            palette_check_sets: Vec::new(),
            command_reference: Default::default(),
            diagnostics_open: false,
            diagnostics_recent: diagnostics::Recent::default(),
            diagnostic_control: diagnostics::ControlOpen::default(),
            health: Default::default(),
            triage: Default::default(),
            flame_graph: Default::default(),
            packet_capture: Default::default(),
            dividers: Rc::default(),
            measured_layout: None,
            rotation_hover: None,
            mouse_motion: Default::default(),
            pointer_over: None,
            overlay_visible: Cell::new(false),
            mru_groups: Vec::new(),
            switcher: None,
            picker: None,
            last_picker_reconnect: Default::default(),
            recent_palette_actions: command_palette::RecentActions::default(),
            pinned_palette_actions: command_palette::PinnedActions::default(),
            palette_available_only: false,
            closed_sftp_transfers: sftp_transfers::ClosedTransfers::default(),
            running_interrupt_pending: None,
            remote_text_reveal: None,
            title_editor: None,
            disconnect_review: None,
            close_review: None,
            offline_copies: None,
            saved_file_comparison: None,
            saved_folder_comparison: None,
            window_file_reference: None,
            window_byte_pin: None,
            window_folder_reference: None,
            pinned_file: None,
            name_edit_serial: 0,
            identity_picker: None,
            clipboard,
            pane_drop: Default::default(),
            focused_osc52: None,
            hints: Default::default(),
            copy_mode: Default::default(),
            selection_pending: true,
            selection_epoch: 0,
        };
        if let Some(transfer) = &app.incoming {
            transfer.target.replace(Some(context.sender()));
        }
        app.arm_window_tick(context);
        context.sender().send(Message::WindowTick);
        match child_launch {
            Some(tab_windows::ChildLaunch::Group(group)) => app.start_group_window(group, context),
            Some(tab_windows::ChildLaunch::Profile { name, source, .. }) => {
                app.window_restored = profile_grid.is_some();
                let tab = live_tab_sized(
                    name.clone(),
                    source.as_ref().clone(),
                    size,
                    osc52,
                    None,
                    None,
                )
                .with_profile(Some(name.clone()));
                if let Some(control) = child_control {
                    let pane = tab.pane_id().expect("new terminal has a pane ID");
                    let result = serde_json::json!({
                        "pane": pane,
                        "window_id": app.registry.window_id(),
                        "cols": size.cols,
                        "rows": size.rows,
                        "active": true,
                    });
                    app.child_open_reply = Some((control.clone(), result));
                }
                app.insert_tab(tab, context);
            }
            Some(tab_windows::ChildLaunch::Tab { layout, reopening }) => {
                app.reopening_tab_window = reopening.clone();
                app.start_prepared_tab(layout, context);
            }
            Some(tab_windows::ChildLaunch::Workspace { name, .. }) => {
                if let Some(control) = child_control {
                    let result = app.workspace_opened(name, restored_groups, true);
                    app.child_open_reply = Some((control.clone(), result));
                }
                app.activate(context);
            }
            None => {
                if let Some(path) = workspace_import {
                    app.review_workspace_file(path.clone(), context);
                } else {
                    app.activate(context);
                }
            }
        }
        app.watch_control(context);
        if child.is_none() || opening.is_some() {
            app.sync_selection(context);
        }
        #[cfg(feature = "ui-smoke")]
        if !child_window && std::env::var_os("W11TERM_UI_SMOKE").is_some() {
            if let Some(fixture) = std::env::var_os("W11TERM_IMPORT_SMOKE") {
                let expected = std::path::PathBuf::from(fixture).with_file_name("profiles.json");
                assert_eq!(
                    options.profiles_path.canonicalize().unwrap(),
                    expected.canonicalize().unwrap(),
                    "import smoke requires isolated profiles beside the fixture"
                );
            }
            let loopback = matches!(&options.source, Source::Ssh(ssh)
                if ssh.host == "127.0.0.1" && ssh.host_key.is_some() &&
                    ((ssh.user == "test" && (std::env::var_os("W11TERM_SSH_SPLIT_SMOKE").is_some()
                         || std::env::var_os("W11TERM_LOCAL_SMOKE").is_some()
                         || std::env::var_os("W11TERM_FILE_SMOKE").is_some()
                         || std::env::var_os("W11TERM_SCROLLBAR_SMOKE").is_some()
                         || std::env::var_os("W11TERM_WORD_SELECTION_SMOKE").is_some()))
                     || (ssh.user == "pilot" && ssh.durable && std::env::var_os("W11TERM_DURABLE_SMOKE").is_some())
                     || (ssh.user == "pilot" && std::env::var_os("W11TERM_DISCOVERY_SMOKE").is_some())
                     || (ssh.user == "bench" && std::env::var_os("W11TERM_PROFILE_SMOKE").is_some())));
            assert!(
                (matches!(options.source, Source::Demo) || loopback)
                    && options.extra_profiles.is_empty(),
                "UI smoke requires a local lab or an explicit loopback fixture"
            );
            if std::env::var_os("W11TERM_PROFILE_SMOKE").is_some() {
                let fixture = std::path::PathBuf::from(
                    std::env::var_os("W11TERM_PROFILE_SMOKE_CONFIG")
                        .expect("profile smoke requires an isolated config"),
                );
                assert_eq!(
                    options.profiles_path.canonicalize().unwrap(),
                    fixture.canonicalize().unwrap(),
                    "profile smoke must not edit user profiles"
                );
            }
            context.spawn_background(|_| {
                std::thread::sleep(std::time::Duration::from_secs(1));
                Message::Smoke(0)
            });
        }
        if !moving && let Some(seconds) = options.smoke_seconds {
            context.spawn_background(move |_| {
                std::thread::sleep(std::time::Duration::from_secs(seconds.min(30)));
                Message::CloseWindow
            });
        }
        app
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        let _native = self.keyboard.scope().enter();
        let message = match message {
            // Only the key binding requires a live SSH pane. The menu and palette
            // also let users browse saved snapshots while offline.
            Message::OpenSshHealth(Some(origin))
                if self.paste_origin() == Some(origin)
                    && self.triage_session().is_some_and(|session| {
                        session.health_connection_generation() == Some(origin.connection)
                    }) =>
            {
                Message::Health(health::Action::Open)
            }
            Message::OpenSshHealth(_) => return,
            // Don't let a queued key follow a pane switch, reconnect or newly
            // started transfer. The existing menu can still hide a busy drawer.
            Message::ToggleSftpFiles(Some(origin))
                if self.sftp_document_origin() == Some(origin) =>
            {
                Message::Files(FileAction::Toggle)
            }
            Message::ToggleSftpFiles(_) => return,
            Message::Shortcut(Shortcut::NavigateBack) => {
                self.toolbar_back().unwrap_or(Message::ControlIdle)
            }
            Message::Shortcut(Shortcut::NavigateForward) => {
                self.toolbar_forward().unwrap_or(Message::ControlIdle)
            }
            Message::Shortcut(Shortcut::PaneHistory { forward }) => self
                .pane_history_message(forward)
                .unwrap_or(Message::ControlIdle),
            message => message,
        };
        let health_was_open = self.health.open;
        let previous_filter = self
            .triage
            .keyboard_search()
            .or_else(|| self.health.inventory_filter(self));
        self.reconcile_broadcast();
        if !matches!(
            &message,
            Message::FrameReady(..)
                | Message::RevealSidebarTab(_)
                | Message::Health(..)
                | Message::FolderShare(folder_shares::Action::Panel(..))
                | Message::LocalForward(
                    local_forwards::Action::Panel(..) | local_forwards::Action::ReconcileAutomatic
                )
                | Message::WindowActivation(_)
                | Message::TabTitle(_)
                | Message::Files(..)
                | Message::OfflineSftpCopies(..)
                | Message::SavedFileComparison(..)
                | Message::SavedFolderComparison(..)
                | Message::Keyboard(
                    keyboard_settings::Edit::Text(..) | keyboard_settings::Edit::Filter(..)
                )
                | Message::FilterProfiles(_)
                | Message::Attention(attention::Action::Filter(..))
                | Message::FilterSettings(..)
                | Message::Patterns(
                    pattern_settings::Edit::Name(_) | pattern_settings::Edit::Expression(_)
                )
                | Message::SavedCommands(
                    saved_commands::Edit::Name(_) | saved_commands::Edit::Text(_)
                )
                | Message::PickerQuery(..)
                | Message::FindCounts(..)
                | Message::SavedFind(..)
                | Message::HighlightsReady(..)
                | Message::SavedCommandValues(..)
                | Message::ReviewSavedCommandValues(..)
                | Message::ComposeSavedCommandValues(..)
                | Message::PaletteAvailable(..)
                | Message::RunningCommandsTick(..)
                | Message::PickerFuzzy(..)
                | Message::RunningInterrupt(..)
                | Message::WatchRunningCommand(..)
                | Message::WatchMatchingCommands(..)
                | Message::CopyRunningCommand(..)
                | Message::WindowHistory(..)
                | Message::Draft(..)
                | Message::QuickConnect(
                    quick_connect::Action::Focus(..) | quick_connect::Action::Focused(..)
                )
                | Message::Discovery(
                    session_browser::Action::Query(..)
                        | session_browser::Action::Focus(..)
                        | session_browser::Action::Reveal(..)
                )
                | Message::PaneText(..)
                | Message::HostGroup(host_groups::Action::Tick | host_groups::Action::Edit(..))
                | Message::PickerHover(..)
                | Message::PickerFrame(..)
                | Message::WindowSearchChanged
                | Message::PaneActivityChanged
                | Message::BookmarksRead(..)
                | Message::BookmarkRevealed(..)
                | Message::BookmarkCopied(..)
                | Message::BookmarkLabel(..)
                | Message::SavedManualsRead(..)
                | Message::SavedLogBookmarksRead(..)
                | Message::WorkspaceSearch(..)
                | Message::PaneLayoutsLoaded(..)
                | Message::PickerFocus(..)
                | Message::PickerFocusAfterMenu(..)
                | Message::PaneRatio(..)
                | Message::PaneMeasured(_)
                | Message::DividerPress(..)
                | Message::DividerEnd(..)
                | Message::HoverPane(..)
                | Message::PointerExit(..)
                | Message::Pointer(..)
                | Message::CaptureLost(..)
                | Message::FinalizeCapture(..)
                | Message::VisualBellTick
                | Message::InspectorTick
        ) {
            self.header.borrow_mut().take();
        }
        if matches!(
            &message,
            Message::Control(_)
                | Message::ProfileTestChanged(_)
                | Message::Files(FileAction::Log(
                    _,
                    _,
                    _,
                    file_drawer::log_document::Action::ExportWriting(..)
                ))
                | Message::AttentionChanged
                | Message::FolderAuthority
                | Message::WindowsTextSizeChanged
        ) {
            if let Some(scale) = self
                .text_size
                .as_ref()
                .and_then(text_size::Monitor::take_change)
            {
                self.update_windows_text_size(scale, context);
            }
            let wake = self.inbox.acknowledge_wake();
            if wake.watches_changed {
                self.publish_pane_search_entries();
                self.refresh_window_pane_search(context);
            }
            if wake.activity_changed {
                if !wake.watches_changed {
                    self.refresh_activity_search(context);
                }
                self.notify_activity_searches();
            }
            if wake.flash_taskbar
                && let Some(hwnd) = self.keyboard.hwnd()
            {
                attention::flash_background_window(hwnd);
            }
            self.ring_visual_bells(wake.bells, context);
            // Profile test prompts change the searchable draft label. Refresh
            // those rows after syncing the prompt below.
            if !matches!(message, Message::ProfileTestChanged(_)) {
                self.refresh_open_commands();
            }
            self.watch_control(context);
        }
        let message = match message {
            Message::Control(request) => match self.registry.for_this_window(request) {
                Some(request) => Message::Control(request),
                None => return,
            },
            other => other,
        };
        match message {
            Message::LocalForward(action) => self.forward_action(action, context),
            Message::FolderShare(action) => self.folder_action(action, context),
            Message::FolderRevoke(id, ticket, action) => {
                self.folder_revoke(id, ticket, action, context)
            }
            Message::ForgetVaultPassword(id, ticket, action) => {
                self.forget_vault_password(id, ticket, action, context)
            }
            Message::RestartExited(exit) => self.request_pane_restart(exit, None),
            Message::StopSshAttempt(attempt) => {
                // An open flyout may still hold a token from a previous attempt.
                if let Some(tab) = self.tabs.active()
                    && tab.pending_pane_attempt() == Some(attempt)
                    && let Page::Terminal(live) = &tab.page
                {
                    live.session.events.cancel_ssh_attempt(attempt.token);
                }
                self.refresh_open_commands();
            }
            Message::RetrySshNow(retry) => {
                if let Some(tab) = self.tabs.active()
                    && tab.pending_pane_retry() == Some(retry)
                    && let Page::Terminal(live) = &tab.page
                {
                    live.session.events.retry_ssh_now(retry.token);
                }
                self.refresh_open_commands();
            }
            Message::DisconnectSsh(action) => self.handle_ssh_disconnect(action, context),
            Message::Export(action) => {
                self.handle_text_export(action, context);
                self.refresh_open_commands();
            }
            Message::Recording(action) => {
                self.recording_action(action, context);
                self.refresh_open_commands();
            }
            Message::ScrollVisiblePage(origin, older) => {
                if origin.is_some() && origin == self.paste_origin() {
                    self.keyboard.scroll_visible_page(older);
                }
            }
            Message::ScrollMark(origin, action) => {
                if origin.is_some()
                    && origin == self.paste_origin()
                    && let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.active()
                    && let Some(command) = action.command(&tab.session.frames.load())
                {
                    let _ = tab.session.input.send(command);
                }
            }
            Message::ClearScrollback(pane) => {
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tab_for_pane(pane).and_then(|id| self.tabs.get(id))
                {
                    let _ = tab.session.input.send(Command::ClearScrollback);
                }
            }
            Message::PaneColorScheme(pane, scheme) => {
                let active = self.tabs.active_id().and_then(|id| self.tabs.get_mut(id));
                if pane_colors::apply(active, pane, scheme) {
                    self.refresh_open_commands();
                }
            }
            Message::DismissWindowError => self.window_error = None,
            Message::ShellCheck(pane, action) => self.shell_check_action(pane, action, context),
            Message::PowerShellFolderPicked(result) => self.open_powershell_folder(result, context),
            Message::ProfileShortcutFinished(result) => {
                self.saving_profile_shortcut = false;
                if let Err(error) = result {
                    self.window_error =
                        Some(format!("Couldn’t save the Windows shortcut. {error}"));
                }
            }
            Message::MoveTabToWindow => self.move_tab_window(None, context),
            Message::MovePaneToNewWindow(pane) => {
                if pane.is_some()
                    && self.tabs.active().and_then(AppTab::pane_id) == pane
                    && let Some(source) = self.move_source()
                {
                    self.move_pane_to_window(source, None, context);
                }
            }
            Message::MoveTabToExistingWindow(group, window) => {
                if group.is_some() && self.tabs.active_group_id() == group {
                    self.move_tab_window(Some(window), context);
                }
            }
            Message::MoveAllTerminalTabs(window) => self.move_all_terminal_tabs(window, context),
            Message::DuplicateTabLayout(group, destination) => {
                if self.tabs.active_group_id() == Some(group) {
                    self.duplicate_tab_from_menu(group, destination, context);
                }
            }
            Message::ReopenClosedTab(Some(group)) => {
                if self
                    .closed_tabs
                    .back()
                    .is_some_and(|closed| closed.group == group)
                {
                    self.reopen_closed_tab(group, context);
                }
            }
            Message::ReopenClosedTab(None) => {}
            Message::PickerReopenSeparately(item) => {
                self.reopen_separately(item, context);
            }
            Message::PickerReopenInFolders(item) => self.reopen_in_folders(item, context),
            Message::PickerForgetClosedItem(item) => self.forget_closed_item(item, context),
            Message::ClosedTabWindowFinished(group, token, opened) => {
                self.finish_closed_tab_window(group, &token, opened);
            }
            Message::ReopenClosedPane(Some(id)) => {
                if self
                    .closed_panes
                    .back()
                    .is_some_and(|closed| closed.id == id)
                {
                    self.reopen_closed_pane(id, false, context);
                }
            }
            Message::ReopenClosedPane(None) => {}
            Message::ChooseTabPosition(group) => self.open_tab_positions(group, context),
            Message::PlaceTab(choice) => {
                self.place_tab(choice, context);
            }
            Message::MoveTab(group, direction) => {
                if self.tabs.active_group_id() == Some(group)
                    && self.tabs.move_active_tab(direction)
                {
                    self.sync_selection(context);
                    self.refresh_open_commands();
                }
            }
            Message::SetTabPinned(group, pinned) => {
                if self.active_terminal_group() == Some(group) {
                    self.set_tab_pinned(group, pinned, context);
                }
            }
            Message::TabHeaderMenu(group, pane, label) => {
                self.tab_header_action(group, pane, &label, context)
            }
            Message::SetTabColor(group, color) => {
                if self.active_terminal_group() == Some(group) {
                    self.set_tab_color(group, color);
                }
            }
            Message::CloseTabs(offer) => self.close_tabs_from_offer(offer, context),
            Message::CloseReviewed(review, result) => {
                self.finish_reviewed_close(review, result, context)
            }
            Message::WindowTick => self.window_tick(context),
            Message::WindowTargetsChanged => {
                self.refresh_open_commands();
                self.refresh_window_pane_search(context);
                self.refresh_sibling_history(context);
            }
            Message::WindowSearchChanged => self.refresh_window_search(context),
            Message::PaneActivityChanged => self.refresh_activity_search(context),
            Message::FocusWindowResult(source, target) => {
                self.focus_window_result(source, target, context);
            }
            Message::WindowFocusFailed(error) => self.window_error = Some(error.into()),
            Message::TransferRequest(source, id) => self.accept_transfer(source, id, context),
            Message::TransferReady(id) => self.offer_group(id, context),
            Message::TransferClaim(id) => self.claim_group(id, context),
            Message::TransferDone(id) => self.finish_transfer(id, context),
            Message::TransferCanceled(id) => self.cancel_transfer(id, context),
            Message::TabTitle(action) => self.edit_tab_title(action, context),
            Message::Attention(action) => self.handle_attention(action, context),
            Message::SftpTransfers(action) => self.handle_sftp_transfers(action, context),
            Message::AttentionChanged => self.prepare_reviewed_result(),
            Message::FolderAuthority => {}
            Message::VisualBellTick => self.expire_visual_bells(),
            Message::InspectorTick => {}
            Message::ToggleInspector => {
                self.show_inspector = !self.show_inspector;
                self.sync_inspector();
                self.cancel_frame_tasks();
                self.watch_frames(context);
            }
            Message::PaneTextSize(change) => self.change_pane_text_size(change),
            Message::InspectSshRoute(pane, open) => {
                if let Some(inspector) = self
                    .inspection
                    .as_mut()
                    .filter(|current| current.pane == pane)
                {
                    inspector.set_ssh_expanded(open);
                }
            }
            Message::CopyLastCommand => {
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.active()
                    && let Some(command) = tab.session.frames.load().command_history.back()
                    && let Ok(text) = &command.output
                    && let Err(error) = w11term::clipboard::write(text)
                {
                    log::warn!("Copy last command output: {error:#}");
                }
            }
            Message::CopyShellSetup(setup) => {
                self.export.status = Some(match shell_setup::copy(setup) {
                    Ok(()) => shell_setup::copied_message(setup),
                    Err(error) => format!("Couldn’t copy the shell setup. {error:#}"),
                });
            }
            Message::History(action) => self.handle_history(action, context),
            Message::HostGroup(action) => self.handle_host_group(action, context),
            Message::PaletteChoose(id, action) => self.choose_command(id, action, context),
            Message::PaletteTogglePin(launch) => self.toggle_palette_pin(Some(&launch), context),
            Message::PaletteMovePin(launch, up, pair) => {
                self.move_palette_pin(up, Some((&launch, &pair)), context)
            }
            Message::PaletteEditBinding(launch, action) => {
                self.edit_palette_shortcut(Some((&launch, action)), context)
            }
            Message::PickerTestProfile(launch, id) => {
                self.test_picker_profile(Some((&launch, &id)), context)
            }
            Message::PickerDestination(launch, from, to) => {
                self.change_profile_destination(Some((&launch, from, to)), context)
            }
            Message::PickerProfilePin(launch, id, pinned) => {
                self.toggle_picker_profile_pin(Some((&launch, &id, pinned)), context)
            }
            Message::ToggleSftpPin(launch, id) => {
                self.pin_picker_path(Some((&launch, &id)), context)
            }
            Message::PaletteAvailable(launch, enabled) => {
                self.set_palette_available(Some(&launch), enabled, context);
            }
            Message::PickerQuery(query) => self.filter_picker(query, context),
            Message::FindCounts(action) => self.handle_find_counts(action, context),
            Message::SavedFind(action) => self.handle_saved_find(action, context),
            Message::HighlightsReady(ready) => self.finish_highlights(ready, context),
            Message::SavedCommandValues(ticket, action) => {
                self.edit_saved_command_values(&ticket, action, context)
            }
            Message::ReviewSavedCommandValues(ticket, text) => {
                self.review_saved_values(&ticket, text, context)
            }
            Message::ComposeSavedCommandValues(ticket, text) => {
                self.compose_saved_values(Some((ticket, text)), context)
            }
            Message::OpenRunningCommands => self.open_running_commands(context),
            Message::RunningCommandsTick(launch) => self.refresh_running_commands(&launch),
            Message::PickerFuzzy(launch, enabled) => {
                self.set_picker_fuzzy(&launch, enabled, context);
            }
            Message::RunningInterrupt(action) => {
                self.running_interrupt(action, context);
                self.focus_picker_input(0, context);
            }
            Message::WatchRunningCommand(launch, pane, target, armed) => {
                self.watch_selected_running_command(&launch, pane, target, armed);
            }
            Message::WatchMatchingCommands(batch, arm) => {
                self.watch_matching_commands(&batch, arm, context);
            }
            Message::CopyRunningCommand(launch, pane, target) => {
                self.copy_running_command(&launch, pane, target, context);
            }
            Message::RunningDirectory(action) => self.running_directory_action(action, context),
            Message::WindowHistory(action) => self.window_history_action(action, context),
            Message::Compose(origin) => self.open_command_draft(origin, context),
            Message::Draft(action) => self.edit_command_draft(action, context),
            Message::PaneText(action) => self.pane_text_action(action, context),
            Message::StartRemoteText(request) => self.start_remote_text(request, context),
            Message::FinishRemoteText(request, screen) => {
                self.finish_remote_text(request, screen, context)
            }
            Message::PickerHover(pane) => self.hover_picker(pane, context),
            Message::PickerFrame(pane, generation) => self.picker_frame(pane, generation, context),
            Message::BookmarksRead(launch, entries) => self.bookmarks_received(&launch, entries),
            Message::StartBookmarkRange(request) => self.start_bookmark_range(request, context),
            Message::ClearBookmarkRange(epoch) => self.clear_bookmark_range(epoch, context),
            Message::CopyBookmark(request) => self.copy_bookmark_line(request, context),
            Message::BookmarkCopied(request, result) => {
                self.bookmark_copied(request, result, context)
            }
            Message::BookmarkLabel(action) => self.bookmark_label(action, context),
            Message::BookmarkRevealed(target, accepted) => {
                self.bookmark_revealed(target, accepted, context)
            }
            Message::SavedManualsRead(launch, result) => self.saved_manuals_read(&launch, result),
            Message::SavedLogBookmarksRead(launch, result) => {
                self.saved_log_bookmarks_read(&launch, result)
            }
            Message::WorkspaceSearch(action) => self.workspace_search_action(action, context),
            Message::PaneLayoutsLoaded(result) => self.pane_layouts_loaded(result),
            Message::PickerChoose(pane) => self.choose_picker_pane(pane, context),
            Message::PickerCompare(launch, pair) => {
                self.compare_picker_panes(Some((launch, pair)), context)
            }
            Message::PickerRecoverSsh(launch, target) => {
                self.recover_picker_ssh(&launch, target, context)
            }
            Message::PickerBatch(change) => self.change_picker_batch(change, context),
            Message::StopLineAlerts(request) => self.stop_line_alerts(&request, context),
            Message::PickerReconnectReport(launch, query) => {
                self.toggle_reconnect_report(&launch, query, context)
            }
            Message::RunPickerRecovery(target, permits) => {
                self.run_picker_recovery(target, permits, context)
            }
            Message::PickerCopyAddress(pane, address) => {
                self.copy_picker_address(Some((pane, address)), context)
            }
            Message::PickerCopyTabAddress(target) => self.copy_tab_address(Some(target), context),
            Message::PlacePane(source, target, side) => {
                self.place_pane(source, target, side, context)
            }
            Message::PickerFocus(attempt) => self.focus_picker_input(attempt, context),
            Message::PickerFromMenu(shortcut) => self.open_picker_from_menu(shortcut, context),
            Message::SetTitleFiles(pane, open) => {
                if let Some(Page::Terminal(live)) = self.tabs.active().map(|tab| &tab.page)
                    && live.session.pane_id == pane
                    && (self.active_drawer() == Some(ActiveDrawer::Files)) != open
                {
                    self.file_action(FileAction::Toggle, context);
                }
            }
            Message::PickerFocusAfterMenu(launch) => self.focus_picker_after_menu(&launch),
            Message::Files(action) => self.file_action(action, context),
            Message::OfflineSftpCopies(action) => self.offline_sftp_copies_action(action, context),
            Message::SavedFileComparison(action) => {
                self.saved_file_comparison_action(action, context)
            }
            Message::PaneReaderCaptured(origin, result) => {
                self.finish_pane_reader(origin, result, context);
            }
            Message::PaneTextCaptured(revision, result) => {
                if let Some(message) = self.pane_text.finish(revision, result) {
                    self.export.status = Some(message);
                }
                // The native file dialog can close before its worker posts
                // completion. A reopened palette must also recover on cancel.
                self.refresh_open_commands();
            }
            Message::SavedFolderComparison(action) => {
                self.saved_folder_comparison_action(action, context)
            }
            Message::ResumeFileReview(visit) => self.resume_file_review(visit, context),
            Message::AccessibleSelection(request) => {
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.active_id().and_then(|id| self.tabs.get_mut(id))
                    && tab.session.pane_id == request.pane
                    && tab.prompt_id.is_none()
                    && !tab.find.open
                    && self.switcher.is_none()
                    && self.picker.is_none()
                    && self.hints.borrow().is_none()
                    && self.copy_mode.borrow().is_none()
                {
                    let frame = tab.session.frames.load();
                    if frame.generation == request.generation {
                        *tab.selection.borrow_mut() = request.span.map(|(anchor, end)| {
                            let mut selection = Selection::new(anchor, false, frame.alternate);
                            selection.update(end);
                            selection.active = true;
                            selection.dragging = false;
                            selection.observe(&frame);
                            selection
                        });
                        self.keyboard.set_selection(request.span.is_some());
                        tab.surface.invalidator.invalidate();
                    }
                }
            }
            Message::DeviceAction(remove) => {
                if let Some(id) = self.tabs.active_id()
                    && let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get_mut(id)
                    && !tab.device_busy
                {
                    let result = (|| -> anyhow::Result<_> {
                        let profile = tab
                            .profile_name
                            .as_ref()
                            .and_then(|name| self.catalog.profiles.get(name))
                            .context("Use a saved Rustmush profile")?;
                        anyhow::ensure!(
                            profile.player.rustmush,
                            "Enable Rustmush in this profile first"
                        );
                        let path = profile
                            .player
                            .device_key
                            .as_deref()
                            .cloned()
                            .context("Generate a device key in the connect wizard first")?;
                        anyhow::ensure!(
                            tab.session.frames.load().connection_generation > 0
                                && tab.session.prompts.current().is_none(),
                            "Sign in and reach the game prompt first"
                        );
                        Ok((path, profile.user.clone()))
                    })();
                    match result {
                        Ok((path, user)) => {
                            tab.device_busy = true;
                            tab.device_message = Some(
                                if remove {
                                    "Revoking this device and verifying the server listing…"
                                } else {
                                    "Enrolling this device and verifying its fingerprint…"
                                }
                                .into(),
                            );
                            let input = tab.session.input.clone();
                            self.keyboard.set_target(None);
                            context.spawn_background(move |_| {
                                let result = (|| -> anyhow::Result<String> {
                                    let key = w11term::keys::describe(&path)?;
                                    let fingerprint = key.fingerprint.clone();
                                    tokio::runtime::Builder::new_current_thread()
                                        .enable_all()
                                        .build()?
                                        .block_on(w11term::enroll::run(input, key, user, remove))?;
                                    Ok(fingerprint)
                                })();
                                Message::DeviceDone(
                                    id,
                                    remove,
                                    result.map_err(|e| format!("{e:#}")),
                                )
                            });
                        }
                        Err(error) => tab.device_message = Some(format!("{error:#}")),
                    }
                }
            }
            Message::DeviceDone(id, remove, result) => {
                let active = self.tabs.active_id() == Some(id);
                let mut auth_update = None;
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    tab.device_busy = false;
                    tab.device_message = Some(match result {
                        Ok(fingerprint) => {
                            let result = (|| -> anyhow::Result<()> {
                                let label =
                                    tab.profile_name.as_ref().context("profile was removed")?;
                                let cached = self
                                    .catalog
                                    .profiles
                                    .get_mut(label)
                                    .context("profile was removed")?;
                                let auth = if remove {
                                    Authentication::Password
                                } else {
                                    Authentication::identity(
                                        cached
                                            .player
                                            .device_key
                                            .as_deref()
                                            .context("device key path missing")?,
                                        None,
                                    )
                                };
                                let mut updated = cached.clone();
                                updated.set_authentication(auth.clone());
                                self.store.edit(label, label, &updated, cached)?;
                                *cached = updated;
                                auth_update = Some((label.clone(), auth));
                                Ok(())
                            })();
                            match result {
                                Ok(()) => format!(
                                    "{} · verified {fingerprint}",
                                    if remove {
                                        "Device revoked; future connections use a password"
                                    } else {
                                        "Device enrolled; future connections use its key"
                                    }
                                ),
                                Err(error) => format!(
                                    "Server operation succeeded ({fingerprint}), but saving the profile failed: {error:#}"
                                ),
                            }
                        }
                        Err(error) => error,
                    });
                    if active {
                        self.keyboard.set_target(Some((
                            tab.session.input.clone(),
                            tab.session.frames.clone(),
                            tab.read_only.clone(),
                        )));
                    }
                }
                if let Some((label, auth)) = auth_update {
                    for entry in self.tabs.entries() {
                        if entry.value.ssh_profile_name() == Some(label.as_str())
                            && let Page::Terminal(tab) = &entry.value.page
                        {
                            let _ = tab.session.input.send(Command::Authenticate(auth.clone()));
                        }
                    }
                }
            }
            Message::RestoreWindow(launch_group) => {
                // A delayed startup restore must not resize a different profile's tab.
                if launch_group == self.tabs.active_group_id() {
                    self.restore_window();
                }
            }
            Message::TogglePlayer(field) => {
                if let Some(id) = self.tabs.active_id()
                    && let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get_mut(id)
                {
                    let mut player = tab.session.player.write().unwrap();
                    match field.as_str() {
                        "mute" => player.mute = !player.mute,
                        "game_mode" => player.game_mode = !player.game_mode,
                        "remote_sounds" => {
                            player.remote_sounds = Some(!player.remote_sounds_enabled())
                        }
                        "sync_assets" => player.sync_assets = Some(!player.sync_assets_enabled()),
                        "alternate_scroll" => {
                            player.alternate_scroll = Some(!player.alternate_scroll_enabled())
                        }
                        _ => {}
                    }
                    let preferences = player.clone();
                    drop(player);
                    if let Source::Ssh(options) = &mut tab.source {
                        options.player = preferences.clone();
                    }
                    if let Some(name) = tab
                        .profile_name
                        .clone()
                        .filter(|_| matches!(tab.source, Source::Ssh(_)))
                    {
                        if let Some(cached) = self.catalog.profiles.get_mut(&name) {
                            let mut updated = cached.clone();
                            updated.player = preferences.clone();
                            match self.store.edit(&name, &name, &updated, cached) {
                                Ok(()) => *cached = updated,
                                Err(error) => log::warn!("Saving player preferences: {error:#}"),
                            }
                        }
                        for entry in self.tabs.entries() {
                            if entry.id != id
                                && entry.value.ssh_profile_name() == Some(name.as_str())
                                && let Page::Terminal(other) = &entry.value.page
                            {
                                *other.session.player.write().unwrap() = preferences.clone();
                            }
                        }
                    }
                }
                if let Some(id) = self.tabs.active_id() {
                    self.connection_ui(id);
                }
            }
            Message::HintRevealed(request, result) => self.hint_revealed(request, result),
            Message::ControlIdle => {}
            Message::WatchRejected => {
                if self.watcher_retry.is_none() {
                    let sender = context.sender();
                    match crate::ui_timer::RetryTimer::new(move || {
                        sender.send(Message::RetryWatchers);
                    }) {
                        Ok(timer) => self.watcher_retry = Some(timer),
                        Err(error) => log::error!("Cannot schedule watcher recovery: {error}"),
                    }
                }
            }
            Message::RetryWatchers => {
                if self
                    .control_task
                    .as_ref()
                    .is_none_or(|task| task.status() == ComponentTaskStatus::Rejected)
                {
                    self.watch_control(context);
                }
                self.frame_tasks
                    .retain(|_, task| task.status() != ComponentTaskStatus::Rejected);
                self.watch_frames(context);
                let preview_ready = self.watch_picker_preview(context);
                if preview_ready
                    && self
                        .control_task
                        .as_ref()
                        .is_some_and(|task| task.status() != ComponentTaskStatus::Rejected)
                    && self
                        .frame_tasks
                        .values()
                        .all(|task| task.status() != ComponentTaskStatus::Rejected)
                {
                    self.watcher_retry = None;
                }
            }
            Message::Control(w11term::control::UiRequest::ListSshGroups { reply }) => {
                if !reply.is_closed() {
                    let _ = reply.send(Ok(self.control_ssh_groups()));
                }
            }
            Message::Control(w11term::control::UiRequest::SshHealthHistory {
                pane,
                connection_generation,
                output_file,
                reply,
            }) => self.control_ssh_health_history(
                pane,
                connection_generation,
                output_file,
                reply,
                context,
            ),
            Message::Control(w11term::control::UiRequest::SshHealthRecording {
                pane,
                generation,
                recording,
                output_file,
                freeze_history,
                reply,
            }) => self.control_ssh_health_recording(
                flame_graph::Connection { pane, generation },
                recording,
                output_file,
                freeze_history,
                reply,
                context,
            ),
            Message::Control(w11term::control::UiRequest::ListSftpTransfers { pane, reply }) => {
                if !reply.is_closed() {
                    let _ = reply.send(Ok(self.control_sftp_transfers(pane)));
                }
            }
            Message::Control(w11term::control::UiRequest::CancelSftpTransfer {
                transfer_id,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_cancel_sftp_transfer(transfer_id);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::LocalForward {
                pane,
                connection_generation,
                operation,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result =
                        self.control_local_forward(pane, connection_generation, operation, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::OpenSshGroup { name, reply }) => {
                if !reply.is_closed() {
                    let result = self.control_open_saved_host_group(&name, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::OpenSshGroupHealthProfiles {
                launch,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_open_group_health_profiles(*launch, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::ListSavedSshGroups { reply }) => {
                if !reply.is_closed() {
                    let result = self.control_list_saved_host_groups();
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::GetSshGroupRoster {
                tab_id,
                readiness,
                reply,
            }) => {
                if !reply.is_closed() {
                    let waiting = readiness.is_some();
                    self.control_ssh_group_roster(tab_id, readiness, reply);
                    if waiting {
                        self.update_host_group_timer(context);
                    }
                }
            }
            Message::Control(w11term::control::UiRequest::PrepareSshGroupFileSnapshot {
                tab_id,
                path,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_group_file_snapshot(tab_id, path));
                }
            }
            Message::Control(w11term::control::UiRequest::GetSftpDeploymentRoster {
                tab_id,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_sftp_deployment_roster(tab_id));
                }
            }
            Message::Control(w11term::control::UiRequest::GetSshGroupHealthPlan {
                tab_id,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_group_health_plan(tab_id));
                }
            }
            Message::Control(
                w11term::control::UiRequest::GetRetainedSshGroupHealthRolloutSetup {
                    tab_id,
                    reply,
                },
            ) => {
                if !reply.is_closed() {
                    let result = self.control_retained_group_rollout(tab_id);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::GetSshGroupRun {
                tab_id,
                run_id,
                wait_for,
                reply,
            }) => {
                if !reply.is_closed() {
                    self.control_ssh_group_run(tab_id, run_id, wait_for, reply);
                    if wait_for.is_some() {
                        self.update_host_group_timer(context);
                    }
                }
            }
            Message::Control(w11term::control::UiRequest::GetSshGroupRetryPlan {
                tab_id,
                run_id,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_ssh_group_retry_plan(tab_id, run_id));
                }
            }
            Message::Control(w11term::control::UiRequest::RetrySshGroupRun {
                tab_id,
                run_id,
                pane_ids,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_retry_ssh_group_run(tab_id, run_id, &pane_ids));
                    self.update_host_group_timer(context);
                }
            }
            Message::Control(w11term::control::UiRequest::SshGroupQueue {
                tab_id,
                run_id,
                action,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_ssh_group_queue(tab_id, run_id, action));
                    self.update_host_group_timer(context);
                }
            }
            Message::Control(w11term::control::UiRequest::InterruptSshGroupCommand {
                tab_id,
                run_id,
                pane_id,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ = reply
                        .send(self.control_interrupt_ssh_group_command(tab_id, run_id, pane_id));
                    self.update_host_group_timer(context);
                }
            }
            Message::Control(w11term::control::UiRequest::CaptureSshGroupReport {
                tab_id,
                run_id,
                format,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ =
                        reply.send(self.control_capture_ssh_group_report(tab_id, run_id, format));
                }
            }
            Message::Control(w11term::control::UiRequest::SubmitSshGroupCommand {
                tab_id,
                pane_ids,
                command,
                options,
                reply,
            }) => {
                if !reply.is_closed() {
                    self.control_submit_ssh_group_command(
                        tab_id, &pane_ids, command, *options, reply, context,
                    );
                }
            }
            Message::Control(w11term::control::UiRequest::ReadSshGroupOutput {
                tab_id,
                run_id,
                pane,
                follow,
                reply,
            }) => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_ssh_group_output(tab_id, run_id, pane, follow));
                }
            }
            Message::Control(w11term::control::UiRequest::Open {
                profile,
                directory,
                cols,
                rows,
                activate,
                reply,
            }) => {
                if reply.is_closed() {
                    return;
                }
                self.refresh_profiles();
                let result = (|| -> anyhow::Result<serde_json::Value> {
                    let source = self.catalog.launch_source(&profile, directory)?;
                    let metrics = self.metrics.get();
                    let explicit_grid = cols.is_some() || rows.is_some();
                    anyhow::ensure!(
                        !activate || !explicit_grid || !self.windows.borrow().drop_down(),
                        "Exit drop-down mode before opening an active tab with a different grid"
                    );
                    anyhow::ensure!(
                        !activate || !explicit_grid || !self.windows.borrow().fullscreen(),
                        "Exit fullscreen before opening an active tab with a different grid; background open is available"
                    );
                    let cols = cols.unwrap_or(metrics.cols.max(1));
                    let rows = rows.unwrap_or(metrics.rows.max(1));
                    let size = TerminalSize {
                        cols,
                        rows,
                        pixel_width: (cols as f32 * metrics.cell_width * metrics.scale).round()
                            as usize,
                        pixel_height: (rows as f32 * metrics.cell_height * metrics.scale).round()
                            as usize,
                        dpi: (96.0 * metrics.scale).round() as u32,
                    };
                    let tab = live_tab_sized(
                        profile.clone(),
                        source,
                        size,
                        self.appearance.read().unwrap().pane_preferences(),
                        None,
                        None,
                    )
                    .with_profile(Some(profile));
                    let pane = tab.pane_id().expect("new terminal has a pane ID");
                    let (_, active) = self.insert_control_tab(
                        tab,
                        activate,
                        explicit_grid.then_some((cols, rows)),
                        context,
                    );
                    Ok(serde_json::json!({
                        "pane": pane,
                        "window_id": self.registry.window_id(),
                        "cols": cols,
                        "rows": rows,
                        "active": active,
                    }))
                })();
                let _ = reply.send(result.map_err(|e| format!("{e:#}")));
            }
            Message::Control(w11term::control::UiRequest::SaveWorkspace { name, reply }) => {
                if !reply.is_closed() {
                    let result = self.control_save_workspace(&name);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::CheckWorkspaceProfiles {
                names,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = if names.is_empty() {
                        Ok(Vec::new())
                    } else {
                        self.store.load().map(|profiles| {
                            names
                                .into_iter()
                                .filter(|name| !profiles.contains_key(name))
                                .collect()
                        })
                    };
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::RepairWorkspace {
                name,
                replacements,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_repair_workspace(&name, &replacements);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::TabOrder { order, reply }) => {
                if !reply.is_closed() {
                    let result = self.control_tab_order(order, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::OpenDiagnostic { launch, reply }) => {
                self.control_open_diagnostic(launch, reply, context);
            }
            Message::Control(w11term::control::UiRequest::OpenCommandReference {
                query,
                platform,
                reply,
            }) => {
                self.control_open_reference(query, platform, reply, context);
            }
            Message::Control(w11term::control::UiRequest::TabAppearance {
                tab_id,
                change,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_tab_appearance(tab_id, change, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::OpenWorkspace {
                name,
                selection,
                activate,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_open_workspace(&name, selection, activate, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::ListProfiles { reply }) => {
                if !reply.is_closed() {
                    let result = self.control_list_profiles();
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::OpenProfileWindow {
                profile,
                window_name,
                directory,
                grid,
                reply,
            }) => {
                if !reply.is_closed() {
                    self.control_open_profile_window(
                        profile,
                        window_name,
                        directory,
                        grid,
                        reply,
                        context,
                    );
                }
            }
            Message::Control(w11term::control::UiRequest::OpenWorkspaceWindow {
                name,
                selection,
                window_name,
                reply,
            }) => {
                if !reply.is_closed() {
                    self.control_open_workspace_window(
                        name,
                        selection,
                        window_name,
                        reply,
                        context,
                    );
                }
            }
            Message::Control(w11term::control::UiRequest::ClosePane { pane, reply }) => {
                if !reply.is_closed() {
                    let result = self.control_close_pane(pane, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::OpenSshShell {
                pane,
                connection_generation,
                directory,
                axis,
                activate,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_open_ssh_shell(
                        pane,
                        connection_generation,
                        directory,
                        axis,
                        activate,
                        context,
                    );
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::SplitPane {
                pane,
                profile,
                directory,
                axis,
                activate,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result =
                        self.control_split_pane(pane, profile, directory, axis, activate, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::MovePane {
                pane,
                target_pane,
                direction,
                activate,
                reply,
            }) => {
                if !reply.is_closed() {
                    self.control_move_pane(pane, target_pane, direction, activate, reply, context);
                }
            }
            Message::Control(w11term::control::UiRequest::MoveTab {
                pane,
                window_name,
                window_id,
                activate,
                reply,
            }) => {
                if !reply.is_closed() {
                    self.control_move_tab(pane, window_id, window_name, activate, reply, context);
                }
            }
            Message::Control(w11term::control::UiRequest::SelectPaneView { pane, zoom, reply }) => {
                if !reply.is_closed() {
                    let result = self.control_select_pane_view(pane, zoom, context);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::GetTabLayout { pane, reply }) => {
                if !reply.is_closed() {
                    let result = self.control_tab_layout(pane);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::RenameWindow { name, reply }) => {
                if !reply.is_closed() {
                    let result = self.control_rename_window(name);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::RenameTab {
                tab_id,
                name,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_rename_tab(tab_id, name);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::RenamePane { pane, name, reply }) => {
                if !reply.is_closed() {
                    let result = self.control_rename_pane(pane, name);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::CopyTabLayout {
                pane,
                layout_revision,
                source_pane,
                source_layout_revision,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_copy_tab_layout(
                        pane,
                        layout_revision,
                        source_pane,
                        source_layout_revision,
                    );
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::ApplyWorkspaceLayout {
                pane,
                layout_revision,
                name,
                tab_index,
                dividers,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_apply_workspace_layout(
                        pane,
                        layout_revision,
                        &name,
                        tab_index,
                        &dividers,
                    );
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::RestorePaneLayout {
                pane,
                layout_revision,
                direction,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_restore_pane_layout(pane, direction, layout_revision);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::ArrangePanes {
                pane,
                layout,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_arrange_panes(pane, layout);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::ResizeSplit {
                pane,
                target_pane,
                percent,
                reply,
            }) => {
                if !reply.is_closed() {
                    let result = self.control_resize_split(pane, target_pane, percent);
                    let _ = reply.send(result.map_err(|error| format!("{error:#}")));
                }
            }
            Message::Control(w11term::control::UiRequest::Resize {
                pane,
                cols,
                rows,
                reply,
            }) => self.control_resize(pane, cols, rows, reply, context),
            Message::ControlResizeDone(completion) => completion.observe(self, context),
            Message::PromptEdit(id, prompt, index, value) => {
                if let Some((_, login)) = self.login_for(id, prompt)
                    && value.len() <= 4096
                    && let Some(answer) = login.answers.get_mut(index)
                {
                    *answer = zeroize::Zeroizing::new(value);
                }
            }
            Message::PromptRememberSshKey(id, prompt, remember) => {
                if let Some((_, login)) = self.login_for(id, prompt) {
                    login.remember_ssh_key = remember;
                }
            }
            Message::PromptReply(id, prompt, result) => {
                if let Some((prompts, login)) = self.login_for(id, prompt) {
                    let question = prompts.current();
                    let answer = if result == ContentDialogResult::Primary {
                        match question.map(|p| p.question) {
                            Some(w11term::prompts::Question::HostKey { .. }) => {
                                w11term::prompts::Answer::Trust(true)
                            }
                            Some(w11term::prompts::Question::IdentityPassphrase { .. }) => {
                                login.answers.pop().map_or(
                                    w11term::prompts::Answer::Cancel,
                                    |passphrase| w11term::prompts::Answer::IdentityPassphrase {
                                        passphrase,
                                        remember: login.remember_ssh_key,
                                    },
                                )
                            }
                            Some(w11term::prompts::Question::Authentication { .. }) => {
                                w11term::prompts::Answer::Authentication(std::mem::take(
                                    &mut login.answers,
                                ))
                            }
                            None => w11term::prompts::Answer::Cancel,
                        }
                    } else {
                        w11term::prompts::Answer::Cancel
                    };
                    let _ = prompts.answer(prompt, answer);
                    login.answers.clear();
                    login.remember_ssh_key = false;
                }
            }
            Message::GenerateKey(id) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                    && !draft.generating
                {
                    draft.generating = true;
                    draft.clear_feedback();
                    let name = draft.name.clone();
                    context.spawn_background(move |_| {
                        Message::KeyGenerated(
                            id,
                            w11term::keys::generate(&name).map_err(|e| format!("{e:#}")),
                        )
                    });
                }
            }
            Message::KeyGenerated(id, result) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    draft.generating = false;
                    match result {
                        Ok(key) => {
                            draft.identity = key.path.to_string_lossy().into_owned();
                            draft.certificate.clear();
                            draft.player.device_key = Some(Box::new(key.path.clone()));
                            draft.saved = false;
                            draft.authentication = if draft.player.rustmush { 3 } else { 1 };
                            if let Err(e) = w11term::clipboard::write(&key.public_line) {
                                draft.error =
                                    Some(format!("Public key generated; clipboard: {e:#}"));
                            }
                            draft.device = Some(key);
                        }
                        Err(e) => draft.error = Some(e),
                    }
                }
            }
            Message::CopyPublicKey(id) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get(id)
                    && let Some(key) = &draft.device
                    && let Err(e) = w11term::clipboard::write(&key.public_line)
                {
                    log::warn!("Copying public key: {e:#}");
                }
            }
            Message::DraftPlayer(id, field, value) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    let before = draft.player.clone();
                    match field.as_str() {
                        "rustmush" => {
                            let changed = draft.player.rustmush != value;
                            draft.player.rustmush = value;
                            if value && changed {
                                draft.player.game_mode = true;
                                draft.authentication = 3;
                            }
                        }
                        "game_mode" => draft.player.game_mode = value,
                        "alternate_scroll" => {
                            // Native property reconciliation can emit the same
                            // value; that must not turn automatic policy into an override.
                            if draft.player.alternate_scroll_enabled() != value {
                                draft.player.alternate_scroll = Some(value);
                            }
                        }
                        "remote_sounds" => {
                            if draft.player.remote_sounds_enabled() != value {
                                draft.player.remote_sounds = Some(value);
                            }
                        }
                        "sync_assets" => {
                            if draft.player.sync_assets_enabled() != value {
                                draft.player.sync_assets = Some(value);
                            }
                        }
                        "reconnect" => draft.player.reconnect = value,
                        "notify_on_disconnect" => draft.player.notify_on_disconnect = value,
                        "mute" => draft.player.mute = value,
                        _ => {}
                    }
                    if draft.player != before {
                        draft.saved = false;
                        draft.clear_feedback();
                    }
                }
            }
            Message::Durability(action) => self.durability_action(action),
            Message::Discovery(action) => self.discovery_action(action, context),
            #[cfg(feature = "ui-smoke")]
            Message::Smoke(step) => self.smoke_step(step, context),
            Message::FrameReady(id, epoch) => {
                if self.tabs.visible(id) && self.watch_epoch == epoch {
                    self.frame_tasks.remove(&id);
                    let active = self.tabs.active_id() == Some(id);
                    let mut pane_actions_changed = false;
                    let mut discovery_changed = false;
                    let mut focus_session_search = false;
                    if let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get_mut(id)
                    {
                        if let Some(inspector) = &mut self.inspection
                            && inspector.pane == tab.session.pane_id
                        {
                            inspector.refresh(tab.session.frames.inspection());
                            inspector.sync_running_timer(context);
                        }
                        let frame = tab.session.frames.load();
                        if frame.generation == tab.observed_frame {
                            self.watch_frames(context);
                            return;
                        }
                        tab.observed_frame = frame.generation;
                        tab.find.highlights.observe(frame.connection_generation);
                        if let Some(inspector) = &mut self.inspection
                            && inspector.pane == tab.session.pane_id
                        {
                            inspector.refresh_pointer(
                                tab.surface.metrics.get(),
                                &frame,
                                self.appearance.read().unwrap().interaction.detect_urls,
                            );
                        }
                        tab.error = None;
                        tab.observe_file_connection(frame.connection_generation, active);
                        if active {
                            tab.follow_shell_directory(&frame, context);
                        }
                        let unavailable = frame.copy_output_unavailable();
                        let jumps = [true, false]
                            .map(|older| frame.adjacent_failed_command(older).is_some());
                        if tab.failed_command_jumps != jumps {
                            tab.failed_command_jumps = jumps;
                            pane_actions_changed |= active;
                        }
                        let bookmarks = [
                            frame.bookmark_target().is_some(),
                            frame.adjacent_bookmark(true).is_some(),
                            frame.adjacent_bookmark(false).is_some(),
                            !frame.scrollback_bookmarks.is_empty(),
                        ];
                        if tab.bookmark_actions != bookmarks {
                            tab.bookmark_actions = bookmarks;
                            pane_actions_changed |= active;
                        }
                        if self.picker.as_ref().is_some_and(|picker| {
                            picker.bookmark_results_expired(tab.session.pane_id, &frame)
                        }) {
                            pane_actions_changed = true;
                        }
                        let can_clear = !frame.alternate
                            && (frame.scroll_offset > 0
                                || frame.first_stable_row > frame.oldest_stable_row);
                        let report = frame.reported_directory.as_ref().filter(|_| {
                            tab.can_report_split_directory(frame.connection_generation)
                        });
                        if tab.forwards.connection_changed()
                            || (active && tab.connection_generation != frame.connection_generation)
                            || tab.can_clear_scrollback != can_clear
                            || tab.split_directory_report.as_ref() != report
                        {
                            tab.can_clear_scrollback = can_clear;
                            tab.split_directory_report = report.cloned();
                            if active {
                                self.header.borrow_mut().take();
                                pane_actions_changed = true;
                            }
                        }
                        if tab.copy_output_unavailable != unavailable {
                            tab.copy_output_unavailable = unavailable;
                            self.header.borrow_mut().take();
                        }
                        let phase = tab.session.durable_state().map(|s| s.phase);
                        focus_session_search = tab.discovery.is_some()
                            && phase.is_some_and(|p| p.is_browser())
                            && (tab.prompt_id.is_some() && frame.prompt.is_none()
                                || tab.durable_phase.is_some_and(|p| !p.is_browser()));
                        if tab.durable_phase != phase {
                            discovery_changed = tab.discovery.is_some();
                            tab.durable_phase = phase;
                            tab.confirm_end = false;
                            self.header.borrow_mut().take();
                            pane_actions_changed |= active;
                        }
                    }
                    if active {
                        // A durable session browser can become the live shell in place.
                        if discovery_changed {
                            self.tabs.record_pane_focus(AppTab::visited_terminal);
                        }
                        self.refresh_copy_mode(id, context);
                        self.connection_ui(id);
                        if focus_session_search {
                            self.discovery_action(session_browser::Action::Focus(id, 0), context);
                        }
                    }
                    if pane_actions_changed || discovery_changed {
                        self.refresh_open_commands();
                    }
                    if let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get_mut(id)
                    {
                        let frame = tab.session.frames.load();
                        if tab.reconcile_selection(&frame) && active {
                            self.keyboard.set_selection(false);
                            self.header.borrow_mut().take();
                        }
                        if let Some(selection) =
                            tab.selection.borrow_mut().as_mut().filter(|s| s.dragging)
                        {
                            selection.observe(&frame);
                            if tab.scroll_direction != 0 {
                                let row = if tab.scroll_direction > 0 {
                                    frame.first_stable_row
                                } else {
                                    frame.first_stable_row
                                        + frame.rows.len().saturating_sub(1) as isize
                                };
                                selection.scroll_drag_to(&frame, row);
                            }
                        }
                        if self.hints.borrow().as_ref().is_none_or(|h| h.pane != id) {
                            tab.surface.invalidator.invalidate();
                        }
                    }
                    self.watch_frames(context);
                }
            }
            Message::RequestWindowClose => self.close_user_window(context),
            Message::CloseWindow => self.close_window_now(context),
            Message::PaneFocus(id) => self.focus_pane(id, context),
            Message::ScrollbackJump(id, offered, jump) => {
                self.jump_in_scrollback(id, offered, jump)
            }
            Message::JumpToCommandContext(id, target) => {
                if self.tabs.visible(id)
                    && let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get(id)
                {
                    let _ = tab.session.input.send(Command::JumpViewport(target));
                    self.focus_pane(id, context);
                }
            }
            Message::FocusPreviousPane(target) => {
                if target.is_current(&self.tabs) {
                    self.focus_previous_pane(target, context);
                }
            }
            Message::FollowPaneHistory(target) => {
                let changing_tab = self.tabs.active_group_id() != self.tabs.group_id(target.id());
                if self.can_open_window_dialog()
                    && self
                        .tabs
                        .follow_pane_history(target, AppTab::visited_terminal)
                {
                    if changing_tab {
                        self.sync_selection(context);
                    }
                    self.activate(context);
                }
            }
            Message::BroadcastTyping(action) => self.apply_broadcast(action),
            Message::SetPaneReadOnly(enabled) => {
                if enabled && self.broadcast_typing.is_some() {
                    self.stop_broadcast();
                }
                if let Some(id) = self.tabs.active_id()
                    && let Some(AppTab {
                        page: Page::Terminal(live),
                        ..
                    }) = self.tabs.get_mut(id)
                    && matches!(live.source, Source::Ssh(_) | Source::Local(_))
                {
                    KeyboardBridge::set_read_only(&live.session.input, &live.read_only, enabled);
                    live.remote_mouse = RemoteMouse::default();
                    live.surface.invalidator.invalidate();
                    self.publish_panes();
                }
            }
            Message::PaneRatio(epoch, path, ratio) => {
                let changed =
                    self.dividers
                        .borrow_mut()
                        .resize(&mut self.tabs, epoch, &path, ratio);
                if changed
                    && self
                        .caret_menu_binding
                        .borrow()
                        .as_ref()
                        .is_some_and(|menu| menu.arrangement != self.pane_arrangement())
                {
                    // A drag can change which leaf has the longest shared edge.
                    self.header.borrow_mut().take();
                }
            }
            Message::PaneNeighbor(direction) => {
                if self.tabs.focus_neighbor(direction) {
                    self.activate(context);
                }
            }
            Message::SwapPanes(target) => {
                if self.incoming.is_none()
                    && self.outgoing.is_none()
                    && self.tabs.swap_panes(target)
                {
                    self.finish_pane_swap(target.panes());
                }
            }
            Message::SplitAuto(target) => {
                if let Some(axis) = self.auto_split_axis(target) {
                    self.split_pane(axis, None, context);
                }
            }
            Message::RotateSplit(target) => {
                if self.incoming.is_none()
                    && self.outgoing.is_none()
                    && self.rotation_fits()
                    && let Some(panes) = self.tabs.rotate_split(target)
                {
                    self.rotation_hover = if self.overlay_visible.get() {
                        None
                    } else {
                        self.capture_rotation_hover(&panes)
                    };
                    for &id in &panes {
                        self.keyboard.leave_pane(id);
                    }
                    self.panes_rearranged(panes);
                }
            }
            Message::BalancePanes(target, preset) => {
                if self.incoming.is_none()
                    && self.outgoing.is_none()
                    && let Some(plan) = self.measure_balance(&target, preset)
                {
                    self.apply_pane_plan(plan);
                }
            }
            Message::ChoosePaneLayout(target) => self.choose_pane_layout(target, context),
            Message::RestorePaneLayout(target) => {
                if self.incoming.is_none()
                    && self.outgoing.is_none()
                    && let Some(plan) = self.measure_restore(&target)
                {
                    self.apply_pane_plan(plan);
                }
            }
            Message::ZoomPane => {
                if self.tabs.toggle_zoom() {
                    self.activate(context);
                }
            }
            Message::MovePaneToTab => {
                if self.tabs.move_active_to_new_tab() {
                    self.sync_selection(context);
                    self.activate(context);
                }
            }
            Message::ClosePane => {
                if let Some(id) = self.tabs.active_id() {
                    self.close_user_pane(id, context);
                }
            }
            Message::SplitPane(axis, profile) => self.split_pane(axis, profile, context),
            Message::OpenInDirectory(destination, origin) => {
                self.open_in_directory(destination, origin, context)
            }
            Message::OpenOnSshConnection(destination, origin) => {
                self.open_on_ssh_connection(destination, origin, None, context);
            }
            Message::OpenExplorer(origin) => self.open_explorer(origin, context),
            Message::SaveFolderShortcut(origin) => {
                if let Some((name, path)) = self.profile_folder(&origin) {
                    self.save_profile_shortcut(name.into(), Some(path.into()), context);
                }
            }
            Message::DuplicateProfileInFolder(origin) => {
                self.duplicate_profile_in_folder(origin, context);
            }
            Message::CopyCurrentDirectory(origin) => self.copy_current_directory(origin, context),
            Message::DirectoryCopyReady(request, result) => {
                self.finish_directory_copy(request, result)
            }
            Message::ExplorerOpened(Err(error)) => {
                self.window_error = Some(format!("Couldn’t open File Explorer. {error}"));
            }
            Message::ExplorerOpened(Ok(())) => {}
            Message::SyncSelection(epoch) => {
                if self.selection_epoch == epoch {
                    self.selection_pending = false;
                }
            }
            Message::Select(Some(index), epoch, pending) => {
                if pending || self.selection_pending || epoch != self.selection_epoch {
                    return;
                }
                if let Some(id) = self.tabs.headers().get(index).map(|t| t.id)
                    && self.tabs.active_id() != Some(id)
                {
                    self.tabs.select(id);
                    self.activate(context);
                }
            }
            Message::Select(None, _, _) => {}
            Message::CloseTab(id) => {
                if let Ok(id) = id.parse() {
                    self.close_user_tab(id, context);
                }
            }
            Message::SetupForm(id, action) => self.setup_form_action(id, action, context),
            Message::CancelConnectionForm(id) => {
                // Cancel is an explicit discard. An old callback must never close
                // a terminal that has since replaced the form after connecting.
                if self.tabs.active_id() == Some(id)
                    && self.close_review.is_none()
                    && !self.active_tab_is_pinned()
                {
                    match self.tabs.active().map(|t| &t.page) {
                        Some(Page::NewProfile(form)) if form.saved => {
                            self.close_user_tab(id, context)
                        }
                        Some(
                            Page::NewProfile(_) | Page::QuickConnect(_) | Page::LocalProfile(_),
                        ) => self.close_tab(id, context),
                        _ => {}
                    }
                }
            }
            Message::Reorder(order, selected, epoch) => {
                // A delayed drag event belongs to the header order it was rendered with.
                if self.selection_pending || epoch != self.selection_epoch {
                    return;
                }
                if let Some(ids) = order
                    .iter()
                    .map(|id| id.parse().ok())
                    .collect::<Option<Vec<_>>>()
                    && self.tabs.reorder(&ids)
                {
                    let changed = self.tabs.active_id() != selected;
                    if let Some(id) = selected {
                        self.tabs.select(id);
                    }
                    self.sync_selection(context);
                    if changed {
                        self.activate(context);
                    } else {
                        self.refresh_open_commands();
                    }
                }
            }
            Message::Shortcut(shortcut) => match shortcut {
                Shortcut::SessionSearch(id, listing, query, key) => {
                    self.session_search_key(id, listing, query, key)
                }
                Shortcut::SubmitHealthLog(id, navigation) => {
                    self.submit_health_log(id, navigation, context)
                }
                Shortcut::AnalysisSearch(target, key) => {
                    self.analysis_search_key(target, key);
                    self.sync_analysis_search();
                }
                Shortcut::StepFileChanges(id, forward) => {
                    self.step_file_changes(id, forward, context)
                }
                Shortcut::StepTriageSearch(id, forward) => {
                    self.triage.search_key(id, Some(forward))
                }
                Shortcut::CloseTriageSearch(id) => self.triage.search_key(id, None),
                Shortcut::StepFilePreview(pane, generation, serial, forward) => self.file_action(
                    FileAction::MovePreviewMatch(pane, generation, serial, forward),
                    context,
                ),
                Shortcut::SubmitFileLog(pane, generation, serial, navigation) => self.file_action(
                    FileAction::Log(
                        pane,
                        generation,
                        serial,
                        file_drawer::log_document::Action::Submit(navigation),
                    ),
                    context,
                ),
                Shortcut::SubmitLogComparison(id, grouping) => {
                    self.submit_log_comparison(id, grouping, context)
                }
                Shortcut::SubmitFileSearch(pane, generation, serial) => self.file_action(
                    FileAction::Search(pane, generation, file_drawer::find::Action::Run(serial)),
                    context,
                ),
                Shortcut::CloseFileSearch(pane, generation, serial) => self.file_action(
                    FileAction::Search(pane, generation, file_drawer::find::Action::Back(serial)),
                    context,
                ),
                Shortcut::CommandPalette => self.open_command_palette(context),
                Shortcut::PanePicker => self.open_picker("", context),
                Shortcut::FindPaneActivity => self.open_picker("has:status ", context),
                Shortcut::FindWaitingPanes => self.open_picker("is:waiting ", context),
                Shortcut::FindUnreadPanes => self.open_picker("is:unread ", context),
                Shortcut::ManageLineAlerts => self.open_picker("is:line-watch ", context),
                Shortcut::FindRecentPanes => self.open_picker("is:recent ", context),
                Shortcut::FindSshConnections => self.open_picker("ssh:all ", context),
                Shortcut::FindOfflineSsh => self.open_picker("ssh:offline ", context),
                Shortcut::FindSshPrompts => self.open_picker("ssh:prompt ", context),
                Shortcut::FindTab => self.open_tab_search("", context),
                Shortcut::FindTabActivity => self.open_tab_search("has:status ", context),
                Shortcut::RenameWindow => {
                    self.edit_tab_title(tab_title::Action::ShowWindow, context)
                }
                Shortcut::FindWindow => self.open_window_picker(context),
                Shortcut::FindWorkspace => self.open_workspace_search(context),
                Shortcut::FindUnsavedDrafts => self.find_unsaved_drafts(context),
                Shortcut::FindAlert => self.open_alert_search(context),
                Shortcut::FindRecentAddress => self.open_recent_address_search(context),
                Shortcut::FindMatchingProfiles => self.find_matching_profiles(None, context),
                Shortcut::QuickConnect => self.open_quick_connect(context),
                Shortcut::NewProfile => self.open_blank_profile(false, context),
                Shortcut::TestConnection(editor) => {
                    if let Some(id) = editor
                        && self.picker.is_none()
                    {
                        self.start_profile_test(id, context);
                    }
                }
                Shortcut::FindProfile => {
                    self.start_profile_search(command_palette::ProfileDestination::Tab, context)
                }
                Shortcut::OpenProfileInNewWindow => {
                    self.start_profile_search(command_palette::ProfileDestination::Window, context)
                }
                Shortcut::FindProfileSplit(axis) => self.open_split_profile_search(axis, context),
                Shortcut::FindClosedTab => self.open_closed_tab_search(context),
                Shortcut::FindClosedPane => self.open_closed_pane_search(context),
                Shortcut::FindCommandHistory => self.open_window_command_history(context),
                Shortcut::ComposeCommand => self.open_command_draft(self.paste_origin(), context),
                Shortcut::InsertDraft(epoch) => self.request_draft_insert(epoch, context),
                Shortcut::ReviewDraft(epoch) => self.request_draft_review(epoch, context),
                Shortcut::HideDraft(epoch) => self.hide_command_draft(epoch, context),
                Shortcut::FindWindowBookmarks | Shortcut::FindBookmark => {
                    if self.can_open_window_dialog() && self.picker.is_none() {
                        if shortcut == Shortcut::FindWindowBookmarks {
                            self.open_bookmark_search(
                                command_palette::BookmarkScope::Window,
                                context,
                            );
                        } else if let Some(origin) = self.paste_origin()
                            && let Some(Page::Terminal(live)) =
                                self.tabs.active().map(|tab| &tab.page)
                            && let Some(screen) = live.session.frames.load().bookmark_screen()
                        {
                            self.open_bookmark_search(
                                command_palette::BookmarkScope::Pane(origin, screen),
                                context,
                            );
                        }
                    }
                    if self.picker.is_none() {
                        self.keyboard.set_picker(None);
                    }
                }
                Shortcut::FindAllPanes => self.open_text_picker(context),
                Shortcut::MovePaneToExistingTab => self.open_move_picker(context),
                Shortcut::PickerPlace(side) => {
                    if let Some((source, target)) =
                        self.picker.as_ref().and_then(|picker| picker.placement())
                    {
                        self.place_pane(source, target, side, context);
                    }
                }
                Shortcut::CopyMode => {
                    self.open_copy_mode(true);
                }
                Shortcut::SelectAll => self.select_all(self.paste_origin(), context),
                // Keyboard and menu dispatch bind these actions to the original pane.
                Shortcut::CopyOneLine
                | Shortcut::SshHealth
                | Shortcut::SftpFiles
                | Shortcut::CopySelectionMarkdown
                | Shortcut::CopyPaneText(_)
                | Shortcut::PasteOneLine
                | Shortcut::ClearScrollback
                | Shortcut::ScrollMark(_)
                | Shortcut::ScrollVisiblePage(_)
                | Shortcut::CommandInView(..) => {}
                Shortcut::CopyKey(key) => self.copy_key(key, context),
                Shortcut::KeyboardHints => self.open_hints(),
                Shortcut::HintKey(key, mods) => self.hint_key(key, mods, context),
                Shortcut::HintFind { all_panes } => self.find_hint(all_panes, context),
                Shortcut::PickerFillSavedCommand => {
                    self.accept_picker(pane_picker::CommandAction::FillSavedCommand, context)
                }
                Shortcut::PickerReviewSavedCommand => {
                    self.accept_picker(pane_picker::CommandAction::ReviewSavedCommand, context)
                }
                Shortcut::PickerComposeSavedCommand => {
                    self.accept_picker(pane_picker::CommandAction::ComposeSavedCommand, context)
                }
                Shortcut::PickerComposeSavedValues => self.compose_saved_values(None, context),
                Shortcut::PickerNameBookmark => self.begin_bookmark_name(None, context),
                Shortcut::PickerRefreshBookmarks => self.refresh_bookmarks(context),
                Shortcut::PickerCopyBookmark => {
                    if let Some(request) = self
                        .picker
                        .as_ref()
                        .and_then(pane_picker::Picker::bookmark_copy)
                    {
                        self.copy_bookmark_line(request, context);
                    }
                }
                Shortcut::PickerSaveBookmarkName => self.save_bookmark_name(context),
                Shortcut::PickerCancelBookmarkName => self.cancel_bookmark_name(context),
                Shortcut::PickerAccept => {
                    self.accept_picker(pane_picker::CommandAction::Run, context)
                }
                Shortcut::PickerAcceptMatch => self.accept_tab_match(context),
                Shortcut::PickerHighlightSearch => self.accept_saved_find(true, context),
                Shortcut::PickerFolderShell(axis) => {
                    use directory_split::Destination;
                    self.accept_picker(
                        pane_picker::CommandAction::FolderShell(
                            axis.map_or(Destination::Tab, Destination::Split),
                        ),
                        context,
                    )
                }
                Shortcut::PickerFollowLog => {
                    self.accept_picker(pane_picker::CommandAction::FollowLog, context)
                }
                Shortcut::PickerResumeFile => {
                    self.accept_picker(pane_picker::CommandAction::ResumeFile, context)
                }
                Shortcut::PickerEditProfile => {
                    self.accept_picker(pane_picker::CommandAction::EditProfile, context)
                }
                Shortcut::PickerBrowse => {
                    self.accept_picker(pane_picker::CommandAction::Browse, context)
                }
                Shortcut::PickerMatchingProfiles => {
                    self.accept_picker(pane_picker::CommandAction::MatchingProfiles, context)
                }
                Shortcut::PickerCopyProfileAddress => {
                    self.accept_picker(pane_picker::CommandAction::CopyProfileAddress, context)
                }
                Shortcut::PickerCopySftpPath => {
                    self.accept_picker(pane_picker::CommandAction::CopySftpPath, context)
                }
                Shortcut::PickerCopyPaneAddress => self.copy_picker_address(None, context),
                Shortcut::PickerComparePane => self.compare_picker_panes(None, context),
                Shortcut::PickerCompareCommand => self.compare_window_command(context),
                Shortcut::PickerInsertCommand => self.insert_window_command(context),
                Shortcut::PickerHistoryShell | Shortcut::PickerHistoryFolder => {
                    self.history_directory_shortcut(shortcut, context)
                }
                Shortcut::PickerEditCommand => self.edit_window_command(context),
                Shortcut::PickerConfirmCommandEdit => self.confirm_command_edit(context),
                Shortcut::PickerCancelCommandEdit => self.finish_command_edit(false, context),
                Shortcut::PickerCopyCommand => self.copy_picker_command(context),
                Shortcut::PickerCopyTabAddress => self.copy_tab_address(None, context),
                Shortcut::PickerSearchHelp => self.toggle_palette_search_help(context),
                Shortcut::PickerProfileDetails => self.toggle_profile_details(context),
                Shortcut::PickerTestProfile => self.test_picker_profile(None, context),
                Shortcut::PickerProfilePin => self.toggle_picker_profile_pin(None, context),
                Shortcut::PickerCycleProfileDestination => {
                    self.change_profile_destination(None, context)
                }
                Shortcut::PickerPinAction => self.toggle_palette_pin(None, context),
                Shortcut::PaletteMovePin { up } => self.move_palette_pin(up, None, context),
                Shortcut::PaletteEditBinding => self.edit_palette_shortcut(None, context),
                Shortcut::PickerReopenSeparately => {
                    if let Some(item) = self.picker.as_ref().and_then(|p| p.selected_closed_item())
                    {
                        self.reopen_separately(item, context);
                    }
                }
                Shortcut::PickerReopenInFolders => {
                    if let Some(item) = self.picker.as_ref().and_then(|p| p.selected_closed_item())
                    {
                        self.reopen_in_folders(item, context);
                    }
                }
                Shortcut::PickerForgetClosedItem => {
                    if let Some(item) = self.picker.as_ref().and_then(|p| p.selected_closed_item())
                    {
                        self.forget_closed_item(item, context);
                    }
                }
                Shortcut::PickerCancel => self.cancel_picker(context),
                Shortcut::PickerHistoryOption(option) => self.cycle_window_history(option, context),
                Shortcut::PickerTextScope => self.cycle_text_scope(context),
                Shortcut::PickerTextOrder => self.toggle_text_order(context),
                Shortcut::PickerTextContext => self.toggle_text_context(context),
                Shortcut::PickerTextContextSize => self.resize_text_context(None, context),
                Shortcut::PickerTextRefresh => self.refresh_text_search(context),
                Shortcut::PickerCopyMatch => self.copy_text_match(None, context),
                Shortcut::PickerCopyValue => self.use_count_value(None, true, context),
                Shortcut::PickerCopyAlert => {
                    self.accept_picker(pane_picker::CommandAction::CopyAlert, context)
                }
                Shortcut::PickerToggleAlertRead => {
                    self.accept_picker(pane_picker::CommandAction::ToggleAlertRead, context)
                }
                Shortcut::PickerAlertOutput => self.toggle_alert_output(context),
                Shortcut::PickerViewAlertCommand => {
                    self.accept_picker(pane_picker::CommandAction::ViewAlertCommand, context)
                }
                Shortcut::PickerTextStep { previous } => self.step_text_search(previous, context),
                Shortcut::PickerHistoryStep { previous } => {
                    self.step_history_output(previous, context)
                }
                Shortcut::HistoryStep { page, previous } => self.request_history_preview(
                    page,
                    None,
                    command_history::navigation::Request::Step(previous),
                    context,
                ),
                Shortcut::PickerTextList => self.toggle_match_list(None, context),
                Shortcut::PickerSaveHistory => self.save_window_history(context),
                Shortcut::PickerToggleFuzzy => self.toggle_picker_fuzzy(context),
                Shortcut::PaletteToggleAvailable => {
                    self.set_palette_available(None, !self.palette_available_only, context);
                }
                Shortcut::PickerWatchRunningCommand => self.toggle_selected_running_command_watch(),
                Shortcut::PickerRunningOutput => self.toggle_running_command_output(),
                Shortcut::PickerReviewRunningInterrupt => {
                    self.review_selected_running_interrupt(context)
                }
                Shortcut::PickerConfirmRunningInterrupt => {
                    self.confirm_selected_running_interrupt(context)
                }
                Shortcut::PickerMove(amount) | Shortcut::PickerPage(amount) => {
                    if self.move_match_list(shortcut, context) {
                        return;
                    }
                    let delta = match shortcut {
                        Shortcut::PickerPage(_) => self
                            .picker
                            .as_ref()
                            .and_then(|picker| picker.page_delta(amount, self)),
                        _ => Some(amount),
                    };
                    if let (Some(picker), Some(delta)) = (&mut self.picker, delta) {
                        picker.move_by(delta);
                        self.refresh_running_command_output(false);
                        self.sync_picker_preview(context);
                        self.announce_text_selection();
                    }
                }
                Shortcut::SplitRight => self.split_pane(Axis::Columns, None, context),
                Shortcut::ResizePane(direction) => self.keyboard_resize(direction),
                // The native shortcut and palette bind both panes before dispatch.
                Shortcut::SwapPane(_)
                | Shortcut::SwapWithLargestSplit
                | Shortcut::SplitAuto
                | Shortcut::RotateSplit
                | Shortcut::BalancePanes
                | Shortcut::ApplyWorkspaceLayout
                | Shortcut::UndoPaneLayout
                | Shortcut::RedoPaneLayout
                | Shortcut::ArrangePanes(_)
                | Shortcut::SplitRightInCurrentDirectory
                | Shortcut::SplitBelowInCurrentDirectory
                | Shortcut::NewTabInCurrentDirectory
                | Shortcut::NewTabOnSshConnection
                | Shortcut::SplitOnSshConnection(_)
                | Shortcut::RenamePane
                | Shortcut::CopyCurrentDirectory => {}
                Shortcut::SplitBelow => self.split_pane(Axis::Rows, None, context),
                Shortcut::FocusPane(direction) => {
                    self.update(Message::PaneNeighbor(direction), context)
                }
                Shortcut::ChooseSplit | Shortcut::SwapWithSplit => {
                    if self.switcher.is_none()
                        && self.picker.is_none()
                        && self.can_open_window_dialog()
                        && (shortcut != Shortcut::SwapWithSplit || self.can_swap_splits())
                    {
                        let map = if shortcut == Shortcut::SwapWithSplit {
                            split_map::SplitMap::for_swap(&self.tabs)
                        } else {
                            split_map::SplitMap::open(&self.tabs)
                        };
                        self.switcher = map.map(WindowSwitcher::Splits);
                    }
                    // Release the eager input guard even on a single pane.
                    self.sync_switcher_input();
                }
                Shortcut::CycleSplit { previous } => {
                    if self.tabs.cycle_split(previous) {
                        self.activate(context);
                    }
                }
                Shortcut::FocusPreviousPane => {
                    if let Some(target) = previous_pane::target(&self.tabs) {
                        self.focus_previous_pane(target, context);
                    }
                }
                Shortcut::FocusLastUsedSplit => {
                    if let Some(target) = previous_pane::split_target(&self.tabs) {
                        self.focus_previous_pane(target, context);
                    }
                }
                Shortcut::FocusUnread { previous } => {
                    if let Some(target) = self.unread_destinations().get(previous) {
                        self.focus_source(target, context);
                    }
                }
                Shortcut::FocusWaiting { previous } => {
                    if let Some(target) = self.waiting_destinations().get(previous) {
                        self.focus_source(target, context);
                    }
                }
                Shortcut::MarkSourceRead => {
                    if let Some(target) = self.unread_source() {
                        self.mark_source_read(target);
                    }
                }
                Shortcut::ShowPaneAlerts => {
                    if let Some(pane) = self.tabs.active().and_then(AppTab::pane_id) {
                        self.update(attention::open_pane(pane), context);
                    }
                }
                Shortcut::ZoomPane => self.update(Message::ZoomPane, context),
                Shortcut::ClosePane => self.update(Message::ClosePane, context),
                Shortcut::MovePane => self.update(Message::MovePaneToTab, context),
                Shortcut::MovePaneToNewWindow => self.update(
                    Message::MovePaneToNewWindow(self.tabs.active().and_then(AppTab::pane_id)),
                    context,
                ),
                Shortcut::Workspaces => self.update(
                    Message::Workspace(workspace_view::WorkspaceAction::Show),
                    context,
                ),
                Shortcut::RecordingReady => self.edit_keyboard(keyboard_settings::Edit::Recorded),
                Shortcut::AppActivation(active) => {
                    let pending = self.windows.borrow_mut().app_activation(active);
                    if pending {
                        self.arm_window_tick(context);
                    }
                }
                Shortcut::DropDownAutoHide => self.windows.borrow_mut().auto_hide.toggle(),
                Shortcut::Fullscreen | Shortcut::DropDown | Shortcut::SetDropDownHeight(_) => {
                    let mut windows = self.windows.borrow_mut();
                    let result = if shortcut == Shortcut::Fullscreen {
                        windows.toggle_fullscreen()
                    } else {
                        if !windows.fixed_layout()
                            && let Some(name) = &self.window_profile
                        {
                            let _ = windows.remember(name);
                        }
                        if let Shortcut::SetDropDownHeight(height) = shortcut {
                            windows.enter_drop_down(height)
                        } else {
                            windows.toggle_drop_down()
                        }
                    };
                    if let Err(error) = result {
                        self.window_error =
                            Some(format!("Couldn’t change the window layout. {error:#}"));
                    } else {
                        self.initial_grid.set(None);
                    }
                    let docked = windows.drop_down();
                    drop(windows);
                    if docked {
                        self.arm_window_tick(context);
                    }
                    self.invalidator.invalidate();
                }
                Shortcut::FocusMode => {
                    self.windows.borrow_mut().toggle_focus_mode();
                    self.sync_selection(context);
                    self.invalidator.invalidate();
                }
                Shortcut::TabSidebarWidth(action) => self.adjust_tab_sidebar(action),
                Shortcut::FitTabSidebar => self.fit_tab_sidebar(),
                Shortcut::ExpandSidebarTabs(expand) => {
                    self.tab_sidebar.expand_all(&self.tabs, expand)
                }
                Shortcut::ToggleTabSidebar => {
                    let enabled = self.appearance.read().unwrap().interaction.tab_sidebar;
                    self.update(
                        Message::Interaction(InteractionField::TabSidebar, !enabled),
                        context,
                    );
                }
                Shortcut::AlwaysOnTop => {
                    if let Err(error) = self.windows.borrow().toggle_always_on_top() {
                        self.window_error =
                            Some(format!("Couldn’t change Always on top. {error:#}"));
                    }
                }
                Shortcut::BeginResize => {
                    self.initial_grid.set(None);
                }
                Shortcut::TaskbarCreated => {
                    self.taskbar.borrow_mut().shell_restarted();
                }
                Shortcut::CaretPresentationChanged => {
                    if let Err(error) = self.windows.borrow().refresh_drop_down() {
                        log::warn!("Drop-down placement: {error:#}");
                    }
                    self.refresh_notification_visibility();
                    self.caret_interval = crate::cursor_blink::system_interval();
                }
                Shortcut::DrawerFocusChanged
                | Shortcut::NavigateBack
                | Shortcut::PaneHistory { .. }
                | Shortcut::NavigateForward => {}
                Shortcut::RememberWindow => {
                    if let Err(error) = self.windows.borrow().refresh_drop_down() {
                        log::warn!("Drop-down placement: {error:#}");
                    }
                    if let Some(name) = &self.window_profile {
                        let _ = self.windows.borrow_mut().remember(name);
                    }
                }
                Shortcut::Find => self.find(false, None, context),
                Shortcut::FindMark => self.bookmark_find(None, context),
                Shortcut::FindCopy => self.copy_find_match(None, context),
                Shortcut::FindSelect => self.select_find_match(None),
                Shortcut::FindInspect(target) => self.inspect_find_match(target, context),
                Shortcut::FindList { preview } => self.open_find_list(preview, context),
                Shortcut::FindNext => self.find(false, Some(FindMove::Step(1)), context),
                Shortcut::FindPrevious => self.find(false, Some(FindMove::Step(-1)), context),
                Shortcut::ToggleSelectionHighlight | Shortcut::ClearPaneHighlights => {
                    self.change_pane_highlights(shortcut, context)
                }
                Shortcut::FindEdge { newest } => {
                    self.find(false, Some(FindMove::Edge { newest }), context)
                }
                Shortcut::FindHistory { older } => {
                    if let Some(id) = self.tabs.active_id()
                        && let Some(AppTab {
                            page: Page::Terminal(tab),
                            ..
                        }) = self.tabs.get_mut(id)
                        && tab.find.open
                        && tab.find_available()
                        && tab.find.recall(older)
                    {
                        tab.find.apply(&tab.session);
                    }
                }
                Shortcut::FindClose => self.find(true, None, context),
                Shortcut::FindReturn => {
                    if let Some(id) = self.tabs.active_id()
                        && let Some(AppTab {
                            page: Page::Terminal(tab),
                            ..
                        }) = self.tabs.get_mut(id)
                        && tab.find.open
                    {
                        tab.close_find(true);
                        self.keyboard.set_search(false);
                        self.invalidator.invalidate();
                    }
                }
                Shortcut::NextTab | Shortcut::PreviousTab => {
                    self.switch_tabs(
                        if matches!(shortcut, Shortcut::NextTab) {
                            1
                        } else {
                            -1
                        },
                        context,
                    );
                }
                Shortcut::Copy => self.copy_plain_selection(),
                Shortcut::Paste => self.paste(false, context),
                Shortcut::PasteRaw => self.paste(true, context),
                Shortcut::ClearSelection => self.clear_selection(),
                Shortcut::Zoom(delta) => {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    appearance.font_size = (appearance.font_size + delta as f32).clamp(6.0, 72.0);
                    self.apply_appearance(appearance, context);
                }
                Shortcut::ResetZoom => {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    appearance.font_size = 16.0;
                    self.apply_appearance(appearance, context);
                }
                Shortcut::CommitTab => self.finish_switcher(true, context),
                Shortcut::CancelTab => self.finish_switcher(false, context),
                Shortcut::SwitchJump(jump) => self.jump_switcher(jump),
                Shortcut::PreviewSplit(direction) => {
                    if let Some(WindowSwitcher::Splits(map)) = &mut self.switcher {
                        map.preview_neighbor(direction);
                    }
                }
                Shortcut::NewTab => self.open(
                    self.default_label.clone(),
                    self.default_profile
                        .as_ref()
                        .and_then(|name| self.catalog.source(name))
                        .unwrap_or_else(|| self.default_source.clone()),
                    self.default_profile.clone(),
                    context,
                ),
                Shortcut::DuplicateTabLayout
                | Shortcut::DuplicateTabLayoutInCurrentFolders
                | Shortcut::DuplicateTabLayoutInNewWindow
                | Shortcut::RenameTab
                | Shortcut::MoveTabToPosition
                | Shortcut::MoveTabLeft
                | Shortcut::MoveTabRight => {
                    self.update(
                        bind_tab_action(Message::Shortcut(shortcut), self.tabs.active_group_id()),
                        context,
                    );
                }
                Shortcut::CloseTab => {
                    if let Some(id) = self.tabs.active_id() {
                        self.close_user_tab(id, context);
                    }
                }
                Shortcut::ReopenClosedTab => {
                    let group = self.closed_tabs.back().map(|closed| closed.group);
                    self.update(Message::ReopenClosedTab(group), context);
                }
                Shortcut::ReopenClosedPane => {
                    let id = self.closed_panes.back().map(|closed| closed.id);
                    self.update(Message::ReopenClosedPane(id), context);
                }
                Shortcut::Select(index) => {
                    if let Some(id) = self.tabs.headers().get(index).map(|t| t.id) {
                        self.tabs.select(id);
                        self.activate(context);
                    }
                }
            },
            Message::ProfileMenu(label) => {
                if let Some(shortcut) = profile_menu_shortcut(&label) {
                    if shortcut == Shortcut::NewProfile {
                        self.open_blank_profile(true, context);
                    } else {
                        self.open_picker_from_menu(shortcut, context);
                    }
                } else if label == LAB {
                    self.open(LAB.into(), Source::Demo, None, context);
                } else if let Some((name, profile)) = self
                    .catalog
                    .profiles
                    .iter()
                    .find(|(name, ssh)| profile_label(name, ssh) == label)
                    .map(|(n, p)| (n.clone(), p.clone()))
                {
                    self.open(name.clone(), Source::Ssh(profile), Some(name), context);
                } else if let Some(name) = label.strip_suffix(" · Local")
                    && let Some(shell) = self.catalog.local.get(name)
                {
                    self.open(
                        name.into(),
                        Source::Local(shell.clone()),
                        Some(name.into()),
                        context,
                    );
                }
            }
            Message::QuickConnect(action) => self.edit_quick_connect(action, context),
            Message::SshIdentity(action) => self.ssh_identity_action(action, context),
            Message::ProfileDotfiles(id, action) => self.edit_profile_dotfiles(id, action, context),
            Message::ProfileTools(id, action) => self.edit_profile_tools(id, action, context),
            Message::ToolProfileAudit(id, action) => self.tool_profile_audit(id, action, context),
            Message::EditProfile(name) => self.edit_profile(name, context),
            Message::DuplicateProfile(id) => self.duplicate_profile(id, context),
            Message::DeleteProfile(id) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                    && draft.origin.editing().is_some()
                {
                    draft.confirm_delete = true;
                }
            }
            Message::ConfirmDeleteProfile(id, accept) => {
                self.confirm_delete_profile(id, accept, context)
            }
            Message::EditActiveProfile => {
                if let Some(name) = self
                    .tabs
                    .active()
                    .and_then(AppTab::profile_name)
                    .map(str::to_owned)
                {
                    if self.catalog.profiles.contains_key(&name) {
                        self.edit_profile(name, context);
                    } else if self.catalog.local.contains_key(&name) {
                        self.local_profile_action(local_profile::Action::Open(Some(name)), context);
                    }
                }
            }
            Message::Keyboard(edit) => self.update_keyboard(edit, context),
            Message::KeyboardFile(action) => self.keyboard_file(action, context),
            Message::Patterns(edit) => self.edit_patterns(edit),
            Message::SavedCommands(edit) => self.edit_saved_commands(edit),
            Message::CommandReference(action) => self.command_reference_action(action, context),
            Message::Diagnostics(action) => self.diagnostics_action(action, context),
            Message::Health(action) => self.health_action(action, context),
            Message::OpenSshHealth(_) | Message::ToggleSftpFiles(_) => unreachable!(),
            Message::Triage(action) => self.triage_action(action, context),
            Message::FlameGraph(action) => self.flame_graph_action(action, context),
            Message::PacketCapture(action) => self.packet_capture_action(action, context),
            Message::SyscallView(action) => self.syscall_view_action(action, context),
            Message::OpenRouter(action) => {
                self.openrouter_action(action, context);
                self.prepare_reviewed_result();
                self.sync_analysis_search();
                self.sync_reader_follow_up();
            }
            Message::WindowsRelease(action) => {
                let owner = self.keyboard.hwnd().map(|window| window.0 as usize);
                self.windows_release.update(action, owner, context);
            }
            Message::ExplorerSettings(action) => {
                if matches!(
                    self.tabs.active().map(|tab| &tab.page),
                    Some(Page::Settings(None))
                ) {
                    self.explorer_settings
                        .update(action, w11term::explorer_menu::run);
                }
            }
            Message::WordDelimiters(edit) => self.edit_word_delimiters(edit),
            Message::WindowActivation(false) => {
                self.refresh_notification_visibility();
                if let Some(access) = self.focused_osc52.take() {
                    access.set_focused_window(None);
                }
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.active()
                {
                    tab.surface.pause_cursor();
                }
            }
            Message::WindowActivation(true) => {
                self.refresh_notification_visibility();
                self.refresh_remote_clipboard_focus();
                self.header.borrow_mut().take();
                self.caret_interval = crate::cursor_blink::system_interval();
                self.refresh_profiles();
                self.refresh_open_commands();
                for entry in self.tabs.entries() {
                    if let Page::Terminal(live) = &entry.value.page
                        && let Some(shares) = &live.folder_sharing
                    {
                        shares.refresh_profile();
                    }
                }
            }
            Message::FilterProfiles(query) => {
                if matches!(
                    self.tabs.active().map(|tab| &tab.page),
                    Some(Page::Settings(None))
                ) {
                    self.profile_filter = query;
                    self.profile_filter_watch.take();
                }
            }
            Message::ToggleProfileSearchHelp => {
                if matches!(
                    self.tabs.active().map(|tab| &tab.page),
                    Some(Page::Settings(None))
                ) {
                    self.profile_search_help = !self.profile_search_help;
                }
            }
            Message::FilterSettings(query) => {
                if matches!(
                    self.tabs.active().map(|tab| &tab.page),
                    Some(Page::Settings(None))
                ) {
                    self.settings_filter = query;
                    self.profile_filter_watch.take();
                }
            }
            Message::ToggleSettingsSearchHelp => {
                if matches!(
                    self.tabs.active().map(|tab| &tab.page),
                    Some(Page::Settings(None | Some(SettingsEditor::Keyboard(_))))
                ) {
                    self.settings_search_help = !self.settings_search_help;
                }
            }
            Message::MoveProfile(name, delta, order) => {
                match self.store.move_profile(&name, delta, &order) {
                    Ok(catalog) => {
                        self.catalog = catalog;
                        self.profile_error = None;
                        self.profile_action_error = None;
                    }
                    Err(error) => {
                        self.refresh_profiles();
                        self.profile_action_error = Some(format!(
                            "Could not move {name}: {error:#}. Review the current order and try again."
                        ));
                    }
                }
            }
            Message::SetProfilePin(name, pinned) => {
                match self
                    .store
                    .set_profile_pin_if_current(&name, pinned, &self.catalog)
                {
                    Ok(catalog) => {
                        self.catalog = catalog;
                        self.profile_error = None;
                        self.profile_action_error = None;
                    }
                    Err(error) => {
                        self.refresh_profiles();
                        self.profile_action_error = Some(format!(
                            "Could not update the New Tab pin for {name}: {error:#}"
                        ));
                    }
                }
            }
            Message::StartupProfile(label) => {
                let selected = match label.rsplit_once(" · ") {
                    Some((name, "SSH" | "Local")) => Some(name),
                    None if label == LAB => None,
                    _ => return,
                };
                let expected = self.catalog.startup_profile.as_deref();
                if selected != expected {
                    match self.store.set_startup_profile(selected, expected) {
                        Ok(catalog) => {
                            self.catalog = catalog;
                            self.profile_error = None;
                            self.profile_action_error = None;
                        }
                        Err(error) => {
                            self.refresh_profiles();
                            self.profile_action_error =
                                Some(format!("Could not set startup profile. {error:#}"));
                        }
                    }
                }
            }
            Message::ClearStartupWorkspace => {
                if self.catalog.startup_workspace.is_some()
                    && let Err(error) = self.set_startup_workspace_preference(None)
                {
                    self.profile_action_error =
                        Some(format!("Could not clear the startup workspace. {error:#}"));
                }
            }
            Message::SettingsMenu => {
                self.refresh_profiles();
                self.show_settings(context);
            }
            Message::EditSummon => self.edit_summon(context),
            Message::LocalProfile(action) => self.local_profile_action(action, context),
            Message::Workspace(action) => self.workspace_action(action, context),
            Message::ImportConfig(action) => self.import_action(action, context),
            Message::Paste => self.paste(false, context),
            Message::PasteRaw => self.paste(true, context),
            Message::CopyResult(pane, request, result) => {
                self.finish_keyboard_copy(pane, request, result, context)
            }
            Message::CopyFind(origin, epoch, text) => {
                if Find::same_origin(origin, self.paste_origin()) {
                    self.copy_find_match(Some((epoch, text)), context);
                }
            }
            Message::SelectFindMatch(offer) => self.select_find_match(Some(offer)),
            Message::CopyFindLines(action) => self.copy_find_lines(action, context),
            Message::BookmarkFind(origin, epoch, target) => {
                if Find::same_origin(origin, self.paste_origin()) {
                    self.bookmark_find(Some((epoch, target)), context);
                }
            }
            Message::WatchFind(offer, repeat) => self.watch_find(offer, repeat),
            Message::PaneFind(origin, shortcut) => {
                if Find::same_origin(origin, self.paste_origin()) {
                    self.update(Message::Shortcut(shortcut), context);
                } else {
                    if shortcut == Shortcut::FindAllPanes && self.picker.is_none() {
                        self.keyboard.set_picker(None);
                    }
                    self.keyboard.set_search(matches!(self.tabs.active(), Some(AppTab { page: Page::Terminal(tab), .. }) if tab.find.open && tab.find_available()));
                }
            }
            Message::SelectAll(origin) => self.select_all(origin, context),
            Message::CopySelection(origin, format) => {
                if origin.is_some() && self.paste_origin() == origin && self.active_selection() {
                    if self.copy_mode.borrow().is_some() {
                        self.copy_key(format.key(), context);
                    } else if let Err(error) = self.copy_selection(format) {
                        self.window_error = Some(format!("Couldn’t copy selection. {error:#}"));
                    }
                }
            }
            Message::SelectAllResult(pane, request, result) => {
                self.finish_select_all(pane, request, result, context)
            }
            Message::CopyWordResult(pane, request, target) => {
                self.finish_copy_word(pane, request, target, context)
            }
            Message::CopyMatchResult(pane, request, hit) => {
                self.finish_copy_match(pane, request, hit, context)
            }
            Message::CopyMarkResult(pane, request, changed) => {
                self.finish_copy_mark(pane, request, changed, context)
            }
            Message::Clipboard(action) => self.clipboard_action(action, context),
            Message::PaneDrop(action) => self.pane_drop_action(action, context),
            Message::MultilinePasteWarning(index) => {
                if let Some(&(mode, _)) = index.and_then(|index| MULTILINE_PASTE_CHOICES.get(index))
                {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    if appearance.interaction.multi_line_paste_warning != mode {
                        appearance.interaction.multi_line_paste_warning = mode;
                        self.save_preferences(appearance);
                    }
                }
            }
            Message::Interaction(field, value) => {
                let mut appearance = self.appearance.read().unwrap().clone();
                let setting = match field {
                    InteractionField::ApplicationTabTitles => {
                        &mut appearance.interaction.application_tab_titles
                    }
                    InteractionField::TabSidebar => &mut appearance.interaction.tab_sidebar,
                    InteractionField::RestoreWindowOnTabSwitch => {
                        &mut appearance.interaction.restore_window_on_tab_switch
                    }
                    InteractionField::CopyOnSelect => &mut appearance.interaction.copy_on_select,
                    InteractionField::SendCtrlVToTerminal => {
                        &mut appearance.interaction.send_ctrl_v_to_terminal
                    }
                    InteractionField::LargePasteWarning => {
                        &mut appearance.interaction.large_paste_warning
                    }
                    InteractionField::TrimBlock => &mut appearance.interaction.trim_block_selection,
                    InteractionField::TrimPaste => &mut appearance.interaction.trim_paste,
                    InteractionField::Snap => &mut appearance.interaction.snap_to_grid_on_resize,
                    InteractionField::ScrollZoom => &mut appearance.interaction.scroll_to_zoom,
                    InteractionField::FocusFollowsMouse => {
                        &mut appearance.interaction.focus_follows_mouse
                    }
                    InteractionField::FailedCommandMarks => {
                        &mut appearance.interaction.failed_command_marks
                    }
                    InteractionField::StickyCommandContext => {
                        &mut appearance.interaction.sticky_command_context
                    }
                    InteractionField::VisualBell => &mut appearance.interaction.visual_bell,
                    InteractionField::DetectUrls => &mut appearance.interaction.detect_urls,
                    InteractionField::Osc52 => &mut appearance.interaction.osc52,
                    InteractionField::Osc52ForegroundOnly => {
                        &mut appearance.interaction.osc52_foreground_only
                    }
                };
                if *setting != value {
                    *setting = value;
                    self.save_preferences(appearance);
                    if matches!(field, InteractionField::ApplicationTabTitles) {
                        self.publish_panes();
                    } else if matches!(field, InteractionField::TabSidebar) {
                        self.sync_selection(context);
                    }
                    self.invalidator.invalidate();
                }
            }
            Message::TabMode(Some(index)) if index < 3 => {
                let mut appearance = self.appearance.read().unwrap().clone();
                let mode = [
                    TabSwitcherMode::InOrder,
                    TabSwitcherMode::Mru,
                    TabSwitcherMode::Disabled,
                ][index];
                if mode != appearance.interaction.tab_switcher_mode {
                    appearance.interaction.tab_switcher_mode = mode;
                    self.save_preferences(appearance);
                    self.finish_switcher(false, context);
                }
            }
            Message::TabMode(_) => {}
            Message::TabPlacement(index) => {
                if let Some(&(placement, _)) =
                    index.and_then(|i| title_tools::TAB_PLACEMENTS.get(i))
                {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    if appearance.interaction.tab_placement() != placement {
                        appearance.interaction.set_tab_placement(placement);
                        self.save_preferences(appearance);
                        self.sync_selection(context);
                        self.invalidator.invalidate();
                    }
                }
            }
            Message::TabWidth(index) => {
                if let Some(&(width, _)) = index.and_then(|i| title_tools::TAB_WIDTHS.get(i)) {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    if appearance.interaction.tab_width != width {
                        appearance.interaction.tab_width = width;
                        self.save_preferences(appearance);
                    }
                }
            }
            Message::TabNumbers(index) => {
                if let Some(&(mode, _)) = index.and_then(|i| title_tools::TAB_NUMBERS.get(i)) {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    if appearance.interaction.tab_numbers != mode {
                        appearance.interaction.tab_numbers = mode;
                        self.save_preferences(appearance);
                    }
                }
            }
            Message::ToolbarMode(index) => {
                if let Some(&(mode, _)) = index.and_then(|i| title_tools::TOOLBAR_MODES.get(i)) {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    if appearance.interaction.toolbar_mode != mode {
                        appearance.interaction.toolbar_mode = mode;
                        self.save_preferences(appearance);
                    }
                }
            }
            Message::RevealSidebarTab(group) => self.tab_sidebar.reveal(group),
            Message::ExpandSidebarTab(group, expand) => {
                self.tab_sidebar.set_expanded(&self.tabs, group, expand);
            }
            Message::SidebarPane(target, action) => self.sidebar_pane(target, action, context),
            Message::DragTabSidebar(epoch, motion) => self.drag_tab_sidebar(epoch, motion),
            Message::SelectSidebarTab(group) => {
                if self.tab_sidebar.visible() && !self.selection_pending {
                    self.select_switched_group(group, context);
                }
            }
            Message::PickTab(group) => {
                if matches!(&self.switcher, Some(WindowSwitcher::Tabs(s)) if s.contains(group)) {
                    self.finish_switcher(false, context);
                    self.select_switched_group(group, context);
                }
            }
            Message::ChooseSplit(ticket, id) => {
                if let Some(WindowSwitcher::Splits(map)) = &self.switcher
                    && map.valid(&self.tabs)
                    && map.clicked(&ticket, id)
                {
                    let mode = map.mode();
                    self.finish_switcher(false, context);
                    self.apply_split_choice(mode, id, context);
                }
            }
            Message::CaptureLost(id) => {
                // Reactor releases capture before queuing PointerReleased. Defer cancellation
                // so that normal releases still copy the selection or open a clicked URL.
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get(id)
                {
                    let gesture = tab.gesture;
                    context.spawn_background(move |_| {
                        std::thread::sleep(Duration::from_millis(10));
                        Message::FinalizeCapture(id, gesture)
                    });
                }
            }
            Message::FinalizeCapture(id, gesture) => {
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get_mut(id)
                    && tab.gesture == gesture
                {
                    tab.end_pointer_gesture();
                }
            }
            Message::DividerPress(epoch, path, coordinate) => {
                self.begin_divider(epoch, &path, coordinate);
            }
            Message::DividerEnd(epoch, path) => {
                self.dividers.borrow_mut().end(epoch, &path);
            }
            Message::HoverPane(id) => {
                if self.tabs.visible(id) {
                    self.change_pointer_pane(Some(id));
                }
                self.keyboard.hover_pane(id);
                if self.tabs.active_id() != Some(id)
                    && let Some(inspector) = &mut self.inspection
                {
                    inspector.clear_pointer();
                }
            }
            Message::PointerExit(id) => {
                if self.pointer_over == Some(id) {
                    self.change_pointer_pane(None);
                }
                self.keyboard.leave_pane(id);
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get(id)
                {
                    if let Some(inspector) = &mut self.inspection
                        && inspector.pane == tab.session.pane_id
                    {
                        inspector.clear_pointer();
                    }
                    tab.hover.borrow_mut().take();
                    tab.surface.invalidator.invalidate();
                }
            }
            Message::DragScroll(id) => {
                let active = self.tabs.active_id() == Some(id);
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    tab.scroll_tick = false;
                    if active
                        && tab.scroll_direction != 0
                        && tab.selection.borrow().as_ref().is_some_and(|s| s.dragging)
                    {
                        let _ = tab
                            .session
                            .input
                            .send(Command::Scroll(tab.scroll_direction));
                        tab.scroll_tick = true;
                        context.spawn_background(move |_| {
                            std::thread::sleep(Duration::from_millis(40));
                            Message::DragScroll(id)
                        });
                    }
                }
            }
            Message::Font(Some(index)) => {
                if let Some(font) = self.fonts.get(index) {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    if appearance.font_family != *font {
                        appearance.font_family = font.clone();
                        self.apply_appearance(appearance, context);
                    }
                }
            }
            Message::Font(None) => {}
            Message::DefaultCursorStyle(index) => {
                if let Some(&(style, _)) =
                    index.and_then(|index| DefaultCursorStyle::CHOICES.get(index))
                {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    if appearance.default_cursor_style != style {
                        appearance.default_cursor_style = style;
                        self.save_preferences(appearance);
                    }
                }
            }
            Message::CursorGuide(index) => {
                if let Some(&(mode, _)) = index.and_then(|index| CursorGuide::CHOICES.get(index)) {
                    let mut appearance = self.appearance.read().unwrap().clone();
                    if appearance.cursor_guide != mode {
                        appearance.cursor_guide = mode;
                        self.save_preferences(appearance);
                    }
                }
            }
            Message::Ligatures(enabled) => {
                let mut appearance = self.appearance.read().unwrap().clone();
                if appearance.ligatures != enabled {
                    appearance.ligatures = enabled;
                    self.apply_appearance(appearance, context);
                }
            }
            Message::FollowWindowsTextSize(enabled) => {
                let mut appearance = self.appearance.read().unwrap().clone();
                if appearance.follow_windows_text_size != enabled {
                    let previous_size = appearance.terminal_font_size();
                    appearance.follow_windows_text_size = enabled;
                    if previous_size == appearance.terminal_font_size() {
                        self.save_preferences(appearance);
                    } else {
                        self.apply_appearance(appearance, context);
                    }
                }
            }
            Message::WindowsTextSizeChanged => {}
            Message::WindowSize(size) => {
                if !crate::window_state::valid_client_extent((size.width, size.height)) {
                    return;
                }
                // Guard the native selection reset when resizing remounts the strip.
                if tab_sidebar::fits(self.width) != tab_sidebar::fits(size.width)
                    && self.appearance.read().unwrap().interaction.tab_placement()
                        == TabPlacement::Left
                {
                    self.sync_selection(context);
                }
                self.width = size.width;
                self.window_height = size.height;
                if !self.window_restored {
                    self.window_restored = true;
                    let launch_group = self.tabs.active_group_id();
                    context.spawn_background(move |_| {
                        std::thread::sleep(Duration::from_millis(200));
                        Message::RestoreWindow(launch_group)
                    });
                }
            }
            Message::PaneMeasured(id) => {
                if self.tabs.visible(id) && !self.tabs.zoomed() {
                    crate::input::ime::position_after_layout();
                    if self.overlay_visible.get() {
                        self.rotation_hover = None;
                    } else {
                        self.restore_rotation_hover();
                    }
                    let arrangement = self.pane_arrangement();
                    let changed = self
                        .caret_menu_binding
                        .borrow()
                        .as_ref()
                        .is_none_or(|cached| cached.arrangement != arrangement);
                    if changed {
                        self.header.borrow_mut().take();
                    }
                    self.refresh_open_commands();
                }
            }
            Message::Geometry {
                client,
                scale,
                delta,
                epoch,
                first,
            } => {
                if self.initial_grid.epoch() == epoch
                    && self
                        .initial_grid
                        .can_correct(self.active_drawer().is_some())
                {
                    // WinUI can report a client extent different from the size
                    // requested through ResizeClient with a custom title bar.
                    // After the first resize, apply the remaining error to the
                    // last request, or the same caption offset would recur.
                    if let Some(corrected) = crate::window_state::corrected_client_extent(
                        self.client_size,
                        client,
                        scale,
                        delta,
                        first,
                    ) {
                        self.client_size = corrected;
                    }
                    if first {
                        Self::schedule_grid_fallback(epoch, context);
                    }
                }
            }
            Message::GridFallback(epoch) => {
                if self.initial_grid.retry_unchanged_viewport(epoch) {
                    self.invalidator.invalidate();
                    Self::schedule_grid_fallback(epoch, context);
                } else if self.initial_grid.expire(epoch) {
                    self.invalidator.invalidate();
                }
            }
            Message::RenderError(id, error) => {
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    log::error!("Renderer: {error}");
                    tab.error = Some(error);
                }
            }
            Message::RetryRender(id) => {
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    tab.error = None;
                    self.invalidator.invalidate();
                }
            }
            Message::Edit(id, field, text) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    draft.edit(field, text);
                }
            }
            Message::ProfileForward(id, action) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                    && draft
                        .forward_editor
                        .update(&mut draft.local_forwards, action)
                {
                    draft.saved = false;
                    draft.clear_feedback();
                }
            }
            Message::BrowseSavedProfiles(id, address) => {
                if self.active_profile_editor() == Some(id) {
                    self.find_matching_profiles(Some(&address), context);
                }
            }
            Message::TestConnection(id) => self.start_profile_test(id, context),
            Message::CheckSyncAccount(id, section, home) => {
                self.check_sync_account(id, section, home, context)
            }
            Message::TestDetailsExpanded(id, expanded) => {
                if let Some(test) = self
                    .tabs
                    .get_mut(id)
                    .and_then(|tab| tab.page.connection_test_mut())
                    && test.result.is_some()
                {
                    test.expanded = expanded;
                }
            }
            Message::RevealProfileField(id, token, attempt) => {
                if self.tabs.active_id() == Some(id)
                    && let Some(Page::NewProfile(draft)) = self.tabs.active().map(|tab| &tab.page)
                {
                    draft.reveal_field(id, token, attempt, context);
                }
            }
            Message::CancelTest(id) => {
                if let Some(state) = self
                    .tabs
                    .get_mut(id)
                    .and_then(|t| t.page.connection_test_mut())
                {
                    state.running = None;
                }
            }
            Message::TestFinished(id, token, result, checked) => {
                if let Some(tab) = self.tabs.get_mut(id)
                    && let Some(state) = tab.page.connection_test_mut()
                    && state.finish(&token, result)
                {
                    if let (Page::NewProfile(draft), Some(checked)) = (&mut tab.page, checked) {
                        checked.fill(draft);
                    }
                    self.refresh_open_commands();
                }
            }
            Message::ProfileTestChanged(id) => {
                let active = self.tabs.active_id() == Some(id);
                if let Some(state) = self
                    .tabs
                    .get_mut(id)
                    .and_then(|t| t.page.connection_test_mut())
                    && let Some(test) = &mut state.running
                {
                    test.sync();
                    if active && test.prompt.is_some() {
                        self.close_review = None;
                    }
                }
                self.refresh_open_commands();
            }
            Message::FillProfileDestination(id, reviewed) => {
                if self.tabs.active_id() == Some(id)
                    && let Some(Page::NewProfile(draft)) =
                        self.tabs.get_mut(id).map(|t| &mut t.page)
                {
                    draft.fill_destination(&reviewed);
                }
            }
            Message::ProfileSection(id, section, expanded) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                {
                    if expanded {
                        draft.expanded.insert(section);
                    } else {
                        draft.expanded.remove(&section);
                        draft.cancel_reveal(section);
                    }
                }
            }
            Message::FindJumpProfile(origin) => {
                if self.tabs.active_id() == Some(origin)
                    && matches!(self.tabs.active().map(|tab| &tab.page), Some(Page::NewProfile(draft))
                        if !draft.jump_editor.editing())
                {
                    self.start_profile_search(
                        command_palette::ProfileDestination::Jump { origin },
                        context,
                    );
                }
            }
            Message::RevealProfileEdit(id, edit, stage) => {
                if self.tabs.active_id() == Some(id)
                    && self.picker.is_none()
                    && self.identity_picker.is_none()
                    && self.can_open_window_dialog()
                    && let Some(Page::NewProfile(draft)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                {
                    draft.reveal_edit(id, edit, stage, context);
                }
            }
            Message::ProfileJump(id, action) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                    && draft.jump_editor.update(&mut draft.proxy_jump, action)
                {
                    draft.saved = false;
                    draft.clear_feedback();
                }
            }
            Message::Auth(id, Some(index)) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                    && index < SSH_AUTH_LABELS.len()
                {
                    if draft.authentication != index {
                        draft.saved = false;
                        draft.clear_feedback();
                    }
                    if index == WINDOWS_VAULT_AUTH {
                        draft
                            .credential_ref
                            .get_or_insert_with(CredentialRef::generate);
                    }
                    draft.authentication = index;
                }
            }
            Message::Auth(_, None) => {}
            Message::ProfileColorScheme(id, scheme) => {
                match self.tabs.get_mut(id).map(|tab| &mut tab.page) {
                    Some(Page::NewProfile(draft)) if draft.color_scheme != scheme => {
                        draft.color_scheme = scheme;
                        draft.presentation_changed();
                    }
                    Some(Page::LocalProfile(draft)) => draft.set_color_scheme(scheme),
                    _ => {}
                }
            }
            Message::ProfileCommandNotifications(id, mode) => {
                match self.tabs.get_mut(id).map(|tab| &mut tab.page) {
                    Some(Page::NewProfile(draft))
                        if !draft.durable && draft.command_notifications != mode =>
                    {
                        draft.command_notifications = mode;
                        draft.presentation_changed();
                    }
                    Some(Page::LocalProfile(draft)) => draft.set_command_notifications(mode),
                    _ => {}
                }
            }
            Message::ProfileTabColor(id, color) => {
                match self.tabs.get_mut(id).map(|tab| &mut tab.page) {
                    Some(Page::NewProfile(draft)) if draft.tab_color != color => {
                        draft.tab_color = color;
                        draft.presentation_changed();
                    }
                    Some(Page::LocalProfile(draft)) => draft.set_tab_color(color),
                    _ => {}
                }
            }
            Message::TerminalPreset(id, selected) => {
                if let Some(AppTab {
                    page: Page::NewProfile(draft),
                    ..
                }) = self.tabs.get_mut(id)
                    && let Some(index @ 0..=2) = selected
                    && index != draft.terminal_preset
                {
                    draft.terminal_preset = index;
                    draft.saved = false;
                    draft.clear_feedback();
                }
            }
            Message::SaveProfile(id) => self.save_profile(id, context),
            Message::SaveProfileOnly(id) => self.save_profile_action(id, false, context),
            Message::ConnectOnce(id) => self.connect_once(id, context),
            Message::Pointer(id, pointer, kind) => self.pointer(id, pointer, kind, context),
            Message::FindSeed(id, epoch, view, target, seed) => {
                if self.watch_epoch == view
                    && self.tabs.active_id() == Some(id)
                    && let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get_mut(id)
                    && tab.find_available()
                    && target.current(&tab.session.frames.load())
                    && tab.find.accept_selection(epoch, seed)
                {
                    tab.find.apply(&tab.session);
                }
            }
            Message::FindEdit(id, mut text) => {
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get_mut(id)
                    && tab.find.open
                {
                    Find::limit_query(&mut text, tab.find.regex);
                    if tab.find.query == text {
                        return;
                    }
                    tab.find.history.reset(true);
                    tab.find.query = text;
                    tab.find.pending = true;
                    tab.find.epoch += 1;
                    let epoch = tab.find.epoch;
                    context.spawn_background(move |_| {
                        std::thread::sleep(Duration::from_millis(120));
                        Message::FindApply(id, epoch)
                    });
                }
            }
            Message::FindOption(id, option, enabled) => {
                if let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get_mut(id)
                    && tab.find.open
                {
                    let flag = match option {
                        FindOption::Case => &mut tab.find.sensitive,
                        FindOption::Regex => &mut tab.find.regex,
                        FindOption::WholeWord => &mut tab.find.whole_word,
                    };
                    if *flag == enabled {
                        return;
                    }
                    *flag = enabled;
                    tab.find.history.reset(true);
                    Find::limit_query(&mut tab.find.query, tab.find.regex);
                    tab.find.epoch += 1;
                    tab.find.apply(&tab.session);
                }
            }
            Message::FindApply(id, epoch) => self.apply_find(id, epoch),
            Message::FindFocus(id, epoch, attempt) => {
                if self.picker.is_some() {
                    return;
                }
                let sender = context.sender();
                if self.tabs.active_id() == Some(id)
                    && let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get(id)
                    && tab.find.open
                    && tab.find.epoch == epoch
                    && tab.find_available()
                    && !tab.find.input.request_focus_result(move |result| {
                        sender.send(Message::FindFocusResult(id, epoch, result.unwrap_or(false)));
                    })
                    && attempt < 3
                {
                    context.spawn_background(move |_| {
                        std::thread::sleep(Duration::from_millis(30));
                        Message::FindFocus(id, epoch, attempt + 1)
                    });
                }
            }
            Message::FindFocusResult(id, epoch, focused) => {
                if self.tabs.active_id() == Some(id)
                    && let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get_mut(id)
                    && tab.find.epoch == epoch
                    && tab.find.open
                {
                    tab.find.focused = focused;
                }
            }
        }
        self.discard_inactive_paste();
        self.reconcile_broadcast();
        self.reconcile_triage_trace();
        self.reconcile_health(context);
        if let Some(WindowSwitcher::Splits(map)) = &self.switcher
            && (!map.valid(&self.tabs)
                || !self.can_open_window_dialog()
                || self.picker.is_some()
                || (map.mode() == split_map::Mode::Swap && !self.can_swap_splits()))
        {
            self.finish_switcher(false, context);
        }
        let filter = self
            .triage
            .keyboard_search()
            .or_else(|| self.health.inventory_filter(self));
        if health_was_open != self.health.open || previous_filter != filter {
            if let Some(id) = self.tabs.active_id()
                && matches!(
                    self.tabs.active().map(|tab| &tab.page),
                    Some(Page::Terminal(_))
                )
            {
                self.connection_ui(id);
            } else {
                // A diagnostic-only window has no terminal to refresh the focus watcher.
                self.keyboard.watch_search_field(filter);
            }
        }
    }

    fn view(&self, input: &Self::Input, context: &mut ViewContext<Self>) -> View {
        let _native = self.keyboard.scope().enter();
        self.tab_sidebar.layout(
            self.width,
            self.tabs.active_id().is_some()
                && self.appearance.read().unwrap().interaction.tab_sidebar,
            self.windows.borrow().focus_mode(),
            self.appearance.read().unwrap().tab_sidebar_width,
        );
        if let Some(AppTab {
            label,
            page: Page::Terminal(tab),
        }) = self.tabs.active()
            && tab.prompt_id.is_none()
            && !tab.find.open
            && !tab.browsing_sessions()
            && self.switcher.is_none()
            && self.picker.is_none()
            && self.hints.borrow().is_none()
            && self.title_editor.is_none()
            && self.disconnect_review.is_none()
            && self.close_review.is_none()
            && !self.clipboard.is_open()
            && let (Some(parent), Some(bounds)) = (crate::input::window(), self.focused_pane_rect())
        {
            let frame = tab.session.frames.load();
            let marked = self
                .copy_mode
                .borrow()
                .as_ref()
                .filter(|mode| Some(mode.pane) == self.tabs.active_id() && mode.state.valid(&frame))
                .and_then(|m| m.state.selection());
            let metrics = tab.surface.metrics.get();
            let sender = context.sender();
            self.accessible.update(
                parent,
                crate::accessibility::Pane {
                    id: tab.session.pane_id,
                    label: tab
                        .pane_name
                        .as_ref()
                        .map_or(label.as_str(), |n| n.as_str()),
                    appearance: &self.appearance,
                    frames: &tab.session.frames,
                    input: &tab.session.input,
                    geometry: crate::accessibility::Geometry {
                        bounds,
                        cell_width: f64::from(metrics.cell_width * metrics.scale),
                        cell_height: f64::from(metrics.cell_height * metrics.scale),
                        padding: f64::from(PADDING * metrics.scale),
                    },
                    selection: marked
                        .as_ref()
                        .or(tab.selection.borrow().as_ref())
                        .filter(|selection| selection.survives_scrollback_clear(&frame)),
                },
                move |request| {
                    sender.send(Message::AccessibleSelection(request));
                },
            );
        } else {
            self.accessible.clear();
        }
        let application_titles = self
            .appearance
            .read()
            .unwrap()
            .interaction
            .application_tab_titles;
        let title = self.tabs.active_id().map_or_else(
            || std::borrow::Cow::Borrowed(self.diagnostics_title().unwrap_or("Terminal")),
            |id| self.tab_label(id, application_titles),
        );
        if self.keyboard.hwnd().is_some() {
            context.window_title(match &self.window_name {
                Some(name) => format!("w11term · {} · {title}", name.as_str()),
                None => format!("w11term · {title}"),
            });
        } else {
            context.window_title(self.keyboard.bootstrap_title());
        }
        context.window_visuals(
            WindowVisuals::new()
                .client_size(self.client_size.0, self.client_size.1)
                .theme(WindowTheme::Dark)
                .preserve_focus_on_show(input.preserves_desktop_focus())
                .constraints(WindowConstraints {
                    min_width: Some(640.0_f64.min(self.client_size.0)),
                    min_height: (!self.windows.borrow().using_drop_down())
                        .then_some(360.0_f64.min(self.client_size.1)),
                    ..Default::default()
                }),
        );
        context.on_window_size(context.callback(Message::WindowSize));
        // Reapply the selected index only after the pending tree (and its
        // native TabItems) has been published. Multiple updates may share a
        // render, so only schedule the most recent selection epoch.
        if self.selection_pending {
            let epoch = self.selection_epoch;
            let sender = context.sender();
            context.use_effect("restore tab selection", epoch, move || {
                sender.send(Message::SyncSelection(epoch));
                None
            });
        }
        let drawer = self.active_drawer();
        self.sync_window_drawer(drawer);
        // Profile tests can prompt without an active terminal or a new frame.
        self.keyboard.set_modal(
            !self.can_open_window_dialog()
                || matches!(self.tabs.active().map(|tab| &tab.page),
                    Some(Page::Terminal(tab)) if !self.health.open && tab.files.filter_editing()),
        );
        // A frame can finish queued copy-mode motions after a scroll. Refresh
        // selection actions even when the frame otherwise reuses the title bar.
        let cached_header = self.header.borrow().clone().filter(|header| {
            header.drawer == drawer
                && header.back_enabled == self.toolbar_back().is_some()
                && header.has_selection == self.active_selection()
        });
        let CachedHeader {
            back_enabled,
            has_selection: _,
            drawer: _,
            bar: header,
            sidebar,
            connections,
            search_tabs,
        } = cached_header.unwrap_or_else(|| {
            let header = self.header_view(context, application_titles, title.as_ref());
            *self.header.borrow_mut() = Some(header.clone());
            header
        });
        // A document owns mouse navigation even at the end of its history.
        // Keep title-bar Back available for leaving the tool in one step.
        let mut navigation = match drawer {
            Some(ActiveDrawer::Health) => self.health.log_buttons(),
            _ => None,
        };
        let content = if let Some(id) = self.tabs.active_id() {
            match &self.tabs.get(id).unwrap().page {
                Page::Terminal(tab) => match self.tabs.active_layout() {
                    Some(layout) if !self.tabs.zoomed() => {
                        self.layout_view(layout, &mut Vec::new(), context)
                    }
                    _ => self.pane_view(id, tab, false, context),
                },
                Page::Settings(None) => self.settings_view(id, context),
                Page::Settings(Some(SettingsEditor::WordDelimiters(editor))) => {
                    word_delimiters::view(editor, context)
                }
                Page::Attention(page) => self.attention_view(page, context),
                Page::SftpTransfers(expanded) => self.sftp_transfers_view(*expanded, context),
                Page::CommandHistory(page) => self.history_view(page, context),
                Page::HostGroup(page) => self.host_group_view(id, page, context),
                Page::SharedFolders(page) => self.folder_panel_view(page, context),
                Page::LocalForwards(page) => self.forward_view(id, page, context),
                Page::ForwardOverview(feedback) => self.forward_overview(id, feedback, context),
                Page::Settings(Some(SettingsEditor::Keyboard(page))) => {
                    keyboard_settings::keyboard_view(
                        page,
                        &self.appearance.read().unwrap().shortcuts,
                        self.keyboard.summon_chord(),
                        self.settings_search_help,
                        context,
                    )
                }
                Page::Settings(Some(SettingsEditor::Patterns(page))) => pattern_settings::view(
                    page,
                    &self.appearance.read().unwrap().hint_patterns,
                    context,
                ),
                Page::Settings(Some(SettingsEditor::SavedCommands(page))) => {
                    saved_commands::view(page, &self.saved_commands, context)
                }
                Page::Settings(Some(SettingsEditor::ToolProfileAudit(page))) => {
                    tool_profile_audit::view(id, page, context)
                }
                Page::LocalProfile(draft) => self.local_profile_view(id, draft, context),
                Page::Workspaces(page) => self.workspace_view(id, page, context),
                Page::ImportConfig(page) => self.import_view(id, page, context),
                Page::SyscallTrace(page) => page.view(
                    id,
                    self,
                    self.syscall_attachment_button(id, context),
                    context,
                ),
                Page::NewProfile(draft) => self.profile_form(id, draft, context),
                Page::OpenRouter(page) => page.view(id, context, self),
                Page::QuickConnect(draft) => quick_connect::view(self, id, draft, context),
            }
        } else if self.incoming.is_some() || self.outgoing.is_some() {
            TextBlock::new().text("Moving tab…").margin(16.0).into()
        } else {
            Border::new().into()
        };
        let (content, drawer) = match drawer {
            Some(ActiveDrawer::PacketCapture) => (
                self.with_packet_capture(content, context),
                Some("packet-capture"),
            ),
            Some(ActiveDrawer::FlameGraph) => {
                (self.with_flame_graph(content, context), Some("flame-graph"))
            }
            Some(ActiveDrawer::Triage) => (self.with_triage(content, context), Some("triage")),
            Some(ActiveDrawer::Diagnostics) => {
                (self.with_diagnostics(content, context), Some("diagnostics"))
            }
            Some(ActiveDrawer::CommandReference) => (
                self.with_command_reference(content, context),
                Some("reference"),
            ),
            Some(ActiveDrawer::Health) => (self.with_health(content, context), Some("ssh-health")),
            Some(ActiveDrawer::Files) => (self.with_file_drawer(content, context), Some("sftp")),
            None => (content, None),
        };
        // Install the focus watcher before WinUI mounts the actual visible
        // sidebar. A file drawer may remain open underneath another tool.
        self.keyboard
            .watch_drawer(self.tabs.active().and_then(AppTab::pane_id).zip(drawer));
        let mut views = vec![
            KeyedView::new(
                "header",
                Border::new()
                    .background(Color::rgb(35, 35, 35))
                    .content(header),
            ),
            KeyedView::new(
                "content",
                Border::new()
                    .grid_row(1)
                    .margin(Thickness::new(self.tab_sidebar.width(), 0.0, 0.0, 0.0))
                    .content(content),
            ),
        ];
        if let Some(sidebar) = sidebar {
            views.push(KeyedView::new("tab-sidebar", sidebar));
        }
        if let Some(plan) = &self.broadcast_typing {
            views.push(KeyedView::new("broadcast-typing", plan.indicator(context)));
        }
        let base_layers = views.len();
        if let Some(message) = &self.window_error {
            views.push(KeyedView::new(
                "window-error",
                Button::new()
                    .grid_row(1)
                    .vertical_alignment(VerticalAlignment::Top)
                    .on_click(context.callback(|_| Message::DismissWindowError))
                    .content(format!("{message}  ·  Dismiss")),
            ));
        }
        if let Some(job) = &self.export.bundle_job {
            let worker = job.worker();
            views.push(KeyedView::new(
                "timeline-bundle-save-progress",
                Border::new()
                    .grid_row(1)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .background(Color::rgb(35, 35, 35))
                    .padding(8.0)
                    .content(job.view(context.callback(move |_| {
                        Message::Export(text_export::Action::CancelBundle(worker.clone()))
                    }))),
            ));
        } else if let Some(message) = &self.export.status {
            views.push(KeyedView::new(
                "text-export-status",
                Button::new()
                    .grid_row(1)
                    .automation_id("text-export-status")
                    .automation_name(message)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .on_click(context.callback(|_| Message::Export(text_export::Action::Dismiss)))
                    .content(
                        TextBlock::new()
                            .text_wrapping(TextWrapping::Wrap)
                            .text(format!("{message}  ·  Dismiss")),
                    ),
            ));
        }
        if let Some(message) = &self.recordings.status {
            views.push(KeyedView::new(
                "recording-status",
                Button::new()
                    .grid_row(1)
                    .automation_name(message)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .on_click(context.callback(|_| Message::Recording(recordings::Action::Dismiss)))
                    .content(format!("{message}  ·  Dismiss")),
            ));
        }
        if let Some(inspection) = &self.inspection
            && self.hints.borrow().is_none()
            && self.copy_mode.borrow().is_none()
        {
            views.push(KeyedView::new(
                "terminal-inspector",
                inspection.view(self.window_height, context),
            ));
        }
        if let Some(id) = self.tabs.active_id()
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get(id)
            && tab.find.open
        {
            views.push(KeyedView::new("find", self.find_view(id, tab, context)));
        }
        if let Some(switcher) = &self.switcher {
            views.push(KeyedView::new(
                "switcher",
                match switcher {
                    WindowSwitcher::Tabs(s) => s.view(self, &search_tabs, &connections, context),
                    WindowSwitcher::Splits(map) => map.view(self, context),
                },
            ));
        }
        if let Some(picker) = &self.picker {
            views.push(KeyedView::new("pane-picker", picker.view(self, context)));
        }
        if let Some(editor) = &self.title_editor {
            views.push(KeyedView::new(editor.key(), editor.view(context)));
        }
        if let Some(dialog) = self.disconnect_dialog(context) {
            views.push(KeyedView::new("disconnect-ssh-shell", dialog));
        }
        if let Some(review) = &self.close_review {
            views.push(KeyedView::new("close-review", review.dialog(context)));
        }
        if let Some(dialog) = self.paste_dialog(context) {
            views.push(dialog);
        }
        if let Some(panel) = &self.saved_file_comparison {
            if let Some(dialog) = panel.dialog(self.tabs.active_id().is_some(), context) {
                views.push(KeyedView::new("saved-file-comparison", dialog));
            }
        } else if let Some(panel) = &self.saved_folder_comparison {
            if let Some(dialog) = panel.dialog(context) {
                views.push(KeyedView::new("saved-folder-comparison", dialog));
            }
        } else if let Some(panel) = &self.offline_copies {
            views.push(KeyedView::new(
                panel.dialog_key("offline-sftp-copies"),
                panel.dialog(Message::OfflineSftpCopies, context),
            ));
        } else if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
            && self.title_editor.is_none()
            && self.disconnect_review.is_none()
            && self.close_review.is_none()
            && tab.session.frames.load().prompt.is_none()
            && let Source::Ssh(ssh) = &tab.source
            && let Some(dialog) = tab.files.entry_dialog(
                tab.session.pane_id,
                ssh,
                tab.profile_name.is_some(),
                &self.export,
                file_drawer::PreviewReferences {
                    text: self.window_file_reference.as_ref(),
                    bytes: self.window_byte_pin.as_ref(),
                },
                context,
            )
        {
            if !self.health.open
                && !self.clipboard.is_open()
                && tab.session.prompts.current().is_none()
            {
                navigation = tab.files.log_buttons(tab.session.pane_id);
            }
            views.push(KeyedView::new(tab.files.entry_dialog_key(), dialog));
        }
        self.keyboard
            .set_navigation_buttons(navigation.unwrap_or_else(|| {
                crate::input::NavigationButtons::tools(
                    back_enabled,
                    self.toolbar_forward().is_some(),
                )
            }));
        if let Some(id) = self.tabs.active_id()
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get(id)
            && let Some(prompt) = &tab.session.frames.load().prompt
        {
            views.push(KeyedView::new(
                format!("prompt-{}", prompt.id),
                self.prompt_view(id, &tab.login, true, prompt, context),
            ));
        }
        if let Some(id) = self.tabs.active_id()
            && let Some(state) = self.tabs.get(id).and_then(|tab| tab.page.connection_test())
            && let Some(test) = &state.running
            && let Some(prompt) = &test.prompt
        {
            views.push(KeyedView::new(
                format!("test-prompt-{}", prompt.id),
                self.prompt_view(id, &test.login, false, prompt, context),
            ));
        }
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
            && let Some(message) = &tab.device_message
        {
            views.push(KeyedView::new(
                "device-message",
                Border::new()
                    .grid_row(1)
                    .vertical_alignment(VerticalAlignment::Top)
                    .background(Color::rgb(40, 42, 48))
                    .padding(10.0)
                    .content(
                        TextBlock::new()
                            .text(message)
                            .text_wrapping(TextWrapping::Wrap),
                    ),
            ));
        }
        self.overlay_visible.set(views.len() > base_layers);
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .background(Color::rgb(14, 16, 20))
            .keyed_children(views)
    }
}

#[cfg(feature = "ui-smoke")]
impl TerminalApp {
    fn smoke_step(&mut self, step: u8, context: &ComponentContext<Self>) {
        if std::env::var_os("W11TERM_DISCOVERY_SMOKE").is_some() {
            self.discovery_smoke_step(step, context);
            return;
        }
        if std::env::var_os("W11TERM_DURABLE_SMOKE").is_some() {
            self.durable_smoke_step(step, context);
            return;
        }
        if let Some(dir) = std::env::var_os("W11TERM_LOCAL_SMOKE") {
            self.local_smoke_step(step, std::path::Path::new(&dir), context);
            return;
        }
        if std::env::var_os("W11TERM_FILE_SMOKE").is_some() {
            self.file_smoke_step(step, context);
            return;
        }
        if std::env::var_os("W11TERM_IMPORT_SMOKE").is_some() {
            self.import_smoke_step(step, context);
            return;
        }
        if let Some(path) = std::env::var_os("W11TERM_UIA_SMOKE") {
            self.accessibility_smoke(step, std::path::Path::new(&path), context);
            return;
        }
        if let Some(path) = std::env::var_os("W11TERM_WORD_SELECTION_SMOKE") {
            self.word_selection_smoke(std::path::Path::new(&path), context);
            return;
        }
        if let Some(path) = std::env::var_os("W11TERM_SCROLLBAR_SMOKE") {
            self.scrollbar_pointer_smoke(std::path::Path::new(&path), context);
            return;
        }
        if std::env::var_os("W11TERM_IME_SMOKE").is_some() {
            self.ime_smoke_step(step, context);
            return;
        }
        if std::env::var_os("W11TERM_WORKSPACE_SMOKE").is_some() {
            self.workspace_smoke_step(step, context);
            return;
        }
        if std::env::var_os("W11TERM_SPLIT_SMOKE").is_some() {
            self.split_smoke_step(step, context);
            return;
        }
        if std::env::var_os("W11TERM_PROFILE_SMOKE").is_some() {
            self.profile_smoke_step(step, context);
            return;
        }
        if std::env::var_os("W11TERM_PLAYER_SMOKE").is_some() {
            self.player_smoke_step(step, context);
            return;
        }
        if std::env::var_os("W11TERM_SEARCH_SMOKE").is_some() {
            self.search_smoke_step(step, context);
            return;
        }
        let text = |tab: &AppTab| match &tab.page {
            Page::Terminal(tab) => tab
                .session
                .frames
                .load()
                .rows
                .iter()
                .map(|l| l.as_str().to_string())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        match step {
            0 => {
                if let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page {
                    // Seed lab geometry before typing: native first-paint timing varies when
                    // the smoke window starts behind another window or a release build.
                    tab.session
                        .input
                        .send(Command::Resize(TerminalSize {
                            pixel_width: 800,
                            pixel_height: 600,
                            ..Default::default()
                        }))
                        .unwrap();
                    tab.session
                        .input
                        .send(Command::Text("tab-one".into()))
                        .unwrap();
                }
            }
            1 => self.open("Second lab".into(), Source::Demo, None, context),
            2 => {
                if let Page::Terminal(tab) = &self.tabs.get(2).unwrap().page {
                    tab.session
                        .input
                        .send(Command::Resize(TerminalSize {
                            pixel_width: 800,
                            pixel_height: 600,
                            ..Default::default()
                        }))
                        .unwrap();
                    tab.session
                        .input
                        .send(Command::Text("tab-two".into()))
                        .unwrap();
                }
            }
            3 => {
                assert!(text(self.tabs.get(1).unwrap()).contains("tab-one"));
                assert!(text(self.tabs.get(2).unwrap()).contains("tab-two"));
                self.tabs.select(1);
                self.activate(context);
                if std::env::var_os("W11TERM_INTERACTION_SMOKE").is_some() {
                    assert!(std::env::var_os("W11TERM_SETTINGS_PATH").is_some());
                    self.update(
                        Message::Interaction(InteractionField::CopyOnSelect, false),
                        context,
                    );
                    let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get(1)
                    else {
                        panic!()
                    };
                    let frame = tab.session.frames.load();
                    let (row, col) = frame
                        .rows
                        .iter()
                        .enumerate()
                        .find_map(|(row, line)| line.as_str().find("tab-one").map(|col| (row, col)))
                        .expect("text to select");
                    let metrics = self.metrics.get();
                    let pointer = |col| PointerEventInfo {
                        x: (PADDING + (col as f32 + 0.1) * metrics.cell_width) as f64,
                        y: (PADDING + (row as f32 + 0.1) * metrics.cell_height) as f64,
                        is_left_button_pressed: true,
                        ..Default::default()
                    };
                    self.pointer(1, pointer(col), MouseEventKind::Press, context);
                    self.pointer(1, pointer(col + 6), MouseEventKind::Move, context);
                    self.update(Message::CaptureLost(1), context);
                    self.pointer(
                        1,
                        PointerEventInfo {
                            is_left_button_pressed: false,
                            ..pointer(col + 6)
                        },
                        MouseEventKind::Release,
                        context,
                    );
                    let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.get(1)
                    else {
                        panic!()
                    };
                    assert_eq!(
                        tab.selection.borrow().as_ref().unwrap().text(&frame, true),
                        "tab-one"
                    );
                    self.switch_tabs(1, context);
                    assert_eq!(self.tabs.active_id(), Some(1));
                    assert!(self.switcher.is_some());
                }
            }
            4 => {
                if std::env::var_os("W11TERM_INTERACTION_SMOKE").is_some() {
                    self.finish_switcher(false, context);
                    assert_eq!(self.tabs.active_id(), Some(1));
                    self.switch_tabs(1, context);
                    self.finish_switcher(true, context);
                    assert_eq!(self.tabs.active_id(), Some(2));
                    self.tabs.select(1);
                    self.activate(context);
                    self.update(Message::Shortcut(Shortcut::Zoom(2)), context);
                    assert_eq!(self.appearance.read().unwrap().font_size, 18.0);
                    self.update(Message::Shortcut(Shortcut::ResetZoom), context);
                }
                assert!(self.tabs.reorder(&[2, 1]));
                self.sync_selection(context);
                assert_eq!(self.tabs.active_id(), Some(1));
            }
            5 => {
                self.close_tab(2, context);
                assert_eq!(self.tabs.active_id(), Some(1));
            }
            6 => {
                self.show_settings(context);
                if std::env::var_os("W11TERM_FONT_SMOKE").is_some() {
                    assert!(
                        std::env::var_os("W11TERM_SETTINGS_PATH").is_some(),
                        "font smoke needs isolated settings"
                    );
                    let current = self.appearance.read().unwrap().font_family.clone();
                    let index = self
                        .fonts
                        .iter()
                        .position(|font| font == "Cascadia Code")
                        .or_else(|| self.fonts.iter().position(|font| font != &current))
                        .unwrap_or(0);
                    let selected = self
                        .fonts
                        .get(index)
                        .expect("font smoke needs an installed curated terminal font")
                        .clone();
                    self.update(Message::Font(Some(index)), context);
                    self.update(Message::Ligatures(false), context);
                    assert_eq!(self.appearance.read().unwrap().font_family, selected);
                    assert!(!self.appearance.read().unwrap().ligatures);
                    let saved = Appearance::load(&Appearance::path().unwrap()).unwrap();
                    assert_eq!(saved.font_family, selected);
                    assert!(!saved.ligatures);
                    assert!(
                        self.appearance_error.is_none(),
                        "{:?}",
                        self.appearance_error
                    );
                }
            }
            7 => self.open_profile_draft(ProfileDraft::default(), context),
            8 => {
                assert!(!self.keyboard.has_target());
                self.save_profile(4, context);
                let Page::NewProfile(draft) = &self.tabs.get(4).unwrap().page else {
                    panic!("missing form")
                };
                assert!(draft.error.is_some());
            }
            9 => self.close_tab(4, context),
            10 => self.close_tab(3, context),
            _ => {
                assert_eq!(self.tabs.active_id(), Some(1));
                assert!(text(self.tabs.get(1).unwrap()).contains("tab-one"));
                assert!(!text(self.tabs.get(1).unwrap()).contains("tab-two"));
                eprintln!(
                    "Tabbed UI smoke passed: independent buffers, switch, reorder, close, settings, profile form"
                );
                self.close_tab(1, context);
                return;
            }
        }
        if step == 7 && std::env::var_os("W11TERM_UI_SMOKE_PAUSE").is_some() {
            return;
        }
        context.spawn_background(move |_| {
            std::thread::sleep(std::time::Duration::from_millis(500));
            Message::Smoke(step + 1)
        });
    }
    fn profile_smoke_step(&mut self, step: u8, context: &ComponentContext<Self>) {
        eprintln!("Profile UI smoke step {step}");
        match step {
            0 => {
                assert!(std::env::var_os("W11TERM_DATA_DIR").is_some());
                assert_eq!(self.tabs.get(1).unwrap().ssh_profile_name(), Some("typo"));
                self.update(tab_menu_message("Mute: Off".into()), context);
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                assert!(tab.session.player.read().unwrap().mute);
                // Another connection may display the same label without belonging to that profile.
                self.open("typo".into(), Source::Demo, None, context);
                let ad_hoc = self.tabs.active_id().unwrap();
                self.update(tab_menu_message("Mute: Off".into()), context);
                self.update(tab_menu_message("Mute: On".into()), context);
                assert!(self.store.load().unwrap()["typo"].player.mute);
                let Page::Terminal(named) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                assert!(named.session.player.read().unwrap().mute);
                self.close_tab(ad_hoc, context);
                self.show_settings(context);
                self.edit_profile("typo".into(), context);
            }
            1 => {
                let id = self.tabs.active_id().unwrap();
                let Page::NewProfile(draft) = &self.tabs.get(id).unwrap().page else {
                    panic!()
                };
                assert_eq!(draft.name, "typo");
                assert_eq!(draft.host, "127.0.0.1");
                assert_eq!(draft.color_scheme, ColorScheme::Default);
                assert_eq!(
                    draft.terminal_type().unwrap().as_str(),
                    TerminalType::DEFAULT
                );
                assert_eq!(
                    draft.authentication, 1,
                    "native mounting changed the saved auth choice"
                );
                self.update(Message::Edit(id, Field::Name, "other".into()), context);
                self.save_profile_action(id, false, context);
                let Page::NewProfile(draft) = &self.tabs.get(id).unwrap().page else {
                    panic!()
                };
                assert!(draft.error.as_ref().unwrap().contains("already exists"));
                self.update(Message::Edit(id, Field::Name, "corrected".into()), context);
                self.update(Message::Auth(id, Some(2)), context);
                self.update(Message::TerminalPreset(id, Some(1)), context);
                self.update(
                    Message::ProfileColorScheme(id, ColorScheme::OneHalfDark),
                    context,
                );
                self.update(
                    Message::Edit(
                        id,
                        Field::Port,
                        std::env::var("W11TERM_PROFILE_SMOKE_PORT").unwrap(),
                    ),
                    context,
                );
                self.save_profile_action(id, false, context);
                let Page::NewProfile(draft) = &self.tabs.get(id).unwrap().page else {
                    panic!()
                };
                assert!(draft.saved, "{:?}", draft.error);
                assert!(self.catalog.profiles.contains_key("corrected"));
                assert!(!self.catalog.profiles.contains_key("typo"));
                assert_eq!(self.tabs.get(1).unwrap().profile_name(), Some("corrected"));
                assert_eq!(self.tabs.get(1).unwrap().label, "corrected");
                let count = self.tabs.entries().len();
                self.edit_profile("corrected".into(), context);
                assert_eq!(self.tabs.entries().len(), count);
                self.open_profile_draft(ProfileDraft::default(), context);
                let blank = self.tabs.active_id().unwrap();
                assert_ne!(blank, id);
                self.close_tab(blank, context);
                self.tabs.select(id);
                self.activate(context);
            }
            2 => {
                let id = self.tabs.active_id().unwrap();
                let Page::NewProfile(draft) = &self.tabs.get(id).unwrap().page else {
                    panic!()
                };
                assert_eq!(draft.authentication, 2);
                assert!(draft.error.is_none());
                assert!(draft.saved, "native reconciliation cleared saved state");
                let document: serde_json::Value = serde_json::from_slice(
                    &std::fs::read(std::env::var_os("W11TERM_PROFILE_SMOKE_CONFIG").unwrap())
                        .unwrap(),
                )
                .unwrap();
                assert_eq!(document["custom"], 42);
                assert_eq!(document["profiles"]["other"]["custom"], 99);
                assert_eq!(self.tabs.entries().len(), 3);
                self.save_profile(id, context);
            }
            30 => {
                let copy = self.tabs.active_id().unwrap();
                let Page::NewProfile(draft) = &self.tabs.get(copy).unwrap().page else {
                    panic!("expected copy form")
                };
                assert!(matches!(draft.origin, DraftOrigin::Copy(_)));
                assert_eq!(draft.name, "corrected copy");
                assert_eq!(draft.terminal_type().unwrap().as_str(), TerminalType::SIXEL);
                assert_eq!(draft.color_scheme, ColorScheme::OneHalfDark);
                assert_eq!(draft.authentication, 2);
                self.update(Message::Edit(copy, Field::Name, "second".into()), context);
                self.update(Message::TerminalPreset(copy, Some(2)), context);
                self.update(
                    Message::ProfileColorScheme(copy, ColorScheme::OneHalfLight),
                    context,
                );
                self.update(
                    Message::Edit(copy, Field::CustomTerminal, "vt220".into()),
                    context,
                );
                self.update(Message::SaveProfileOnly(copy), context);
                assert!(
                    self.catalog.profiles.contains_key("corrected")
                        && self.catalog.profiles.contains_key("second")
                );
                let profiles = self.store.load().unwrap();
                assert_eq!(profiles["second"].terminal_type.as_str(), "vt220");
                assert_eq!(profiles["second"].color_scheme, ColorScheme::OneHalfLight);
                assert_eq!(profiles["corrected"].color_scheme, ColorScheme::OneHalfDark);
                self.update(Message::DeleteProfile(copy), context);
            }
            31 => {
                let copy = self.tabs.active_id().unwrap();
                self.update(Message::ConfirmDeleteProfile(copy, false), context);
                assert!(self.store.load().unwrap().contains_key("second"));
                self.update(Message::DeleteProfile(copy), context);
                self.update(Message::ConfirmDeleteProfile(copy, true), context);
                assert!(!self.store.load().unwrap().contains_key("second"));
                self.edit_profile("corrected".into(), context);
                self.update(
                    Message::DeleteProfile(self.tabs.active_id().unwrap()),
                    context,
                );
            }
            32 => {
                let editor = self.tabs.active_id().unwrap();
                let existing = self.tabs.entries().iter().find(|entry| {
                    entry.value.ssh_profile_name() == Some("corrected")
                        && matches!(&entry.value.page, Page::Terminal(live) if live.session.frames.load().connection_generation > 0)
                }).expect("save-and-connect pane is connected to the loopback peer");
                let pane = existing.value.pane_id().unwrap();
                let entry = existing.id;
                let options = self.catalog.profiles["corrected"].clone();
                self.update(Message::ConfirmDeleteProfile(editor, true), context);
                assert!(!self.catalog.profiles.contains_key("corrected"));
                self.store.add("corrected", &options).unwrap();
                self.catalog = self.store.catalog().unwrap();
                let Page::Terminal(live) = &self.tabs.get(entry).unwrap().page else {
                    panic!("connection was closed")
                };
                assert_eq!(live.profile_name, None);
                assert_eq!(live.session.pane_id, pane);
                assert!(live.session.frames.load().connection_generation > 0);
                let before = std::fs::read(self.store.path()).unwrap();
                self.open_profile_draft(ProfileDraft::default(), context);
                let once = self.tabs.active_id().unwrap();
                self.update(Message::ConnectOnce(once), context);
                let Page::NewProfile(draft) = &mut self.tabs.get_mut(once).unwrap().page else {
                    panic!("Invalid one-off connection should leave the form open");
                };
                assert_eq!(draft.error.as_deref(), Some("Enter a host and user"));
                **draft = ProfileDraft::from_options(String::new(), &options);
                self.update(Message::ConnectOnce(once), context);
                assert!(matches!(
                    &self.tabs.get(once).unwrap().page,
                    Page::Terminal(_)
                ));
                assert_eq!(std::fs::read(self.store.path()).unwrap(), before);
            }
            33..=52 => {
                let Page::Terminal(live) = &self.tabs.active().unwrap().page else {
                    panic!("Expected a one-off SSH pane")
                };
                assert!(live.profile_name.is_none());
                if live.session.frames.load().connection_generation == 0 {
                    assert!(step < 52, "one-off SSH connection did not become ready");
                } else {
                    eprintln!(
                        "Profile UI smoke passed: profile edits, live pane identity, saved and one-off connections"
                    );
                    self.update(Message::CloseWindow, context);
                    return;
                }
            }
            _ => {
                let id = self.tabs.active_id().unwrap();
                let Page::Terminal(tab) = &self.tabs.get(id).unwrap().page else {
                    panic!("Save and connect did not open a terminal")
                };
                let pane_id = tab.session.pane_id;
                assert_ne!(pane_id, id, "utility tabs should not allocate pane IDs");
                assert_eq!(self.tab_for_pane(pane_id), Some(id));
                if tab.session.frames.load().connection_generation == 0 {
                    assert!(step < 24, "loopback connection did not become ready");
                } else {
                    assert_eq!(self.tabs.get(id).unwrap().label, "corrected");
                    assert_eq!(tab.profile_name.as_deref(), Some("corrected"));
                    self.update(tab_menu_message("Remote named sounds: Off".into()), context);
                    assert!(
                        self.store.load().unwrap()["corrected"]
                            .player
                            .remote_sounds_enabled()
                    );
                    assert!(matches!(self.tabs.get(1).unwrap().page, Page::Terminal(_)));
                    self.edit_profile("corrected".into(), context);
                    self.update(
                        Message::DuplicateProfile(self.tabs.active_id().unwrap()),
                        context,
                    );
                    context.spawn_background(move |_| {
                        std::thread::sleep(Duration::from_millis(500));
                        Message::Smoke(30)
                    });
                    return;
                }
            }
        }
        context.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(500));
            Message::Smoke(step + 1)
        });
    }
    fn player_smoke_step(&mut self, step: u8, context: &ComponentContext<Self>) {
        use w11term::prompts::{Answer, AuthenticationEndpoint, Challenge, Question};
        eprintln!("Player UI smoke step {step}");
        match step {
            0 | 2 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                let prompts = tab.session.prompts.clone();
                context.spawn_background(move |_| {
                    let question = if step == 0 {
                        Question::HostKey {
                            host: "loopback.test".into(),
                            port: 22,
                            host_key_alias: None,
                            algorithm: "ssh-ed25519".into(),
                            fingerprint: "SHA256:test-fingerprint".into(),
                        }
                    } else {
                        Question::authentication(
                            AuthenticationEndpoint::new("loopback.test", 22, "pilot", true),
                            "Isolated native prompt test".into(),
                            vec![
                                Challenge {
                                    label: "Account".into(),
                                    echo: true,
                                },
                                Challenge {
                                    label: "Password".into(),
                                    echo: false,
                                },
                            ],
                        )
                    };
                    let answer = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap()
                        .block_on(prompts.ask(question))
                        .unwrap();
                    if step == 0 {
                        assert!(matches!(answer, Answer::Trust(true)));
                    } else {
                        assert!(
                            matches!(answer, Answer::Authentication(ref v) if v.len() == 2
                            && v[0].as_str() == "pilot" && v[1].as_str() == "secret")
                        );
                    }
                    Message::Smoke(step + 2)
                });
                context.spawn_background(move |_| {
                    std::thread::sleep(Duration::from_millis(500));
                    Message::Smoke(step + 1)
                });
            }
            1 | 3 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                let prompt = tab.session.prompts.current().unwrap();
                assert_eq!(tab.prompt_id, Some(prompt.id));
                assert!(!self.keyboard.has_target());
                let pane = tab.session.pane_id;
                // An otherwise valid Back destination must stay put behind
                // both the host-key dialog and the authentication dialog.
                self.diagnostics_open = true;
                assert!(self.toolbar_back().is_none());
                self.update(Message::Shortcut(Shortcut::NavigateBack), context);
                assert!(self.diagnostics_open);
                self.diagnostics_open = false;
                self.update(Message::TabTitle(tab_title::Action::ShowWindow), context);
                assert!(self.title_editor.is_none());
                self.update(Message::MoveTabToWindow, context);
                assert!(
                    self.outgoing.is_none(),
                    "a pending SSH prompt opened another window"
                );
                assert_eq!(self.tab_for_pane(pane), Some(1));
                assert!(
                    self.window_error
                        .as_deref()
                        .is_some_and(|e| e.contains("SSH prompt"))
                );
                self.update(
                    tab_menu_message("Move pane to existing tab…".into()),
                    context,
                );
                assert!(
                    self.picker.is_none(),
                    "a pane move cannot take focus from an SSH prompt"
                );
                if step == 3 {
                    self.update(
                        Message::PromptEdit(1, prompt.id, 0, "pilot".into()),
                        context,
                    );
                    self.update(
                        Message::PromptEdit(1, prompt.id, 1, "secret".into()),
                        context,
                    );
                }
                self.update(
                    Message::PromptReply(1, prompt.id, ContentDialogResult::Primary),
                    context,
                );
            }
            4 => {
                self.windows.borrow_mut().remember("ui-smoke").unwrap();
                self.update(Message::Shortcut(Shortcut::Fullscreen), context);
                assert!(self.windows.borrow().fullscreen());
                context.spawn_background(|_| {
                    std::thread::sleep(Duration::from_millis(250));
                    Message::Smoke(5)
                });
            }
            5 => {
                let expected = {
                    let windows = self.windows.borrow();
                    let placement = &windows.profiles["ui-smoke"];
                    (placement.cols, placement.rows)
                };
                self.windows.borrow_mut().remember("ui-smoke").unwrap();
                {
                    let windows = self.windows.borrow();
                    let placement = &windows.profiles["ui-smoke"];
                    assert_eq!(
                        (placement.cols, placement.rows),
                        expected,
                        "fullscreen replaced the saved normal grid"
                    );
                }
                self.update(Message::Shortcut(Shortcut::Fullscreen), context);
                assert!(!self.windows.borrow().fullscreen());
                self.open_profile_draft(ProfileDraft::default(), context);
                context.spawn_background(|_| {
                    std::thread::sleep(Duration::from_millis(250));
                    Message::Smoke(6)
                });
            }
            6 => {
                assert!(!self.keyboard.has_target());
                let id = self.tabs.active_id().unwrap();
                self.update(Message::DraftPlayer(id, "rustmush".into(), true), context);
                let Page::NewProfile(draft) = &self.tabs.get(id).unwrap().page else {
                    panic!()
                };
                assert_eq!(draft.authentication, 3);
                assert!(draft.player.game_mode);
                assert!(!draft.player.alternate_scroll_enabled());
                self.update(
                    Message::DraftPlayer(id, "alternate_scroll".into(), false),
                    context,
                );
                let Page::NewProfile(draft) = &self.tabs.get(id).unwrap().page else {
                    panic!()
                };
                assert!(
                    draft.player.alternate_scroll.is_none(),
                    "native reconciliation overwrote automatic policy"
                );
                self.update(
                    Message::DraftPlayer(id, "alternate_scroll".into(), true),
                    context,
                );
                let Page::NewProfile(draft) = &self.tabs.get(id).unwrap().page else {
                    panic!()
                };
                assert_eq!(draft.player.alternate_scroll, Some(true));
                eprintln!(
                    "Player UI smoke passed: trust and private/native prompts, fullscreen roundtrip, wizard wheel policy."
                );
                let _ = context.window().request_close();
            }
            _ => {}
        }
    }
    fn search_smoke_step(&mut self, step: u8, context: &ComponentContext<Self>) {
        eprintln!("Search UI smoke step {step}");
        match step {
            0 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                tab.session
                    .input
                    .send(Command::Text(
                        (0..80).map(|i| format!("needle-{i:03}\r")).collect(),
                    ))
                    .unwrap();
            }
            1 => {
                let mut prefs = self.appearance.read().unwrap().interaction.clone();
                prefs.scroll_to_zoom = false;
                self.keyboard.set_preferences(prefs);
                assert!(
                    self.keyboard.smoke_wheel(120),
                    "native wheel callback must consume the event"
                );
            }
            2 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                assert!(
                    tab.session.frames.load().scroll_offset > 0,
                    "native wheel did not scroll history"
                );
                self.find(false, None, context);
            }
            3 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                assert!(
                    tab.find.open && tab.find.focused,
                    "find textbox did not receive native focus"
                );
                self.update(Message::FindEdit(1, "needle-000".into()), context);
            }
            4 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                let frame = tab.session.frames.load();
                let search = frame.search.as_ref().expect("search snapshot");
                assert_eq!(search.total, 1);
                assert!(!search.visible.is_empty());
                assert!(frame.scroll_offset > 0);
                self.update(Message::FindEdit(1, "needle-".into()), context);
            }
            5 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                let frame = tab.session.frames.load();
                assert_eq!(frame.search.as_ref().unwrap().total, 80);
                assert_eq!(frame.search.as_ref().unwrap().selected, Some(0));
                self.find(false, Some(FindMove::Step(1)), context);
            }
            6 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                assert_eq!(
                    tab.session.frames.load().search.as_ref().unwrap().selected,
                    Some(1)
                );
                self.open("Second search lab".into(), Source::Demo, None, context);
            }
            7 => {
                let Page::Terminal(tab) = &self.tabs.get(2).unwrap().page else {
                    panic!()
                };
                assert!(!tab.find.open);
                assert!(tab.find.query.is_empty());
                self.tabs.select(1);
                self.activate(context);
            }
            8 => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                assert!(tab.find.open && tab.find.focused);
                assert_eq!(tab.find.query, "needle-");
                self.find(true, None, context);
            }
            _ => {
                let Page::Terminal(tab) = &self.tabs.get(1).unwrap().page else {
                    panic!()
                };
                assert!(!tab.find.open);
                assert!(tab.session.frames.load().search.is_none());
                eprintln!(
                    "Search UI smoke passed: native wheel, textbox focus, scrollback matches/highlights, navigation, independent tabs, restore focus, Escape close"
                );
                let _ = context.window().request_close();
                return;
            }
        }
        context.spawn_background(move |_| {
            std::thread::sleep(Duration::from_millis(400));
            Message::Smoke(step + 1)
        });
    }
}

#[cfg(test)]
mod find_tests {
    use super::Find;
    use w11term::search::{MAX_QUERY_BYTES, SearchSnapshot};

    #[test]
    fn find_selected_text_never_opens_a_queued_gesture_in_a_retargeted_pane_or_login() {
        use super::clipboard_paste::Origin;
        let origin = Origin {
            pane: 3,
            group: 4,
            connection: 5,
        };
        assert!(Find::same_origin(Some(origin), Some(origin)));
        for current in [
            None,
            Some(Origin { pane: 6, ..origin }),
            Some(Origin { group: 6, ..origin }),
            Some(Origin {
                connection: 6,
                ..origin
            }),
        ] {
            assert!(!Find::same_origin(Some(origin), current));
        }
        assert!(!Find::same_origin(None, None));
    }

    #[test]
    fn find_selected_text_only_seeds_the_original_open_search_and_keeps_match_case() {
        let mut find = Find {
            query: "old.*".into(),
            regex: true,
            sensitive: true,
            epoch: 5,
            ..Default::default()
        };
        assert!(!find.accept_selection(5, "after close".into()));
        find.open = true;
        assert!(!find.accept_selection(4, "prior opening".into()));
        assert!(find.regex && find.sensitive);
        assert_eq!(find.query, "old.*");
        assert!(find.accept_selection(5, "雪[.]".into()));
        assert!(!find.regex && find.sensitive);
        assert_eq!(find.query, "雪[.]");
    }

    #[test]
    fn oversized_regex_retains_one_complete_overflowing_character() {
        let prefix = "a".repeat(MAX_QUERY_BYTES - 1);
        let mut regex = format!("{prefix}🦀rest");
        let mut literal = regex.clone();
        Find::limit_query(&mut regex, true);
        Find::limit_query(&mut literal, false);
        assert_eq!(regex, format!("{prefix}🦀"));
        assert_eq!(literal, prefix);
    }

    #[test]
    fn status_ignores_an_earlier_query_or_option_during_debounce() {
        let find = Find {
            query: "abc".into(),
            regex: true,
            sensitive: true,
            ..Find::default()
        };
        let result = SearchSnapshot {
            query: find.query.clone(),
            regex: true,
            sensitive: true,
            total: 3,
            selected: Some(0),
            ..SearchSnapshot::default()
        };
        assert_eq!(find.status(Some(&result)), "1 / 3");
        for stale in [
            SearchSnapshot {
                whole_word: true,
                ..result.clone()
            },
            SearchSnapshot {
                query: "ab".into(),
                ..result.clone()
            },
            SearchSnapshot {
                regex: false,
                ..result.clone()
            },
            SearchSnapshot {
                sensitive: false,
                ..result
            },
        ] {
            assert_eq!(find.status(Some(&stale)), "Searching…");
        }
    }
}

#[cfg(test)]
mod profile_ui_tests {
    use super::*;

    #[test]
    fn tab_color_labels_keep_the_pin_and_report_the_color_to_accessibility() {
        assert_eq!(
            tab_header_content("Production".into(), true, TabColor::Red, 2),
            (
                "• 2  📌 🔴 Production".into(),
                "Pinned: Production (Red tab)".into()
            )
        );
        assert_eq!(
            tab_header_content("Terminal".into(), false, TabColor::None, 0),
            ("Terminal".into(), "Terminal".into())
        );
        assert_eq!(
            tab_header_content("Terminal".into(), false, TabColor::None, 38),
            ("• 9+  Terminal".into(), "Terminal".into())
        );
    }

    #[test]
    fn arrangement_shortcuts_and_menu_bind_only_the_offered_shape_and_tab() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(());
        let right = tabs.split(left, (), Axis::Columns).unwrap();
        tabs.split(right, (), Axis::Rows).unwrap();
        let offered = tabs.pane_balance().unwrap();
        for (preset, action) in PaneArrangement::PRESETS {
            let binding = action.binding();
            assert!(
                matches!(tab_menu_message(format!("{}    F8", binding.label)),
                Message::Shortcut(Shortcut::ArrangePanes(kind)) if kind == preset)
            );
            let mut menu = PaneArrangement::default();
            assert!(matches!(menu.arrange(preset), Message::ControlIdle));
            menu.presets.push((preset, offered.clone()));
            assert!(matches!(menu.arrange(preset),
                Message::BalancePanes(target, Some(kind)) if kind == preset && target == offered));
            for (other, _) in PaneArrangement::PRESETS {
                if other != preset {
                    assert!(matches!(menu.arrange(other), Message::ControlIdle));
                }
            }
        }
    }

    #[test]
    fn balance_actions_keep_the_offered_layout_after_geometry_or_tab_changes() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(());
        let right = tabs.split(left, (), Axis::Columns).unwrap();
        tabs.set_ratio(&[], 0.3);
        let offered = PaneArrangement {
            balance: tabs.pane_balance(),
            ..Default::default()
        };
        assert!(matches!(
            tab_menu_message("Balance panes    F8".into()),
            Message::Shortcut(Shortcut::BalancePanes)
        ));
        assert!(matches!(
            PaneArrangement::default().balance(),
            Message::ControlIdle
        ));
        let Message::BalancePanes(original, None) = offered.balance() else {
            unreachable!()
        };
        let measure =
            |target: &PaneBalance| target.measure(6.0, |_, _| Some((160.0, 16.0))).unwrap();
        let other = tabs.insert(());
        tabs.split(other, (), Axis::Columns);
        assert!(!tabs.balance_panes(measure(&original)));
        tabs.select(right);
        tabs.set_ratio(&[], 0.4);
        assert!(!tabs.balance_panes(measure(&original)));
        let fresh = tabs.pane_balance().unwrap();
        assert_ne!(
            command_palette::CommandId::BalancePanes(original),
            command_palette::CommandId::BalancePanes(fresh.clone())
        );
        assert!(tabs.balance_panes(measure(&fresh)));
        assert_eq!(tabs.active_id(), Some(right));
    }

    #[test]
    fn swap_actions_use_the_neighbors_offered_when_invoked() {
        let mut tabs = Tabs::default();
        let first = tabs.insert(());
        let second = tabs.split(first, (), Axis::Columns).unwrap();
        let third = tabs.split(second, (), Axis::Rows).unwrap();
        tabs.select(second);
        let arrangement = PaneArrangement::for_tab(&tabs);
        let action = KeyAction::SwapWithLargestSplit;
        assert_eq!(Shortcut::from(action), Shortcut::SwapWithLargestSplit);
        assert!(matches!(
            tab_menu_message(format!("{}    F17", action.binding().label)),
            Message::Shortcut(Shortcut::SwapWithLargestSplit)
        ));
        let Message::SwapPanes(largest) = arrangement.swap_largest() else {
            unreachable!()
        };
        assert_eq!(largest.panes(), [second, first]);
        for (action, direction, available) in [
            (KeyAction::SwapPaneLeft, Direction::Left, true),
            (KeyAction::SwapPaneRight, Direction::Right, false),
            (KeyAction::SwapPaneUp, Direction::Up, false),
            (KeyAction::SwapPaneDown, Direction::Down, true),
        ] {
            assert_eq!(Shortcut::from(action), Shortcut::SwapPane(direction));
            let label = format!("{}    F8", action.binding().label);
            let Message::Shortcut(Shortcut::SwapPane(parsed)) = tab_menu_message(label) else {
                panic!("missing pane swap for {action:?}");
            };
            assert_eq!(parsed, direction);
            assert_eq!(
                matches!(arrangement.message(parsed), Message::SwapPanes(_)),
                available
            );
        }
        let Message::SwapPanes(pending) = arrangement.message(Direction::Left) else {
            unreachable!()
        };
        tabs.select(third);
        assert!(!tabs.swap_panes(pending));
        let fresh = tabs.pane_swap(Direction::Left).unwrap();
        assert_ne!(
            command_palette::CommandId::SwapPanes(pending),
            command_palette::CommandId::SwapPanes(fresh)
        );
    }

    #[test]
    fn rename_actions_keep_the_offered_tab_and_pane_with_custom_chords() {
        assert!(matches!(
            bind_tab_action(tab_menu_message("Rename tab…    F13".into()), Some(41)),
            Message::TabTitle(tab_title::Action::ShowGroup(41))
        ));
        assert!(matches!(
            bind_tab_action(Message::Shortcut(KeyAction::RenameTab.into()), None),
            Message::ControlIdle
        ));
        assert!(matches!(
            tab_menu_message("Rename focused pane…    F14".into()),
            Message::Shortcut(Shortcut::RenamePane)
        ));
        assert!(matches!(
            tab_title::show_pane(Some((3, 41))),
            Message::TabTitle(tab_title::Action::ShowPane(3, 41))
        ));
        assert!(matches!(
            tab_menu_message("Rename window…    F15".into()),
            Message::Shortcut(Shortcut::RenameWindow)
        ));
    }

    #[test]
    fn duplicate_tab_actions_capture_the_group_at_invocation() {
        for action in [
            tab_menu_message("Duplicate tab layout in current folders    F8".into()),
            Message::Shortcut(KeyAction::DuplicateTabLayoutInCurrentFolders.into()),
        ] {
            assert!(matches!(
                bind_tab_action(action, Some(42)),
                Message::DuplicateTabLayout(42, DuplicateTabDestination::CurrentFolders)
            ));
        }
        for action in [
            tab_menu_message("Duplicate tab layout    F8".into()),
            Message::Shortcut(KeyAction::DuplicateTabLayout.into()),
        ] {
            assert!(matches!(
                bind_tab_action(action, Some(42)),
                Message::DuplicateTabLayout(42, DuplicateTabDestination::Tab)
            ));
        }
        assert!(matches!(
            bind_tab_action(tab_menu_message("Duplicate tab layout".into()), None),
            Message::ControlIdle
        ));
        assert!(matches!(
            bind_tab_action(
                tab_menu_message("Duplicate tab layout in new window    F8".into()),
                Some(42)
            ),
            Message::DuplicateTabLayout(42, DuplicateTabDestination::Window)
        ));
    }

    #[test]
    fn move_tab_commands_keep_the_group_of_the_invoking_menu_or_key() {
        for (action, direction) in [
            (KeyAction::MoveTabLeft, Direction::Left),
            (KeyAction::MoveTabRight, Direction::Right),
        ] {
            let label = format!("{}    F8", action.binding().label);
            for event in [tab_menu_message(label), Message::Shortcut(action.into())] {
                assert!(matches!(bind_tab_action(event, Some(42)),
                    Message::MoveTab(42, dir) if dir == direction));
            }
            assert!(matches!(
                bind_tab_action(Message::Shortcut(action.into()), None),
                Message::ControlIdle
            ));
        }
    }
    #[test]
    fn pane_menu_dispatch_preserves_profile_names_and_ignores_shortcut_labels() {
        for label in [
            "Focus right",
            "Focus right    Ctrl+Alt+Right",
            "Focus right    F8",
        ] {
            assert!(matches!(
                tab_menu_message(label.into()),
                Message::PaneNeighbor(Direction::Right)
            ));
        }
        assert!(
            matches!(tab_menu_message("Split right with tests    F8".into()),
            Message::SplitPane(Axis::Columns,Some(name)) if name=="tests    F8")
        );
        assert!(matches!(
            tab_menu_message("Move pane to existing tab…    F8".into()),
            Message::Shortcut(Shortcut::MovePaneToExistingTab)
        ));
    }
    #[test]
    fn state_labels_dispatch_the_same_action_before_and_after_toggling() {
        for (state, expected) in [(true, "Mute: On"), (false, "Mute: Off")] {
            let MenuItem::Item { label, enabled, .. } =
                state_menu_item("mute", "Mute", Some(state))
            else {
                panic!()
            };
            assert_eq!(label, expected);
            assert!(enabled);
            assert!(
                matches!(tab_menu_message(label),Message::TogglePlayer(field) if field=="mute")
            );
        }
        assert!(matches!(
            state_menu_item("mute", "Mute", None),
            MenuItem::Item { enabled: false, .. }
        ));
    }
    #[test]
    fn existing_profiles_prefill_all_authentication_modes_and_preferences() {
        let mut fresh = ProfileDraft::default();
        assert!(fresh.host_key_alias().is_none());
        fresh.host_key_alias = "  TeSt.Example  ".into();
        assert_eq!(fresh.host_key_alias().as_deref(), Some("test.example"));
        for (expected, authentication) in [
            (0, Authentication::Agent),
            (
                1,
                Authentication::identity("key", Some("key-cert.pub".into())),
            ),
            (2, Authentication::None),
            (3, Authentication::Password),
            (
                WINDOWS_VAULT_AUTH,
                Authentication::WindowsVault {
                    credential_ref: CredentialRef::generate(),
                },
            ),
            (4, Authentication::KeyboardInteractive),
            (
                SPECIFIC_AGENT_KEY_AUTH,
                Authentication::AgentKey {
                    agent_fingerprint: "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                        .parse()
                        .unwrap(),
                },
            ),
            (
                AGENT_CERTIFICATE_AUTH,
                Authentication::agent_certificate(
                    "user-cert.pub",
                    Some(
                        "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                            .parse()
                            .unwrap(),
                    ),
                ),
            ),
        ] {
            let options = SshOptions {
                host: "test.invalid".into(),
                terminal_type: Default::default(),
                color_scheme: ColorScheme::OneHalfLight,
                keepalive: SshKeepalive {
                    interval_seconds: 17,
                    max_unanswered: 4.try_into().unwrap(),
                },
                connect_timeout_seconds: Some(20.try_into().unwrap()),
                remote_starting_directory: "/srv/Pilot's Work".into(),
                font_size: Some(22.try_into().unwrap()),
                tab_color: TabColor::Purple,
                command_notifications: Default::default(),
                long_command_seconds: Default::default(),
                scrollback_lines: "0".parse().unwrap(),
                user: "pilot+character".into(),
                port: 6792,
                agent_pipe: authentication
                    .uses_agent()
                    .then(|| r"\\.\pipe\work-agent".parse().unwrap()),
                authentication,
                host_key: Some("SHA256:test".into()),
                host_key_alias: Some("cockpit.example".into()),
                dotfiles: None,
                tool_bundle: None,
                group_prompt: Some("rack-[12]>>".to_owned().try_into().unwrap()),
                proxy_jump: Vec::new(),
                local_forwards: Vec::new(),
                durable: false,
                player: w11term::options::PlayerOptions {
                    mute: true,
                    game_mode: true,
                    ..Default::default()
                },
            };
            let mut draft = ProfileDraft::from_options("existing".into(), &options);
            assert_eq!(draft.authentication, expected);
            assert_eq!(draft.ssh_options().unwrap().agent_pipe, options.agent_pipe);
            assert_eq!(
                draft.ssh_options().unwrap().authentication,
                options.authentication
            );
            assert_eq!(draft.port, "6792");
            assert_eq!(draft.connect_timeout, "20");
            assert_eq!(draft.remote_starting_directory, "/srv/Pilot's Work");
            assert_eq!(
                draft.ssh_options().unwrap().remote_starting_directory,
                options.remote_starting_directory
            );
            assert_eq!(draft.keepalive_interval, "17");
            assert_eq!(draft.keepalive_max, "4");
            assert_eq!(draft.scrollback_lines, "0");
            assert_eq!(draft.color_scheme, ColorScheme::OneHalfLight);
            assert_eq!(draft.font_size, "22");
            assert_eq!(draft.fingerprint, "SHA256:test");
            assert_eq!(draft.host, "test.invalid");
            assert_eq!(draft.host_key_alias, "cockpit.example");
            assert_eq!(draft.group_prompt, "rack-[12]>>");
            assert_eq!(
                draft.ssh_options().unwrap().group_prompt,
                options.group_prompt
            );
            assert_eq!(
                draft.ssh_options().unwrap().connect_timeout_seconds,
                options.connect_timeout_seconds
            );
            draft.connect_timeout = "0".into();
            assert!(draft.ssh_options().is_err());
            draft.connect_timeout.clear();
            assert!(
                draft
                    .ssh_options()
                    .unwrap()
                    .connect_timeout_seconds
                    .is_none()
            );
            draft.group_prompt = "[".into();
            assert!(draft.ssh_options().is_err());
            draft.group_prompt.clear();
            assert!(draft.ssh_options().unwrap().group_prompt.is_none());
            assert!(draft.player.mute && draft.player.game_mode);
            assert_eq!(draft.name, "existing");
        }
    }
}
