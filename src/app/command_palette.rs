use super::*;
use diagnostics::DeploymentInput;
use file_drawer::DocumentView;
use file_drawer::folder_picker::{FolderSource, Scope as SftpFolderScope};
use host_groups::WindowRunScope;
use w11term::diagnostic_text::approval_multiline_text;
use w11term::shortcuts::BINDINGS;
use w11term::terminal::{BookmarkKey, BookmarkScreen, ScrollbackView};

mod check_sets;
pub(super) mod drop_down;
mod highlight;
mod pins;
mod profile_details;
mod recent;
mod saved_text;
pub(super) mod scrollback_position;
pub(super) mod tab_position;
pub(super) mod title_bar;
pub(super) use pins::PinnedActions;
pub(super) use recent::RecentActions;
pub(super) use w11term::search::query;

pub(super) const FIND_TAB_LABEL: &str = "Find tab…";
pub(super) const FIND_WINDOW_LABEL: &str = "Find window…";
pub(super) const FIND_CLOSED_TAB_LABEL: &str = "Recently closed tabs…";
pub(super) const FIND_COMMAND_HISTORY_LABEL: &str = "Find command history…";
pub(super) const FIND_RUNNING_COMMANDS_LABEL: &str = "Find running commands…";
pub(super) const FIND_BOOKMARK_LABEL: &str = "Find scrollback bookmark…";
pub(super) const FIND_WINDOW_BOOKMARKS_LABEL: &str = "Find bookmarks across panes…";
const RUN_SAVED_SFTP_SEARCH_LABEL: &str = "Run saved SFTP search…";
pub(super) const FIND_SAVED_MANUAL_LABEL: &str = "Find saved manual…";
const FIND_SAVED_DIAGNOSTIC_LABEL: &str = "Find saved diagnostic…";
const FIND_SAVED_LOG_BOOKMARK_LABEL: &str = "Find saved log bookmark…";
const COMPARE_DIAGNOSTIC_HISTORY_LABEL: &str = "Compare from Diagnostics history…";
const FIND_SAVED_COMMAND_LABEL: &str = "Find saved command…";
pub(super) const FIND_PROFILE_LABEL: &str = "Find profile…";
pub(super) const WINDOW_PROFILE_LABEL: &str = "Open profile in new window…";
pub(super) const SPLIT_RIGHT_PROFILE_LABEL: &str = "Find profile to split right…";
pub(super) const SPLIT_BELOW_PROFILE_LABEL: &str = "Find profile to split below…";
const PROFILE_SEPARATOR: &str = " · ";
pub(super) const MANUAL_SEPARATOR: &str = " · ";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileDestination {
    Tab,
    Window,
    WindowsShortcut,
    Split { axis: Axis, origin: TabId },
    Jump { origin: TabId },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SavedCommandTarget {
    Pane(Option<clipboard_paste::Origin>),
    Group(TabId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkScope {
    Pane(clipboard_paste::Origin, BookmarkScreen),
    Window,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Search {
    Window,
    DropDownHeight,
    ScrollbackPosition(clipboard_paste::Origin, ScrollbackView),
    TitleBar,
    TabPosition(TabId),
    Tabs,
    Windows,
    Workspaces,
    PaneLayouts,
    ClosedTabs,
    ReviewedDrafts,
    Alerts,
    RecentAddresses,
    ClosedPanes,
    CommandHistory,
    RunningCommands,
    Profiles(ProfileDestination),
    SavedCommands(SavedCommandTarget),
    GroupRecent(TabId),
    GroupRuns(TabId),
    WindowGroupRuns(WindowRunScope),
    Bookmarks(BookmarkScope),
    SftpFolders(clipboard_paste::Origin, SftpFolderScope),
    SavedSftpSearches(clipboard_paste::Origin),
    SavedManuals,
    SavedDiagnostics,
    SavedLogBookmarks,
    CompareDiagnosticHistory,
    DeploymentInput(TabId, u64, DeploymentInput),
}

impl Search {
    pub(super) fn is_profiles(self) -> bool {
        matches!(self, Self::Profiles(_))
    }

    pub(super) fn searches_diagnostics_history(self) -> bool {
        matches!(
            self,
            Self::SavedDiagnostics | Self::CompareDiagnosticHistory | Self::DeploymentInput(..)
        )
    }

    pub(super) fn supports_search_syntax(self) -> bool {
        matches!(
            self,
            Self::Window
                | Self::Tabs
                | Self::Windows
                | Self::Workspaces
                | Self::PaneLayouts
                | Self::ClosedTabs
                | Self::ReviewedDrafts
                | Self::Alerts
                | Self::RecentAddresses
                | Self::ClosedPanes
                | Self::CommandHistory
                | Self::Bookmarks(..)
                | Self::SftpFolders(..)
                | Self::SavedSftpSearches(_)
                | Self::SavedManuals
                | Self::SavedLogBookmarks
                | Self::SavedCommands(_)
                | Self::Profiles(_)
        ) || self.searches_diagnostics_history()
            || self.fuzzy_search_label().is_some()
    }

    pub(super) fn fuzzy_search_label(self) -> Option<&'static str> {
        match self {
            Self::RunningCommands => Some("Fuzzy running command search"),
            Self::GroupRecent(_) => Some("Fuzzy recent group command search"),
            Self::GroupRuns(_) | Self::WindowGroupRuns(WindowRunScope::All) => {
                Some("Fuzzy group run search")
            }
            Self::WindowGroupRuns(WindowRunScope::ArmedOutputAlerts) => {
                Some("Fuzzy armed output alert search")
            }
            _ => None,
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::Window => "Search commands",
            Self::DropDownHeight => "Drop-down height",
            Self::ScrollbackPosition(..) => "Go to scrollback position",
            Self::TitleBar => "Tab width and title bar",
            Self::TabPosition(_) => "Move tab to position",
            Self::Tabs => "Search tabs",
            Self::Windows => "Search windows",
            Self::Workspaces => "Search workspaces",
            Self::PaneLayouts => "Search pane layouts",
            Self::ClosedTabs => "Search closed tabs",
            Self::ReviewedDrafts => "Search unsaved drafts",
            Self::Alerts => "Search alerts",
            Self::RecentAddresses => "Search recent SSH addresses",
            Self::ClosedPanes => "Search closed panes",
            Self::CommandHistory => "Search commands across panes",
            Self::RunningCommands => "Search running commands",
            Self::Profiles(ProfileDestination::Tab) => "Search profiles",
            Self::Profiles(ProfileDestination::Window) => "Search profiles for a new window",
            Self::Profiles(ProfileDestination::WindowsShortcut) => {
                "Search profiles for a Windows shortcut"
            }
            Self::Profiles(ProfileDestination::Jump { .. }) => {
                "Search SSH profiles for a jump host"
            }
            Self::Profiles(ProfileDestination::Split {
                axis: Axis::Columns,
                ..
            }) => "Search profiles to split right",
            Self::Profiles(ProfileDestination::Split {
                axis: Axis::Rows, ..
            }) => "Search profiles to split below",
            Self::Bookmarks(BookmarkScope::Window) => "Search bookmarks across panes",
            Self::Bookmarks(BookmarkScope::Pane(..)) => "Search scrollback bookmarks",
            Self::SftpFolders(_, SftpFolderScope::Bookmarks) => "Search SFTP bookmarks",
            Self::SftpFolders(_, SftpFolderScope::Visited) => "Search visited SFTP folders",
            Self::SftpFolders(_, SftpFolderScope::RecentFiles) => "Search recent SFTP files",
            Self::SftpFolders(_, SftpFolderScope::RecentLogs) => "Search recent SFTP logs",
            Self::SavedSftpSearches(_) => "Find saved SFTP searches",
            Self::SavedManuals => "Search saved manuals",
            Self::SavedDiagnostics => "Search saved diagnostics",
            Self::SavedLogBookmarks => "Search saved log bookmarks",
            Self::CompareDiagnosticHistory => "Search diagnostic baseline",
            Self::DeploymentInput(_, _, DeploymentInput::EarlierEvidence) => {
                "Search earlier deployment ZIPs"
            }
            Self::DeploymentInput(_, _, DeploymentInput::SettingsPackage) => {
                "Search deployment settings packages"
            }
            Self::SavedCommands(_) => "Search saved commands",
            Self::GroupRecent(_) => "Search recent group commands",
            Self::GroupRuns(_) => "Search group runs",
            Self::WindowGroupRuns(WindowRunScope::All) => "Search group runs across tabs",
            Self::WindowGroupRuns(WindowRunScope::ArmedOutputAlerts) => {
                "Search armed SSH output alerts"
            }
        }
    }

    fn empty(self, query: &str) -> &'static str {
        match self {
            Self::DropDownHeight => "Enter a whole percentage from 25 to 90.",
            Self::ScrollbackPosition(..) => "Enter a position within the range above.",
            Self::TitleBar => "No matching title bar settings",
            Self::TabPosition(_) => "No matching position in this tab’s pinned or unpinned section",
            Self::SavedCommands(_) if query.trim().is_empty() => "Add saved commands in Settings.",
            Self::SavedCommands(_) => "No matching saved commands",
            Self::GroupRecent(_) if query.is_empty() => {
                "Commands submitted in this tab will appear here."
            }
            Self::GroupRecent(_) => "No matching recent commands",
            Self::WindowGroupRuns(WindowRunScope::ArmedOutputAlerts) if query.is_empty() => {
                "No armed SSH output alerts"
            }
            Self::WindowGroupRuns(WindowRunScope::ArmedOutputAlerts) => {
                "No matching armed SSH output alerts"
            }
            Self::GroupRuns(_) | Self::WindowGroupRuns(_) => "No matching group runs",
            Self::Tabs if pane_picker::Here::tabs(query).folder => {
                "No matching tabs in the current folder"
            }
            Self::Tabs if pane_picker::Here::tabs(query).login => {
                "No matching tabs on the current SSH connection"
            }
            Self::Tabs if pane_picker::Here::tabs(query).address => {
                "No matching tabs at this SSH address"
            }
            Self::Tabs => "No matching tabs",
            Self::Windows => "No matching windows",
            Self::Workspaces if query.trim().is_empty() => "No saved workspaces",
            Self::Workspaces => "No matching workspaces",
            Self::PaneLayouts if query.trim().is_empty() => "No compatible pane layouts",
            Self::PaneLayouts => "No matching pane layouts",
            Self::ClosedTabs if query.trim().is_empty() => "No recently closed tab layouts",
            Self::ClosedTabs => "No matching closed tabs",
            Self::ReviewedDrafts if query.trim().is_empty() => "No unsaved drafts in this window",
            Self::ReviewedDrafts => "No matching unsaved drafts",
            Self::Alerts if query.trim().is_empty() => "No alerts with open sources in this window",
            Self::Alerts => "No matching alerts",
            Self::RecentAddresses if query.trim().is_empty() => "No recent SSH addresses",
            Self::RecentAddresses => "No matching SSH addresses",
            Self::ClosedPanes if query.trim().is_empty() => "No recently closed split panes",
            Self::ClosedPanes => "No matching closed panes",
            Self::CommandHistory if query.trim().is_empty() => {
                "No retained commands in this window"
            }
            Self::CommandHistory if pane_picker::Here::command_query(query, false).0.folder => {
                "No matching commands started in the current folder"
            }
            Self::CommandHistory if pane_picker::Here::command_query(query, false).0.login => {
                "No matching commands on the current SSH connection"
            }
            Self::CommandHistory if pane_picker::Here::command_query(query, false).0.address => {
                "No matching commands at this SSH address"
            }
            Self::CommandHistory => "No matching commands in this window",
            Self::RunningCommands if query.trim().is_empty() => {
                "No running shell commands in this window"
            }
            Self::RunningCommands if pane_picker::Here::command_query(query, false).0.folder => {
                "No matching running commands started in the current folder"
            }
            Self::RunningCommands if pane_picker::Here::command_query(query, false).0.login => {
                "No matching running commands on the current SSH connection"
            }
            Self::RunningCommands if pane_picker::Here::command_query(query, false).0.address => {
                "No matching running commands at this SSH address"
            }
            Self::RunningCommands => "No matching running commands",
            Self::Profiles(_) => "No matching profiles",
            Self::Bookmarks(..) if query.is_empty() => "No retained scrollback bookmarks",
            Self::Bookmarks(..) => "No matching scrollback bookmarks",
            Self::SftpFolders(_, SftpFolderScope::Bookmarks) if query.trim().is_empty() => {
                "No bookmarked folders for this SSH connection"
            }
            Self::SftpFolders(_, SftpFolderScope::Bookmarks) => "No matching SFTP bookmarks",
            Self::SftpFolders(_, SftpFolderScope::Visited) => "No matching visited folders",
            Self::SftpFolders(_, SftpFolderScope::RecentFiles) if query.trim().is_empty() => {
                "No pinned or recent files. Preview a file to add it here."
            }
            Self::SftpFolders(_, SftpFolderScope::RecentFiles) => "No matching recent SFTP files",
            Self::SftpFolders(_, SftpFolderScope::RecentLogs) if query.trim().is_empty() => {
                "No pinned or recent logs. Open a log to add it here."
            }
            Self::SftpFolders(_, SftpFolderScope::RecentLogs) => "No matching recent SFTP logs",
            Self::SavedSftpSearches(_) if query.trim().is_empty() => {
                "No saved searches for this SSH connection"
            }
            Self::SavedSftpSearches(_) => "No matching saved SFTP searches",
            Self::SavedManuals if query.trim().is_empty() => "No saved manuals",
            Self::SavedManuals => "No matching saved manuals",
            Self::SavedDiagnostics if query.trim().is_empty() => "No saved diagnostics",
            Self::SavedDiagnostics => "No matching saved diagnostics",
            Self::SavedLogBookmarks if query.trim().is_empty() => "No saved log bookmarks",
            Self::SavedLogBookmarks => "No matching saved log bookmarks",
            Self::CompareDiagnosticHistory if query.trim().is_empty() => {
                "No saved files to compare"
            }
            Self::CompareDiagnosticHistory => "No matching files to compare",
            Self::DeploymentInput(_, _, DeploymentInput::EarlierEvidence)
                if query.trim().is_empty() =>
            {
                "No saved deployment ZIPs"
            }
            Self::DeploymentInput(_, _, DeploymentInput::EarlierEvidence) => {
                "No matching deployment ZIPs"
            }
            Self::DeploymentInput(_, _, DeploymentInput::SettingsPackage)
                if query.trim().is_empty() =>
            {
                "No saved deployment settings packages"
            }
            Self::DeploymentInput(_, _, DeploymentInput::SettingsPackage) => {
                "No matching deployment settings packages"
            }
            _ => "No matching commands",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CommandId {
    ChooseDropDownHeight,
    ChooseScrollbackPosition(Option<clipboard_paste::Origin>),
    GoToScrollbackPosition(clipboard_paste::Origin, ScrollbackView, Option<isize>),
    ChooseTitleBar,
    SetTabPlacement(usize),
    PlaceTab(w11term::tabs::TabMove),
    SetTabWidth(usize),
    SetTabNumbers(usize),
    SetToolbarMode(usize),
    UnavailablePin(w11term::palette_pins::Entry),
    FindSftpFolder(SftpFolderScope, Option<clipboard_paste::Origin>),
    OpenSftpFolder(clipboard_paste::Origin, FolderSource, String),
    OpenSftpDocument(DocumentView, Option<clipboard_paste::Origin>),
    UploadCopiedHere(Option<(clipboard_paste::Origin, String)>),
    CompareSftpFolder(u64, Option<clipboard_paste::Origin>),
    FindSavedSftpCopies(Option<clipboard_paste::Origin>),
    RecoverOfflineSftpCopies,
    ResumeDraft(TabId, close_review::Draft),
    ResumeCommandDraft(TabId, clipboard_paste::Origin),
    FocusAlert(u64, w11term::events::NoticeTarget),
    OpenSavedFileComparison,
    OpenSavedFolderComparison,
    OpenDeploymentEvidence,
    CompareDeploymentEvidence,
    OpenDeploymentComparisonBundle,
    FindProfileForShortcut,
    ChoosePowerShellFolder,
    FindSavedSftpSearch(Option<clipboard_paste::Origin>),
    RunSavedSftpSearch(clipboard_paste::Origin, file_drawer::find::saved::Choice),
    Menu(String),
    MoveTabToExistingWindow(Option<TabId>, u64),
    MovePaneToNewWindow(Option<u64>),
    BroadcastTyping(pane_broadcast::Action),
    RenamePane(Option<(u64, TabId)>),
    SaveLiveProfile(live_profile::Kind, Option<clipboard_paste::Origin>),
    CopySshAddress(Option<clipboard_paste::Origin>),
    CopySshRoute(ssh_report::Target),
    SshSetupStatus(command_reference::ToolPane),
    SetupSshProfile(
        clipboard_paste::Origin,
        command_history::SetupAccount,
        profile_dotfiles::account::Section,
    ),
    QuickConnectSelection(Option<clipboard_paste::Origin>),
    FindSelectedInHealth(clipboard_paste::Origin, health::Lookup),
    FocusPreviousPane(Option<previous_pane::Target>),
    FocusLastUsedSplit(Option<previous_pane::Target>),
    PaneHistory(bool, Option<PaneHistoryTarget>),
    FocusUnread(bool, Option<attention::FocusTarget>),
    FocusWaiting(bool, Option<attention::FocusTarget>),
    MarkSourceRead(Option<attention::ReadTarget>),
    ShowPaneAlerts(Option<u64>),
    SaveScrollback(Option<u64>),
    CopyPaneText(Option<clipboard_paste::Origin>, PaneTextFormat),
    PaneText(pane_text::Request),
    OpenSshScratchpad(clipboard_paste::Origin),
    ReviewCheckSet(
        clipboard_paste::Origin,
        Arc<w11term::saved_check_sets::CheckSet>,
    ),
    ExplainViewport(Option<clipboard_paste::Origin>),
    ExplainLast(Option<openrouter_assistance::CommandTarget>),
    AttachLast(Option<openrouter_assistance::FollowUpTarget>),
    AttachInView(openrouter_assistance::FollowUpTarget),
    AttachReviewed(Option<openrouter_assistance::FollowUpTarget>),
    AttachSelected(Option<openrouter_assistance::ConversationTarget>),
    PaneImage(Option<u64>, text_export::ImageDestination),
    Recording(Option<recordings::Choice>),
    ClearScrollback(Option<u64>),
    ScrollMark(Option<clipboard_paste::Origin>, MarkAction),
    ScrollVisiblePage(Option<clipboard_paste::Origin>, bool),
    CompareRunInView(command_history::RunComparison),
    CommandReferenceInView(command_history::ReferenceAction),
    CommandInView(
        InView,
        Option<(clipboard_paste::Origin, w11term::events::CommandLink)>,
    ),
    FindScrollbackBookmark(BookmarkScope),
    OpenScrollbackBookmark(clipboard_paste::Origin, BookmarkScreen, BookmarkKey),
    FindSavedManuals,
    // Original history spelling and, when unambiguous, its Quick Connect endpoint.
    ReviewRecentAddress(String, Option<String>),
    FindMatchingProfiles(String),
    FindSavedDiagnostics,
    FindSavedLogBookmarks,
    CompareDiagnosticHistory,
    FindSavedCommands(SavedCommandTarget),
    SwitchWorkspace(String),
    UsePaneLayout(Arc<pane_picker::PaneLayoutChoice>),
    OpenSavedManual(w11term::saved_reference_pages::Entry),
    OpenHistoryDiagnostic(Arc<w11term::diagnostic_history::Entry>),
    OpenHistoryComparison(Arc<w11term::diagnostic_history::SavedComparison>),
    OpenSavedLogBookmark(w11term::ssh::health::log_snapshot::bookmarks::Target),
    ChooseDiagnosticBaseline(Arc<w11term::diagnostic_history::Entry>),
    CompareHistoryDiagnostics([Arc<w11term::diagnostic_history::Entry>; 2]),
    UseDeploymentInput(
        TabId,
        u64,
        DeploymentInput,
        Arc<w11term::diagnostic_history::Entry>,
    ),
    SelectAll(Option<clipboard_paste::Origin>),
    PaneFind(Option<clipboard_paste::Origin>, Shortcut),
    Compose(Option<clipboard_paste::Origin>),
    CopySelection(Option<clipboard_paste::Origin>, keyboard_copy::Format),
    PaneColorScheme(u64, ColorScheme),
    SharedFolders(Option<u64>),
    LocalForward(Option<local_forwards::Origin>),
    RestartExited(Option<ExitedPane>),
    StopSshAttempt(PendingPaneAttempt),
    RetrySshNow(PendingPaneRetry),
    DisconnectSsh(disconnect_ssh::Target),
    Clipboard(Option<clipboard_paste::Origin>, clipboard_paste::Mode),
    CommandNotification(
        Option<clipboard_paste::Origin>,
        attention::CommandNotification,
        bool,
    ),
    SshDisconnects(Option<u64>, bool),
    WatchOutput(Option<attention::output::Offer>, attention::output::Choice),
    SavedCommand(
        Option<clipboard_paste::Origin>,
        w11term::saved_commands::Entry,
    ),
    GroupSavedCommand(TabId, w11term::saved_commands::Entry),
    SearchGroupRecentCommands(TabId),
    GroupRecentCommand(TabId, u64),
    SearchGroupRuns(TabId),
    GroupRun(TabId, u64),
    SearchWindowGroupRuns(WindowRunScope),
    WindowGroupRun(WindowRunScope, TabId, u64),
    FocusTab(u64, TabId),
    FocusWindow(u64),
    FocusRunningCommand(u64, w11term::events::RunningCommandTarget),
    OpenWindowCommand(
        command_history::WindowTarget,
        Option<Box<command_history::OutputHit>>,
    ),
    OpenSavedHostGroup(String, Vec<String>),
    ReviewSavedHostGroup(host_groups::LaunchReviewOffer),
    ManageRecipientSets(TabId, String),
    ApplyRecipientSet(TabId, host_groups::RecipientSetOffer),
    SshRoster(TabId, host_groups::RosterCommand),
    TabAction(Shortcut, Option<TabId>),
    SetTabPinned(Option<TabId>, bool),
    SetTabColor(TabId, Option<TabColor>),
    CloseTabs(Option<bulk_tab_close::Offer>),
    ReopenClosedTab(Option<TabId>),
    ReopenTabFromHistory(TabId),
    ReopenPaneFromHistory(TabId),
    ReopenClosedPane(Option<TabId>),
    SwapPanes(PaneSwap),
    SplitAuto(TabId),
    RotateSplit(PaneRotation),
    BalancePanes(PaneBalance),
    ArrangePanes(Arrangement, PaneBalance),
    ApplyWorkspaceLayout(PaneBalance),
    RestorePaneLayout(PaneRestore),
    OpenInDirectory(
        directory_split::Destination,
        Option<directory_split::Origin>,
    ),
    OpenOnSshConnection(
        directory_split::Destination,
        Option<directory_split::SharedSshOrigin>,
    ),
    OpenExplorer(Option<directory_split::Origin>),
    SaveFolderShortcut(Option<directory_split::Origin>),
    DuplicateProfileInFolder(Option<directory_split::Origin>),
    CopyCurrentDirectory(Option<directory_split::Origin>),
    Profile(String),
    LaunchProfile(ProfileDestination, String, Option<String>),
    Shortcut(Shortcut),
}

#[derive(Clone)]
pub(super) struct Row {
    pub id: CommandId,
    pub(super) label: String,
    pub(super) chord: String,
    pub enabled: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TabAddress {
    window: u64,
    group: TabId,
    pane: Option<u64>,
    pub(super) address: String,
}

type BoundCommand = (CommandId, query::CommandBinding);

#[derive(Default)]
struct CommandInfo {
    bindings: Vec<BoundCommand>,
    pinned: Vec<CommandId>,
    recent: Vec<CommandId>,
}

impl CommandInfo {
    fn binding(&self, row: &Row) -> Option<query::CommandBinding> {
        self.bindings
            .iter()
            .find_map(|(id, binding)| (*id == row.id).then_some(*binding))
    }

    fn state(&self, row: &Row) -> query::CommandState {
        query::CommandState {
            binding: self.binding(row),
            pinned: self.pinned.contains(&row.id),
            recent: row.enabled && self.recent.contains(&row.id),
            available: row.enabled,
        }
    }
}

#[derive(Default)]
pub(super) struct CommandResults {
    pub(super) rows: Vec<Row>,
    // Keep the count, the highlighted text and the filtered rows on one snapshot.
    profile_panes: BTreeMap<String, usize>,
    // Window identity stays stable when its best matching background tab changes.
    pub(super) window_matches: BTreeMap<u64, TabId>,
    // Keep the best matching split separate from the stable tab command ID.
    tab_panes: BTreeMap<(u64, TabId), TabPanes>,
    draft_addresses: BTreeMap<(u64, TabId), String>,
    // Track the final command identity, including its tab or pane target.
    // Labels and assigned keys can change, and either can be shared or empty.
    info: CommandInfo,
    pinned_count: usize,
    recent_count: usize,
    pub(super) outside_search: bool,
}

impl From<Vec<Row>> for CommandResults {
    fn from(rows: Vec<Row>) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }
}

impl CommandResults {
    pub(super) fn binding_at(&self, index: usize) -> Option<KeyAction> {
        self.info
            .binding(self.rows.get(index)?)
            .map(|binding| binding.action)
    }

    pub(super) fn tab_address(&self, index: usize) -> Option<TabAddress> {
        let row = self.rows.get(index).filter(|row| row.enabled)?;
        let CommandId::FocusTab(window, group) = row.id else {
            return None;
        };
        let (pane, address) = if let Some(panes) = self.tab_panes.get(&(window, group)) {
            (Some(panes.preview), panes.address.as_ref()?)
        } else {
            (None, self.draft_addresses.get(&(window, group))?)
        };
        Some(TabAddress {
            window,
            group,
            pane,
            address: address.clone(),
        })
    }

    pub(super) fn draft_address(&self, id: &CommandId) -> Option<&str> {
        let CommandId::FocusTab(window, group) = id else {
            return None;
        };
        self.draft_addresses
            .get(&(*window, *group))
            .map(String::as_str)
    }

    pub(super) fn preview_pane(&self, id: &CommandId) -> Option<u64> {
        let CommandId::FocusTab(window, group) = id else {
            return None;
        };
        Some(self.tab_panes.get(&(*window, *group))?.preview)
    }

    pub(super) fn split_offer(&self, index: usize) -> Option<(&CommandId, u64)> {
        let row = self.rows.get(index)?;
        let CommandId::FocusTab(window, group) = &row.id else {
            return None;
        };
        let panes = self.tab_panes.get(&(*window, *group))?;
        (row.enabled && panes.changes_focus).then_some((&row.id, panes.preview))
    }

    pub(super) fn match_offer(
        &self,
        index: usize,
    ) -> Option<(&CommandId, pane_picker::CommandAction)> {
        use pane_picker::CommandAction;
        let row = self.rows.get(index).filter(|row| row.enabled)?;
        if let CommandId::FocusWindow(window) = row.id {
            let tab = *self.window_matches.get(&window)?;
            Some((&row.id, CommandAction::FocusTabMatch(tab)))
        } else {
            self.split_offer(index)
                .map(|(id, pane)| (id, CommandAction::FocusPaneMatch(pane)))
        }
    }

    fn window(
        mut rows: Vec<Row>,
        bindings: Vec<BoundCommand>,
        query: &str,
        available_only: bool,
        pins: &PinnedActions,
        recent: &RecentActions,
        edited: Option<KeyAction>,
    ) -> Self {
        pins.add_unavailable(&mut rows);
        let pattern = query::Query::commands(query);
        let mut info = CommandInfo {
            bindings,
            ..Default::default()
        };
        // Resolve ambiguity before narrowing the list. A single visible result
        // must never turn an unresolved pin into an executable action.
        let filters = pattern.uses_command_filters();
        if filters {
            info.pinned = pins.resolved(&rows);
            info.recent = recent.resolved(&rows);
        }
        // Keep a just-edited shortcut in reach even when the new chord no
        // longer matches. Only use a row from the current, live catalog.
        let keep = edited
            .filter(|_| !query.trim().is_empty())
            .and_then(|action| {
                rows.iter()
                    .find(|row| {
                        (!available_only || row.enabled)
                            && info.binding(row).is_some_and(|b| b.action == action)
                    })
                    .cloned()
            });
        let mut rows = rank_commands(rows, query, pattern, filters.then_some(&info));
        let (pinned_count, recent_count) = if query.trim().is_empty() {
            let pinned = pins.promote(&mut rows);
            let recent = recent.promote(&mut rows[pinned..]);
            let shown = if available_only {
                rows[..pinned].iter().filter(|row| row.enabled).count()
            } else {
                pinned
            };
            (shown, recent)
        } else {
            (0, 0)
        };
        if available_only {
            rows.retain(|row| row.enabled);
        }
        let mut outside_search = false;
        if let Some(row) = keep
            && !rows.iter().any(|other| other.id == row.id)
        {
            rows.insert(0, row);
            outside_search = true;
        }
        Self {
            rows,
            info,
            outside_search,
            pinned_count,
            recent_count,
            ..Self::default()
        }
    }
}

impl Row {
    fn command_draft(tab: TabId, origin: clipboard_paste::Origin, profile: &str) -> Self {
        let name = w11term::diagnostic_text::approval_text_preview(profile, 64);
        Self {
            id: CommandId::ResumeCommandDraft(tab, origin),
            label: format!("Resume command draft · {name} · pane {}", origin.pane),
            chord: String::new(),
            enabled: true,
        }
    }

    fn sftp_draft(tab: TabId, serial: u64, pane: u64, profile: &str, name: &str) -> Self {
        use w11term::diagnostic_text::approval_text_preview;
        // A partially typed new filename may still contain path separators.
        let leaf = name.rsplit(['/', '\\']).next().unwrap_or_default();
        let file = if leaf.trim().is_empty() {
            "Untitled".into()
        } else {
            approval_text_preview(leaf, 80)
        };
        let profile = approval_text_preview(profile, 64);
        Self {
            id: CommandId::ResumeDraft(tab, close_review::Draft::Sftp(serial)),
            label: format!("Resume SFTP draft · {file} · {profile} · pane {pane}"),
            chord: String::new(),
            enabled: true,
        }
    }

    pub(super) fn profile_address(&self, catalog: &Profiles) -> Option<&str> {
        if let CommandId::ReviewRecentAddress(_, endpoint) = &self.id {
            return endpoint.as_deref().filter(|_| self.enabled);
        }
        let CommandId::LaunchProfile(_, name, Some(address)) = &self.id else {
            return None;
        };
        let current = live_profile::quick_connect_address(catalog.profiles.get(name)?)?;
        (self.enabled && current == *address).then_some(address)
    }

    fn saved_item_name(&self) -> Option<&str> {
        match &self.id {
            CommandId::ReviewCheckSet(_, set) => Some(&set.name),
            _ => self.saved_command().map(|(_, entry)| entry.name.as_str()),
        }
    }

    pub(super) fn saved_command(
        &self,
    ) -> Option<(SavedCommandTarget, &w11term::saved_commands::Entry)> {
        match &self.id {
            CommandId::SavedCommand(origin, entry) => {
                Some((SavedCommandTarget::Pane(*origin), entry))
            }
            CommandId::GroupSavedCommand(group, entry) => {
                Some((SavedCommandTarget::Group(*group), entry))
            }
            _ => None,
        }
    }
}

pub(super) fn saved_manual_fields(row: &Row) -> [(&str, bool); 3] {
    let (platform, detail) = row
        .chord
        .split_once(MANUAL_SEPARATOR)
        .unwrap_or((&row.chord, ""));
    [(&row.label, true), (platform, false), (detail, row.enabled)]
}

fn menu_shortcut(message: Message) -> Option<Shortcut> {
    match message {
        Message::Shortcut(shortcut) => Some(shortcut),
        Message::PaneNeighbor(direction) => Some(Shortcut::FocusPane(direction)),
        Message::SplitPane(Axis::Columns, None) => Some(Shortcut::SplitRight),
        Message::SplitPane(Axis::Rows, None) => Some(Shortcut::SplitBelow),
        Message::ZoomPane => Some(Shortcut::ZoomPane),
        Message::Health(health::Action::Open) => Some(Shortcut::SshHealth),
        Message::Files(FileAction::Toggle) => Some(Shortcut::SftpFiles),
        Message::ClosePane => Some(Shortcut::ClosePane),
        Message::MovePaneToTab => Some(Shortcut::MovePane),
        Message::Workspace(workspace_view::WorkspaceAction::Show) => Some(Shortcut::Workspaces),
        Message::Paste => Some(Shortcut::Paste),
        Message::PasteRaw => Some(Shortcut::PasteRaw),
        _ => None,
    }
}

// Use the same profile and caret menu entries (including nested menus) and their enabled state.
// Preserve the complete callback label for names containing spaces, colons or other punctuation.
fn menu_rows(items: Vec<MenuItem>, profiles: bool, rows: &mut Vec<Row>) {
    for item in items {
        match item {
            // Color choices are bound below to the native pane ID and get a searchable verb.
            MenuItem::Submenu { key, .. } if !profiles && key == pane_colors::MENU_KEY.into() => {}
            MenuItem::Submenu { items, .. } => menu_rows(items, profiles, rows),
            MenuItem::Separator { .. } => {}
            MenuItem::Item {
                key,
                label,
                enabled,
            } => {
                if (!enabled && key == "panes".into())
                    || (!profiles
                        && (key == "save-scrollback".into()
                            || key == "copy-selection".into()
                            || key == "restart-exited".into()
                            || key == "stop-ssh-attempt".into()
                            || key == "retry-ssh-now".into()
                            || key == "disconnect-ssh-shell".into()
                            || key == "shared-folders".into()
                            || key == "local-forward".into()))
                {
                    continue;
                }
                let id = if profiles && key == "find-profile".into() {
                    CommandId::Shortcut(Shortcut::FindProfile)
                } else if profiles && key == "window-profile".into() {
                    CommandId::Shortcut(Shortcut::OpenProfileInNewWindow)
                } else if profiles && key == "quick-connect".into() {
                    CommandId::Shortcut(Shortcut::QuickConnect)
                } else if profiles && key == "new-profile".into() {
                    CommandId::Shortcut(Shortcut::NewProfile)
                } else if profiles {
                    CommandId::Profile(label.clone())
                } else {
                    menu_shortcut(tab_menu_message(label.clone()))
                        .map_or_else(|| CommandId::Menu(label.clone()), CommandId::Shortcut)
                };
                if id == CommandId::Shortcut(Shortcut::CommandPalette) {
                    continue;
                }
                let (label, chord) = match &id {
                    CommandId::Profile(_) if key != "lab".into() => {
                        (format!("New tab with {label}"), String::new())
                    }
                    CommandId::Shortcut(Shortcut::Fullscreen) => {
                        (label.replace(" (F11)", ""), "F11".into())
                    }
                    CommandId::Shortcut(Shortcut::Paste) => (label, "Ctrl+V".into()),
                    CommandId::Shortcut(Shortcut::PasteRaw) => (label, "Ctrl+Alt+V".into()),
                    CommandId::Shortcut(_) => match label.rsplit_once("    ") {
                        Some((title, chord)) => (title.to_owned(), chord.to_owned()),
                        None => (label, String::new()),
                    },
                    _ => (label, String::new()),
                };
                rows.push(Row {
                    id,
                    label,
                    chord,
                    enabled,
                });
            }
        }
    }
}

fn filter_commands(rows: Vec<Row>, query: &str) -> Vec<Row> {
    rank_commands(rows, query, query::Query::new(query), None)
}

fn rank_commands(
    rows: Vec<Row>,
    query: &str,
    pattern: query::Query,
    info: Option<&CommandInfo>,
) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    let mut matches: Vec<_> = rows
        .into_iter()
        .filter_map(|row| {
            // A disabled layout action explains which pane is unavailable.
            // Keep pane names and troubleshooting prose out of command matches.
            let title = if !row.enabled
                && row
                    .label
                    .starts_with(KeyAction::DuplicateTabLayout.binding().label)
                && let Some((title, _)) = row.label.split_once(": ")
            {
                title
            } else {
                row.label.as_str()
            };
            let label = title.to_lowercase();
            let chord = row.chord.to_lowercase();
            let saved_name = row
                .saved_item_name()
                .map(|name| (name, name.to_lowercase()));
            let fields = if let Some((name, folded)) = &saved_name {
                [
                    (*name, folded.as_str(), true),
                    (title, label.as_str(), true),
                ]
            } else {
                [(title, label.as_str(), true), ("", chord.as_str(), false)]
            };
            let rank = if let Some(info) = info {
                pattern.rank_command(info.state(&row), fields)?
            } else {
                pattern.rank_fields(fields)?
            };
            let group = [
                "new tab with ",
                "split right with ",
                "split below with ",
                "find sessions on ",
                "browse herdr terminals on ",
            ]
            .into_iter()
            .find(|prefix| label.starts_with(prefix));
            let fuzzy_length = if rank.0 == 0 {
                0
            } else {
                label.chars().count()
            };
            let key = (
                // Choosing a disabled literal match must not run a looser match on Enter.
                rank.0 != 0,
                !row.enabled,
                label != query && saved_name.as_ref().is_none_or(|(_, name)| *name != query),
                !label.starts_with(&query)
                    && saved_name
                        .as_ref()
                        .is_none_or(|(_, name)| !name.starts_with(&query)),
                rank,
                fuzzy_length,
                group.map_or(label, str::to_owned),
            );
            Some((key, row))
        })
        .collect();
    // Stable sorting keeps equivalent profile matches in their Settings order.
    matches.sort_by(|left, right| left.0.cmp(&right.0));
    matches.into_iter().map(|(_, row)| row).collect()
}

pub(super) fn profile_results(
    catalog: &Profiles,
    destination: ProfileDestination,
    query: &str,
    login: Option<&profile_query::Login>,
    profile_panes: BTreeMap<String, usize>,
) -> CommandResults {
    let pattern = query::Query::profiles(query);
    let query = query.trim().to_lowercase();
    let mut matches = Vec::new();
    for name in &catalog.profile_order {
        let profile = catalog.profiles.get(name);
        if let Some(login) = login
            && !profile.is_some_and(|ssh| login.matches(ssh))
        {
            continue;
        }
        let endpoint = profile.map(profile_query::display_address);
        if matches!(destination, ProfileDestination::Jump { .. }) && endpoint.is_none() {
            continue;
        }
        let details = endpoint.as_deref().unwrap_or("Local");
        let folded_name = name.to_lowercase();
        let mut state = query::ProfileState::new(catalog, name);
        state.open_panes = profile_panes.get(name).copied().unwrap_or_default();
        if let Some(rank) = pattern.rank_profile(state, name, details) {
            matches.push((
                (rank, folded_name != query, !folded_name.starts_with(&query)),
                Row {
                    label: format!("{name}{PROFILE_SEPARATOR}{details}"),
                    id: CommandId::LaunchProfile(
                        destination,
                        name.clone(),
                        profile.map(profile_query::address),
                    ),
                    chord: pattern.profile_labels(state).join(" · "),
                    enabled: true,
                },
            ));
        }
    }
    matches.sort_by_key(|(rank, _)| *rank);
    CommandResults {
        rows: matches.into_iter().map(|(_, row)| row).collect(),
        profile_panes,
        ..CommandResults::default()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct SearchTab {
    pub(super) group: TabId,
    pub(super) state: query::TabState,
    pub(super) activity: Option<taskbar::Activity>,
    focused: Option<u64>,
    pub(super) title: String,
    draft: Option<tab_title::DraftDestination>,
}

impl SearchTab {
    pub(super) fn status_for(&self, pattern: &query::Query) -> &str {
        self.activity
            .as_ref()
            .filter(|_| pattern.searches_activity(self.state))
            .map_or("", |a| a.label.as_str())
    }
}

#[cfg(test)]
impl SearchTab {
    pub(super) fn fixture(group: TabId, title: &str) -> Self {
        Self {
            group,
            state: query::TabState::default(),
            activity: None,
            focused: None,
            title: title.into(),
            draft: None,
        }
    }
}

struct TabPanes {
    preview: u64,
    address: Option<String>,
    count: usize,
    changes_focus: bool,
}

type TabConnection<'a> = (u64, [&'a str; 3], Option<String>, bool);
type TabConnections<'a> = BTreeMap<(u64, TabId), Vec<TabConnection<'a>>>;

fn search_tabs(
    query: &str,
    source: u64,
    active: Option<TabId>,
    windows: impl IntoIterator<Item = tab_windows::WindowEntries<SearchTab>>,
    connections: &TabConnections<'_>,
    require_connection: bool,
) -> CommandResults {
    let Some((positions, query, pattern)) =
        query::Query::by_position(query, query::SearchLevel::Tab)
    else {
        return CommandResults::default();
    };
    let mut tab_panes = BTreeMap::new();
    let mut draft_addresses = BTreeMap::new();
    let mut matches = Vec::new();
    for tab_windows::WindowEntries {
        window,
        name,
        entries,
    } in windows
    {
        if positions.window.is_some_and(|id| id != window) {
            continue;
        }
        let sibling = window != source;
        let window_label =
            (sibling || name.is_some()).then(|| tab_windows::window_label(window, name.as_ref()));
        let name = name.as_ref().map_or("", |name| name.as_str());
        for (index, tab) in entries.iter().enumerate() {
            if positions
                .tab
                .is_some_and(|number| number != (index + 1) as u64)
            {
                continue;
            }
            // Preserve the real strip position. Even a direct title match
            // needs a pane satisfying the login or current-folder filter.
            let panes = connections.get(&(window, tab.group));
            if require_connection && panes.is_none() {
                continue;
            }
            let position = format!("Tab {}", index + 1);
            let title = tab.title.to_lowercase();
            let position_query = position.to_lowercase();
            let status = tab.status_for(&pattern);
            let fields = [
                (tab.title.as_str(), true),
                (name, true),
                (position.as_str(), false),
                (status, false),
            ];
            let draft_fields = tab
                .draft
                .iter()
                .flat_map(|draft| [(draft.address.as_str(), false), (draft.label, false)]);
            let direct = pattern
                .rank_tab(tab.state, fields.into_iter().chain(draft_fields), None)
                .map(|(rank, _)| rank);
            let mut label = tab.title.clone();
            let mut preview = tab.focused;
            let rank = if let Some(panes) = panes
                && (pattern.has_exclusions() || direct.is_none_or(|rank| rank.0 > 0))
            {
                // Keep all terms on one pane. Two halves of a split must never
                // supply the profile and host of a nonexistent connection.
                let Some((rank, matched, details)) = panes
                    .iter()
                    .filter_map(|(id, connection, folder, _)| {
                        let [pane, profile, address] = *connection;
                        let folder = folder.as_deref().unwrap_or_default();
                        let (rank, show_folder) = pattern.rank_tab(
                            tab.state,
                            fields.into_iter().chain([
                                (pane, true),
                                (profile, true),
                                (address, false),
                            ]),
                            Some(folder),
                        )?;
                        Some((
                            rank,
                            *id,
                            [
                                pane,
                                profile,
                                address,
                                if show_folder { folder } else { "" },
                            ],
                        ))
                    })
                    .min_by_key(|(rank, id, _)| (*rank, Some(*id) != tab.focused))
                else {
                    continue;
                };
                preview = Some(matched);
                if direct != Some(rank) {
                    let mut parts = vec![tab.title.as_str()];
                    for text in details {
                        if !text.is_empty() && !parts.contains(&text) {
                            parts.push(text);
                        }
                    }
                    label = parts.join(" · ");
                }
                rank
            } else if let Some(rank) = direct {
                if let Some(draft) = &tab.draft {
                    label = format!("{} · {draft}", tab.title);
                    if draft.exact {
                        draft_addresses.insert((window, tab.group), draft.address.clone());
                    }
                }
                rank
            } else {
                continue;
            };
            if let Some(panes) = panes
                && let Some(first) = panes.first()
            {
                // A scope filter may exclude the most recently focused pane.
                let &(preview, [_, _, address], _, copyable) = preview
                    .and_then(|id| panes.iter().find(|pane| pane.0 == id))
                    .unwrap_or(first);
                tab_panes.insert(
                    (window, tab.group),
                    TabPanes {
                        preview,
                        address: copyable.then(|| address.to_owned()),
                        count: panes.len(),
                        changes_focus: tab.focused != Some(preview),
                    },
                );
            }
            let mut position = position;
            for detail in pattern.tab_labels(tab.state, status) {
                position.push_str(" · ");
                position.push_str(detail);
            }
            matches.push((
                (
                    rank,
                    title != query,
                    position_query != query,
                    label != tab.title,
                    !title.starts_with(&query),
                    sibling,
                ),
                Row {
                    id: CommandId::FocusTab(window, tab.group),
                    label,
                    chord: match (
                        window_label.as_deref(),
                        !sibling && Some(tab.group) == active,
                    ) {
                        (Some(label), true) => format!("{label} · {position} · Current"),
                        (Some(label), false) => format!("{label} · {position}"),
                        (None, true) => format!("{position} · Current"),
                        (None, false) => position,
                    },
                    enabled: true,
                },
            ));
        }
    }
    matches.sort_by_key(|(rank, _)| *rank);
    CommandResults {
        rows: matches.into_iter().map(|(_, row)| row).collect(),
        tab_panes,
        draft_addresses,
        ..CommandResults::default()
    }
}

impl TerminalApp {
    pub(super) fn closed_tab_rows(&self, query: &str) -> Vec<Row> {
        let pattern = query::Query::names_and_details(query);
        let mut matches: Vec<_> = self
            .closed_tabs
            .iter()
            .rev()
            .filter_map(|tab| {
                let position = tab.position();
                let fields = tab
                    .search_fields()
                    .chain(std::iter::once((position.as_str(), false)));
                let rank = pattern.rank_text_fields(fields)?;
                let detail = tab.detail();
                Some((
                    rank,
                    Row {
                        id: CommandId::ReopenTabFromHistory(tab.group),
                        label: tab.title.clone(),
                        chord: if tab.is_opening() {
                            format!("{detail} · Opening")
                        } else {
                            detail
                        },
                        enabled: !tab.is_opening(),
                    },
                ))
            })
            .collect();
        // Keep newest first among equivalent matches, including an empty search.
        matches.sort_by_key(|(rank, _)| *rank);
        matches.into_iter().map(|(_, row)| row).collect()
    }

    pub(super) fn closed_pane_rows(&self, query: &str) -> Vec<Row> {
        let pattern = query::Query::names_and_details(query);
        let mut matches = self
            .closed_panes
            .iter()
            .rev()
            .filter_map(|pane| {
                let fields = pane.search_fields();
                let rank = pattern.rank_text_fields(
                    fields.iter().map(|(field, fuzzy)| (field.as_str(), *fuzzy)),
                )?;
                Some((
                    rank,
                    Row {
                        id: CommandId::ReopenPaneFromHistory(pane.id),
                        label: pane.name().to_owned(),
                        chord: if pane.can_restore_split(&self.tabs) {
                            pane.detail()
                        } else {
                            format!("New tab · {}", pane.detail())
                        },
                        enabled: true,
                    },
                ))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(rank, _)| *rank);
        matches.into_iter().map(|(_, row)| row).collect()
    }

    pub(super) fn tab_search_entries(
        &self,
        follow_titles: bool,
        unread: &attention::UnreadCounts,
        reports: &taskbar::Reports,
    ) -> Rc<[SearchTab]> {
        self.tabs
            .headers()
            .into_iter()
            .map(|tab| {
                let activity = match &tab.value.page {
                    Page::OpenRouter(page) => page.background_activity(),
                    _ => reports.activity(tab.group_id()),
                };
                SearchTab {
                    group: tab.group_id(),
                    state: query::TabState {
                        activity: activity.as_ref().map(|a| a.kind),
                        pinned: self.tabs.group_is_pinned(tab.group_id()),
                        split: matches!(
                            self.tabs.group_layout(tab.group_id()),
                            Some(w11term::pane_layout::Layout::Split { .. })
                        ),
                        zoomed: self.tabs.group_zoomed(tab.group_id()),
                        unread: unread.tabs.contains_key(&tab.group_id()),
                        color: self.effective_tab_color(tab.group_id(), &tab.value.page),
                    },
                    activity,
                    focused: tab.value.pane_id(),
                    title: self.tab_label(tab.id, follow_titles).into_owned(),
                    draft: tab_title::draft_destination(&tab.value),
                }
            })
            .collect()
    }

    pub(super) fn tab_search_rows(
        &self,
        query: &str,
        filter: &pane_picker::PaneFilter,
    ) -> CommandResults {
        let follow_titles = self
            .appearance
            .read()
            .unwrap()
            .interaction
            .application_tab_titles;
        let source = self.registry.window_id();
        let scope = self
            .picker
            .as_ref()
            .and_then(pane_picker::Picker::tab_window);
        let local = tab_windows::WindowEntries {
            window: source,
            name: self.window_name.clone(),
            entries: self.tab_search_entries(
                follow_titles,
                &self.unread_counts(),
                &taskbar::Reports::collect(&self.tabs),
            ),
        };
        // Derive the count and preview from the same snapshots as the visible
        // results. An empty query needs no folder lookups.
        let mut connections = TabConnections::new();
        let filtering = !query.trim().is_empty();
        let local_panes = self.pane_search_entries();
        let siblings = self.sibling_pane_search_entries();
        for (window, panes) in std::iter::once((source, local_panes.as_slice()))
            .chain(siblings.iter().map(|w| (w.window, w.entries.as_ref())))
        {
            if scope.is_some_and(|id| id != window) {
                continue;
            }
            for pane in panes {
                if !filter.includes(pane) {
                    continue;
                }
                let (group, details, copyable) = pane.tab_connection();
                connections.entry((window, group)).or_default().push((
                    pane.pane(),
                    details,
                    if filtering {
                        pane.reported_folder()
                    } else {
                        None
                    },
                    copyable,
                ));
            }
        }
        search_tabs(
            query,
            source,
            self.tabs.active_group_id(),
            std::iter::once(local)
                .chain(self.sibling_tab_search_entries())
                .filter(|entry| scope.is_none_or(|window| entry.window == window)),
            &connections,
            filter.active(),
        )
    }

    pub(super) fn command_rows(&self, query: &str, edited: Option<KeyAction>) -> CommandResults {
        let can_edit_summon = self.can_edit_summon();
        let mut rows = vec![
            Row {
                id: CommandId::Shortcut(Shortcut::DropDown),
                label: if self.windows.borrow().drop_down() {
                    "Exit drop-down mode"
                } else {
                    "Enter drop-down mode"
                }
                .into(),
                chord: String::new(),
                enabled: self.native_bound,
            },
            Row {
                id: CommandId::ChooseDropDownHeight,
                label: drop_down::LABEL.into(),
                chord: String::new(),
                enabled: self.native_bound,
            },
            Row {
                id: CommandId::ChooseTitleBar,
                label: "Tab width and title bar…".into(),
                chord: String::new(),
                enabled: true,
            },
            Row {
                id: CommandId::Shortcut(Shortcut::DropDownAutoHide),
                label: if self.windows.borrow().auto_hide.enabled() {
                    "Disable drop-down auto-hide"
                } else {
                    "Enable drop-down auto-hide"
                }
                .into(),
                chord: String::new(),
                enabled: self.native_bound,
            },
            Row {
                id: CommandId::Menu(keyboard_settings::SUMMON_SETUP.into()),
                label: keyboard_settings::SUMMON_SETUP.into(),
                chord: if can_edit_summon {
                    self.keyboard
                        .summon_chord()
                        .map_or_else(String::new, String::from)
                } else {
                    "Finish the open Settings edit first".into()
                },
                enabled: can_edit_summon,
            },
            Row {
                id: CommandId::FindSavedManuals,
                label: FIND_SAVED_MANUAL_LABEL.into(),
                chord: String::new(),
                enabled: !self.command_reference.has_work(),
            },
            Row {
                id: CommandId::FindSavedDiagnostics,
                label: FIND_SAVED_DIAGNOSTIC_LABEL.into(),
                chord: String::new(),
                enabled: true,
            },
            Row {
                id: CommandId::FindScrollbackBookmark(BookmarkScope::Window),
                label: FIND_WINDOW_BOOKMARKS_LABEL.into(),
                chord: String::new(),
                enabled: true,
            },
            Row {
                id: CommandId::FindSavedLogBookmarks,
                label: FIND_SAVED_LOG_BOOKMARK_LABEL.into(),
                chord: String::new(),
                enabled: true,
            },
            Row {
                id: CommandId::CompareDiagnosticHistory,
                label: COMPARE_DIAGNOSTIC_HISTORY_LABEL.into(),
                chord: String::new(),
                enabled: true,
            },
        ];
        let exited = self.tabs.active().and_then(AppTab::exited_pane);
        let arrangement = self.pane_arrangement();
        let directory_split = self.directory_split_origin();
        let previous = previous_pane::Targets::new(&self.tabs);
        let unread = self.unread_destinations();
        let waiting = self.waiting_destinations();
        let output_offer = self.output_offer();
        let recordings = self.recording_choices();
        menu_rows(
            vec![
                MenuItem::item("inbox", "Attention inbox"),
                self.duplicate_tab_item_for(
                    self.tabs.active_group_id(),
                    DuplicateTabDestination::CurrentFolders,
                ),
            ],
            false,
            &mut rows,
        );
        menu_rows(
            self.caret_items(
                exited.is_some(),
                &arrangement,
                directory_split.as_ref(),
                previous,
                recordings,
                PaneMenu::Palette,
            ),
            false,
            &mut rows,
        );
        let origin = self.paste_origin();
        let shared_ssh = self.shared_ssh_origin();
        let broadcast = self.broadcast_offer();
        let live = self.tabs.active().and_then(|tab| match &tab.page {
            Page::Terminal(live) => Some(live),
            _ => None,
        });
        let pane = live.map(|tab| tab.session.pane_id);
        let rename_target = self
            .tabs
            .active()
            .and_then(AppTab::pane_id)
            .zip(self.tabs.active_group_id());
        for row in &mut rows {
            if matches!(&row.id, CommandId::Menu(label) if label == openrouter_assistance::EXPLAIN_VIEWPORT)
            {
                row.id = CommandId::ExplainViewport(origin);
            }
            if matches!(&row.id, CommandId::Menu(label) if label == openrouter_assistance::EXPLAIN_LAST)
            {
                row.id = CommandId::ExplainLast(self.last_command_target());
            }
            if matches!(&row.id, CommandId::Menu(label) if label == openrouter_assistance::ATTACH_LAST)
            {
                row.id = CommandId::AttachLast(self.follow_up_target(self.last_command_target()));
            }
            if matches!(&row.id, CommandId::Menu(label) if label == openrouter_assistance::ATTACH_REVIEWED)
            {
                row.id = CommandId::AttachReviewed(self.reviewed_follow_up());
            }
            if matches!(&row.id, CommandId::Menu(label) if label == openrouter_assistance::ATTACH_SELECTED)
            {
                row.id = CommandId::AttachSelected(self.selection_follow_up());
            }
            if let CommandId::Menu(label) = &row.id
                && let Some(destination) = text_export::ImageDestination::from_label(label)
            {
                row.id = CommandId::PaneImage(pane, destination);
            }
            if let CommandId::Menu(label) = &row.id
                && let Some((rule, enabled)) = attention::command_toggle(label)
            {
                row.id = CommandId::CommandNotification(origin, rule, enabled);
            }
            if let CommandId::Menu(label) = &row.id
                && let Some(enabled) =
                    attention::notification_toggle(label, attention::SSH_DISCONNECTS)
            {
                row.id = CommandId::SshDisconnects(pane, enabled);
            }
            if let CommandId::Menu(label) = &row.id
                && let Some(choice) = attention::output::choice(label)
            {
                row.id = CommandId::WatchOutput(output_offer, choice);
                row.enabled &= output_offer.is_some();
            }
            if let CommandId::Menu(label) = &row.id
                && let Some(window) = tab_windows::menu_window(label)
            {
                let title = label.strip_prefix("Window ").unwrap_or(label);
                row.label = format!("Move tab to existing window {title}");
                row.id = CommandId::MoveTabToExistingWindow(self.tabs.active_group_id(), window);
            }
            if matches!(&row.id, CommandId::Menu(label) if pane_broadcast::is_label(label))
                && let Some(action) = broadcast
                    .as_ref()
                    .filter(|action| action.label() == row.label)
            {
                row.id = CommandId::BroadcastTyping(action.clone());
            }
            if let CommandId::Shortcut(shortcut @ (Shortcut::Paste | Shortcut::PasteRaw)) = row.id {
                if shortcut == Shortcut::Paste
                    && self
                        .appearance
                        .read()
                        .unwrap()
                        .interaction
                        .send_ctrl_v_to_terminal
                {
                    row.chord = "Ctrl+Shift+V".into();
                }
                row.id = CommandId::Clipboard(
                    origin,
                    clipboard_paste::Mode::standard(shortcut == Shortcut::PasteRaw),
                );
            }
            if let CommandId::Menu(label) = &row.id
                && recordings::is_command(label)
            {
                row.id = CommandId::Recording(recordings.target(label));
            }
            if let CommandId::Menu(label) = &row.id
                && let Some(kind) = live_profile::Kind::from_label(label)
            {
                row.id = CommandId::SaveLiveProfile(kind, self.saveable_profile_origin(kind));
            }
            if matches!(&row.id, CommandId::Menu(label) if label == quick_connect::FROM_SELECTION) {
                row.id = CommandId::QuickConnectSelection(origin);
            }
            if matches!(&row.id, CommandId::Menu(label) if label == directory_split::OPEN_EXPLORER)
            {
                row.id = CommandId::OpenExplorer(directory_split.clone());
            }
            if let CommandId::Menu(label) = &row.id
                && let Some(pinned) = tab_pin_command(label)
            {
                row.id = CommandId::SetTabPinned(self.active_terminal_group(), pinned);
            }
            if let CommandId::Menu(label) = &row.id
                && let Some(color) = tab_colors::from_menu(label)
                && let Some(group) = self.active_terminal_group()
            {
                row.id = CommandId::SetTabColor(group, color);
            }
            if let CommandId::Menu(label) = &row.id
                && let Some(scope) = bulk_tab_close::Scope::from_label(label)
            {
                row.id = CommandId::CloseTabs(self.bulk_close_offer(scope));
            }
        }
        rows.push(Row {
            id: CommandId::CopySshAddress(origin),
            label: live_profile::COPY_ADDRESS.into(),
            chord: String::new(),
            enabled: self.copyable_ssh_address(origin).is_some(),
        });
        if let Some((source, item)) = self.selected_health_item() {
            let children = item.children();
            for lookup in std::iter::once(item).chain(children) {
                rows.push(Row {
                    label: lookup.label().into(),
                    id: CommandId::FindSelectedInHealth(source, lookup),
                    chord: String::new(),
                    enabled: true,
                });
            }
        }
        if let Some(target) = self.ssh_route_target() {
            rows.push(Row {
                id: CommandId::CopySshRoute(target),
                label: "Copy verified SSH route".into(),
                chord: String::new(),
                enabled: true,
            });
        }
        if let Some(target) = self.ssh_setup_target() {
            rows.push(Row {
                id: CommandId::SshSetupStatus(target),
                label: command_reference::setup_status::LABEL.into(),
                chord: String::new(),
                enabled: !self.command_reference.has_work(),
            });
        }
        if let Some(origin) = origin
            && let Some(account) = self.setup_account(command_reference::ToolPane {
                pane: origin.pane,
                generation: origin.connection,
            })
        {
            use profile_dotfiles::account::Section;
            for (section, label) in [
                (Section::Tools, "Set up SSH tools…"),
                (Section::Dotfiles, "Set up SSH dotfiles…"),
            ] {
                rows.push(Row {
                    id: CommandId::SetupSshProfile(origin, account.clone(), section),
                    label: label.into(),
                    chord: String::new(),
                    enabled: true,
                });
            }
        }
        menu_rows(self.profile_items(), true, &mut rows);
        let can_review_group = self.check_saved_group_launch().is_ok();
        for (name, members) in &self.catalog.ssh_host_groups {
            rows.push(Row {
                id: CommandId::OpenSavedHostGroup(name.clone(), members.clone()),
                label: format!("Open SSH group · {name}"),
                chord: String::new(),
                enabled: !members.is_empty(),
            });
            rows.push(Row {
                id: CommandId::ReviewSavedHostGroup(host_groups::LaunchReviewOffer {
                    group: name.clone(),
                    profiles: members.clone(),
                    recipient_set: None,
                }),
                label: format!("Review SSH group · {name}"),
                chord: String::new(),
                enabled: can_review_group && !members.is_empty(),
            });
            if let Some(sets) = self.catalog.ssh_recipient_sets.get(name) {
                rows.extend(sets.iter().map(|(set, profiles)| Row {
                    id: CommandId::ReviewSavedHostGroup(host_groups::LaunchReviewOffer {
                        group: name.clone(),
                        profiles: members.clone(),
                        recipient_set: Some((set.clone(), profiles.clone())),
                    }),
                    label: format!("Review SSH recipient set · {name} · {set}"),
                    chord: String::new(),
                    enabled: can_review_group
                        && !profiles.is_empty()
                        && profiles.iter().all(|profile| {
                            members.contains(profile)
                                && self.catalog.ssh_host_group_member(profile).is_some()
                        }),
                }));
            }
        }
        let tab_count = self.tabs.headers().len();
        if let Some(live) = live.filter(|tab| pane_colors::available(tab)) {
            rows.extend(
                pane_colors::choices(live.color_scheme).map(|(scheme, label)| Row {
                    id: CommandId::PaneColorScheme(live.session.pane_id, scheme),
                    label: format!("Set pane color scheme to {label}"),
                    chord: String::new(),
                    enabled: true,
                }),
            );
        }
        let forward = self.forward_origin();
        rows.push(Row {
            id: CommandId::LocalForward(forward),
            label: local_forwards::LABEL.into(),
            chord: String::new(),
            enabled: forward.is_some(),
        });
        rows.push(Row {
            id: CommandId::SharedFolders(pane),
            label: folder_shares::LABEL.into(),
            chord: String::new(),
            enabled: pane.and_then(|p| self.folder_authority(p)).is_some(),
        });
        rows.push(Row {
            id: CommandId::RestartExited(exited),
            label: RESTART_EXITED_PANE.into(),
            chord: String::new(),
            enabled: exited.is_some(),
        });
        if let Some(attempt) = self.tabs.active().and_then(AppTab::pending_pane_attempt) {
            rows.push(Row {
                id: CommandId::StopSshAttempt(attempt),
                label: STOP_SSH_ATTEMPT.into(),
                chord: String::new(),
                enabled: true,
            });
        }
        if let Some(retry) = self.tabs.active().and_then(AppTab::pending_pane_retry) {
            rows.push(Row {
                id: CommandId::RetrySshNow(retry),
                label: RETRY_SSH_NOW.into(),
                chord: String::new(),
                enabled: true,
            });
        }
        if let Some(target) = self.disconnect_target() {
            rows.push(Row {
                id: CommandId::DisconnectSsh(target),
                label: disconnect_ssh::LABEL.into(),
                chord: String::new(),
                enabled: true,
            });
        }
        rows.push(Row {
            id: CommandId::SaveScrollback(pane),
            label: text_export::SCROLLBACK_LABEL.into(),
            chord: String::new(),
            enabled: pane.is_some() && self.export.pending.is_none(),
        });
        let frame = live.map(|tab| tab.session.frames.load());
        for action in self.command_reference_actions(origin, frame.as_deref()) {
            rows.push(Row {
                id: CommandId::CommandReferenceInView(action),
                label: action.label().into(),
                chord: String::new(),
                enabled: true,
            });
        }
        if let Some((origin, frame)) = origin.zip(frame.as_deref()) {
            for target in command_history::RunComparison::choices(origin, frame) {
                rows.push(Row {
                    id: CommandId::CompareRunInView(target),
                    label: target.label().into(),
                    chord: String::new(),
                    enabled: true,
                });
            }
        }
        if let Some(origin) = origin.filter(|o| self.can_open_ssh_scratchpad(*o)) {
            rows.push(Row {
                id: CommandId::OpenSshScratchpad(origin),
                label: "Open SSH scratchpad…".into(),
                chord: String::new(),
                enabled: true,
            });
            self.add_palette_check_sets(origin, &mut rows);
        }
        if let Some(target) = self.scrollback_follow_up() {
            rows.push(Row {
                id: CommandId::AttachInView(target),
                label: "Attach command in view to OpenRouter follow-up".into(),
                chord: String::new(),
                enabled: true,
            });
        }
        let upload_here = self.sftp_upload_origin();
        rows.push(Row {
            enabled: upload_here.is_some(),
            id: CommandId::UploadCopiedHere(upload_here),
            label: "Upload copied items to SSH shell directory…".into(),
            chord: String::new(),
        });
        let document_origin = self.sftp_document_origin();
        for (view, label) in [
            (DocumentView::File, "Preview SFTP file…"),
            (DocumentView::Log, "Open SFTP log…"),
        ] {
            rows.push(Row {
                id: CommandId::OpenSftpDocument(view, document_origin),
                label: label.into(),
                chord: String::new(),
                enabled: document_origin.is_some(),
            });
        }
        if let Some(reference) = &self.window_file_reference {
            rows.push(Row {
                id: CommandId::OpenSftpDocument(reference.comparison(), document_origin),
                label: "Compare SFTP file with window reference…".into(),
                chord: String::new(),
                enabled: document_origin.is_some(),
            });
        }
        if let Some(reference) = &self.window_folder_reference {
            rows.push(Row {
                id: CommandId::CompareSftpFolder(reference.id, document_origin),
                label: "Compare SFTP folder with window reference…".into(),
                chord: String::new(),
                enabled: document_origin.is_some(),
            });
        }
        for scope in [
            SftpFolderScope::RecentFiles,
            SftpFolderScope::RecentLogs,
            SftpFolderScope::Bookmarks,
            SftpFolderScope::Visited,
        ] {
            let origin = self.sftp_folder_origin(scope);
            rows.push(Row {
                id: CommandId::FindSftpFolder(scope, origin),
                label: scope.action_label().into(),
                chord: String::new(),
                enabled: origin.is_some(),
            });
        }
        let saved_copy_origin = self.sftp_saved_copy_origin();
        rows.push(Row {
            id: CommandId::FindSavedSftpCopies(saved_copy_origin),
            label: "Find saved SFTP copies…".into(),
            chord: String::new(),
            enabled: saved_copy_origin.is_some(),
        });
        rows.push(Row {
            id: CommandId::RecoverOfflineSftpCopies,
            label: "Recover SFTP copies offline…".into(),
            chord: String::new(),
            enabled: self.can_open_window_dialog(),
        });
        if self.can_open_window_dialog() {
            rows.extend(
                self.tabs
                    .entries()
                    .iter()
                    .filter_map(|entry| entry.value.stashed_draft_row(entry.id, None)),
            );
        }
        rows.push(Row {
            id: CommandId::OpenSavedFileComparison,
            label: "Open saved file comparison…".into(),
            chord: String::new(),
            enabled: self.can_open_window_dialog(),
        });
        rows.push(Row {
            id: CommandId::OpenSavedFolderComparison,
            label: "Open saved folder comparison…".into(),
            chord: String::new(),
            enabled: self.can_open_window_dialog(),
        });
        rows.push(Row {
            id: CommandId::OpenDeploymentEvidence,
            label: "Open deployment evidence…".into(),
            chord: String::new(),
            enabled: self.can_open_window_dialog(),
        });
        rows.push(Row {
            id: CommandId::CompareDeploymentEvidence,
            label: "Compare deployment evidence…".into(),
            chord: String::new(),
            enabled: self.can_open_window_dialog(),
        });
        rows.push(Row {
            id: CommandId::OpenDeploymentComparisonBundle,
            label: "Open deployment comparison bundle…".into(),
            chord: String::new(),
            enabled: self.can_open_window_dialog(),
        });
        rows.push(Row {
            id: CommandId::ChoosePowerShellFolder,
            label: "Open folder in Windows PowerShell…".into(),
            chord: String::new(),
            enabled: self.can_choose_powershell_folder(),
        });
        rows.push(Row {
            id: CommandId::FindProfileForShortcut,
            label: "Save Windows shortcut for profile…".into(),
            chord: String::new(),
            enabled: self.can_use_profile_catalog() && !self.catalog.profile_order.is_empty(),
        });
        let profile_folder = self.can_use_profile_catalog()
            && directory_split
                .as_ref()
                .and_then(|origin| self.profile_folder(origin))
                .is_some();
        for (id, label) in [
            (
                CommandId::SaveFolderShortcut(directory_split.clone()),
                "Save Windows shortcut for current folder…",
            ),
            (
                CommandId::DuplicateProfileInFolder(directory_split.clone()),
                "Duplicate profile in current folder…",
            ),
        ] {
            rows.push(Row {
                id,
                label: label.into(),
                chord: String::new(),
                enabled: profile_folder,
            });
        }
        let saved_search_origin = self.sftp_saved_search_origin();
        rows.push(Row {
            id: CommandId::FindSavedSftpSearch(saved_search_origin),
            label: RUN_SAVED_SFTP_SEARCH_LABEL.into(),
            chord: String::new(),
            enabled: saved_search_origin.is_some(),
        });
        if let Some(origin) = origin
            && let Some(frame) = &frame
            && let Some(screen) = frame.bookmark_screen()
        {
            rows.push(Row {
                id: CommandId::FindScrollbackBookmark(BookmarkScope::Pane(origin, screen)),
                label: FIND_BOOKMARK_LABEL.into(),
                chord: String::new(),
                enabled: !frame.scrollback_bookmarks.is_empty(),
            });
        }
        let selection = self.active_selection();
        let readable = origin.filter(|_| live.is_some_and(|tab| tab.find_available()));
        rows.push(Row {
            id: CommandId::ChooseScrollbackPosition(origin),
            label: "Go to scrollback position…".into(),
            chord: String::new(),
            enabled: origin
                .and_then(|origin| self.position_view(origin))
                .is_some(),
        });
        for (request, label, enabled) in
            self.pane_text
                .actions(readable, self.export.pending.is_none(), selection)
        {
            rows.push(Row {
                id: CommandId::PaneText(request),
                label: label.into(),
                chord: String::new(),
                enabled,
            });
        }
        let mut bindings = Vec::with_capacity(BINDINGS.len());
        let appearance = self.appearance.read().unwrap();
        for binding in BINDINGS
            .iter()
            .filter(|b| b.action != KeyAction::CommandPalette)
        {
            let shortcut = Shortcut::from(binding.action);
            if matches!(
                shortcut,
                Shortcut::TabSidebarWidth(_)
                    | Shortcut::FitTabSidebar
                    | Shortcut::ExpandSidebarTabs(_)
            ) && !self.tab_sidebar.visible()
            {
                continue;
            }
            if binding.action == KeyAction::TestConnection && self.active_profile_editor().is_none()
            {
                continue;
            }
            if shortcut == Shortcut::SftpFiles
                && !live.is_some_and(|tab| matches!(tab.source, Source::Ssh(_)))
            {
                continue;
            }
            let id = if let Shortcut::ScrollMark(action) = shortcut {
                CommandId::ScrollMark(origin, action)
            } else if let Shortcut::ScrollVisiblePage(older) = shortcut {
                CommandId::ScrollVisiblePage(origin, older)
            } else if shortcut == Shortcut::FindWindowBookmarks {
                CommandId::FindScrollbackBookmark(BookmarkScope::Window)
            } else if shortcut == Shortcut::FindBookmark {
                let Some((origin, screen)) =
                    origin.zip(frame.as_ref().and_then(|frame| frame.bookmark_screen()))
                else {
                    continue;
                };
                CommandId::FindScrollbackBookmark(BookmarkScope::Pane(origin, screen))
            } else if shortcut == Shortcut::FindMatchingProfiles {
                let Some(address) = self.active_profile_address() else {
                    continue;
                };
                CommandId::FindMatchingProfiles(address)
            } else {
                CommandId::Shortcut(shortcut)
            };
            let row = match rows.iter_mut().find(|r| r.id == id) {
                Some(row) => row,
                None => {
                    // Pane commands absent from the native menu require a different layout or source.
                    let enabled = match shortcut {
                        Shortcut::ScrollVisiblePage(_) => origin.is_some(),
                        Shortcut::ScrollMark(action) => frame
                            .as_ref()
                            .and_then(|frame| action.command(frame))
                            .is_some(),
                        Shortcut::NewTab | Shortcut::FindWorkspace => true,
                        Shortcut::FindUnsavedDrafts
                        | Shortcut::FindAlert
                        | Shortcut::FindPaneActivity
                        | Shortcut::FindTabActivity
                        | Shortcut::FindWaitingPanes
                        | Shortcut::FindUnreadPanes
                        | Shortcut::ManageLineAlerts
                        | Shortcut::FindRecentPanes
                        | Shortcut::FindSshConnections
                        | Shortcut::FindOfflineSsh
                        | Shortcut::FindSshPrompts
                        | Shortcut::FindRecentAddress
                        | Shortcut::FindMatchingProfiles => self.can_open_window_dialog(),
                        Shortcut::FindClosedPane => !self.closed_panes.is_empty(),
                        Shortcut::CloseTab => tab_count > 0 && !self.active_tab_is_pinned(),
                        Shortcut::ClosePane => self.can_close_active_pane(),
                        Shortcut::Find | Shortcut::FindNext | Shortcut::FindPrevious => {
                            live.is_some_and(LiveTab::find_available)
                        }
                        Shortcut::NextTab | Shortcut::PreviousTab => tab_count > 1,
                        Shortcut::CycleSplit { .. } | Shortcut::ChooseSplit => {
                            self.active_layout_is_split()
                        }
                        Shortcut::SwapWithSplit => self.can_swap_splits(),
                        Shortcut::MoveTabToPosition => {
                            self.tabs
                                .active_group_id()
                                .is_some_and(|group| self.tabs.can_reposition(group))
                                && self.can_open_window_dialog()
                        }
                        Shortcut::Select(index) => index < tab_count,
                        _ => false,
                    };
                    rows.push(Row {
                        id,
                        label: binding.label.into(),
                        chord: String::new(),
                        enabled,
                    });
                    rows.last_mut().unwrap()
                }
            };
            let current = appearance.shortcuts.get(binding);
            row.chord = current.map(|chord| chord.to_string()).unwrap_or_default();
            match shortcut {
                Shortcut::CommandInView(operation, _) => {
                    let target = origin.zip(frame.as_ref().and_then(|f| operation.target(f)));
                    row.enabled = target.is_some_and(|(source, link)| match operation {
                        InView::SaveOutput => self.export.pending.is_none(),
                        InView::InsertCommand => frame
                            .as_ref()
                            .is_some_and(|f| self.can_insert_shell_text(source, f)),
                        InView::Collect => self.can_open_ssh_scratchpad(source),
                        InView::Manual => {
                            self.captured_reference_query(source.pane, link).is_some()
                        }
                        _ => true,
                    });
                    row.id = CommandId::CommandInView(operation, target);
                }
                Shortcut::ToggleTabSidebar => {
                    row.label = tab_sidebar::command_label(
                        appearance.interaction.tab_sidebar,
                        self.width,
                        self.windows.borrow().focus_mode(),
                    )
                    .into();
                    row.enabled = true;
                }
                Shortcut::TabSidebarWidth(_)
                | Shortcut::FitTabSidebar
                | Shortcut::ExpandSidebarTabs(_) => {
                    row.enabled =
                        self.sidebar_option_enabled(shortcut, appearance.tab_sidebar_width);
                }
                Shortcut::TestConnection(_) => {
                    row.id =
                        CommandId::Shortcut(Shortcut::TestConnection(self.active_profile_editor()));
                    row.enabled = self.can_open_window_dialog()
                        && self
                            .tabs
                            .active()
                            .is_some_and(|tab| tab.page.can_test_connection());
                }
                Shortcut::MovePaneToNewWindow => {
                    row.id = CommandId::MovePaneToNewWindow(pane);
                    row.enabled = self.can_detach_pane_to_window();
                }
                Shortcut::ReopenClosedTab => {
                    let closed = self
                        .closed_tabs
                        .back()
                        .filter(|tab| !tab.is_opening())
                        .map(|tab| tab.group);
                    row.enabled = closed.is_some();
                    row.id = CommandId::ReopenClosedTab(closed);
                }
                Shortcut::ReopenClosedPane => {
                    let closed = self.closed_panes.back().map(|pane| pane.id);
                    row.enabled = closed.is_some();
                    row.id = CommandId::ReopenClosedPane(closed);
                }
                Shortcut::FocusPreviousPane => {
                    row.enabled = previous.window.is_some();
                    row.id = CommandId::FocusPreviousPane(previous.window);
                }
                Shortcut::FocusLastUsedSplit => {
                    row.enabled = previous.split.is_some();
                    row.id = CommandId::FocusLastUsedSplit(previous.split);
                }
                Shortcut::PaneHistory { forward } => {
                    let target = self.tabs.pane_history(forward, AppTab::visited_terminal);
                    row.enabled = target.is_some();
                    row.id = CommandId::PaneHistory(forward, target);
                }
                Shortcut::FocusUnread { previous } => {
                    let target = unread.get(previous);
                    row.enabled = target.is_some();
                    row.id = CommandId::FocusUnread(previous, target);
                }
                Shortcut::FocusWaiting { previous } => {
                    let target = waiting.get(previous);
                    row.enabled = target.is_some();
                    row.id = CommandId::FocusWaiting(previous, target);
                }
                Shortcut::MarkSourceRead => {
                    let target = self.unread_source();
                    row.enabled = target.is_some();
                    row.id = CommandId::MarkSourceRead(target);
                }
                Shortcut::ShowPaneAlerts => {
                    row.enabled = pane.is_some();
                    row.id = CommandId::ShowPaneAlerts(pane);
                }
                shortcut if let Some(destination) = directory_split::destination(shortcut) => {
                    row.id = CommandId::OpenInDirectory(destination, directory_split.clone());
                }
                shortcut
                    if let Some(destination) = directory_split::shared_destination(shortcut) =>
                {
                    row.enabled = shared_ssh.is_some();
                    row.id = CommandId::OpenOnSshConnection(destination, shared_ssh);
                }
                Shortcut::CopyCurrentDirectory => {
                    row.id = CommandId::CopyCurrentDirectory(directory_split.clone());
                }
                Shortcut::RenamePane => row.id = CommandId::RenamePane(rename_target),
                Shortcut::ClearScrollback => {
                    row.id = CommandId::ClearScrollback(pane);
                }
                Shortcut::CopyOneLine => {
                    row.id = CommandId::CopySelection(origin, keyboard_copy::Format::OneLine);
                    row.enabled = selection;
                }
                Shortcut::CopyPaneText(format) => {
                    row.id = CommandId::CopyPaneText(origin, format);
                    row.enabled = self.export.pending.is_none()
                        && live.is_some_and(|tab| !tab.browsing_sessions() && !tab.device_busy);
                }
                Shortcut::CopySelectionMarkdown => {
                    row.id = CommandId::CopySelection(origin, keyboard_copy::Format::Markdown);
                    row.enabled = selection;
                }
                Shortcut::PasteOneLine => {
                    row.id = CommandId::Clipboard(origin, clipboard_paste::Mode::OneLine);
                }
                Shortcut::ComposeCommand => {
                    row.id = CommandId::Compose(origin);
                    row.enabled = self.can_compose(origin);
                }
                Shortcut::SelectAll => {
                    row.id = CommandId::SelectAll(origin);
                    row.enabled = self.copy_mode_target().is_some();
                }
                Shortcut::Find | Shortcut::FindNext | Shortcut::FindPrevious => {
                    row.id = CommandId::PaneFind(origin, shortcut);
                }
                Shortcut::ToggleSelectionHighlight | Shortcut::ClearPaneHighlights => {
                    row.id = CommandId::PaneFind(origin, shortcut);
                    row.enabled = self.can_change_pane_highlights(shortcut);
                }
                Shortcut::DuplicateTabLayout
                | Shortcut::DuplicateTabLayoutInCurrentFolders
                | Shortcut::DuplicateTabLayoutInNewWindow
                | Shortcut::RenameTab
                | Shortcut::MoveTabToPosition
                | Shortcut::MoveTabLeft
                | Shortcut::MoveTabRight => {
                    // A click queued on this row must keep its original tab even
                    // when a control client switches tabs before we receive it.
                    row.id = CommandId::TabAction(shortcut, self.tabs.active_group_id());
                }
                Shortcut::SwapPane(direction) => {
                    if let Some(target) = arrangement.get(direction) {
                        row.id = CommandId::SwapPanes(target);
                    }
                }
                Shortcut::SwapWithLargestSplit => {
                    if let Some(target) = arrangement.largest {
                        row.id = CommandId::SwapPanes(target);
                    } else {
                        row.enabled = false;
                    }
                }
                Shortcut::SplitAuto => {
                    if let Some(target) = arrangement.auto_split {
                        row.id = CommandId::SplitAuto(target);
                    } else {
                        row.enabled = false;
                    }
                }
                Shortcut::RotateSplit => {
                    if let Some(target) = &arrangement.rotation {
                        row.id = CommandId::RotateSplit(target.clone());
                    } else {
                        row.enabled = false;
                    }
                }
                Shortcut::BalancePanes => {
                    if let Some(target) = &arrangement.balance {
                        row.id = CommandId::BalancePanes(target.clone());
                    } else {
                        row.enabled = false;
                    }
                }
                Shortcut::ArrangePanes(preset) => {
                    if let Some(target) = arrangement.preset(preset) {
                        row.id = CommandId::ArrangePanes(preset, target.clone());
                    } else {
                        row.enabled = false;
                    }
                }
                Shortcut::ApplyWorkspaceLayout => {
                    row.enabled = arrangement.saved.is_some();
                    if let Some(target) = &arrangement.saved {
                        row.id = CommandId::ApplyWorkspaceLayout(target.clone());
                    }
                }
                Shortcut::UndoPaneLayout | Shortcut::RedoPaneLayout => {
                    let target = if shortcut == Shortcut::UndoPaneLayout {
                        &arrangement.undo
                    } else {
                        &arrangement.redo
                    };
                    row.enabled = target.is_some();
                    if let Some(target) = target {
                        row.id = CommandId::RestorePaneLayout(target.clone());
                    }
                }
                Shortcut::FocusPane(dir) => {
                    row.enabled = self
                        .tabs
                        .active_id()
                        .zip(self.tabs.active_layout())
                        .is_some_and(|(id, layout)| layout.neighbor(id, dir).is_some());
                }
                Shortcut::KeyboardHints | Shortcut::CopyMode => {
                    row.enabled = live.is_some_and(|live| {
                        !live.find.open
                            && !live.device_busy
                            && !live.browsing_sessions()
                            && live.session.frames.load().prompt.is_none()
                    });
                }
                _ => {}
            }
            bindings.push((
                row.id.clone(),
                query::CommandBinding {
                    action: binding.action,
                    current,
                },
            ));
        }
        for (shortcut, label, chord, enabled) in [
            (Shortcut::Copy, "Copy selection", "Ctrl+Shift+C", selection),
            (
                Shortcut::Zoom(1),
                "Increase font size",
                "Ctrl++",
                appearance.font_size < 72.0,
            ),
            (
                Shortcut::Zoom(-1),
                "Decrease font size",
                "Ctrl+-",
                appearance.font_size > 6.0,
            ),
            (Shortcut::ResetZoom, "Reset font size", "Ctrl+0", true),
        ] {
            rows.push(Row {
                id: if shortcut == Shortcut::Copy {
                    CommandId::CopySelection(origin, keyboard_copy::Format::Original)
                } else {
                    CommandId::Shortcut(shortcut)
                },
                label: label.into(),
                chord: chord.into(),
                enabled,
            });
        }
        if self.has_window_group_runs() {
            rows.extend(
                [
                    (WindowRunScope::All, host_groups::WINDOW_RUN_SEARCH_LABEL),
                    (
                        WindowRunScope::ArmedOutputAlerts,
                        host_groups::WINDOW_OUTPUT_ALERT_SEARCH_LABEL,
                    ),
                ]
                .into_iter()
                .map(|(scope, label)| Row {
                    id: CommandId::SearchWindowGroupRuns(scope),
                    label: label.into(),
                    chord: String::new(),
                    enabled: true,
                }),
            );
        }
        let group = self.host_group_command_target();
        let target = group.map_or_else(
            || SavedCommandTarget::Pane(self.saved_command_origin()),
            SavedCommandTarget::Group,
        );
        rows.push(Row {
            id: CommandId::FindSavedCommands(target),
            label: FIND_SAVED_COMMAND_LABEL.into(),
            chord: String::new(),
            enabled: self.saved_command_target_ready(target),
        });
        rows.extend(self.saved_command_rows(target));
        if let Some(group) = group {
            rows.extend(self.roster_commands(group).into_iter().map(|command| Row {
                label: command.label().into(),
                id: CommandId::SshRoster(group, command),
                chord: String::new(),
                enabled: true,
            }));
            rows.push(Row {
                id: CommandId::SearchGroupRecentCommands(group),
                label: host_groups::RECENT_COMMANDS_LABEL.into(),
                chord: String::new(),
                enabled: true,
            });
            if self.group_run_choices(group, "").next().is_some() {
                rows.push(Row {
                    id: CommandId::SearchGroupRuns(group),
                    label: host_groups::FIND_RUN_LABEL.into(),
                    chord: String::new(),
                    enabled: true,
                });
            }
            if let Some((name, sets)) = self.recipient_sets_for_tab(group) {
                rows.push(Row {
                    id: CommandId::ManageRecipientSets(group, name.into()),
                    label: "Manage recipient sets…".into(),
                    chord: String::new(),
                    enabled: true,
                });
                rows.extend(sets.into_iter().flatten().map(|(set, members)| Row {
                    id: CommandId::ApplyRecipientSet(
                        group,
                        host_groups::RecipientSetOffer {
                            group: name.into(),
                            name: set.clone(),
                            members: members.clone(),
                        },
                    ),
                    label: format!("Apply recipient set · {set}"),
                    chord: String::new(),
                    enabled: true,
                }));
            }
        }
        CommandResults::window(
            rows,
            bindings,
            query,
            self.palette_available_only,
            &self.pinned_palette_actions,
            &self.recent_palette_actions,
            edited,
        )
    }

    pub(super) fn saved_command_target_ready(&self, target: SavedCommandTarget) -> bool {
        match target {
            SavedCommandTarget::Pane(origin) => {
                origin.is_some() && self.saved_command_origin() == origin
            }
            SavedCommandTarget::Group(group) => self.host_group_command_target() == Some(group),
        }
    }

    fn saved_command_rows(&self, target: SavedCommandTarget) -> impl Iterator<Item = Row> + '_ {
        let enabled = self.saved_command_target_ready(target);
        self.saved_commands.entries().iter().map(move |entry| {
            let (action, id) = match target {
                SavedCommandTarget::Pane(origin) => (
                    "Insert command",
                    CommandId::SavedCommand(origin, entry.clone()),
                ),
                SavedCommandTarget::Group(group) => (
                    "Load group command",
                    CommandId::GroupSavedCommand(group, entry.clone()),
                ),
            };
            Row {
                id,
                label: format!("{action} · {}", entry.name),
                chord: String::new(),
                enabled,
            }
        })
    }

    pub(super) fn saved_library_rows(&self, target: SavedCommandTarget, query: &str) -> Vec<Row> {
        saved_text::filter(self.saved_command_rows(target).collect(), query)
    }

    pub(super) fn group_recent_command_rows(
        &self,
        group: TabId,
        query: &str,
        fuzzy: bool,
    ) -> Vec<Row> {
        self.recent_group_commands(group, query, fuzzy)
            .map(|(submission, command)| Row {
                id: CommandId::GroupRecentCommand(group, submission),
                label: approval_multiline_text(command),
                chord: String::new(),
                enabled: true,
            })
            .collect()
    }

    pub(super) fn run_palette_command(
        &mut self,
        id: CommandId,
        action: pane_picker::CommandAction,
        ctx: &ComponentContext<Self>,
    ) {
        let manual_lookup = match &id {
            CommandId::OpenSavedManual(_) => self.take_saved_manual_lookup(),
            _ => None,
        };
        if let CommandId::OpenScrollbackBookmark(origin, screen, key) = id {
            return self.reveal_bookmark(origin, screen, key, ctx);
        }
        let history_search = match &id {
            CommandId::OpenWindowCommand(target, hit) => {
                self.window_history_return(*target, hit.as_deref())
            }
            _ => None,
        };
        if !matches!(
            id,
            CommandId::SwitchWorkspace(_)
                | CommandId::FocusRunningCommand(..)
                | CommandId::ResumeCommandDraft(..)
                | CommandId::UsePaneLayout(_)
                | CommandId::ChooseDiagnosticBaseline(_)
        ) {
            self.close_picker(ctx);
        }
        let message = match id {
            CommandId::UnavailablePin(_) => return,
            CommandId::ChooseDropDownHeight => return self.open_drop_down_height(ctx),
            CommandId::ChooseScrollbackPosition(origin) => {
                if let Some(origin) = origin
                    && let Some(view) = self.position_view(origin)
                {
                    self.open_scrollback_position(origin, view, ctx);
                }
                return;
            }
            CommandId::GoToScrollbackPosition(origin, offered, row) => {
                if let Some(view) = self.position_view(origin)
                    && scrollback_position::retained(offered, view, row)
                    && let Some(AppTab {
                        page: Page::Terminal(tab),
                        ..
                    }) = self.tabs.active()
                {
                    let _ = tab.session.input.send(offered.jump_to(row));
                }
                return;
            }
            CommandId::ChooseTitleBar => return self.open_title_bar_picker(ctx),
            CommandId::SetTabPlacement(index) => Message::TabPlacement(Some(index)),
            CommandId::PlaceTab(choice) => Message::PlaceTab(choice),
            CommandId::SetTabWidth(index) => Message::TabWidth(Some(index)),
            CommandId::SetTabNumbers(index) => Message::TabNumbers(Some(index)),
            CommandId::SetToolbarMode(index) => Message::ToolbarMode(Some(index)),
            CommandId::FindSavedManuals => return self.open_saved_manual_search(ctx),
            CommandId::FindMatchingProfiles(address) => {
                return self.find_matching_profiles(Some(&address), ctx);
            }
            CommandId::ReviewRecentAddress(address, _) => {
                return self.show_quick_connect(Some(address), ctx);
            }
            CommandId::FindSavedDiagnostics => {
                return self.open_saved_diagnostics_picker(Search::SavedDiagnostics, ctx);
            }
            CommandId::FindSavedLogBookmarks => return self.open_saved_log_bookmark_search(ctx),
            CommandId::OpenSavedLogBookmark(target) => {
                self.open_saved_health_log_bookmark(target, ctx);
                return;
            }
            CommandId::CompareDiagnosticHistory => {
                return self.open_saved_diagnostics_picker(Search::CompareDiagnosticHistory, ctx);
            }
            CommandId::OpenHistoryDiagnostic(entry) => {
                self.command_reference.close();
                self.open_history_diagnostic(&entry.artifact, ctx);
                return;
            }
            CommandId::OpenHistoryComparison(comparison) => {
                if self.saved_diagnostic_search_status().is_none() {
                    self.command_reference.close();
                    self.reopen_diagnostic_comparison(&comparison, ctx);
                }
                return;
            }
            CommandId::ChooseDiagnosticBaseline(entry) => {
                return self.choose_diagnostic_baseline(entry, ctx);
            }
            CommandId::CompareHistoryDiagnostics([before, after]) => {
                self.command_reference.close();
                self.compare_history_diagnostics([&before.artifact, &after.artifact], ctx);
                return;
            }
            CommandId::UseDeploymentInput(tab, revision, input, entry) => {
                return self.use_deployment_input_from_history(
                    tab,
                    revision,
                    input,
                    &entry.artifact,
                    ctx,
                );
            }
            CommandId::FindSavedCommands(target) => {
                if self.saved_command_target_ready(target) {
                    self.open_saved_command_library(target, ctx);
                }
                return;
            }
            CommandId::SwitchWorkspace(name) => {
                return self.switch_workspace_from_picker(name, ctx);
            }
            CommandId::UsePaneLayout(choice) => return self.use_saved_layout(choice, ctx),
            CommandId::OpenSavedManual(entry) => {
                if let Some(lookup) = manual_lookup {
                    self.open_saved_manual_from_palette(lookup, entry);
                }
                return;
            }
            CommandId::RenamePane(target) => tab_title::show_pane(target),
            CommandId::SaveLiveProfile(kind, origin) => live_profile::open(kind, origin),
            CommandId::CopySshAddress(origin) => return self.copy_ssh_address(origin),
            CommandId::CopySshRoute(target) => return self.copy_ssh_route(target),
            CommandId::SshSetupStatus(target) => {
                Message::CommandReference(command_reference::Action::SetupStatus(target))
            }
            CommandId::SetupSshProfile(origin, account, section) => {
                if self.paste_origin() == Some(origin) {
                    let target = command_reference::ToolPane {
                        pane: origin.pane,
                        generation: origin.connection,
                    };
                    if let Err(error) = self.open_live_profile_setup(&account, target, section, ctx)
                    {
                        self.window_error = Some(error.into());
                    }
                }
                return;
            }
            CommandId::QuickConnectSelection(origin) => {
                Message::QuickConnect(quick_connect::Action::FromSelection(origin))
            }
            CommandId::FindSelectedInHealth(origin, item) => {
                return self.find_selected_in_health(origin, item, ctx);
            }
            CommandId::ReopenClosedTab(group) => Message::ReopenClosedTab(group),
            CommandId::ReopenTabFromHistory(group) => return self.reopen_closed_tab(group, ctx),
            CommandId::ReopenPaneFromHistory(id) => return self.reopen_closed_pane(id, false, ctx),
            CommandId::ReopenClosedPane(id) => Message::ReopenClosedPane(id),
            CommandId::FocusPreviousPane(target) | CommandId::FocusLastUsedSplit(target) => {
                previous_pane::message(target)
            }
            CommandId::PaneHistory(_, target) => {
                target.map_or(Message::ControlIdle, Message::FollowPaneHistory)
            }
            CommandId::FocusAlert(arrival, target) => {
                return self.focus_alert(arrival, target, ctx);
            }
            CommandId::ShowPaneAlerts(pane) => {
                pane.map_or(Message::ControlIdle, attention::open_pane)
            }
            CommandId::MarkSourceRead(target) => {
                if let Some(target) = target {
                    self.mark_source_read(target);
                }
                return;
            }
            CommandId::FocusUnread(previous, offered) => {
                if let Some(target) = offered
                    && self.unread_destinations().get(previous) == Some(target)
                {
                    self.focus_source(target, ctx);
                }
                return;
            }
            CommandId::FocusWaiting(previous, offered) => {
                if let Some(target) = offered
                    && self.waiting_destinations().get(previous) == Some(target)
                {
                    self.focus_source(target, ctx);
                }
                return;
            }
            CommandId::PaneColorScheme(pane, scheme) => Message::PaneColorScheme(pane, scheme),
            CommandId::LocalForward(origin) => local_forwards::open(origin),
            CommandId::OpenInDirectory(destination, target) => {
                directory_split::message(destination, target.as_ref())
            }
            CommandId::OpenOnSshConnection(destination, target) => {
                directory_split::shared_message(destination, target)
            }
            CommandId::OpenExplorer(target) => directory_split::explorer_message(target.as_ref()),
            CommandId::SaveFolderShortcut(Some(origin)) => Message::SaveFolderShortcut(origin),
            CommandId::SaveFolderShortcut(None) => return,
            CommandId::DuplicateProfileInFolder(Some(origin)) => {
                Message::DuplicateProfileInFolder(origin)
            }
            CommandId::DuplicateProfileInFolder(None) => return,
            CommandId::CopyCurrentDirectory(target) => {
                directory_split::copy_message(target.as_ref())
            }
            CommandId::Clipboard(origin, mode) => mode.start(origin),
            CommandId::SavedCommand(Some(origin), entry) => {
                return self.insert_saved_command(origin, entry, ctx);
            }
            CommandId::SavedCommand(None, _) => return,
            CommandId::GroupSavedCommand(group, entry) => {
                Message::HostGroup(host_groups::Action::LoadSavedCommand(group, entry))
            }
            CommandId::SearchGroupRecentCommands(group) => {
                Message::HostGroup(host_groups::Action::OpenRecentCommands(group))
            }
            CommandId::GroupRecentCommand(group, submission) => {
                Message::HostGroup(host_groups::Action::LoadRecentCommand(group, submission))
            }
            CommandId::SearchGroupRuns(group) => {
                Message::HostGroup(host_groups::Action::OpenRunPicker(group))
            }
            CommandId::GroupRun(group, run) => {
                Message::HostGroup(host_groups::Action::ViewSubmission(group, run))
            }
            CommandId::SearchWindowGroupRuns(scope) => {
                self.open_window_group_run_picker(scope, ctx);
                return;
            }
            CommandId::WindowGroupRun(scope, group, run) => {
                self.open_window_group_run(scope, group, run, ctx);
                return;
            }
            CommandId::FocusTab(window, group) => {
                return self.request_window_tab(window, group, ctx);
            }
            CommandId::FocusWindow(window) => {
                return self.request_window_result(window, tab_windows::SearchTarget::Window);
            }
            CommandId::FocusRunningCommand(pane, target) => {
                self.focus_running_command(pane, target, ctx);
                return;
            }
            CommandId::OpenWindowCommand(target, hit) => {
                if !self.open_command_history_preview(
                    target.pane,
                    Some(target.link),
                    hit,
                    history_search,
                    ctx,
                ) {
                    self.window_error =
                        Some("That command is no longer retained in its source pane.".into());
                }
                return;
            }
            CommandId::OpenSavedHostGroup(name, members) => {
                Message::HostGroup(host_groups::Action::OpenNamedGroup { name, members })
            }
            CommandId::ReviewSavedHostGroup(offer) => {
                Message::HostGroup(host_groups::Action::ReviewNamedGroup(offer))
            }
            CommandId::ManageRecipientSets(group, name) => {
                Message::HostGroup(host_groups::Action::RecipientSets(
                    group,
                    host_groups::RecipientSetAction::OpenFromPalette(name),
                ))
            }
            CommandId::ApplyRecipientSet(group, offer) => {
                Message::HostGroup(host_groups::Action::RecipientSets(
                    group,
                    host_groups::RecipientSetAction::ApplyFromPalette(offer),
                ))
            }
            CommandId::SshRoster(group, command) => Message::HostGroup(command.into_action(group)),
            CommandId::TabAction(shortcut, group) => {
                bind_tab_action(Message::Shortcut(shortcut), group)
            }
            CommandId::SetTabPinned(group, pinned) => group.map_or(Message::ControlIdle, |group| {
                Message::SetTabPinned(group, pinned)
            }),
            CommandId::SetTabColor(group, color) => Message::SetTabColor(group, color),
            CommandId::CloseTabs(offer) => offer.map_or(Message::ControlIdle, Message::CloseTabs),
            CommandId::SwapPanes(target) => Message::SwapPanes(target),
            CommandId::SplitAuto(target) => Message::SplitAuto(target),
            CommandId::RotateSplit(target) => Message::RotateSplit(target),
            CommandId::BalancePanes(target) => Message::BalancePanes(target, None),
            CommandId::ArrangePanes(preset, target) => Message::BalancePanes(target, Some(preset)),
            CommandId::ApplyWorkspaceLayout(target) => Message::ChoosePaneLayout(target),
            CommandId::RestorePaneLayout(target) => Message::RestorePaneLayout(target),
            CommandId::SharedFolders(Some(pane)) => {
                Message::FolderShare(folder_shares::Action::Open(pane))
            }
            CommandId::SharedFolders(None) => return,
            CommandId::RestartExited(Some(exit)) => Message::RestartExited(exit),
            CommandId::RestartExited(None) => return,
            CommandId::StopSshAttempt(attempt) => Message::StopSshAttempt(attempt),
            CommandId::RetrySshNow(retry) => Message::RetrySshNow(retry),
            CommandId::DisconnectSsh(target) => {
                Message::DisconnectSsh(disconnect_ssh::Action::Review(target))
            }
            CommandId::SaveScrollback(pane) => {
                Message::Export(text_export::Action::StartScrollback(pane))
            }
            CommandId::CopyPaneText(origin, format) => {
                Message::Export(text_export::Action::CopyPaneText(origin, format))
            }
            CommandId::PaneText(request) => return self.capture_pane_text_action(request, ctx),
            CommandId::OpenSshScratchpad(origin) => return self.open_ssh_scratchpad(origin, ctx),
            CommandId::ReviewCheckSet(origin, set) => {
                return self.review_palette_check_set(origin, &set, ctx);
            }
            CommandId::ExplainViewport(origin) => origin.map_or(Message::ControlIdle, |origin| {
                Message::OpenRouter(openrouter_assistance::Action::ExplainViewport(origin))
            }),
            CommandId::ExplainLast(target) => target.map_or(Message::ControlIdle, |target| {
                Message::OpenRouter(openrouter_assistance::Action::ExplainLast(target))
            }),
            CommandId::AttachInView(target) => {
                Message::OpenRouter(openrouter_assistance::Action::AttachInView(target))
            }
            CommandId::AttachLast(target) => target.map_or(Message::ControlIdle, |target| {
                Message::OpenRouter(openrouter_assistance::Action::AttachLast(target))
            }),
            CommandId::AttachReviewed(target) => target.map_or(Message::ControlIdle, |target| {
                Message::OpenRouter(openrouter_assistance::Action::AttachReviewed(target))
            }),
            CommandId::AttachSelected(target) => target.map_or(Message::ControlIdle, |target| {
                Message::OpenRouter(openrouter_assistance::Action::AttachSelected(target))
            }),
            CommandId::PaneImage(pane, destination) => {
                Message::Export(text_export::Action::StartPaneImage(pane, destination))
            }
            CommandId::ClearScrollback(pane) => {
                pane.map_or(Message::ControlIdle, Message::ClearScrollback)
            }
            CommandId::ScrollMark(origin, action) => Message::ScrollMark(origin, action),
            CommandId::ScrollVisiblePage(origin, older) => {
                Message::ScrollVisiblePage(origin, older)
            }
            CommandId::CompareRunInView(target) => return self.compare_run_in_view(target, ctx),
            CommandId::CommandReferenceInView(action) => {
                return self.apply_command_reference(action, ctx);
            }
            CommandId::CommandInView(operation, target) => {
                Message::History(command_history::Action::InView(operation, target))
            }
            CommandId::FindScrollbackBookmark(scope) => {
                return self.open_bookmark_search(scope, ctx);
            }
            CommandId::FindSftpFolder(scope, Some(origin)) => {
                return self.open_sftp_folder_search(origin, scope, ctx);
            }
            CommandId::OpenSftpFolder(origin, source, path)
                if self.sftp_folder_origin(source.scope()) == Some(origin) =>
            {
                let resume = (action == pane_picker::CommandAction::ResumeFile)
                    .then(|| self.sftp_resume_position(origin, &source, &path))
                    .flatten();
                Message::Files(FileAction::OpenSftpFolder(
                    origin.pane,
                    origin.connection,
                    source,
                    path,
                    match action {
                        pane_picker::CommandAction::Browse => file_drawer::PickerOpen::Reveal,
                        pane_picker::CommandAction::FollowLog => {
                            file_drawer::PickerOpen::Preview(file_drawer::LogStart::Follow)
                        }
                        _ => resume.map_or(
                            file_drawer::PickerOpen::Preview(file_drawer::LogStart::Page(None)),
                            file_drawer::PickerOpen::Resume,
                        ),
                    },
                ))
            }
            CommandId::FindSftpFolder(_, None) | CommandId::OpenSftpFolder(..) => return,
            CommandId::OpenSftpDocument(view, Some(origin))
                if self.sftp_document_origin() == Some(origin) =>
            {
                Message::Files(FileAction::OpenFilePath(
                    origin.pane,
                    origin.connection,
                    view,
                ))
            }
            CommandId::OpenSftpDocument(..) => return,
            CommandId::UploadCopiedHere(Some(offered))
                if self.sftp_upload_origin().as_ref() == Some(&offered) =>
            {
                let (origin, path) = offered;
                Message::Files(FileAction::UploadCopiedHere(
                    origin.pane,
                    origin.connection,
                    path,
                ))
            }
            CommandId::UploadCopiedHere(_) => return,
            CommandId::CompareSftpFolder(id, Some(origin))
                if self.sftp_document_origin() == Some(origin) =>
            {
                Message::Files(FileAction::CompareFolderPath(
                    origin.pane,
                    origin.connection,
                    id,
                ))
            }
            CommandId::CompareSftpFolder(..) => return,
            CommandId::FindSavedSftpCopies(Some(origin))
                if self.sftp_saved_copy_origin() == Some(origin) =>
            {
                Message::Files(FileAction::OpenSavedSftpCopies(
                    origin.pane,
                    origin.connection,
                ))
            }
            CommandId::FindSavedSftpCopies(_) => return,
            CommandId::RecoverOfflineSftpCopies => {
                Message::OfflineSftpCopies(file_drawer::recent_copies::Action::Show)
            }
            CommandId::ResumeDraft(tab, draft) => {
                return self.resume_draft(tab, draft, ctx);
            }
            CommandId::ResumeCommandDraft(tab, origin) => {
                return self.resume_command_draft(tab, origin, ctx);
            }
            CommandId::OpenSavedFileComparison => {
                Message::SavedFileComparison(file_drawer::comparison_archive::Action::Open)
            }
            CommandId::OpenSavedFolderComparison => {
                Message::SavedFolderComparison(file_drawer::folder_report::saved::Action::Open)
            }
            CommandId::OpenDeploymentEvidence => Message::SavedFolderComparison(
                file_drawer::folder_report::saved::Action::OpenBundle,
            ),
            CommandId::CompareDeploymentEvidence => Message::SavedFolderComparison(
                file_drawer::folder_report::saved::Action::CompareBundles,
            ),
            CommandId::OpenDeploymentComparisonBundle => Message::SavedFolderComparison(
                file_drawer::folder_report::saved::Action::OpenComparisonBundle,
            ),
            CommandId::FindProfileForShortcut => {
                return self.start_profile_search(ProfileDestination::WindowsShortcut, ctx);
            }
            CommandId::ChoosePowerShellFolder => return self.choose_powershell_folder(ctx),
            CommandId::FindSavedSftpSearch(Some(origin)) => {
                return self.open_saved_sftp_search_picker(origin, ctx);
            }
            CommandId::RunSavedSftpSearch(origin, choice)
                if self.sftp_saved_search_origin() == Some(origin) =>
            {
                Message::Files(FileAction::RunSavedSftpSearch(
                    origin.pane,
                    origin.connection,
                    choice,
                ))
            }
            CommandId::FindSavedSftpSearch(None) | CommandId::RunSavedSftpSearch(..) => return,
            CommandId::OpenScrollbackBookmark(..) => unreachable!(),
            CommandId::SelectAll(origin) => Message::SelectAll(origin),
            CommandId::PaneFind(origin, shortcut) => Message::PaneFind(origin, shortcut),
            CommandId::Compose(origin) => Message::Compose(origin),
            CommandId::CopySelection(origin, format) => Message::CopySelection(origin, format),
            CommandId::CommandNotification(origin, rule, enabled) => {
                attention::set_command_notification(origin, rule, enabled)
            }
            CommandId::SshDisconnects(pane, enabled) => {
                attention::set_ssh_disconnects(pane, enabled)
            }
            CommandId::WatchOutput(offer, choice) => attention::output::message(offer, choice),
            CommandId::Profile(label) => Message::ProfileMenu(label),
            CommandId::LaunchProfile(destination, name, _) => {
                match destination {
                    ProfileDestination::Tab => {
                        if let Some(source) = self.catalog.source(&name) {
                            self.open(name.clone(), source, Some(name), ctx);
                        }
                    }
                    ProfileDestination::WindowsShortcut => {
                        self.save_profile_shortcut(name, None, ctx)
                    }
                    ProfileDestination::Window => {
                        if let Some(source) = self.catalog.source(&name)
                            && let Err(error) = self.open_child_window(
                                tab_windows::ChildLaunch::Profile {
                                    name,
                                    source: Box::new(source),
                                    grid: None,
                                },
                                ctx,
                            )
                        {
                            self.window_error = Some(format!("Opening another window: {error}"));
                        }
                    }
                    ProfileDestination::Split { axis, origin }
                        if self.move_source() == Some(origin) =>
                    {
                        self.split_pane(axis, Some(name), ctx);
                    }
                    ProfileDestination::Split { .. } => {}
                    ProfileDestination::Jump { origin } => self.review_jump_profile(origin, name),
                }
                return;
            }
            CommandId::Menu(label) => tab_menu_message(label),
            CommandId::MoveTabToExistingWindow(group, window) => {
                Message::MoveTabToExistingWindow(group, window)
            }
            CommandId::MovePaneToNewWindow(pane) => Message::MovePaneToNewWindow(pane),
            CommandId::BroadcastTyping(action) => Message::BroadcastTyping(action),
            CommandId::Recording(choice) => recordings::invoke(choice),
            CommandId::Shortcut(Shortcut::SshHealth) => Message::Health(health::Action::Open),
            CommandId::Shortcut(Shortcut::SftpFiles) => Message::Files(FileAction::Toggle),
            CommandId::Shortcut(shortcut) => Message::Shortcut(shortcut),
        };
        let tab_switch = matches!(
            &message,
            Message::Shortcut(Shortcut::NextTab | Shortcut::PreviousTab)
        );
        self.update(message, ctx);
        // Invoking from the palette has no switcher modifier to release.
        if tab_switch {
            self.finish_switcher(true, ctx);
        }
    }
}

impl AppTab {
    fn stashed_draft_row(&self, id: TabId, expected: Option<u64>) -> Option<Row> {
        let Page::Terminal(tab) = &self.page else {
            return None;
        };
        let (serial, name) = tab.files.stashed_draft()?;
        if expected.is_some_and(|expected| expected != serial) {
            return None;
        }
        Some(Row::sftp_draft(
            id,
            serial,
            tab.session.pane_id,
            &self.label,
            name,
        ))
    }
}

impl TerminalApp {
    pub(super) fn reviewed_draft_rows(
        &self,
        drafts: &[(TabId, close_review::Draft)],
        commands: &[(TabId, clipboard_paste::Origin)],
        query: &str,
    ) -> Vec<Row> {
        let headers = self.tabs.headers();
        let rows = drafts
            .iter()
            .filter_map(|&(id, draft)| {
                let tab = self.tabs.get(id)?;
                match draft {
                    close_review::Draft::Sftp(serial) => tab.stashed_draft_row(id, Some(serial)),
                    _ => {
                        // Keep connection fields and launch arguments out of
                        // search. Revalidate changes when the row is invoked.
                        let (kind, name) = match (draft, &tab.page) {
                            (close_review::Draft::QuickConnect, Page::QuickConnect(_)) => {
                                ("Quick Connect", "")
                            }
                            (close_review::Draft::SshProfile, Page::NewProfile(form)) => {
                                ("SSH profile", form.name.as_str())
                            }
                            (close_review::Draft::LocalProfile, Page::LocalProfile(form)) => {
                                ("local profile", form.name())
                            }
                            (close_review::Draft::Workspace, Page::Workspaces(page))
                                if page.has_tab_changes() =>
                            {
                                ("workspace layout", "")
                            }
                            _ => return None,
                        };
                        let index = headers.iter().position(|entry| entry.id == id)? + 1;
                        let mut label = format!("Resume {kind}");
                        if !name.trim().is_empty() {
                            label.push_str(" · ");
                            label.push_str(&w11term::diagnostic_text::approval_text_preview(
                                name, 64,
                            ));
                        }
                        Some(Row {
                            id: CommandId::ResumeDraft(id, draft),
                            label: format!("{label} · tab {index}"),
                            chord: String::new(),
                            enabled: true,
                        })
                    }
                }
            })
            .chain(commands.iter().filter_map(|&(id, origin)| {
                if self.hidden_command_draft(id) != Some(origin) {
                    return None;
                }
                let Page::Terminal(live) = &self.tabs.get(id)?.page else {
                    return None;
                };
                // Never index terminal titles, connection arguments or the command.
                let name = live.profile_name.as_deref().unwrap_or(
                    if matches!(live.source, Source::Local(_)) {
                        "PowerShell"
                    } else {
                        "SSH"
                    },
                );
                Some(Row::command_draft(id, origin, name))
            }))
            .collect();
        filter_commands(rows, query)
    }
}

pub(super) fn search_help(height: f64, mode: Search) -> View {
    let (heading, tips) = match mode {
        Search::Profiles(_) => (
            "Profile search syntax",
            [
                "F2 shows details. F4 finds open panes. F5 tests SSH. F6 toggles a pin. F7 changes where to open. Ctrl+Shift+C copies the address. Ctrl+Enter edits.",
                "Try is:open, is:multiple, is:pinned, is:startup, type:ssh, type:local, has:jump or color:blue.",
                "Try auth:key, auth:agent, auth:certificate, auth:password, auth:vault, auth:interactive or auth:none.",
                "Try host:example.org user:ops port:22 via:gateway. Use host:^example.org$ for an exact hostname.",
                "north | west matches either term. 'is:pinned searches for those literal words.",
            ],
        ),
        Search::Tabs => (
            "Tab search syntax",
            [
                "Search titles, profiles, folders or user@host:port. Try is:pinned, is:unread, is:split, is:zoomed or color:blue.",
                "'cockpit matches a literal substring. 'tools' matches a whole word. Try has:status, is:working, is:waiting, is:paused, is:error or is:done.",
                r"Tab 2 selects exactly the second position. Tab\ 2 searches for the phrase.",
                "!logs excludes a term. tools | build matches either term.",
                "Use cwd:here for this folder, ssh:here for this login or addr:here for this SSH address. F4 previews panes. Ctrl+Enter focuses the match.",
            ],
        ),
        Search::Windows => (
            "Window search syntax",
            [
                "Search any tab title, name, Ctrl+Alt+F8, minimized, drop-down 60%, fullscreen, focus mode or always on top.",
                "'fleet matches a literal substring. 'build' matches a whole word. Try has:status, is:working, is:waiting, is:paused, is:error or is:done.",
                r"^production matches the start of a name. ^window\ 2$ matches the window number.",
                "!logs excludes a term. fleet | admin matches either term.",
                "Try Tab 3, is:unread or color:blue. F4 previews the match. Ctrl+Enter jumps to it. Enter keeps the active tab.",
            ],
        ),
        Search::ClosedPanes => (
            "Closed pane search syntax",
            [
                "bld matches Build by letters in order.",
                "'logs matches a literal substring. 'logs' matches a whole word.",
                "^ops matches the start of a name. :2222$ matches the SSH port.",
                "!scratch excludes a term. build | logs matches either term.",
                "Search by name, profile, SSH address or last folder. Shift+Enter reopens there.",
            ],
        ),
        Search::RecentAddresses => (
            "Recent SSH addresses",
            [
                "F3 finds saved profiles. F4 finds open panes. Ctrl+Shift+C copies the address.",
                "Search by saved profile name, username, host or port. The default port is 22.",
                "prdn matches production by letters in order. !test excludes a term.",
                "^ops matches the start of a field. :2222$ matches the SSH port.",
                "Enter opens Quick Connect. Ctrl+Enter starts a new profile. Esc goes back.",
            ],
        ),
        Search::Alerts => (
            "Alert search syntax",
            [
                "Search open sources by message or name. Newest first.",
                "Try is:unread type:ssh. For commands use exit:failed, exit:17 or exit:unknown.",
                "Filter by pane:17, run:3 or local date with on:2026-12-13, before: or after:.",
                "F9 previews output. Ctrl+Enter opens command history. F6 marks read or unread. Ctrl+Shift+C copies.",
                "Enter focuses the source without marking it read. Esc goes back.",
            ],
        ),
        Search::ReviewedDrafts => (
            "Unsaved drafts",
            [
                "The palette searches this window. A close request shows just the affected drafts.",
                "Search by filename, profile, form, tab or pane number.",
                "'conf matches a literal substring. !test excludes a term.",
                "Enter resumes the selected draft without saving it.",
                "Esc returns to the current tab. All panes remain open.",
            ],
        ),
        Search::ClosedTabs => (
            "Closed tab search syntax",
            [
                "oprtns matches Operations by letters in order.",
                "'oper matches a literal substring. 'build' matches a whole word.",
                r"^oper matches the start of a name. ^tab\ 1$ matches the former position.",
                "!scratch excludes a term. operations | build matches either term.",
                "Search by name, profile, SSH address or last folder. Shift+Enter restores folders.",
            ],
        ),
        Search::PaneLayouts => (
            "Apply a pane layout",
            [
                "Main pane gives the focused shell 60% of the width or height.",
                "Start with is:preset, is:open or is:saved. Try is:preset left.",
                "Borrow a split from an open or saved tab with the same pane count.",
                "Enter applies the layout. Your sessions and keyboard focus stay in place.",
                "Esc cancels. Undo pane layout restores your previous split.",
            ],
        ),
        Search::Workspaces => (
            "Workspace search syntax",
            [
                "is:pinned, is:startup and is:split find pinned, startup and split layouts.",
                "has:command finds SSH startup commands. has:missing finds missing SSH profiles.",
                "bcon matches Build console. 'build matches a literal substring. 'logs' matches a whole word.",
                r"^build\ console$ matches a whole name. ^ops@ :2290$ matches an SSH user and port.",
                "is:split !has:missing excludes broken references. build | ops matches either name.",
            ],
        ),
        Search::CommandHistory => (
            "Command history search syntax",
            [
                "F5 includes other windows. Ctrl+Shift+C copies the command. F2 edits a copy. Shift+Enter inserts the original without running it.",
                "Use cwd:here, ssh:here or addr:here for folder, login or address. F10 filters by the result’s folder. F4 browses it. Shift+F4 starts a shell there.",
                "F6 enables fuzzy search. gst matches git status. ^git matches a prefix. !debug excludes a term. build | test matches either term.",
                "slower:500ms and faster:25% compare with the median of earlier successful runs.",
                "Filter with exit:2 or duration:>=30s. Add out:error to search output with Fuzzy search off.",
            ],
        ),
        Search::RunningCommands => (
            "Running command search syntax",
            [
                "Start with cwd:here for this folder, ssh:here for this login or addr:here for this SSH address.",
                "F6 enables fuzzy search. gst matches git status and 'status' matches a whole word.",
                "Use slower:25% or slower:5s for runs over their median. Combine with duration:>=30s, is:watched or is:unwatched.",
                "^git matches a command prefix. :2290$ matches the end of an SSH address.",
                r"!debug excludes a term. build | test matches either term. Escape spaces with \ as in ^pane\ 2$.",
            ],
        ),
        Search::GroupRecent(_) => (
            "Recent group command search syntax",
            [
                "Press F6 or check Fuzzy search to use search operators.",
                "gst matches git status by letters in order. 'status' matches a whole word.",
                "^git matches a command prefix. !debug excludes a term.",
                r"Use \ to escape spaces or operators. \| finds a literal pipe.",
                "Enter loads the exact command into the draft for review.",
            ],
        ),
        Search::GroupRuns(_) | Search::WindowGroupRuns(WindowRunScope::All) => (
            "Group run search syntax",
            [
                "Press F6 or check Fuzzy search to use search operators.",
                "prb matches probe by letters in order. ^deploy matches a command prefix.",
                "#3 matches run 3 exactly. #3 | #12 matches either run. !#3 excludes run 3.",
                "'probe' matches a whole word. !debug excludes a term.",
                r"Use \ to escape a space or operator. Type '#3 for literal text.",
            ],
        ),
        Search::WindowGroupRuns(WindowRunScope::ArmedOutputAlerts) => (
            "Armed output alert search syntax",
            [
                "Press F6 or check Fuzzy search to use search operators.",
                "dply matches deploy by letters in order in a group name or command.",
                "#3 matches run 3 exactly. #3 | #12 matches either run. !#3 excludes run 3.",
                "'ready' matches a whole word. !debug excludes a term.",
                r"Use \ to escape rule punctuation, as in \^ready\$.",
            ],
        ),
        Search::SavedSftpSearches(_) => (
            "Saved SFTP search syntax",
            [
                "lrgbl matches Large build files by letters in the preset name.",
                "'build matches a literal substring. 'logs' matches a whole word.",
                "^/srv/ limits matches to search roots under /srv. logs$ matches a name or path ending in logs.",
                "!archive excludes a term. build | logs matches either term.",
                r"Use \ to escape a space or operator. Enter runs the saved search.",
            ],
        ),
        Search::SftpFolders(_, SftpFolderScope::RecentFiles) => (
            "Recent SFTP file search syntax",
            [
                "Search pinned files and the last 32 previews on this SSH connection.",
                "mnrs matches main.rs by letters in the filename.",
                "^/srv/ limits the folder. .png$ matches a filename ending in .png.",
                "!archive excludes a term. conf | cfg matches either term.",
                "Enter opens the pin. Shift+Enter resumes the last position. F4 shows the file. Ctrl+Enter toggles a pin.",
            ],
        ),
        Search::SftpFolders(_, SftpFolderScope::RecentLogs) => (
            "Recent SFTP log search syntax",
            [
                "Search pinned logs and the last 32 logs opened on this SSH connection.",
                "srvlg matches server.log by letters in the filename.",
                "^/var/log/ limits the folder. .log$ matches a filename ending in .log.",
                "!archive excludes a term. error | access matches either term.",
                "Enter opens the newest page. Shift+Enter follows it. F4 shows it in Files. Ctrl+Enter toggles a pin.",
            ],
        ),
        Search::SftpFolders(_, scope @ (SftpFolderScope::Bookmarks | SftpFolderScope::Visited)) => {
            (
                match scope {
                    SftpFolderScope::Bookmarks => "SFTP bookmark search syntax",
                    _ => "Visited SFTP folder search syntax",
                },
                [
                    "bldout matches build-output by letters in the folder name. Ctrl+Enter toggles its bookmark.",
                    "'build matches a literal substring. 'logs' matches a whole word.",
                    "^/srv/ limits matches to paths under /srv. logs$ matches a path ending in logs.",
                    r"!archive excludes a term. logs | work matches either. Use \ to escape a space or operator.",
                    "Enter opens SFTP. In a direct SSH shell, Shift+Enter opens a tab. Alt+Right or Alt+Down splits.",
                ],
            )
        }
        Search::Bookmarks(BookmarkScope::Window) => (
            "Window bookmark search syntax",
            [
                "Search marked lines across the tabs and split panes in this window.",
                "Combine a marked phrase with a pane name, profile or SSH address.",
                "^deploy alpha finds lines starting with Deploy and matching alpha.",
                "!omega excludes a term. alpha | omega matches either term.",
                "F2 edits a bookmark. F5 refreshes. Enter jumps to the marked line.",
            ],
        ),
        Search::Bookmarks(BookmarkScope::Pane(..)) => (
            "Scrollback bookmark search syntax",
            [
                "F2 edits a bookmark. F5 refreshes names, lines and positions.",
                "'deploy matches a literal substring. 'alpha' matches a whole word.",
                "^deploy matches the start of the marked line. back$ matches lines in scrollback.",
                "!omega excludes a term. alpha | omega matches either term.",
                r"Use \ to escape a space or operator, as in ^deploy\ alpha.",
            ],
        ),
        Search::SavedManuals => (
            "Saved manual search syntax",
            [
                "tmrgn matches Team rg notes by letters in order.",
                "'notes' matches a whole word. ^team matches the start of a title.",
                "^rg$ matches the command name. ^linux$ matches the platform.",
                "!unavailable hides missing pages. linux | common accepts either platform.",
                r"Use \ to escape a space or operator, as in ^team\ rg\ notes$.",
            ],
        ),
        Search::SavedLogBookmarks => (
            "Saved log bookmark search syntax",
            [
                "stmlstn matches Startup milestone by letters in order.",
                "Search by bookmark name, snapshot filename, or SSH source.",
                "14350 finds bookmarks by their original line number.",
                "!healthy excludes a term. error | restart matches either term.",
                r"Use \ to escape a space or operator, as in ^startup\ milestone$.",
            ],
        ),
        Search::SavedDiagnostics | Search::CompareDiagnosticHistory => (
            "Saved diagnostic search syntax",
            [
                "bldlog matches build-log by letters in order.",
                "'capture matches a literal substring. 'pinned' finds pinned entries.",
                r"Use ^packet\ excerpts$ for the exact type or .pcapng$ for a path ending.",
                "!draft excludes a term. triage | syscall matches either term.",
                if mode == Search::CompareDiagnosticHistory {
                    "Enter chooses the baseline, then the file to compare. Escape returns to the current view."
                } else {
                    "Enter reopens the saved file or pair. Escape returns to the current view."
                },
            ],
        ),
        Search::DeploymentInput(_, _, DeploymentInput::EarlierEvidence) => (
            "Deployment ZIP search syntax",
            [
                "bnr matches blue night rollout by letters in order.",
                "'pinned' finds pinned entries. .zip$ matches a path ending.",
                "Use ^blue to match the start of a filename or !draft to exclude a term.",
                r"Use \ to escape a space or operator, as in blue\ night.",
                "Enter selects the earlier ZIP. Escape keeps the current selection.",
            ],
        ),
        Search::DeploymentInput(_, _, DeploymentInput::SettingsPackage) => (
            "Deployment package search syntax",
            [
                "pfl matches portable fleet by letters in order.",
                "'pinned' finds pinned entries. .w11rollout$ matches a path ending.",
                "Use ^portable to match the start of a filename or !draft to exclude a term.",
                r"Use \ to escape a space or operator, as in portable\ fleet.",
                "Enter chooses the package and asks for a destination folder. Escape returns to the review.",
            ],
        ),
        Search::SavedCommands(target) => (
            "Saved command search syntax",
            [
                "stschk matches Status check by letters in order. ^status matches the start of a name.",
                r"^status\ check$ matches the full name. 'check' matches a whole word.",
                "text: --since searches command lines and shows matching text. text: alone previews all.",
                "!backup excludes a term. status | logs accepts either term.",
                match target {
                    SavedCommandTarget::Pane(_) => {
                        "Enter inserts. F2 fills placeholders. F3 reviews on SSH. F5 drafts a plain or filled command."
                    }
                    SavedCommandTarget::Group(_) => {
                        "Enter loads the original into the group draft. F2 fills placeholders."
                    }
                },
            ],
        ),
        Search::Window => {
            return guide_lines(
                height,
                "Command search syntax",
                [
                    "rnmtb matches Rename tab by letters in order.",
                    "Use is:pinned or is:recent to find favorites and recent actions.",
                    "With the search empty, Ctrl+Up or Ctrl+Down moves a pinned action.",
                    "is:unavailable shows disabled commands when Available actions only is off.",
                    "is:remappable lists actions you can edit with F4.",
                    "F5 drafts a saved command in the pane. For templates, use F2 first.",
                    "Try is:unassigned or is:assigned. is:customized includes cleared shortcuts.",
                    "'raw matches a literal substring. 'tab' matches a whole word.",
                    "^open matches the start of a name. F8$ matches the end of a shortcut.",
                    "!recent excludes a term. tab | pane matches either term.",
                    r"Use \ to escape a space or operator, as in ^rename\ tab.",
                ],
            );
        }
        _ => (
            "Command search syntax",
            [
                "rnmtb matches Rename tab by letters in order.",
                "'raw matches a literal substring. 'tab' matches a whole word.",
                "^open matches the start of a name. F8$ matches the end of a shortcut.",
                "!recent excludes a term. tab | pane matches either term.",
                r"Use \ to escape a space or operator, as in ^rename\ tab.",
            ],
        ),
    };
    search_guide(height, heading, tips)
}

pub(super) fn copy_address_button(
    subject: &str,
    address: Option<&str>,
    click: Callback<()>,
) -> View {
    let hint = address.map_or_else(
        || {
            if subject == "recent SSH" {
                "Select a recent SSH address to copy".to_owned()
            } else {
                format!("Select an SSH {subject} to copy its address")
            }
        },
        |address| format!("Copy SSH address · Ctrl+Shift+C\n{address}"),
    );
    copy_selection_button(
        &format!("Copy selected {subject} address"),
        hint,
        address.is_some(),
        click,
    )
}

pub(super) fn copy_selection_button(
    label: &str,
    hint: String,
    enabled: bool,
    click: Callback<()>,
) -> View {
    title_tools::button(label)
        .grid_column(2)
        .height(32.0)
        .width(32.0)
        .is_enabled(enabled)
        .on_click(click)
        .content(FontIcon::new().glyph("\u{e8c8}"))
        .tooltip_with(title_tools::below(hint))
}

pub(super) fn search_help_button(
    topic: &str,
    visible: bool,
    shortcut: bool,
    click: Callback<()>,
) -> View {
    let verb = if visible { "Hide" } else { "Show" };
    let label = format!("{verb} {topic} search syntax");
    let hint = if shortcut { " · F1" } else { "" };
    Button::new()
        .grid_column(1)
        .style(ButtonStyle::Subtle)
        .automation_name(&label)
        .on_click(click)
        .content("?")
        .tooltip_with(title_tools::below(format!("{label}{hint}")))
}

pub(super) fn search_guide(height: f64, heading: &str, tips: [&str; 5]) -> View {
    guide_lines(height, heading, tips)
}

fn guide_lines<'a>(height: f64, heading: &str, tips: impl IntoIterator<Item = &'a str>) -> View {
    let children = std::iter::once(KeyedView::new(
        "heading",
        TextBlock::new()
            .text(heading)
            .text_wrapping(TextWrapping::Wrap),
    ))
    .chain(tips.into_iter().enumerate().map(|(index, text)| {
        KeyedView::new(
            index,
            TextBlock::new()
                .font_size(13.0)
                .text_wrapping(TextWrapping::Wrap)
                .text(text),
        )
    }));
    ScrollViewer::new()
        .max_height(height)
        .content(StackPanel::new().spacing(3.0).keyed_children(children))
}

pub(super) struct PageLayout<'a> {
    pub(super) page_size: usize,
    help_height: f64,
    details: Option<&'a pane_picker::ProfileDetails>,
    pinned_count: usize,
    recent_count: usize,
    action_status: Option<&'a str>,
    workspace_status: Option<&'a str>,
}

pub(super) fn page_layout<'a>(
    results: &CommandResults,
    mode: Search,
    app: &'a TerminalApp,
) -> PageLayout<'a> {
    let narrow_history = app.width < 520.0;
    let running = app
        .picker
        .as_ref()
        .filter(|_| mode == Search::RunningCommands);
    let show_help = mode.supports_search_syntax()
        && app
            .picker
            .as_ref()
            .is_some_and(|picker| picker.palette_search_help);
    let details = app
        .picker
        .as_ref()
        .map(|picker| &picker.profile_details)
        .filter(|details| {
            mode.is_profiles() && !matches!(details, pane_picker::ProfileDetails::Hidden)
        });
    let help_height = if show_help || details.is_some() {
        ((app.window_height - 232.0) * 0.55).clamp(60.0, 156.0)
    } else {
        0.0
    };
    let search_height = if mode == Search::CommandHistory {
        let base = if !narrow_history {
            268.0
        } else if app
            .picker
            .as_ref()
            .is_some_and(|picker| picker.window_history_scope_visible(app))
        {
            340.0
        } else {
            304.0
        };
        let folder_height = if app
            .picker
            .as_ref()
            .is_some_and(pane_picker::Picker::has_history_folder_filter)
        {
            36.0
        } else {
            0.0
        };
        base + folder_height
            + if app.history_reference.is_some() {
                40.0
            } else {
                0.0
            }
    } else if mode == Search::RunningCommands {
        running.map_or(332.0, pane_picker::Picker::running_controls_height)
    } else if mode == Search::Alerts && app.picker.as_ref().is_some_and(|p| p.alert_output) {
        288.0
    } else if mode.stacks_profile_destination(app.width) {
        194.0
    } else if mode.fuzzy_search_label().is_some() {
        192.0
    } else if matches!(
        mode,
        Search::ClosedTabs | Search::ClosedPanes | Search::SftpFolders(..)
    ) && !results.rows.is_empty()
    {
        196.0
    } else if mode == Search::Window {
        234.0
    } else {
        156.0
    };
    let CommandResults {
        pinned_count,
        recent_count,
        ..
    } = *results;
    let action_status = match mode {
        Search::Window => app.pinned_palette_actions.error.as_deref().or_else(|| {
            results.outside_search.then_some(
                "The edited shortcut is outside this search. Change the search to hide it.",
            )
        }),
        Search::CommandHistory => app
            .picker
            .as_ref()
            .and_then(pane_picker::Picker::history_action_notice),
        Search::RunningCommands => app
            .picker
            .as_ref()
            .and_then(pane_picker::Picker::running_copy_notice),
        Search::Profiles(_) => app
            .picker
            .as_ref()
            .and_then(|p| p.profile_action_status.as_deref()),
        _ => None,
    };
    let workspace_status = app.picker.as_ref().and_then(|picker| {
        picker
            .workspace_status()
            .or_else(|| picker.pane_layout_status())
    });
    let header_height = match (pinned_count > 0, recent_count > 0) {
        (true, true) => 66.0,
        (true, false) | (false, true) => 44.0,
        (false, false) => 0.0,
    } + if action_status.is_some() { 28.0 } else { 0.0 }
        + if workspace_status.is_some() {
            28.0
        } else {
            0.0
        }
        + if app
            .picker
            .as_ref()
            .and_then(pane_picker::Picker::diagnostic_baseline)
            .is_some()
        {
            28.0
        } else {
            0.0
        };
    let header_height = header_height
        + if matches!(mode, Search::Bookmarks(_))
            && app
                .picker
                .as_ref()
                .is_some_and(pane_picker::Picker::has_bookmark_range_start)
        {
            36.0
        } else {
            0.0
        };
    let page_size = ((app.window_height - search_height - header_height - help_height) / 40.0)
        .clamp(1.0, 10.0) as usize;
    PageLayout {
        page_size,
        help_height,
        details,
        pinned_count,
        recent_count,
        action_status,
        workspace_status,
    }
}

pub(super) fn view(
    commands: &CommandResults,
    selected: usize,
    query: &str,
    input: &ElementRef<TextBox>,
    mode: Search,
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let PageLayout {
        page_size: page,
        help_height,
        details,
        pinned_count,
        recent_count,
        action_status,
        workspace_status,
    } = page_layout(commands, mode, app);
    let rows = &commands.rows;
    let show_help = help_height > 0.0 && details.is_none();
    let narrow_history = app.width < 520.0;
    let running = app
        .picker
        .as_ref()
        .filter(|_| mode == Search::RunningCommands);
    let first = selected / page * page;
    let diagnostic_baseline = app
        .picker
        .as_ref()
        .and_then(pane_picker::Picker::diagnostic_baseline);
    let profile_login = app
        .picker
        .as_ref()
        .and_then(pane_picker::Picker::profile_login)
        .filter(|_| mode.is_profiles());
    let search_label = if profile_login.is_some() {
        "Search matching SSH profiles"
    } else if diagnostic_baseline.is_some() {
        "Search diagnostic candidate"
    } else {
        mode.placeholder()
    };
    let split_details = matches!(
        mode,
        Search::Windows
            | Search::Bookmarks(BookmarkScope::Window)
            | Search::Alerts
            | Search::Workspaces
            | Search::PaneLayouts
            | Search::SavedManuals
            | Search::SavedSftpSearches(_)
            | Search::SavedLogBookmarks
    ) || mode.searches_diagnostics_history();
    let trimming = if matches!(
        mode,
        Search::Tabs
            | Search::Windows
            | Search::Workspaces
            | Search::PaneLayouts
            | Search::ClosedTabs
            | Search::ReviewedDrafts
            | Search::Alerts
            | Search::RecentAddresses
            | Search::ClosedPanes
            | Search::CommandHistory
            | Search::RunningCommands
            | Search::Profiles(_)
            | Search::GroupRecent(_)
            | Search::GroupRuns(_)
            | Search::WindowGroupRuns(_)
            | Search::Bookmarks(..)
            | Search::SftpFolders(..)
            | Search::SavedSftpSearches(_)
            | Search::SavedManuals
            | Search::SavedLogBookmarks
    ) || mode.searches_diagnostics_history()
    {
        TextTrimming::CharacterEllipsis
    } else {
        TextTrimming::None
    };
    let help_button = if mode.supports_search_syntax() {
        let topic = match mode {
            Search::Profiles(_) => "profile",
            Search::Tabs => "tab",
            Search::Windows => "window",
            Search::Workspaces => "workspace",
            Search::PaneLayouts => "pane layout",
            Search::ClosedTabs => "closed tab",
            Search::Alerts => "alert",
            Search::RecentAddresses => "recent SSH address",
            Search::ClosedPanes => "closed pane",
            Search::CommandHistory => "command history",
            Search::RunningCommands => "running command",
            Search::GroupRecent(_) => "recent group command",
            Search::GroupRuns(_) | Search::WindowGroupRuns(WindowRunScope::All) => "group run",
            Search::WindowGroupRuns(WindowRunScope::ArmedOutputAlerts) => "armed output alert",
            Search::Bookmarks(..) => "scrollback bookmark",
            Search::SftpFolders(_, SftpFolderScope::Bookmarks) => "SFTP bookmark",
            Search::SftpFolders(_, SftpFolderScope::Visited) => "visited SFTP folder",
            Search::SftpFolders(_, SftpFolderScope::RecentFiles) => "recent SFTP file",
            Search::SftpFolders(_, SftpFolderScope::RecentLogs) => "recent SFTP log",
            Search::SavedSftpSearches(_) => "saved SFTP search",
            Search::SavedManuals => "saved manual",
            Search::SavedDiagnostics => "saved diagnostic",
            Search::SavedLogBookmarks => "saved log bookmark",
            Search::CompareDiagnosticHistory => "diagnostic comparison file",
            Search::DeploymentInput(_, _, DeploymentInput::EarlierEvidence) => "deployment ZIP",
            Search::DeploymentInput(_, _, DeploymentInput::SettingsPackage) => "deployment package",
            Search::SavedCommands(_) => "saved command",
            _ => "command",
        };
        search_help_button(
            topic,
            show_help,
            true,
            ctx.callback(|_| Message::Shortcut(Shortcut::PickerSearchHelp)),
        )
    } else {
        View::empty()
    };
    let selection_action = if matches!(mode, Search::Bookmarks(_)) {
        let offered = app
            .picker
            .as_ref()
            .and_then(pane_picker::Picker::bookmark_copy);
        StackPanel::new()
            .grid_column(2)
            .orientation(Orientation::Horizontal)
            .children((
                copy_selection_button(
                    "Copy bookmarked line",
                    "Copy full bookmarked line · Ctrl+Shift+C".into(),
                    offered.is_some(),
                    ctx.callback(move |_| {
                        offered
                            .clone()
                            .map_or(Message::ControlIdle, Message::CopyBookmark)
                    }),
                ),
                app.picker
                    .as_ref()
                    .map_or_else(View::empty, |p| p.bookmark_copy_options(app, ctx)),
                title_tools::button("Refresh bookmark search")
                    .height(32.0)
                    .width(32.0)
                    .is_enabled(
                        app.picker
                            .as_ref()
                            .is_some_and(pane_picker::Picker::bookmark_search_ready),
                    )
                    .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerRefreshBookmarks)))
                    .content(FontIcon::new().glyph("\u{e72c}"))
                    .tooltip_with(title_tools::below("Refresh bookmark search · F5")),
            ))
    } else if mode == Search::CommandHistory {
        app.picker
            .as_ref()
            .map_or_else(View::empty, |picker| picker.history_copy_button(app, ctx))
    } else if mode == Search::RunningCommands {
        app.picker
            .as_ref()
            .map_or_else(View::empty, |picker| picker.running_copy_button(app, ctx))
    } else if mode == Search::Alerts {
        let offered = rows
            .get(selected)
            .filter(|r| r.enabled)
            .map(|r| r.id.clone());
        copy_selection_button(
            "Copy selected alert message",
            "Copy message · Ctrl+Shift+C".into(),
            offered.is_some(),
            ctx.callback(move |_| {
                offered.clone().map_or(Message::ControlIdle, |id| {
                    Message::PaletteChoose(id, pane_picker::CommandAction::CopyAlert)
                })
            }),
        )
    } else if matches!(mode, Search::SftpFolders(..)) {
        let offered = rows
            .get(selected)
            .filter(|r| r.enabled)
            .map(|r| r.id.clone());
        let hint = match &offered {
            Some(CommandId::OpenSftpFolder(_, _, path)) => format!(
                "Copy remote path · Ctrl+Shift+C\n{}",
                w11term::diagnostic_text::approval_text_preview(path, 320)
            ),
            _ => "Select a remote path to copy".into(),
        };
        copy_selection_button(
            "Copy selected remote path",
            hint,
            offered.is_some(),
            ctx.callback(move |_| {
                offered.clone().map_or(Message::ControlIdle, |id| {
                    Message::PaletteChoose(id, pane_picker::CommandAction::CopySftpPath)
                })
            }),
        )
    } else if mode.is_profiles() || mode == Search::RecentAddresses {
        let row = rows.get(selected);
        let address = row.and_then(|row| row.profile_address(&app.catalog));
        let offered = row.map(|r| r.id.clone());
        copy_address_button(
            if mode.is_profiles() {
                "profile"
            } else {
                "recent SSH"
            },
            address,
            ctx.callback(move |_| {
                offered.clone().map_or(Message::ControlIdle, |id| {
                    Message::PaletteChoose(id, pane_picker::CommandAction::CopyProfileAddress)
                })
            }),
        )
    } else if mode == Search::Tabs {
        let offer = commands.tab_address(selected);
        let target = offer.clone();
        copy_address_button(
            "tab",
            offer.as_ref().map(|target| target.address.as_str()),
            ctx.callback(move |_| {
                target
                    .clone()
                    .map_or(Message::ControlIdle, Message::PickerCopyTabAddress)
            }),
        )
    } else {
        View::empty()
    };
    let alert_entry = rows
        .get(selected)
        .filter(|_| mode == Search::Alerts)
        .and_then(|row| app.alert_command(&row.id));
    let show_alert_output =
        mode == Search::Alerts && app.picker.as_ref().is_some_and(|p| p.alert_output);
    let selection_info =
        if let Some(picker) = running {
            picker.running_directory_button(app, ctx)
        } else if mode == Search::CommandHistory {
            app.picker.as_ref().map_or_else(View::empty, |picker| {
                picker.history_directory_button(app, ctx)
            })
        } else if show_alert_output || alert_entry.is_some() {
            let label = if show_alert_output {
                "Hide alert command output"
            } else {
                "Preview alert command output"
            };
            title_tools::button(label)
                .grid_column(3)
                .height(32.0)
                .width(32.0)
                .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerAlertOutput)))
                .content(FontIcon::new().glyph(if show_alert_output {
                    "\u{ed1a}"
                } else {
                    "\u{e7b3}"
                }))
                .tooltip_with(title_tools::below(format!("{label} · F9")))
        } else if mode.is_profiles() {
            let label = if details.is_some() {
                "Hide profile details"
            } else {
                "Show profile details"
            };
            title_tools::button(label)
                .grid_column(3)
                .height(32.0)
                .width(32.0)
                .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerProfileDetails)))
                .content(FontIcon::new().glyph("\u{e946}"))
                .tooltip_with(title_tools::below(format!("{label} · F2")))
        } else if let Some(CommandId::OpenScrollbackBookmark(_, _, key)) =
            rows.get(selected).map(|row| &row.id)
        {
            let key = *key;
            title_tools::button("Edit scrollback bookmark")
                .grid_column(3)
                .height(32.0)
                .width(32.0)
                .on_click(ctx.callback(move |_| {
                    Message::BookmarkLabel(pane_picker::BookmarkLabel::Begin(key))
                }))
                .content(FontIcon::new().glyph("\u{e70f}"))
                .tooltip_with(title_tools::below("Name or remove bookmark · F2"))
        } else if let Some((id, action)) = commands.match_offer(selected) {
            let id = id.clone();
            let label = if mode == Search::Windows {
                "Focus matching tab"
            } else {
                "Focus matching pane"
            };
            title_tools::button(label)
                .grid_column(3)
                .height(32.0)
                .width(32.0)
                .on_click(ctx.callback(move |_| Message::PaletteChoose(id.clone(), action)))
                .content(FontIcon::new().glyph("\u{e72a}"))
                .tooltip_with(title_tools::below(format!("{label} · Ctrl+Enter")))
        } else {
            View::empty()
        };
    let scoped_window = app
        .picker
        .as_ref()
        .and_then(pane_picker::Picker::tab_window);
    let tab_hint = scoped_window.map(|id| format!("Search tabs in Window {id}"));
    let back_to_recent = mode.is_profiles()
        && app
            .picker
            .as_ref()
            .is_some_and(pane_picker::Picker::returns_to_recent_addresses);
    let login_hint = profile_login.map(|login| {
        format!(
            "Profiles for {}",
            w11term::diagnostic_text::approval_text_preview(&login.address(), 320)
        )
    });
    let search = Grid::new()
        .columns([
            GridLength::STAR,
            GridLength::Auto,
            GridLength::Auto,
            GridLength::Auto,
            GridLength::Auto,
        ])
        .children((
            TextBox::new()
                .element_ref(input)
                .text(query)
                .placeholder_text(match mode {
                    Search::DropDownHeight => "Choose a height or enter 25–90%",
                    Search::ScrollbackPosition(..) => {
                        "Rows above live, percentage, -N up or +N down"
                    }
                    Search::TitleBar => "Search tab width, placement, numbers or title bar tools",
                    Search::TabPosition(_) => "Tab number, title, first or last",
                    Search::Profiles(
                        ProfileDestination::Tab
                        | ProfileDestination::Window
                        | ProfileDestination::Split { .. },
                    ) => login_hint
                        .as_deref()
                        .unwrap_or("Search by profile name or SSH address"),
                    Search::Workspaces => "Name, tab, pane, profile or SSH host",
                    Search::PaneLayouts => "Search presets, open tabs or saved layouts",
                    Search::Alerts => "Search messages and sources · F6 marks read or unread",
                    Search::Tabs => tab_hint
                        .as_deref()
                        .unwrap_or("Search tabs by title, pane, folder, profile or SSH host"),
                    _ => search_label,
                })
                .automation_name(search_label)
                .on_text_changed(ctx.callback(Message::PickerQuery)),
            help_button,
            selection_action,
            selection_info,
            Button::new()
                .grid_column(4)
                .style(ButtonStyle::Subtle)
                .automation_name(match mode {
                    Search::Tabs if scoped_window.is_some() => "Back to window search",
                    Search::Tabs => "Close tab search",
                    Search::Windows => "Close window search",
                    Search::DropDownHeight => "Cancel drop-down height",
                    Search::ScrollbackPosition(..) => "Cancel scrollback jump",
                    Search::TitleBar => "Cancel title bar settings",
                    Search::TabPosition(_) => "Cancel tab move",
                    Search::Workspaces => "Close workspace search",
                    Search::PaneLayouts => "Cancel applying a pane layout",
                    Search::CommandHistory => "Close command history search",
                    Search::RunningCommands
                        if running
                            .is_some_and(pane_picker::Picker::reviewing_running_interrupt) =>
                    {
                        "Cancel command interrupt"
                    }
                    Search::RunningCommands => "Close running command search",
                    Search::Profiles(_) if back_to_recent => "Back to recent SSH addresses",
                    Search::Profiles(_) => "Close profile search",
                    Search::Bookmarks(..) => "Close bookmark search",
                    Search::SftpFolders(_, SftpFolderScope::Bookmarks) => {
                        "Close SFTP bookmark search"
                    }
                    Search::SftpFolders(_, SftpFolderScope::Visited) => {
                        "Close visited SFTP folder search"
                    }
                    Search::SftpFolders(_, SftpFolderScope::RecentFiles) => {
                        "Close recent SFTP file search"
                    }
                    Search::SftpFolders(_, SftpFolderScope::RecentLogs) => {
                        "Close recent SFTP log search"
                    }
                    Search::SavedSftpSearches(_) => "Close saved SFTP search",
                    Search::SavedManuals => "Close saved manual search",
                    Search::RecentAddresses => "Close recent SSH address search",
                    Search::SavedDiagnostics => "Close saved diagnostic search",
                    Search::SavedLogBookmarks => "Close saved log bookmark search",
                    Search::CompareDiagnosticHistory => "Cancel diagnostic comparison",
                    Search::DeploymentInput(_, _, DeploymentInput::EarlierEvidence) => {
                        "Cancel earlier deployment ZIP search"
                    }
                    Search::DeploymentInput(_, _, DeploymentInput::SettingsPackage) => {
                        "Cancel deployment package search"
                    }
                    Search::SavedCommands(_) => "Close saved command search",
                    Search::GroupRecent(_) => "Close recent group command search",
                    _ => "Close command palette",
                })
                .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerCancel)))
                .content(
                    TextBlock::new().text(if scoped_window.is_some() || back_to_recent {
                        "←"
                    } else {
                        "×"
                    }),
                ),
        ));
    let search = if let Some(picker) = &app.picker {
        picker.with_profile_destination(search, app, ctx)
    } else {
        search
    };
    let command_text = match mode {
        Search::SavedCommands(_) => saved_text::pattern(query),
        _ => None,
    };
    let pattern = match mode {
        Search::SavedCommands(_) if command_text.is_some() => None,
        Search::Window => Some(query::Query::commands(query)),
        Search::TitleBar | Search::TabPosition(_) | Search::SavedCommands(_) => {
            Some(query::Query::new(query))
        }
        Search::Profiles(_) => Some(query::Query::profiles(query)),
        Search::RecentAddresses
        | Search::Bookmarks(..)
        | Search::SftpFolders(..)
        | Search::SavedSftpSearches(_)
        | Search::SavedManuals
        | Search::SavedDiagnostics
        | Search::SavedLogBookmarks
        | Search::CompareDiagnosticHistory
        | Search::DeploymentInput(..) => Some(query::Query::names_and_details(query)),
        _ => None,
    }
    .filter(|query| !query.is_empty());
    let mut results = Vec::new();
    if let Search::ScrollbackPosition(_, view) = mode {
        results.push(KeyedView::new(
            "scrollback-range",
            TextBlock::new()
                .text(scrollback_position::range_hint(view))
                .text_wrapping(TextWrapping::Wrap),
        ));
    }
    if let Some(start) = app
        .picker
        .as_ref()
        .and_then(|p| p.bookmark_range_hint(app, ctx))
    {
        results.push(KeyedView::new("bookmark-range-start", start));
    }
    if !rows.is_empty()
        && let Some(message) = app.picker.as_ref().and_then(|p| p.bookmark_status(app))
    {
        results.push(KeyedView::new(
            "bookmark-status",
            TextBlock::new().text(message),
        ));
    }
    if let Some(baseline) = diagnostic_baseline {
        results.push(KeyedView::new(
            "diagnostic-comparison-baseline",
            TextBlock::new()
                .text(diagnostics::baseline_caption(baseline))
                .text_trimming(TextTrimming::CharacterEllipsis),
        ));
    }
    if let Some(status) = workspace_status {
        results.push(KeyedView::new(
            "workspace-status",
            TextBlock::new()
                .text(status)
                .text_wrapping(TextWrapping::Wrap),
        ));
    }
    if let Some(status) = action_status {
        results.push(KeyedView::new(
            "action-status",
            TextBlock::new()
                .text(status)
                .text_wrapping(TextWrapping::Wrap),
        ));
    }
    let recent_end = pinned_count + recent_count;
    for (index, row) in rows.iter().enumerate().skip(first).take(page) {
        if recent_end > 0 && (index == first || index == pinned_count || index == recent_end) {
            let section = if index < pinned_count {
                "Pinned actions"
            } else if index < recent_end {
                "Recent actions"
            } else {
                "Other actions"
            };
            results.push(KeyedView::new(
                section,
                TextBlock::new().text(section).font_size(12.0),
            ));
        }
        let id = row.id.clone();
        let caption = if row.chord.is_empty() {
            row.label.clone()
        } else {
            format!("{}    {}", row.label, row.chord)
        };
        let [label_highlights, chord_highlights] =
            pattern.as_ref().map_or_else(Default::default, |query| {
                if let CommandId::LaunchProfile(_, name, _) = &row.id {
                    let mut state = query::ProfileState::new(&app.catalog, name);
                    state.open_panes = commands
                        .profile_panes
                        .get(name)
                        .copied()
                        .unwrap_or_default();
                    let [mut label, details] = query.profile_highlights(
                        state,
                        name,
                        row.label
                            .strip_prefix(name)
                            .and_then(|text| text.strip_prefix(PROFILE_SEPARATOR))
                            .unwrap_or_default(),
                    );
                    let offset = name.len() + PROFILE_SEPARATOR.len();
                    label.extend(
                        details
                            .into_iter()
                            .map(|range| (range.start + offset)..(range.end + offset)),
                    );
                    [label, Vec::new()]
                } else if matches!(&row.id, CommandId::OpenSavedManual(_)) {
                    let fields = saved_manual_fields(row);
                    let [label, mut platform, detail] = query.highlight_fields(fields);
                    let offset = fields[1].0.len() + MANUAL_SEPARATOR.len();
                    platform.extend(
                        detail
                            .into_iter()
                            .map(|range| (range.start + offset)..(range.end + offset)),
                    );
                    [label, platform]
                } else if matches!(mode, Search::SftpFolders(..)) {
                    let name = row.label.rsplit('/').next().unwrap_or(&row.label);
                    let [name_matches, mut path_matches] =
                        query.highlight_fields([(name, true), (&row.label, false)]);
                    let offset = row.label.len() - name.len();
                    path_matches.extend(
                        name_matches
                            .into_iter()
                            .map(|range| (range.start + offset)..(range.end + offset)),
                    );
                    [path_matches, Vec::new()]
                } else if let Some(name) = row.saved_item_name()
                    && let Some(prefix) = row.label.strip_suffix(name)
                {
                    let fields = [(name, true), (row.label.as_str(), true)];
                    let [name, mut label] = if mode == Search::Window {
                        query.command_highlights(commands.info.state(row), fields)
                    } else {
                        query.highlight_fields(fields)
                    };
                    label.extend(
                        name.into_iter()
                            .map(|range| (range.start + prefix.len())..(range.end + prefix.len())),
                    );
                    [label, Vec::new()]
                } else if mode == Search::RecentAddresses {
                    query.highlight_fields([(&row.label, true), (&row.chord, true)])
                } else if mode == Search::Window {
                    query.command_highlights(
                        commands.info.state(row),
                        [(&row.label, true), (&row.chord, false)],
                    )
                } else {
                    query.highlights(&row.label, &row.chord)
                }
            });
        let button = Button::new()
            .automation_name(&caption)
            .is_enabled(row.enabled)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .style(if index == selected {
                ButtonStyle::Accent
            } else {
                ButtonStyle::Subtle
            })
            .on_click(ctx.callback(move |_| {
                Message::PaletteChoose(id.clone(), pane_picker::CommandAction::Run)
            }));
        let button = if let Some(pattern) = &command_text
            && let Some((_, entry)) = row.saved_command()
        {
            let (preview, spans) = saved_text::excerpt(&entry.text, pattern);
            button
                .automation_name(format!("{caption}    {preview}"))
                .content(
                    Grid::new()
                        .columns([GridLength::Star(2.0), GridLength::Star(3.0)])
                        .column_spacing(8.0)
                        .children((
                            highlight::caption(
                                &entry.name,
                                vec![],
                                0,
                                TextTrimming::CharacterEllipsis,
                            ),
                            highlight::caption(&preview, spans, 1, TextTrimming::CharacterEllipsis),
                        )),
                )
                .tooltip_with(title_tools::below(approval_multiline_text(&entry.text)))
        } else if let CommandId::UsePaneLayout(choice) = &row.id {
            button.content(
                Grid::new()
                    .columns([
                        GridLength::Auto,
                        GridLength::Star(3.0),
                        GridLength::Star(2.0),
                    ])
                    .column_spacing(10.0)
                    .children((
                        choice.preview(),
                        highlight::caption(&row.label, label_highlights, 1, trimming),
                        highlight::caption(&row.chord, chord_highlights, 2, trimming),
                    )),
            )
        } else if mode == Search::RecentAddresses && !row.chord.is_empty() {
            let target = row.id.clone();
            let profiles = Button::new()
                .grid_column(1)
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .automation_name(format!("Find saved profiles for {}", row.label))
                .is_enabled(row.enabled)
                .on_click(ctx.callback(move |_| {
                    Message::PaletteChoose(
                        target.clone(),
                        pane_picker::CommandAction::MatchingProfiles,
                    )
                }))
                .content(highlight::caption(
                    &row.chord,
                    chord_highlights,
                    0,
                    trimming,
                ))
                .tooltip_with(title_tools::below(format!(
                    "Find saved profiles · F3\n{}",
                    row.chord
                )));
            Grid::new()
                .columns([GridLength::Star(3.0), GridLength::Star(2.0)])
                .children((
                    button.content(highlight::caption(
                        &row.label,
                        label_highlights,
                        0,
                        trimming,
                    )),
                    profiles,
                ))
        } else {
            button.content(
                Grid::new()
                    .columns(
                        if split_details || mode.is_profiles() && !row.chord.is_empty() {
                            [GridLength::Star(3.0), GridLength::Star(2.0)]
                        } else {
                            [GridLength::STAR, GridLength::Auto]
                        },
                    )
                    .children((
                        highlight::caption(&row.label, label_highlights, 0, trimming),
                        highlight::caption(
                            &row.chord,
                            chord_highlights,
                            1,
                            if split_details || mode.is_profiles() {
                                TextTrimming::CharacterEllipsis
                            } else {
                                TextTrimming::None
                            },
                        ),
                    )),
            )
        };
        let profile_target = match &row.id {
            CommandId::LaunchProfile(_, name, _) => {
                Some((name.as_str(), commands.profile_panes.get(name).copied()))
            }
            CommandId::ReviewRecentAddress(_, endpoint) => Some((
                row.label.as_str(),
                endpoint
                    .as_deref()
                    .map(|address| app.open_ssh_pane_count(address))
                    .filter(|count| *count > 0),
            )),
            _ => None,
        };
        let result = if let Some((target, entry)) = row.saved_command() {
            let edit = if command_template::Form::parse(&entry.text).is_some() {
                let id = row.id.clone();
                Button::new()
                    .grid_column(1)
                    .height(32.0)
                    .style(ButtonStyle::Subtle)
                    .is_enabled(row.enabled)
                    .automation_name(format!("Fill placeholders for {}", entry.name))
                    .on_click(ctx.callback(move |_| {
                        Message::PaletteChoose(
                            id.clone(),
                            pane_picker::CommandAction::FillSavedCommand,
                        )
                    }))
                    .content("Fill…")
                    .tooltip_with(title_tools::below(
                        "Fill placeholders and review the command · F2",
                    ))
            } else {
                let id = row.id.clone();
                app.saved_compose_button(
                    target,
                    entry,
                    &entry.text,
                    move || {
                        Message::PaletteChoose(
                            id.clone(),
                            pane_picker::CommandAction::ComposeSavedCommand,
                        )
                    },
                    ctx,
                )
            };
            let id = row.id.clone();
            let review = app.saved_check_button(
                target,
                entry,
                "Review in SSH scratchpad · F3",
                Some(move || {
                    Message::PaletteChoose(
                        id.clone(),
                        pane_picker::CommandAction::ReviewSavedCommand,
                    )
                }),
                ctx,
            );
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(4.0)
                .children((button, edit, review))
        } else if let Some((name, panes)) = profile_target {
            let open = if let Some(count) = panes {
                let id = row.id.clone();
                let unit = if count == 1 { "pane" } else { "panes" };
                Button::new()
                    .grid_column(1)
                    .height(32.0)
                    .style(ButtonStyle::Subtle)
                    .automation_name(format!("Find {count} open {unit} for {name}"))
                    .on_click(ctx.callback(move |_| {
                        Message::PaletteChoose(id.clone(), pane_picker::CommandAction::Browse)
                    }))
                    .content(format!("{count} open"))
                    .tooltip_with(title_tools::below(if mode == Search::RecentAddresses {
                        "Find open panes for this SSH address · F4"
                    } else {
                        "Find open panes for this profile · F4"
                    }))
            } else {
                View::empty()
            };
            let edit = row.id.clone();
            let (action, icon, tooltip) = if mode == Search::RecentAddresses {
                (
                    format!("New profile from {name}"),
                    "\u{e710}",
                    "New profile from this address · Ctrl+Enter",
                )
            } else {
                (
                    format!("Edit {name} from profile search"),
                    "\u{e70f}",
                    "Edit profile · Ctrl+Enter for the selected profile",
                )
            };
            let edit_button = title_tools::button(&action)
                .grid_column(2)
                .height(32.0)
                .width(32.0)
                .is_enabled(row.enabled)
                .on_click(ctx.callback(move |_| {
                    Message::PaletteChoose(edit.clone(), pane_picker::CommandAction::EditProfile)
                }))
                .content(
                    FontIcon::new()
                        .glyph(icon)
                        .tooltip_with(title_tools::below(tooltip)),
                );
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(4.0)
                .children((button, open, edit_button))
        } else if let Some((count, noun, hint)) = match &row.id {
            CommandId::FocusTab(window, group) => commands
                .tab_panes
                .get(&(*window, *group))
                .filter(|panes| panes.count > 1)
                .map(|panes| (panes.count, "panes", "Find panes in this tab · F4"))
                .or_else(|| {
                    let address = commands.draft_address(&row.id)?;
                    let count = app.open_ssh_pane_count(address);
                    (count > 0).then_some((
                        count,
                        "open",
                        "Find open panes for this SSH address · F4",
                    ))
                }),
            CommandId::FocusWindow(window) => app.window_tabs(*window).map(|(count, _)| {
                (
                    count,
                    if count == 1 { "tab" } else { "tabs" },
                    "Find tabs in this window · F4",
                )
            }),
            _ => None,
        } {
            let id = row.id.clone();
            let browse = Button::new()
                .grid_column(1)
                .height(32.0)
                .style(ButtonStyle::Subtle)
                .automation_name(if let Some(address) = commands.draft_address(&row.id) {
                    let unit = if count == 1 { "pane" } else { "panes" };
                    format!("Find {count} open {unit} for draft {address}")
                } else {
                    format!("Find {count} {noun} in {caption}")
                })
                .on_click(ctx.callback(move |_| {
                    Message::PaletteChoose(id.clone(), pane_picker::CommandAction::Browse)
                }))
                .content(format!("{count} {noun}"))
                .tooltip_with(title_tools::below(hint));
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.0)
                .children((button, browse))
        } else {
            button
        };
        results.push(KeyedView::new(index, result));
    }
    if rows.is_empty() && workspace_status.is_none() {
        results.push(KeyedView::new(
            "empty",
            TextBlock::new().text(
                app.picker
                    .as_ref()
                    .and_then(|picker| {
                        picker
                            .window_history_status()
                            .or_else(|| picker.bookmark_status(app))
                            .or_else(|| picker.sftp_folder_error(app))
                            .or_else(|| picker.saved_sftp_search_error(app))
                            .or_else(|| picker.saved_manual_status())
                            .or_else(|| picker.recent_address_error())
                            .or_else(|| picker.saved_log_bookmark_status())
                            .or_else(|| {
                                mode.searches_diagnostics_history()
                                    .then(|| app.saved_diagnostic_search_status())
                                    .flatten()
                            })
                    })
                    .unwrap_or_else(|| {
                        if mode.is_profiles() && app.profile_error.is_some() {
                            "Could not load profiles"
                        } else if profile_login.is_some() && query.trim().is_empty() {
                            "No saved profiles for this SSH address"
                        } else if mode == Search::Window && app.palette_available_only {
                            "No available commands match"
                        } else if diagnostic_baseline.is_some() && query.trim().is_empty() {
                            "No other saved files of the same type"
                        } else {
                            mode.empty(query)
                        }
                    }),
            ),
        ));
    } else if rows.len() > page {
        let last = (first + page).min(rows.len());
        results.push(KeyedView::new(
            "pages",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .automation_name(match mode {
                            Search::Tabs => "Previous tabs",
                            Search::Windows => "Previous windows",
                            Search::ClosedTabs => "Previous closed tabs",
                            Search::ClosedPanes => "Previous closed panes",
                            Search::Workspaces => "Previous workspaces",
                            Search::PaneLayouts => "Previous pane layouts",
                            Search::Profiles(_) => "Previous profiles",
                            _ => "Previous commands",
                        })
                        .is_enabled(first > 0)
                        .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(-1))))
                        .content(TextBlock::new().text("‹"))
                        .tooltip_with(title_tools::below("Previous page · Page Up")),
                    TextBlock::new()
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(format!("{}–{last} of {}", first + 1, rows.len())),
                    Button::new()
                        .automation_name(match mode {
                            Search::Tabs => "Next tabs",
                            Search::Windows => "Next windows",
                            Search::ClosedTabs => "Next closed tabs",
                            Search::ClosedPanes => "Next closed panes",
                            Search::Workspaces => "Next workspaces",
                            Search::PaneLayouts => "Next pane layouts",
                            Search::Profiles(_) => "Next profiles",
                            _ => "Next commands",
                        })
                        .is_enabled(last < rows.len())
                        .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(1))))
                        .content(TextBlock::new().text("›"))
                        .tooltip_with(title_tools::below("Next page · Page Down")),
                )),
        ));
    }
    let history = app
        .picker
        .as_ref()
        .filter(|_| mode == Search::CommandHistory);
    let history_controls = history.map_or_else(View::empty, |picker| {
        picker.window_history_controls(
            narrow_history,
            picker.window_history_scope_visible(app),
            ctx,
        )
    });
    let history_actions = history.map_or_else(View::empty, |picker| {
        picker.window_history_actions(app, ctx)
    });
    let running_controls = running.map_or_else(View::empty, |picker| {
        picker.running_command_controls(app, ctx)
    });
    let fuzzy_search_control = app
        .picker
        .as_ref()
        .map_or_else(View::empty, |picker| picker.fuzzy_search_control(ctx));
    let availability = if mode == Search::Window {
        app.picker.as_ref().map_or_else(View::empty, |picker| {
            picker.palette_availability_control(app.palette_available_only, ctx)
        })
    } else {
        View::empty()
    };
    let recovery_actions =
        if matches!(mode, Search::ClosedTabs | Search::ClosedPanes) && !rows.is_empty() {
            let item = app
                .picker
                .as_ref()
                .and_then(pane_picker::Picker::selected_closed_item);
            let label = if mode == Search::ClosedPanes {
                "Reopen in new tab"
            } else {
                "Reopen in new window"
            };
            let reopen = Button::new()
                .automation_name(label)
                .is_enabled(item.is_some())
                .on_click(ctx.callback(move |_| {
                    item.map_or(Message::ControlIdle, Message::PickerReopenSeparately)
                }))
                .content(format!("{label}  Ctrl+Enter"));
            let (paths, ready) = item
                .and_then(|selected| app.closed_folders(selected))
                .unwrap_or_default();
            let folder_label = if mode == Search::ClosedPanes {
                "Reopen in last folder"
            } else {
                "Reopen in last folders"
            };
            let caption = paths.join("  •  ");
            let instruction = if ready {
                format!("{folder_label} · Shift+Enter")
            } else {
                "Each shell needs a folder report before it closes.".to_owned()
            };
            let hint = format!("{instruction}\n{}", paths.join("\n"));
            let restore = title_tools::button(folder_label)
                .is_enabled(ready)
                .on_click(ctx.callback(move |_| {
                    item.map_or(Message::ControlIdle, Message::PickerReopenInFolders)
                }))
                .content(FontIcon::new().glyph("\u{e8b7}"))
                .tooltip_with(title_tools::below(hint.clone()));
            let forget = title_tools::button("Remove from history")
                .is_enabled(item.is_some())
                .on_click(ctx.callback(move |_| {
                    item.map_or(Message::ControlIdle, Message::PickerForgetClosedItem)
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e74d}")
                        .tooltip_with(title_tools::below(
                            "Remove from history · Ctrl+Shift+Delete",
                        )),
                );
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(8.0)
                .children((
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((reopen, restore, forget)),
                    TextBlock::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .text(caption)
                        .tooltip_with(title_tools::below(hint)),
                ))
        } else {
            View::empty()
        };
    let pin = if mode == Search::Window {
        let state = rows
            .get(selected)
            .and_then(|row| app.pinned_palette_actions.selected_state(row));
        let label = if state == Some(true) {
            "Unpin selected action"
        } else {
            "Pin selected action"
        };
        app.picker.as_ref().map_or_else(View::empty, |picker| {
            let moving = pinned_count > 1 && selected < pinned_count;
            let pin = if app.width < 430.0 {
                let glyph = if state == Some(true) {
                    "\u{e77a}"
                } else {
                    "\u{e718}"
                };
                title_tools::button(label)
                    .is_enabled(state.is_some())
                    .on_click(picker.palette_pin_callback(ctx))
                    .content(FontIcon::new().glyph(glyph))
                    .tooltip_with(title_tools::below(format!("{label} · Ctrl+Enter")))
            } else {
                Button::new()
                    .automation_name(label)
                    .is_enabled(state.is_some())
                    .on_click(picker.palette_pin_callback(ctx))
                    .content(format!("{label}  Ctrl+Enter"))
            };
            let arrows = if moving {
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(2.0)
                    .children((
                        picker.pin_move_button(app, true, ctx),
                        picker.pin_move_button(app, false, ctx),
                    ))
            } else {
                View::empty()
            };
            let edit = picker.binding_button(app, ctx);
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((pin, arrows, edit))
        })
    } else if let Some(picker) = &app.picker
        && let Some(row) = rows.get(selected)
        && let CommandId::OpenSftpFolder(origin, source, path) = &row.id
    {
        let pin = source.pin_action().map_or_else(View::empty, |label| {
            let callback = picker.sftp_pin_callback(ctx, row.id.clone());
            if let Some((_, saved)) = source.bookmark() {
                let glyph = if saved { "\u{e735}" } else { "\u{e734}" };
                return title_tools::button(label)
                    .on_click(callback)
                    .content(FontIcon::new().glyph(glyph))
                    .tooltip_with(title_tools::below(format!("{label} (Ctrl+Enter)")));
            }
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .style(ButtonStyle::Subtle)
                .automation_name(label)
                .on_click(callback)
                .content(format!("{label}  Ctrl+Enter"))
        });
        if matches!(
            source,
            FolderSource::Bookmark(_) | FolderSource::Visited { .. }
        ) && app.shared_ssh_origin().is_some()
        {
            use directory_split::Destination;
            let shell = |label, destination| {
                let id = row.id.clone();
                title_tools::button(label).on_click(ctx.callback(move |_| {
                    Message::PaletteChoose(
                        id.clone(),
                        pane_picker::CommandAction::FolderShell(destination),
                    )
                }))
            };
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    shell("Open folder in new shell tab", Destination::Tab)
                        .width(172.0)
                        .content("Shell tab  Shift+Enter")
                        .tooltip_with(title_tools::below(
                            "Open a shell on this connection (Shift+Enter)",
                        )),
                    shell(
                        "Open folder in right split",
                        Destination::Split(Axis::Columns),
                    )
                    .content(FontIcon::new().glyph("\u{e72a}"))
                    .tooltip_with(title_tools::below("Split right (Alt+Right)")),
                    shell("Open folder in lower split", Destination::Split(Axis::Rows))
                        .content(FontIcon::new().glyph("\u{e74b}"))
                        .tooltip_with(title_tools::below("Split below (Alt+Down)")),
                    pin,
                ))
        } else if matches!(
            source.scope(),
            SftpFolderScope::RecentFiles | SftpFolderScope::RecentLogs
        ) {
            let id = row.id.clone();
            let reveal = title_tools::button("Show in Files")
                .on_click(ctx.callback(move |_| {
                    Message::PaletteChoose(id.clone(), pane_picker::CommandAction::Browse)
                }))
                .content(FontIcon::new().glyph("\u{e8b7}"))
                .tooltip_with(title_tools::below("Show in Files (F4)"));
            let alternate = if source.scope() == SftpFolderScope::RecentLogs {
                let id = row.id.clone();
                Button::new()
                    .automation_name("Open and follow log")
                    .on_click(ctx.callback(move |_| {
                        Message::PaletteChoose(id.clone(), pane_picker::CommandAction::FollowLog)
                    }))
                    .content("Follow  Shift+Enter")
            } else if let Some(last) = app.sftp_resume_position(*origin, source, path) {
                let id = row.id.clone();
                Button::new()
                    .automation_name("Resume last position")
                    .on_click(ctx.callback(move |_| {
                        Message::PaletteChoose(id.clone(), pane_picker::CommandAction::ResumeFile)
                    }))
                    .content(format!("Resume {last}"))
                    .tooltip_with(title_tools::below("Resume last position (Shift+Enter)"))
            } else {
                View::empty()
            };
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((reveal, alternate, pin))
        } else {
            pin
        }
    } else {
        View::empty()
    };
    pane_picker::Picker::overlay(
        StackPanel::new().spacing(6.0).children((
            search,
            availability,
            if let Some(details) = details {
                profile_details::view(app, ctx, rows.get(selected), details, help_height)
            } else if show_help {
                search_help(help_height, mode)
            } else {
                View::empty()
            },
            history_controls,
            fuzzy_search_control,
            StackPanel::new().spacing(4.0).keyed_children(results),
            recovery_actions,
            pin,
            history_actions,
            running_controls,
            if show_alert_output {
                app.alert_output_view(
                    rows.get(selected).map(|row| &row.id),
                    alert_entry.as_deref(),
                    ctx,
                )
            } else {
                View::empty()
            },
        )),
        (app.width - 32.0).clamp(1.0, 660.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_offer_follows_the_final_action_through_sorting_and_filtering() {
        let rename = CommandId::TabAction(Shortcut::RenameTab, Some(23));
        let fixed = CommandId::Menu("Rename tab".into());
        let make = |id, enabled| Row {
            id,
            label: "Rename tab".into(),
            chord: String::new(),
            enabled,
        };
        let mut results = CommandResults::window(
            vec![make(rename.clone(), false), make(fixed, true)],
            vec![(
                rename,
                query::CommandBinding {
                    action: KeyAction::RenameTab,
                    current: None,
                },
            )],
            "rename",
            false,
            &PinnedActions::default(),
            &RecentActions::default(),
            None,
        );
        assert_eq!(results.binding_at(0), None);
        assert_eq!(results.binding_at(1), Some(KeyAction::RenameTab));
        results.rows[1].id = CommandId::TabAction(Shortcut::RenameTab, Some(24));
        assert_eq!(results.binding_at(1), None);
        assert_eq!(results.binding_at(2), None);
    }

    #[test]
    fn returning_to_a_shortcut_does_not_arm_a_different_match_or_bypass_availability() {
        let results = |query, available, edited| {
            let rename = CommandId::TabAction(Shortcut::RenameTab, Some(42));
            CommandResults::window(
                vec![
                    Row {
                        id: CommandId::Menu("Other".into()),
                        label: "Other".into(),
                        chord: String::new(),
                        enabled: true,
                    },
                    Row {
                        id: rename.clone(),
                        label: "Rename tab".into(),
                        chord: String::new(),
                        enabled: false,
                    },
                ],
                vec![(
                    rename,
                    query::CommandBinding {
                        action: KeyAction::RenameTab,
                        current: None,
                    },
                )],
                query,
                available,
                &PinnedActions::default(),
                &RecentActions::default(),
                edited,
            )
        };
        let edit = Some(KeyAction::RenameTab);
        let restored = results("other", false, edit);
        assert!(restored.outside_search);
        assert_eq!(restored.binding_at(0), edit);
        assert!(!restored.rows[0].enabled);
        assert_eq!(restored.rows[1].label, "Other");
        for other in [results("other", false, None), results("other", true, edit)] {
            assert!(!other.outside_search);
            assert_eq!(other.rows.len(), 1);
            assert_eq!(other.binding_at(0), None);
        }
        let included = results("rename", false, edit);
        assert!(!included.outside_search);
        assert_eq!(included.rows.len(), 1);
        assert_eq!(included.binding_at(0), edit);
    }

    #[test]
    fn palette_shortcut_filters_distinguish_disabled_bindings_and_fixed_actions() {
        let copy = CommandId::CopySelection(None, keyboard_copy::Format::OneLine);
        let make = |query, available| {
            CommandResults::window(
                vec![
                    Row {
                        id: copy.clone(),
                        label: "Copy selection as one line".into(),
                        chord: String::new(),
                        enabled: false,
                    },
                    Row {
                        id: CommandId::CopySelection(None, keyboard_copy::Format::Original),
                        label: "Copy selection".into(),
                        chord: "Ctrl+Shift+C".into(),
                        enabled: true,
                    },
                ],
                vec![(
                    copy.clone(),
                    query::CommandBinding {
                        action: KeyAction::CopyOneLine,
                        current: None,
                    },
                )],
                query,
                available,
                &PinnedActions::default(),
                &RecentActions::default(),
                None,
            )
        };
        let matches = make("is:unassigned copy", false);
        assert_eq!(matches.rows.len(), 1);
        assert_eq!(matches.binding_at(0), Some(KeyAction::CopyOneLine));
        assert!(make("is:unassigned", true).rows.is_empty());
        assert!(make("is:assigned", false).rows.is_empty());
        assert_eq!(make("!is:remappable", false).rows.len(), 1);
    }

    #[test]
    fn saved_command_operators_match_the_name_and_leave_the_command_text_intact() {
        let group = |name: &str| Row {
            id: CommandId::GroupSavedCommand(
                1,
                w11term::saved_commands::Entry {
                    name: name.into(),
                    text: "printf '%s' '!ready' | cat".into(),
                },
            ),
            label: format!("Load group command · {name}"),
            chord: String::new(),
            enabled: true,
        };
        let rows = || vec![group("Status check"), group("Status backup")];
        for query in [r"^status\ check$", "^status stschk !backup"] {
            let result = filter_commands(rows(), query);
            assert_eq!(result.len(), 1);
            let CommandId::GroupSavedCommand(1, entry) = &result[0].id else {
                panic!("expected a saved group command");
            };
            assert_eq!(entry.name, "Status check");
            assert_eq!(entry.text, "printf '%s' '!ready' | cat");
        }
        assert!(filter_commands(rows(), r"\!ready").is_empty());
        assert_eq!(filter_commands(rows(), "^load").len(), 2);
    }

    #[test]
    fn exact_tab_positions_exclude_longer_numbers_and_matching_title_text() {
        let window = tab_windows::WindowEntries {
            window: 7,
            name: None,
            entries: (1..=12)
                .map(|position| SearchTab {
                    state: query::TabState::default(),
                    activity: None,
                    group: position + 100,
                    focused: None,
                    title: if position == 8 {
                        "Tab 1 staging".into()
                    } else {
                        "Build".into()
                    },
                    draft: None,
                })
                .collect::<Vec<_>>()
                .into(),
        };
        let matches = |text: &str| {
            search_tabs(
                text,
                7,
                None,
                [window.clone()],
                &TabConnections::new(),
                false,
            )
            .rows
            .into_iter()
            .map(|r| r.id)
            .collect::<Vec<_>>()
        };
        assert_eq!(matches("Tab 1"), [CommandId::FocusTab(7, 101)]);
        assert_eq!(
            matches("window 7 Bld tab 10"),
            [CommandId::FocusTab(7, 110)]
        );
        assert!(matches("tab 1 staging").is_empty());
        assert_eq!(matches(r"tab\ 1 staging"), [CommandId::FocusTab(7, 108)]);
        assert!(matches("tab 0").is_empty());
        assert!(matches("tab 1 tab 2").is_empty());
    }

    #[test]
    fn tab_search_disambiguates_duplicate_titles_and_exact_window_numbers() {
        let search_tabs = |q, source, active, windows| {
            search_tabs(q, source, active, windows, &TabConnections::new(), false).rows
        };
        let tab = |group, title: &str| SearchTab {
            state: query::TabState::default(),
            activity: None,
            group,
            focused: None,
            title: title.into(),
            draft: None,
        };
        let windows = [
            tab_windows::WindowEntries {
                window: 1,
                name: None,
                entries: [tab(8, "Build")].into(),
            },
            tab_windows::WindowEntries {
                window: 2,
                name: None,
                entries: [tab(9, "Other"), tab(10, "Build")].into(),
            },
            tab_windows::WindowEntries {
                window: 12,
                name: Some("West Coast".to_owned().try_into().unwrap()),
                entries: [tab(11, "Build")].into(),
            },
        ];

        let all = search_tabs("build", 1, Some(8), windows.clone());
        assert_eq!(
            all.iter().map(|row| &row.id).collect::<Vec<_>>(),
            [
                &CommandId::FocusTab(1, 8),
                &CommandId::FocusTab(2, 10),
                &CommandId::FocusTab(12, 11),
            ]
        );
        assert_eq!(all[0].chord, "Tab 1 · Current");
        assert_eq!(all[1].chord, "Window 2 · Tab 2");
        assert_eq!(all[2].chord, "Window 12 · West Coast · Tab 1");

        let named = search_tabs("Coast BUILD", 1, Some(8), windows.clone());
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].id, CommandId::FocusTab(12, 11));

        let abbreviated = search_tabs("WstCst Bld", 1, Some(8), windows.clone());
        assert_eq!(abbreviated.len(), 1);
        assert_eq!(abbreviated[0].id, CommandId::FocusTab(12, 11));

        let selected = search_tabs("  Bld  window 2  tab 2  ", 1, Some(8), windows.clone());
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].id, CommandId::FocusTab(2, 10));

        let selected = search_tabs(r"Window 2 ^b ^tab\ 2$ !other", 1, Some(8), windows.clone());
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].id, CommandId::FocusTab(2, 10));
        let named = search_tabs(r"^west\ coast$ 'build'", 1, Some(8), windows.clone());
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].id, CommandId::FocusTab(12, 11));
        assert!(search_tabs("window 2 window 12", 1, Some(8), windows).is_empty());
    }

    #[test]
    fn tab_search_matches_a_draft_in_another_window_without_counting_it_as_a_login() {
        let windows = [tab_windows::WindowEntries {
            window: 2,
            name: None,
            entries: [SearchTab {
                state: query::TabState::default(),
                activity: None,
                group: 7,
                focused: None,
                title: "New · Build farm".into(),
                draft: Some(tab_title::DraftDestination {
                    address: "ops@build.example:2200".into(),
                    label: "Draft · Test failed",
                    exact: true,
                }),
            }]
            .into(),
        }];
        let find = |q, connected| {
            search_tabs(
                q,
                1,
                None,
                windows.clone(),
                &TabConnections::new(),
                connected,
            )
            .rows
        };
        let results = search_tabs(
            "draft",
            1,
            None,
            windows.clone(),
            &TabConnections::new(),
            false,
        );
        let id = CommandId::FocusTab(2, 7);
        assert_eq!(results.draft_address(&id), Some("ops@build.example:2200"));
        assert_eq!(results.draft_address(&CommandId::FocusTab(1, 7)), None);
        let copy = results.tab_address(0).unwrap();
        assert_eq!((copy.window, copy.group, copy.pane), (2, 7, None));
        assert_eq!(copy.address, "ops@build.example:2200");
        assert_eq!(results.preview_pane(&id), None);
        assert!(results.split_offer(0).is_none());
        let rows = find("Window 2 farm ops@build :2200$", false);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, CommandId::FocusTab(2, 7));
        assert_eq!(
            rows[0].label,
            "New · Build farm · Draft · Test failed · ops@build.example:2200"
        );
        assert_eq!(find("draft failed ^ops@build", false).len(), 1);
        assert!(find("farm !failed", false).is_empty());
        assert!(find("farm passed", false).is_empty());
        assert!(find("test failed", true).is_empty());
        assert!(find("farm !ops@build", false).is_empty());
        assert!(find("Window 1 farm", false).is_empty());
        assert!(find("ops@build", true).is_empty());
        assert!(find("farm", true).is_empty());
    }

    #[test]
    fn tab_search_uses_one_connection_per_match_and_keeps_the_tab_target() {
        let windows = [tab_windows::WindowEntries {
            window: 2,
            name: Some("West".to_owned().try_into().unwrap()),
            entries: [
                SearchTab {
                    state: query::TabState::default(),
                    activity: None,
                    group: 8,
                    focused: Some(81),
                    title: "Cockpit".into(),
                    draft: None,
                },
                SearchTab {
                    state: query::TabState::default(),
                    activity: None,
                    group: 9,
                    focused: Some(91),
                    title: "Tools".into(),
                    draft: None,
                },
                SearchTab {
                    state: query::TabState::default(),
                    activity: None,
                    group: 10,
                    focused: None,
                    title: "Fleet notes".into(),
                    draft: None,
                },
            ]
            .into(),
        }];
        let connections = TabConnections::from([
            (
                (2, 8),
                vec![
                    (
                        80,
                        ["Logs", "Fleet", "ops@conclav.io:22"],
                        Some("/var/log/app".into()),
                        true,
                    ),
                    (
                        81,
                        ["Shell", "Sandbox", "ops@conclav.dev:2222"],
                        Some("/srv/Team Projects".into()),
                        true,
                    ),
                ],
            ),
            (
                (1, 9),
                vec![(19, ["Other", "Fleet", "ops@wrong.host:22"], None, true)],
            ),
            (
                (2, 9),
                vec![(91, ["", "Servers", "ops@[2001:db8::1]:22"], None, false)],
            ),
        ]);
        let search = |q: &str| search_tabs(q, 1, None, windows.clone(), &connections, false);
        let id = CommandId::FocusTab(2, 8);
        assert_eq!(search("Cockpit").split_offer(0), None);
        assert_eq!(search("/srv/").split_offer(0), None);
        assert_eq!(search("/var/log").split_offer(0), Some((&id, 80)));
        let remembered = search("Cockpit").tab_address(0).unwrap();
        assert_eq!(remembered.pane, Some(81));
        assert_eq!(remembered.address, "ops@conclav.dev:2222");
        let matched = search("/var/log").tab_address(0).unwrap();
        assert_eq!(matched.pane, Some(80));
        assert_eq!(matched.address, "ops@conclav.io:22");
        assert!(remembered != matched);
        assert!(search("Servers").tab_address(0).is_none());
        assert_eq!(search("logs").split_offer(1), None);
        for (query, preview) in [
            ("", 81),
            ("Cockpit", 81),
            ("West !logs", 81),
            ("^logs$", 80),
            ("^fleet$", 80),
            ("West :2222$", 81),
            ("Cockpit /var/log", 80),
            ("Window 2 /srv/", 81),
        ] {
            let results = search(query);
            assert_eq!(results.preview_pane(&id), Some(preview), "{query}");
            assert_eq!(results.tab_panes[&(2, 8)].count, 2);
        }
        assert_eq!(
            search("Cockpit").preview_pane(&CommandId::FocusTab(1, 8)),
            None
        );
        let rows = |q: &str| search(q).rows;
        let found = rows("Window 2 west ckpt sndbx ^ops@conclav.dev :2222$");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, CommandId::FocusTab(2, 8));
        assert_eq!(
            found[0].label,
            "Cockpit · Shell · Sandbox · ops@conclav.dev:2222"
        );
        assert_eq!(found[0].chord, "Window 2 · West · Tab 1");
        assert!(rows("Fleet conclav.dev").is_empty());
        assert!(rows("Fleet /srv/").is_empty());
        assert!(rows("ops@conclav.dev /var/log").is_empty());
        let excluded = rows("Fleet !/var/log");
        assert_eq!(excluded.len(), 1);
        assert_eq!(excluded[0].label, "Fleet notes");
        assert_eq!(rows("Sandbox !/var/log")[0].id, CommandId::FocusTab(2, 8));
        assert!(rows("srvtmpj").is_empty());
        let folders = rows(r"Window 2 sndbx ^/srv/ Team\ Projects$");
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].id, CommandId::FocusTab(2, 8));
        assert_eq!(
            folders[0].label,
            "Cockpit · Shell · Sandbox · ops@conclav.dev:2222 · /srv/Team Projects"
        );
        assert_eq!(rows("/").len(), 1, "one tab even with two matching splits");
        assert!(rows("logs !conclav.io").is_empty());
        assert!(rows("wrong.host").is_empty());
        assert_eq!(
            rows("ops@[2001:db8::1]:22")[0].id,
            CommandId::FocusTab(2, 9)
        );
        assert!(rows("cnclvdv").is_empty());
        assert_eq!(rows("conclav.").len(), 1);
        assert_eq!(rows("fleet")[0].label, "Fleet notes");
        assert_eq!(rows("cockpit")[0].label, "Cockpit");
        assert_eq!(rows("Window 2")[0].label, "Cockpit");
    }

    #[test]
    fn login_scoped_tabs_require_membership_even_for_an_exact_title_or_an_empty_query() {
        let windows = [tab_windows::WindowEntries {
            window: 2,
            name: None,
            entries: [1, 2, 3]
                .map(|group| SearchTab {
                    state: query::TabState::default(),
                    activity: None,
                    group,
                    focused: Some(99),
                    title: "Build".into(),
                    draft: None,
                })
                .into(),
        }];
        let connections = TabConnections::from([
            ((1, 1), vec![(1, ["", "Fleet", "ops@build:22"], None, true)]),
            (
                (2, 2),
                vec![
                    (2, ["", "Fleet", "ops@build:22"], None, true),
                    (
                        3,
                        ["Logs", "Fleet", "ops@build:22"],
                        Some("/srv/logs".into()),
                        true,
                    ),
                ],
            ),
        ]);
        let search = |q| search_tabs(q, 1, None, windows.clone(), &connections, true);
        let id = CommandId::FocusTab(2, 2);
        assert_eq!(search("Build").split_offer(0), Some((&id, 2)));
        assert_eq!(search("/srv/logs").split_offer(0), Some((&id, 3)));
        assert_eq!(search("Build").preview_pane(&id), Some(2));
        assert_eq!(search("/srv/logs").preview_pane(&id), Some(3));
        let rows = |q| search(q).rows;
        for q in ["", "Window 2", "^build$", r"^tab\ 2$", "fleet /srv/"] {
            let found = rows(q);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].id, CommandId::FocusTab(2, 2));
            assert_eq!(found[0].chord, "Window 2 · Tab 2");
        }
        assert!(rows(r"^tab\ 1$").is_empty());
        assert!(rows("Window 1").is_empty());
    }

    #[test]
    fn tab_search_ranks_literal_matches_ahead_of_abbreviations() {
        let windows = [tab_windows::WindowEntries {
            window: 1,
            name: None,
            entries: [
                SearchTab {
                    state: query::TabState::default(),
                    activity: None,
                    group: 8,
                    focused: None,
                    title: "Build logs".into(),
                    draft: None,
                },
                SearchTab {
                    state: query::TabState::default(),
                    activity: None,
                    group: 9,
                    focused: None,
                    title: "Last blg".into(),
                    draft: None,
                },
            ]
            .into(),
        }];

        let rows = search_tabs("blg", 1, Some(8), windows, &TabConnections::new(), false).rows;
        assert_eq!(
            rows.iter().map(|row| &row.id).collect::<Vec<_>>(),
            [&CommandId::FocusTab(1, 9), &CommandId::FocusTab(1, 8)]
        );
    }

    #[test]
    fn find_tab_uses_reported_activity_even_on_custom_titles_and_without_a_login() {
        let mut analysis = SearchTab::fixture(3, "Triage");
        analysis.state.activity = Some(taskbar::ActivityKind::Working);
        analysis.activity = Some(taskbar::Activity {
            kind: taskbar::ActivityKind::Working,
            label: "1 of 3 finished".into(),
        });
        let window = tab_windows::WindowEntries {
            window: 7,
            name: None,
            entries: [SearchTab::fixture(1, "is:working"), analysis].into(),
        };
        let find = |query, connected| {
            search_tabs(
                query,
                1,
                None,
                [window.clone()],
                &TabConnections::new(),
                connected,
            )
            .rows
        };
        let rows = find("Window 7 has:status is:working finished", false);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Triage");
        assert_eq!(rows[0].id, CommandId::FocusTab(7, 3));
        assert_eq!(rows[0].chord, "Window 7 · Tab 2 · 1 of 3 finished");
        assert_eq!(find("!is:working", false)[0].id, CommandId::FocusTab(7, 1));
        assert_eq!(find("'is:working", false)[0].id, CommandId::FocusTab(7, 1));
        assert!(find("is:working", true).is_empty());
        assert!(find("is:done | is:error", false).is_empty());
    }

    fn profile_search_rows(
        catalog: &Profiles,
        destination: ProfileDestination,
        query: &str,
        login: Option<&profile_query::Login>,
    ) -> Vec<Row> {
        profile_results(catalog, destination, query, login, BTreeMap::new()).rows
    }

    #[test]
    fn profile_results_only_search_the_displayed_address_but_keep_exact_identity() {
        let mut catalog = Profiles::default();
        let mut ssh = SshOptions::from_destination("ops@[2001:db8::8]:2222").unwrap();
        ssh.user = "operator:fixture-hidden".into();
        let address = profile_query::address(&ssh);
        catalog.profiles.insert("Edge".into(), ssh);
        catalog.profile_order.push("Edge".into());
        let search = |q| profile_search_rows(&catalog, ProfileDestination::Tab, q, None);
        assert!(search("fixture-hidden").is_empty());
        assert!(search("user:operator").is_empty());
        assert!(search("user:ssh").is_empty());
        assert_eq!(search("host:2001:db8::8 port:2222").len(), 1);
        let rows = search("2001:db8::8");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Edge · SSH user@[2001:db8::8]:2222");
        assert!(rows[0].profile_address(&catalog).is_none());
        assert_eq!(
            rows[0].id,
            CommandId::LaunchProfile(ProfileDestination::Tab, "Edge".into(), Some(address))
        );
    }

    #[test]
    fn matching_profiles_keep_an_exact_login_scope_even_when_the_query_is_cleared() {
        let mut catalog = Profiles::default();
        let base = SshOptions::from_destination("pilot+red@[2001:db8::2]:2222").unwrap();
        for (name, ssh) in [
            ("West fleet", base.clone()),
            ("East fleet", base.clone()),
            (
                "West admin",
                SshOptions {
                    user: "root".into(),
                    ..base.clone()
                },
            ),
            (
                "West dev",
                SshOptions {
                    host: "2001:db8::3".into(),
                    ..base.clone()
                },
            ),
            ("West port", SshOptions { port: 22, ..base }),
        ] {
            catalog.profiles.insert(name.into(), ssh);
            catalog.profile_order.push(name.into());
        }
        let login = profile_query::Login::parse("ssh://pilot%2Bred@[2001:db8::2]:2222/").unwrap();
        let search = |q| profile_search_rows(&catalog, ProfileDestination::Tab, q, Some(&login));
        assert_eq!(search("").len(), 2);
        let counts = [
            ("West fleet".into(), 2),
            ("East fleet".into(), 1),
            ("West admin".into(), 2),
        ]
        .into();
        let matched = profile_results(
            &catalog,
            ProfileDestination::Tab,
            "is:multiple",
            Some(&login),
            counts,
        );
        assert_eq!(matched.rows.len(), 1);
        assert!(matched.rows[0].label.starts_with("West fleet · "));
        assert_eq!(search("wstflt :2222$").len(), 1);
        assert!(search("admin | dev | port | local").is_empty());
        assert_eq!(
            search("!west")[0].id,
            CommandId::LaunchProfile(
                ProfileDestination::Tab,
                "East fleet".into(),
                Some("pilot+red@[2001:db8::2]:2222".into())
            )
        );
        assert!(profile_query::Login::parse("ssh://ops%3Asecret@host").is_none());
    }

    #[test]
    fn profile_search_keeps_catalog_order_and_matches_names_and_addresses() {
        let mut catalog = Profiles::default();
        catalog.local.insert(
            "Terminal lab".into(),
            serde_json::from_value(serde_json::json!({"executable": "powershell.exe"})).unwrap(),
        );
        let ssh = serde_json::from_value::<SshOptions>(serde_json::json!({
            "host": "2001:db8::1", "port": 6789, "user": "ops", "auth": "none"
        }))
        .unwrap();
        catalog.profiles.insert("West lab".into(), ssh.clone());
        catalog
            .profiles
            .insert("West    lab".into(), SshOptions { port: 6792, ..ssh });
        catalog.profile_order = ["Terminal lab", "West    lab", "West lab"]
            .map(String::from)
            .into();

        let labels = |query| {
            profile_search_rows(&catalog, ProfileDestination::Tab, query, None)
                .into_iter()
                .map(|row| row.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(""),
            [
                "Terminal lab · Local",
                "West    lab · ops@[2001:db8::1]:6792",
                "West lab · ops@[2001:db8::1]:6789",
            ]
        );
        assert_eq!(labels("LOCAL LAB"), ["Terminal lab · Local"]);
        let jump = ProfileDestination::Jump { origin: 17 };
        assert_eq!(profile_search_rows(&catalog, jump, "", None).len(), 2);
        assert!(profile_search_rows(&catalog, jump, "Local", None).is_empty());
        assert_eq!(
            profile_search_rows(&catalog, jump, "wlab :6789$", None)[0].id,
            CommandId::LaunchProfile(
                jump,
                "West lab".into(),
                Some("ops@[2001:db8::1]:6789".into())
            )
        );
        assert_eq!(
            labels("6789 WEST OPS"),
            ["West lab · ops@[2001:db8::1]:6789"]
        );
        assert_eq!(labels("west lab")[0], "West lab · ops@[2001:db8::1]:6789");
        assert!(labels("west east").is_empty());
        assert_eq!(
            labels("WSTLB 6792"),
            ["West    lab · ops@[2001:db8::1]:6792"]
        );
        assert_eq!(
            labels("wstlb ops@[2001:db8::1]:6789"),
            ["West lab · ops@[2001:db8::1]:6789"]
        );
        assert!(labels("wstlb@6792").is_empty());
        assert_eq!(
            labels("^west 6792$ | 6789$ !6792"),
            ["West lab · ops@[2001:db8::1]:6789"]
        );
        assert_eq!(
            labels(r"^west\ lab$ 'ops'"),
            ["West lab · ops@[2001:db8::1]:6789"]
        );
        assert!(labels("'wstlb").is_empty());
        assert_eq!(
            labels("!local 6792$"),
            ["West    lab · ops@[2001:db8::1]:6792"]
        );
        assert_eq!(
            profile_search_rows(&catalog, ProfileDestination::Tab, "6792", None)[0].id,
            CommandId::LaunchProfile(
                ProfileDestination::Tab,
                "West    lab".into(),
                Some("ops@[2001:db8::1]:6792".into())
            )
        );
        assert_eq!(
            profile_search_rows(&catalog, ProfileDestination::Window, "local lab", None)[0].id,
            CommandId::LaunchProfile(ProfileDestination::Window, "Terminal lab".into(), None)
        );
        let mut commands = Vec::new();
        menu_rows(
            vec![MenuItem::item("window-profile", WINDOW_PROFILE_LABEL)],
            true,
            &mut commands,
        );
        assert_eq!(commands[0].label, WINDOW_PROFILE_LABEL);
        assert_eq!(
            commands[0].id,
            CommandId::Shortcut(Shortcut::OpenProfileInNewWindow)
        );
    }

    #[test]
    fn profile_finder_shortcuts_keep_profile_names_and_menu_actions_distinct() {
        let mut rows = Vec::new();
        let ssh = format!("{FIND_PROFILE_LABEL}    ops@example:22");
        let find = format!("{FIND_PROFILE_LABEL}    F13");
        assert_eq!(profile_menu_shortcut(&ssh), None);
        assert_eq!(profile_menu_shortcut(&find), Some(Shortcut::FindProfile));
        assert_eq!(
            profile_menu_shortcut(&format!("{WINDOW_PROFILE_LABEL}    Ctrl+Shift+G")),
            Some(Shortcut::OpenProfileInNewWindow)
        );
        menu_rows(
            vec![
                MenuItem::item("find-profile", find),
                MenuItem::item("profile:find", &ssh),
            ],
            true,
            &mut rows,
        );
        assert_eq!(rows[0].id, CommandId::Shortcut(Shortcut::FindProfile));
        assert_eq!(rows[0].label, FIND_PROFILE_LABEL);
        assert_eq!(rows[0].chord, "F13");
        assert_eq!(rows[1].id, CommandId::Profile(ssh));
        assert!(rows[1].chord.is_empty());
    }

    #[test]
    fn ssh_draft_shortcuts_keep_their_titles_and_leave_saved_addresses_alone() {
        for (key, title, shortcut) in [
            ("new-profile", NEW_PROFILE, Shortcut::NewProfile),
            (
                "quick-connect",
                quick_connect::LABEL,
                Shortcut::QuickConnect,
            ),
        ] {
            let label = format!("{title}    F17");
            assert_eq!(profile_menu_shortcut(title), Some(shortcut));
            assert_eq!(profile_menu_shortcut(&label), Some(shortcut));
            assert_eq!(
                profile_menu_shortcut(&format!("{title}    ops@host:22")),
                None
            );
            let mut rows = Vec::new();
            menu_rows(vec![MenuItem::item(key, label)], true, &mut rows);
            assert_eq!(rows[0].id, CommandId::Shortcut(shortcut));
            assert_eq!(rows[0].label, title);
            assert_eq!(rows[0].chord, "F17");
        }
    }

    #[test]
    fn profile_abbreviations_rank_after_literal_results() {
        let mut catalog = Profiles::default();
        let names = [
            "Process settings history",
            "PowerShell",
            "Remote psh helper",
            "Staging 6 run 79 node 2",
        ];
        for name in names {
            catalog.local.insert(
                name.into(),
                serde_json::from_value(serde_json::json!({"executable": "powershell.exe"}))
                    .unwrap(),
            );
        }
        catalog.profile_order = names.map(String::from).into();

        let labels = |query| {
            profile_search_rows(&catalog, ProfileDestination::Window, query, None)
                .into_iter()
                .map(|row| row.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels("psh"),
            [
                "Remote psh helper · Local",
                "PowerShell · Local",
                "Process settings history · Local"
            ]
        );
        assert!(labels("6792").is_empty());
    }

    #[test]
    fn select_all_menu_and_palette_share_the_configured_chord() {
        let mut rows = Vec::new();
        menu_rows(
            vec![
                MenuItem::item("select-all", "Select all terminal text    F10"),
                MenuItem::item("copy-selection", "Copy selection    Ctrl+Shift+C"),
            ],
            false,
            &mut rows,
        );
        assert_eq!(rows.len(), 1, "Copy has a separate pane-bound palette row");
        assert_eq!(rows[0].id, CommandId::Shortcut(Shortcut::SelectAll));
        assert_eq!(rows[0].chord, "F10");
        assert_eq!(rows[0].label, KeyAction::SelectAll.binding().label);
    }

    #[test]
    fn menu_labels_resolve_with_and_without_chords() {
        for action in [
            KeyAction::SshHealth,
            KeyAction::SftpFiles,
            KeyAction::CopyOneLine,
            KeyAction::CopySelectionMarkdown,
            KeyAction::CopyPaneText,
            KeyAction::PasteOneLine,
        ] {
            let label = action.binding().label;
            for chord in ["", "F6"] {
                let title = if chord.is_empty() {
                    label.to_string()
                } else {
                    format!("{label}    {chord}")
                };
                let mut rows = Vec::new();
                menu_rows(
                    vec![command_menu_item("formatted", title, false)],
                    false,
                    &mut rows,
                );
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].id, CommandId::Shortcut(Shortcut::from(action)));
                assert_eq!(rows[0].label, label);
                assert_eq!(rows[0].chord, chord);
                assert!(!rows[0].enabled);
            }
        }
    }

    #[test]
    fn profile_results_preserve_menu_order_within_each_action() {
        let mut rows = Vec::new();
        menu_rows(
            vec![
                MenuItem::item("local:z", "Zulu · Local"),
                MenuItem::item("profile:a", "Alpha    user@host:22"),
            ],
            true,
            &mut rows,
        );
        menu_rows(
            vec![
                MenuItem::item("z", "Split right with Zulu"),
                MenuItem::item("a", "Split right with Alpha"),
            ],
            false,
            &mut rows,
        );
        let labels = filter_commands(rows, "with")
            .into_iter()
            .map(|r| r.label)
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                "New tab with Zulu · Local",
                "New tab with Alpha    user@host:22",
                "Split right with Zulu",
                "Split right with Alpha",
            ]
        );
    }

    #[test]
    fn nested_profile_names_survive_filtering_and_dispatch() {
        let profile = "ops    west: blue";
        let label = format!("Split right with {profile}");
        let mut rows = Vec::new();
        menu_rows(
            vec![MenuItem::submenu(
                "right-profile",
                "Split",
                [MenuItem::item("command-palette", &label)],
            )],
            false,
            &mut rows,
        );
        let found = filter_commands(rows, "WEST ops");
        assert_eq!(found.len(), 1);
        let CommandId::Menu(callback) = &found[0].id else {
            panic!("expected menu command")
        };
        assert_eq!(found[0].label, label);
        assert!(matches!(tab_menu_message(callback.clone()),
            Message::SplitPane(Axis::Columns, Some(name)) if name == profile));

        let display = format!("{profile}    me@example:23");
        let mut rows = Vec::new();
        menu_rows(
            vec![MenuItem::item("profile:ops", &display)],
            true,
            &mut rows,
        );
        assert_eq!(rows[0].id, CommandId::Profile(display));
    }

    #[test]
    fn unavailable_tab_duplication_is_searchable_with_its_reason() {
        let mut rows = Vec::new();
        menu_rows(
            vec![MenuItem::disabled(
                "duplicate_tab_layout",
                "Duplicate tab layout: Select a terminal tab",
            )],
            false,
            &mut rows,
        );
        let found = filter_commands(rows, "duplicate layout");
        assert_eq!(found.len(), 1);
        assert!(!found[0].enabled);
        assert!(found[0].label.contains("Select a terminal tab"));
        assert_eq!(
            found[0].id,
            CommandId::Shortcut(Shortcut::DuplicateTabLayout)
        );
    }

    #[test]
    fn the_draft_finder_is_pinnable_but_individual_form_results_are_temporary() {
        let mut rows = filter_commands(
            vec![Row {
                id: CommandId::Shortcut(Shortcut::FindUnsavedDrafts),
                label: KeyAction::FindUnsavedDrafts.binding().label.into(),
                chord: String::new(),
                enabled: true,
            }],
            "unsaved drafts",
        );
        let pins = PinnedActions::default();
        assert_eq!(pins.selected_state(&rows[0]), Some(false));
        rows[0].id = CommandId::ResumeDraft(123, close_review::Draft::SshProfile);
        assert_eq!(pins.selected_state(&rows[0]), None);
        assert_eq!(
            Search::ReviewedDrafts.empty(""),
            "No unsaved drafts in this window"
        );
        assert_eq!(
            Search::ReviewedDrafts.empty("xyz"),
            "No matching unsaved drafts"
        );
    }

    #[test]
    fn command_draft_rows_are_transient_and_independent_of_sftp_edits_in_the_same_pane() {
        let origin = clipboard_paste::Origin {
            pane: 33,
            connection: 5,
            group: 1,
        };
        let choices = || {
            vec![
                Row::command_draft(1, origin, "Nightly\nBuild"),
                Row::sftp_draft(1, 4, 33, "Nightly", "pending.txt"),
                Row::command_draft(2, clipboard_paste::Origin { pane: 34, ..origin }, "Nightly"),
            ]
        };
        let mut rows = filter_commands(choices(), "nightly pane 33");
        assert_eq!(rows.len(), 2);
        let command = rows
            .iter()
            .find(|r| r.id == CommandId::ResumeCommandDraft(1, origin))
            .unwrap();
        assert_eq!(
            command.label,
            "Resume command draft · Nightly\\nBuild · pane 33"
        );
        let mut recent = RecentActions::default();
        recent.record(command);
        assert_eq!(PinnedActions::default().selected_state(command), None);
        assert_eq!(recent.promote(&mut rows), 0);
        assert_eq!(filter_commands(choices(), "command 34").len(), 1);
        assert!(filter_commands(choices(), "connection:5").is_empty());
    }

    #[test]
    fn sftp_draft_results_search_each_pane_without_retaining_paths_or_recent_actions() {
        let choices = || {
            vec![
                Row::sftp_draft(1, 12, 33, "conclav.dev", "/tmp/long\nname.txt"),
                Row::sftp_draft(2, 13, 34, "other", "C:\\private\\long\nname.txt"),
                Row::sftp_draft(3, 14, 35, "other", ""),
            ]
        };
        let mut rows = choices();
        assert_eq!(
            rows[1].label,
            "Resume SFTP draft · long\\nname.txt · other · pane 34"
        );
        let mut recent = RecentActions::default();
        recent.record(&rows[1]);
        assert_eq!(recent.promote(&mut rows), 0);
        assert_eq!(PinnedActions::default().selected_state(&rows[1]), None);
        for (query, target) in [
            (
                "conclav.dev",
                CommandId::ResumeDraft(1, close_review::Draft::Sftp(12)),
            ),
            (
                "pane 34",
                CommandId::ResumeDraft(2, close_review::Draft::Sftp(13)),
            ),
            (
                "untitled",
                CommandId::ResumeDraft(3, close_review::Draft::Sftp(14)),
            ),
        ] {
            assert_eq!(filter_commands(choices(), query)[0].id, target);
        }
        assert_eq!(filter_commands(rows, "name.txt").len(), 2);
    }

    #[test]
    fn command_abbreviations_rank_words_and_keep_literal_matches_first() {
        let row = |label: &str, enabled| Row {
            id: CommandId::Menu(label.to_owned()),
            label: label.to_owned(),
            chord: String::new(),
            enabled,
        };
        let labels: Vec<_> = filter_commands(
            vec![
                row("Process settings history", true),
                row("PowerShell", true),
                row("PSH archives", false),
                row("Shell Power", true),
            ],
            "pSh",
        )
        .into_iter()
        .map(|row| row.label)
        .collect();
        assert_eq!(
            labels,
            ["PSH archives", "PowerShell", "Process settings history"]
        );

        let found = filter_commands(
            vec![row("Rename tab title", true), row("Rename tab…", true)],
            "rnmtb",
        );
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].label, "Rename tab…");

        let mut rename = row("Rename tab…", true);
        rename.chord = "Ctrl+R".into();
        let found = filter_commands(vec![row("Rename tab title", true), rename], "ctrl+r rnmtb");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "Rename tab…");
        assert_eq!(filter_commands(vec![row("Édit pane", true)], "Ét").len(), 1);

        let label = format!("{} PowerShell", "a".repeat(1200));
        let query = format!("{}psh", "a".repeat(70));
        assert_eq!(filter_commands(vec![row(&label, true)], &query).len(), 1);
    }

    #[test]
    fn layout_availability_explains_the_blocker_without_matching_it_as_a_command() {
        let binding = KeyAction::DuplicateTabLayoutInCurrentFolders.binding();
        let label = format!(
            "{}: No current folder reported by palette-ssh. Check shell integration or use Duplicate tab layout.",
            binding.label
        );
        let mut rows = Vec::new();
        menu_rows(
            vec![MenuItem::disabled(binding.id, label.clone())],
            false,
            &mut rows,
        );
        for query in ["status check", "palette-ssh", "shell integration"] {
            assert!(filter_commands(rows.clone(), query).is_empty());
        }
        let found = filter_commands(rows, binding.label);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, label);
        assert!(!found[0].enabled);
    }

    #[test]
    fn search_includes_chords_and_orders_disabled_matches_after_enabled_commands() {
        let mut rows = Vec::new();
        menu_rows(
            vec![
                MenuItem::disabled("focus-left", "Focus left    F9"),
                MenuItem::item("focus-right", "Focus right    F8"),
                MenuItem::item("command-palette", "Command palette…    F7"),
            ],
            false,
            &mut rows,
        );
        let found = filter_commands(rows, " FOCUS ");
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[0].label.as_str(), found[0].chord.as_str()),
            ("Focus right", "F8")
        );
        assert!(!found[1].enabled);
        let found = filter_commands(found, "f9  left");
        assert_eq!(
            found[0].id,
            CommandId::Shortcut(Shortcut::FocusPane(Direction::Left))
        );
        assert_eq!(found.len(), 1);
    }
}
