//! Workspace shortcut definitions shared by the Windows input hook, menus and editor.
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    str::FromStr,
};
use wezterm_term::KeyModifiers as Mods;

mod portable;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Action {
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    FocusPreviousPane,
    FocusLastUsedSplit,
    PaneHistoryBack,
    PaneHistoryForward,
    FocusNextSplit,
    FocusPreviousSplit,
    ChooseSplit,
    SwapWithSplit,
    SwapWithLargestSplit,
    FocusNextUnread,
    FocusPreviousUnread,
    FocusNextWaiting,
    FocusPreviousWaiting,
    MarkSourceRead,
    ShowPaneAlerts,
    ResizeLeft,
    ResizeRight,
    ResizeUp,
    ResizeDown,
    SwapPaneLeft,
    SwapPaneRight,
    SwapPaneUp,
    SwapPaneDown,
    SplitRight,
    SplitBelow,
    SplitAuto,
    SplitRightInCurrentDirectory,
    SplitBelowInCurrentDirectory,
    NewTabInCurrentDirectory,
    NewTabOnSshConnection,
    SplitRightOnSshConnection,
    SplitBelowOnSshConnection,
    CopyCurrentDirectory,
    ZoomPane,
    RotateSplit,
    BalancePanes,
    ArrangePanesGrid,
    ArrangePanesColumns,
    ArrangePanesRows,
    ApplyWorkspaceLayout,
    UndoPaneLayout,
    RedoPaneLayout,
    ClosePane,
    MovePane,
    MovePaneToNewWindow,
    MovePaneToExistingTab,
    CommandPalette,
    FocusMode,
    DropDown,
    DropDownAutoHide,
    ToggleTabSidebar,
    ExpandSidebarTabs,
    CollapseSidebarTabs,
    NarrowTabSidebar,
    WidenTabSidebar,
    FitTabSidebar,
    ResetTabSidebarWidth,
    AlwaysOnTop,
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
    RenameTab,
    RenamePane,
    RenameWindow,
    FindTab,
    FindTabActivity,
    FindWindow,
    FindWorkspace,
    FindUnsavedDrafts,
    FindAlert,
    FindRecentAddress,
    FindMatchingProfiles,
    FindProfile,
    QuickConnect,
    NewProfile,
    TestConnection,
    OpenProfileInNewWindow,
    FindProfileSplitRight,
    FindProfileSplitBelow,
    FindClosedTab,
    FindClosedPane,
    FindCommandHistory,
    ComposeCommand,
    ToggleBookmark,
    ScrollUpLine,
    ScrollDownLine,
    ScrollVisiblePanesUp,
    ScrollVisiblePanesDown,
    PreviousBookmark,
    NextBookmark,
    ScrollbackBack,
    ScrollbackForward,
    PreviousCommandOutput,
    NextCommandOutput,
    InspectCommand,
    InsertCommandInView,
    CopyCommandInView,
    CopyCommandOutputInView,
    CopyCommandMarkdownInView,
    LookupCommandInView,
    SaveCommandOutputInView,
    ExplainCommandInView,
    CollectCommandInView,
    PreviousFailedCommand,
    NextFailedCommand,
    FindBookmark,
    FindWindowBookmarks,
    Find,
    FindNext,
    FindPrevious,
    FindAllPanes,
    ToggleSelectionHighlight,
    ClearPaneHighlights,
    KeyboardHints,
    CopyMode,
    SelectAll,
    CopyOneLine,
    CopySelectionMarkdown,
    CopyPaneText,
    CopyPaneTextMarkdown,
    PasteOneLine,
    ClearScrollback,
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
    SelectTab(u8),
    Workspaces,
}
pub struct Binding {
    pub action: Action,
    pub id: &'static str,
    pub label: &'static str,
    default: Option<Chord>,
}
impl Binding {
    pub fn default_chord(&self) -> Option<Chord> {
        self.default
    }

    const fn new(
        action: Action,
        id: &'static str,
        label: &'static str,
        key: u32,
        mods: Mods,
    ) -> Self {
        Self {
            action,
            id,
            label,
            default: if key == 0 {
                None
            } else {
                Some(Chord { key, mods })
            },
        }
    }
}
const CTRL_ALT: Mods = Mods::CTRL.union(Mods::ALT);
const CTRL_SHIFT: Mods = Mods::CTRL.union(Mods::SHIFT);
const ALT_SHIFT: Mods = Mods::ALT.union(Mods::SHIFT);
const PANE: Mods = CTRL_ALT.union(Mods::SHIFT);
use Action::*;
pub const BINDINGS: &[Binding] = &[
    Binding::new(FocusLeft, "focus_left", "Focus left", 0x25, CTRL_ALT),
    Binding::new(FocusRight, "focus_right", "Focus right", 0x27, CTRL_ALT),
    Binding::new(FocusUp, "focus_up", "Focus above", 0x26, CTRL_ALT),
    Binding::new(FocusDown, "focus_down", "Focus below", 0x28, CTRL_ALT),
    Binding::new(
        FocusPreviousPane,
        "focus_previous_pane",
        "Focus previous pane",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FocusLastUsedSplit,
        "focus_last_used_split",
        "Focus last-used split",
        0,
        Mods::NONE,
    ),
    Binding::new(
        PaneHistoryBack,
        "pane_history_back",
        "Go back to previous pane",
        0,
        Mods::NONE,
    ),
    Binding::new(
        PaneHistoryForward,
        "pane_history_forward",
        "Go forward to next pane",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FocusNextSplit,
        "focus_next_split",
        "Focus next split",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FocusPreviousSplit,
        "focus_previous_split",
        "Focus previous split",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ChooseSplit,
        "choose_split",
        "Choose split visually",
        0,
        Mods::NONE,
    ),
    Binding::new(
        SwapWithSplit,
        "swap_with_split",
        "Swap with split visually",
        0,
        Mods::NONE,
    ),
    Binding::new(
        SwapWithLargestSplit,
        "swap_with_largest_split",
        "Swap with largest split",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FocusNextUnread,
        "focus_next_unread",
        "Focus next unread source",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FocusPreviousUnread,
        "focus_previous_unread",
        "Focus previous unread source",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FocusNextWaiting,
        "focus_next_waiting",
        "Focus next waiting pane",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FocusPreviousWaiting,
        "focus_previous_waiting",
        "Focus previous waiting pane",
        0,
        Mods::NONE,
    ),
    Binding::new(
        MarkSourceRead,
        "mark_source_read",
        "Mark current source read",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ShowPaneAlerts,
        "show_pane_alerts",
        "Show pane alerts",
        0,
        Mods::NONE,
    ),
    Binding::new(ResizeLeft, "resize_left", "Resize left", 0x25, ALT_SHIFT),
    Binding::new(ResizeRight, "resize_right", "Resize right", 0x27, ALT_SHIFT),
    Binding::new(ResizeUp, "resize_up", "Resize up", 0x26, ALT_SHIFT),
    Binding::new(ResizeDown, "resize_down", "Resize down", 0x28, ALT_SHIFT),
    Binding::new(
        SwapPaneLeft,
        "swap_pane_left",
        "Swap pane left",
        0,
        Mods::NONE,
    ),
    Binding::new(
        SwapPaneRight,
        "swap_pane_right",
        "Swap pane right",
        0,
        Mods::NONE,
    ),
    Binding::new(SwapPaneUp, "swap_pane_up", "Swap pane up", 0, Mods::NONE),
    Binding::new(
        SwapPaneDown,
        "swap_pane_down",
        "Swap pane down",
        0,
        Mods::NONE,
    ),
    Binding::new(SplitRight, "split_right", "Split right", 0x27, PANE),
    Binding::new(SplitBelow, "split_below", "Split below", 0x28, PANE),
    Binding::new(
        SplitAuto,
        "split_auto",
        "Split automatically",
        0,
        Mods::NONE,
    ),
    Binding::new(
        SplitRightInCurrentDirectory,
        "split_right_in_current_directory",
        "Split right in current directory",
        0,
        Mods::NONE,
    ),
    Binding::new(
        SplitBelowInCurrentDirectory,
        "split_below_in_current_directory",
        "Split below in current directory",
        0,
        Mods::NONE,
    ),
    Binding::new(
        NewTabInCurrentDirectory,
        "new_tab_in_current_directory",
        "New tab in current directory",
        0,
        Mods::NONE,
    ),
    Binding::new(
        NewTabOnSshConnection,
        "new_tab_on_ssh_connection",
        "New tab on this SSH connection",
        0,
        Mods::NONE,
    ),
    Binding::new(
        SplitRightOnSshConnection,
        "split_right_on_ssh_connection",
        "Split right on this SSH connection",
        0,
        Mods::NONE,
    ),
    Binding::new(
        SplitBelowOnSshConnection,
        "split_below_on_ssh_connection",
        "Split below on this SSH connection",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CopyCurrentDirectory,
        "copy_current_directory",
        "Copy current directory",
        0,
        Mods::NONE,
    ),
    Binding::new(ZoomPane, "zoom_pane", "Zoom pane", 0x5a, PANE),
    Binding::new(RotateSplit, "rotate_split", "Rotate split", 0, Mods::NONE),
    Binding::new(
        BalancePanes,
        "balance_panes",
        "Balance panes",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ArrangePanesGrid,
        "arrange_panes_grid",
        "Arrange panes in a grid",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ArrangePanesColumns,
        "arrange_panes_columns",
        "Arrange panes in columns",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ArrangePanesRows,
        "arrange_panes_rows",
        "Arrange panes in rows",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ApplyWorkspaceLayout,
        "apply_workspace_layout",
        "Apply pane layout…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        UndoPaneLayout,
        "undo_pane_layout",
        "Undo pane layout",
        0,
        Mods::NONE,
    ),
    Binding::new(
        RedoPaneLayout,
        "redo_pane_layout",
        "Redo pane layout",
        0,
        Mods::NONE,
    ),
    Binding::new(ClosePane, "close_pane", "Close pane", 0x57, PANE),
    Binding::new(MovePane, "move_pane", "Move pane to new tab", 0, Mods::NONE),
    Binding::new(
        MovePaneToNewWindow,
        "move_pane_to_new_window",
        "Move pane to new window",
        0,
        Mods::NONE,
    ),
    Binding::new(
        MovePaneToExistingTab,
        "move_pane_to_existing_tab",
        "Move pane to existing tab…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CommandPalette,
        "command_palette",
        "Command palette",
        0x4b,
        CTRL_SHIFT,
    ),
    Binding::new(FocusMode, "focus_mode", "Toggle focus mode", 0, Mods::NONE),
    Binding::new(
        DropDownAutoHide,
        "drop_down_auto_hide",
        "Toggle drop-down auto-hide",
        0,
        Mods::NONE,
    ),
    Binding::new(
        DropDown,
        "drop_down",
        "Toggle drop-down mode",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ToggleTabSidebar,
        "toggle_tab_sidebar",
        "Toggle tab sidebar",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ExpandSidebarTabs,
        "expand_sidebar_tabs",
        "Expand all split tabs",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CollapseSidebarTabs,
        "collapse_sidebar_tabs",
        "Collapse all split tabs",
        0,
        Mods::NONE,
    ),
    Binding::new(
        NarrowTabSidebar,
        "narrow_tab_sidebar",
        "Narrow tab sidebar",
        0,
        Mods::NONE,
    ),
    Binding::new(
        WidenTabSidebar,
        "widen_tab_sidebar",
        "Widen tab sidebar",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FitTabSidebar,
        "fit_tab_sidebar",
        "Fit tab sidebar to titles",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ResetTabSidebarWidth,
        "reset_tab_sidebar_width",
        "Reset tab sidebar width",
        0,
        Mods::NONE,
    ),
    Binding::new(AlwaysOnTop, "always_on_top", "Always on top", 0, Mods::NONE),
    Binding::new(PanePicker, "pane_picker", "Find pane", 0x50, CTRL_SHIFT),
    Binding::new(
        FindPaneActivity,
        "find_pane_activity",
        "Show pane activity",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindWaitingPanes,
        "find_waiting_panes",
        "Find panes waiting for input",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindUnreadPanes,
        "find_unread_panes",
        "Find panes with unread alerts",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ManageLineAlerts,
        "manage_line_alerts",
        "Manage matching line alerts",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindRecentPanes,
        "find_recent_panes",
        "Recently used panes…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindSshConnections,
        "find_ssh_connections",
        "Show SSH connections",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindOfflineSsh,
        "find_offline_ssh",
        "Find offline SSH panes",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindSshPrompts,
        "find_ssh_prompts",
        "Find SSH prompts",
        0,
        Mods::NONE,
    ),
    Binding::new(SshHealth, "ssh_health", "SSH Health", 0, Mods::NONE),
    Binding::new(SftpFiles, "sftp_files", "SFTP files", 0, Mods::NONE),
    Binding::new(RenameTab, "rename_tab", "Rename tab…", 0, Mods::NONE),
    Binding::new(
        RenamePane,
        "rename_pane",
        "Rename focused pane…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        RenameWindow,
        "rename_window",
        "Rename window…",
        0,
        Mods::NONE,
    ),
    Binding::new(FindTab, "find_tab", "Find tab", 0, Mods::NONE),
    Binding::new(
        FindTabActivity,
        "find_tab_activity",
        "Show tab activity",
        0,
        Mods::NONE,
    ),
    Binding::new(FindWindow, "find_window", "Find window", 0, Mods::NONE),
    Binding::new(
        FindWorkspace,
        "find_workspace",
        "Find workspace…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindUnsavedDrafts,
        "find_unsaved_drafts",
        "Find unsaved drafts…",
        0,
        Mods::NONE,
    ),
    Binding::new(FindAlert, "find_alert", "Find alert", 0, Mods::NONE),
    Binding::new(
        FindRecentAddress,
        "find_recent_ssh_address",
        "Find recent SSH address…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindMatchingProfiles,
        "find_matching_ssh_profiles",
        "Find profiles for this SSH address…",
        0,
        Mods::NONE,
    ),
    Binding::new(FindProfile, "find_profile", "Find profile…", 0, Mods::NONE),
    Binding::new(
        QuickConnect,
        "quick_connect",
        "Quick connect…",
        0,
        Mods::NONE,
    ),
    Binding::new(NewProfile, "new_profile", "New Profile…", 0, Mods::NONE),
    Binding::new(
        TestConnection,
        "test_connection",
        "Test connection",
        0,
        Mods::NONE,
    ),
    Binding::new(
        OpenProfileInNewWindow,
        "open_profile_in_new_window",
        "Open profile in new window…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindProfileSplitRight,
        "find_profile_split_right",
        "Find profile to split right…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindProfileSplitBelow,
        "find_profile_split_below",
        "Find profile to split below…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindClosedTab,
        "find_closed_tab",
        "Recently closed tabs",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindClosedPane,
        "find_closed_pane",
        "Recently closed panes…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ComposeCommand,
        "compose_command",
        "Compose command…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindCommandHistory,
        "find_command_history",
        "Find command history",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ToggleBookmark,
        "toggle_scrollback_bookmark",
        "Toggle scrollback bookmark",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ScrollUpLine,
        "scroll_up_line",
        "Scroll up one line",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ScrollDownLine,
        "scroll_down_line",
        "Scroll down one line",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ScrollVisiblePanesUp,
        "scroll_visible_panes_up",
        "Scroll visible panes up a page",
        0x21,
        ALT_SHIFT,
    ),
    Binding::new(
        ScrollVisiblePanesDown,
        "scroll_visible_panes_down",
        "Scroll visible panes down a page",
        0x22,
        ALT_SHIFT,
    ),
    Binding::new(
        PreviousBookmark,
        "previous_bookmark",
        "Previous bookmark",
        0,
        Mods::NONE,
    ),
    Binding::new(
        NextBookmark,
        "next_bookmark",
        "Next bookmark",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ScrollbackBack,
        "scrollback_back",
        "Jump back in scrollback",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ScrollbackForward,
        "scrollback_forward",
        "Jump forward in scrollback",
        0,
        Mods::NONE,
    ),
    Binding::new(
        PreviousCommandOutput,
        "previous_command_output",
        "Previous command output",
        0,
        Mods::NONE,
    ),
    Binding::new(
        NextCommandOutput,
        "next_command_output",
        "Next command output",
        0,
        Mods::NONE,
    ),
    Binding::new(
        InspectCommand,
        "inspect_command_in_view",
        "Open command in view",
        0,
        Mods::NONE,
    ),
    Binding::new(
        InsertCommandInView,
        "insert_command_in_view",
        "Insert command in view",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CopyCommandInView,
        "copy_command_in_view",
        "Copy command in view",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CopyCommandOutputInView,
        "copy_command_output_in_view",
        "Copy command output in view",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CopyCommandMarkdownInView,
        "copy_command_markdown_in_view",
        "Copy command and output in view as Markdown",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ExplainCommandInView,
        "explain_command_in_view",
        "Explain command in view with OpenRouter",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CollectCommandInView,
        "collect_command_in_view",
        "Add command output in view to SSH scratchpad",
        0,
        Mods::NONE,
    ),
    Binding::new(
        SaveCommandOutputInView,
        "save_command_output_in_view",
        "Save command output in view…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        LookupCommandInView,
        "lookup_command_in_view",
        "Look up manual for command in view",
        0,
        Mods::NONE,
    ),
    Binding::new(
        PreviousFailedCommand,
        "previous_failed_command",
        "Previous failed command",
        0,
        Mods::NONE,
    ),
    Binding::new(
        NextFailedCommand,
        "next_failed_command",
        "Next failed command",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindBookmark,
        "find_scrollback_bookmark",
        "Find scrollback bookmark",
        0,
        Mods::NONE,
    ),
    Binding::new(
        FindWindowBookmarks,
        "find_window_bookmarks",
        "Find bookmarks across panes",
        0,
        Mods::NONE,
    ),
    Binding::new(Find, "find", "Find in scrollback", 0x46, CTRL_SHIFT),
    Binding::new(FindNext, "find_next", "Find next", 0x72, Mods::NONE),
    Binding::new(
        FindPrevious,
        "find_previous",
        "Find previous",
        0x72,
        Mods::SHIFT,
    ),
    Binding::new(
        FindAllPanes,
        "find_all_panes",
        "Find in all panes",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ToggleSelectionHighlight,
        "toggle_selection_highlight",
        "Toggle selected text highlight",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ClearPaneHighlights,
        "clear_pane_highlights",
        "Clear pane highlights",
        0,
        Mods::NONE,
    ),
    Binding::new(
        KeyboardHints,
        "keyboard_hints",
        "Keyboard hints",
        0x48,
        CTRL_SHIFT,
    ),
    Binding::new(
        CopyMode,
        "copy_mode",
        "Keyboard copy mode",
        0x58,
        CTRL_SHIFT,
    ),
    Binding::new(
        SelectAll,
        "select_all",
        "Select all terminal text",
        0x41,
        CTRL_SHIFT,
    ),
    Binding::new(
        CopyOneLine,
        "copy_selection_one_line",
        "Copy selection as one line",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CopySelectionMarkdown,
        "copy_selection_markdown",
        "Copy selection as Markdown",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CopyPaneText,
        "copy_pane_text",
        "Copy visible pane text",
        0,
        Mods::NONE,
    ),
    Binding::new(
        CopyPaneTextMarkdown,
        "copy_pane_text_markdown",
        "Copy visible pane text as Markdown",
        0,
        Mods::NONE,
    ),
    Binding::new(
        PasteOneLine,
        "paste_one_line",
        "Paste as one line…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ClearScrollback,
        "clear_scrollback",
        "Clear scrollback",
        0,
        Mods::NONE,
    ),
    Binding::new(Workspaces, "workspaces", "Workspaces", 0, Mods::NONE),
    Binding::new(NextTab, "next_tab", "Next tab", 0x09, Mods::CTRL),
    Binding::new(
        PreviousTab,
        "previous_tab",
        "Previous tab",
        0x09,
        CTRL_SHIFT,
    ),
    Binding::new(MoveTabLeft, "move_tab_left", "Move tab left", 0, Mods::NONE),
    Binding::new(
        MoveTabToPosition,
        "move_tab_to_position",
        "Move tab to position…",
        0,
        Mods::NONE,
    ),
    Binding::new(
        MoveTabRight,
        "move_tab_right",
        "Move tab right",
        0,
        Mods::NONE,
    ),
    Binding::new(NewTab, "new_tab", "New tab", 0x54, CTRL_SHIFT),
    Binding::new(
        DuplicateTabLayout,
        "duplicate_tab_layout",
        "Duplicate tab layout",
        0,
        Mods::NONE,
    ),
    Binding::new(
        DuplicateTabLayoutInCurrentFolders,
        "duplicate_tab_layout_in_current_folders",
        "Duplicate tab layout in current folders",
        0,
        Mods::NONE,
    ),
    Binding::new(
        DuplicateTabLayoutInNewWindow,
        "duplicate_tab_layout_in_new_window",
        "Duplicate tab layout in new window",
        0,
        Mods::NONE,
    ),
    Binding::new(CloseTab, "close_tab", "Close tab", 0x57, CTRL_SHIFT),
    Binding::new(
        ReopenClosedTab,
        "reopen_closed_tab",
        "Reopen last closed tab layout",
        0,
        Mods::NONE,
    ),
    Binding::new(
        ReopenClosedPane,
        "reopen_closed_pane",
        "Reopen last closed pane",
        0,
        Mods::NONE,
    ),
    Binding::new(SelectTab(1), "select_tab_1", "Select tab 1", 0x31, CTRL_ALT),
    Binding::new(SelectTab(2), "select_tab_2", "Select tab 2", 0x32, CTRL_ALT),
    Binding::new(SelectTab(3), "select_tab_3", "Select tab 3", 0x33, CTRL_ALT),
    Binding::new(SelectTab(4), "select_tab_4", "Select tab 4", 0x34, CTRL_ALT),
    Binding::new(SelectTab(5), "select_tab_5", "Select tab 5", 0x35, CTRL_ALT),
    Binding::new(SelectTab(6), "select_tab_6", "Select tab 6", 0x36, CTRL_ALT),
    Binding::new(SelectTab(7), "select_tab_7", "Select tab 7", 0x37, CTRL_ALT),
    Binding::new(SelectTab(8), "select_tab_8", "Select tab 8", 0x38, CTRL_ALT),
    Binding::new(SelectTab(9), "select_tab_9", "Select tab 9", 0x39, CTRL_ALT),
];

impl Action {
    pub fn binding(self) -> &'static Binding {
        BINDINGS
            .iter()
            .find(|b| b.action == self)
            .expect("registered shortcut action")
    }
    fn requires_terminal(self) -> bool {
        matches!(
            self,
            FocusLeft
                | FocusRight
                | FocusUp
                | FocusDown
                | FocusNextSplit
                | FocusPreviousSplit
                | FocusLastUsedSplit
                | PaneHistoryBack
                | PaneHistoryForward
                | ChooseSplit
                | SwapWithSplit
                | SwapWithLargestSplit
                | ResizeLeft
                | ResizeRight
                | ResizeUp
                | ResizeDown
                | SwapPaneLeft
                | SwapPaneRight
                | SwapPaneUp
                | SwapPaneDown
                | SplitRight
                | SplitBelow
                | SplitAuto
                | FindProfileSplitRight
                | FindProfileSplitBelow
                | SplitRightInCurrentDirectory
                | SplitBelowInCurrentDirectory
                | NewTabInCurrentDirectory
                | NewTabOnSshConnection
                | SplitRightOnSshConnection
                | SplitBelowOnSshConnection
                | SshHealth
                | SftpFiles
                | CopyCurrentDirectory
                | RenameTab
                | ShowPaneAlerts
                | RenamePane
                | ZoomPane
                | RotateSplit
                | BalancePanes
                | ArrangePanesGrid
                | ArrangePanesColumns
                | ArrangePanesRows
                | ApplyWorkspaceLayout
                | UndoPaneLayout
                | RedoPaneLayout
                | ClosePane
                | MovePane
                | MovePaneToNewWindow
                | MovePaneToExistingTab
                | Find
                | FindNext
                | FindPrevious
                | ToggleSelectionHighlight
                | ClearPaneHighlights
                | DuplicateTabLayout
                | DuplicateTabLayoutInCurrentFolders
                | DuplicateTabLayoutInNewWindow
                | KeyboardHints
                | CopyMode
                | SelectAll
                | CopyOneLine
                | CopySelectionMarkdown
                | CopyPaneText
                | CopyPaneTextMarkdown
                | PasteOneLine
                | ClearScrollback
                | ToggleBookmark
                | ScrollUpLine
                | ScrollDownLine
                | ScrollVisiblePanesUp
                | ScrollVisiblePanesDown
                | PreviousBookmark
                | NextBookmark
                | ScrollbackBack
                | ScrollbackForward
                | PreviousCommandOutput
                | NextCommandOutput
                | InspectCommand
                | InsertCommandInView
                | CopyCommandInView
                | CopyCommandOutputInView
                | CopyCommandMarkdownInView
                | LookupCommandInView
                | SaveCommandOutputInView
                | ExplainCommandInView
                | CollectCommandInView
                | PreviousFailedCommand
                | NextFailedCommand
                | FindBookmark
        )
    }
}

const KEY_NAMES: &[(u32, &str)] = &[
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0d, "Enter"),
    (0x1b, "Escape"),
    (0x20, "Space"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2d, "Insert"),
    (0x2e, "Delete"),
    (0xba, "Semicolon"),
    (0xbb, "Equal"),
    (0xbc, "Comma"),
    (0xbd, "Minus"),
    (0xbe, "Period"),
    (0xbf, "Slash"),
    (0xc0, "Backtick"),
    (0xdb, "LeftBracket"),
    (0xdc, "Backslash"),
    (0xdd, "RightBracket"),
    (0xde, "Quote"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Chord {
    pub key: u32,
    pub mods: Mods,
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (modifier, name) in [
            (Mods::CTRL, "Ctrl"),
            (Mods::ALT, "Alt"),
            (Mods::SHIFT, "Shift"),
        ] {
            if self.mods.contains(modifier) {
                write!(f, "{name}+")?;
            }
        }
        match self.key {
            0x41..=0x5a | 0x30..=0x39 => write!(f, "{}", char::from(self.key as u8)),
            0x70..=0x87 => write!(f, "F{}", self.key - 0x6f),
            key => f.write_str(
                KEY_NAMES
                    .iter()
                    .find(|(k, _)| *k == key)
                    .ok_or(fmt::Error)?
                    .1,
            ),
        }
    }
}
impl From<Chord> for String {
    fn from(chord: Chord) -> Self {
        chord.to_string()
    }
}
impl TryFrom<String> for Chord {
    type Error = anyhow::Error;
    fn try_from(s: String) -> Result<Self> {
        s.parse()
    }
}
impl FromStr for Chord {
    type Err = anyhow::Error;
    fn from_str(text: &str) -> Result<Self> {
        let mut parts = text.split('+').map(str::trim);
        let key_name = parts.next_back().unwrap_or_default().to_ascii_uppercase();
        let mut mods = Mods::NONE;
        for part in parts {
            let modifier = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => Mods::CTRL,
                "alt" => Mods::ALT,
                "shift" => Mods::SHIFT,
                _ => bail!("Unknown modifier '{part}'. Use Ctrl, Alt or Shift."),
            };
            ensure!(!mods.contains(modifier), "Modifier '{part}' appears twice.");
            mods |= modifier;
        }
        let key = match key_name.as_bytes() {
            [key] if key.is_ascii_alphanumeric() => u32::from(*key),
            _ if let Some(number) = key_name
                .strip_prefix('F')
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| (1..=24).contains(n)) =>
            {
                0x6f + number
            }
            _ => KEY_NAMES
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(&key_name))
                .map(|(vk, _)| *vk)
                .ok_or_else(|| {
                    anyhow::anyhow!("Choose a letter, digit, F1–F24 or a named key such as Right.")
                })?,
        };
        ensure!(
            mods.intersects(Mods::CTRL | Mods::ALT) || (0x70..=0x87).contains(&key),
            "Use Ctrl or Alt with this key so ordinary typing and navigation stay available."
        );
        let chord = Self { key, mods };
        ensure!(
            !chord.reserved(),
            "{chord} is already used by Windows or a terminal editing command."
        );
        Ok(chord)
    }
}
impl Chord {
    /// Describe a recorded Windows key even if the editor will flag it as reserved.
    /// Unsupported keys must never reach Display or lose a modifier in translation.
    pub fn recorded_text(key: u32, mods: Mods, right_alt: bool) -> Result<String> {
        ensure!(
            !right_alt,
            "Right Alt is reserved for typing. Use Left Alt for shortcuts."
        );
        ensure!(
            (mods - (Mods::CTRL | Mods::ALT | Mods::SHIFT)).is_empty(),
            "Use Ctrl, Alt or Shift as shortcut modifiers."
        );
        ensure!(
            matches!(key, 0x30..=0x39 | 0x41..=0x5a | 0x70..=0x87)
                || KEY_NAMES.iter().any(|(vk, _)| *vk == key),
            "That key cannot be assigned. Try a letter, digit, function key or navigation key."
        );
        Ok(Self { key, mods }.to_string())
    }
    /// Apply the same stricter rules to global shortcuts from Settings and launch arguments.
    pub fn validate_summon(self) -> Result<Self> {
        ensure!(
            self.key != 0x7b,
            "Windows reserves F12 for the debugger. Choose another key."
        );
        let modifiers = self.mods & (Mods::CTRL | Mods::ALT | Mods::SHIFT);
        ensure!(
            modifiers.bits().count_ones() >= 2
                || (modifiers.intersects(Mods::CTRL | Mods::ALT)
                    && (0x70..=0x87).contains(&self.key)),
            "Use two modifiers or a function key with Ctrl or Alt, such as Ctrl+Alt+F8."
        );
        Ok(self)
    }

    // These commands are handled outside the workspace action map.
    fn reserved(self) -> bool {
        let Self { key, mods } = self;
        let ctrl = mods.contains(Mods::CTRL);
        let alt = mods.contains(Mods::ALT);
        let shift = mods.contains(Mods::SHIFT);
        matches!(key, 0x74 | 0x7a)
            || (alt && matches!(key, 0x73 | 0x20 | 0x09 | 0x1b))
            || (ctrl && alt && key == 0x2e)
            || (ctrl && key == 0x1b)
            || (ctrl && key == 0x56)
            || (ctrl && !alt && matches!(key, 0x43 | 0x2d | 0xbb | 0xbd | 0x30))
            || (shift && key == 0x2d)
            || (shift && mods != ALT_SHIFT && matches!(key, 0x21 | 0x22))
            || (mods == CTRL_SHIFT && matches!(key, 0x26 | 0x28 | 0x23 | 0x24))
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Shortcuts(BTreeMap<String, Option<Chord>>);

impl Shortcuts {
    pub fn get(&self, binding: &Binding) -> Option<Chord> {
        if let Some(assigned) = self.0.get(binding.id) {
            return *assigned;
        }
        // A later release can add a default that the user already assigned.
        binding.default.filter(|chord| {
            !BINDINGS
                .iter()
                .any(|other| self.0.get(other.id) == Some(&Some(*chord)))
        })
    }

    pub fn owner(&self, chord: Chord) -> Option<Action> {
        BINDINGS
            .iter()
            .find(|binding| self.get(binding) == Some(chord))
            .map(|binding| binding.action)
    }

    pub fn set(&mut self, action: Action, chord: Option<Chord>) -> Result<()> {
        if let Some(chord) = chord
            && let Some(other) = self.owner(chord)
            && other != action
        {
            bail!(
                "{chord} is already assigned to {}. Clear or change that shortcut first.",
                other.binding().label
            );
        }
        self.write(action, chord);
        Ok(())
    }

    /// Move an effective shortcut only if its confirmed owner still holds it.
    pub fn reassign(&mut self, chord: Chord, from: Action, to: Action) -> Result<()> {
        ensure!(
            from != to && self.owner(chord) == Some(from),
            "The shortcut changed. Review the current assignment and try again."
        );
        // Clearing a custom binding can temporarily expose a newer default.
        // Move both overrides together so that default stays shadowed.
        self.write(from, None);
        self.write(to, Some(chord));
        Ok(())
    }

    fn write(&mut self, action: Action, chord: Option<Chord>) {
        let binding = action.binding();
        if binding.default == chord {
            self.0.remove(binding.id);
        } else {
            self.0.insert(binding.id.into(), chord);
        }
    }

    pub fn restore(&mut self, action: Action) -> Result<()> {
        self.set(action, action.binding().default)
    }

    /// Replace recognized keys together, so a swap never creates an intermediate
    /// collision. Keep unknown settings and explicitly saved defaults intact.
    pub(crate) fn with_layout(&self, layout: &Self) -> Result<Self> {
        layout.keymap()?;
        let mut updated = self.clone();
        for binding in BINDINGS {
            let next = layout.get(binding);
            if self.get(binding) != next {
                updated.write(binding.action, next);
            }
        }
        // Moving a key can uncover a previously displaced default. Keep it
        // unassigned if that is what the user reviewed.
        for binding in BINDINGS {
            if layout.get(binding).is_none() && updated.get(binding).is_some() {
                updated.write(binding.action, None);
            }
        }
        updated.keymap()?;
        Ok(updated)
    }

    pub fn keymap(&self) -> Result<KeyMap> {
        let mut keys = HashMap::new();
        for binding in BINDINGS {
            if let Some(chord) = self.get(binding)
                && let Some(other) = keys.insert(chord, binding.action)
            {
                bail!(
                    "{chord} is assigned to both {} and {}.",
                    binding.label,
                    other.binding().label
                );
            }
        }
        Ok(KeyMap(keys))
    }
}
pub struct KeyMap(HashMap<Chord, Action>);
impl KeyMap {
    /// The Find box keeps window shortcuts and its own navigation while native
    /// text editing owns the remaining keys.
    pub fn resolve_in_find(&self, key: u32, mods: Mods, right_alt: bool) -> Option<Action> {
        self.resolve(key, mods, true, right_alt).filter(|action| {
            !action.requires_terminal() || matches!(action, Find | FindNext | FindPrevious)
        })
    }

    pub fn resolve(&self, key: u32, mods: Mods, terminal: bool, right_alt: bool) -> Option<Action> {
        self.lookup(key, mods, right_alt)
            .filter(|action| *action != TestConnection && (terminal || !action.requires_terminal()))
    }

    pub fn resolve_in_profile(&self, key: u32, mods: Mods, right_alt: bool) -> Option<Action> {
        self.lookup(key, mods, right_alt)
            .filter(|action| !action.requires_terminal())
    }

    fn lookup(&self, key: u32, mods: Mods, right_alt: bool) -> Option<Action> {
        if right_alt {
            return None;
        }
        self.0.get(&Chord { key, mods }).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_uses_the_same_labels_as_manual_shortcut_entry() {
        for chord in BINDINGS.iter().filter_map(|binding| binding.default) {
            let label = Chord::recorded_text(chord.key, chord.mods, false).unwrap();
            assert_eq!(label.parse::<Chord>().unwrap(), chord);
        }
        for (vk, label) in KEY_NAMES {
            assert_eq!(
                Chord::recorded_text(*vk, CTRL_ALT, false).unwrap(),
                format!("Ctrl+Alt+{label}")
            );
        }
        assert_eq!(
            Chord::recorded_text(0x87, Mods::NONE, false).unwrap(),
            "F24"
        );
        let reserved = Chord::recorded_text(0x56, Mods::CTRL, false).unwrap();
        assert_eq!(reserved, "Ctrl+V");
        assert!(reserved.parse::<Chord>().is_err());
        assert!(Chord::recorded_text(0x41, CTRL_ALT, true).is_err());
        assert!(Chord::recorded_text(0x41, Mods::SUPER, false).is_err());
        assert!(Chord::recorded_text(0xe7, Mods::CTRL, false).is_err());
    }

    #[test]
    fn window_presentation_actions_have_optional_window_shortcuts() {
        let mut shortcuts = Shortcuts::default();
        for (action, chord, key) in [
            (AlwaysOnTop, "F13", 0x7c),
            (FocusMode, "F14", 0x7d),
            (DropDown, "F22", 0x85),
            (DropDownAutoHide, "F23", 0x86),
            (ToggleTabSidebar, "F15", 0x7e),
            (ExpandSidebarTabs, "F20", 0x83),
            (CollapseSidebarTabs, "F21", 0x84),
            (NarrowTabSidebar, "F16", 0x7f),
            (WidenTabSidebar, "F17", 0x80),
            (FitTabSidebar, "F19", 0x82),
            (ResetTabSidebarWidth, "F18", 0x81),
        ] {
            assert!(shortcuts.get(action.binding()).is_none());
            shortcuts.set(action, Some(chord.parse().unwrap())).unwrap();
            let keymap = shortcuts.keymap().unwrap();
            for terminal in [false, true] {
                assert_eq!(
                    keymap.resolve(key, Mods::NONE, terminal, false),
                    Some(action)
                );
            }
        }
    }
    #[test]
    fn defaults_roundtrip_and_must_not_steal_altgr_or_editor_input() {
        let defaults = Shortcuts::default();
        let keys = defaults.keymap().unwrap();
        for binding in BINDINGS {
            if let Some(chord) = defaults.get(binding) {
                assert_eq!(chord.to_string().parse::<Chord>().unwrap(), chord);
                assert_eq!(
                    keys.resolve(chord.key, chord.mods, true, false),
                    Some(binding.action)
                );
                assert_eq!(keys.resolve(chord.key, chord.mods, true, true), None);
                assert_eq!(
                    keys.resolve(chord.key, chord.mods | Mods::SUPER, true, false),
                    None
                );
                assert_eq!(
                    keys.resolve(chord.key, chord.mods, false, false).is_none(),
                    binding.action.requires_terminal()
                );
            }
        }
    }

    #[test]
    fn select_all_keeps_plain_ctrl_a_and_native_text_fields_available() {
        let mut shortcuts = Shortcuts::default();
        let map = shortcuts.keymap().unwrap();
        assert_eq!(map.resolve(0x41, CTRL_SHIFT, true, false), Some(SelectAll));
        assert_eq!(map.resolve(0x41, Mods::CTRL, true, false), None);
        assert_eq!(map.resolve(0x41, CTRL_SHIFT, false, false), None);

        shortcuts
            .set(SelectAll, Some("F10".parse().unwrap()))
            .unwrap();
        let map = shortcuts.keymap().unwrap();
        assert_eq!(map.resolve(0x41, CTRL_SHIFT, true, false), None);
        assert_eq!(map.resolve(0x79, Mods::NONE, true, false), Some(SelectAll));
        assert_eq!(map.resolve(0x79, Mods::NONE, false, false), None);
    }

    #[test]
    fn formatted_clipboard_keys_are_opt_in_and_terminal_only() {
        let mut keys = Shortcuts::default();
        for (action, chord) in [
            (CopyOneLine, "F6"),
            (CopySelectionMarkdown, "F7"),
            (CopyPaneText, "F9"),
            (CopyPaneTextMarkdown, "F10"),
            (PasteOneLine, "F8"),
        ] {
            assert_eq!(keys.get(action.binding()), None);
            keys.set(action, Some(chord.parse().unwrap())).unwrap();
        }
        let mut keys: Shortcuts =
            serde_json::from_str(&serde_json::to_string(&keys).unwrap()).unwrap();
        assert!(keys.set(PasteOneLine, Some("F6".parse().unwrap())).is_err());
        for (action, vk) in [
            (CopyOneLine, 0x75),
            (CopySelectionMarkdown, 0x76),
            (CopyPaneText, 0x78),
            (CopyPaneTextMarkdown, 0x79),
            (PasteOneLine, 0x77),
        ] {
            let map = keys.keymap().unwrap();
            assert_eq!(map.resolve(vk, Mods::NONE, true, false), Some(action));
            assert_eq!(map.resolve(vk, Mods::NONE, false, false), None);
            assert_eq!(map.resolve_in_find(vk, Mods::NONE, false), None);
            assert_eq!(map.resolve_in_profile(vk, Mods::NONE, false), None);
            keys.set(action, None).unwrap();
            assert_eq!(
                keys.keymap().unwrap().resolve(vk, Mods::NONE, true, false),
                None
            );
        }
        assert_eq!(serde_json::to_string(&keys).unwrap(), "{}");
    }

    #[test]
    fn visible_page_bindings_can_move_without_taking_single_pane_paging() {
        let mut shortcuts = Shortcuts::default();
        for (action, key, chord) in [
            (ScrollVisiblePanesUp, 0x21, "F16"),
            (ScrollVisiblePanesDown, 0x22, "F17"),
        ] {
            let map = shortcuts.keymap().unwrap();
            assert_eq!(map.resolve(key, ALT_SHIFT, true, false), Some(action));
            assert_eq!(map.resolve_in_find(key, ALT_SHIFT, false), None);
            assert_eq!(map.resolve(key, Mods::SHIFT, true, false), None);
            let chord: Chord = chord.parse().unwrap();
            shortcuts.set(action, Some(chord)).unwrap();
            let map = shortcuts.keymap().unwrap();
            assert_eq!(map.resolve(key, ALT_SHIFT, true, false), None);
            assert_eq!(
                map.resolve(chord.key, chord.mods, true, false),
                Some(action)
            );
        }
        assert!("Shift+PageUp".parse::<Chord>().is_err());
        assert!("Shift+PageDown".parse::<Chord>().is_err());
    }

    #[test]
    fn marks_and_failed_command_shortcuts_are_opt_in_and_scoped_to_their_view() {
        for action in [
            ToggleBookmark,
            ScrollUpLine,
            ScrollDownLine,
            PreviousBookmark,
            NextBookmark,
            ScrollbackBack,
            ScrollbackForward,
            PreviousCommandOutput,
            NextCommandOutput,
            InspectCommand,
            InsertCommandInView,
            CopyCommandInView,
            CopyCommandOutputInView,
            CopyCommandMarkdownInView,
            LookupCommandInView,
            SaveCommandOutputInView,
            ExplainCommandInView,
            CollectCommandInView,
            PreviousFailedCommand,
            NextFailedCommand,
            FindBookmark,
            FindWindowBookmarks,
        ] {
            let mut keys = Shortcuts::default();
            assert_eq!(keys.get(action.binding()), None);
            let chord: Chord = "F2".parse().unwrap();
            keys.set(action, Some(chord)).unwrap();
            let map = keys.keymap().unwrap();
            assert_eq!(
                map.resolve(chord.key, chord.mods, true, false),
                Some(action)
            );
            let outside_terminal = (action == FindWindowBookmarks).then_some(action);
            assert_eq!(
                map.resolve(chord.key, chord.mods, false, false),
                outside_terminal
            );
            assert_eq!(
                map.resolve_in_find(chord.key, chord.mods, false),
                outside_terminal
            );
        }
    }

    #[test]
    fn clear_scrollback_requires_an_explicit_pane_binding() {
        let mut keys = Shortcuts::default();
        assert_eq!(keys.get(ClearScrollback.binding()), None);
        let chord: Chord = "F8".parse().unwrap();
        keys.set(ClearScrollback, Some(chord)).unwrap();
        let map = keys.keymap().unwrap();
        assert_eq!(
            map.resolve(chord.key, chord.mods, true, false),
            Some(ClearScrollback)
        );
        assert_eq!(map.resolve(chord.key, chord.mods, false, false), None);
    }

    #[test]
    fn moving_a_tab_is_remappable_in_terminal_and_utility_tabs() {
        let mut shortcuts = Shortcuts::default();
        let bindings = [(MoveTabLeft, "F7"), (MoveTabRight, "F8")];
        for (action, name) in bindings {
            assert_eq!(shortcuts.get(action.binding()), None);
            shortcuts.set(action, Some(name.parse().unwrap())).unwrap();
        }
        let json = serde_json::to_string(&shortcuts).unwrap();
        assert_eq!(json, r#"{"move_tab_left":"F7","move_tab_right":"F8"}"#);
        let restored: Shortcuts = serde_json::from_str(&json).unwrap();
        let map = restored.keymap().unwrap();
        for (action, name) in bindings {
            let chord: Chord = name.parse().unwrap();
            for terminal in [true, false] {
                assert_eq!(
                    map.resolve(chord.key, chord.mods, terminal, false),
                    Some(action)
                );
            }
        }
    }

    #[test]
    fn find_highlight_keys_are_opt_in_and_terminal_only() {
        let json = r#"{"toggle_selection_highlight":"F14","clear_pane_highlights":"F15"}"#;
        let keys: Shortcuts = serde_json::from_str(json).unwrap();
        let restored: Shortcuts =
            serde_json::from_str(&serde_json::to_string(&keys).unwrap()).unwrap();
        let map = restored.keymap().unwrap();
        for (action, vk) in [
            (ToggleSelectionHighlight, 0x7d),
            (ClearPaneHighlights, 0x7e),
        ] {
            assert_eq!(Shortcuts::default().get(action.binding()), None);
            assert_eq!(map.resolve(vk, Mods::NONE, true, false), Some(action));
            assert_eq!(map.resolve(vk, Mods::NONE, false, false), None);
            assert_eq!(map.resolve_in_find(vk, Mods::NONE, false), None);
            assert_eq!(map.resolve_in_profile(vk, Mods::NONE, false), None);
        }
    }

    #[test]
    fn find_all_panes_can_be_bound_from_a_terminal_or_a_utility_tab() {
        let mut shortcuts = Shortcuts::default();
        assert_eq!(shortcuts.get(FindAllPanes.binding()), None);
        let chord: Chord = "F8".parse().unwrap();
        shortcuts.set(FindAllPanes, Some(chord)).unwrap();
        let json = serde_json::to_string(&shortcuts).unwrap();
        assert_eq!(json, r#"{"find_all_panes":"F8"}"#);
        let restored: Shortcuts = serde_json::from_str(&json).unwrap();
        let map = restored.keymap().unwrap();
        for in_terminal in [false, true] {
            assert_eq!(
                map.resolve(chord.key, chord.mods, in_terminal, false),
                Some(FindAllPanes)
            );
        }
    }

    #[test]
    fn profile_shortcuts_are_opt_in_and_only_splits_require_a_terminal() {
        let json = r#"{"find_profile":"F13","find_profile_split_below":"F16","find_profile_split_right":"F15","new_profile":"F18","open_profile_in_new_window":"F14","quick_connect":"F17"}"#;
        let shortcuts: Shortcuts = serde_json::from_str(json).unwrap();
        let map = shortcuts.keymap().unwrap();
        for (action, key, global) in [
            (FindProfile, 0x7c, true),
            (OpenProfileInNewWindow, 0x7d, true),
            (FindProfileSplitRight, 0x7e, false),
            (FindProfileSplitBelow, 0x7f, false),
            (QuickConnect, 0x80, true),
            (NewProfile, 0x81, true),
        ] {
            assert_eq!(Shortcuts::default().get(action.binding()), None);
            assert_eq!(map.resolve(key, Mods::NONE, true, false), Some(action));
            assert_eq!(
                map.resolve(key, Mods::NONE, false, false),
                global.then_some(action)
            );
        }
        assert_eq!(serde_json::to_string(&shortcuts).unwrap(), json);
    }

    #[test]
    fn testing_a_connection_only_claims_its_key_in_an_ssh_profile_form() {
        let mut shortcuts = Shortcuts::default();
        assert_eq!(shortcuts.get(TestConnection.binding()), None);
        shortcuts
            .set(TestConnection, Some("F13".parse().unwrap()))
            .unwrap();
        let saved = serde_json::to_string(&shortcuts).unwrap();
        assert_eq!(saved, r#"{"test_connection":"F13"}"#);
        let keys = serde_json::from_str::<Shortcuts>(&saved)
            .unwrap()
            .keymap()
            .unwrap();
        assert_eq!(
            keys.resolve_in_profile(0x7c, Mods::NONE, false),
            Some(TestConnection)
        );
        assert_eq!(keys.resolve_in_profile(0x7c, Mods::NONE, true), None);
        assert_eq!(
            keys.resolve_in_profile(0x09, Mods::CTRL, false),
            Some(NextTab)
        );
        assert_eq!(keys.resolve_in_profile(0x41, CTRL_SHIFT, false), None);
        assert_eq!(keys.resolve_in_find(0x7c, Mods::NONE, false), None);
        for terminal in [false, true] {
            assert_eq!(keys.resolve(0x7c, Mods::NONE, terminal, false), None);
        }
    }

    #[test]
    fn navigation_shortcuts_can_return_from_a_utility_tab() {
        let chord: Chord = "F8".parse().unwrap();
        for (action, expected) in [
            (FocusPreviousPane, r#"{"focus_previous_pane":"F8"}"#),
            (FocusNextUnread, r#"{"focus_next_unread":"F8"}"#),
            (FocusPreviousUnread, r#"{"focus_previous_unread":"F8"}"#),
            (FocusNextWaiting, r#"{"focus_next_waiting":"F8"}"#),
            (FocusPreviousWaiting, r#"{"focus_previous_waiting":"F8"}"#),
            (MarkSourceRead, r#"{"mark_source_read":"F8"}"#),
            (ReopenClosedTab, r#"{"reopen_closed_tab":"F8"}"#),
            (FindClosedTab, r#"{"find_closed_tab":"F8"}"#),
            (FindUnsavedDrafts, r#"{"find_unsaved_drafts":"F8"}"#),
            (FindAlert, r#"{"find_alert":"F8"}"#),
            (FindPaneActivity, r#"{"find_pane_activity":"F8"}"#),
            (FindTabActivity, r#"{"find_tab_activity":"F8"}"#),
            (FindWaitingPanes, r#"{"find_waiting_panes":"F8"}"#),
            (FindUnreadPanes, r#"{"find_unread_panes":"F8"}"#),
            (ManageLineAlerts, r#"{"manage_line_alerts":"F8"}"#),
            (FindRecentPanes, r#"{"find_recent_panes":"F8"}"#),
            (FindSshConnections, r#"{"find_ssh_connections":"F8"}"#),
            (FindOfflineSsh, r#"{"find_offline_ssh":"F8"}"#),
            (FindSshPrompts, r#"{"find_ssh_prompts":"F8"}"#),
            (FindRecentAddress, r#"{"find_recent_ssh_address":"F8"}"#),
            (
                FindMatchingProfiles,
                r#"{"find_matching_ssh_profiles":"F8"}"#,
            ),
            (FindClosedPane, r#"{"find_closed_pane":"F8"}"#),
            (ReopenClosedPane, r#"{"reopen_closed_pane":"F8"}"#),
        ] {
            let mut shortcuts = Shortcuts::default();
            assert_eq!(shortcuts.get(action.binding()), None);
            shortcuts.set(action, Some(chord)).unwrap();
            let json = serde_json::to_string(&shortcuts).unwrap();
            assert_eq!(json, expected);
            let map = serde_json::from_str::<Shortcuts>(&json)
                .unwrap()
                .keymap()
                .unwrap();
            for terminal in [true, false] {
                assert_eq!(
                    map.resolve(chord.key, chord.mods, terminal, false),
                    Some(action)
                );
                assert_eq!(map.resolve(chord.key, chord.mods, terminal, true), None);
            }
        }
    }

    #[test]
    fn duplicate_tab_layout_can_be_bound_without_claiming_keys_in_forms() {
        let mut shortcuts = Shortcuts::default();
        assert_eq!(shortcuts.get(DuplicateTabLayout.binding()), None);
        let chord: Chord = "F8".parse().unwrap();
        shortcuts.set(DuplicateTabLayout, Some(chord)).unwrap();
        let saved = serde_json::to_string(&shortcuts).unwrap();
        let restored: Shortcuts = serde_json::from_str(&saved).unwrap();
        let map = restored.keymap().unwrap();
        assert_eq!(
            map.resolve(chord.key, chord.mods, true, false),
            Some(DuplicateTabLayout)
        );
        assert_eq!(map.resolve(chord.key, chord.mods, false, false), None);
        assert_eq!(map.resolve(chord.key, chord.mods, true, true), None);
    }

    #[test]
    fn pane_and_ssh_launch_actions_are_individually_remappable_and_require_a_terminal() {
        let actions = [
            DuplicateTabLayoutInCurrentFolders,
            FocusNextSplit,
            FocusPreviousSplit,
            FocusLastUsedSplit,
            PaneHistoryBack,
            PaneHistoryForward,
            ChooseSplit,
            SwapWithSplit,
            SwapWithLargestSplit,
            SwapPaneLeft,
            SwapPaneRight,
            SwapPaneUp,
            SwapPaneDown,
            SplitAuto,
            RotateSplit,
            BalancePanes,
            ArrangePanesGrid,
            ArrangePanesColumns,
            ArrangePanesRows,
            ApplyWorkspaceLayout,
            UndoPaneLayout,
            RedoPaneLayout,
            ShowPaneAlerts,
            SplitRightInCurrentDirectory,
            SplitBelowInCurrentDirectory,
            NewTabInCurrentDirectory,
            NewTabOnSshConnection,
            SplitRightOnSshConnection,
            SplitBelowOnSshConnection,
            SshHealth,
            SftpFiles,
        ];
        let mut shortcuts = Shortcuts::default();
        let chord: Chord = "F8".parse().unwrap();
        for action in actions {
            assert_eq!(shortcuts.get(action.binding()), None);
            shortcuts.set(action, Some(chord)).unwrap();
            let saved = serde_json::to_string(&shortcuts).unwrap();
            assert!(saved.contains(action.binding().id));
            let restored: Shortcuts = serde_json::from_str(&saved).unwrap();
            let map = restored.keymap().unwrap();
            assert_eq!(
                map.resolve(chord.key, chord.mods, true, false),
                Some(action)
            );
            assert_eq!(map.resolve(chord.key, chord.mods, false, false), None);
            assert_eq!(map.resolve(chord.key, chord.mods, true, true), None);
            shortcuts.restore(action).unwrap();
        }
    }

    #[test]
    fn rename_shortcuts_are_opt_in_and_respect_the_keyboard_target() {
        let mut shortcuts = Shortcuts::default();
        for (action, key) in [
            (RenameTab, "F13"),
            (RenamePane, "F14"),
            (RenameWindow, "F15"),
        ] {
            assert!(shortcuts.get(action.binding()).is_none());
            let chord: Chord = key.parse().unwrap();
            shortcuts.set(action, Some(chord)).unwrap();
            let saved = serde_json::to_string(&shortcuts).unwrap();
            let map = serde_json::from_str::<Shortcuts>(&saved)
                .unwrap()
                .keymap()
                .unwrap();
            assert_eq!(
                map.resolve(chord.key, chord.mods, true, false),
                Some(action)
            );
            let global = (action == RenameWindow).then_some(action);
            assert_eq!(map.resolve(chord.key, chord.mods, false, false), global);
            assert_eq!(map.resolve_in_find(chord.key, chord.mods, false), global);
            assert_eq!(map.resolve(chord.key, chord.mods, true, true), None);
        }
    }

    #[test]
    fn edit_clear_restore_and_conflicts_survive_serialization() {
        let mut shortcuts = Shortcuts::default();
        let f8 = "f8".parse().unwrap();
        shortcuts.set(FocusRight, Some(f8)).unwrap();
        assert!(shortcuts.set(FocusLeft, Some(f8)).is_err());
        shortcuts
            .set(FocusLeft, Some("ctrl + ALT + right".parse().unwrap()))
            .unwrap();
        assert!(shortcuts.restore(FocusRight).is_err());
        shortcuts.set(FocusLeft, None).unwrap();
        let json = serde_json::to_string(&shortcuts).unwrap();
        assert_eq!(json, r#"{"focus_left":null,"focus_right":"F8"}"#);
        let mut saved: Shortcuts = serde_json::from_str(&json).unwrap();
        saved.restore(FocusRight).unwrap();
        assert_eq!(
            saved.keymap().unwrap().resolve(0x25, CTRL_ALT, true, false),
            None
        );
        assert_eq!(
            saved.keymap().unwrap().resolve(0x27, CTRL_ALT, true, false),
            Some(FocusRight)
        );
    }
    #[test]
    fn pane_move_shortcuts_bind_only_in_a_terminal() {
        let chord: Chord = "Ctrl+Shift+M".parse().unwrap();
        for (action, expected) in [
            (
                MovePaneToExistingTab,
                r#"{"move_pane_to_existing_tab":"Ctrl+Shift+M"}"#,
            ),
            (
                MovePaneToNewWindow,
                r#"{"move_pane_to_new_window":"Ctrl+Shift+M"}"#,
            ),
        ] {
            let mut shortcuts = Shortcuts::default();
            assert_eq!(shortcuts.get(action.binding()), None);
            shortcuts.set(action, Some(chord)).unwrap();
            let json = serde_json::to_string(&shortcuts).unwrap();
            assert_eq!(json, expected);
            let keymap = serde_json::from_str::<Shortcuts>(&json)
                .unwrap()
                .keymap()
                .unwrap();
            assert_eq!(
                keymap.resolve(chord.key, chord.mods, true, false),
                Some(action)
            );
            assert_eq!(keymap.resolve(chord.key, chord.mods, false, false), None);
        }
    }

    #[test]
    fn an_existing_override_wins_over_a_new_default() {
        let existing: Shortcuts =
            serde_json::from_str(r#"{"focus_right":"Ctrl+Shift+P"}"#).unwrap();
        assert_eq!(existing.get(PanePicker.binding()), None);
        assert_eq!(
            existing
                .keymap()
                .unwrap()
                .resolve(0x50, CTRL_SHIFT, true, false),
            Some(FocusRight)
        );
    }
    #[test]
    fn reassign_keeps_shadowed_defaults_and_checks_the_owner_before_writing() {
        let mut keys: Shortcuts =
            serde_json::from_str(r#"{"focus_right":"Ctrl+Shift+P"}"#).unwrap();
        let key = "Ctrl+Shift+P".parse().unwrap();
        assert!(keys.reassign(key, PanePicker, PasteOneLine).is_err());
        assert_eq!(keys.owner(key), Some(FocusRight));
        keys.reassign(key, FocusRight, PasteOneLine).unwrap();
        assert_eq!(keys.get(FocusRight.binding()), None);
        assert_eq!(keys.get(PanePicker.binding()), None);
        assert_eq!(keys.owner(key), Some(PasteOneLine));
        assert!(keys.reassign(key, FocusRight, CopyOneLine).is_err());
        assert_eq!(keys.owner(key), Some(PasteOneLine));
        keys.reassign(key, PasteOneLine, PanePicker).unwrap();
        assert_eq!(keys.owner(key), Some(PanePicker));
        assert_eq!(keys.get(PasteOneLine.binding()), None);
        keys.keymap().unwrap();
    }

    #[test]
    fn editing_the_hint_binding_releases_its_old_chord() {
        let mut shortcuts = Shortcuts::default();
        let f8 = "F8".parse::<Chord>().unwrap();
        shortcuts.set(KeyboardHints, Some(f8)).unwrap();
        let map = shortcuts.keymap().unwrap();
        assert_eq!(map.resolve(0x48, CTRL_SHIFT, true, false), None);
        assert_eq!(
            map.resolve(f8.key, f8.mods, true, false),
            Some(KeyboardHints)
        );
        assert_eq!(map.resolve(f8.key, f8.mods, false, false), None);
        shortcuts.set(KeyboardHints, None).unwrap();
        assert_eq!(
            shortcuts
                .keymap()
                .unwrap()
                .resolve(f8.key, f8.mods, true, false),
            None
        );
    }
    #[test]
    fn scrollback_find_bindings_can_release_function_keys_and_stay_local_to_the_find_box() {
        let mut saved = Shortcuts::default();
        for (action, expected, remap) in [
            (Find, "Ctrl+Shift+F", "F6"),
            (FindNext, "F3", "F2"),
            (FindPrevious, "Shift+F3", "F1"),
        ] {
            let default = expected.parse::<Chord>().unwrap();
            let replacement = remap.parse::<Chord>().unwrap();
            assert_eq!(saved.get(action.binding()), Some(default));
            saved.set(action, Some(replacement)).unwrap();
            let keys = saved.keymap().unwrap();
            assert_eq!(keys.resolve(default.key, default.mods, true, false), None);
            assert_eq!(
                keys.resolve_in_find(replacement.key, replacement.mods, false),
                Some(action)
            );
            assert_eq!(
                keys.resolve(replacement.key, replacement.mods, false, false),
                None
            );
            assert_eq!(
                keys.resolve_in_find(replacement.key, replacement.mods, true),
                None
            );
        }
        let keys = saved.keymap().unwrap();
        assert_eq!(
            keys.resolve_in_find(0x4b, CTRL_SHIFT, false),
            Some(CommandPalette)
        );
        assert_eq!(keys.resolve_in_find(0x41, CTRL_SHIFT, false), None);
        saved.set(FindNext, None).unwrap();
        let json = serde_json::to_string(&saved).unwrap();
        let mut reopened: Shortcuts = serde_json::from_str(&json).unwrap();
        assert_eq!(reopened.get(FindNext.binding()), None);
        reopened.restore(FindNext).unwrap();
        assert_eq!(
            reopened.get(FindNext.binding()),
            Some("F3".parse().unwrap())
        );
    }

    #[test]
    fn invalid_chords_and_duplicate_saved_bindings_are_reported() {
        for invalid in [
            "t",
            "Shift+A",
            "Ctrl+Ctrl+Right",
            "Ctrl+",
            "Ctrl+V",
            "F11",
            "Alt+F4",
            "Win+K",
            "Alt+Tab",
            "F30",
        ] {
            assert!(invalid.parse::<Chord>().is_err(), "{invalid}");
        }
        let shortcuts: Shortcuts =
            serde_json::from_str(r#"{"focus_right":"F8","focus_left":"F8"}"#).unwrap();
        assert!(shortcuts.keymap().is_err());
    }
}
