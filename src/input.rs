//! Raw terminal keys are routed only to the selected session. Forms have no terminal target;
//! native popup windows are excluded by the root-window check. Hooks are UI-thread-local.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use tokio::sync::mpsc;
use w11term::{
    interaction::{Interaction, TabSwitcherMode},
    pane_layout::{Arrangement, Axis, Direction},
    session::Command,
    shortcuts::{Action, KeyMap, Shortcuts},
    terminal::{FrameStore, KeyDetails, KeypadKey},
};
use wezterm_term::{KeyCode, KeyModifiers};
mod shortcut_recording;
pub(crate) use shortcut_recording::{Recorded, ShortcutRecording};
mod drawer_focus;
pub(crate) mod ime;
use windows::Win32::{
    Foundation::*,
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

mod window;
pub(crate) use window::{ReaderBinding, WindowScope, window};
use window::{with_input, with_input_mut};

#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalMode {
    Hints,
    Copy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PickerStage {
    TextSearch,
    SavedFind,
    MatchCounts,
    PaneSearch,
    PaneDestination,
    Palette,
    Profiles,
    WindowsOrTabs,
    Alerts,
    SearchSyntax,
    SavedCommands,
    Bookmarks,
    BookmarkName,
    SavedCommandValues,
    SftpFolders,
    RecentSftpFiles,
    RecentSftpLogs,
    Commands,
    ClosedHistory,
    CommandHistory,
    EditHistoryCommand,
    ComposeCommand,
    SaveDraft,
    RunningCommands,
    FuzzyCommands,
    Placement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryPickerOption {
    Folder,
    AllWindows,
    Status,
    Order,
    Output,
    Fuzzy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum KeySlot {
    Virtual(u32),
    PrintableScan(char),
    KeypadScan { scan: u32, extended: bool },
    KeypadVirtual(u32),
}

impl KeySlot {
    fn can_emit_char(self) -> bool {
        // Scanless WM_CHAR carries Unicode, not a virtual key. For example
        // the letter 'u' has the same number as VK_F6.
        match self {
            Self::PrintableScan(_) | Self::KeypadScan { .. } => true,
            Self::Virtual(key) | Self::KeypadVirtual(key) => {
                matches!(key, 0x08 | 0x09 | 0x0d | 0x1b | 0x20)
            }
        }
    }
}

struct HeldKey {
    vk: u32,
    key: KeyCode,
    details: Option<KeyDetails>,
    mirrored: bool,
}

impl HeldKey {
    fn peers<'a>(&self, peers: &'a [BroadcastTarget]) -> &'a [BroadcastTarget] {
        if self.mirrored { peers } else { &[] }
    }
}

struct State {
    read_only: Option<std::rc::Rc<std::cell::Cell<bool>>>,
    target: Option<Target>,
    broadcast: Vec<BroadcastTarget>,
    shortcut: Box<dyn Fn(Shortcut)>,
    swallowed: HashSet<KeySlot>,
    pressed: HashMap<KeySlot, HeldKey>,
    surrogate: Option<u16>,
    preferences: Interaction,
    keymap: KeyMap,
    recorder: shortcut_recording::Recorder,
    switcher_trigger: SwitchTrigger,
    selection: bool,
    profile_editor: Option<u64>,
    history_page: Option<u64>,
    analysis: Option<AnalysisTarget>,
    switcher: bool,
    grid: Option<Grid>,
    search: bool,
    find_field_focused: bool,
    draft_field_focused: bool,
    find_keys: HashMap<KeySlot, FindPress>,
    picker: Option<PickerStage>,
    picker_epoch: u64,
    local_mode: Option<LocalMode>,
    // A true entry may repeat a movement first pressed in this copy-mode session.
    local_held: HashMap<KeySlot, bool>,
    held_resize: Option<HeldResize>,
    wheel_panes: WheelPanes,
    wheel_remainder: i32,
    zoom_remainder: i32,
    modal: bool,
    navigation: NavigationButtons,
    drawer_pane: Option<(u64, &'static str)>,
    drawer_focused: bool,
    search_field: Option<SearchField>,
    focused_field: Option<FocusedField>,
    // A native button or search field can disappear before key-up or WM_CHAR.
    native_keys: HashSet<KeySlot>,
    native_late_char: Option<KeySlot>,
    game_mode: bool,
    close_handler: Option<Box<dyn Fn()>>,
    close_request: Option<Box<dyn Fn() -> bool>>,
}

pub(crate) struct BroadcastTarget {
    pub(crate) sender: mpsc::UnboundedSender<Command>,
    pub(crate) events: w11term::events::Events,
    pub(crate) connection: u64,
}

struct Target {
    sender: mpsc::UnboundedSender<Command>,
    frames: FrameStore,
}

#[derive(Clone, Copy)]
struct HeldResize {
    key: KeySlot,
    repeat: Option<(KeyModifiers, Direction)>,
}

#[derive(Clone, Copy)]
enum FindPress {
    Held,
    Navigate(KeyModifiers, Shortcut),
    Released,
}

#[derive(Default)]
struct WheelPanes {
    visible: HashMap<u64, (Target, i32)>,
    hovered: Option<u64>,
    linked: Option<(u64, i32)>,
}

impl WheelPanes {
    fn swapped(&mut self, [first, second]: [u64; 2]) {
        let replacement = match self.hovered {
            Some(id) if id == first => second,
            Some(id) if id == second => first,
            _ => return,
        };
        self.hovered = self
            .visible
            .contains_key(&replacement)
            .then_some(replacement);
    }

    fn replace(
        &mut self,
        panes: impl IntoIterator<Item = (u64, mpsc::UnboundedSender<Command>, FrameStore)>,
    ) {
        let visible: HashMap<_, _> = panes
            .into_iter()
            .map(|(id, sender, frames)| {
                let remainder = self
                    .visible
                    .get(&id)
                    .filter(|(target, _)| target.sender.same_channel(&sender))
                    .map_or(0, |(_, remainder)| *remainder);
                (id, (Target { sender, frames }, remainder))
            })
            .collect();
        // A partial notch must never be completed in a different set of splits.
        if visible.len() != self.visible.len()
            || visible.iter().any(|(id, (pane, _))| {
                self.visible
                    .get(id)
                    .is_none_or(|(old, _)| !old.sender.same_channel(&pane.sender))
            })
        {
            self.linked = None;
        }
        self.visible = visible;
        self.hovered = self.hovered.filter(|id| self.visible.contains_key(id));
    }

    fn hit(&self) -> Option<u64> {
        // The single canvas has historically accepted wheel input anywhere
        // in the terminal window. Multiple canvases require a pointer hit.
        if self.visible.len() == 1 {
            self.visible.keys().next().copied()
        } else {
            self.hovered.filter(|id| self.visible.contains_key(id))
        }
    }

    fn target(&mut self) -> Option<(&Target, &mut i32)> {
        let (target, remainder) = self.visible.get_mut(&self.hit()?)?;
        Some((target, remainder))
    }

    fn linked_steps(&mut self, delta: i16) -> Option<(u64, i32)> {
        let pane = self.hit()?;
        let (last, remainder) = self.linked.get_or_insert((pane, 0));
        if *last != pane {
            *last = pane;
            *remainder = 0;
        }
        Some((pane, wheel_steps(remainder, delta)))
    }

    fn scroll_visible(&self, lines: isize) {
        // Scroll is local and the session rechecks the active screen. Wheel
        // could deliver mouse events or arrow keys to a remote program.
        for (target, _) in self.visible.values() {
            if !target.frames.load().alternate {
                let _ = target.sender.send(Command::Scroll(lines));
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchJump {
    First,
    Last,
    PageUp,
    PageDown,
    Digit(u8),
    Backspace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabSidebarWidth {
    Narrow,
    Widen,
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InView {
    Open,
    InsertCommand,
    CopyCommand,
    CopyOutput,
    CopyMarkdown,
    Manual,
    SaveOutput,
    Explain,
    Collect,
}

impl InView {
    pub fn action(self) -> Action {
        match self {
            Self::Open => Action::InspectCommand,
            Self::InsertCommand => Action::InsertCommandInView,
            Self::CopyCommand => Action::CopyCommandInView,
            Self::CopyOutput => Action::CopyCommandOutputInView,
            Self::CopyMarkdown => Action::CopyCommandMarkdownInView,
            Self::Manual => Action::LookupCommandInView,
            Self::SaveOutput => Action::SaveCommandOutputInView,
            Self::Explain => Action::ExplainCommandInView,
            Self::Collect => Action::CollectCommandInView,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkAction {
    History { forward: bool },
    Line(bool),
    Toggle,
    Bookmark(bool),
    CommandOutput(bool),
    Failed(bool),
}

impl MarkAction {
    pub fn command(self, frame: &w11term::terminal::Snapshot) -> Option<Command> {
        match self {
            Self::History { forward } => frame.history_jump(forward),
            Self::Line(older) => {
                let view = frame.scrollback_view()?;
                let room = if older {
                    view.top > view.oldest
                } else {
                    view.top < view.live
                };
                room.then_some(Command::Scroll(if older { 1 } else { -1 }))
            }
            Self::Toggle => frame
                .bookmark_target()
                .map(Command::ToggleScrollbackBookmark),
            Self::Bookmark(older) => frame.adjacent_bookmark(older).map(Command::JumpViewport),
            Self::CommandOutput(older) => frame
                .adjacent_command_output(older)
                .map(Command::JumpViewport),
            Self::Failed(older) => frame
                .adjacent_failed_command(older)
                .map(|(view, row)| view.jump_to(Some(row))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnalysisTarget {
    pub tab: u64,
    pub sequence: u64,
    pub finder: Option<AnalysisFinder>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisFinder {
    Conversation,
    Stream,
    Scratchpad(u64),
    TerminalOutput(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisKey {
    Find,
    Next,
    Previous,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaneTextFormat {
    Plain,
    Markdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Fullscreen,
    FocusMode,
    DropDown,
    SetDropDownHeight(w11term::options::DropDownHeight),
    DropDownAutoHide,
    AppActivation(bool),
    RecordingReady,
    ToggleTabSidebar,
    ExpandSidebarTabs(bool),
    TabSidebarWidth(TabSidebarWidth),
    FitTabSidebar,
    AlwaysOnTop,
    RememberWindow,
    BeginResize,
    TaskbarCreated,
    CaretPresentationChanged,
    DrawerFocusChanged,
    NavigateBack,
    NavigateForward,
    SessionSearch(u64, u64, u64, SessionSearchKey),
    AnalysisSearch(AnalysisTarget, AnalysisKey),
    SubmitHealthLog(u64, LogNavigation),
    StepTriageSearch(u64, bool),
    CloseTriageSearch(u64),
    SubmitFileLog(u64, u64, u64, LogNavigation), // pane, generation, preview, action
    StepFilePreview(u64, u64, u64, bool),        // pane, generation, preview, forward
    StepFileChanges(u64, bool),                  // comparison, forward
    SubmitLogComparison(u64, bool),              // comparison, grouping
    SubmitFileSearch(u64, u64, u64),
    CloseFileSearch(u64, u64, u64),
    NextTab,
    PreviousTab,
    MoveTabLeft,
    MoveTabRight,
    MoveTabToPosition,
    NewTab,
    DuplicateTabLayout,
    DuplicateTabLayoutInCurrentFolders,
    DuplicateTabLayoutInNewWindow,
    ReopenClosedTab,
    ReopenClosedPane,
    CloseTab,
    SplitRight,
    SplitBelow,
    SplitAuto,
    SplitRightInCurrentDirectory,
    SplitBelowInCurrentDirectory,
    NewTabInCurrentDirectory,
    NewTabOnSshConnection,
    SplitOnSshConnection(Axis),
    CopyCurrentDirectory,
    FocusPane(Direction),
    CycleSplit { previous: bool },
    ChooseSplit,
    SwapWithSplit,
    SwapWithLargestSplit,
    FocusPreviousPane,
    FocusLastUsedSplit,
    PaneHistory { forward: bool },
    FocusUnread { previous: bool },
    FocusWaiting { previous: bool },
    MarkSourceRead,
    ShowPaneAlerts,
    ResizePane(Direction),
    SwapPane(Direction),
    ZoomPane,
    RotateSplit,
    BalancePanes,
    ArrangePanes(Arrangement),
    ApplyWorkspaceLayout,
    UndoPaneLayout,
    RedoPaneLayout,
    ClosePane,
    Select(usize),
    Copy,
    CopyOneLine,
    CopySelectionMarkdown,
    CopyPaneText(PaneTextFormat),
    Paste,
    PasteOneLine,
    PasteRaw,
    ClearSelection,
    ClearScrollback,
    ScrollMark(MarkAction),
    ScrollVisiblePage(bool),
    CommandInView(InView, Option<w11term::events::CommandLink>),
    FindBookmark,
    FindWindowBookmarks,
    Zoom(i32),
    ResetZoom,
    CommitTab,
    CancelTab,
    SwitchJump(SwitchJump),
    PreviewSplit(Direction),
    Find,
    FindNext,
    FindMark,
    FindCopy,
    FindSelect,
    FindInspect(Option<w11term::search::LineTarget>),
    FindList { preview: bool },
    FindPrevious,
    FindEdge { newest: bool },
    FindHistory { older: bool },
    FindClose,
    FindReturn,
    CommandPalette,
    PanePicker,
    FindPaneActivity,
    FindWaitingPanes,
    FindUnreadPanes,
    ManageLineAlerts,
    FindRecentPanes,
    FindSshConnections,
    FindOfflineSsh,
    FindSshPrompts,
    SshHealth,
    SftpFiles,
    FindTab,
    FindTabActivity,
    RenameTab,
    RenamePane,
    RenameWindow,
    FindWindow,
    FindWorkspace,
    FindUnsavedDrafts,
    FindAlert,
    FindRecentAddress,
    FindMatchingProfiles,
    FindProfile,
    QuickConnect,
    NewProfile,
    TestConnection(Option<u64>),
    OpenProfileInNewWindow,
    FindProfileSplit(Axis),
    FindClosedTab,
    FindClosedPane,
    FindCommandHistory,
    ComposeCommand,
    InsertDraft(u64),
    ReviewDraft(u64),
    HideDraft(u64),
    FindAllPanes,
    ToggleSelectionHighlight,
    ClearPaneHighlights,
    PickerMove(isize),
    PickerPage(isize),
    PickerAccept,
    PickerAcceptMatch,
    PickerHighlightSearch,
    PickerFillSavedCommand,
    PickerReviewSavedCommand,
    PickerComposeSavedCommand,
    PickerComposeSavedValues,
    PickerNameBookmark,
    PickerRefreshBookmarks,
    PickerCopyBookmark,
    PickerSaveBookmarkName,
    PickerCancelBookmarkName,
    PickerEditProfile,
    PickerBrowse,
    PickerProfileDetails,
    PickerTestProfile,
    PickerProfilePin,
    PickerCycleProfileDestination,
    PickerMatchingProfiles,
    PickerCopyProfileAddress,
    PickerCopySftpPath,
    PickerCopyTabAddress,
    PickerCopyPaneAddress,
    PickerComparePane,
    PickerCompareCommand,
    PickerInsertCommand,
    PickerHistoryShell,
    PickerHistoryFolder,
    PickerEditCommand,
    PickerConfirmCommandEdit,
    PickerCancelCommandEdit,
    PickerCopyCommand,
    PickerSearchHelp,
    PickerPinAction,
    PickerFollowLog,
    PickerResumeFile,
    PickerFolderShell(Option<Axis>),
    PickerReopenSeparately,
    PickerReopenInFolders,
    PickerForgetClosedItem,
    PickerCancel,
    PickerHistoryOption(HistoryPickerOption),
    PickerTextScope,
    PickerTextOrder,
    PickerTextContext,
    PickerTextContextSize,
    PickerTextRefresh,
    PickerCopyMatch,
    PickerCopyValue,
    PickerCopyAlert,
    PickerToggleAlertRead,
    PickerAlertOutput,
    PickerViewAlertCommand,
    PickerTextStep { previous: bool },
    PickerHistoryStep { previous: bool },
    HistoryStep { page: u64, previous: bool },
    PickerTextList,
    PickerSaveHistory,
    PickerToggleFuzzy,
    PaletteToggleAvailable,
    PaletteEditBinding,
    PaletteMovePin { up: bool },
    PickerWatchRunningCommand,
    PickerRunningOutput,
    PickerReviewRunningInterrupt,
    PickerConfirmRunningInterrupt,
    PickerPlace(Direction),
    KeyboardHints,
    HintKey(u32, KeyModifiers),
    HintFind { all_panes: bool },
    CopyMode,
    SelectAll,
    CopyKey(w11term::copy_mode::CopyKey),
    MovePane,
    MovePaneToNewWindow,
    MovePaneToExistingTab,
    Workspaces,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionSearchKey {
    Previous,
    Next,
    PageUp,
    PageDown,
    ClearSelection,
    Attach,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogNavigation {
    Find { previous: bool },
    Line,
    Time,
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavigationButtons {
    pub back: Option<Shortcut>,
    pub forward: Option<Shortcut>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BrowserButton {
    Back,
    Forward,
}

fn browser_button(detail: LPARAM) -> Option<BrowserButton> {
    use windows::Win32::System::SystemServices::{
        APPCOMMAND_BROWSER_BACKWARD, APPCOMMAND_BROWSER_FORWARD,
    };
    let command = (detail.0 as u32 >> 16) & !FAPPCOMMAND_MASK;
    if command == APPCOMMAND_BROWSER_BACKWARD.0 {
        Some(BrowserButton::Back)
    } else if command == APPCOMMAND_BROWSER_FORWARD.0 {
        Some(BrowserButton::Forward)
    } else {
        None
    }
}

impl NavigationButtons {
    pub fn tools(back: bool, forward: bool) -> Self {
        Self {
            back: back.then_some(Shortcut::NavigateBack),
            forward: forward.then_some(Shortcut::NavigateForward),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusedField {
    Primary,
    Line,
    Time,
    Grouping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchField {
    Sessions(u64, u64, u64), // tab, listing revision, query revision
    Files(u64, u64, u64),    // pane, connection generation, search serial
    FileLog(u64, u64, u64),  // pane, connection generation, preview serial
    FilePreview(u64, u64, u64),
    FileChanges(u64),
    HealthLog(u64),
    LogComparison(u64),
    HealthInventory,
    TriageComparison,
    TriageSearch(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchFieldOwner {
    Sessions(u64),
    Files(u64),
    FileLog(u64, u64, u64),
    FilePreview(u64, u64, u64),
    FileChanges(u64),
    HealthLog(u64),
    LogComparison(u64),
    HealthInventory,
    TriageComparison,
    TriageSearch(u64),
}

impl SearchField {
    fn owner(self) -> SearchFieldOwner {
        match self {
            Self::Sessions(tab, ..) => SearchFieldOwner::Sessions(tab),
            Self::Files(pane, ..) => SearchFieldOwner::Files(pane),
            Self::FilePreview(pane, generation, preview) => {
                SearchFieldOwner::FilePreview(pane, generation, preview)
            }
            Self::FileChanges(id) => SearchFieldOwner::FileChanges(id),
            Self::FileLog(pane, generation, preview) => {
                SearchFieldOwner::FileLog(pane, generation, preview)
            }
            Self::HealthLog(id) => SearchFieldOwner::HealthLog(id),
            Self::LogComparison(id) => SearchFieldOwner::LogComparison(id),
            Self::HealthInventory => SearchFieldOwner::HealthInventory,
            Self::TriageComparison => SearchFieldOwner::TriageComparison,
            Self::TriageSearch(id) => SearchFieldOwner::TriageSearch(id),
        }
    }

    fn shortcut(self, focused: FocusedField, vk: u32, mods: KeyModifiers) -> Option<Shortcut> {
        use FocusedField::*;
        if vk == 0x0d {
            let navigation = match focused {
                Primary if (mods - KeyModifiers::SHIFT).is_empty() => Some(LogNavigation::Find {
                    previous: mods.contains(KeyModifiers::SHIFT),
                }),
                Line if mods.is_empty() => Some(LogNavigation::Line),
                Time if mods.is_empty() => Some(LogNavigation::Time),
                _ => None,
            };
            match self {
                Self::HealthLog(id) => return Some(Shortcut::SubmitHealthLog(id, navigation?)),
                Self::TriageSearch(id) => {
                    let LogNavigation::Find { previous } = navigation? else {
                        return None;
                    };
                    return Some(Shortcut::StepTriageSearch(id, !previous));
                }
                Self::FileChanges(id) => {
                    let LogNavigation::Find { previous } = navigation? else {
                        return None;
                    };
                    return Some(Shortcut::StepFileChanges(id, !previous));
                }
                Self::FilePreview(pane, generation, preview) => {
                    let LogNavigation::Find { previous } = navigation? else {
                        return None;
                    };
                    return Some(Shortcut::StepFilePreview(
                        pane, generation, preview, !previous,
                    ));
                }
                Self::FileLog(pane, generation, preview) => {
                    return Some(Shortcut::SubmitFileLog(
                        pane,
                        generation,
                        preview,
                        navigation?,
                    ));
                }
                _ => {}
            }
        }
        if !mods.is_empty() {
            return None;
        }
        match (self, focused, vk) {
            (Self::TriageSearch(id), Primary, 0x1b) => Some(Shortcut::CloseTriageSearch(id)),
            (Self::LogComparison(id), Primary | Grouping, 0x0d) => {
                Some(Shortcut::SubmitLogComparison(id, focused == Grouping))
            }
            (Self::Sessions(tab, listing, query), Primary, _) => {
                let key = match vk {
                    0x26 => SessionSearchKey::Previous,
                    0x28 => SessionSearchKey::Next,
                    0x21 => SessionSearchKey::PageUp,
                    0x22 => SessionSearchKey::PageDown,
                    0x1b => SessionSearchKey::ClearSelection,
                    0x0d => SessionSearchKey::Attach,
                    _ => return None,
                };
                Some(Shortcut::SessionSearch(tab, listing, query, key))
            }
            (Self::Files(pane, generation, search), Primary, 0x0d) => {
                Some(Shortcut::SubmitFileSearch(pane, generation, search))
            }
            (Self::Files(pane, generation, search), Primary, 0x1b) => {
                Some(Shortcut::CloseFileSearch(pane, generation, search))
            }
            _ => None,
        }
    }
}

pub const HEALTH_INVENTORY_FILTER_TAG: &str = "w11term-health-inventory-filter";
pub const HEALTH_LOG_QUERY_TAG: &str = "w11term-health-log-query";
pub const HEALTH_LOG_LINE_TAG: &str = "w11term-health-log-line";
pub const HEALTH_LOG_TIME_TAG: &str = "w11term-health-log-time";
pub const FILE_LOG_QUERY_TAG: &str = "sftp-log-query";
pub const FILE_PREVIEW_QUERY_TAG: &str = "sftp-preview-query";
pub const FILE_CHANGE_QUERY_TAG: &str = "sftp-file-change-query";
pub const FILE_LOG_LINE_TAG: &str = "sftp-log-line";
pub const FILE_LOG_TIME_TAG: &str = "sftp-log-time";
pub const LOG_COMPARISON_FILTER_TAG: &str = "w11term-log-comparison-filter";
pub const LOG_COMPARISON_GROUPING_TAG: &str = "w11term-log-comparison-grouping";
pub const TRIAGE_COMPARISON_FILTER_TAG: &str = "w11term-triage-comparison-filter";
pub const TRIAGE_SEARCH_TAG: &str = "w11term-triage-search";

pub fn file_search_tag(pane: u64) -> String {
    format!("w11term-sftp-query-{pane}")
}

pub struct KeyboardBridge {
    scope: WindowScope,
    drawer_watch: RefCell<Option<drawer_focus::Watch>>,
    find_watch: RefCell<Option<drawer_focus::Watch>>,
    draft_watch: RefCell<Option<drawer_focus::Watch>>,
    search_field_watch: RefCell<Option<drawer_focus::Watch>>,
    bootstrap: String,
    _hooks: std::rc::Rc<ThreadHooks>,
}

struct ThreadHooks {
    messages: HHOOK,
    focus: HHOOK,
    mouse: HHOOK,
}
type PaneTarget = (
    mpsc::UnboundedSender<Command>,
    FrameStore,
    std::rc::Rc<std::cell::Cell<bool>>,
);

impl ThreadHooks {
    fn install() -> windows::core::Result<Self> {
        // SAFETY: callback lives for the program's lifetime; hook is limited to the current thread.
        let hook =
            unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(hook), None, GetCurrentThreadId())? };
        let focus = match unsafe {
            SetWindowsHookExW(WH_CALLWNDPROC, Some(focus_hook), None, GetCurrentThreadId())
        } {
            Ok(focus) => focus,
            Err(error) => {
                unsafe {
                    let _ = UnhookWindowsHookEx(hook);
                }
                return Err(error);
            }
        };
        let mouse = match unsafe {
            SetWindowsHookExW(WH_MOUSE, Some(mouse_hook), None, GetCurrentThreadId())
        } {
            Ok(mouse) => mouse,
            Err(error) => {
                unsafe {
                    let _ = UnhookWindowsHookEx(hook);
                    let _ = UnhookWindowsHookEx(focus);
                }
                return Err(error);
            }
        };
        Ok(Self {
            messages: hook,
            focus,
            mouse,
        })
    }
}

impl Drop for ThreadHooks {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.messages);
            let _ = UnhookWindowsHookEx(self.focus);
            let _ = UnhookWindowsHookEx(self.mouse);
        }
    }
}

impl KeyboardBridge {
    pub fn can_follow_mouse(&self, sender: &mpsc::UnboundedSender<Command>) -> bool {
        if !self.terminal_focused(sender) {
            return false;
        }
        let _native = self.scope.enter();
        if ime::active()
            || !with_input(|input| {
                input
                    .borrow()
                    .as_ref()
                    .is_some_and(|state| state.can_leave_by_mouse())
            })
        {
            return false;
        }
        // Includes modifiers, mouse side buttons, and keys held before this
        // window acquired focus. Ignore the toggle bit on keys like Caps Lock.
        let mut keys = [0; 256];
        unsafe { GetKeyboardState(&mut keys) }.is_ok() && keys.iter().all(|state| state & 0x80 == 0)
    }

    pub fn terminal_focused(&self, sender: &mpsc::UnboundedSender<Command>) -> bool {
        let _native = self.scope.enter();
        with_input(|input| {
            input.borrow().as_ref().is_some_and(|state| {
                window::visible()
                    && state.terminal_focused()
                    && state
                        .target
                        .as_ref()
                        .is_some_and(|target| target.sender.same_channel(sender))
            })
        })
    }
    pub fn install(shortcut: impl Fn(Shortcut) + 'static) -> windows::core::Result<Self> {
        let scope = WindowScope::default();
        let _guard = scope.enter();
        with_input_mut(|input| *input = Some(State::new(shortcut)));
        Ok(Self {
            scope,
            drawer_watch: RefCell::default(),
            find_watch: RefCell::default(),
            draft_watch: RefCell::default(),
            search_field_watch: RefCell::default(),
            bootstrap: format!("w11term-window-{:032x}", rand::random::<u128>()),
            _hooks: window::install_hooks()?,
        })
    }

    pub fn set_target(&self, target: Option<PaneTarget>) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(state) = input.borrow_mut().as_mut() {
                state.read_only = target.as_ref().map(|(_, _, locked)| locked.clone());
                state.retarget(target.map(|(sender, frames, _)| Target { sender, frames }));
            }
        });
        ime::sync_context();
    }

    pub(crate) fn set_broadcast(&self, peers: Vec<BroadcastTarget>) {
        let _native = self.scope.enter();
        ime::cancel();
        with_input_mut(|input| {
            if let Some(state) = input {
                state
                    .local_held
                    .extend(state.pressed.keys().map(|&slot| (slot, false)));
                state.release_keys();
                state.broadcast = peers;
            }
        });
    }

    pub fn set_read_only(
        sender: &mpsc::UnboundedSender<Command>,
        flag: &std::cell::Cell<bool>,
        enabled: bool,
    ) {
        if flag.get() == enabled {
            return;
        }
        let cancel_composition = enabled
            && with_input_mut(|input| {
                if let Some(state) = input.as_mut()
                    && state
                        .target
                        .as_ref()
                        .is_some_and(|t| t.sender.same_channel(sender))
                {
                    state
                        .local_held
                        .extend(state.pressed.keys().map(|vk| (*vk, false)));
                    state.release_keys();
                    return true;
                }
                false
            });
        if cancel_composition {
            ime::cancel();
        }
        if sender.send(Command::SetReadOnly(enabled)).is_ok() {
            flag.set(enabled);
        }
        ime::sync_context();
    }
    pub fn scroll_visible_page(&self, older: bool) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(state) = input.borrow().as_ref() {
                state.scroll_visible_page(older);
            }
        });
    }

    pub fn set_wheel_panes(
        &self,
        panes: impl IntoIterator<Item = (u64, mpsc::UnboundedSender<Command>, FrameStore)>,
    ) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(state) = input.borrow_mut().as_mut() {
                state.wheel_panes.replace(panes);
            }
        });
    }
    pub fn hover_pane(&self, id: u64) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(state) = input.borrow_mut().as_mut()
                && state.wheel_panes.visible.contains_key(&id)
            {
                state.wheel_panes.hovered = Some(id);
            }
        });
    }
    pub fn hovered_pane(&self) -> Option<u64> {
        let _native = self.scope.enter();
        with_input(|input| input.borrow().as_ref()?.wheel_panes.hovered)
    }
    pub fn panes_swapped(&self, pair: [u64; 2]) {
        let _native = self.scope.enter();
        with_input_mut(|input| {
            if let Some(state) = input.as_mut() {
                state.wheel_panes.swapped(pair);
            }
        });
    }
    pub fn leave_pane(&self, id: u64) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(state) = input.borrow_mut().as_mut()
                && state.wheel_panes.hovered == Some(id)
            {
                state.wheel_panes.hovered = None;
            }
        });
    }
    pub fn set_preferences(&self, preferences: Interaction) {
        let _native = self.scope.enter();
        with_input(|i| {
            if let Some(s) = i.borrow_mut().as_mut() {
                s.preferences = preferences;
            }
        });
    }
    pub fn set_shortcuts(&self, keymap: KeyMap) {
        let _native = self.scope.enter();
        with_input(|i| {
            if let Some(s) = i.borrow_mut().as_mut() {
                s.keymap = keymap;
            }
        });
    }
    pub fn set_selection(&self, selected: bool) {
        let _native = self.scope.enter();
        with_input(|i| {
            if let Some(s) = i.borrow_mut().as_mut() {
                s.selection = selected;
            }
        });
    }
    pub fn set_editor_targets(&self, profile: Option<u64>, history: Option<u64>) {
        let _native = self.scope.enter();
        with_input(|i| {
            if let Some(s) = i.borrow_mut().as_mut() {
                s.profile_editor = profile;
                s.history_page = history;
            }
        });
    }
    pub fn set_switcher(&self, mode: SwitcherInput) {
        let visible = !matches!(mode, SwitcherInput::Closed);
        let _native = self.scope.enter();
        with_input(|i| {
            if let Some(s) = i.borrow_mut().as_mut() {
                s.switcher = visible;
                if matches!(mode, SwitcherInput::Splits) {
                    s.switcher_trigger = SwitchTrigger::SplitMap;
                }
                if visible {
                    s.cancel_recording();
                    ime::cancel();
                    s.wheel_panes.hovered = None;
                }
            }
        });
        ime::sync_context();
    }
    pub fn find_tag(&self) -> String {
        format!("{}-scrollback-find", self.bootstrap)
    }

    pub fn set_analysis_search(&self, target: Option<AnalysisTarget>) {
        let _native = self.scope.enter();
        let watch = with_input_mut(|input| {
            let state = input.as_mut()?;
            if state.analysis == target {
                return None;
            }
            state.analysis = target;
            if !state.search {
                state.find_field_focused = false;
            }
            Some(state.watch_find())
        });
        if let Some(watch) = watch {
            self.watch_find(watch);
        }
    }

    pub fn set_search(&self, visible: bool) {
        let _native = self.scope.enter();
        let watch = with_input_mut(|input| {
            let Some(state) = input else { return false };
            state.set_search(visible);
            state.watch_find()
        });
        self.watch_find(watch);
        ime::sync_context();
    }

    fn watch_find(&self, visible: bool) {
        // Only the Find edit owns history arrows. The adjacent options and
        // other WinUI controls keep their normal keyboard navigation.
        if !visible {
            self.find_watch.borrow_mut().take();
        } else if self.find_watch.borrow().is_none()
            && let Some(hwnd) = self.hwnd()
        {
            let hwnd = hwnd.0 as usize;
            match drawer_focus::Watch::new(self.find_tag(), move |focused| {
                if let Some(scope) = WindowScope::for_window(HWND(hwnd as *mut _)) {
                    let _guard = scope.enter();
                    with_input(|input| {
                        if let Ok(mut state) = input.try_borrow_mut()
                            && let Some(state) = state.as_mut()
                        {
                            state.find_field_focused = focused;
                        }
                    });
                }
            }) {
                Ok(watch) => *self.find_watch.borrow_mut() = Some(watch),
                Err(error) => log::warn!("Tracking Find focus: {error}"),
            }
        }
    }
    pub fn draft_tag(&self) -> String {
        format!("{}-command-draft", self.bootstrap)
    }

    fn watch_draft(&self, visible: bool) {
        if !visible {
            self.draft_watch.borrow_mut().take();
        } else if self.draft_watch.borrow().is_none()
            && let Some(hwnd) = self.hwnd()
        {
            let hwnd = hwnd.0 as usize;
            match drawer_focus::Watch::new(self.draft_tag(), move |focused| {
                if let Some(scope) = WindowScope::for_window(HWND(hwnd as *mut _)) {
                    let _guard = scope.enter();
                    with_input(|input| {
                        if let Ok(mut state) = input.try_borrow_mut()
                            && let Some(state) = state.as_mut()
                        {
                            state.draft_field_focused = focused;
                        }
                    });
                }
            }) {
                Ok(watch) => *self.draft_watch.borrow_mut() = Some(watch),
                Err(error) => log::warn!("Tracking command draft focus: {error}"),
            }
        }
    }

    pub fn set_draft_saving(&self, saving: bool) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(state) = input.borrow_mut().as_mut() {
                // The picker still owns focus. Do not issue another terminal Focus event.
                ime::cancel();
                state.set_draft_saving(saving);
            }
        });
        ime::sync_context();
    }

    // Keyboard shortcuts can reach the UI queue after the picker switches
    // fields. Don't reinterpret an old Enter or Escape in the new editor.
    pub fn current_picker(&self, epoch: u64) -> bool {
        let _native = self.scope.enter();
        with_input(|input| {
            input
                .borrow()
                .as_ref()
                .is_some_and(|s| s.picker.is_some() && s.picker_epoch == epoch)
        })
    }
    pub fn set_picker(&self, stage: Option<PickerStage>) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(s) = input.borrow_mut().as_mut() {
                s.picker_epoch = s.picker_epoch.wrapping_add(1);
                s.draft_field_focused = false;
                s.picker = stage;
                if stage.is_some() {
                    s.cancel_recording();
                    ime::cancel();
                    s.local_held.extend(s.pressed.keys().map(|&vk| (vk, false)));
                    s.release_keys();
                    s.wheel_panes.hovered = None;
                    if let Some(target) = &s.target {
                        let _ = target.sender.send(Command::Focus(false));
                    }
                }
            }
        });
        self.watch_draft(matches!(
            stage,
            Some(PickerStage::ComposeCommand | PickerStage::SaveDraft)
        ));
        ime::sync_context();
    }
    pub fn set_picker_placement(&self) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(s) = input.borrow_mut().as_mut()
                && s.picker.is_some()
            {
                s.picker = Some(PickerStage::Placement);
            }
        });
    }
    pub fn set_hints(&self, visible: bool) {
        self.set_local_mode(visible.then_some(LocalMode::Hints));
    }
    pub fn set_copy_mode(&self, visible: bool) {
        self.set_local_mode(visible.then_some(LocalMode::Copy));
    }
    fn set_local_mode(&self, mode: Option<LocalMode>) {
        let _native = self.scope.enter();
        with_input(|input| {
            if let Some(s) = input.borrow_mut().as_mut() {
                s.local_mode = mode;
                if mode.is_some() {
                    ime::cancel();
                    for owned in s.local_held.values_mut() {
                        *owned = false;
                    }
                    s.local_held.extend(s.pressed.keys().map(|&vk| (vk, false)));
                    s.release_keys();
                    s.wheel_panes.hovered = None;
                }
                s.report_focus();
            }
        });
        ime::sync_context();
    }
    pub fn set_modal(&self, visible: bool) {
        let _native = self.scope.enter();
        if with_input_mut(|input| input.as_mut().is_some_and(|s| s.set_modal(visible))) {
            ime::sync_context();
        }
    }

    pub fn watch_drawer(&self, pane: Option<(u64, &'static str)>) {
        let _native = self.scope.enter();
        let hwnd = self.hwnd();
        if pane.is_some() && hwnd.is_none() {
            return;
        }
        let changed = with_input_mut(|s| {
            let Some(s) = s else { return false };
            if s.drawer_pane == pane {
                return false;
            }
            s.drawer_pane = pane;
            s.set_drawer_focus(false);
            true
        });
        if !changed {
            return;
        }
        self.drawer_watch.borrow_mut().take();
        if let (Some(pane), Some(hwnd)) = (pane, hwnd) {
            let hwnd = hwnd.0 as usize;
            match drawer_focus::Watch::new(
                format!("w11term-{}-{}", pane.1, pane.0),
                move |focused| notify_drawer_focus(hwnd, pane, focused),
            ) {
                Ok(watch) => *self.drawer_watch.borrow_mut() = Some(watch),
                Err(error) => {
                    log::warn!("Tracking sidebar focus: {error}");
                    notify_drawer_focus(hwnd, pane, true);
                }
            }
        }
        ime::sync_context();
    }

    pub fn return_from_drawer(&self) {
        let _native = self.scope.enter();
        if with_input_mut(|s| s.as_mut().is_some_and(|s| s.set_drawer_focus(false))) {
            ime::sync_context();
        }
    }

    pub fn session_search_tag(&self, pane: u64) -> String {
        format!("{}-session-search-{pane}", self.bootstrap)
    }

    pub fn watch_search_field(&self, query: Option<SearchField>) {
        let _native = self.scope.enter();
        let hwnd = self.hwnd();
        if query.is_some() && hwnd.is_none() {
            return;
        }
        let owner = query.map(SearchField::owner);
        let owner_changed = with_input_mut(|input| {
            let Some(state) = input else { return false };
            let changed = state.search_field.map(SearchField::owner) != owner;
            state.search_field = query;
            if changed {
                state.focused_field = None;
            }
            changed
        });
        if !owner_changed {
            return;
        }
        self.search_field_watch.borrow_mut().take();
        if let (Some(owner), Some(hwnd)) = (owner, hwnd) {
            let hwnd = hwnd.0 as usize;
            let primary = match owner {
                SearchFieldOwner::Sessions(tab) => self.session_search_tag(tab),
                SearchFieldOwner::Files(pane) => file_search_tag(pane),
                SearchFieldOwner::FileLog(..) => FILE_LOG_QUERY_TAG.into(),
                SearchFieldOwner::FilePreview(..) => FILE_PREVIEW_QUERY_TAG.into(),
                SearchFieldOwner::FileChanges(_) => FILE_CHANGE_QUERY_TAG.into(),
                SearchFieldOwner::HealthLog(_) => HEALTH_LOG_QUERY_TAG.into(),
                SearchFieldOwner::LogComparison(_) => LOG_COMPARISON_FILTER_TAG.into(),
                SearchFieldOwner::HealthInventory => HEALTH_INVENTORY_FILTER_TAG.into(),
                SearchFieldOwner::TriageComparison => TRIAGE_COMPARISON_FILTER_TAG.into(),
                SearchFieldOwner::TriageSearch(_) => TRIAGE_SEARCH_TAG.into(),
            };
            let mut tags = vec![(primary, FocusedField::Primary)];
            match owner {
                SearchFieldOwner::FileLog(..) => tags.extend([
                    (FILE_LOG_LINE_TAG.into(), FocusedField::Line),
                    (FILE_LOG_TIME_TAG.into(), FocusedField::Time),
                ]),
                SearchFieldOwner::HealthLog(_) => tags.extend([
                    (HEALTH_LOG_LINE_TAG.into(), FocusedField::Line),
                    (HEALTH_LOG_TIME_TAG.into(), FocusedField::Time),
                ]),
                SearchFieldOwner::LogComparison(_) => {
                    tags.push((LOG_COMPARISON_GROUPING_TAG.into(), FocusedField::Grouping))
                }
                _ => {}
            }
            match drawer_focus::Watch::fields(tags, move |focused| {
                if let Some(scope) = WindowScope::for_window(HWND(hwnd as *mut _)) {
                    let _guard = scope.enter();
                    with_input(|state| {
                        if let Ok(mut state) = state.try_borrow_mut()
                            && let Some(state) = state.as_mut()
                            && state.search_field.map(SearchField::owner) == Some(owner)
                        {
                            state.focused_field = focused;
                        }
                    });
                }
            }) {
                Ok(watch) => *self.search_field_watch.borrow_mut() = Some(watch),
                Err(error) => log::warn!("Tracking search field focus: {error}"),
            }
        }
    }

    pub fn focus_canvas(&self) {
        let _native = self.scope.enter();
        if with_input(|s| s.borrow().as_ref().is_some_and(|s| s.drawer_focused)) {
            self.finish_drawer_edit();
        } else {
            self.return_from_drawer();
        }
    }

    pub fn finish_drawer_edit(&self) {
        // The terminal canvas receives keyboard input on its window, outside
        // XAML's tab order. Move focus there before removing the focused edit;
        // otherwise WinUI automatically focuses the next drawer control.
        if let Some(hwnd) = self.hwnd() {
            let child = unsafe { GetFocus() };
            if child != hwnd && unsafe { GetAncestor(child, GA_ROOT) } == hwnd {
                let _ = unsafe { SetFocus(Some(hwnd)) };
            }
        }
        self.return_from_drawer();
    }
    pub fn on_close(&self, handler: impl Fn() + 'static) {
        let _native = self.scope.enter();
        with_input(|state| {
            if let Some(state) = state.borrow_mut().as_mut() {
                state.close_handler = Some(Box::new(handler));
            }
        });
    }

    pub fn on_close_request(&self, handler: impl Fn() -> bool + 'static) {
        let _native = self.scope.enter();
        with_input_mut(|input| {
            if let Some(state) = input {
                state.close_request = Some(Box::new(handler));
            }
        });
    }
    pub fn reset_keys(&self, sender: &mpsc::UnboundedSender<Command>) {
        let _native = self.scope.enter();
        let owns_input = with_input_mut(|input| {
            if let Some(s) = input
                && let Some(target) = &s.target
                && target.sender.same_channel(sender)
            {
                // Other panes may still own presses from the old connection.
                for (_, held) in s.pressed.drain() {
                    let release = key_command(
                        held.key,
                        held.details.as_ref(),
                        KeyModifiers::NONE,
                        false,
                        None,
                    );
                    mirror_keyboard(&target.sender, held.peers(&s.broadcast), &release);
                }
                s.surrogate = None;
                return true;
            }
            false
        });
        if owns_input {
            ime::cancel();
        }
    }
    pub fn set_navigation_buttons(&self, buttons: NavigationButtons) {
        let _native = self.scope.enter();
        with_input_mut(|state| {
            if let Some(state) = state {
                state.navigation = buttons;
            }
        });
    }

    pub fn set_game_mode(&self, game: bool) {
        let _native = self.scope.enter();
        with_input(|i| {
            if let Some(s) = i.borrow_mut().as_mut() {
                s.game_mode = game;
            }
        });
    }

    #[cfg(feature = "ui-smoke")]
    pub fn smoke_find_return(&self) {
        let _native = self.scope.enter();
        let _keys = shifted_keyboard(false);
        with_input(|input| {
            let mut input = input.borrow_mut();
            let state = input.as_mut().unwrap();
            for message in [WM_KEYDOWN, WM_KEYUP] {
                assert!(state.handle(&MSG {
                    message,
                    wParam: WPARAM(VK_ESCAPE.0 as usize),
                    lParam: LPARAM(1 << 16),
                    ..Default::default()
                }));
            }
        });
    }

    #[cfg(feature = "ui-smoke")]
    pub fn smoke_scroll_visible(&self, gesture: &str) {
        let _native = self.scope.enter();
        let _keys = shifted_keyboard(true);
        match gesture {
            "linked-wheel-up" => assert!(self.smoke_wheel(120)),
            "linked-wheel-down" => assert!(self.smoke_wheel(-120)),
            "linked-page-up" | "linked-page-down" => {
                let (vk, scan) = if gesture == "linked-page-up" {
                    (VK_PRIOR, 0x49)
                } else {
                    (VK_NEXT, 0x51)
                };
                with_input(|input| {
                    let mut input = input.borrow_mut();
                    let state = input.as_mut().unwrap();
                    for message in [WM_SYSKEYDOWN, WM_SYSKEYUP] {
                        assert!(state.handle(&MSG {
                            message,
                            wParam: WPARAM(vk.0 as usize),
                            lParam: LPARAM((scan << 16) | (1 << 24)),
                            ..Default::default()
                        }));
                    }
                });
            }
            _ => panic!("unknown linked scroll gesture"),
        }
    }

    #[cfg(feature = "ui-smoke")]
    pub fn smoke_wheel(&self, delta: i16) -> bool {
        let hwnd = self.hwnd().expect("terminal HWND");
        let data = MOUSEHOOKSTRUCTEX {
            Base: MOUSEHOOKSTRUCT {
                hwnd,
                ..Default::default()
            },
            mouseData: (delta as u16 as u32) << 16,
        };
        unsafe {
            mouse_hook(
                HC_ACTION as i32,
                WPARAM(WM_MOUSEWHEEL as usize),
                LPARAM((&data as *const MOUSEHOOKSTRUCTEX) as isize),
            ) == LRESULT(1)
        }
    }
    pub fn find_preview_key_available(&self) -> bool {
        let _native = self.scope.enter();
        with_input(|input| {
            input.borrow().as_ref().is_some_and(|state| {
                state
                    .find_binding(0x73, KeyModifiers::NONE, false)
                    .is_none()
            })
        })
    }

    pub fn has_target(&self) -> bool {
        let _native = self.scope.enter();
        with_input(|input| {
            input
                .borrow()
                .as_ref()
                .is_some_and(|state| state.target.is_some())
        })
    }
}

impl Drop for KeyboardBridge {
    fn drop(&mut self) {
        let _guard = self.scope.enter();
        self.drawer_watch.get_mut().take();
        self.find_watch.get_mut().take();
        self.search_field_watch.get_mut().take();
        ime::uninstall();
        if let Some(mut state) = with_input_mut(Option::take) {
            state.release_keys();
        }
        self.scope.remove();
    }
}

fn notify_drawer_focus(hwnd: usize, pane: (u64, &'static str), focused: bool) {
    let Some(scope) = WindowScope::for_window(HWND(hwnd as *mut _)) else {
        return;
    };
    let _native = scope.enter();
    let changed = with_input(|input| {
        input.try_borrow_mut().ok().is_some_and(|mut input| {
            input
                .as_mut()
                .is_some_and(|s| s.drawer_pane == Some(pane) && s.set_drawer_focus(focused))
        })
    });
    if changed {
        ime::sync_context();
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam.0 as u32 == WM_MOUSEWHEEL {
        // Thread-local WH_MOUSE sees real wheel input before WinUI translates it.
        let mouse = unsafe { &*(lparam.0 as *const MOUSEHOOKSTRUCTEX) };
        if let Some(scope) = WindowScope::for_window(mouse.Base.hwnd) {
            let _guard = scope.enter();
            let consumed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_input(|i| {
                    i.try_borrow_mut()
                        .ok()
                        .and_then(|mut i| {
                            i.as_mut().map(|s| {
                                s.wheel((mouse.mouseData >> 16) as u16 as i16, modifiers())
                            })
                        })
                        .unwrap_or(false)
                })
            }))
            .unwrap_or(false);
            if consumed {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn focus_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: WH_CALLWNDPROC supplies a CWPSTRUCT valid for this callback.
        let message = unsafe { &*(lparam.0 as *const CWPSTRUCT) };
        if matches!(
            message.message,
            WM_SETFOCUS | WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_SETCONTEXT
        ) && let Some(scope) = WindowScope::for_window(message.hwnd)
        {
            let _guard = scope.enter();
            ime::observe(message.hwnd, message.message);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 == PM_REMOVE.0 as usize {
        // SAFETY: WH_GETMESSAGE provides a valid MSG for this callback invocation.
        let message = unsafe { &mut *(lparam.0 as *mut MSG) };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if !matches!(
                message.message,
                WM_KEYDOWN
                    | WM_KEYUP
                    | WM_SYSKEYDOWN
                    | WM_SYSKEYUP
                    | WM_CHAR
                    | WM_SYSCHAR
                    | WM_DEADCHAR
                    | WM_SYSDEADCHAR
                    | WM_MOUSEWHEEL
                    | WM_POINTERWHEEL
            ) {
                return;
            }
            let Some(scope) = WindowScope::for_window(message.hwnd) else {
                return;
            };
            let _guard = scope.enter();
            with_input(|input| {
                if let Ok(mut input) = input.try_borrow_mut()
                    && let Some(state) = input.as_mut()
                    && state.handle(message)
                {
                    message.message = WM_NULL;
                }
            });
        }));
    }
    // SAFETY: chain the original hook invocation regardless of whether a message was consumed.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn is_terminal(hwnd: HWND) -> bool {
    window().is_some_and(|root| unsafe { GetAncestor(hwnd, GA_ROOT) } == root)
}

pub(crate) fn cursor_screen() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x, point.y))
}

/// Current physical client pixel, provided that this window is actually under the cursor.
pub(crate) fn cursor_client() -> Option<(i32, i32)> {
    terminal_pixel(cursor_screen()?)
}

pub(crate) fn terminal_pixel((x, y): (i32, i32)) -> Option<(i32, i32)> {
    let hwnd = window()?;
    let mut point = POINT { x, y };
    unsafe {
        if !is_terminal(WindowFromPoint(point))
            || !windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut point).as_bool()
        {
            return None;
        }
    }
    Some((point.x, point.y))
}

#[derive(Clone, Copy)]
struct Grid {
    cw: i32,
    ch: i32,
    width: f32,
    height: f32,
    scale: f32,
}
pub fn clear_grid() {
    with_input(|i| {
        if let Ok(mut state) = i.try_borrow_mut()
            && let Some(state) = state.as_mut()
        {
            state.grid = None;
        }
    });
}
pub fn set_grid(cw: f32, ch: f32, width: f32, height: f32, scale: f32) {
    with_input(|i| {
        if let Ok(mut state) = i.try_borrow_mut()
            && let Some(state) = state.as_mut()
        {
            state.grid = Some(Grid {
                cw: (cw * scale).round().max(1.0) as i32,
                ch: (ch * scale).round().max(1.0) as i32,
                width: width * scale,
                height: height * scale,
                scale,
            });
        }
    });
}
fn snap_extent(value: i32, overhead: i32, cell: i32) -> i32 {
    ((value - overhead) as f64 / cell.max(1) as f64)
        .round()
        .max(1.0) as i32
        * cell.max(1)
        + overhead
}
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    static TASKBAR_CREATED: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| unsafe {
        RegisterWindowMessageW(windows::core::w!("TaskbarButtonCreated"))
    });
    let taskbar_created = message != 0 && message == *TASKBAR_CREATED;
    if !matches!(
        message,
        WM_ACTIVATE
            | WM_ACTIVATEAPP
            | WM_APPCOMMAND
            | WM_HOTKEY
            | WM_DISPLAYCHANGE
            | WM_SETTINGCHANGE
            | WM_SIZE
            | WM_WINDOWPOSCHANGED
            | WM_CLOSE
            | WM_ENTERSIZEMOVE
            | WM_EXITSIZEMOVE
            | WM_SIZING
            | WM_NCDESTROY
    ) && !taskbar_created
    {
        return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    }
    let Some(scope) = WindowScope::for_window(hwnd) else {
        return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    };
    let _guard = scope.enter();
    // DefWindowProc routes unhandled mouse Back and browser-key gestures
    // here. Leave native controls and terminal key encoding alone.
    if message == WM_APPCOMMAND
        && with_input(|state| {
            state.try_borrow().ok().is_some_and(|state| {
                state
                    .as_ref()
                    .is_some_and(|state| state.app_command(lparam))
            })
        })
    {
        return LRESULT(1);
    }
    if message == WM_HOTKEY && scope.handle_summon(hwnd, wparam, lparam) {
        return LRESULT(0);
    }
    if message == WM_ACTIVATE {
        window::activated((wparam.0 & 0xffff) != WA_INACTIVE as usize);
    }
    if message == WM_ACTIVATEAPP {
        with_input(|s| {
            if let Ok(state) = s.try_borrow()
                && let Some(state) = state.as_ref()
            {
                (state.shortcut)(Shortcut::AppActivation(wparam.0 != 0));
            }
        });
    }
    if message == WM_CLOSE
        && with_input(|state| {
            state.try_borrow().ok().is_some_and(|state| {
                state
                    .as_ref()
                    .and_then(|state| state.close_request.as_ref())
                    .is_some_and(|request| request())
            })
        })
    {
        return LRESULT(0);
    }
    // Persist before native destruction; a queued component message can be
    // retired with the window before it gets a chance to inspect its HWND.
    if message == WM_CLOSE {
        with_input(|state| {
            if let Ok(state) = state.try_borrow()
                && let Some(state) = state.as_ref()
                && let Some(handler) = &state.close_handler
            {
                handler();
            }
        });
    }
    if message == WM_ENTERSIZEMOVE {
        with_input(|s| {
            if let Ok(s) = s.try_borrow()
                && let Some(s) = s.as_ref()
            {
                (s.shortcut)(Shortcut::BeginResize);
            }
        });
    }
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    let visibility_changed =
        matches!(message, WM_SIZE | WM_WINDOWPOSCHANGED) && scope.refresh_visibility(hwnd);
    if taskbar_created
        || matches!(message, WM_SETTINGCHANGE | WM_DISPLAYCHANGE)
        || visibility_changed
    {
        with_input(|s| {
            if let Ok(s) = s.try_borrow()
                && let Some(s) = s.as_ref()
            {
                (s.shortcut)(if taskbar_created {
                    Shortcut::TaskbarCreated
                } else {
                    Shortcut::CaretPresentationChanged
                });
            }
        });
    }
    if matches!(message, WM_EXITSIZEMOVE | WM_CLOSE) {
        with_input(|s| {
            if let Ok(s) = s.try_borrow()
                && let Some(s) = s.as_ref()
            {
                (s.shortcut)(Shortcut::RememberWindow);
            }
        });
    }
    if message == WM_SIZING && lparam.0 != 0 {
        with_input(|i| {
            if let Ok(state) = i.try_borrow()
                && let Some(state) = state.as_ref()
                && state.preferences.snap_to_grid_on_resize
                && let Some(grid) = state.grid
            {
                let mut outer = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut outer) }.is_err() {
                    return;
                }
                let overhead_x = outer.right - outer.left - grid.width.round() as i32
                    + (crate::renderer::PADDING * 2.0 * grid.scale).round() as i32;
                let overhead_y = outer.bottom - outer.top - grid.height.round() as i32
                    + ((crate::renderer::PADDING * 2.0 + crate::renderer::STATUS_HEIGHT)
                        * grid.scale)
                        .round() as i32;
                // SAFETY: WM_SIZING owns a writable RECT for the duration of this call.
                let proposed = unsafe { &mut *(lparam.0 as *mut RECT) };
                let width = snap_extent(proposed.right - proposed.left, overhead_x, grid.cw);
                let height = snap_extent(proposed.bottom - proposed.top, overhead_y, grid.ch);
                let edge = wparam.0 as u32;
                if matches!(edge, 1 | 4 | 7) {
                    proposed.left = proposed.right - width;
                } else if matches!(edge, 2 | 5 | 8) {
                    proposed.right = proposed.left + width;
                }
                if matches!(edge, 3..=5) {
                    proposed.top = proposed.bottom - height;
                } else if matches!(edge, 6..=8) {
                    proposed.bottom = proposed.top + height;
                }
            }
        });
        return LRESULT(1);
    }
    if message == WM_NCDESTROY {
        scope.remove();
    }
    result
}

pub fn modifiers() -> KeyModifiers {
    let mut mods = KeyModifiers::NONE;
    // SAFETY: GetKeyState reads the installing UI thread's keyboard queue state.
    unsafe {
        if GetKeyState(VK_SHIFT.0 as i32) < 0 {
            mods |= KeyModifiers::SHIFT;
        }
        if GetKeyState(VK_CONTROL.0 as i32) < 0 {
            mods |= KeyModifiers::CTRL;
        }
        if GetKeyState(VK_MENU.0 as i32) < 0 {
            mods |= KeyModifiers::ALT;
        }
        if GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 {
            mods |= KeyModifiers::SUPER;
        }
    }
    mods
}

fn key_command(
    key: KeyCode,
    details: Option<&KeyDetails>,
    mut modifiers: KeyModifiers,
    down: bool,
    repeat_scan: Option<(u32, u32)>,
) -> Command {
    let repeat = repeat_scan.is_some();
    if let Some(details) = details {
        let mut details = details.clone();
        if details.altgr
            && modifiers.contains(KeyModifiers::CTRL | KeyModifiers::ALT)
            && unsafe { GetKeyState(VK_RMENU.0.into()) < 0 }
        {
            modifiers.remove(KeyModifiers::CTRL | KeyModifiers::ALT);
        }
        if details.keypad.is_some() || details.physical.is_some() {
            // Lock modifiers describe this event, including repeats and releases
            // after the lock changed while the physical key was held.
            use wezterm_input_types::KeyboardLedStatus as Leds;
            unsafe {
                details
                    .leds
                    .set(Leds::NUM_LOCK, GetKeyState(VK_NUMLOCK.0.into()) & 1 != 0);
                details
                    .leds
                    .set(Leds::CAPS_LOCK, GetKeyState(VK_CAPITAL.0.into()) & 1 != 0);
            }
        }
        if let Some((vk, scan)) = repeat_scan
            && (details.base.is_some() || details.physical.is_some())
            && details.text.is_none()
        {
            // The physical identity still belongs to the initial press, but typing
            // Shift/Caps Lock while holding it can change subsequent associated text.
            let mut state = [0; 256];
            if unsafe { GetKeyboardState(&mut state) }.is_ok() {
                if !details.altgr {
                    clear_command_modifiers(&mut state);
                }
                details.repeat_text = layout_text(vk, scan, &state);
            }
        }
        Command::DetailedKey {
            key,
            details,
            modifiers,
            down,
            repeat,
        }
    } else {
        Command::Key {
            key,
            modifiers,
            down,
            repeat,
        }
    }
}

fn emit_key(
    sender: &mpsc::UnboundedSender<Command>,
    peers: &[BroadcastTarget],
    key: KeyCode,
    details: Option<&KeyDetails>,
    modifiers: KeyModifiers,
    down: bool,
    repeat_scan: Option<(u32, u32)>,
) -> bool {
    send_keyboard(
        sender,
        peers,
        key_command(key, details, modifiers, down, repeat_scan),
    )
}

fn mirror_keyboard(
    sender: &mpsc::UnboundedSender<Command>,
    peers: &[BroadcastTarget],
    command: &Command,
) -> bool {
    if !peers.iter().any(|peer| peer.sender.same_channel(sender)) {
        return false;
    }
    let release = matches!(
        command,
        Command::Key { down: false, .. } | Command::DetailedKey { down: false, .. }
    );
    if !release
        && peers
            .iter()
            .any(|peer| peer.events.shell_generation() != Some(peer.connection))
    {
        return false;
    }
    let mut mirrored = false;
    for peer in peers
        .iter()
        .filter(|peer| !peer.sender.same_channel(sender))
    {
        if let Some(command) = command.mirrored_keyboard(peer.connection) {
            mirrored |= peer.sender.send(command).is_ok();
        }
    }
    mirrored
}

fn send_keyboard(
    sender: &mpsc::UnboundedSender<Command>,
    peers: &[BroadcastTarget],
    command: Command,
) -> bool {
    let mirrored = mirror_keyboard(sender, peers, &command);
    let _ = sender.send(command);
    mirrored
}

fn clear_command_modifiers(keyboard: &mut [u8; 256]) {
    for modifier in [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
    ] {
        keyboard[modifier.0 as usize] = 0;
    }
}

// Flag 4 asks Windows to translate without consuming its pending dead key.
fn layout_text(vk: u32, scan: u32, keyboard: &[u8; 256]) -> Option<String> {
    let mut result = [0u16; 8];
    let count = unsafe {
        ToUnicodeEx(
            vk,
            scan,
            keyboard,
            &mut result,
            4,
            Some(GetKeyboardLayout(0)),
        )
    };
    if count <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&result[..count as usize]))
}

fn layout_level(vk: u32, scan: u32, mut keyboard: [u8; 256], shift: bool) -> Option<char> {
    keyboard[VK_RSHIFT.0 as usize] = 0;
    let state = if shift { 0x80 } else { 0 };
    keyboard[VK_SHIFT.0 as usize] = state;
    keyboard[VK_LSHIFT.0 as usize] = state;
    keyboard[VK_CAPITAL.0 as usize] = 0;
    let text = layout_text(vk, scan, &keyboard)?;
    let mut chars = text.chars();
    let first = chars.next()?;
    (chars.next().is_none() && !first.is_control()).then_some(first)
}

fn translated_key(
    count: i32,
    translated: &[u16],
    base: Option<char>,
    position: Option<char>,
    altgr: bool,
) -> Option<(KeyCode, KeyDetails)> {
    // A negative ToUnicodeEx result is a pending dead key. Its spacing
    // character in the output buffer is not committed text or a key event.
    let units = translated.get(..usize::try_from(count).ok()?)?;
    let text = String::from_utf16_lossy(units);
    let mut chars = text.chars();
    let first = chars.next()?;
    let composed = chars.next().is_some();
    Some((
        KeyCode::Char(first),
        KeyDetails {
            base,
            physical: position.filter(|&p| p != base.unwrap_or(first)),
            altgr,
            text: composed.then_some(text),
            ..KeyDetails::default()
        },
    ))
}

impl State {
    fn set_draft_saving(&mut self, saving: bool) {
        self.draft_field_focused = false;
        self.picker_epoch = self.picker_epoch.wrapping_add(1);
        self.picker = Some(if saving {
            PickerStage::SaveDraft
        } else {
            PickerStage::ComposeCommand
        });
    }

    fn find_binding(&self, vk: u32, mods: KeyModifiers, right_alt: bool) -> Option<Shortcut> {
        self.keymap
            .resolve_in_find(vk, mods, right_alt)
            .map(Shortcut::from)
            .or_else(|| match self.keymap.resolve(vk, mods, true, right_alt)? {
                Action::ToggleBookmark => Some(Shortcut::FindMark),
                Action::CopyMode => Some(Shortcut::FindSelect),
                Action::InspectCommand => Some(Shortcut::FindInspect(None)),
                _ => None,
            })
    }

    fn is_read_only(&self) -> bool {
        self.read_only.as_ref().is_some_and(|locked| locked.get())
    }
    fn new(shortcut: impl Fn(Shortcut) + 'static) -> Self {
        Self {
            target: None,
            broadcast: Vec::new(),
            shortcut: Box::new(shortcut),
            swallowed: HashSet::new(),
            read_only: None,
            pressed: HashMap::new(),
            surrogate: None,
            preferences: Interaction::default(),
            keymap: Shortcuts::default()
                .keymap()
                .expect("unique default bindings"),
            recorder: shortcut_recording::Recorder::default(),
            switcher_trigger: SwitchTrigger::Modifier(KeyModifiers::CTRL),
            selection: false,
            profile_editor: None,
            history_page: None,
            analysis: None,
            switcher: false,
            grid: None,
            search: false,
            find_field_focused: false,
            draft_field_focused: false,
            find_keys: HashMap::new(),
            picker: None,
            picker_epoch: 0,
            local_mode: None,
            local_held: HashMap::new(),
            held_resize: None,
            wheel_panes: WheelPanes::default(),
            wheel_remainder: 0,
            zoom_remainder: 0,
            modal: false,
            navigation: NavigationButtons::default(),
            drawer_pane: None,
            drawer_focused: false,
            search_field: None,
            focused_field: None,
            native_keys: HashSet::new(),
            native_late_char: None,
            game_mode: false,
            close_handler: None,
            close_request: None,
        }
    }

    fn release_keys(&mut self) {
        // The physical key still belongs to the old shortcut until key-up.
        // A picker or native text field can receive repeat messages before then.
        if let Some(held) = &mut self.held_resize {
            held.repeat = None;
        }
        if let Some(target) = &self.target {
            for (_, held) in self.pressed.drain() {
                emit_key(
                    &target.sender,
                    held.peers(&self.broadcast),
                    held.key,
                    held.details.as_ref(),
                    KeyModifiers::NONE,
                    false,
                    None,
                );
            }
        } else {
            self.pressed.clear();
        }
        self.surrogate = None;
    }

    fn retarget(&mut self, target: Option<Target>) {
        if target.is_some() {
            self.cancel_recording();
        }
        if !self
            .target
            .as_ref()
            .zip(target.as_ref())
            .is_some_and(|(a, b)| a.sender.same_channel(&b.sender))
        {
            ime::cancel();
            self.stop_find_repeats();
        }
        self.release_keys();
        if let Some(old) = self.target.take() {
            let _ = old.sender.send(Command::Focus(false));
        }
        self.target = target;
        self.wheel_remainder = 0;
        self.zoom_remainder = 0;
        self.report_focus();
    }

    fn search_field_owns_keys(&self) -> bool {
        matches!(self.search_field, Some(SearchField::Sessions(..))) || self.focused_field.is_some()
    }

    // Retargeting sends key releases and cancels IME. Only an explicit
    // focus change may interrupt an in-progress input sequence.
    fn can_leave_by_mouse(&self) -> bool {
        self.pressed.is_empty()
            && self.surrogate.is_none()
            && self.held_resize.is_none()
            && self.broadcast.is_empty()
    }

    fn terminal_focused(&self) -> bool {
        window::active()
            && !self.search
            && !self.drawer_focused
            && !self.search_field_owns_keys()
            && !self.modal
            && !self.switcher
            && self.picker.is_none()
            && self.local_mode.is_none()
    }

    fn watch_find(&self) -> bool {
        self.search || self.analysis.is_some_and(|target| target.finder.is_some())
    }

    fn set_modal(&mut self, visible: bool) -> bool {
        if self.modal == visible {
            return false;
        }
        if visible {
            self.cancel_recording();
            ime::cancel();
            self.release_keys();
            self.wheel_panes.hovered = None;
        }
        self.modal = visible;
        // Authentication can reattach the terminal while its prompt still
        // owns focus. Closing the dialog may be the last focus transition.
        self.report_focus();
        true
    }

    fn set_search(&mut self, visible: bool) {
        if self.search == visible {
            return;
        }
        self.search = visible;
        if visible {
            ime::cancel();
            self.find_keys
                .extend(self.pressed.keys().map(|&slot| (slot, FindPress::Held)));
            self.release_keys();
            self.wheel_panes.hovered = None;
        } else {
            self.find_field_focused = false;
            self.stop_find_repeats();
        }
        self.report_focus();
    }

    fn stop_find_repeats(&mut self) {
        for press in self.find_keys.values_mut() {
            if matches!(press, FindPress::Navigate(..)) {
                *press = FindPress::Held;
            }
        }
    }

    fn set_drawer_focus(&mut self, focused: bool) -> bool {
        // The Win32 canvas can take focus without a WinUI focus event.
        // Only the full-page session browser owns keys independently of a drawer.
        let left_search = !focused
            && !matches!(self.search_field, Some(SearchField::Sessions(..)))
            && self.focused_field.take().is_some();
        if self.drawer_focused == focused && !left_search {
            return false;
        }
        self.drawer_focused = focused;
        if focused {
            ime::cancel();
            self.local_held
                .extend(self.pressed.keys().map(|&slot| (slot, false)));
            self.release_keys();
        }
        self.report_focus();
        (self.shortcut)(Shortcut::DrawerFocusChanged);
        true
    }
    fn report_focus(&self) {
        if let Some(target) = &self.target {
            let _ = target.sender.send(Command::Focus(self.terminal_focused()));
        }
    }

    fn submit_focused_field(
        &mut self,
        message: &MSG,
        slot: KeySlot,
        vk: u32,
        mods: KeyModifiers,
    ) -> bool {
        // Windows sends F10 and Alt combinations as system key messages.
        // Only the focused report editor opts into those remapped keys.
        if message.message != WM_KEYDOWN
            && !(message.message == WM_SYSKEYDOWN
                && self.focused_field == Some(FocusedField::Primary)
                && matches!(self.search_field, Some(SearchField::TriageSearch(_))))
        {
            return false;
        }
        let shortcut = if let Some(focused) = self.focused_field {
            self.search_field
                .and_then(|field| field.shortcut(focused, vk, mods))
                .or_else(|| {
                    let (Some(SearchField::TriageSearch(id)), FocusedField::Primary) =
                        (self.search_field, focused)
                    else {
                        return None;
                    };
                    let right_alt = unsafe { GetKeyState(VK_RMENU.0 as i32) < 0 };
                    match self.keymap.resolve_in_find(vk, mods, right_alt)? {
                        Action::FindNext => Some(Shortcut::StepTriageSearch(id, true)),
                        Action::FindPrevious => Some(Shortcut::StepTriageSearch(id, false)),
                        _ => None,
                    }
                })
        } else if let Some(target) = self.analysis.filter(|target| {
            target.finder.is_some()
                && self.find_field_focused
                && self.target.is_none()
                && !self.modal
        }) {
            match (vk, mods) {
                (0x0d, KeyModifiers::NONE) => {
                    Some(Shortcut::AnalysisSearch(target, AnalysisKey::Next))
                }
                (0x0d, KeyModifiers::SHIFT) => {
                    Some(Shortcut::AnalysisSearch(target, AnalysisKey::Previous))
                }
                (0x1b, KeyModifiers::NONE) => {
                    Some(Shortcut::AnalysisSearch(target, AnalysisKey::Close))
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some(shortcut) = shortcut
            && !ime::native_composing(message.hwnd)
        {
            self.local_held.insert(slot, false);
            if message.lParam.0 & (1 << 30) == 0 {
                (self.shortcut)(shortcut);
            }
            return true;
        }
        false
    }

    fn app_command(&self, detail: LPARAM) -> bool {
        if self.switcher || self.picker.is_some() {
            return false;
        }
        let action = match browser_button(detail) {
            Some(BrowserButton::Back) => self.navigation.back,
            Some(BrowserButton::Forward) => self.navigation.forward,
            None => None,
        };
        let Some(action) = action else {
            return false;
        };
        // Only the exact SFTP reader that owns this modal may navigate.
        // A prompt, another file or a replaced SSH login invalidates it.
        match action {
            Shortcut::SubmitFileLog(pane, generation, serial, _) => {
                if !self.modal
                    || self.search_field != Some(SearchField::FileLog(pane, generation, serial))
                {
                    return false;
                }
            }
            _ if self.modal => return false,
            _ => {}
        }
        (self.shortcut)(action);
        true
    }

    fn handle(&mut self, message: &MSG) -> bool {
        let raw_vk = message.wParam.0 as u32;
        let vk = if matches!(
            message.message,
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP
        ) {
            key_identity(raw_vk, message.lParam.0)
        } else {
            raw_vk
        };
        let scan = ((message.lParam.0 >> 16) & 0xff) as u32;
        let extended = message.lParam.0 & (1 << 24) != 0;
        let keypad = match message.message {
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => keypad_key(vk, scan, extended),
            WM_CHAR | WM_SYSCHAR if vk == 0x0d && extended => Some(KeypadKey::Enter),
            _ => None,
        };
        let physical = pc101_printable(scan, extended);
        // Shortcut lookup uses the logical VK. Ownership follows the physical
        // position, including when Windows changes VK on a Num Lock transition.
        let slot = match (keypad, physical) {
            (Some(_), _) if scan == 0 => KeySlot::KeypadVirtual(vk),
            (Some(_), _) => KeySlot::KeypadScan { scan, extended },
            (None, Some(position)) => KeySlot::PrintableScan(position),
            (None, None) => KeySlot::Virtual(vk),
        };
        if self.record_key(message, slot, vk) {
            return true;
        }
        // Bind a Find key to the pane that received its first press. Windows
        // can queue a translated character even after key-up or a focus change.
        if !self.find_keys.is_empty() {
            match message.message {
                WM_KEYDOWN | WM_SYSKEYDOWN if message.lParam.0 & (1 << 30) == 0 => {
                    self.find_keys
                        .retain(|&key, press| key != slot && !matches!(press, FindPress::Released));
                }
                WM_KEYDOWN | WM_SYSKEYDOWN if self.find_keys.contains_key(&slot) => {
                    if let FindPress::Navigate(required, action) = self.find_keys[&slot]
                        && self.search
                        && !self.modal
                        && !self.drawer_focused
                        && !self.search_field_owns_keys()
                        && self.picker.is_none()
                        && !self.switcher
                        && self.local_mode.is_none()
                        && modifiers() == required
                        && !ime::native_composing(message.hwnd)
                    {
                        (self.shortcut)(action);
                    }
                    return true;
                }
                WM_KEYUP | WM_SYSKEYUP if self.find_keys.contains_key(&slot) => {
                    if slot.can_emit_char() {
                        self.find_keys.insert(slot, FindPress::Released);
                    } else {
                        self.find_keys.remove(&slot);
                    }
                    return true;
                }
                WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR => {
                    let owned = slot.can_emit_char() && self.find_keys.contains_key(&slot);
                    self.find_keys
                        .retain(|_, press| !matches!(press, FindPress::Released));
                    if owned {
                        return true;
                    }
                }
                _ => {}
            }
        }
        if !self.native_keys.is_empty() || self.native_late_char.is_some() {
            match message.message {
                WM_KEYDOWN | WM_SYSKEYDOWN if message.lParam.0 & (1 << 30) == 0 => {
                    self.native_late_char = None;
                    self.native_keys.remove(&slot);
                }
                WM_KEYUP | WM_SYSKEYUP if self.native_keys.remove(&slot) => {
                    self.native_late_char = slot.can_emit_char().then_some(slot);
                    return false;
                }
                WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR => {
                    let late = self.native_late_char.take() == Some(slot);
                    if slot.can_emit_char() && (late || self.native_keys.contains(&slot)) {
                        return false;
                    }
                }
                WM_KEYDOWN | WM_SYSKEYDOWN if self.native_keys.contains(&slot) => {
                    // Deliver the native press, character, and release as one unit,
                    // including when an activation removes its control on key-down.
                    return false;
                }
                _ => {}
            }
        }
        if let Some(held) = self.held_resize
            && held.key == slot
        {
            match message.message {
                WM_KEYDOWN | WM_SYSKEYDOWN if message.lParam.0 & (1 << 30) != 0 => {
                    if let Some((required, direction)) = held.repeat
                        && self.target.is_some()
                        && !self.modal
                        && !self.drawer_focused
                        && self.local_mode.is_none()
                        && self.picker.is_none()
                        && !self.switcher
                        && !self.search
                        && modifiers() == required
                    {
                        (self.shortcut)(Shortcut::ResizePane(direction));
                    }
                    return true;
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    self.held_resize = None;
                    self.swallowed.remove(&slot);
                    return true;
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => self.held_resize = None,
                _ => {}
            }
        }
        // The SFTP preview is a native dialog. Route only its tagged search
        // fields through the existing local key and composition guards.
        let file_preview = matches!(
            self.search_field,
            Some(
                SearchField::FileLog(..)
                    | SearchField::FilePreview(..)
                    | SearchField::FileChanges(_)
            )
        );
        if self.modal && !file_preview {
            return false;
        }
        if let Some(&repeat_owned) = self.local_held.get(&slot) {
            match message.message {
                // A translated control character can arrive after Enter or Escape closed the overlay.
                WM_CHAR | WM_SYSCHAR if matches!(vk, 0x0d | 0x1b) => return true,
                WM_KEYUP | WM_SYSKEYUP => {
                    self.local_held.remove(&slot);
                    self.swallowed.remove(&slot);
                    if matches!(vk, 0x0d | 0x1b) {
                        self.native_late_char = Some(slot);
                    }
                    return true;
                }
                WM_KEYDOWN | WM_SYSKEYDOWN if message.lParam.0 & (1 << 30) != 0 => {
                    if self.local_mode != Some(LocalMode::Copy) || !repeat_owned {
                        return true;
                    }
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    self.local_held.remove(&slot);
                }
                _ => {}
            }
        }
        if self.modal {
            return vk == 0x0d
                && !ime::active()
                && self.submit_focused_field(message, slot, vk, modifiers());
        }
        if let Some(mode) = self.local_mode {
            match message.message {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if vk == VK_F4.0 as u32 && modifiers().contains(KeyModifiers::ALT) {
                        return false;
                    }
                    let repeat = message.lParam.0 & (1 << 30) != 0;
                    if repeat && !self.local_held.contains_key(&slot) {
                        return true;
                    }
                    self.local_held.insert(slot, mode == LocalMode::Copy);
                    if mode == LocalMode::Copy {
                        let mods = modifiers();
                        let right_alt = unsafe { GetKeyState(VK_RMENU.0 as i32) < 0 };
                        let action = self.keymap.resolve(vk, mods, true, right_alt);
                        if let Some(action @ (Action::Find | Action::FindAllPanes)) = action {
                            self.local_held.remove(&slot);
                            self.find_keys.insert(slot, FindPress::Held);
                            if !repeat {
                                (self.shortcut)(Shortcut::from(action));
                            }
                        } else if let Some(step @ (Action::FindNext | Action::FindPrevious)) =
                            action
                        {
                            (self.shortcut)(Shortcut::CopyKey(
                                w11term::copy_mode::CopyKey::FindMatch {
                                    previous: step == Action::FindPrevious,
                                },
                            ));
                        } else if let Some(
                            action @ (Action::SelectAll
                            | Action::ToggleSelectionHighlight
                            | Action::ClearPaneHighlights),
                        ) = action
                        {
                            if !repeat {
                                (self.shortcut)(Shortcut::from(action));
                            }
                        } else if let Some(key) = copy_mode_key(action, vk, mods)
                            && (!repeat || key.repeats())
                        {
                            if key == w11term::copy_mode::CopyKey::Cancel {
                                // The UI dismisses the overlay asynchronously. Keep Escape's
                                // release local, but let the next key use the terminal shortcuts.
                                self.local_mode = None;
                            }
                            (self.shortcut)(Shortcut::CopyKey(key));
                        }
                    } else if !repeat {
                        let mods = modifiers();
                        if !mods.intersects(KeyModifiers::CTRL | KeyModifiers::ALT)
                            && (matches!(vk, 0x41..=0x5a | 0x08 | 0x09 | 0x1b | 0x0d | 0x20 | 0x25..=0x28)
                                || (vk == 0x71 && mods.is_empty()))
                        {
                            (self.shortcut)(Shortcut::HintKey(vk, mods));
                        } else if let Some(action @ (Action::Find | Action::FindAllPanes)) =
                            self.keymap.resolve(vk, mods, true, unsafe {
                                GetKeyState(VK_RMENU.0 as i32) < 0
                            })
                        {
                            (self.shortcut)(Shortcut::HintFind {
                                all_panes: action == Action::FindAllPanes,
                            });
                        }
                    }
                    return true;
                }
                WM_KEYUP | WM_SYSKEYUP => {
                    self.swallowed.remove(&slot);
                    return true;
                }
                WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR => return true,
                _ => {}
            }
        }
        if let Some(stage) = self.picker {
            if matches!(message.message, WM_KEYUP | WM_SYSKEYUP) && self.swallowed.remove(&slot) {
                // Fresh Enter and Space belong to the focused placement button
                // while it is mounted. Space activates native buttons on release.
                return stage != PickerStage::Placement || !matches!(vk, 0x0d | 0x20);
            }
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                let repeat = message.lParam.0 & (1 << 30) != 0;
                let action = match (stage, vk) {
                    (PickerStage::Bookmarks, 0x74) if modifiers().is_empty() => {
                        Shortcut::PickerRefreshBookmarks
                    }
                    (PickerStage::Palette | PickerStage::SavedCommands, 0x71)
                        if modifiers().is_empty() =>
                    {
                        Shortcut::PickerFillSavedCommand
                    }
                    (PickerStage::Palette | PickerStage::SavedCommands, 0x72)
                        if modifiers().is_empty() =>
                    {
                        Shortcut::PickerReviewSavedCommand
                    }
                    (PickerStage::Palette | PickerStage::SavedCommands, 0x74)
                        if modifiers().is_empty() && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::PickerComposeSavedCommand
                    }
                    (PickerStage::SavedCommandValues, 0x74)
                        if modifiers().is_empty() && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::PickerComposeSavedValues
                    }
                    (PickerStage::Bookmarks, 0x71) if modifiers().is_empty() => {
                        Shortcut::PickerNameBookmark
                    }
                    (PickerStage::CommandHistory, 0x71)
                        if modifiers().is_empty() && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::PickerEditCommand
                    }
                    (PickerStage::CommandHistory, 0x73)
                        if modifiers() == KeyModifiers::SHIFT
                            && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::PickerHistoryShell
                    }
                    (PickerStage::CommandHistory, 0x73)
                        if modifiers().is_empty() && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::PickerHistoryFolder
                    }
                    (PickerStage::ComposeCommand, 0x72)
                        if self.draft_field_focused
                            && modifiers().is_empty()
                            && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::ReviewDraft(self.picker_epoch)
                    }
                    // Only the editor owns the Insert shortcut. Tab can leave focus
                    // on Save, Cancel or Undo while the same overlay is still open.
                    (PickerStage::ComposeCommand | PickerStage::SaveDraft, 0x0d)
                        if !self.draft_field_focused =>
                    {
                        self.native_keys.insert(slot);
                        return false;
                    }
                    (PickerStage::ComposeCommand, 0x0d)
                        if modifiers().is_empty() && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::InsertDraft(self.picker_epoch)
                    }
                    (PickerStage::SaveDraft, 0x0d) if !ime::native_composing(message.hwnd) => {
                        // Saving requires the Save button. Keep repeats and a delayed
                        // translated Enter local even if the draft regains focus.
                        self.local_held.insert(slot, false);
                        return true;
                    }
                    (PickerStage::ComposeCommand | PickerStage::SaveDraft, 0x1b)
                        if !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::HideDraft(self.picker_epoch)
                    }
                    (PickerStage::ComposeCommand | PickerStage::SaveDraft, _) => return false,
                    (PickerStage::EditHistoryCommand, 0x0d)
                        if modifiers().is_empty() && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::PickerConfirmCommandEdit
                    }
                    (PickerStage::EditHistoryCommand, 0x1b)
                        if !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::PickerCancelCommandEdit
                    }
                    // Leave editing and composition to the native field, including IME Escape.
                    (PickerStage::EditHistoryCommand, _) => return false,
                    (PickerStage::BookmarkName, 0x0d) => Shortcut::PickerSaveBookmarkName,
                    (PickerStage::BookmarkName, 0x1b) => Shortcut::PickerCancelBookmarkName,
                    (PickerStage::BookmarkName, _) => return false,
                    (_, 0x1b) => Shortcut::PickerCancel,
                    // Text editing, combo selection and button activation stay native.
                    (PickerStage::SavedCommandValues, _) => return false,
                    (PickerStage::Alerts, 0x75) if modifiers().is_empty() => {
                        Shortcut::PickerToggleAlertRead
                    }
                    (PickerStage::Alerts, 0x78) if modifiers().is_empty() => {
                        Shortcut::PickerAlertOutput
                    }
                    (PickerStage::CommandHistory | PickerStage::RunningCommands, 0x43)
                        if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) =>
                    {
                        Shortcut::PickerCopyCommand
                    }
                    (PickerStage::Alerts, 0x43)
                        if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) =>
                    {
                        Shortcut::PickerCopyAlert
                    }
                    (PickerStage::Bookmarks, 0x43)
                        if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) =>
                    {
                        Shortcut::PickerCopyBookmark
                    }
                    (
                        PickerStage::Palette
                        | PickerStage::Profiles
                        | PickerStage::WindowsOrTabs
                        | PickerStage::Alerts
                        | PickerStage::SearchSyntax
                        | PickerStage::SavedCommands
                        | PickerStage::Bookmarks
                        | PickerStage::SftpFolders
                        | PickerStage::RecentSftpFiles
                        | PickerStage::RecentSftpLogs
                        | PickerStage::PaneSearch
                        | PickerStage::PaneDestination
                        | PickerStage::ClosedHistory
                        | PickerStage::CommandHistory
                        | PickerStage::RunningCommands
                        | PickerStage::FuzzyCommands,
                        0x70,
                    ) if modifiers().is_empty() => Shortcut::PickerSearchHelp,
                    (PickerStage::SftpFolders, 0x0d) if modifiers() == KeyModifiers::SHIFT => {
                        Shortcut::PickerFolderShell(None)
                    }
                    (PickerStage::SftpFolders, 0x27) if modifiers() == KeyModifiers::ALT => {
                        Shortcut::PickerFolderShell(Some(Axis::Columns))
                    }
                    (PickerStage::SftpFolders, 0x28) if modifiers() == KeyModifiers::ALT => {
                        Shortcut::PickerFolderShell(Some(Axis::Rows))
                    }
                    (PickerStage::Palette, 0x26 | 0x28) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PaletteMovePin { up: vk == 0x26 }
                    }
                    (PickerStage::RecentSftpLogs, 0x0d) if modifiers() == KeyModifiers::SHIFT => {
                        Shortcut::PickerFollowLog
                    }
                    (PickerStage::RecentSftpFiles, 0x0d) if modifiers() == KeyModifiers::SHIFT => {
                        Shortcut::PickerResumeFile
                    }
                    (
                        PickerStage::Palette
                        | PickerStage::SftpFolders
                        | PickerStage::RecentSftpFiles
                        | PickerStage::RecentSftpLogs,
                        0x0d,
                    ) if modifiers() == KeyModifiers::CTRL => Shortcut::PickerPinAction,
                    (PickerStage::Alerts, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerViewAlertCommand
                    }
                    (PickerStage::Profiles, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerEditProfile
                    }
                    (PickerStage::WindowsOrTabs, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerAcceptMatch
                    }
                    (PickerStage::SavedFind, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerHighlightSearch
                    }
                    (PickerStage::PaneSearch, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerComparePane
                    }
                    (PickerStage::CommandHistory, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerCompareCommand
                    }
                    (PickerStage::CommandHistory, 0x0d) if modifiers() == KeyModifiers::SHIFT => {
                        Shortcut::PickerInsertCommand
                    }
                    (PickerStage::TextSearch, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerTextList
                    }
                    (
                        PickerStage::Profiles
                        | PickerStage::WindowsOrTabs
                        | PickerStage::RecentSftpFiles
                        | PickerStage::RecentSftpLogs,
                        0x73,
                    ) if modifiers().is_empty() => Shortcut::PickerBrowse,
                    (PickerStage::Profiles, 0x71) if modifiers().is_empty() => {
                        Shortcut::PickerProfileDetails
                    }
                    (PickerStage::Profiles, 0x74) if modifiers().is_empty() => {
                        Shortcut::PickerTestProfile
                    }
                    (PickerStage::Profiles, 0x75) if modifiers().is_empty() => {
                        Shortcut::PickerProfilePin
                    }
                    (PickerStage::Profiles, 0x76) if modifiers().is_empty() => {
                        Shortcut::PickerCycleProfileDestination
                    }
                    (PickerStage::Profiles, 0x72) if modifiers().is_empty() => {
                        Shortcut::PickerMatchingProfiles
                    }
                    (PickerStage::MatchCounts, 0x43)
                        if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) =>
                    {
                        Shortcut::PickerCopyValue
                    }
                    (PickerStage::TextSearch, 0x43)
                        if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) =>
                    {
                        Shortcut::PickerCopyMatch
                    }
                    (PickerStage::WindowsOrTabs, 0x43)
                        if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) =>
                    {
                        Shortcut::PickerCopyTabAddress
                    }
                    (
                        PickerStage::SftpFolders
                        | PickerStage::RecentSftpFiles
                        | PickerStage::RecentSftpLogs,
                        0x43,
                    ) if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) => {
                        Shortcut::PickerCopySftpPath
                    }
                    (
                        PickerStage::Profiles
                        | PickerStage::PaneSearch
                        | PickerStage::PaneDestination,
                        0x43,
                    ) if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) => {
                        if stage == PickerStage::Profiles {
                            Shortcut::PickerCopyProfileAddress
                        } else {
                            Shortcut::PickerCopyPaneAddress
                        }
                    }
                    (PickerStage::RunningCommands, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerConfirmRunningInterrupt
                    }
                    (PickerStage::ClosedHistory, 0x0d) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerReopenSeparately
                    }
                    (PickerStage::ClosedHistory, 0x0d) if modifiers() == KeyModifiers::SHIFT => {
                        Shortcut::PickerReopenInFolders
                    }
                    (PickerStage::ClosedHistory, 0x2e)
                        if modifiers() == (KeyModifiers::CTRL | KeyModifiers::SHIFT) =>
                    {
                        Shortcut::PickerForgetClosedItem
                    }
                    (
                        PickerStage::Palette
                        | PickerStage::Profiles
                        | PickerStage::WindowsOrTabs
                        | PickerStage::Alerts
                        | PickerStage::SearchSyntax
                        | PickerStage::SavedCommands
                        | PickerStage::Bookmarks
                        | PickerStage::SftpFolders
                        | PickerStage::RecentSftpFiles
                        | PickerStage::RecentSftpLogs
                        | PickerStage::Commands
                        | PickerStage::SavedFind
                        | PickerStage::ClosedHistory
                        | PickerStage::CommandHistory
                        | PickerStage::RunningCommands
                        | PickerStage::FuzzyCommands,
                        0x09,
                    ) => Shortcut::PickerMove(if modifiers().contains(KeyModifiers::SHIFT) {
                        -1
                    } else {
                        1
                    }),
                    (
                        PickerStage::TextSearch
                        | PickerStage::MatchCounts
                        | PickerStage::PaneSearch
                        | PickerStage::PaneDestination
                        | PickerStage::Palette
                        | PickerStage::Profiles
                        | PickerStage::WindowsOrTabs
                        | PickerStage::Alerts
                        | PickerStage::SearchSyntax
                        | PickerStage::SavedCommands
                        | PickerStage::Bookmarks
                        | PickerStage::SftpFolders
                        | PickerStage::RecentSftpFiles
                        | PickerStage::RecentSftpLogs
                        | PickerStage::Commands
                        | PickerStage::SavedFind
                        | PickerStage::ClosedHistory
                        | PickerStage::CommandHistory
                        | PickerStage::RunningCommands
                        | PickerStage::FuzzyCommands,
                        0x0d,
                    ) => Shortcut::PickerAccept,
                    (
                        PickerStage::TextSearch
                        | PickerStage::MatchCounts
                        | PickerStage::PaneSearch
                        | PickerStage::PaneDestination
                        | PickerStage::Palette
                        | PickerStage::Profiles
                        | PickerStage::WindowsOrTabs
                        | PickerStage::Alerts
                        | PickerStage::SearchSyntax
                        | PickerStage::SavedCommands
                        | PickerStage::Bookmarks
                        | PickerStage::SftpFolders
                        | PickerStage::RecentSftpFiles
                        | PickerStage::RecentSftpLogs
                        | PickerStage::Commands
                        | PickerStage::SavedFind
                        | PickerStage::ClosedHistory
                        | PickerStage::CommandHistory
                        | PickerStage::RunningCommands
                        | PickerStage::FuzzyCommands,
                        0x26,
                    ) => Shortcut::PickerMove(-1),
                    (
                        PickerStage::TextSearch
                        | PickerStage::MatchCounts
                        | PickerStage::PaneSearch
                        | PickerStage::PaneDestination
                        | PickerStage::Palette
                        | PickerStage::Profiles
                        | PickerStage::WindowsOrTabs
                        | PickerStage::Alerts
                        | PickerStage::SearchSyntax
                        | PickerStage::SavedCommands
                        | PickerStage::Bookmarks
                        | PickerStage::SftpFolders
                        | PickerStage::RecentSftpFiles
                        | PickerStage::RecentSftpLogs
                        | PickerStage::Commands
                        | PickerStage::SavedFind
                        | PickerStage::ClosedHistory
                        | PickerStage::CommandHistory
                        | PickerStage::RunningCommands
                        | PickerStage::FuzzyCommands,
                        0x28,
                    ) => Shortcut::PickerMove(1),
                    (_, 0x21 | 0x22)
                        if stage != PickerStage::Placement && modifiers().is_empty() =>
                    {
                        Shortcut::PickerPage(if vk == 0x21 { -1 } else { 1 })
                    }
                    (PickerStage::CommandHistory, 0x72)
                        if (modifiers() - KeyModifiers::SHIFT).is_empty() =>
                    {
                        Shortcut::PickerHistoryStep {
                            previous: modifiers().contains(KeyModifiers::SHIFT),
                        }
                    }
                    (PickerStage::TextSearch, 0x72)
                        if (modifiers() - KeyModifiers::SHIFT).is_empty() =>
                    {
                        Shortcut::PickerTextStep {
                            previous: modifiers().contains(KeyModifiers::SHIFT),
                        }
                    }
                    (PickerStage::TextSearch, 0x73) if modifiers().is_empty() => {
                        Shortcut::PickerTextContext
                    }
                    (PickerStage::TextSearch, 0x73) if modifiers() == KeyModifiers::SHIFT => {
                        Shortcut::PickerTextContextSize
                    }
                    (PickerStage::TextSearch, 0x74) if modifiers().is_empty() => {
                        Shortcut::PickerTextRefresh
                    }
                    (PickerStage::TextSearch, 0x76) if modifiers().is_empty() => {
                        Shortcut::PickerTextScope
                    }
                    (PickerStage::TextSearch, 0x77) if modifiers().is_empty() => {
                        Shortcut::PickerTextOrder
                    }
                    (PickerStage::CommandHistory, 0x74) if modifiers().is_empty() => {
                        Shortcut::PickerHistoryOption(HistoryPickerOption::AllWindows)
                    }
                    (PickerStage::CommandHistory, 0x75) if modifiers().is_empty() => {
                        Shortcut::PickerHistoryOption(HistoryPickerOption::Fuzzy)
                    }
                    (PickerStage::Palette, 0x75) if modifiers().is_empty() => {
                        Shortcut::PaletteToggleAvailable
                    }
                    (PickerStage::Palette, 0x73) if modifiers().is_empty() => {
                        Shortcut::PaletteEditBinding
                    }
                    (PickerStage::CommandHistory, 0x76) if modifiers().is_empty() => {
                        Shortcut::PickerHistoryOption(HistoryPickerOption::Status)
                    }
                    (PickerStage::CommandHistory, 0x77) if modifiers().is_empty() => {
                        Shortcut::PickerHistoryOption(HistoryPickerOption::Order)
                    }
                    (PickerStage::CommandHistory, 0x78) if modifiers().is_empty() => {
                        Shortcut::PickerHistoryOption(HistoryPickerOption::Output)
                    }
                    (PickerStage::CommandHistory, 0x79)
                        if modifiers().is_empty() && !ime::native_composing(message.hwnd) =>
                    {
                        Shortcut::PickerHistoryOption(HistoryPickerOption::Folder)
                    }
                    (PickerStage::CommandHistory, 0x53) if modifiers() == KeyModifiers::CTRL => {
                        Shortcut::PickerSaveHistory
                    }
                    (PickerStage::RunningCommands | PickerStage::FuzzyCommands, 0x75)
                        if modifiers().is_empty() =>
                    {
                        Shortcut::PickerToggleFuzzy
                    }
                    (PickerStage::RunningCommands, 0x77) if modifiers().is_empty() => {
                        Shortcut::PickerWatchRunningCommand
                    }
                    (PickerStage::RunningCommands, 0x78) if modifiers().is_empty() => {
                        Shortcut::PickerRunningOutput
                    }
                    (PickerStage::RunningCommands, 0x79) if modifiers().is_empty() => {
                        Shortcut::PickerReviewRunningInterrupt
                    }
                    (PickerStage::Placement, 0x25) => Shortcut::PickerPlace(Direction::Left),
                    (PickerStage::Placement, 0x26) => Shortcut::PickerPlace(Direction::Up),
                    (PickerStage::Placement, 0x27) => Shortcut::PickerPlace(Direction::Right),
                    (PickerStage::Placement, 0x28) => Shortcut::PickerPlace(Direction::Down),
                    (PickerStage::Placement, 0x0d | 0x20) => {
                        if repeat && !self.swallowed.contains(&slot) {
                            // Held in the search field before the buttons appeared.
                            self.local_held.insert(slot, false);
                        } else {
                            self.swallowed.insert(slot);
                        }
                        return repeat;
                    }
                    _ => return false,
                };
                if matches!(action, Shortcut::PickerMove(_) | Shortcut::PickerPage(_)) {
                    self.swallowed.insert(slot);
                    (self.shortcut)(action);
                } else {
                    // A selection, placement or cancel key stays local until its
                    // release, even when its action changes the active stage/pane.
                    self.local_held.insert(slot, false);
                    if !repeat {
                        (self.shortcut)(action);
                    }
                }
                return true;
            }
            // Native text editing owns printable keys, composition and clipboard shortcuts.
            return false;
        }
        if matches!(vk, 0x09 | 0x0d | 0x20 | 0x26 | 0x28) && self.swallowed.contains(&slot) {
            // The button or row that owned the key may have closed the picker.
            match message.message {
                WM_KEYDOWN | WM_SYSKEYDOWN if message.lParam.0 & (1 << 30) != 0 => return true,
                WM_CHAR | WM_SYSCHAR if matches!(vk, 0x09 | 0x0d | 0x20) => return true,
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    self.swallowed.remove(&slot);
                }
                _ => {}
            }
        }
        if ime::active() {
            match message.message {
                WM_CHAR | WM_SYSCHAR => return true,
                WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => return false,
                _ => {}
            }
        }
        if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) && vk == VK_F11.0 as u32 {
            if message.lParam.0 & (1 << 30) == 0 {
                (self.shortcut)(Shortcut::Fullscreen);
            }
            self.swallowed.insert(slot);
            return true;
        }
        let mods = modifiers();
        if self.switcher {
            if matches!(
                message.message,
                WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR
            ) {
                return true;
            }
            if matches!(message.message, WM_KEYUP | WM_SYSKEYUP)
                && self.switcher_trigger.released(slot, mods)
            {
                self.swallowed.remove(&slot);
                self.switcher = false;
                (self.shortcut)(Shortcut::CommitTab);
                return true;
            }
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                let binding = self.keymap.resolve(vk, mods, false, unsafe {
                    GetKeyState(VK_RMENU.0 as i32) < 0
                });
                let map = matches!(self.switcher_trigger, SwitchTrigger::SplitMap);
                let shortcut = match (binding.filter(|_| !map), vk) {
                    (_, 0x09) if map && mods.contains(KeyModifiers::SHIFT) => {
                        Some(Shortcut::PreviousTab)
                    }
                    (_, 0x09) if map => Some(Shortcut::NextTab),
                    (_, 0x25) if map => Some(Shortcut::PreviewSplit(Direction::Left)),
                    (_, 0x26) if map => Some(Shortcut::PreviewSplit(Direction::Up)),
                    (_, 0x27) if map => Some(Shortcut::PreviewSplit(Direction::Right)),
                    (_, 0x28) if map => Some(Shortcut::PreviewSplit(Direction::Down)),
                    (Some(Action::PreviousTab), _) => Some(Shortcut::PreviousTab),
                    (Some(Action::NextTab), _) => Some(Shortcut::NextTab),
                    (_, 0x26) => Some(Shortcut::PreviousTab),
                    (_, 0x28) => Some(Shortcut::NextTab),
                    (_, 0x24) => Some(Shortcut::SwitchJump(SwitchJump::First)),
                    (_, 0x23) => Some(Shortcut::SwitchJump(SwitchJump::Last)),
                    (_, 0x21) => Some(Shortcut::SwitchJump(SwitchJump::PageUp)),
                    (_, 0x22) => Some(Shortcut::SwitchJump(SwitchJump::PageDown)),
                    (_, 0x30..=0x39) => {
                        Some(Shortcut::SwitchJump(SwitchJump::Digit((vk - 0x30) as u8)))
                    }
                    (_, 0x60..=0x69) => {
                        Some(Shortcut::SwitchJump(SwitchJump::Digit((vk - 0x60) as u8)))
                    }
                    (_, 0x08) => Some(Shortcut::SwitchJump(SwitchJump::Backspace)),
                    (_, 0x1b) => Some(Shortcut::CancelTab),
                    (_, 0x0d) => Some(Shortcut::CommitTab),
                    _ => None,
                };
                if let Some(shortcut) = shortcut {
                    self.swallowed.insert(slot);
                    if matches!(
                        shortcut,
                        Shortcut::SwitchJump(SwitchJump::Digit(_) | SwitchJump::Backspace)
                    ) && message.lParam.0 & (1 << 30) != 0
                    {
                        return true;
                    }
                    // Invalid split numbers stay in the selector. Wait for
                    // the view to confirm a valid Enter before releasing input.
                    if matches!(shortcut, Shortcut::CancelTab)
                        || (!map && matches!(shortcut, Shortcut::CommitTab))
                    {
                        self.switcher = false;
                    }
                    (self.shortcut)(shortcut);
                    return true;
                }
                // Other keys belong to the switcher until it commits or cancels.
                self.swallowed.insert(slot);
                return true;
            }
        }
        if matches!(message.message, WM_KEYUP | WM_SYSKEYUP) && self.swallowed.remove(&slot) {
            return true;
        }
        if !file_preview
            && (!self.search || matches!(self.search_field, Some(SearchField::TriageSearch(_))))
            && self.submit_focused_field(message, slot, vk, mods)
        {
            return true;
        }
        if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
            let right_alt = unsafe { GetKeyState(VK_RMENU.0 as i32) < 0 };
            let find_editor = self.search
                && self.target.is_some()
                && !self.drawer_focused
                && !self.search_field_owns_keys();
            let shortcut = if find_editor {
                match (vk, mods) {
                    (0x0d, KeyModifiers::NONE) => Some(Shortcut::FindNext),
                    (0x0d, KeyModifiers::SHIFT) => Some(Shortcut::FindPrevious),
                    (0x0d, KeyModifiers::CTRL) => Some(Shortcut::FindList { preview: false }),
                    (0x1b, KeyModifiers::NONE) => Some(Shortcut::FindClose),
                    (0x1b, KeyModifiers::SHIFT) => Some(Shortcut::FindReturn),
                    (0x43, mods)
                        if mods == (KeyModifiers::CTRL | KeyModifiers::SHIFT) && !right_alt =>
                    {
                        Some(Shortcut::FindCopy)
                    }
                    _ => self.find_binding(vk, mods, right_alt).or(
                        match (self.find_field_focused, vk, mods) {
                            (true, 0x73, KeyModifiers::NONE) => {
                                Some(Shortcut::FindList { preview: true })
                            }
                            (true, 0x77, KeyModifiers::NONE) => Some(Shortcut::FindInspect(None)),
                            (true, 0x26 | 0x28, KeyModifiers::NONE) => {
                                Some(Shortcut::FindHistory { older: vk == 0x26 })
                            }
                            (true, 0x26 | 0x28, KeyModifiers::CTRL) if !right_alt => {
                                Some(Shortcut::FindEdge { newest: vk == 0x28 })
                            }
                            _ => None,
                        },
                    ),
                }
            } else if let Some(id) = self.profile_editor.filter(|_| self.target.is_none()) {
                self.keymap
                    .resolve_in_profile(vk, mods, right_alt)
                    .map(|action| match action {
                        Action::TestConnection => Shortcut::TestConnection(Some(id)),
                        _ => Shortcut::from(action),
                    })
            } else if let Some(target) = self.analysis.filter(|_| {
                self.target.is_none() && !self.drawer_focused && !self.search_field_owns_keys()
            }) {
                self.keymap
                    .resolve_in_find(vk, mods, right_alt)
                    .and_then(|action| {
                        let key = match action {
                            Action::Find => AnalysisKey::Find,
                            Action::FindNext if target.finder.is_some() => AnalysisKey::Next,
                            Action::FindPrevious if target.finder.is_some() => {
                                AnalysisKey::Previous
                            }
                            Action::FindNext | Action::FindPrevious => return None,
                            other => return Some(Shortcut::from(other)),
                        };
                        (!ime::native_composing(message.hwnd))
                            .then_some(Shortcut::AnalysisSearch(target, key))
                    })
            } else if let Some(page) = self.history_page.filter(|_| {
                self.target.is_none() && !self.drawer_focused && !self.search_field_owns_keys()
            }) {
                self.keymap
                    .resolve_in_find(vk, mods, right_alt)
                    .filter(|action| *action != Action::Find)
                    .map(|action| match action {
                        Action::FindNext | Action::FindPrevious => Shortcut::HistoryStep {
                            page,
                            previous: action == Action::FindPrevious,
                        },
                        _ => Shortcut::from(action),
                    })
            } else {
                self.keymap
                    .resolve(
                        vk,
                        mods,
                        self.target.is_some()
                            && !self.drawer_focused
                            && !self.search_field_owns_keys(),
                        right_alt,
                    )
                    .map(Shortcut::from)
            };
            if let Some(shortcut) = shortcut {
                if matches!(
                    shortcut,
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
                        | Shortcut::FindClose
                        | Shortcut::FindReturn
                ) {
                    if find_editor && ime::native_composing(message.hwnd) {
                        self.native_keys.insert(slot);
                        return false;
                    }
                    if message.lParam.0 & (1 << 30) == 0 {
                        // Gate subsequent input immediately, while the UI mounts the Find box.
                        if !matches!(shortcut, Shortcut::FindClose | Shortcut::FindReturn) {
                            self.set_search(true);
                        }
                        let press =
                            if matches!(shortcut, Shortcut::FindNext | Shortcut::FindPrevious) {
                                FindPress::Navigate(mods, shortcut)
                            } else {
                                FindPress::Held
                            };
                        self.find_keys.insert(slot, press);
                        // Keep the selected occurrence even if another F3 or a repaint
                        // reaches the app before it processes this key.
                        let shortcut = if let Shortcut::FindInspect(_) = shortcut {
                            Shortcut::FindInspect(
                                self.target
                                    .as_ref()
                                    .and_then(|t| t.frames.load().search.as_ref()?.line_target),
                            )
                        } else {
                            shortcut
                        };
                        (self.shortcut)(shortcut);
                    }
                    return true;
                }
                if matches!(shortcut, Shortcut::NextTab | Shortcut::PreviousTab)
                    && self.preferences.tab_switcher_mode != TabSwitcherMode::Disabled
                {
                    self.switcher_trigger = SwitchTrigger::new(slot, mods);
                    self.switcher = true;
                }
                self.swallowed.insert(slot);
                if message.lParam.0 & (1 << 30) == 0
                    || matches!(
                        shortcut,
                        Shortcut::ScrollMark(MarkAction::Line(_)) | Shortcut::ScrollVisiblePage(_)
                    )
                {
                    if matches!(shortcut, Shortcut::ChooseSplit | Shortcut::SwapWithSplit) {
                        self.switcher_trigger = SwitchTrigger::SplitMap;
                        self.switcher = true;
                    }
                    if matches!(
                        shortcut,
                        Shortcut::CommandPalette
                            | Shortcut::PanePicker
                            | Shortcut::FindPaneActivity
                            | Shortcut::FindWaitingPanes
                            | Shortcut::FindUnreadPanes
                            | Shortcut::ManageLineAlerts
                            | Shortcut::FindRecentPanes
                            | Shortcut::FindSshConnections
                            | Shortcut::FindOfflineSsh
                            | Shortcut::FindSshPrompts
                            | Shortcut::FindTab
                            | Shortcut::FindTabActivity
                            | Shortcut::FindWindow
                            | Shortcut::FindWorkspace
                            | Shortcut::FindUnsavedDrafts
                            | Shortcut::FindAlert
                            | Shortcut::FindRecentAddress
                            | Shortcut::FindMatchingProfiles
                            | Shortcut::FindProfile
                            | Shortcut::OpenProfileInNewWindow
                            | Shortcut::FindProfileSplit(_)
                            | Shortcut::FindClosedTab
                            | Shortcut::FindClosedPane
                            | Shortcut::FindCommandHistory
                            | Shortcut::ComposeCommand
                            | Shortcut::FindBookmark
                            | Shortcut::FindWindowBookmarks
                            | Shortcut::FindAllPanes
                            | Shortcut::MovePaneToExistingTab
                    ) {
                        self.picker = Some(match shortcut {
                            Shortcut::FindCommandHistory => PickerStage::CommandHistory,
                            Shortcut::ComposeCommand => PickerStage::ComposeCommand,
                            Shortcut::FindClosedTab | Shortcut::FindClosedPane => {
                                PickerStage::ClosedHistory
                            }
                            Shortcut::FindRecentAddress
                            | Shortcut::FindMatchingProfiles
                            | Shortcut::FindProfile
                            | Shortcut::OpenProfileInNewWindow
                            | Shortcut::FindProfileSplit(_) => PickerStage::Profiles,
                            Shortcut::CommandPalette => PickerStage::Palette,
                            Shortcut::PanePicker
                            | Shortcut::FindPaneActivity
                            | Shortcut::FindWaitingPanes
                            | Shortcut::FindUnreadPanes
                            | Shortcut::ManageLineAlerts
                            | Shortcut::FindRecentPanes
                            | Shortcut::FindSshConnections
                            | Shortcut::FindOfflineSsh
                            | Shortcut::FindSshPrompts => PickerStage::PaneSearch,
                            Shortcut::MovePaneToExistingTab => PickerStage::PaneDestination,
                            Shortcut::FindTab
                            | Shortcut::FindTabActivity
                            | Shortcut::FindWindow => PickerStage::WindowsOrTabs,
                            Shortcut::FindWorkspace | Shortcut::FindUnsavedDrafts => {
                                PickerStage::SearchSyntax
                            }
                            Shortcut::FindBookmark | Shortcut::FindWindowBookmarks => {
                                PickerStage::Bookmarks
                            }
                            Shortcut::FindAlert => PickerStage::Alerts,
                            _ => PickerStage::TextSearch,
                        });
                        self.local_held.insert(slot, false);
                    }
                    if matches!(shortcut, Shortcut::KeyboardHints) {
                        self.local_mode = Some(LocalMode::Hints);
                    } else if matches!(shortcut, Shortcut::CopyMode | Shortcut::SelectAll) {
                        self.local_mode = Some(LocalMode::Copy);
                        self.local_held.insert(slot, false);
                    }
                    if let Shortcut::ResizePane(direction) = shortcut {
                        self.held_resize = Some(HeldResize {
                            key: slot,
                            repeat: Some((mods, direction)),
                        });
                    }
                    if let Shortcut::CommandInView(operation, _) = shortcut {
                        if let Some(target) = &self.target
                            && let Some(link) = target.frames.load().command_in_view()
                        {
                            (self.shortcut)(Shortcut::CommandInView(operation, Some(link)));
                        }
                    } else if let Shortcut::ScrollVisiblePage(older) = shortcut {
                        self.scroll_visible_page(older);
                    } else if let Shortcut::ScrollMark(action) = shortcut {
                        // Bind the mark and screen to the pane that owned the keydown.
                        if let Some(target) = &self.target
                            && let Some(command) = action.command(&target.frames.load())
                        {
                            let _ = target.sender.send(command);
                        }
                    } else if shortcut == Shortcut::ClearScrollback {
                        // Bind the destructive action to the pane receiving this keydown.
                        if let Some(target) = &self.target {
                            let _ = target.sender.send(Command::ClearScrollback);
                        }
                    } else {
                        (self.shortcut)(shortcut);
                    }
                }
                return true;
            }
        }
        if (self.search || self.drawer_focused || self.search_field_owns_keys())
            && !matches!(message.message, WM_MOUSEWHEEL | WM_POINTERWHEEL)
        {
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                self.native_keys.insert(slot);
            }
            return false;
        }
        let Some(Target { sender, frames }) = &self.target else {
            return false;
        };
        match message.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                // Let Windows translate injected Unicode and IME-owned input into WM_CHAR.
                if vk == VK_PACKET.0 as u32 || vk == VK_PROCESSKEY.0 as u32 {
                    return false;
                }
                // Leave window-system shortcuts to Windows.
                if mods.contains(KeyModifiers::ALT)
                    && (vk == VK_F4.0 as u32 || vk == VK_SPACE.0 as u32)
                {
                    return false;
                }
                // Once the terminal owns V, changing modifiers while it repeats
                // must never turn the held key into a clipboard read.
                let terminal_v = vk == 0x56
                    && (self.pressed.contains_key(&slot)
                        || (self.preferences.send_ctrl_v_to_terminal
                            && (mods == KeyModifiers::CTRL || message.lParam.0 & (1 << 30) != 0)));
                let local = if terminal_v {
                    None
                } else if mods.contains(KeyModifiers::CTRL | KeyModifiers::ALT)
                    && vk == 0x56
                    && unsafe { GetKeyState(VK_RMENU.0 as i32) >= 0 }
                {
                    Some(Shortcut::PasteRaw)
                } else if mods.contains(KeyModifiers::CTRL) && !mods.contains(KeyModifiers::ALT) {
                    match vk {
                        0x56 => Some(Shortcut::Paste),
                        0x43 if mods.contains(KeyModifiers::SHIFT) || self.selection => {
                            Some(Shortcut::Copy)
                        }
                        0x2d => Some(Shortcut::Copy),
                        0xbb | 0x6b => Some(Shortcut::Zoom(1)),
                        0xbd | 0x6d => Some(Shortcut::Zoom(-1)),
                        0x30 | 0x60 => Some(Shortcut::ResetZoom),
                        _ => None,
                    }
                } else if mods.contains(KeyModifiers::SHIFT) && vk == 0x2d {
                    Some(Shortcut::Paste)
                } else {
                    None
                };
                if let Some(shortcut) = local {
                    self.swallowed.insert(slot);
                    (self.shortcut)(shortcut);
                    return true;
                }
                if mods.contains(KeyModifiers::SHIFT) && vk == VK_PRIOR.0 as u32 {
                    self.swallowed.insert(slot);
                    let _ = sender.send(Command::Scroll(
                        frames.load().rows.len().saturating_sub(1).max(1) as isize,
                    ));
                    return true;
                }
                if mods.contains(KeyModifiers::SHIFT) && vk == VK_NEXT.0 as u32 {
                    self.swallowed.insert(slot);
                    let _ = sender.send(Command::Scroll(
                        -(frames.load().rows.len().saturating_sub(1).max(1) as isize),
                    ));
                    return true;
                }
                if mods == (KeyModifiers::CTRL | KeyModifiers::SHIFT) && matches!(vk, 0x26 | 0x28) {
                    self.swallowed.insert(slot);
                    let _ = sender.send(Command::Prompt(if vk == 0x26 { -1 } else { 1 }));
                    return true;
                }
                if mods == (KeyModifiers::CTRL | KeyModifiers::SHIFT) && matches!(vk, 0x24 | 0x23) {
                    self.swallowed.insert(slot);
                    let _ = sender.send(Command::JumpEdge(vk == 0x24));
                    return true;
                }
                if vk == VK_F5.0 as u32 && frames.load().status.starts_with("Terminal lab") {
                    let _ = sender.send(Command::ReloadDemo);
                    return true;
                }
                if self.is_read_only() {
                    self.local_held.insert(slot, false);
                    return true;
                }
                if let Some(held) = self.pressed.get(&slot) {
                    if !self.game_mode {
                        emit_key(
                            sender,
                            held.peers(&self.broadcast),
                            held.key,
                            held.details.as_ref(),
                            mods,
                            true,
                            Some((vk, scan)),
                        );
                    }
                    return true;
                }
                if message.lParam.0 & (1 << 30) != 0 {
                    // Windows tracks the preceding down by VK. A different
                    // physical key mapped to the same VK can be a fresh press.
                    let sibling_down = self.pressed.values().any(|held| held.vk == vk);
                    if !sibling_down {
                        return true;
                    }
                }
                let mut details = None;
                let key = special_key(vk).or_else(|| {
                    let mut keyboard = [0u8; 256];
                    unsafe {
                        GetKeyboardState(&mut keyboard).ok()?;
                    }
                    let altgr = keyboard[VK_RMENU.0 as usize] & 0x80 != 0
                        && mods.contains(KeyModifiers::CTRL);
                    if !altgr {
                        clear_command_modifiers(&mut keyboard);
                    }
                    let base = (!altgr)
                        .then(|| layout_level(vk, scan, keyboard, false))
                        .flatten();
                    // Shift may change while held. Query its layout level before the
                    // stateful translation consumes any pending dead-key composition.
                    let shifted =
                        base.filter(|&b| physical.is_some_and(|p| p != b))
                            .and_then(|base| {
                                layout_level(vk, scan, keyboard, true).filter(|&s| s != base)
                            });
                    let mut translated = [0u16; 8];
                    // This adapter consumes the keydown, so it owns dead-key translation.
                    let count = unsafe {
                        ToUnicodeEx(
                            vk,
                            scan,
                            &keyboard,
                            &mut translated,
                            0,
                            Some(GetKeyboardLayout(0)),
                        )
                    };
                    let (key, mut translated) =
                        translated_key(count, &translated, base, physical, altgr)?;
                    translated.shifted = shifted;
                    details = Some(translated);
                    Some(key)
                });
                // A keypad function can have a protocol identity even when the
                // active layout produced no text. Clear has no legacy encoding.
                let key = key.or_else(|| keypad.map(|_| KeyCode::Clear));
                if let Some(key) = key {
                    if let Some(keypad) = keypad {
                        details.get_or_insert_with(KeyDetails::default).keypad = Some(keypad);
                    } else if key == KeyCode::Char(' ')
                        && let Some(position) = physical.filter(|&p| p != ' ')
                        && details.is_none()
                    {
                        // Space normally takes the special-key path (including Ctrl+Space).
                        details = Some(KeyDetails {
                            base: Some(' '),
                            physical: Some(position),
                            ..Default::default()
                        });
                    }
                    // A bare modifier or lock key types nothing: keep the selection so
                    // Ctrl+C can copy it and Shift+click can extend it.
                    if !matches!(
                        key,
                        KeyCode::LeftShift
                            | KeyCode::RightShift
                            | KeyCode::LeftControl
                            | KeyCode::RightControl
                            | KeyCode::LeftAlt
                            | KeyCode::RightAlt
                            | KeyCode::LeftWindows
                            | KeyCode::RightWindows
                            | KeyCode::CapsLock
                            | KeyCode::NumLock
                    ) {
                        (self.shortcut)(Shortcut::ClearSelection);
                    }
                    let mirrored = emit_key(
                        sender,
                        &self.broadcast,
                        key,
                        details.as_ref(),
                        mods,
                        true,
                        None,
                    );
                    self.pressed.insert(
                        slot,
                        HeldKey {
                            vk,
                            key,
                            details,
                            mirrored,
                        },
                    );
                    true
                } else {
                    // Modifiers/dead keys must not trigger WinUI keyboard navigation.
                    matches!(vk, 0x10..=0x14 | 0xa0..=0xa5) || (0x20..=0xfe).contains(&vk)
                }
            }
            WM_KEYUP | WM_SYSKEYUP => {
                if let Some(held) = self.pressed.remove(&slot) {
                    emit_key(
                        sender,
                        held.peers(&self.broadcast),
                        held.key,
                        held.details.as_ref(),
                        mods,
                        false,
                        None,
                    );
                    return true;
                }
                false
            }
            WM_CHAR => {
                if self.is_read_only() {
                    return true;
                }
                (self.shortcut)(Shortcut::ClearSelection);
                let unit = vk as u16;
                if (0xd800..=0xdbff).contains(&unit) {
                    self.surrogate = Some(unit);
                    return true;
                }
                let units = self
                    .surrogate
                    .take()
                    .map(|high| vec![high, unit])
                    .unwrap_or_else(|| vec![unit]);
                let text = String::from_utf16_lossy(&units);
                send_keyboard(sender, &self.broadcast, Command::Text(text));
                true
            }
            WM_MOUSEWHEEL | WM_POINTERWHEEL => {
                let delta = ((message.wParam.0 >> 16) as u16) as i16;
                self.wheel(delta, mods)
            }
            _ => false,
        }
    }
    fn scroll_visible_page(&self, older: bool) {
        if let Some(target) = self.target.as_ref() {
            let lines = target.frames.load().rows.len().saturating_sub(1).max(1) as isize;
            self.wheel_panes
                .scroll_visible(if older { lines } else { -lines });
        }
    }

    fn wheel(&mut self, delta: i16, mods: KeyModifiers) -> bool {
        if self.modal
            || self.switcher
            || self.picker.is_some()
            || self.local_mode.is_some()
            || (self.drawer_pane.is_some() && self.wheel_panes.hovered.is_none())
        {
            return false;
        }
        let Some(target) = &self.target else {
            return false;
        };
        if mods.contains(KeyModifiers::CTRL) && self.preferences.scroll_to_zoom {
            let steps = wheel_steps(&mut self.zoom_remainder, delta);
            if steps != 0 {
                (self.shortcut)(Shortcut::Zoom(steps));
            }
        } else if mods == (KeyModifiers::ALT | KeyModifiers::SHIFT) {
            let Some((id, steps)) = self.wheel_panes.linked_steps(delta) else {
                return false;
            };
            if steps != 0 {
                let lines = wheel_lines(&self.wheel_panes.visible[&id].0, steps);
                if lines != 0 {
                    self.wheel_panes.scroll_visible(lines);
                }
            }
        } else {
            let (target, remainder) = if self.wheel_panes.visible.is_empty() {
                (target, &mut self.wheel_remainder)
            } else if let Some(hit) = self.wheel_panes.target() {
                hit
            } else {
                return false;
            };
            let steps = wheel_steps(remainder, delta);
            if steps != 0 {
                let lines = wheel_lines(target, steps);
                if lines != 0 {
                    let _ = target.sender.send(Command::Wheel(lines, mods));
                }
            }
        }
        true
    }
}
fn copy_mode_key(
    action: Option<Action>,
    vk: u32,
    mods: KeyModifiers,
) -> Option<w11term::copy_mode::CopyKey> {
    use w11term::copy_mode::{CopyKey, Mark};
    let (mark, previous) = match action {
        // Queue formatted copies behind a pending Select All or movement,
        // just like their local copy-mode keys.
        Some(Action::CopyOneLine) => return Some(CopyKey::CopyOneLine),
        Some(Action::CopySelectionMarkdown) => return Some(CopyKey::CopyMarkdown),
        Some(Action::ComposeCommand) => return Some(CopyKey::Compose),
        Some(Action::ToggleBookmark) => return Some(CopyKey::ToggleBookmark),
        Some(Action::PreviousBookmark) => (Mark::Bookmark, true),
        Some(Action::NextBookmark) => (Mark::Bookmark, false),
        Some(Action::PreviousCommandOutput) => (Mark::Output, true),
        Some(Action::NextCommandOutput) => (Mark::Output, false),
        Some(Action::PreviousFailedCommand) => (Mark::Failure, true),
        Some(Action::NextFailedCommand) => (Mark::Failure, false),
        _ => return CopyKey::from_vk(vk, mods),
    };
    Some(CopyKey::Jump { mark, previous })
}

impl From<Action> for Shortcut {
    fn from(action: Action) -> Self {
        match action {
            Action::FocusLeft => Self::FocusPane(Direction::Left),
            Action::FocusRight => Self::FocusPane(Direction::Right),
            Action::FocusUp => Self::FocusPane(Direction::Up),
            Action::FocusDown => Self::FocusPane(Direction::Down),
            Action::FocusPreviousPane => Self::FocusPreviousPane,
            Action::FocusLastUsedSplit => Self::FocusLastUsedSplit,
            Action::PaneHistoryBack => Self::PaneHistory { forward: false },
            Action::PaneHistoryForward => Self::PaneHistory { forward: true },
            Action::FocusNextSplit => Self::CycleSplit { previous: false },
            Action::FocusPreviousSplit => Self::CycleSplit { previous: true },
            Action::ChooseSplit => Self::ChooseSplit,
            Action::SwapWithSplit => Self::SwapWithSplit,
            Action::SwapWithLargestSplit => Self::SwapWithLargestSplit,
            Action::FocusNextUnread => Self::FocusUnread { previous: false },
            Action::FocusPreviousUnread => Self::FocusUnread { previous: true },
            Action::FocusNextWaiting => Self::FocusWaiting { previous: false },
            Action::FocusPreviousWaiting => Self::FocusWaiting { previous: true },
            Action::MarkSourceRead => Self::MarkSourceRead,
            Action::ShowPaneAlerts => Self::ShowPaneAlerts,
            Action::ResizeLeft => Self::ResizePane(Direction::Left),
            Action::ResizeRight => Self::ResizePane(Direction::Right),
            Action::ResizeUp => Self::ResizePane(Direction::Up),
            Action::ResizeDown => Self::ResizePane(Direction::Down),
            Action::SwapPaneLeft => Self::SwapPane(Direction::Left),
            Action::SwapPaneRight => Self::SwapPane(Direction::Right),
            Action::SwapPaneUp => Self::SwapPane(Direction::Up),
            Action::SwapPaneDown => Self::SwapPane(Direction::Down),
            Action::SplitRight => Self::SplitRight,
            Action::SplitBelow => Self::SplitBelow,
            Action::SplitAuto => Self::SplitAuto,
            Action::SplitRightInCurrentDirectory => Self::SplitRightInCurrentDirectory,
            Action::SplitBelowInCurrentDirectory => Self::SplitBelowInCurrentDirectory,
            Action::NewTabInCurrentDirectory => Self::NewTabInCurrentDirectory,
            Action::NewTabOnSshConnection => Self::NewTabOnSshConnection,
            Action::SplitRightOnSshConnection => Self::SplitOnSshConnection(Axis::Columns),
            Action::SplitBelowOnSshConnection => Self::SplitOnSshConnection(Axis::Rows),
            Action::CopyCurrentDirectory => Self::CopyCurrentDirectory,
            Action::ZoomPane => Self::ZoomPane,
            Action::RotateSplit => Self::RotateSplit,
            Action::BalancePanes => Self::BalancePanes,
            Action::ArrangePanesGrid => Self::ArrangePanes(Arrangement::Grid),
            Action::ArrangePanesColumns => Self::ArrangePanes(Arrangement::Columns),
            Action::ArrangePanesRows => Self::ArrangePanes(Arrangement::Rows),
            Action::ApplyWorkspaceLayout => Self::ApplyWorkspaceLayout,
            Action::UndoPaneLayout => Self::UndoPaneLayout,
            Action::RedoPaneLayout => Self::RedoPaneLayout,
            Action::ClosePane => Self::ClosePane,
            Action::MovePane => Self::MovePane,
            Action::MovePaneToNewWindow => Self::MovePaneToNewWindow,
            Action::MovePaneToExistingTab => Self::MovePaneToExistingTab,
            Action::Workspaces => Self::Workspaces,
            Action::CommandPalette => Self::CommandPalette,
            Action::FocusMode => Self::FocusMode,
            Action::DropDown => Self::DropDown,
            Action::DropDownAutoHide => Self::DropDownAutoHide,
            Action::ToggleTabSidebar => Self::ToggleTabSidebar,
            Action::ExpandSidebarTabs => Self::ExpandSidebarTabs(true),
            Action::CollapseSidebarTabs => Self::ExpandSidebarTabs(false),
            Action::NarrowTabSidebar => Self::TabSidebarWidth(TabSidebarWidth::Narrow),
            Action::WidenTabSidebar => Self::TabSidebarWidth(TabSidebarWidth::Widen),
            Action::FitTabSidebar => Self::FitTabSidebar,
            Action::ResetTabSidebarWidth => Self::TabSidebarWidth(TabSidebarWidth::Reset),
            Action::AlwaysOnTop => Self::AlwaysOnTop,
            Action::PanePicker => Self::PanePicker,
            Action::FindPaneActivity => Self::FindPaneActivity,
            Action::FindWaitingPanes => Self::FindWaitingPanes,
            Action::FindUnreadPanes => Self::FindUnreadPanes,
            Action::ManageLineAlerts => Self::ManageLineAlerts,
            Action::FindRecentPanes => Self::FindRecentPanes,
            Action::FindSshConnections => Self::FindSshConnections,
            Action::FindOfflineSsh => Self::FindOfflineSsh,
            Action::FindSshPrompts => Self::FindSshPrompts,
            Action::SshHealth => Self::SshHealth,
            Action::SftpFiles => Self::SftpFiles,
            Action::FindTab => Self::FindTab,
            Action::FindTabActivity => Self::FindTabActivity,
            Action::RenameTab => Self::RenameTab,
            Action::RenamePane => Self::RenamePane,
            Action::RenameWindow => Self::RenameWindow,
            Action::FindWindow => Self::FindWindow,
            Action::FindWorkspace => Self::FindWorkspace,
            Action::FindUnsavedDrafts => Self::FindUnsavedDrafts,
            Action::FindAlert => Self::FindAlert,
            Action::FindRecentAddress => Self::FindRecentAddress,
            Action::FindMatchingProfiles => Self::FindMatchingProfiles,
            Action::FindProfile => Self::FindProfile,
            Action::QuickConnect => Self::QuickConnect,
            Action::NewProfile => Self::NewProfile,
            Action::TestConnection => Self::TestConnection(None),
            Action::OpenProfileInNewWindow => Self::OpenProfileInNewWindow,
            Action::FindProfileSplitRight => Self::FindProfileSplit(Axis::Columns),
            Action::FindProfileSplitBelow => Self::FindProfileSplit(Axis::Rows),
            Action::FindClosedTab => Self::FindClosedTab,
            Action::FindClosedPane => Self::FindClosedPane,
            Action::FindCommandHistory => Self::FindCommandHistory,
            Action::ComposeCommand => Self::ComposeCommand,
            Action::InspectCommand => Self::CommandInView(InView::Open, None),
            Action::InsertCommandInView => Self::CommandInView(InView::InsertCommand, None),
            Action::CopyCommandInView => Self::CommandInView(InView::CopyCommand, None),
            Action::CopyCommandOutputInView => Self::CommandInView(InView::CopyOutput, None),
            Action::CopyCommandMarkdownInView => Self::CommandInView(InView::CopyMarkdown, None),
            Action::LookupCommandInView => Self::CommandInView(InView::Manual, None),
            Action::SaveCommandOutputInView => Self::CommandInView(InView::SaveOutput, None),
            Action::ExplainCommandInView => Self::CommandInView(InView::Explain, None),
            Action::CollectCommandInView => Self::CommandInView(InView::Collect, None),
            Action::ToggleBookmark => Self::ScrollMark(MarkAction::Toggle),
            Action::ScrollUpLine => Self::ScrollMark(MarkAction::Line(true)),
            Action::ScrollDownLine => Self::ScrollMark(MarkAction::Line(false)),
            Action::ScrollVisiblePanesUp => Self::ScrollVisiblePage(true),
            Action::ScrollVisiblePanesDown => Self::ScrollVisiblePage(false),
            Action::PreviousBookmark => Self::ScrollMark(MarkAction::Bookmark(true)),
            Action::NextBookmark => Self::ScrollMark(MarkAction::Bookmark(false)),
            Action::ScrollbackBack => Self::ScrollMark(MarkAction::History { forward: false }),
            Action::ScrollbackForward => Self::ScrollMark(MarkAction::History { forward: true }),
            Action::PreviousCommandOutput => Self::ScrollMark(MarkAction::CommandOutput(true)),
            Action::NextCommandOutput => Self::ScrollMark(MarkAction::CommandOutput(false)),
            Action::PreviousFailedCommand => Self::ScrollMark(MarkAction::Failed(true)),
            Action::NextFailedCommand => Self::ScrollMark(MarkAction::Failed(false)),
            Action::FindBookmark => Self::FindBookmark,
            Action::FindWindowBookmarks => Self::FindWindowBookmarks,
            Action::Find => Self::Find,
            Action::FindNext => Self::FindNext,
            Action::FindPrevious => Self::FindPrevious,
            Action::FindAllPanes => Self::FindAllPanes,
            Action::ToggleSelectionHighlight => Self::ToggleSelectionHighlight,
            Action::ClearPaneHighlights => Self::ClearPaneHighlights,
            Action::KeyboardHints => Self::KeyboardHints,
            Action::CopyMode => Self::CopyMode,
            Action::SelectAll => Self::SelectAll,
            Action::CopyOneLine => Self::CopyOneLine,
            Action::CopySelectionMarkdown => Self::CopySelectionMarkdown,
            Action::CopyPaneText => Self::CopyPaneText(PaneTextFormat::Plain),
            Action::CopyPaneTextMarkdown => Self::CopyPaneText(PaneTextFormat::Markdown),
            Action::PasteOneLine => Self::PasteOneLine,
            Action::ClearScrollback => Self::ClearScrollback,
            Action::NextTab => Self::NextTab,
            Action::PreviousTab => Self::PreviousTab,
            Action::MoveTabLeft => Self::MoveTabLeft,
            Action::MoveTabRight => Self::MoveTabRight,
            Action::MoveTabToPosition => Self::MoveTabToPosition,
            Action::NewTab => Self::NewTab,
            Action::DuplicateTabLayout => Self::DuplicateTabLayout,
            Action::DuplicateTabLayoutInCurrentFolders => Self::DuplicateTabLayoutInCurrentFolders,
            Action::DuplicateTabLayoutInNewWindow => Self::DuplicateTabLayoutInNewWindow,
            Action::ReopenClosedTab => Self::ReopenClosedTab,
            Action::ReopenClosedPane => Self::ReopenClosedPane,
            Action::CloseTab => Self::CloseTab,
            Action::SelectTab(number) => Self::Select(usize::from(number - 1)),
        }
    }
}

pub enum SwitcherInput {
    Closed,
    Tabs,
    Splits,
}

#[derive(Clone, Copy)]
enum SwitchTrigger {
    SplitMap,
    Modifier(KeyModifiers),
    Key(KeySlot),
}
impl SwitchTrigger {
    fn new(slot: KeySlot, mods: KeyModifiers) -> Self {
        [KeyModifiers::CTRL, KeyModifiers::ALT, KeyModifiers::SHIFT]
            .into_iter()
            .find(|flag| mods.contains(*flag))
            .map_or(Self::Key(slot), Self::Modifier)
    }
    fn released(self, slot: KeySlot, mods: KeyModifiers) -> bool {
        match self {
            Self::SplitMap => false,
            Self::Key(key) => key == slot,
            Self::Modifier(flag) => {
                !mods.contains(flag)
                    && match flag {
                        KeyModifiers::CTRL => matches!(slot, KeySlot::Virtual(0x11 | 0xa2 | 0xa3)),
                        KeyModifiers::ALT => matches!(slot, KeySlot::Virtual(0x12 | 0xa4 | 0xa5)),
                        _ => matches!(slot, KeySlot::Virtual(0x10 | 0xa0 | 0xa1)),
                    }
            }
        }
    }
}
pub fn cell_pixel_offset(coordinate: f32, cell: f32, scale: f32) -> isize {
    ((coordinate.max(0.0) % cell.max(1.0)) * scale).round() as isize
}
fn wheel_lines(target: &Target, steps: i32) -> isize {
    let mut lines = 3u32;
    // Respect Windows' configured lines-per-notch, including page scrolling.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&mut lines as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    let count = if lines == u32::MAX {
        target.frames.load().rows.len().saturating_sub(1).max(1)
    } else {
        lines.min(1000) as usize
    };
    steps as isize * count as isize
}

fn wheel_steps(remainder: &mut i32, delta: i16) -> i32 {
    *remainder += delta as i32;
    let steps = *remainder / 120;
    *remainder %= 120;
    steps
}

fn key_identity(vk: u32, data: isize) -> u32 {
    match vk {
        0x10 => {
            if (data >> 16) & 0xff == 0x36 {
                0xa1
            } else {
                0xa0
            }
        }
        0x11 => {
            if data & (1 << 24) != 0 {
                0xa3
            } else {
                0xa2
            }
        }
        0x12 => {
            if data & (1 << 24) != 0 {
                0xa5
            } else {
                0xa4
            }
        }
        _ => vk,
    }
}

/// Set-1 make codes for the printable positions of a standard US PC-101.
/// Extended, keypad, ISO-only and unmapped keys have no printable alternate.
fn pc101_printable(scan: u32, extended: bool) -> Option<char> {
    if extended {
        return None;
    }
    let byte = match scan {
        0x02..=0x0d => b"1234567890-="[(scan - 0x02) as usize],
        0x10..=0x1b => b"qwertyuiop[]"[(scan - 0x10) as usize],
        0x1e..=0x29 => b"asdfghjkl;'`"[(scan - 0x1e) as usize],
        0x2b..=0x35 => b"\\zxcvbnm,./"[(scan - 0x2b) as usize],
        0x39 => b' ',
        _ => return None,
    };
    Some(char::from(byte))
}

fn keypad_key(vk: u32, scan: u32, extended: bool) -> Option<KeypadKey> {
    use KeypadKey::*;
    Some(match vk {
        0x60..=0x69 => [
            Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
        ][(vk - 0x60) as usize],
        0x6a => Multiply,
        0x6b => Add,
        0x6c => Separator,
        // HID Keypad Comma can reach Windows through a layout-specific VK.
        0xbc | 0xc2 if scan == 0x7e => Separator,
        0x6d => Subtract,
        0x6e => Decimal,
        0x6f => Divide,
        0x0d if extended => Enter,
        // 0x92 is shared with the Japanese dictionary key. 0x59 is keypad '='.
        0x92 | 0xbb if scan == 0x59 => Equal,
        // The dedicated navigation cluster uses the same scans with E0 set.
        // No scan in an injected VK event gives us no keypad evidence.
        _ if !extended => match (vk, scan) {
            (0x24, 0x47) => Home,
            (0x26, 0x48) => Up,
            (0x21, 0x49) => PageUp,
            (0x25, 0x4b) => Left,
            (0x0c, 0x4c) => Begin,
            (0x27, 0x4d) => Right,
            (0x23, 0x4f) => End,
            (0x28, 0x50) => Down,
            (0x22, 0x51) => PageDown,
            (0x2d, 0x52) => Insert,
            (0x2e, 0x53) => Delete,
            _ => return None,
        },
        _ => return None,
    })
}

fn special_key(vk: u32) -> Option<KeyCode> {
    Some(match vk {
        0x08 => KeyCode::Char('\u{8}'),
        0x09 => KeyCode::Char('\t'),
        0x0d => KeyCode::Char('\r'),
        0x1b => KeyCode::Char('\u{1b}'),
        0x10 | 0xa0 => KeyCode::LeftShift,
        0xa1 => KeyCode::RightShift,
        0x11 | 0xa2 => KeyCode::LeftControl,
        0xa3 => KeyCode::RightControl,
        0x12 | 0xa4 => KeyCode::LeftAlt,
        0xa5 => KeyCode::RightAlt,
        0x5b => KeyCode::LeftWindows,
        0x5c => KeyCode::RightWindows,
        0x14 => KeyCode::CapsLock,
        0x90 => KeyCode::NumLock,
        0x20 => KeyCode::Char(' '),
        0x21 => KeyCode::PageUp,
        0x22 => KeyCode::PageDown,
        0x23 => KeyCode::End,
        0x24 => KeyCode::Home,
        0x25 => KeyCode::LeftArrow,
        0x26 => KeyCode::UpArrow,
        0x27 => KeyCode::RightArrow,
        0x28 => KeyCode::DownArrow,
        0x2d => KeyCode::Insert,
        0x2e => KeyCode::Delete,
        0x70..=0x87 => KeyCode::Function((vk - 0x6f) as u8),
        _ => return None,
    })
}

// Test messages carry no modifier state. Set it on the calling test thread's
// queue only and restore it even when a fixture assertion fails.
#[cfg(any(test, feature = "ui-smoke"))]
struct RestoreKeys([u8; 256]);

#[cfg(any(test, feature = "ui-smoke"))]
impl Drop for RestoreKeys {
    fn drop(&mut self) {
        unsafe {
            let _ = SetKeyboardState(&self.0);
        }
    }
}

#[cfg(any(test, feature = "ui-smoke"))]
fn preserve_keyboard_state() -> RestoreKeys {
    let mut original = RestoreKeys([0; 256]);
    unsafe { GetKeyboardState(&mut original.0).unwrap() };
    original
}

#[cfg(any(test, feature = "ui-smoke"))]
fn shifted_keyboard(alt: bool) -> RestoreKeys {
    let restore = preserve_keyboard_state();
    let mut keys = [0; 256];
    if alt {
        keys[VK_MENU.0 as usize] = 0x80;
    }
    keys[VK_SHIFT.0 as usize] = 0x80;
    unsafe { SetKeyboardState(&keys).unwrap() };
    restore
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::{options::Source, session::Session};

    fn find_key(message: u32, vk: usize, scan: u32, repeat: bool) -> MSG {
        MSG {
            message,
            wParam: WPARAM(vk),
            lParam: LPARAM(((scan << 16) | (u32::from(repeat) << 30)) as isize),
            ..Default::default()
        }
    }

    #[test]
    fn navigation_app_commands_require_their_own_destination_and_no_overlay() {
        use windows::Win32::System::SystemServices::{
            APPCOMMAND_BROWSER_BACKWARD, APPCOMMAND_BROWSER_FORWARD,
        };
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |action| seen.borrow_mut().push(action));
        let mouse = |command: u32| LPARAM((((FAPPCOMMAND_MOUSE | command) << 16) as i32) as isize);
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_BACKWARD.0)));
        state.navigation = NavigationButtons::tools(true, false);
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_FORWARD.0)));
        state.navigation = NavigationButtons::tools(true, true);
        state.modal = true;
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_BACKWARD.0)));
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_FORWARD.0)));
        state.modal = false;
        state.switcher = true;
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_BACKWARD.0)));
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_FORWARD.0)));
        state.switcher = false;
        state.picker = Some(PickerStage::Palette);
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_BACKWARD.0)));
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_FORWARD.0)));
        state.picker = None;
        assert!(state.app_command(mouse(APPCOMMAND_BROWSER_BACKWARD.0)));
        assert!(state.app_command(LPARAM((APPCOMMAND_BROWSER_BACKWARD.0 << 16) as isize)));
        state.navigation = NavigationButtons::tools(false, true);
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_BACKWARD.0)));
        assert!(state.app_command(mouse(APPCOMMAND_BROWSER_FORWARD.0)));
        assert!(state.app_command(LPARAM((APPCOMMAND_BROWSER_FORWARD.0 << 16) as isize)));
        assert!(!state.app_command(mouse(0)));
        state.navigation = NavigationButtons {
            back: Some(Shortcut::SubmitHealthLog(7, LogNavigation::Back)),
            forward: None,
        };
        assert!(state.app_command(mouse(APPCOMMAND_BROWSER_BACKWARD.0)));
        assert!(!state.app_command(mouse(APPCOMMAND_BROWSER_FORWARD.0)));
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::NavigateBack,
                Shortcut::NavigateBack,
                Shortcut::NavigateForward,
                Shortcut::NavigateForward,
                Shortcut::SubmitHealthLog(7, LogNavigation::Back),
            ]
        );
    }

    #[test]
    fn modal_navigation_requires_the_active_sftp_log_identity() {
        use windows::Win32::System::SystemServices::APPCOMMAND_BROWSER_BACKWARD;
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |action| seen.borrow_mut().push(action));
        let button = LPARAM((APPCOMMAND_BROWSER_BACKWARD.0 << 16) as isize);
        let action = Shortcut::SubmitFileLog(17, 3, 9, LogNavigation::Back);
        state.navigation.back = Some(action);
        state.modal = true;
        for field in [
            None,
            Some(SearchField::HealthLog(9)),
            Some(SearchField::FileLog(18, 3, 9)),
            Some(SearchField::FileLog(17, 4, 9)),
            Some(SearchField::FileLog(17, 3, 10)),
        ] {
            state.search_field = field;
            assert!(!state.app_command(button));
        }
        state.search_field = Some(SearchField::FileLog(17, 3, 9));
        assert!(state.app_command(button));
        state.modal = false;
        assert!(!state.app_command(button));
        assert_eq!(*actions.borrow(), [action]);
    }

    #[test]
    fn copy_mode_resolves_mark_bindings_at_the_copy_cursor() {
        use w11term::copy_mode::{CopyKey, Mark};
        assert_eq!(
            copy_mode_key(Some(Action::ComposeCommand), 0x7c, KeyModifiers::NONE),
            Some(CopyKey::Compose)
        );
        assert_eq!(
            copy_mode_key(Some(Action::ToggleBookmark), 0x71, KeyModifiers::NONE),
            Some(CopyKey::ToggleBookmark)
        );
        for (action, mark, previous) in [
            (Action::PreviousBookmark, Mark::Bookmark, true),
            (Action::NextBookmark, Mark::Bookmark, false),
            (Action::PreviousCommandOutput, Mark::Output, true),
            (Action::NextCommandOutput, Mark::Output, false),
            (Action::PreviousFailedCommand, Mark::Failure, true),
            (Action::NextFailedCommand, Mark::Failure, false),
        ] {
            assert_eq!(
                copy_mode_key(Some(action), 0x71, KeyModifiers::NONE),
                Some(CopyKey::Jump { mark, previous })
            );
        }
    }

    #[test]
    fn copy_mode_honors_remapped_find_steps_without_reopening_find() {
        let _keys = unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::FindNext, Some("F2".parse().unwrap()))
            .unwrap();
        bindings
            .set(Action::FindPrevious, Some("F10".parse().unwrap()))
            .unwrap();
        let mut state = State {
            local_mode: Some(LocalMode::Copy),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |action| seen.borrow_mut().push(action))
        };
        for (vk, scan) in [(0x71, 0x3c), (0x79, 0x44)] {
            assert!(state.handle(&find_key(WM_KEYDOWN, vk, scan, false)));
            assert!(state.handle(&find_key(WM_KEYUP, vk, scan, false)));
        }
        assert!(!state.search);
        assert_eq!(
            *actions.borrow(),
            [false, true].map(|previous| {
                Shortcut::CopyKey(w11term::copy_mode::CopyKey::FindMatch { previous })
            })
        );
    }

    #[test]
    fn find_selected_text_remap_owns_the_copy_mode_key_across_the_transition() {
        let _keys = unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::Find, Some("F2".parse().unwrap()))
            .unwrap();
        let mut state = State {
            local_mode: Some(LocalMode::Copy),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |action| seen.borrow_mut().push(action))
        };
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, true)));
        state.local_mode = None;
        state.set_search(true);
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, true)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        assert_eq!(*actions.borrow(), [Shortcut::Find]);
    }

    #[test]
    fn remapped_find_keeps_navigation_repeats_and_late_characters_in_the_original_pane() {
        let _keys = unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let pane = Session::start(Source::Demo);
        let (first, mut source) = mpsc::unbounded_channel();
        let (second, mut sibling) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::FindNext, Some("F2".parse().unwrap()))
            .unwrap();
        let mut state = State {
            target: Some(Target {
                sender: first,
                frames: pane.frames.clone(),
            }),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |action| seen.borrow_mut().push(action))
        };
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
        assert!(state.search, "own typing before the Find view mounts");
        assert!(matches!(source.try_recv().unwrap(), Command::Focus(false)));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, true)));
        assert_eq!(*actions.borrow(), [Shortcut::FindNext, Shortcut::FindNext]);
        state.retarget(Some(Target {
            sender: second,
            frames: pane.frames.clone(),
        }));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, true)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        assert_eq!(actions.borrow().len(), 2, "repeat navigated the new pane");

        assert!(!state.handle(&find_key(WM_KEYDOWN, 0x51, 0x10, false)));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x1b, 1, false)));
        state.set_search(false);
        assert!(!state.handle(&find_key(WM_KEYDOWN, 0x51, 0x10, true)));
        assert!(!state.handle(&find_key(WM_KEYUP, 0x51, 0x10, false)));
        assert!(!state.handle(&find_key(WM_CHAR, 'q' as usize, 0x10, false)));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x1b, 1, true)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x1b, 1, false)));
        assert!(state.handle(&find_key(WM_CHAR, 0x1b, 1, false)));
        assert_eq!(
            *actions.borrow(),
            [Shortcut::FindNext, Shortcut::FindNext, Shortcut::FindClose]
        );
        assert!(
            std::iter::from_fn(|| sibling.try_recv().ok()).all(|m| matches!(m, Command::Focus(_)))
        );
        // U+0071 equals VK_F2. Scanless Unicode input must survive the remap
        // even without a corresponding keydown, including UTF-16 pairs.
        for c in ['q' as usize, 0xd83d, 0xde80] {
            assert!(state.handle(&find_key(WM_CHAR, c, 0, false)));
        }
        assert!(matches!(sibling.try_recv(), Ok(Command::Text(s)) if s == "q"));
        assert!(matches!(sibling.try_recv(), Ok(Command::Text(s)) if s == "🚀"));
        // A fresh F3 now belongs to the shell; clearing the old default works.
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x72, 0x3d, false)));
        assert!(matches!(
            sibling.try_recv().unwrap(),
            Command::Key { down: true, .. }
        ));
    }

    #[test]
    fn remapped_find_does_not_steal_native_drawer_or_discovery_input() {
        let _keys = unmodified_keyboard();
        let pane = Session::start(Source::Demo);
        let (tx, mut input) = mpsc::unbounded_channel();
        let mut state = State {
            target: Some(Target {
                sender: tx,
                frames: pane.frames.clone(),
            }),
            search: true,
            drawer_focused: true,
            ..State::new(|s| panic!("unexpected shortcut {s:?}"))
        };
        let f3 = |msg| find_key(msg, 0x72, 0x3d, false);
        assert!(!state.handle(&f3(WM_KEYDOWN)));
        assert!(!state.handle(&f3(WM_KEYUP)));
        state.drawer_focused = false;
        state.search_field = Some(SearchField::Sessions(1, 1, 1));
        assert!(!state.handle(&f3(WM_KEYDOWN)));
        assert!(!state.handle(&f3(WM_KEYUP)));
        assert!(input.try_recv().is_err());
    }

    // A synthetic MSG does not establish modifier state for GetKeyState.
    // Start unmodified even when a key was held as the test thread started.
    #[must_use]
    pub(super) fn unmodified_keyboard() -> impl Drop {
        let restore = preserve_keyboard_state();
        unsafe { SetKeyboardState(&[0; 256]).unwrap() };
        restore
    }

    #[test]
    fn unmodified_keyboard_isolates_and_restores_the_test_thread() {
        let _original = preserve_keyboard_state();
        let mut keys = [0; 256];
        keys[VK_SHIFT.0 as usize] = 0x80;
        keys[VK_CONTROL.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert_eq!(modifiers(), KeyModifiers::CTRL | KeyModifiers::SHIFT);
        {
            let _keys = unmodified_keyboard();
            assert!(modifiers().is_empty());
        }
        assert_eq!(modifiers(), KeyModifiers::CTRL | KeyModifiers::SHIFT);
    }

    #[test]
    fn shift_escape_returns_once_and_swallows_the_release_after_find_closes() {
        let _scope = WindowScope::default().enter();
        let _keys = shifted_keyboard(false);
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            search: true,
            find_field_focused: true,
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let esc = |msg, repeat| find_key(msg, 0x1b, 1, repeat);
        assert!(state.handle(&esc(WM_KEYDOWN, false)));
        state.set_search(false);
        assert!(state.handle(&esc(WM_KEYDOWN, true)));
        assert!(state.handle(&esc(WM_KEYUP, false)));
        assert!(state.handle(&esc(WM_CHAR, false)));
        assert_eq!(*actions.borrow(), [Shortcut::FindReturn]);
        assert!(
            std::iter::from_fn(|| input.try_recv().ok()).all(|m| matches!(m, Command::Focus(_)))
        );
    }

    #[test]
    fn ctrl_enter_lists_find_matches_once_and_does_not_submit_to_the_shell() {
        let _scope = WindowScope::default().enter();
        let _keys = preserve_keyboard_state();
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            search: true,
            find_field_focused: true,
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let mut keys = [0; 256];
        keys[VK_CONTROL.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        let enter = |msg, repeat| find_key(msg, 0x0d, 0x1c, repeat);
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        state.picker = Some(PickerStage::TextSearch);
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert_eq!(*actions.borrow(), [Shortcut::FindList { preview: false }]);
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn f4_previews_find_once_and_yields_to_a_remapped_find_shortcut() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            search: true,
            find_field_focused: true,
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let f4 = |msg, repeat| find_key(msg, 0x73, 0x3e, repeat);
        assert!(state.handle(&f4(WM_KEYDOWN, false)));
        state.picker = Some(PickerStage::TextSearch);
        assert!(state.handle(&f4(WM_KEYDOWN, true)));
        assert!(state.handle(&f4(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::FindList { preview: true }]);

        state.picker = None;
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::FindNext, Some("F4".parse().unwrap()))
            .unwrap();
        state.keymap = bindings.keymap().unwrap();
        assert!(state.handle(&f4(WM_KEYDOWN, false)));
        assert!(state.handle(&f4(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::FindNext]);
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn find_inspect_is_local_once_and_yields_to_an_explicit_find_binding() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            search: true,
            find_field_focused: true,
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let f8 = |msg, repeat| find_key(msg, 0x77, 0x42, repeat);
        assert!(state.handle(&f8(WM_KEYDOWN, false)));
        assert!(state.handle(&f8(WM_KEYDOWN, true)));
        assert!(state.handle(&f8(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::FindInspect(None)]);
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::FindNext, Some("F8".parse().unwrap()))
            .unwrap();
        bindings
            .set(Action::InspectCommand, Some("F13".parse().unwrap()))
            .unwrap();
        state.keymap = bindings.keymap().unwrap();
        assert!(state.handle(&f8(WM_KEYDOWN, false)));
        assert!(state.handle(&f8(WM_KEYUP, false)));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x7c, 0x64, false)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x7c, 0x64, false)));
        assert_eq!(
            actions.take(),
            [Shortcut::FindNext, Shortcut::FindInspect(None)]
        );
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn find_copy_is_local_once_per_press_and_leaves_ctrl_c_to_the_native_field() {
        let _scope = WindowScope::default().enter();
        let _keys = preserve_keyboard_state();
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            search: true,
            find_field_focused: true,
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let c = |msg, repeated| find_key(msg, 0x43, 0x2e, repeated);
        let mut keys = [0; 256];
        keys[VK_CONTROL.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(!state.handle(&c(WM_KEYDOWN, false)));
        assert!(!state.handle(&c(WM_KEYUP, false)));
        keys[VK_SHIFT.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        assert_eq!(*actions.borrow(), [Shortcut::FindCopy]);
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn find_select_uses_the_copy_binding_once_and_leaves_other_editors_alone() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::CopyMode, Some("F9".parse().unwrap()))
            .unwrap();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            keymap: bindings.keymap().unwrap(),
            search: true,
            find_field_focused: true,
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        assert_eq!(
            state
                .keymap
                .resolve_in_find(0x78, KeyModifiers::NONE, false),
            None
        );
        for repeated in [false, true] {
            assert!(state.handle(&find_key(WM_KEYDOWN, 0x78, 0x43, repeated)));
        }
        state.local_mode = Some(LocalMode::Copy);
        state.set_search(false);
        assert!(matches!(input.try_recv(), Ok(Command::Focus(false))));
        assert!(state.handle(&find_key(WM_KEYUP, 0x78, 0x43, false)));
        assert_eq!(*actions.borrow(), [Shortcut::FindSelect]);
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn single_line_scroll_repeats_in_the_focused_pane_and_stops_at_edges() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::ScrollUpLine, Some("F9".parse().unwrap()))
            .unwrap();
        bindings
            .set(Action::ScrollDownLine, Some("F10".parse().unwrap()))
            .unwrap();
        let pane = Session::start(Source::Demo);
        let mut frame = (*pane.frames.load()).clone();
        frame.first_stable_row = 10;
        frame.oldest_stable_row = 0;
        frame.scroll_offset = 0;
        assert!(MarkAction::Line(false).command(&frame).is_none());
        assert!(matches!(
            MarkAction::Line(true).command(&frame),
            Some(Command::Scroll(1))
        ));
        frame.first_stable_row = 0;
        frame.scroll_offset = 10;
        assert!(MarkAction::Line(true).command(&frame).is_none());
        frame.first_stable_row = 5;
        frame.scroll_offset = 5;
        let frames = FrameStore::new(frame.clone());
        let (sender, mut input) = mpsc::unbounded_channel();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: frames.clone(),
            }),
            keymap: bindings.keymap().unwrap(),
            ..State::new(|_| panic!("Scrolling should stay local to the pane"))
        };
        for (key, scan, delta) in [(0x78, 0x43, 1), (0x79, 0x44, -1)] {
            for repeat in [false, true] {
                assert!(state.handle(&find_key(WM_KEYDOWN, key, scan, repeat)));
                assert!(matches!(input.try_recv(), Ok(Command::Scroll(n)) if n == delta));
            }
            assert!(state.handle(&find_key(WM_KEYUP, key, scan, false)));
        }
        frame.alternate = true;
        frames.publish(frame);
        for (key, scan) in [(0x78, 0x43), (0x79, 0x44)] {
            assert!(state.handle(&find_key(WM_KEYDOWN, key, scan, false)));
            assert!(state.handle(&find_key(WM_KEYUP, key, scan, false)));
        }
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn insert_command_in_view_binds_the_visible_capture_once_without_sending_the_key() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let bindings: Shortcuts =
            serde_json::from_str(r#"{"insert_command_in_view":"F2"}"#).unwrap();
        assert_eq!(InView::InsertCommand.action(), Action::InsertCommandInView);
        let (writer, _) = mpsc::unbounded_channel();
        let mut terminal = w11term::terminal::create(
            wezterm_term::TerminalSize {
                cols: 32,
                rows: 5,
                ..Default::default()
            },
            writer,
        );
        let blank = w11term::terminal::Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let frames = FrameStore::new(blank);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: frames.clone(),
            }),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |shortcut| seen.borrow_mut().push(shortcut))
        };
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        assert!(actions.borrow().is_empty());

        terminal.advance_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07id -u\r\n\x1b]133;C\x070\r\n\x1b]133;D;0\x07",
        );
        let mut frame =
            w11term::terminal::Snapshot::capture(&terminal, None, 2, 0, String::new(), 0);
        frame.connection_generation = 7;
        let link = frame.command_in_view().unwrap();
        frames.publish(frame);
        for repeated in [false, true] {
            assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, repeated)));
        }
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        assert_eq!(
            *actions.borrow(),
            [Shortcut::CommandInView(InView::InsertCommand, Some(link))]
        );
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn bookmark_keydown_uses_its_pane_once_and_never_reaches_the_ssh_channel() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::ToggleBookmark, Some("F2".parse().unwrap()))
            .unwrap();
        let (writer, _) = mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(
            wezterm_term::TerminalSize {
                cols: 32,
                rows: 5,
                ..Default::default()
            },
            writer,
        );
        let frame = w11term::terminal::Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: FrameStore::new(frame),
            }),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |shortcut| seen.borrow_mut().push(shortcut))
        };
        for repeated in [false, true] {
            assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, repeated)));
        }
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        assert!(matches!(
            input.try_recv(),
            Ok(Command::ToggleScrollbackBookmark(_))
        ));
        assert!(actions.borrow().is_empty());
        state.search = true;
        for repeated in [false, true] {
            assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, repeated)));
        }
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        assert_eq!(*actions.borrow(), [Shortcut::FindMark]);
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn analysis_find_routes_only_bound_keys_and_the_focused_edit() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let closed = AnalysisTarget {
            tab: 9,
            sequence: 12,
            finder: None,
        };
        let open = AnalysisTarget {
            sequence: 13,
            finder: Some(AnalysisFinder::Conversation),
            ..closed
        };
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut bindings = Shortcuts::default();
        for (action, chord) in [(Action::Find, "F1"), (Action::FindPrevious, "F2")] {
            bindings.set(action, Some(chord.parse().unwrap())).unwrap();
        }
        let mut state = State {
            analysis: Some(closed),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        assert!(!state.watch_find());
        assert!(!state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x70, 0x3b, false)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x70, 0x3b, false)));
        state.analysis = Some(open);
        assert!(state.watch_find() && !state.search);
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        let enter = find_key(WM_KEYDOWN, 0x0d, 0x1c, false);
        let slot = KeySlot::Virtual(0x0d);
        assert!(!state.submit_focused_field(&enter, slot, 0x0d, KeyModifiers::SHIFT));
        state.find_field_focused = true;
        assert!(!state.submit_focused_field(&enter, slot, 0x0d, KeyModifiers::CTRL));
        assert!(state.submit_focused_field(&enter, slot, 0x0d, KeyModifiers::SHIFT));
        assert!(state.handle(&find_key(WM_KEYUP, 0x0d, 0x1c, false)));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x1b, 1, false)));
        state.analysis = None;
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x1b, 1, true)));
        assert!(state.handle(&find_key(WM_CHAR, 0x1b, 1, false)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x1b, 1, false)));
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::AnalysisSearch(closed, AnalysisKey::Find),
                Shortcut::AnalysisSearch(open, AnalysisKey::Previous),
                Shortcut::AnalysisSearch(open, AnalysisKey::Previous),
                Shortcut::AnalysisSearch(open, AnalysisKey::Close),
            ]
        );
    }

    #[test]
    fn preview_navigation_uses_find_bindings_only_on_the_active_history_page() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::FindNext, Some("F2".parse().unwrap()))
            .unwrap();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            history_page: Some(73),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        assert!(!state.handle(&find_key(WM_KEYDOWN, 0x72, 0x3d, false)));
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        state.history_page = None;
        assert!(!state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
        assert_eq!(
            *actions.borrow(),
            [Shortcut::HistoryStep {
                page: 73,
                previous: false
            }]
        );
        assert!(!state.search);
    }

    #[test]
    fn test_connection_shortcut_binds_to_the_active_form_and_ignores_repeat() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::TestConnection, Some("F2".parse().unwrap()))
            .unwrap();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            profile_editor: Some(73),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        for repeated in [false, true] {
            assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, repeated)));
        }
        state.profile_editor = None;
        assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
        assert!(!state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
        assert_eq!(*actions.borrow(), [Shortcut::TestConnection(Some(73))]);
        assert!(state.picker.is_none());
    }

    #[test]
    fn profile_and_search_shortcuts_open_once_and_only_finders_capture_enter() {
        let _scope = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        let pane = Session::start(Source::Demo);
        for action in [
            Action::QuickConnect,
            Action::NewProfile,
            Action::FindUnsavedDrafts,
            Action::FindAlert,
            Action::FindPaneActivity,
            Action::FindTabActivity,
            Action::FindWaitingPanes,
            Action::FindUnreadPanes,
            Action::ManageLineAlerts,
            Action::FindRecentPanes,
            Action::FindSshConnections,
            Action::FindOfflineSsh,
            Action::FindSshPrompts,
            Action::FindRecentAddress,
            Action::FindMatchingProfiles,
            Action::FindProfile,
            Action::OpenProfileInNewWindow,
            Action::FindProfileSplitRight,
            Action::FindProfileSplitBelow,
        ] {
            let mut bindings = Shortcuts::default();
            bindings.set(action, Some("F2".parse().unwrap())).unwrap();
            let (sender, mut input) = mpsc::unbounded_channel();
            let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
            let seen = actions.clone();
            let mut state = State {
                target: Some(Target {
                    sender,
                    frames: pane.frames.clone(),
                }),
                keymap: bindings.keymap().unwrap(),
                ..State::new(move |s| seen.borrow_mut().push(s))
            };
            assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
            assert!(state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, true)));
            assert!(state.handle(&find_key(WM_KEYUP, 0x71, 0x3c, false)));
            if matches!(action, Action::QuickConnect | Action::NewProfile) {
                assert!(state.picker.is_none());
                assert_eq!(*actions.borrow(), [Shortcut::from(action)]);
                assert!(input.try_recv().is_err());
                continue;
            }
            let stage = match action {
                Action::FindUnsavedDrafts => PickerStage::SearchSyntax,
                Action::FindAlert => PickerStage::Alerts,
                Action::FindTabActivity => PickerStage::WindowsOrTabs,
                Action::FindPaneActivity
                | Action::FindWaitingPanes
                | Action::FindUnreadPanes
                | Action::ManageLineAlerts
                | Action::FindRecentPanes
                | Action::FindSshConnections
                | Action::FindOfflineSsh
                | Action::FindSshPrompts => PickerStage::PaneSearch,
                _ => PickerStage::Profiles,
            };
            assert!(state.picker == Some(stage));
            assert!(state.handle(&find_key(WM_KEYDOWN, 0x0d, 0x1c, false)));
            assert!(state.handle(&find_key(WM_KEYUP, 0x0d, 0x1c, false)));
            assert_eq!(
                *actions.borrow(),
                [Shortcut::from(action), Shortcut::PickerAccept]
            );
            assert!(input.try_recv().is_err());
        }
    }

    #[test]
    fn removing_one_history_entry_leaves_plain_delete_and_other_searches_alone() {
        let _keys = preserve_keyboard_state();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            picker: Some(PickerStage::ClosedHistory),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let delete = |msg, repeat| find_key(msg, 0x2e, 0x53, repeat);
        let mut keys = [0; 256];
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(!state.handle(&delete(WM_KEYDOWN, false)));
        assert!(!state.handle(&delete(WM_KEYUP, false)));
        keys[VK_CONTROL.0 as usize] = 0x80;
        keys[VK_SHIFT.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(state.handle(&delete(WM_KEYDOWN, false)));
        assert!(state.handle(&delete(WM_KEYDOWN, true)));
        assert!(state.handle(&delete(WM_KEYUP, false)));
        state.picker = Some(PickerStage::Profiles);
        assert!(!state.handle(&delete(WM_KEYDOWN, false)));
        assert_eq!(*actions.borrow(), [Shortcut::PickerForgetClosedItem]);
    }

    #[test]
    fn closed_history_modified_enter_suppresses_held_enter() {
        assert_picker_ctrl_enter(PickerStage::ClosedHistory, Shortcut::PickerReopenSeparately);
        assert_picker_modified_enter(
            PickerStage::ClosedHistory,
            VK_SHIFT.0,
            Shortcut::PickerReopenInFolders,
        );
    }

    #[test]
    fn profile_details_and_recent_address_lookup_only_fire_once_per_press() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |s| seen.borrow_mut().push(s));
        state.picker = Some(PickerStage::Profiles);
        let f2 = |msg, repeat| find_key(msg, 0x71, 0x3c, repeat);
        assert!(state.handle(&f2(WM_KEYDOWN, false)));
        assert!(state.handle(&f2(WM_KEYDOWN, true)));
        assert!(state.handle(&f2(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::PickerProfileDetails]);
        let f5 = |msg, repeat| find_key(msg, 0x74, 0x3f, repeat);
        assert!(state.handle(&f5(WM_KEYDOWN, false)));
        // The first press can already have replaced the picker with an editor.
        state.picker = None;
        assert!(state.handle(&f5(WM_KEYDOWN, true)));
        assert!(state.handle(&f5(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::PickerTestProfile]);
        state.picker = Some(PickerStage::Profiles);
        let f6 = |msg, repeat| find_key(msg, 0x75, 0x40, repeat);
        assert!(state.handle(&f6(WM_KEYDOWN, false)));
        assert!(state.handle(&f6(WM_KEYDOWN, true)));
        assert!(state.handle(&f6(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::PickerProfilePin]);
        let f7 = |msg, repeat| find_key(msg, 0x76, 0x41, repeat);
        assert!(state.handle(&f7(WM_KEYDOWN, false)));
        assert!(state.handle(&f7(WM_KEYDOWN, true)));
        assert!(state.handle(&f7(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::PickerCycleProfileDestination]);
        let f3 = |msg, repeat| find_key(msg, 0x72, 0x3d, repeat);
        assert!(state.handle(&f3(WM_KEYDOWN, false)));
        assert!(state.handle(&f3(WM_KEYDOWN, true)));
        assert!(state.handle(&f3(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::PickerMatchingProfiles]);
    }

    #[test]
    fn palette_pin_movement_only_consumes_fresh_ctrl_arrows_in_the_command_palette() {
        let _keys = preserve_keyboard_state();
        for (vk, scan, up) in [(0x26, 0x48, true), (0x28, 0x50, false)] {
            let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
            let seen = actions.clone();
            let mut state = State::new(move |s| seen.borrow_mut().push(s));
            let arrow = |msg, repeat| find_key(msg, vk, scan, repeat);
            let mut keys = [0; 256];
            keys[VK_CONTROL.0 as usize] = 0x80;
            unsafe { SetKeyboardState(&keys).unwrap() };
            state.picker = Some(PickerStage::Palette);
            assert!(state.handle(&arrow(WM_KEYDOWN, false)));
            assert!(state.handle(&arrow(WM_KEYDOWN, true)));
            state.picker = None;
            assert!(state.handle(&arrow(WM_KEYUP, false)));
            assert_eq!(actions.take(), [Shortcut::PaletteMovePin { up }]);
            state.picker = Some(PickerStage::Profiles);
            assert!(state.handle(&arrow(WM_KEYDOWN, false)));
            assert!(state.handle(&arrow(WM_KEYUP, false)));
            assert_eq!(
                actions.take(),
                [Shortcut::PickerMove(if up { -1 } else { 1 })]
            );
        }
    }

    #[test]
    fn editing_a_palette_shortcut_keeps_a_held_f4_local_after_the_picker_closes() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |s| seen.borrow_mut().push(s));
        let f4 = |msg, repeat| find_key(msg, 0x73, 0x3e, repeat);
        state.picker = Some(PickerStage::Palette);
        assert!(state.handle(&f4(WM_KEYDOWN, false)));
        state.picker = None;
        assert!(state.handle(&f4(WM_KEYDOWN, true)));
        assert!(state.handle(&f4(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::PaletteEditBinding]);
        state.picker = Some(PickerStage::SavedCommands);
        assert!(!state.handle(&f4(WM_KEYDOWN, false)));
        assert!(!state.handle(&f4(WM_KEYUP, false)));
    }

    #[test]
    fn browsing_windows_tabs_profiles_and_sftp_paths_keeps_f4_repeats_and_release_local() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |s| seen.borrow_mut().push(s));
        let f4 = |msg, repeat| find_key(msg, 0x73, 0x3e, repeat);
        for (stage, next_stage) in [
            (PickerStage::WindowsOrTabs, PickerStage::WindowsOrTabs),
            (PickerStage::WindowsOrTabs, PickerStage::PaneSearch),
            (PickerStage::Profiles, PickerStage::PaneSearch),
            (PickerStage::RecentSftpFiles, PickerStage::RecentSftpFiles),
            (PickerStage::RecentSftpLogs, PickerStage::RecentSftpLogs),
        ] {
            state.picker = Some(stage);
            assert!(state.handle(&f4(WM_KEYDOWN, false)));
            state.picker = Some(next_stage);
            assert!(state.handle(&f4(WM_KEYDOWN, true)));
            assert!(state.handle(&f4(WM_KEYUP, false)));
            assert_eq!(actions.take(), [Shortcut::PickerBrowse]);
        }
    }

    #[test]
    fn copy_sftp_path_keeps_plain_copy_in_search_and_swallows_repeats() {
        let _keys = preserve_keyboard_state();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |s| seen.borrow_mut().push(s));
        let c = |msg, repeat| find_key(msg, 0x43, 0x2e, repeat);
        for stage in [
            PickerStage::SftpFolders,
            PickerStage::RecentSftpFiles,
            PickerStage::RecentSftpLogs,
        ] {
            state.picker = Some(stage);
            let mut keys = [0; 256];
            keys[VK_CONTROL.0 as usize] = 0x80;
            unsafe { SetKeyboardState(&keys).unwrap() };
            assert!(!state.handle(&c(WM_KEYDOWN, false)));
            assert!(!state.handle(&c(WM_KEYUP, false)));
            keys[VK_SHIFT.0 as usize] = 0x80;
            unsafe { SetKeyboardState(&keys).unwrap() };
            assert!(state.handle(&c(WM_KEYDOWN, false)));
            assert!(state.handle(&c(WM_KEYDOWN, true)));
            assert!(state.handle(&c(WM_KEYUP, false)));
            assert_eq!(actions.take(), [Shortcut::PickerCopySftpPath]);
        }
    }

    #[test]
    fn picker_copy_is_local_and_leaves_ctrl_c_to_the_search_field() {
        let _keys = preserve_keyboard_state();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            picker: Some(PickerStage::Profiles),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let c = |msg, repeat| find_key(msg, 0x43, 0x2e, repeat);
        let mut keys = [0; 256];
        keys[VK_CONTROL.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(!state.handle(&c(WM_KEYDOWN, false)));
        assert!(!state.handle(&c(WM_KEYUP, false)));
        keys[VK_SHIFT.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::WindowsOrTabs);
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::PaneSearch);
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::TextSearch);
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::Alerts);
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::CommandHistory);
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::RunningCommands);
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::Bookmarks);
        assert!(state.handle(&c(WM_KEYDOWN, false)));
        assert!(state.handle(&c(WM_KEYDOWN, true)));
        assert!(state.handle(&c(WM_KEYUP, false)));
        keys[VK_SHIFT.0 as usize] = 0;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(!state.handle(&c(WM_KEYDOWN, false)));
        assert!(!state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::RunningCommands);
        assert!(!state.handle(&c(WM_KEYDOWN, false)));
        assert!(!state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::CommandHistory);
        assert!(!state.handle(&c(WM_KEYDOWN, false)));
        assert!(!state.handle(&c(WM_KEYUP, false)));
        state.picker = Some(PickerStage::Alerts);
        assert!(!state.handle(&c(WM_KEYDOWN, false)));
        assert!(!state.handle(&c(WM_KEYUP, false)));
        keys[VK_SHIFT.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        state.picker = Some(PickerStage::Palette);
        assert!(!state.handle(&c(WM_KEYDOWN, false)));
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::PickerCopyProfileAddress,
                Shortcut::PickerCopyTabAddress,
                Shortcut::PickerCopyPaneAddress,
                Shortcut::PickerCopyMatch,
                Shortcut::PickerCopyAlert,
                Shortcut::PickerCopyCommand,
                Shortcut::PickerCopyCommand,
                Shortcut::PickerCopyBookmark,
            ]
        );
    }

    #[test]
    fn holding_alert_shortcuts_only_toggles_once() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            picker: Some(PickerStage::Alerts),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let f6 = |msg, repeat| find_key(msg, 0x75, 0x40, repeat);
        assert!(state.handle(&f6(WM_KEYDOWN, false)));
        assert!(state.handle(&f6(WM_KEYDOWN, true)));
        assert!(state.handle(&f6(WM_KEYUP, false)));
        let f9 = |msg, repeat| find_key(msg, 0x78, 0x43, repeat);
        assert!(state.handle(&f9(WM_KEYDOWN, false)));
        assert!(state.handle(&f9(WM_KEYDOWN, true)));
        assert!(state.handle(&f9(WM_KEYUP, false)));
        state.picker = Some(PickerStage::SearchSyntax);
        assert!(!state.handle(&f6(WM_KEYDOWN, false)));
        assert!(!state.handle(&f9(WM_KEYDOWN, false)));
        assert_eq!(
            actions.take(),
            [Shortcut::PickerToggleAlertRead, Shortcut::PickerAlertOutput]
        );
    }

    #[test]
    fn f5_and_f10_toggle_history_scopes_once_and_keep_text_search_refresh() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            picker: Some(PickerStage::CommandHistory),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let f5 = |msg, repeat| find_key(msg, 0x74, 0x3f, repeat);
        assert!(state.handle(&f5(WM_KEYDOWN, false)));
        assert!(state.handle(&f5(WM_KEYDOWN, true)));
        assert!(state.handle(&f5(WM_KEYUP, false)));
        let f10 = |msg, repeat| find_key(msg, 0x79, 0x44, repeat);
        assert!(state.handle(&f10(WM_SYSKEYDOWN, false)));
        assert!(state.handle(&f10(WM_SYSKEYDOWN, true)));
        assert!(state.handle(&f10(WM_SYSKEYUP, false)));
        state.picker = Some(PickerStage::TextSearch);
        assert!(state.handle(&f5(WM_KEYDOWN, false)));
        assert!(state.handle(&f5(WM_KEYUP, false)));
        assert_eq!(
            actions.take(),
            [
                Shortcut::PickerHistoryOption(HistoryPickerOption::AllWindows),
                Shortcut::PickerHistoryOption(HistoryPickerOption::Folder),
                Shortcut::PickerTextRefresh,
            ]
        );
    }

    #[test]
    fn command_draft_keeps_enter_f3_and_escape_local_after_dismissal() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |s| seen.borrow_mut().push(s));
        for (vk, scan, expected) in [
            (0x0d, 0x1c, Shortcut::InsertDraft(0)),
            (0x72, 0x3d, Shortcut::ReviewDraft(0)),
            (0x1b, 0x01, Shortcut::HideDraft(0)),
        ] {
            state.picker = Some(PickerStage::ComposeCommand);
            state.draft_field_focused = true;
            assert!(!state.handle(&find_key(WM_KEYDOWN, 0x41, 0x1e, false)));
            assert!(!state.handle(&find_key(WM_KEYUP, 0x41, 0x1e, false)));
            let key = |msg, repeat| find_key(msg, vk, scan, repeat);
            assert!(state.handle(&key(WM_KEYDOWN, false)));
            state.picker = None;
            assert!(state.handle(&key(WM_KEYDOWN, true)));
            if vk != 0x72 {
                // Enter and Escape can post a translated character. F3 only posts keys.
                assert!(state.handle(&key(WM_CHAR, false)));
            }
            assert!(state.handle(&key(WM_KEYUP, false)));
            assert_eq!(actions.take(), [expected]);
        }
    }

    #[test]
    fn mouse_focus_waits_for_complete_keyboard_input() {
        let mut state = State::new(|_| {});
        assert!(state.can_leave_by_mouse());
        state.surrogate = Some(0xd800);
        assert!(!state.can_leave_by_mouse());
        state.surrogate = None;
        state.pressed.insert(
            KeySlot::Virtual(0x58),
            HeldKey {
                vk: 0x58,
                key: KeyCode::Char('x'),
                mirrored: false,
                details: None,
            },
        );
        assert!(!state.can_leave_by_mouse());
        state.pressed.clear();
        assert!(state.can_leave_by_mouse());
    }

    #[test]
    fn draft_review_shortcut_is_inactive_on_buttons_and_in_the_name_field() {
        let _keys = unmodified_keyboard();
        let mut state = State::new(|s| panic!("Unexpected shortcut {s:?}"));
        for saving in [false, true] {
            state.set_draft_saving(saving);
            state.draft_field_focused = saving;
            for message in [WM_KEYDOWN, WM_KEYUP] {
                assert!(!state.handle(&find_key(message, 0x72, 0x3d, false)));
            }
        }
    }

    #[test]
    fn enter_on_a_draft_button_stays_native_even_if_the_editor_regains_focus() {
        let _keys = unmodified_keyboard();
        let mut state = State::new(|s| panic!("Button Enter triggered {s:?}"));
        for saving in [false, true] {
            state.set_draft_saving(saving);
            let key = |msg, repeat| find_key(msg, 0x0d, 0x1c, repeat);
            assert!(!state.handle(&key(WM_KEYDOWN, false)));
            state.set_draft_saving(!saving);
            state.draft_field_focused = true;
            assert!(!state.handle(&key(WM_KEYDOWN, true)));
            assert!(!state.handle(&key(WM_CHAR, false)));
            assert!(!state.handle(&key(WM_KEYUP, false)));
        }
    }

    #[test]
    fn saving_a_command_never_turns_enter_into_a_save_or_insert() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |s| seen.borrow_mut().push(s));
        for (vk, scan) in [(0x0d, 0x1c), (0x1b, 0x01)] {
            state.set_draft_saving(true);
            state.draft_field_focused = true;
            assert!(!state.handle(&find_key(WM_KEYDOWN, 0x41, 0x1e, false)));
            assert!(!state.handle(&find_key(WM_KEYUP, 0x41, 0x1e, false)));
            let key = |msg, repeat| find_key(msg, vk, scan, repeat);
            assert!(state.handle(&key(WM_KEYDOWN, false)));
            state.set_draft_saving(false);
            assert!(state.handle(&key(WM_KEYDOWN, true)));
            assert!(state.handle(&key(WM_CHAR, false)));
            assert!(state.handle(&key(WM_KEYUP, false)));
        }
        assert_eq!(actions.take(), [Shortcut::HideDraft(3)]);
        state.draft_field_focused = true;
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x0d, 0x1c, false)));
        assert_eq!(actions.take(), [Shortcut::InsertDraft(4)]);
    }

    #[test]
    fn editing_a_history_command_keeps_f2_escape_and_enter_local_across_stage_changes() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            picker: Some(PickerStage::CommandHistory),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let editor = Some(PickerStage::EditHistoryCommand);
        let search = Some(PickerStage::CommandHistory);
        for (vk, scan, next, expected) in [
            (0x71, 0x3c, editor, Shortcut::PickerEditCommand),
            (0x1b, 0x01, search, Shortcut::PickerCancelCommandEdit),
            (0x71, 0x3c, editor, Shortcut::PickerEditCommand),
            (0x0d, 0x1c, None, Shortcut::PickerConfirmCommandEdit),
        ] {
            let key = |msg, repeat| find_key(msg, vk, scan, repeat);
            assert!(state.handle(&key(WM_KEYDOWN, false)));
            state.picker = next;
            assert!(state.handle(&key(WM_KEYDOWN, true)));
            if vk == 0x71 {
                // Scanless Unicode 'q' has the same numeric value as VK_F2.
                assert!(!state.handle(&find_key(WM_CHAR, 0x71, 0, false)));
            } else {
                assert!(state.handle(&key(WM_CHAR, false)));
            }
            assert!(state.handle(&key(WM_KEYUP, false)));
            assert_eq!(actions.take(), [expected]);
        }
    }

    #[test]
    fn history_command_editor_leaves_editing_and_modified_enter_to_the_native_field() {
        let _keys = unmodified_keyboard();
        let mut state = State::new(|s| panic!("unexpected editor shortcut {s:?}"));
        state.picker = Some(PickerStage::EditHistoryCommand);
        for vk in [0x08, 0x09, 0x26, 0x28, 0x41, 0x70, 0x71, 0x74, 0xe5] {
            assert!(!state.handle(&find_key(WM_KEYDOWN, vk, 0, false)));
            assert!(!state.handle(&find_key(WM_KEYUP, vk, 0, false)));
        }
        for modifier in [VK_SHIFT, VK_CONTROL, VK_MENU] {
            let mut keys = [0; 256];
            keys[modifier.0 as usize] = 0x80;
            unsafe { SetKeyboardState(&keys).unwrap() };
            state.picker = Some(PickerStage::CommandHistory);
            assert!(!state.handle(&find_key(WM_KEYDOWN, 0x71, 0x3c, false)));
            state.picker = Some(PickerStage::EditHistoryCommand);
            assert!(!state.handle(&find_key(WM_KEYDOWN, 0x0d, 0x1c, false)));
        }
    }

    #[test]
    fn history_folder_shortcuts_open_once_and_stay_local_after_the_picker_closes() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |s| seen.borrow_mut().push(s));
        let f4 = |msg, repeat| find_key(msg, 0x73, 0x3e, repeat);
        let mut keys = [0; 256];
        keys[VK_SHIFT.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        state.picker = Some(PickerStage::EditHistoryCommand);
        assert!(!state.handle(&f4(WM_KEYDOWN, false)));
        assert!(!state.handle(&f4(WM_KEYUP, false)));
        state.picker = Some(PickerStage::CommandHistory);
        assert!(state.handle(&f4(WM_KEYDOWN, false)));
        state.picker = None;
        assert!(state.handle(&f4(WM_KEYDOWN, true)));
        assert!(state.handle(&f4(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::PickerHistoryShell]);
        keys[VK_SHIFT.0 as usize] = 0;
        unsafe { SetKeyboardState(&keys).unwrap() };
        state.picker = Some(PickerStage::CommandHistory);
        assert!(state.handle(&f4(WM_KEYDOWN, false)));
        state.picker = None;
        assert!(state.handle(&f4(WM_KEYDOWN, true)));
        assert!(state.handle(&f4(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::PickerHistoryFolder]);
    }

    #[test]
    fn shift_enter_recalls_one_command_and_leaves_enter_for_history_preview() {
        assert_picker_modified_enter(
            PickerStage::CommandHistory,
            VK_SHIFT.0,
            Shortcut::PickerInsertCommand,
        );
    }

    #[test]
    fn pane_and_command_search_compare_once_with_ctrl_enter() {
        assert_picker_ctrl_enter(PickerStage::PaneSearch, Shortcut::PickerComparePane);
        assert_picker_ctrl_enter(PickerStage::CommandHistory, Shortcut::PickerCompareCommand);
        assert_picker_ctrl_enter(PickerStage::PaneDestination, Shortcut::PickerAccept);
    }

    #[test]
    fn tab_search_ctrl_enter_focuses_the_match_once_without_changing_enter() {
        assert_picker_ctrl_enter(PickerStage::WindowsOrTabs, Shortcut::PickerAcceptMatch);
    }

    #[test]
    fn saved_command_actions_stay_in_the_palette_and_do_not_repeat_into_a_form() {
        let _keys = unmodified_keyboard();
        for (vk, scan, expected) in [
            (0x71, 0x3c, Shortcut::PickerFillSavedCommand),
            (0x72, 0x3d, Shortcut::PickerReviewSavedCommand),
        ] {
            for stage in [PickerStage::Palette, PickerStage::SavedCommands] {
                let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
                let seen = actions.clone();
                let mut state = State {
                    picker: Some(stage),
                    ..State::new(move |s| seen.borrow_mut().push(s))
                };
                let key = |msg, repeat| find_key(msg, vk, scan, repeat);
                assert!(state.handle(&key(WM_KEYDOWN, false)));
                state.picker = Some(PickerStage::SavedCommandValues);
                assert!(state.handle(&key(WM_KEYDOWN, true)));
                assert!(state.handle(&key(WM_KEYUP, false)));
                assert!(!state.handle(&find_key(WM_KEYDOWN, 0x0d, 0x1c, false)));
                state.picker = Some(PickerStage::SearchSyntax);
                assert!(!state.handle(&key(WM_KEYDOWN, false)));
                assert_eq!(*actions.borrow(), [expected]);
            }
        }
    }

    #[test]
    fn f5_composes_once_from_the_saved_row_or_preview_and_never_repeats_into_the_shell() {
        let _keys = unmodified_keyboard();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State::new(move |s| seen.borrow_mut().push(s));
        let f5 = |msg, repeat| find_key(msg, 0x74, 0x3f, repeat);
        for (stage, expected) in [
            (PickerStage::Palette, Shortcut::PickerComposeSavedCommand),
            (
                PickerStage::SavedCommands,
                Shortcut::PickerComposeSavedCommand,
            ),
            (
                PickerStage::SavedCommandValues,
                Shortcut::PickerComposeSavedValues,
            ),
        ] {
            state.picker = Some(stage);
            assert!(state.handle(&f5(WM_KEYDOWN, false)));
            state.picker = Some(PickerStage::ComposeCommand);
            assert!(state.handle(&f5(WM_KEYDOWN, true)));
            state.picker = None;
            assert!(state.handle(&f5(WM_KEYDOWN, true)));
            assert!(state.handle(&f5(WM_KEYUP, false)));
            assert_eq!(actions.take(), [expected]);
        }
        state.picker = Some(PickerStage::ComposeCommand);
        assert!(!state.handle(&f5(WM_KEYDOWN, false)));
    }

    #[test]
    fn file_picker_ctrl_enter_pins_once_and_plain_enter_still_opens() {
        assert_picker_ctrl_enter(PickerStage::SftpFolders, Shortcut::PickerPinAction);
        assert_picker_ctrl_enter(PickerStage::RecentSftpFiles, Shortcut::PickerPinAction);
        assert_picker_ctrl_enter(PickerStage::RecentSftpLogs, Shortcut::PickerPinAction);
    }

    #[test]
    fn folder_search_opens_one_shell_and_keeps_plain_enter_for_sftp() {
        assert_picker_modified_enter(
            PickerStage::SftpFolders,
            VK_SHIFT.0,
            Shortcut::PickerFolderShell(None),
        );
        let _keys = preserve_keyboard_state();
        for (key, scan, axis) in [(0x27, 0x4d, Axis::Columns), (0x28, 0x50, Axis::Rows)] {
            let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
            let seen = actions.clone();
            let mut state = State {
                picker: Some(PickerStage::SftpFolders),
                ..State::new(move |s| seen.borrow_mut().push(s))
            };
            let mut keys = [0; 256];
            keys[VK_MENU.0 as usize] = 0x80;
            unsafe { SetKeyboardState(&keys).unwrap() };
            assert!(state.handle(&find_key(WM_SYSKEYDOWN, key, scan, false)));
            state.picker = None;
            assert!(state.handle(&find_key(WM_SYSKEYDOWN, key, scan, true)));
            assert!(state.handle(&find_key(WM_SYSKEYUP, key, scan, false)));
            assert_eq!(*actions.borrow(), [Shortcut::PickerFolderShell(Some(axis))]);
        }
    }

    #[test]
    fn shift_enter_follows_logs_or_resumes_files_once_in_the_matching_picker() {
        assert_picker_modified_enter(
            PickerStage::RecentSftpLogs,
            VK_SHIFT.0,
            Shortcut::PickerFollowLog,
        );
        assert_picker_modified_enter(
            PickerStage::RecentSftpFiles,
            VK_SHIFT.0,
            Shortcut::PickerResumeFile,
        );
    }

    #[test]
    fn find_saved_ctrl_enter_toggles_highlights_once_and_enter_still_applies() {
        assert_picker_ctrl_enter(PickerStage::SavedFind, Shortcut::PickerHighlightSearch);
    }

    #[test]
    fn text_picker_ctrl_enter_lists_matches_once_and_enter_still_reveals() {
        assert_picker_ctrl_enter(PickerStage::TextSearch, Shortcut::PickerTextList);
    }

    #[test]
    fn alert_ctrl_enter_opens_the_capture_once_and_enter_still_focuses() {
        assert_picker_ctrl_enter(PickerStage::Alerts, Shortcut::PickerViewAlertCommand);
    }

    #[test]
    fn profile_finder_ctrl_enter_edits_once_and_plain_enter_still_launches() {
        assert_picker_ctrl_enter(PickerStage::Profiles, Shortcut::PickerEditProfile);
    }

    fn assert_picker_ctrl_enter(stage: PickerStage, expected: Shortcut) {
        assert_picker_modified_enter(stage, VK_CONTROL.0, expected);
    }

    fn assert_picker_modified_enter(stage: PickerStage, modifier: u16, expected: Shortcut) {
        let _keys = preserve_keyboard_state();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            picker: Some(stage),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let enter = |msg, repeat| find_key(msg, 0x0d, 0x1c, repeat);
        let mut keys = [0; 256];
        keys[modifier as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        state.picker = None;
        unsafe { SetKeyboardState(&[0; 256]).unwrap() };
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        state.picker = Some(stage);
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert_eq!(*actions.borrow(), [expected, Shortcut::PickerAccept]);
    }

    #[test]
    fn history_and_edge_arrows_only_belong_to_the_focused_find_edit_and_never_reach_the_pty() {
        let _keys = unmodified_keyboard();
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            search: true,
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        for ctrl in [0, 0x80] {
            let mut keys = [0; 256];
            keys[VK_CONTROL.0 as usize] = ctrl;
            unsafe { SetKeyboardState(&keys).unwrap() };
            for (vk, scan) in [(0x26, 0x48), (0x28, 0x50)] {
                let arrow = |msg, repeat| find_key(msg, vk, scan, repeat);
                state.find_field_focused = false;
                assert!(!state.handle(&arrow(WM_KEYDOWN, false)));
                assert!(!state.handle(&arrow(WM_KEYUP, false)));
                state.find_field_focused = true;
                assert!(state.handle(&arrow(WM_KEYDOWN, false)));
                assert!(state.handle(&arrow(WM_KEYDOWN, true)));
                assert!(state.handle(&arrow(WM_KEYUP, false)));
            }
        }
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::FindHistory { older: true },
                Shortcut::FindHistory { older: false },
                Shortcut::FindEdge { newest: false },
                Shortcut::FindEdge { newest: true }
            ]
        );
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn remapped_find_lets_altgr_type_and_does_not_reinterpret_the_held_shortcut_after_ctrl_release()
    {
        let _keys = preserve_keyboard_state();
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::FindNext, Some("Ctrl+Alt+Q".parse().unwrap()))
            .unwrap();
        let mut state = State {
            search: true,
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        let q = |msg, repeat| find_key(msg, 0x51, 0x10, repeat);
        let mut keys = [0; 256];
        for key in [VK_CONTROL, VK_MENU, VK_RMENU] {
            keys[key.0 as usize] = 0x80;
        }
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(!state.handle(&q(WM_SYSKEYDOWN, false)));
        assert!(!state.handle(&find_key(WM_CHAR, '@' as usize, 0x10, false)));
        assert!(!state.handle(&q(WM_SYSKEYUP, false)));
        assert!(actions.borrow().is_empty());
        keys[VK_RMENU.0 as usize] = 0;
        keys[VK_LMENU.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        assert!(state.handle(&q(WM_SYSKEYDOWN, false)));
        assert!(state.handle(&q(WM_SYSKEYDOWN, true)));
        unsafe { SetKeyboardState(&[0; 256]).unwrap() };
        assert!(state.handle(&q(WM_KEYDOWN, true)));
        assert!(state.handle(&q(WM_KEYUP, false)));
        assert!(state.handle(&find_key(WM_CHAR, 'q' as usize, 0x10, false)));
        assert_eq!(*actions.borrow(), [Shortcut::FindNext, Shortcut::FindNext]);
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn physical_printable_positions_use_the_pc101_make_code() {
        let mut keys = (0..=255)
            .filter_map(|scan| pc101_printable(scan, false))
            .collect::<Vec<_>>();
        assert_eq!(keys.len(), 47 + 1); // number row, QWERTY rows, and Space
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 48);
        for (scan, expected) in [
            (0x02, '1'),
            (0x0d, '='),
            (0x10, 'q'),
            (0x15, 'y'),
            (0x1b, ']'),
            (0x1e, 'a'),
            (0x28, '\''),
            (0x2b, '\\'),
            (0x2e, 'c'),
            (0x35, '/'),
            (0x39, ' '),
        ] {
            assert_eq!(pc101_printable(scan, false), Some(expected));
            assert_eq!(pc101_printable(scan, true), None);
        }
        for scan in [0, 0x0e, 0x1c, 0x36, 0x37, 0x4b, 0x56, 0x7e] {
            assert_eq!(pc101_printable(scan, false), None);
        }
    }

    #[test]
    fn physical_identity_preserves_altgr_and_the_dead_key_translation_result() {
        let position = Some('q');
        assert!(translated_key(-1, &[0xb4], None, position, false).is_none());
        assert!(translated_key(0, &[0xb4], None, position, false).is_none());
        let (key, details) = translated_key(1, &[64], None, position, true).unwrap();
        assert_eq!(key, KeyCode::Char('@'));
        assert!(details.altgr);
        assert_eq!(details.physical, position);
        let (_, details) = translated_key(2, &[0xb4, 113], None, position, false).unwrap();
        assert_eq!(details.text.as_deref(), Some("´q"));
        let (_, details) = translated_key(1, &[90], Some('z'), Some('z'), false).unwrap();
        assert!(
            details.physical.is_none(),
            "Shift does not change the PC-101 identity"
        );
    }

    #[test]
    fn switcher_keeps_navigation_and_repeat_keys_out_of_the_terminal() {
        let _scope = WindowScope::default().enter();
        let _keys = preserve_keyboard_state();
        let mut keys = [0u8; 256];
        keys[VK_CONTROL.0 as usize] = 0x80;
        unsafe { SetKeyboardState(&keys).unwrap() };
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        assert!(state.handle(&find_key(WM_KEYDOWN, 0x09, 0x0f, false)));
        assert!(state.handle(&find_key(WM_KEYUP, 0x09, 0x0f, false)));
        let mut expected = vec![Shortcut::NextTab];
        for (vk, scan, jump) in [
            (0x24, 0x47, SwitchJump::First),
            (0x23, 0x4f, SwitchJump::Last),
            (0x21, 0x49, SwitchJump::PageUp),
            (0x22, 0x51, SwitchJump::PageDown),
        ] {
            for repeated in [false, true] {
                assert!(state.handle(&find_key(WM_KEYDOWN, vk, scan, repeated)));
                expected.push(Shortcut::SwitchJump(jump));
            }
            assert!(state.handle(&find_key(WM_KEYUP, vk, scan, false)));
        }
        for (vk, scan, jump) in [
            (0x31, 0x02, SwitchJump::Digit(1)),
            (0x60, 0x52, SwitchJump::Digit(0)),
            (0x08, 0x0e, SwitchJump::Backspace),
        ] {
            for repeated in [false, true] {
                assert!(state.handle(&find_key(WM_KEYDOWN, vk, scan, repeated)));
            }
            assert!(state.handle(&find_key(WM_KEYUP, vk, scan, false)));
            expected.push(Shortcut::SwitchJump(jump));
        }
        unsafe { SetKeyboardState(&[0; 256]).unwrap() };
        assert!(state.handle(&find_key(WM_KEYUP, 0x11, 0x1d, false)));
        expected.push(Shortcut::CommitTab);
        assert_eq!(*actions.borrow(), expected);
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn split_map_waits_for_confirmation_and_consumes_local_keys() {
        let _scope = WindowScope::default().enter();
        let _keys = preserve_keyboard_state();
        unsafe { SetKeyboardState(&[0; 256]).unwrap() };
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            keymap: serde_json::from_str::<Shortcuts>(r#"{"choose_split":"F8"}"#)
                .unwrap()
                .keymap()
                .unwrap(),
            ..State::new(move |s| seen.borrow_mut().push(s))
        };
        for (key, scan) in [
            (0x77, 0x42),
            (0x41, 0x1e),
            (0x09, 0x0f),
            (0x25, 0x4b),
            (0x26, 0x48),
            (0x27, 0x4d),
            (0x28, 0x50),
            (0x31, 0x02),
            (0x0d, 0x1c),
            (0x32, 0x03),
            (0x1b, 0x01),
        ] {
            assert!(state.handle(&find_key(WM_KEYDOWN, key, scan, false)));
            if key == 0x31 {
                assert!(state.handle(&find_key(WM_CHAR, key, scan, false)));
            }
            assert!(state.handle(&find_key(WM_KEYUP, key, scan, false)));
        }
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::ChooseSplit,
                Shortcut::NextTab,
                Shortcut::PreviewSplit(Direction::Left),
                Shortcut::PreviewSplit(Direction::Up),
                Shortcut::PreviewSplit(Direction::Right),
                Shortcut::PreviewSplit(Direction::Down),
                Shortcut::SwitchJump(SwitchJump::Digit(1)),
                Shortcut::CommitTab,
                Shortcut::SwitchJump(SwitchJump::Digit(2)),
                Shortcut::CancelTab,
            ]
        );
        assert!(input.try_recv().is_err());
        assert!(!state.switcher);
    }

    #[test]
    fn tab_switcher_commits_when_the_remapped_trigger_is_released() {
        let trigger = SwitchTrigger::new(
            KeySlot::Virtual(0x75),
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        assert!(!trigger.released(KeySlot::Virtual(0xa0), KeyModifiers::ALT));
        assert!(!trigger.released(KeySlot::Virtual(0xa4), KeyModifiers::ALT));
        assert!(trigger.released(KeySlot::Virtual(0xa4), KeyModifiers::NONE));
        let single = SwitchTrigger::new(KeySlot::Virtual(0x77), KeyModifiers::NONE);
        assert!(!single.released(KeySlot::Virtual(0xa2), KeyModifiers::NONE));
        assert!(single.released(KeySlot::Virtual(0x77), KeyModifiers::NONE));
    }
    #[test]
    fn simultaneous_left_and_right_modifiers_have_distinct_press_identities() {
        assert_ne!(
            key_identity(0x10, 0x2a << 16),
            key_identity(0x10, 0x36 << 16)
        );
        assert_ne!(key_identity(0x11, 0), key_identity(0x11, 1 << 24));
        assert_ne!(key_identity(0x12, 0), key_identity(0x12, 1 << 24));
        assert_eq!(
            special_key(key_identity(0x10, 0x36 << 16)),
            Some(KeyCode::RightShift)
        );
    }
    #[test]
    fn windows_keypad_scans_distinguish_both_clusters_and_all_operators() {
        use KeypadKey::*;
        for (vk, scan, key) in [
            (0x24, 0x47, Home),
            (0x26, 0x48, Up),
            (0x21, 0x49, PageUp),
            (0x25, 0x4b, Left),
            (0x0c, 0x4c, Begin),
            (0x27, 0x4d, Right),
            (0x23, 0x4f, End),
            (0x28, 0x50, Down),
            (0x22, 0x51, PageDown),
            (0x2d, 0x52, Insert),
            (0x2e, 0x53, Delete),
        ] {
            assert_eq!(keypad_key(vk, scan, false), Some(key));
            assert_eq!(keypad_key(vk, scan, true), None);
            assert_eq!(keypad_key(vk, 0, false), None);
        }
        for (index, key) in [
            Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(keypad_key(0x60 + index as u32, 0, false), Some(key));
        }
        for (vk, scan, extended, key) in [
            (0x0d, 0x1c, true, Enter),
            (0x6a, 0x37, false, Multiply),
            (0x6b, 0x4e, false, Add),
            (0x6c, 0x7e, false, Separator),
            (0xc2, 0x7e, false, Separator),
            (0x6d, 0x4a, false, Subtract),
            (0x6e, 0x53, false, Decimal),
            (0x6f, 0x35, true, Divide),
            (0x92, 0x59, false, Equal),
        ] {
            assert_eq!(keypad_key(vk, scan, extended), Some(key));
        }
        assert_eq!(keypad_key(0x0d, 0x1c, false), None);
        assert_eq!(keypad_key(0xbb, 0x0d, false), None); // main '='
        assert_eq!(keypad_key(0x92, 0, false), None); // Fujitsu dictionary
    }

    #[test]
    fn simultaneous_enters_keep_distinct_presses_repeats_and_releases() {
        let _keys = unmodified_keyboard();
        let lab = Session::start(Source::Demo);
        let (sender, mut pending) = mpsc::unbounded_channel();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            ..State::new(|_| {})
        };
        for (msg, keypad, previous, down, repeat) in [
            (WM_KEYDOWN, false, false, true, false),
            (WM_KEYDOWN, true, true, true, false),
            (WM_KEYDOWN, true, true, true, true),
            (WM_KEYUP, false, true, false, false),
            (WM_KEYUP, true, true, false, false),
        ] {
            assert!(state.handle(&MSG {
                message: msg,
                wParam: WPARAM(0x0d),
                lParam: LPARAM(
                    (0x1c << 16) | ((keypad as isize) << 24) | ((previous as isize) << 30)
                ),
                ..Default::default()
            }));
            let actual = match pending.try_recv().unwrap() {
                Command::DetailedKey {
                    key: KeyCode::Char('\r'),
                    details,
                    down,
                    repeat,
                    ..
                } => (details.keypad, down, repeat),
                Command::Key {
                    key: KeyCode::Char('\r'),
                    down,
                    repeat,
                    ..
                } => (None, down, repeat),
                _ => panic!("Expected Enter"),
            };
            assert_eq!(actual, (keypad.then_some(KeypadKey::Enter), down, repeat));
        }
        assert!(state.pressed.is_empty());
        assert!(pending.try_recv().is_err());
    }
    #[test]
    fn keypad_game_mode_releases_press_identity_when_num_lock_changes() {
        let _keys = unmodified_keyboard();
        let lab = Session::start(Source::Demo);
        let (sender, mut pending) = mpsc::unbounded_channel();
        let mut state = State {
            game_mode: true,
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            ..State::new(|_| {})
        };
        for (msg, vk, previous) in [
            (WM_KEYDOWN, VK_LEFT, false),
            (WM_KEYDOWN, VK_LEFT, true),
            (WM_KEYUP, VK_NUMPAD4, true),
        ] {
            assert!(state.handle(&MSG {
                message: msg,
                wParam: WPARAM(vk.0.into()),
                lParam: LPARAM((0x4b << 16) | ((previous as isize) << 30)),
                ..Default::default()
            }));
        }
        for expected in [true, false] {
            assert!(matches!(pending.try_recv(), Ok(Command::DetailedKey {
                key: KeyCode::LeftArrow, details: KeyDetails {keypad: Some(KeypadKey::Left), ..},
                down, repeat: false, ..
            }) if down == expected));
        }
        assert!(pending.try_recv().is_err());
        assert!(state.pressed.is_empty());
    }

    #[test]
    fn sgr_pixel_offsets_use_physical_pixels_at_non_default_dpi() {
        assert_eq!(cell_pixel_offset(13.0, 10.0, 1.0), 3);
        assert_eq!(cell_pixel_offset(13.0, 10.0, 1.5), 5);
        assert_eq!(cell_pixel_offset(13.0, 10.0, 2.0), 6);
        assert_eq!(cell_pixel_offset(-1.0, 10.0, 2.0), 0);
    }
    #[test]
    fn win32_delete_is_a_functional_key() {
        assert_eq!(special_key(0x2e), Some(KeyCode::Delete));
        assert_eq!(special_key(0x08), Some(KeyCode::Char('\x08')));
    }
    #[test]
    fn fractional_wheel_deltas_accumulate_in_both_directions() {
        let mut remainder = 0;
        for _ in 0..3 {
            assert_eq!(wheel_steps(&mut remainder, 30), 0);
        }
        assert_eq!(wheel_steps(&mut remainder, 30), 1);
        assert_eq!(remainder, 0);
        assert_eq!(wheel_steps(&mut remainder, -40), 0);
        assert_eq!(wheel_steps(&mut remainder, -80), -1);
        assert_eq!(wheel_steps(&mut remainder, 360), 3);
    }

    #[test]
    fn linked_page_keys_use_one_delta_and_never_deliver_keys_to_a_shell() {
        let _keys = shifted_keyboard(true);
        let lab = Session::start(Source::Demo);
        let (left, mut a) = mpsc::unbounded_channel();
        let (right, mut b) = mpsc::unbounded_channel();
        let (alt, mut app) = mpsc::unbounded_channel();
        let mut short = (*lab.frames.load()).clone();
        short.rows.truncate(4);
        let mut alternate = short.clone();
        alternate.alternate = true;
        let frames = FrameStore::new(short);
        let rows = frames.load().rows.len().saturating_sub(1).max(1) as isize;
        let mut state = State {
            target: Some(Target {
                sender: left.clone(),
                frames: frames.clone(),
            }),
            ..State::new(|_| panic!("Linked paging is local"))
        };
        state.wheel_panes.replace([
            (1, left, frames),
            (2, right, lab.frames.clone()),
            (3, alt, FrameStore::new(alternate)),
        ]);
        for (key, scan, delta) in [(0x21, 0x49, rows), (0x22, 0x51, -rows)] {
            for repeat in [false, true] {
                assert!(state.handle(&find_key(WM_SYSKEYDOWN, key, scan, repeat)));
                assert!(matches!(a.try_recv(), Ok(Command::Scroll(lines)) if lines == delta));
                assert!(matches!(b.try_recv(), Ok(Command::Scroll(lines)) if lines == delta));
            }
            assert!(state.handle(&find_key(WM_SYSKEYUP, key, scan, false)));
            assert!(a.try_recv().is_err() && b.try_recv().is_err() && app.try_recv().is_err());
        }
    }

    #[test]
    fn linked_wheel_is_independent_and_discards_incomplete_steps_after_layout_changes() {
        let lab = Session::start(Source::Demo);
        let (left, mut a) = mpsc::unbounded_channel();
        let (right, mut b) = mpsc::unbounded_channel();
        let mut panes = WheelPanes::default();
        let visible = || {
            [
                (1, left.clone(), lab.frames.clone()),
                (2, right.clone(), lab.frames.clone()),
            ]
        };
        panes.replace(visible());
        assert_eq!(panes.linked_steps(120), None);
        panes.hovered = Some(1);
        assert_eq!(wheel_steps(panes.target().unwrap().1, 60), 0);
        assert_eq!(panes.linked_steps(60), Some((1, 0)));
        panes.replace(visible());
        assert_eq!(panes.linked_steps(60), Some((1, 1)));
        assert_eq!(wheel_steps(panes.target().unwrap().1, 60), 1);
        assert_eq!(panes.linked_steps(60), Some((1, 0)));
        panes.hovered = Some(2);
        assert_eq!(panes.linked_steps(60), Some((2, 0)));
        panes.replace([(2, right.clone(), lab.frames.clone())]);
        assert_eq!(panes.linked_steps(60), Some((2, 0)));
        panes.scroll_visible(-3);
        assert!(a.try_recv().is_err());
        assert!(matches!(b.try_recv(), Ok(Command::Scroll(-3))));
    }

    #[test]
    fn split_wheel_tracks_fractional_scroll_independently_for_each_visible_pane() {
        let lab = Session::start(Source::Demo);
        let (left, _left_input) = mpsc::unbounded_channel();
        let (right, _right_input) = mpsc::unbounded_channel();
        let layout = || {
            [
                (5, left.clone(), lab.frames.clone()),
                (6, right.clone(), lab.frames.clone()),
            ]
        };
        let mut panes = WheelPanes::default();
        panes.replace(layout());
        assert!(panes.target().is_none());
        panes.hovered = Some(6);
        let (target, remainder) = panes.target().unwrap();
        assert!(target.sender.same_channel(&right));
        assert_eq!(wheel_steps(remainder, 60), 0);
        panes.hovered = Some(5);
        let (target, remainder) = panes.target().unwrap();
        assert!(target.sender.same_channel(&left));
        assert_eq!(wheel_steps(remainder, 60), 0);
        panes.replace(layout());
        assert_eq!(wheel_steps(panes.target().unwrap().1, 60), 1);
        panes.hovered = Some(6);
        assert_eq!(wheel_steps(panes.target().unwrap().1, 60), 1);

        // Swapping exchanges the panes under a stationary pointer. Fractional
        // deltas stay with their sessions; swapping elsewhere leaves hover alone.
        panes.swapped([5, 6]);
        assert!(panes.target().unwrap().0.sender.same_channel(&left));
        panes.swapped([6, 7]);
        assert!(panes.target().unwrap().0.sender.same_channel(&left));
        panes.swapped([6, 5]);
        assert!(panes.target().unwrap().0.sender.same_channel(&right));

        panes.replace([(5, left.clone(), lab.frames.clone())]);
        assert_eq!(panes.hovered, None);
        assert!(panes.target().unwrap().0.sender.same_channel(&left));
        panes.replace([]);
        assert!(panes.target().is_none());
    }
    #[test]
    fn grid_snap_rounds_to_cells_with_fixed_window_chrome() {
        assert_eq!(snap_extent(1238, 24, 10), 1234);
        assert_eq!(snap_extent(980, 98, 20), 978);
        assert_eq!(snap_extent(0, 24, 10), 34);
    }

    #[test]
    fn held_tab_reorder_chords_move_once_and_stay_out_of_the_terminal() {
        let _keys = unmodified_keyboard();
        let lab = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::MoveTabLeft, Some("F7".parse().unwrap()))
            .unwrap();
        bindings
            .set(Action::MoveTabRight, Some("F8".parse().unwrap()))
            .unwrap();
        let mut state = State {
            keymap: bindings.keymap().unwrap(),
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            ..State::new(move |action| observed.borrow_mut().push(action))
        };
        for vk in [0x76, 0x77] {
            for (message, repeat) in [(WM_KEYDOWN, false), (WM_KEYDOWN, true), (WM_KEYUP, false)] {
                assert!(state.handle(&MSG {
                    message,
                    wParam: WPARAM(vk),
                    lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
                    ..Default::default()
                }));
            }
            state.target = None; // The second key is dispatched from a utility tab.
        }
        assert_eq!(
            *actions.borrow(),
            [Shortcut::MoveTabLeft, Shortcut::MoveTabRight]
        );
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn ctrl_v_uses_the_negotiated_keyboard_only_when_enabled_in_a_terminal() {
        use w11term::terminal::{self, TransportInput};
        let _keys = unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let lab = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            ..State::new(move |action| observed.borrow_mut().push(action))
        };
        let modifiers = |keys: &[VIRTUAL_KEY]| {
            let mut keyboard = [0; 256];
            for key in keys {
                keyboard[key.0 as usize] = 0x80;
            }
            unsafe { SetKeyboardState(&keyboard).unwrap() };
        };
        let v = |message, repeat| find_key(message, 0x56, 0x2f, repeat);
        modifiers(&[VK_CONTROL]);
        assert!(state.handle(&v(WM_KEYDOWN, false)));
        assert!(state.handle(&v(WM_KEYUP, false)));
        assert_eq!(actions.take(), [Shortcut::Paste]);
        state.preferences.send_ctrl_v_to_terminal = true;
        state.search = true;
        assert!(!state.handle(&v(WM_KEYDOWN, false)));
        assert!(!state.handle(&v(WM_KEYUP, false)));
        state.search = false;
        state.read_only = Some(std::rc::Rc::new(std::cell::Cell::new(true)));
        assert!(state.handle(&v(WM_KEYDOWN, false)));
        assert!(state.handle(&v(WM_KEYUP, false)));
        state.read_only = None;
        assert!(actions.borrow().is_empty());
        assert!(input.try_recv().is_err());

        for (flags, expected) in [(0, &b"\x16"[..]), (3, &b"\x1b[118;5u"[..])] {
            let (writer, mut output) = mpsc::unbounded_channel();
            let mut term = terminal::create(Default::default(), writer.clone());
            if flags != 0 {
                term.advance_bytes(format!("\x1b[>{flags}u"));
            }
            assert!(state.handle(&v(WM_KEYDOWN, false)));
            let Command::DetailedKey {
                key,
                details,
                modifiers: mods,
                down,
                repeat,
            } = input.try_recv().unwrap()
            else {
                panic!("expected terminal key");
            };
            assert!(down && !repeat);
            terminal::send_key_event_detailed(
                &mut term, &writer, key, mods, down, repeat, &details,
            )
            .unwrap();
            assert!(
                matches!(output.try_recv(), Ok(TransportInput::Data(bytes)) if bytes == expected)
            );
            modifiers(&[VK_CONTROL, VK_SHIFT]);
            assert!(state.handle(&v(WM_KEYDOWN, true)));
            assert!(matches!(
                input.try_recv(),
                Ok(Command::DetailedKey {
                    down: true,
                    repeat: true,
                    ..
                })
            ));
            modifiers(&[VK_CONTROL]);
            assert!(state.handle(&v(WM_KEYUP, false)));
            assert!(matches!(
                input.try_recv(),
                Ok(Command::DetailedKey { down: false, .. })
            ));
            assert_eq!(actions.take(), [Shortcut::ClearSelection]);
        }
        for (keys, vk, scan, expected) in [
            (&[VK_CONTROL, VK_SHIFT][..], 0x56, 0x2f, Shortcut::Paste),
            (&[VK_CONTROL, VK_MENU][..], 0x56, 0x2f, Shortcut::PasteRaw),
            (&[VK_SHIFT][..], 0x2d, 0x52, Shortcut::Paste),
        ] {
            modifiers(keys);
            for message in [WM_KEYDOWN, WM_KEYUP] {
                assert!(state.handle(&find_key(message, vk, scan, false)));
            }
            assert_eq!(actions.take(), [expected]);
        }
        modifiers(&[VK_CONTROL]);
        state.local_mode = Some(LocalMode::Copy);
        assert!(state.handle(&v(WM_KEYDOWN, false)));
        assert!(state.handle(&v(WM_KEYUP, false)));
        assert_eq!(
            actions.take(),
            [Shortcut::CopyKey(w11term::copy_mode::CopyKey::Block)]
        );
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn formatted_copy_shortcuts_keep_repeats_and_copy_mode_keys_off_the_wire() {
        let _keys = unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let lab = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut bindings = Shortcuts::default();
        for (action, chord) in [
            (Action::SelectAll, "F10"),
            (Action::CopyOneLine, "F6"),
            (Action::CopySelectionMarkdown, "F7"),
            (Action::PasteOneLine, "F8"),
            (Action::ToggleSelectionHighlight, "F14"),
            (Action::ClearPaneHighlights, "F15"),
        ] {
            bindings.set(action, Some(chord.parse().unwrap())).unwrap();
        }
        let mut state = State {
            keymap: bindings.keymap().unwrap(),
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            ..State::new(move |action| observed.borrow_mut().push(action))
        };
        for vk in [
            0x75, 0x76, 0x77, 0x7d, 0x7e, 0x79, 0x75, 0x76, 0x77, 0x7d, 0x7e,
        ] {
            for (message, repeat) in [(WM_KEYDOWN, false), (WM_KEYDOWN, true), (WM_KEYUP, false)] {
                assert!(state.handle(&MSG {
                    message,
                    wParam: WPARAM(vk),
                    lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
                    ..Default::default()
                }));
            }
        }
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::CopyOneLine,
                Shortcut::CopySelectionMarkdown,
                Shortcut::PasteOneLine,
                Shortcut::ToggleSelectionHighlight,
                Shortcut::ClearPaneHighlights,
                Shortcut::SelectAll,
                Shortcut::CopyKey(w11term::copy_mode::CopyKey::CopyOneLine),
                Shortcut::CopyKey(w11term::copy_mode::CopyKey::CopyMarkdown),
                Shortcut::ToggleSelectionHighlight,
                Shortcut::ClearPaneHighlights,
            ]
        );
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn health_shortcut_runs_once_in_the_terminal_and_leaves_editors_alone() {
        assert_ssh_drawer_shortcut(Action::SshHealth, Shortcut::SshHealth);
    }

    #[test]
    fn sftp_shortcut_runs_once_in_the_terminal_and_leaves_editors_alone() {
        assert_ssh_drawer_shortcut(Action::SftpFiles, Shortcut::SftpFiles);
    }

    fn assert_ssh_drawer_shortcut(action: Action, expected: Shortcut) {
        let _keys = unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let lab = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings.set(action, Some("F13".parse().unwrap())).unwrap();
        let mut state = State {
            keymap: bindings.keymap().unwrap(),
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            ..State::new(move |action| observed.borrow_mut().push(action))
        };
        let key = |message, repeat| MSG {
            message,
            wParam: WPARAM(0x7c),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        for (search, drawer, modal) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            state.search = search;
            state.drawer_focused = drawer;
            state.modal = modal;
            assert!(!state.handle(&key(WM_KEYDOWN, false)));
            assert!(!state.handle(&key(WM_KEYUP, false)));
        }
        state.modal = false;
        assert!(state.handle(&key(WM_KEYDOWN, false)));
        assert!(state.handle(&key(WM_KEYDOWN, true)));
        assert!(state.handle(&key(WM_KEYUP, false)));
        assert_eq!(*actions.borrow(), [expected]);
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn remapped_select_all_captures_rapid_copy_and_never_claims_a_text_field() {
        let _keys = unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let lab = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::SelectAll, Some("F10".parse().unwrap()))
            .unwrap();
        let mut state = State {
            keymap: bindings.keymap().unwrap(),
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            read_only: Some(std::rc::Rc::new(std::cell::Cell::new(true))),
            ..State::new(move |action| observed.borrow_mut().push(action))
        };
        let key = |message, vk, repeat| MSG {
            message,
            wParam: WPARAM(vk),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        state.search = true;
        assert!(!state.handle(&key(WM_KEYDOWN, 0x79, false)));
        assert!(!state.handle(&key(WM_KEYUP, 0x79, false)));
        state.search = false;
        state.drawer_focused = true;
        assert!(!state.handle(&key(WM_KEYDOWN, 0x79, false)));
        assert!(!state.handle(&key(WM_KEYUP, 0x79, false)));
        state.drawer_focused = false;
        assert!(state.handle(&key(WM_KEYDOWN, 0x79, false)));
        assert!(state.handle(&key(WM_KEYDOWN, 0x79, true)));
        assert!(state.handle(&key(WM_KEYUP, 0x79, false)));
        // The UI may still be fetching the selection when the user presses y.
        assert!(state.handle(&key(WM_KEYDOWN, 0x59, false)));
        assert!(state.handle(&key(WM_KEYDOWN, 0x1b, false)));
        let (next, mut next_input) = mpsc::unbounded_channel();
        state.retarget(Some(Target {
            sender: next,
            frames: lab.frames.clone(),
        }));
        assert!(state.handle(&key(WM_KEYDOWN, 0x59, true)));
        assert!(state.handle(&key(WM_KEYUP, 0x59, false)));
        assert!(state.handle(&key(WM_KEYUP, 0x1b, false)));
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::SelectAll,
                Shortcut::CopyKey(w11term::copy_mode::CopyKey::Copy),
                Shortcut::CopyKey(w11term::copy_mode::CopyKey::Cancel)
            ]
        );
        assert!(matches!(input.try_recv(), Ok(Command::Focus(false))));
        assert!(matches!(next_input.try_recv(), Ok(Command::Focus(_))));
        assert!(input.try_recv().is_err());
        assert!(next_input.try_recv().is_err());
    }

    #[test]
    fn remapped_palette_owns_navigation_before_the_overlay_mounts_and_after_accept() {
        let _keys = unmodified_keyboard();
        let lab = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::CommandPalette, Some("F7".parse().unwrap()))
            .unwrap();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            keymap: bindings.keymap().unwrap(),
            ..State::new(move |action| observed.borrow_mut().push(action))
        };
        let key = |message, vk| MSG {
            message,
            wParam: WPARAM(vk),
            ..Default::default()
        };
        for vk in [0x76, 0x70, 0x75, 0x09, 0x28, 0x26, 0x22, 0x21] {
            assert!(state.handle(&key(WM_KEYDOWN, vk)));
            assert!(state.handle(&key(WM_KEYUP, vk)));
        }
        assert!(!state.handle(&key(WM_CHAR, 'k' as usize)));
        assert!(state.handle(&key(WM_KEYDOWN, 0x0d)));
        state.picker = None;
        assert!(state.handle(&key(WM_CHAR, 0x0d)));
        assert!(state.handle(&key(WM_KEYUP, 0x0d)));
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::CommandPalette,
                Shortcut::PickerSearchHelp,
                Shortcut::PaletteToggleAvailable,
                Shortcut::PickerMove(1),
                Shortcut::PickerMove(1),
                Shortcut::PickerMove(-1),
                Shortcut::PickerPage(1),
                Shortcut::PickerPage(-1),
                Shortcut::PickerAccept
            ]
        );
        assert!(input.try_recv().is_err());
    }

    #[test]
    fn moving_a_pane_routes_only_fresh_picker_actions_and_keeps_button_keys_native() {
        let _keys = unmodified_keyboard();
        let lab = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::MovePaneToExistingTab, Some("F8".parse().unwrap()))
            .unwrap();
        let mut state = State {
            keymap: bindings.keymap().unwrap(),
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            ..State::new(move |action| observed.borrow_mut().push(action))
        };
        let key_event = |message, vk: u32, repeat| MSG {
            message,
            wParam: WPARAM(vk as usize),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        // The UI has not processed the queued open message yet.
        assert!(state.handle(&key_event(WM_KEYDOWN, VK_F8.0.into(), false)));
        assert!(!state.handle(&key_event(WM_CHAR, u32::from('q'), false)));
        assert!(state.handle(&key_event(WM_KEYUP, VK_F8.0.into(), false)));
        assert_eq!(
            actions.borrow().as_slice(),
            &[Shortcut::MovePaneToExistingTab]
        );
        actions.borrow_mut().clear();
        let enter = |message, repeat| MSG {
            message,
            wParam: WPARAM(VK_RETURN.0 as usize),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        state.picker = Some(PickerStage::Placement);
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert!(!state.handle(&enter(WM_KEYDOWN, false)));
        assert!(!state.handle(&enter(WM_KEYUP, false)));
        assert!(state.handle(&key_event(WM_KEYDOWN, 0x20, true)));
        assert!(state.handle(&key_event(WM_KEYUP, 0x20, false)));
        assert!(!state.handle(&key_event(WM_KEYDOWN, 0x20, false)));
        assert!(state.handle(&key_event(WM_KEYDOWN, 0x20, true)));
        assert!(!state.handle(&key_event(WM_KEYUP, 0x20, false)));
        assert_eq!(actions.borrow().as_slice(), &[Shortcut::PickerAccept]);
        for (vk, direction) in [
            (0x25, Direction::Left),
            (0x26, Direction::Up),
            (0x27, Direction::Right),
            (0x28, Direction::Down),
        ] {
            state.picker = Some(PickerStage::TextSearch);
            if matches!(vk, 0x25 | 0x27) {
                assert!(
                    !state.handle(&key_event(WM_KEYDOWN, vk, false)),
                    "search caret"
                );
            }
            state.picker = Some(PickerStage::Placement);
            actions.borrow_mut().clear();
            assert!(state.handle(&key_event(WM_KEYDOWN, vk, true)));
            assert!(state.handle(&key_event(WM_KEYUP, vk, false)));
            assert!(
                actions.borrow().is_empty(),
                "a held arrow committed a placement"
            );
            assert!(state.handle(&key_event(WM_KEYDOWN, vk, false)));
            state.picker = None;
            assert!(state.handle(&key_event(WM_KEYDOWN, vk, true)));
            assert!(state.handle(&key_event(WM_KEYUP, vk, false)));
            assert_eq!(
                actions.borrow().as_slice(),
                &[Shortcut::PickerPlace(direction)]
            );
        }
        state.picker = Some(PickerStage::Placement);
        assert!(state.handle(&key_event(WM_KEYDOWN, 0x1b, false)));
        state.picker = None;
        assert!(state.handle(&key_event(WM_KEYDOWN, 0x1b, true)));
        assert!(state.handle(&key_event(WM_KEYUP, 0x1b, false)));
        assert_eq!(actions.borrow().last(), Some(&Shortcut::PickerCancel));
        state.picker = Some(PickerStage::Placement);
        assert!(!state.handle(&enter(WM_KEYDOWN, false)));
        state.picker = None;
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        assert!(state.handle(&key_event(WM_CHAR, 0x0d, false)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert!(
            input.try_recv().is_err(),
            "picker keys reached the terminal"
        );
    }

    #[test]
    fn locking_a_pane_releases_the_held_key_before_lock_and_swallows_its_remaining_repeats() {
        let _keys = unmodified_keyboard();
        let lab = Session::start(Source::Demo);
        let (sender, mut pending) = mpsc::unbounded_channel();
        let locked = std::rc::Rc::new(std::cell::Cell::new(false));
        with_input_mut(|slot| {
            *slot = Some(State {
                target: Some(Target {
                    sender: sender.clone(),
                    frames: lab.frames.clone(),
                }),
                read_only: Some(locked.clone()),
                pressed: HashMap::from([(
                    KeySlot::Virtual(0x58),
                    HeldKey {
                        vk: 0x58,
                        key: KeyCode::Char('x'),
                        mirrored: false,
                        details: Some(KeyDetails {
                            base: Some('x'),
                            ..KeyDetails::default()
                        }),
                    },
                )]),
                surrogate: Some(0xd800),
                ..State::new(|_| {})
            })
        });
        KeyboardBridge::set_read_only(&sender, &locked, true);
        assert!(matches!(
            pending.try_recv().unwrap(),
            Command::DetailedKey {
                key: KeyCode::Char('x'),
                down: false,
                repeat: false,
                ..
            }
        ));
        assert!(matches!(
            pending.try_recv().unwrap(),
            Command::SetReadOnly(true)
        ));
        KeyboardBridge::set_read_only(&sender, &locked, false);
        assert!(matches!(
            pending.try_recv().unwrap(),
            Command::SetReadOnly(false)
        ));
        with_input_mut(|slot| {
            let mut state = slot.take().unwrap();
            assert!(state.surrogate.is_none());
            assert!(state.handle(&MSG {
                message: WM_KEYDOWN,
                wParam: WPARAM(0x58),
                lParam: LPARAM(1 << 30),
                ..Default::default()
            }));
            assert!(state.handle(&MSG {
                message: WM_KEYUP,
                wParam: WPARAM(0x58),
                ..Default::default()
            }));
            assert!(pending.try_recv().is_err());
            assert!(state.handle(&MSG {
                message: WM_CHAR,
                wParam: WPARAM('x' as usize),
                ..Default::default()
            }));
            assert!(matches!(pending.try_recv().unwrap(), Command::Text(s) if s == "x"));
        });
    }

    #[test]
    fn session_navigation_uses_only_unmodified_keys_in_the_search_box() {
        let field = SearchField::Sessions(17, 3, 5);
        for (vk, key) in [
            (0x26, SessionSearchKey::Previous),
            (0x28, SessionSearchKey::Next),
            (0x21, SessionSearchKey::PageUp),
            (0x22, SessionSearchKey::PageDown),
            (0x1b, SessionSearchKey::ClearSelection),
            (0x0d, SessionSearchKey::Attach),
        ] {
            let shortcut = |mods| field.shortcut(FocusedField::Primary, vk, mods);
            assert_eq!(
                shortcut(KeyModifiers::NONE),
                Some(Shortcut::SessionSearch(17, 3, 5, key))
            );
            assert_eq!(shortcut(KeyModifiers::SHIFT), None);
            assert_eq!(shortcut(KeyModifiers::CTRL), None);
        }
        for vk in [0x23, 0x24, 0x25, 0x27] {
            assert_eq!(
                field.shortcut(FocusedField::Primary, vk, KeyModifiers::NONE),
                None
            );
        }
    }

    #[test]
    fn remote_session_search_keeps_native_input_local_and_submits_only_from_its_text_field() {
        let _keys = unmodified_keyboard();
        let _window = WindowScope::default().enter();
        window::activated(true);
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            search_field: Some(SearchField::Sessions(17, 3, 5)),
            ..State::new(move |s| observed.borrow_mut().push(s))
        };
        let key = |message, vk, scan: u32, repeat: bool| MSG {
            message,
            wParam: WPARAM(vk),
            lParam: LPARAM(((scan << 16) | ((repeat as u32) << 30)) as isize),
            ..Default::default()
        };
        // Enter on a native Attach or Refresh button belongs to the button.
        assert!(!state.handle(&key(WM_KEYDOWN, 0x0d, 0x1c, false)));
        assert!(!state.handle(&key(WM_KEYUP, 0x0d, 0x1c, false)));
        assert!(actions.borrow().is_empty());
        state.focused_field = Some(FocusedField::Primary);
        assert!(!state.handle(&key(WM_KEYDOWN, 0x58, 0x2d, false)));
        assert!(!state.handle(&key(WM_CHAR, 'x' as usize, 0x2d, false)));
        assert!(!state.handle(&key(WM_KEYUP, 0x58, 0x2d, false)));
        assert!(state.handle(&key(WM_KEYDOWN, 0x0d, 0x1c, false)));
        // The application can attach and retarget its terminal before this key's repeat/release.
        state.search_field = None;
        state.focused_field = None;
        assert!(state.handle(&key(WM_KEYDOWN, 0x0d, 0x1c, true)));
        assert!(state.handle(&key(WM_CHAR, 0x0d, 0x1c, false)));
        assert!(state.handle(&key(WM_KEYUP, 0x0d, 0x1c, false)));
        assert!(!state.handle(&key(WM_CHAR, 0x0d, 0x1c, false)));
        assert_eq!(
            &*actions.borrow(),
            &[Shortcut::SessionSearch(17, 3, 5, SessionSearchKey::Attach)]
        );
        assert!(input.try_recv().is_err());
        assert!(state.handle(&key(WM_KEYDOWN, 0x0d, 0x1c, false))); // a fresh terminal Enter
        assert!(matches!(
            input.try_recv().unwrap(),
            Command::Key { down: true, .. }
        ));
    }

    #[test]
    fn a_canvas_click_releases_comparison_search_but_not_the_session_browser() {
        let _window = WindowScope::default().enter();
        window::activated(true);
        for field in [SearchField::LogComparison(7), SearchField::FileChanges(8)] {
            let mut state = State {
                drawer_focused: true,
                search_field: Some(field),
                focused_field: Some(FocusedField::Primary),
                ..State::new(|_| {})
            };
            assert!(!state.terminal_focused());
            assert!(state.set_drawer_focus(false));
            assert!(state.terminal_focused());
            assert!(!state.search_field_owns_keys());
            // A deferred WinUI focus callback can arrive after the first click.
            state.focused_field = Some(FocusedField::Primary);
            assert!(state.set_drawer_focus(false));
            assert!(state.terminal_focused());
        }
        let mut browser = State {
            search_field: Some(SearchField::Sessions(1, 1, 1)),
            focused_field: Some(FocusedField::Primary),
            ..State::new(|_| {})
        };
        assert!(!browser.set_drawer_focus(false));
        assert!(browser.search_field_owns_keys());
        assert_eq!(browser.focused_field, Some(FocusedField::Primary));
    }

    #[test]
    fn log_navigation_fields_only_submit_their_own_unmodified_enter() {
        use FocusedField::*;
        let log = SearchField::HealthLog(3);
        let comparison = SearchField::LogComparison(8);
        for (view, field, expected) in [
            (log, Line, Shortcut::SubmitHealthLog(3, LogNavigation::Line)),
            (log, Time, Shortcut::SubmitHealthLog(3, LogNavigation::Time)),
            (comparison, Primary, Shortcut::SubmitLogComparison(8, false)),
            (comparison, Grouping, Shortcut::SubmitLogComparison(8, true)),
        ] {
            assert_eq!(
                view.shortcut(field, 0x0d, KeyModifiers::NONE),
                Some(expected)
            );
            assert_eq!(view.shortcut(field, 0x0d, KeyModifiers::SHIFT), None);
            assert_eq!(view.shortcut(field, 0x0d, KeyModifiers::CTRL), None);
            assert_eq!(view.shortcut(field, 0x1b, KeyModifiers::NONE), None);
        }
        assert_eq!(log.shortcut(Grouping, 0x0d, KeyModifiers::NONE), None);
        assert_eq!(comparison.shortcut(Line, 0x0d, KeyModifiers::NONE), None);
    }

    #[test]
    fn log_enter_is_scoped_to_the_focused_document_and_held_keys_are_local() {
        let _keys = unmodified_keyboard();
        let _window = WindowScope::default().enter();
        window::activated(true);
        let field = SearchField::HealthLog(42);
        assert_eq!(
            field.shortcut(FocusedField::Primary, 0x0d, KeyModifiers::SHIFT),
            Some(Shortcut::SubmitHealthLog(
                42,
                LogNavigation::Find { previous: true }
            ))
        );
        assert_eq!(
            field.shortcut(FocusedField::Primary, 0x0d, KeyModifiers::CTRL),
            None
        );
        assert_eq!(
            field.shortcut(FocusedField::Primary, 0x1b, KeyModifiers::NONE),
            None
        );
        assert_eq!(
            SearchField::HealthInventory.shortcut(FocusedField::Primary, 0x0d, KeyModifiers::NONE),
            None
        );
        let pane = Session::start(Source::Demo);
        let (sender, mut terminal) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            search_field: Some(field),
            focused_field: Some(FocusedField::Primary),
            ..State::new(move |s| observed.borrow_mut().push(s))
        };
        let enter = |message, repeat: bool| MSG {
            message,
            wParam: WPARAM(0x0d),
            lParam: LPARAM((0x1c << 16) | ((repeat as isize) << 30)),
            ..Default::default()
        };
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        state.focused_field = None;
        state.search_field = None;
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        assert!(state.handle(&enter(WM_CHAR, false)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert_eq!(
            &*actions.borrow(),
            &[Shortcut::SubmitHealthLog(
                42,
                LogNavigation::Find { previous: false }
            )]
        );
        assert!(terminal.try_recv().is_err());
    }

    #[test]
    fn focused_triage_search_owns_enter_escape_and_remapped_navigation_through_release() {
        let _window = WindowScope::default().enter();
        let _keys = unmodified_keyboard();
        window::activated(true);
        let field = SearchField::TriageSearch(61);
        assert_eq!(
            field.shortcut(FocusedField::Primary, 13, KeyModifiers::SHIFT),
            Some(Shortcut::StepTriageSearch(61, false))
        );
        assert_eq!(
            field.shortcut(FocusedField::Primary, 13, KeyModifiers::CTRL),
            None
        );
        assert_eq!(
            field.shortcut(FocusedField::Primary, 27, KeyModifiers::SHIFT),
            None
        );
        let pane = Session::start(Source::Demo);
        let (sender, mut terminal) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            ..State::new(move |s| observed.borrow_mut().push(s))
        };
        let mut bindings = Shortcuts::default();
        bindings
            .set(Action::FindNext, Some("F2".parse().unwrap()))
            .unwrap();
        bindings
            .set(Action::FindPrevious, Some("F10".parse().unwrap()))
            .unwrap();
        state.keymap = bindings.keymap().unwrap();
        for (key, scan) in [(0x0d, 0x1c), (0x71, 0x3c), (0x79, 0x44), (0x1b, 1)] {
            let (down, up) = if key == 0x79 {
                (WM_SYSKEYDOWN, WM_SYSKEYUP)
            } else {
                (WM_KEYDOWN, WM_KEYUP)
            };
            state.search_field = Some(field);
            state.focused_field = Some(FocusedField::Primary);
            let event = |message, repeat: bool| MSG {
                message,
                wParam: WPARAM(key),
                lParam: LPARAM((scan << 16) | ((repeat as isize) << 30)),
                ..Default::default()
            };
            assert!(state.handle(&event(down, false)));
            state.search_field = None;
            state.focused_field = None;
            assert!(state.handle(&event(down, true)));
            if key == 0x0d || key == 0x1b {
                assert!(state.handle(&event(WM_CHAR, false)));
            }
            assert!(state.handle(&event(up, false)));
        }
        assert_eq!(
            &*actions.borrow(),
            &[
                Shortcut::StepTriageSearch(61, true),
                Shortcut::StepTriageSearch(61, true),
                Shortcut::StepTriageSearch(61, false),
                Shortcut::CloseTriageSearch(61),
            ]
        );
        assert!(terminal.try_recv().is_err());
    }

    #[test]
    fn only_focused_sftp_preview_fields_submit_enter_in_native_dialogs() {
        let _keys = unmodified_keyboard();
        let _window = WindowScope::default().enter();
        window::activated(true);
        let pane = Session::start(Source::Demo);
        let (sender, mut terminal) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            modal: true,
            focused_field: Some(FocusedField::Primary),
            search_field: Some(SearchField::Files(17, 3, 5)),
            ..State::new(move |s| observed.borrow_mut().push(s))
        };
        let enter = |message, repeat: bool| MSG {
            message,
            wParam: WPARAM(0x0d),
            lParam: LPARAM((0x1c << 16) | ((repeat as isize) << 30)),
            ..Default::default()
        };
        assert!(!state.handle(&enter(WM_KEYDOWN, false)));
        let text = SearchField::FilePreview(17, 3, 8);
        assert_eq!(
            text.shortcut(FocusedField::Primary, 0x0d, KeyModifiers::SHIFT),
            Some(Shortcut::StepFilePreview(17, 3, 8, false))
        );
        assert_eq!(
            text.shortcut(FocusedField::Line, 0x0d, KeyModifiers::NONE),
            None
        );
        state.search_field = Some(text);
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        assert!(state.handle(&enter(WM_CHAR, false)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert_eq!(
            &*actions.borrow(),
            &[Shortcut::StepFilePreview(17, 3, 8, true)]
        );
        actions.borrow_mut().clear();
        let changes = SearchField::FileChanges(42);
        assert_eq!(
            changes.shortcut(FocusedField::Primary, 0x0d, KeyModifiers::SHIFT),
            Some(Shortcut::StepFileChanges(42, false))
        );
        assert_eq!(
            changes.shortcut(FocusedField::Primary, 0x0d, KeyModifiers::CTRL),
            None
        );
        assert_eq!(
            changes.shortcut(FocusedField::Line, 0x0d, KeyModifiers::NONE),
            None
        );
        state.search_field = Some(changes);
        state.focused_field = None;
        assert!(!state.handle(&enter(WM_KEYDOWN, false)));
        state.focused_field = Some(FocusedField::Primary);
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        assert!(state.handle(&enter(WM_CHAR, false)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert_eq!(&*actions.borrow(), &[Shortcut::StepFileChanges(42, true)]);
        actions.borrow_mut().clear();
        let preview = SearchField::FileLog(17, 3, 9);
        assert_eq!(
            preview.shortcut(FocusedField::Primary, 0x0d, KeyModifiers::SHIFT),
            Some(Shortcut::SubmitFileLog(
                17,
                3,
                9,
                LogNavigation::Find { previous: true }
            ))
        );
        state.search_field = Some(preview);
        state.focused_field = None;
        assert!(!state.handle(&enter(WM_KEYDOWN, false)));
        state.focused_field = Some(FocusedField::Line);
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        assert!(state.handle(&enter(WM_CHAR, false)));
        state.modal = false;
        state.search_field = None;
        state.focused_field = None;
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert_eq!(
            &*actions.borrow(),
            &[Shortcut::SubmitFileLog(17, 3, 9, LogNavigation::Line)]
        );
        assert!(terminal.try_recv().is_err());
    }

    #[test]
    fn sftp_search_enter_and_escape_stay_local_through_repeat_and_release() {
        let _keys = unmodified_keyboard();
        let _window = WindowScope::default().enter();
        window::activated(true);
        let pane = Session::start(Source::Demo);
        let (sender, mut terminal) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: pane.frames.clone(),
            }),
            drawer_focused: true,
            search_field: Some(SearchField::Files(17, 3, 5)),
            ..State::new(move |s| observed.borrow_mut().push(s))
        };
        let key = |message, vk, scan: u32, repeat: bool| MSG {
            message,
            wParam: WPARAM(vk),
            lParam: LPARAM(((scan << 16) | ((repeat as u32) << 30)) as isize),
            ..Default::default()
        };
        // A focused native row button still handles Enter.
        assert!(!state.handle(&key(WM_KEYDOWN, 0x0d, 0x1c, false)));
        assert!(!state.handle(&key(WM_KEYUP, 0x0d, 0x1c, false)));
        state.focused_field = Some(FocusedField::Primary);
        assert!(state.handle(&key(WM_KEYDOWN, 0x0d, 0x1c, false)));
        assert!(state.handle(&key(WM_KEYDOWN, 0x0d, 0x1c, true)));
        assert!(state.handle(&key(WM_KEYUP, 0x0d, 0x1c, false)));
        assert!(state.handle(&key(WM_KEYDOWN, 0x1b, 0x01, false)));
        assert!(state.set_drawer_focus(false));
        assert!(state.focused_field.is_none());
        assert!(matches!(terminal.try_recv().unwrap(), Command::Focus(true)));
        state.search_field = None;
        assert!(state.handle(&key(WM_KEYDOWN, 0x1b, 0x01, true)));
        assert!(state.handle(&key(WM_KEYUP, 0x1b, 0x01, false)));
        assert!(!state.handle(&key(WM_CHAR, 0x1b, 0x01, false)));
        assert_eq!(
            *actions.borrow(),
            [
                Shortcut::SubmitFileSearch(17, 3, 5),
                Shortcut::CloseFileSearch(17, 3, 5),
                Shortcut::DrawerFocusChanged,
            ]
        );
        assert!(terminal.try_recv().is_err());
        assert!(state.handle(&key(WM_KEYDOWN, 0x1b, 0x01, false)));
        assert!(matches!(
            terminal.try_recv().unwrap(),
            Command::Key { down: true, .. }
        ));
    }

    #[test]
    fn dismissing_a_modal_restores_focus_to_a_reattached_terminal() {
        let _guard = WindowScope::default().enter();
        window::activated(true);
        let pane = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let mut state = State::new(|_| {});
        assert!(state.set_modal(true));
        state.retarget(Some(Target {
            sender,
            frames: pane.frames.clone(),
        }));
        assert!(matches!(input.try_recv(), Ok(Command::Focus(false))));
        assert!(state.set_modal(false));
        assert!(matches!(input.try_recv(), Ok(Command::Focus(true))));
        assert!(!state.set_modal(false));
        assert!(input.try_recv().is_err());

        // Standalone dialogs keep the target attached. Closing one must
        // still respect a drawer that now owns keyboard focus.
        assert!(state.set_modal(true));
        assert!(matches!(input.try_recv(), Ok(Command::Focus(false))));
        state.drawer_focused = true;
        assert!(state.set_modal(false));
        assert!(matches!(input.try_recv(), Ok(Command::Focus(false))));
        assert!(state.set_drawer_focus(false));
        assert!(matches!(input.try_recv(), Ok(Command::Focus(true))));
    }

    #[test]
    fn drawer_focus_keeps_native_activation_local_and_preserves_global_shortcuts() {
        let _keys = unmodified_keyboard();
        let _guard = WindowScope::default().enter();
        window::activated(true);
        let lab = Session::start(Source::Demo);
        let (sender, mut input) = mpsc::unbounded_channel();
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        let mut shortcuts = Shortcuts::default();
        shortcuts
            .set(Action::CommandPalette, Some("F7".parse().unwrap()))
            .unwrap();
        let mut state = State {
            target: Some(Target {
                sender,
                frames: lab.frames.clone(),
            }),
            keymap: shortcuts.keymap().unwrap(),
            ..State::new(move |action| observed.borrow_mut().push(action))
        };
        let key = |message, vk, scan: usize| MSG {
            message,
            wParam: WPARAM(vk),
            lParam: LPARAM((scan << 16) as isize),
            ..Default::default()
        };
        assert!(state.handle(&key(WM_KEYDOWN, 0x25, 0)));
        assert!(matches!(
            input.try_recv().unwrap(),
            Command::Key { down: true, .. }
        ));
        assert!(state.set_drawer_focus(true));
        assert!(matches!(
            input.try_recv().unwrap(),
            Command::Key { down: false, .. }
        ));
        assert!(matches!(input.try_recv().unwrap(), Command::Focus(false)));
        assert!(state.handle(&key(WM_KEYUP, 0x25, 0)));
        assert!(!state.handle(&key(WM_KEYDOWN, 0x20, 0x39)));
        assert!(state.set_drawer_focus(false));
        assert!(matches!(input.try_recv().unwrap(), Command::Focus(true)));
        assert!(!state.handle(&key(WM_KEYUP, 0x20, 0x39)));
        assert!(!state.handle(&key(WM_CHAR, 0x20, 0x39)));
        assert!(input.try_recv().is_err());
        assert!(state.handle(&key(WM_KEYDOWN, 0x20, 0x39)));
        assert!(matches!(
            input.try_recv().unwrap(),
            Command::Key { down: true, .. }
        ));
        assert!(state.handle(&key(WM_KEYUP, 0x20, 0x39)));
        assert!(matches!(
            input.try_recv().unwrap(),
            Command::Key { down: false, .. }
        ));
        assert!(state.set_drawer_focus(true));
        assert!(matches!(input.try_recv().unwrap(), Command::Focus(false)));
        for message in [WM_KEYDOWN, WM_CHAR, WM_KEYUP] {
            assert!(!state.handle(&key(message, 0x34, 5)));
        }
        assert!(input.try_recv().is_err());
        assert!(state.handle(&key(WM_KEYDOWN, 0x76, 0)));
        assert!(actions.borrow().contains(&Shortcut::CommandPalette));
    }

    #[test]
    fn switching_tabs_releases_held_keys_to_the_old_session_and_forms_receive_native_input() {
        let _keys = unmodified_keyboard();
        let _guard = WindowScope::default().enter();
        window::activated(true);
        let lab = Session::start(Source::Demo);
        let (old, mut old_input) = mpsc::unbounded_channel();
        let (new, mut new_input) = mpsc::unbounded_channel();
        let mut state = State {
            target: Some(Target {
                sender: old,
                frames: lab.frames.clone(),
            }),
            pressed: HashMap::from([(
                KeySlot::Virtual(0x58),
                HeldKey {
                    vk: 0x58,
                    key: KeyCode::Char('x'),
                    mirrored: false,
                    details: None,
                },
            )]),
            surrogate: Some(0xd800),
            ..State::new(|_| {})
        };
        state.retarget(Some(Target {
            sender: new,
            frames: lab.frames.clone(),
        }));
        assert!(matches!(
            old_input.try_recv().unwrap(),
            Command::Key {
                key: KeyCode::Char('x'),
                down: false,
                repeat: false,
                ..
            }
        ));
        assert!(matches!(
            old_input.try_recv().unwrap(),
            Command::Focus(false)
        ));
        assert!(matches!(
            new_input.try_recv().unwrap(),
            Command::Focus(true)
        ));
        assert!(state.pressed.is_empty());
        assert!(state.surrogate.is_none());
        state.search = true;
        assert!(!state.handle(&MSG {
            message: WM_CHAR,
            wParam: WPARAM('q' as usize),
            ..Default::default()
        }));
        assert!(!state.handle(&MSG {
            message: WM_KEYDOWN,
            wParam: WPARAM(0x41),
            ..Default::default()
        }));
        assert!(
            new_input.try_recv().is_err(),
            "find text must stay in the native textbox"
        );
        state.search = false;
        state.picker = Some(PickerStage::TextSearch);
        let actions = std::rc::Rc::new(RefCell::new(Vec::new()));
        let observed = actions.clone();
        state.shortcut = Box::new(move |action| observed.borrow_mut().push(action));
        let down = |message, repeat| MSG {
            message,
            wParam: WPARAM(VK_DOWN.0 as usize),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        // Opening the picker calls release_keys while Alt+Shift+Down is held.
        state.held_resize = Some(HeldResize {
            key: KeySlot::Virtual(VK_DOWN.0.into()),
            repeat: Some((KeyModifiers::ALT | KeyModifiers::SHIFT, Direction::Down)),
        });
        state.release_keys();
        assert!(state.handle(&down(WM_KEYDOWN, true)));
        assert!(state.handle(&down(WM_KEYUP, false)));
        assert!(
            actions.borrow().is_empty(),
            "resize repeat moved the picker"
        );
        assert!(state.handle(&down(WM_KEYDOWN, false)));
        assert!(state.handle(&down(WM_KEYUP, false)));
        assert_eq!(actions.borrow().as_slice(), &[Shortcut::PickerMove(1)]);
        actions.borrow_mut().clear();
        for (message, repeat) in [(WM_KEYDOWN, false), (WM_KEYDOWN, true), (WM_KEYUP, false)] {
            assert!(state.handle(&MSG {
                wParam: WPARAM(0x74),
                ..down(message, repeat)
            }));
        }
        assert_eq!(actions.borrow().as_slice(), &[Shortcut::PickerTextRefresh]);
        actions.borrow_mut().clear();
        for (message, repeat) in [(WM_KEYDOWN, false), (WM_KEYDOWN, true), (WM_KEYUP, false)] {
            assert!(state.handle(&MSG {
                wParam: WPARAM(0x77),
                ..down(message, repeat)
            }));
        }
        assert_eq!(actions.borrow().as_slice(), &[Shortcut::PickerTextOrder]);
        actions.borrow_mut().clear();
        for (message, repeat) in [(WM_KEYDOWN, false), (WM_KEYDOWN, true), (WM_KEYUP, false)] {
            assert!(state.handle(&MSG {
                wParam: WPARAM(0x73),
                ..down(message, repeat)
            }));
        }
        assert_eq!(actions.borrow().as_slice(), &[Shortcut::PickerTextContext]);
        actions.borrow_mut().clear();
        state.picker = Some(PickerStage::Bookmarks);
        for (message, repeat) in [(WM_KEYDOWN, false), (WM_KEYDOWN, true), (WM_KEYUP, false)] {
            assert!(state.handle(&MSG {
                wParam: WPARAM(0x74),
                ..down(message, repeat)
            }));
        }
        assert_eq!(
            actions.borrow().as_slice(),
            &[Shortcut::PickerRefreshBookmarks]
        );
        state.picker = Some(PickerStage::TextSearch);
        actions.borrow_mut().clear();
        for (message, repeat) in [(WM_KEYDOWN, false), (WM_KEYDOWN, true), (WM_KEYUP, false)] {
            assert!(state.handle(&MSG {
                wParam: WPARAM(0x72),
                ..down(message, repeat)
            }));
        }
        assert_eq!(
            actions.borrow().as_slice(),
            &[Shortcut::PickerTextStep { previous: false }]
        );
        assert!(!state.handle(&MSG {
            message: WM_CHAR,
            wParam: WPARAM('q' as usize),
            ..Default::default()
        }));
        let enter = |message, repeat| MSG {
            message,
            wParam: WPARAM(VK_RETURN.0 as usize),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        assert!(state.handle(&enter(WM_KEYDOWN, false)));
        state.picker = None;
        assert!(state.handle(&enter(WM_KEYDOWN, true)));
        assert!(state.handle(&enter(WM_KEYUP, false)));
        assert!(
            new_input.try_recv().is_err(),
            "picker input reached the shell"
        );
        state.local_mode = Some(LocalMode::Hints);
        let toggles = std::rc::Rc::new(RefCell::new(Vec::new()));
        let got = toggles.clone();
        state.shortcut = Box::new(move |event| got.borrow_mut().push(event));
        for (message, repeat) in [
            (WM_KEYDOWN, false),
            (WM_CHAR, false),
            (WM_KEYDOWN, true),
            (WM_KEYUP, false),
        ] {
            assert!(state.handle(&MSG {
                message,
                wParam: WPARAM(0x20),
                lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
                ..Default::default()
            }));
        }
        assert!(matches!(
            toggles.borrow().as_slice(),
            [Shortcut::HintKey(0x20, _)]
        ));
        toggles.borrow_mut().clear();
        for (message, repeat) in [(WM_KEYDOWN, false), (WM_KEYDOWN, true), (WM_KEYUP, false)] {
            assert!(state.handle(&MSG {
                message,
                wParam: WPARAM(0x71),
                lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
                ..Default::default()
            }));
        }
        assert!(matches!(
            toggles.borrow().as_slice(),
            [Shortcut::HintKey(0x71, _)]
        ));
        let hint = |msg, repeat| MSG {
            message: msg,
            wParam: WPARAM(b'C' as usize),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        assert!(state.handle(&hint(WM_KEYDOWN, false)));
        assert!(state.handle(&hint(WM_CHAR, false)));
        state.local_mode = None;
        assert!(state.handle(&hint(WM_KEYDOWN, true)));
        assert!(state.handle(&hint(WM_KEYUP, false)));
        assert!(
            new_input.try_recv().is_err(),
            "a hint key reached the terminal after dismissal"
        );
        state.local_mode = Some(LocalMode::Copy);
        let moves = std::rc::Rc::new(RefCell::new(Vec::new()));
        let got = moves.clone();
        state.shortcut = Box::new(move |event| got.borrow_mut().push(event));
        let key = |msg, vk, repeat| MSG {
            message: msg,
            wParam: WPARAM(vk),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        // Held in the shell when the user entered copy mode. Neither a known
        // inherited key nor an orphan repeat can start a movement here.
        state.local_held.insert(KeySlot::Virtual(0x26), false);
        for event in [
            key(WM_KEYDOWN, 0x26, true),
            key(WM_KEYUP, 0x26, false),
            key(WM_KEYDOWN, 0x26, true),
            key(WM_KEYDOWN, 0x26, false),
            key(WM_KEYDOWN, 0x26, true),
            key(WM_KEYUP, 0x26, false),
            key(WM_KEYDOWN, 0x53, false),
            key(WM_CHAR, 0x73, false),
            key(WM_KEYDOWN, 0x53, true),
            key(WM_CHAR, 0x73, true),
            key(WM_KEYUP, 0x53, false),
            key(WM_CHAR, 0x71, false),
            key(WM_KEYDOWN, 0x1b, false),
        ] {
            assert!(state.handle(&event));
        }
        // Escape and a new shortcut may already be in the Windows message queue
        // before the component has processed the copy-mode dismissal.
        let mut shortcuts = Shortcuts::default();
        shortcuts
            .set(Action::CommandPalette, Some("F7".parse().unwrap()))
            .unwrap();
        state.keymap = shortcuts.keymap().unwrap();
        assert!(state.handle(&key(WM_KEYDOWN, 0x1b, true)));
        assert!(state.handle(&key(WM_CHAR, 0x1b, false)));
        assert!(state.handle(&key(WM_KEYUP, 0x1b, false)));
        assert!(state.handle(&key(WM_KEYDOWN, 0x76, false)));
        assert!(state.handle(&key(WM_KEYUP, 0x76, false)));
        use w11term::copy_mode::CopyKey;
        assert_eq!(
            *moves.borrow(),
            [
                Shortcut::CopyKey(CopyKey::Up),
                Shortcut::CopyKey(CopyKey::Up),
                Shortcut::CopyKey(CopyKey::SaveText),
                Shortcut::CopyKey(CopyKey::Cancel),
                Shortcut::CommandPalette,
            ]
        );
        assert!(
            new_input.try_recv().is_err(),
            "copy mode or its closing key release reached the shell"
        );
        state.picker = None;
        state.game_mode = true;
        let key_message = |message, repeat| MSG {
            message,
            wParam: WPARAM(0x2e),
            lParam: LPARAM(if repeat { 1 << 30 } else { 0 }),
            ..Default::default()
        };
        assert!(state.handle(&key_message(WM_KEYDOWN, false)));
        for _ in 0..5 {
            assert!(state.handle(&key_message(WM_KEYDOWN, true)));
        }
        assert!(state.handle(&key_message(WM_KEYUP, false)));
        assert!(matches!(
            new_input.try_recv().unwrap(),
            Command::Key {
                key: KeyCode::Delete,
                down: true,
                repeat: false,
                ..
            }
        ));
        assert!(matches!(
            new_input.try_recv().unwrap(),
            Command::Key {
                key: KeyCode::Delete,
                down: false,
                repeat: false,
                ..
            }
        ));
        assert!(
            new_input.try_recv().is_err(),
            "game-mode repeats leaked to SSH"
        );
        state.game_mode = false;
        state.handle(&key_message(WM_KEYDOWN, false));
        state.handle(&key_message(WM_KEYDOWN, true));
        state.handle(&key_message(WM_KEYUP, false));
        assert!(matches!(
            new_input.try_recv().unwrap(),
            Command::Key {
                down: true,
                repeat: false,
                ..
            }
        ));
        assert!(matches!(
            new_input.try_recv().unwrap(),
            Command::Key {
                down: true,
                repeat: true,
                ..
            }
        ));
        assert!(matches!(
            new_input.try_recv().unwrap(),
            Command::Key {
                down: false,
                repeat: false,
                ..
            }
        ));
        state.retarget(None);
        assert!(matches!(
            new_input.try_recv().unwrap(),
            Command::Focus(false)
        ));
        assert!(!state.handle(&MSG {
            message: WM_CHAR,
            wParam: WPARAM('a' as usize),
            ..Default::default()
        }));
        assert!(new_input.try_recv().is_err());
    }
}
