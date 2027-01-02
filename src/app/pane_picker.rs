use super::*;
use command_palette::{CommandResults, Search};
use file_drawer::find::saved::PickerEntries as SftpSearchEntries;
use file_drawer::folder_picker::{Folders as SftpFolders, Scope as SftpFolderScope};
use tab_windows::{PaneDestination, SearchScope, SearchTarget};
use w11term::events::{AutomaticAlerts, OutputTrigger, PaneWatches};
use w11term::terminal::{FrameStore, Snapshot, visible_cell_text};
mod bookmarks;
pub use bookmarks::{BookmarkCopy, BookmarkLabel, BookmarkReport, Reveal};
mod compare;
mod compose;
pub use compare::Pair;
pub use compose::Action as DraftAction;
pub(super) use compose::Draft as CommandDraft;
mod find_counts;
pub use find_counts::{Action as CountAction, CountSnapshot};
mod saved_find;
pub use saved_find::Action as SavedFindAction;
mod line_alerts;
mod recovery;
pub use line_alerts::StopLineAlerts;
pub use recovery::Recovery;
mod reconnect;
pub use reconnect::BatchChange;
mod here;
mod reconnect_report;
pub(super) use here::{Here, PaneFilter};
mod open_panes;
mod open_tabs;
mod profile_destination;
mod profile_test;
mod recent_addresses;
mod running_commands;
pub use running_commands::directory::{Action as RunningDirectoryAction, Visit as RunningVisit};
pub use running_commands::watch_group::WatchBatch;
mod running_interrupt;
mod saved_values;
pub(in crate::app) use running_interrupt::Action as RunningInterruptAction;
pub(in crate::app) use running_interrupt::Pending as PendingRunningInterrupt;
mod saved_layouts;
mod text_search;
mod window_history;
mod workspace_search;
pub use saved_layouts::{LoadedLayouts, PaneLayoutChoice};
pub use text_search::Action as TextAction;
pub use text_search::RemoteReveal;
pub use window_history::Action as WindowHistoryAction;
pub(super) use window_history::{DirectoryVisit, WindowHistoryReturn};
pub(super) use workspace_search::Action as WorkspaceSearchAction;
pub(super) const FIND_TEXT_LABEL: &str = "Find in all panes…";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CommandAction {
    Run,
    FillSavedCommand,
    ReviewSavedCommand,
    ComposeSavedCommand,
    CopySftpPath,
    CopyAlert,
    ToggleAlertRead,
    ViewAlertCommand,
    FolderShell(directory_split::Destination),
    FollowLog,
    ResumeFile,
    EditProfile,
    MatchingProfiles,
    Browse,
    FocusPaneMatch(u64),
    FocusTabMatch(TabId),
    CopyProfileAddress,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ClosedItem {
    Tab(TabId),
    Pane(TabId),
}

struct Preview {
    pane: u64,
    source: PreviewSource,
    frame: Rc<RefCell<Arc<Snapshot>>>,
    summary: String,
    invalidator: Invalidator,
    canvas: Option<View>,
    watch: Option<ComponentTask>,
}

impl Preview {
    fn new(pane: u64, source: PreviewSource, appearance: &Appearance) -> Self {
        let snapshot = source.frames.load();
        let summary = preview_summary(&snapshot);
        let frame = Rc::new(RefCell::new(snapshot));
        let invalidator = Invalidator::default();
        let canvas = Renderer::with_size(
            &appearance.font_family,
            appearance.ligatures,
            appearance.terminal_font_size_for(source.font_size),
        )
        .map(|renderer| {
            let renderer = RefCell::new(renderer);
            let frame = Rc::clone(&frame);
            Canvas::invalidated(&invalidator, move |ctx| {
                renderer.borrow_mut().draw_preview(
                    ctx,
                    ctx.width,
                    ctx.height,
                    ctx.device_changed(),
                    &frame.borrow(),
                )
            })
            .on_error(|error| log::warn!("Drawing pane preview: {error:?}"))
            .into()
        })
        .inspect_err(|error| log::warn!("Creating pane preview: {error}"))
        .ok();
        Self {
            pane,
            source,
            frame,
            summary,
            invalidator,
            canvas,
            watch: None,
        }
    }

    fn watch(&mut self, ctx: &ComponentContext<TerminalApp>) -> bool {
        if self
            .watch
            .as_ref()
            .is_none_or(|task| task.status() == ComponentTaskStatus::Rejected)
        {
            let pane = self.pane;
            let generation = self.frame.borrow().generation;
            let frames = self.source.frames.clone();
            self.watch = Some(ctx.spawn_background_with_rejection(
                move |cancel| {
                    frames.wait_for_change(generation, || cancel.is_cancelled());
                    Message::PickerFrame(pane, generation)
                },
                Message::WatchRejected,
            ));
        }
        self.watch
            .as_ref()
            .is_some_and(|task| task.status() != ComponentTaskStatus::Rejected)
    }

    fn refresh(&mut self, pane: u64, generation: u64, ctx: &ComponentContext<TerminalApp>) {
        if self.pane != pane || self.frame.borrow().generation != generation {
            return;
        }
        let latest = self.source.frames.load();
        if latest.generation != generation {
            self.summary = preview_summary(&latest);
            self.frame.replace(latest);
            self.invalidator.invalidate();
        }
        self.watch.take();
        self.watch(ctx);
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(watch) = self.watch.take() {
            watch.cancel();
        }
    }
}

// Sample nearby rows for the screen reader. The canvas shows the whole grid.
fn preview_summary(frame: &Snapshot) -> String {
    const MAX_COLUMNS: usize = 1024;
    const MAX_CHARS: usize = 120;
    let Some(last_row) = frame.rows.len().checked_sub(1) else {
        return String::new();
    };
    let cursor_row = usize::try_from(frame.cursor.y)
        .ok()
        .and_then(|y| y.checked_add(frame.scroll_offset))
        .filter(|&y| y <= last_row);
    let anchor = cursor_row.unwrap_or(last_row);
    let nearby = (anchor.saturating_sub(6)..=anchor)
        .rev()
        .chain(anchor + 1..=(anchor + 2).min(last_row));
    let mut lines = Vec::new();
    for row in nearby {
        // Line's cell iterator advances from the beginning. Bound that work as
        // well as the string, including an unusually long combining sequence.
        let start = if Some(row) == cursor_row {
            frame
                .cursor
                .x
                .min(MAX_COLUMNS)
                .saturating_sub(MAX_CHARS / 2)
        } else {
            0
        };
        let mut sample = String::new();
        let mut remaining = MAX_CHARS;
        for cell in frame.rows[row]
            .visible_cells()
            .take_while(|c| c.cell_index() < frame.cols.min(MAX_COLUMNS))
            .skip_while(|c| c.cell_index() < start)
        {
            for ch in visible_cell_text(&cell).chars().take(remaining) {
                sample.push(ch);
                remaining -= 1;
            }
            if remaining == 0 {
                break;
            }
        }
        let text = sample.trim();
        if !text.is_empty() {
            lines.push((row, text.to_owned()));
            if lines.len() == 2 {
                break;
            }
        }
    }
    lines.sort_by_key(|(row, _)| *row);
    lines
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join(" / ")
}

#[derive(Clone, PartialEq, Eq)]
struct Choice {
    read_only: bool,
    line_watch: Option<w11term::events::MatchWatch>,
    unread: usize,
    watches: PaneWatches,
    notification_detail: Option<String>,
    activity: Option<taskbar::Activity>,
    connection: Option<ssh_status::Status>,
    recovery: Option<recovery::Action>,
    pane: u64,
    group: TabId,
    pane_name: Option<String>,
    tab_title: Option<String>,
    title: String,
    label: String,
    profile: Option<String>,
    ssh: bool,
    destination: String,
    copyable_ssh: bool,
    directory: Option<String>,
    tab_number: usize,
    pane_number: usize,
    window: Option<u64>,
    window_name: Option<w11term::tabs::TabTitle>,
}

impl Choice {
    fn watch_labels(&self) -> impl Iterator<Item = &str> {
        [
            self.watches.matching_line.then_some("Matching line"),
            self.watches.command.then_some("Command finish"),
            self.watches.output.map(|output| match output {
                OutputTrigger::NextOutput => "Next output",
                OutputTrigger::ProgramInput => "Program input",
                OutputTrigger::ProgramFinish => "Program finish",
                OutputTrigger::QuietSeconds(10) => "Quiet 10s",
                OutputTrigger::QuietSeconds(60) => "Quiet 1m",
                OutputTrigger::QuietSeconds(300) => "Quiet 5m",
                OutputTrigger::QuietSeconds(_) => "Quiet",
            }),
        ]
        .into_iter()
        .flatten()
    }

    fn name_fields(&self) -> [&str; 6] {
        [
            &self.title,
            &self.label,
            self.pane_name.as_deref().unwrap_or_default(),
            self.profile.as_deref().unwrap_or_default(),
            self.tab_title.as_deref().unwrap_or_default(),
            self.window_name
                .as_ref()
                .map_or("", w11term::tabs::TabTitle::as_str),
        ]
    }

    fn rank(&self, query: &str) -> Option<u8> {
        if query.is_empty() {
            return Some(0);
        }
        self.name_fields()
            .into_iter()
            .chain(std::iter::once(self.destination.as_str()))
            .chain(self.directory.as_deref())
            .filter_map(|field| {
                let field = field.to_lowercase();
                if field == query {
                    Some(0)
                } else if field.starts_with(query) {
                    Some(1)
                } else {
                    field.contains(query).then_some(2)
                }
            })
            .min()
    }

    fn interruption(&self) -> Option<ssh_status::Interruption> {
        self.connection?.interruption
    }

    fn caption(&self) -> String {
        // The engine uses this title until a process sets a title of its own.
        let title = if self.title.is_empty() || self.title == "wezterm" {
            &self.label
        } else {
            &self.title
        };
        let mut fields = vec![self.pane_name.as_deref().unwrap_or(title.as_str())];
        let unread;
        if self.unread > 0 {
            unread = unread_alerts(self.unread);
            fields.push(&unread);
        }
        if self.read_only {
            fields.push("Read-only");
        }
        fields.extend(self.watch_labels());
        fields.extend(self.notification_detail.as_deref());
        if let Some(phase) = self.connection {
            fields.push(phase.label());
        }
        if let Some(activity) = &self.activity {
            fields.push(&activity.label);
        }
        for text in self
            .directory
            .iter()
            .chain(std::iter::once(title))
            .chain(self.tab_title.iter())
            .chain(self.profile.iter())
            .chain(std::iter::once(&self.destination))
        {
            if !text.is_empty() && !fields.contains(&text.as_str()) {
                fields.push(text);
            }
        }
        let pane = format!("Tab {} / pane {}", self.tab_number, self.pane_number);
        let title = fields.join("  ·  ");
        let window = self
            .window
            .map(|id| tab_windows::window_label(id, self.window_name.as_ref()));
        match window.as_deref().or(self
            .window_name
            .as_ref()
            .map(w11term::tabs::TabTitle::as_str))
        {
            Some(window) => format!("{title}  ·  {window}  ·  {pane}"),
            None => format!("{title}  ·  {pane}"),
        }
    }
}

#[derive(Clone)]
pub(super) struct PreviewSource {
    frames: FrameStore,
    font_size: Option<f32>,
    blocked: bool,
    prompts: w11term::prompts::Prompts,
}

impl PreviewSource {
    fn from_live(live: &LiveTab) -> Self {
        Self {
            frames: live.session.frames.clone(),
            font_size: live.font_size_override(),
            blocked: live.device_busy || live.browsing_sessions(),
            prompts: live.session.prompts.clone(),
        }
    }
}

pub(super) struct SearchPane {
    choice: Choice,
    shell: command_reference::ManualShell,
    direct_ssh: bool,
    // Like the frame store, this is shared for the lifetime of the pane.
    // Only explicit status searches need to read it.
    events: w11term::events::Events,
    source: PreviewSource,
    directory_source: Option<directory_split::DirectorySource>,
}

impl PartialEq for SearchPane {
    fn eq(&self, other: &Self) -> bool {
        // A pane ID identifies one frame store for the lifetime of that pane.
        self.choice == other.choice
            && self.shell == other.shell
            && self.direct_ssh == other.direct_ssh
            && self.source.font_size == other.source.font_size
            && self.source.blocked == other.source.blocked
            && self.directory_source == other.directory_source
    }
}

impl SearchPane {
    pub(super) fn tab_connection(&self) -> (TabId, [&str; 3], bool) {
        (
            self.choice.group,
            [
                self.choice.pane_name.as_deref().unwrap_or_default(),
                self.choice.profile.as_deref().unwrap_or_default(),
                &self.choice.destination,
            ],
            self.choice.copyable_ssh,
        )
    }

    pub(super) fn reported_folder(&self) -> Option<String> {
        self.directory(&self.source.frames.load())
    }

    pub(super) fn pane(&self) -> u64 {
        self.choice.pane
    }

    pub(super) fn preview(&self) -> PreviewSource {
        self.source.clone()
    }

    fn directory(&self, frame: &Snapshot) -> Option<String> {
        let path = self
            .directory_source
            .as_ref()?
            .decode(frame.reported_directory.as_deref()?)?;
        Some(w11term::diagnostic_text::approval_text(&path.display()))
    }

    fn row(
        &self,
        window: Option<u64>,
        window_name: Option<&w11term::tabs::TabTitle>,
        query: &PaneQuery,
    ) -> Choice {
        let mut row = self.choice.clone();
        let frame = self.source.frames.load();
        if query.line_actions
            && !self.source.blocked
            && frame.prompt.is_none()
            && self.source.prompts.current().is_none()
        {
            row.line_watch = self.events.match_watch();
        }
        match query.status {
            Some(StatusFilter::Ssh(filter)) => {
                if row.ssh {
                    let (session, gap) = self.events.connection_with_interruption();
                    if self.direct_ssh && !self.source.blocked && frame.prompt.is_none() {
                        row.recovery = recovery::Action::available(&session);
                    }
                    row.connection = session.phase.map(|phase| {
                        let mut status = ssh_status::Status::new(phase, frame.prompt.as_ref());
                        if filter.shows_interruptions() {
                            status.interruption = gap.map(Into::into);
                        }
                        status
                    });
                }
            }
            Some(StatusFilter::Activity(_)) => {
                let (progress, program) = self.events.terminal_activity();
                row.activity = taskbar::pane_activity(progress, program.as_deref());
            }
            None => {}
        }
        row.window = window;
        row.window_name = window_name.cloned();
        row.title = frame.title.clone();
        if query.terms.as_ref().is_some_and(|terms| !terms.is_empty()) {
            row.directory = self.directory(&frame);
        }
        row
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum PlacementTarget {
    Local(TabId),
    Sibling(PaneDestination),
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Commands(command_palette::Search),
    Compose(clipboard_paste::Origin),
    Focus,
    HostRoster(TabId),
    Text,
    Counts,
    SavedFind,
    Destination {
        source: TabId,
    },
    Placement {
        source: TabId,
        target: PlacementTarget,
    },
}

impl Mode {
    fn supports_action(self, action: CommandAction) -> bool {
        match action {
            CommandAction::Run => true,
            CommandAction::FillSavedCommand
            | CommandAction::ReviewSavedCommand
            | CommandAction::ComposeSavedCommand => matches!(
                self,
                Self::Commands(Search::Window | Search::SavedCommands(_))
            ),
            CommandAction::CopyAlert
            | CommandAction::ToggleAlertRead
            | CommandAction::ViewAlertCommand => self == Self::Commands(Search::Alerts),
            CommandAction::CopySftpPath => matches!(self, Self::Commands(Search::SftpFolders(..))),
            CommandAction::FolderShell(_) => matches!(
                self,
                Self::Commands(Search::SftpFolders(
                    _,
                    SftpFolderScope::Bookmarks | SftpFolderScope::Visited
                ))
            ),
            CommandAction::FollowLog => matches!(
                self,
                Self::Commands(Search::SftpFolders(_, SftpFolderScope::RecentLogs))
            ),
            CommandAction::ResumeFile => matches!(
                self,
                Self::Commands(Search::SftpFolders(_, SftpFolderScope::RecentFiles))
            ),
            CommandAction::MatchingProfiles => self == Self::Commands(Search::RecentAddresses),
            CommandAction::Browse => matches!(
                self,
                Self::Commands(
                    Search::Windows
                        | Search::Tabs
                        | Search::Profiles(_)
                        | Search::RecentAddresses
                        | Search::SftpFolders(
                            _,
                            SftpFolderScope::RecentFiles | SftpFolderScope::RecentLogs
                        )
                )
            ),
            CommandAction::FocusPaneMatch(_) => self == Self::Commands(Search::Tabs),
            CommandAction::FocusTabMatch(_) => self == Self::Commands(Search::Windows),
            CommandAction::EditProfile | CommandAction::CopyProfileAddress => {
                matches!(
                    self,
                    Self::Commands(Search::Profiles(_) | Search::RecentAddresses)
                )
            }
        }
    }

    fn has_commands(self) -> bool {
        matches!(self, Self::Commands(_))
    }

    fn supports_search_syntax(self) -> bool {
        matches!(
            self,
            Self::Focus | Self::Destination { .. } | Self::HostRoster(_)
        ) || matches!(self, Self::Commands(search) if search.supports_search_syntax())
    }

    fn window_search(self) -> Option<SearchScope> {
        match self {
            Self::Commands(command_palette::Search::Tabs | command_palette::Search::Windows) => {
                Some(SearchScope::Tabs)
            }
            Self::Focus | Self::Destination { .. } => Some(SearchScope::Panes),
            Self::Commands(
                Search::Profiles(_) | Search::RecentAddresses | Search::CommandHistory,
            ) => Some(SearchScope::Panes),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum StatusFilter {
    Activity(command_palette::query::ActivityFilter),
    Ssh(ssh_status::Filter),
}

impl StatusFilter {
    fn parse(mode: Mode, text: &str) -> Option<(Self, &str)> {
        if !matches!(mode, Mode::Focus | Mode::Destination { .. }) {
            return None;
        }
        let text = text.trim_start();
        let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        command_palette::query::ActivityFilter::parse(word)
            .map(Self::Activity)
            .or_else(|| ssh_status::Filter::parse(word).map(Self::Ssh))
            .map(|filter| (filter, rest.trim_start()))
    }

    fn matches(self, choice: &Choice) -> bool {
        match self {
            Self::Activity(filter) => filter.matches(choice.activity.as_ref().map(|a| a.kind)),
            Self::Ssh(filter) => {
                choice.ssh && choice.connection.is_some_and(|phase| filter.matches(phase))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NotificationFilter {
    Any,
    Match,
    Failed,
    Long,
    Disconnect,
}

impl NotificationFilter {
    fn parse(word: &str) -> Option<Self> {
        [
            ("notify:any", Self::Any),
            ("notify:match", Self::Match),
            ("notify:failed", Self::Failed),
            ("notify:long", Self::Long),
            ("notify:disconnect", Self::Disconnect),
        ]
        .into_iter()
        .find(|(key, _)| word.eq_ignore_ascii_case(key))
        .map(|(_, rule)| rule)
    }

    fn matches(self, rules: AutomaticAlerts) -> bool {
        match self {
            Self::Any => rules != AutomaticAlerts::default(),
            Self::Match => rules.matching_line.is_some(),
            Self::Failed => rules.failed_commands,
            Self::Long => rules.long_commands.is_some(),
            Self::Disconnect => rules.ssh_disconnects,
        }
    }

    fn detail(rules: AutomaticAlerts) -> String {
        let mut labels = Vec::new();
        if let Some(interval) = rules.matching_line {
            labels.push(format!(
                "Matching line · {} minimum",
                find_alert::short(interval)
            ));
        }
        if rules.failed_commands {
            labels.push("Failed commands".to_owned());
        }
        if let Some(seconds) = rules.long_commands {
            labels.push(format!("Long commands ≥ {seconds}s"));
        }
        if rules.ssh_disconnects {
            labels.push("SSH disconnects".to_owned());
        }
        labels.join("  ·  ")
    }
}

#[derive(Default)]
struct PaneFilters {
    here: Here,
    batch: bool,
    notifications: Vec<NotificationFilter>,
    recent: bool,
    watched: bool,
    line_alerts: bool,
    unread: bool,
}

impl PaneFilters {
    fn parse(mode: Mode, mut text: &str) -> (Self, &str) {
        let mut flags = Self::default();
        loop {
            // A prefilled picker can be narrowed to the current login
            // or folder without moving the cursor to the beginning.
            let (here, remaining) = Here::parse(mode, text);
            flags.here.login |= here.login;
            flags.here.address |= here.address;
            flags.here.folder |= here.folder;
            text = remaining;
            if !matches!(mode, Mode::Focus | Mode::Destination { .. }) {
                break;
            }
            let trimmed = text.trim_start();
            let (word, rest) = trimmed
                .split_once(char::is_whitespace)
                .unwrap_or((trimmed, ""));
            if word.eq_ignore_ascii_case("is:watched") {
                flags.watched = true;
            } else if word.eq_ignore_ascii_case("is:line-watch") {
                flags.line_alerts = true;
            } else if let Some(rule) = NotificationFilter::parse(word) {
                if !flags.notifications.contains(&rule) {
                    flags.notifications.push(rule);
                }
            } else if word.eq_ignore_ascii_case("is:unread") {
                flags.unread = true;
            } else if mode == Mode::Focus && word.eq_ignore_ascii_case(reconnect_report::QUERY) {
                flags.batch = true;
            } else if mode == Mode::Focus && word.eq_ignore_ascii_case("is:recent") {
                flags.recent = true;
            } else {
                break;
            }
            text = rest.trim_start();
        }
        (flags, text)
    }
}

struct PaneQuery {
    line_actions: bool,
    filters: PaneFilters,
    status: Option<StatusFilter>,
    positions: command_palette::query::Positions,
    needle: String,
    terms: Option<command_palette::query::Query>,
}

struct PaneSearchLayout {
    wide: bool,
    help_height: f64,
    preview_height: f64,
    page_size: usize,
}

impl PaneQuery {
    fn uses_activity(mode: Mode, text: &str) -> bool {
        let (flags, text) = PaneFilters::parse(mode, text);
        flags.batch || StatusFilter::parse(mode, text).is_some()
    }

    fn uses_live_filters(mode: Mode, text: &str) -> bool {
        let (flags, _) = PaneFilters::parse(mode, text);
        flags.recent
            || flags.here.active()
            || flags.watched
            || flags.line_alerts
            || flags.unread
            || !flags.notifications.is_empty()
    }

    fn new(mode: Mode, text: &str) -> Option<Self> {
        use command_palette::query::{Positions, Query, SearchLevel};
        let (filters, text) = PaneFilters::parse(mode, text);
        let status = StatusFilter::parse(mode, text).or_else(|| {
            filters
                .batch
                .then_some((StatusFilter::Ssh(ssh_status::Filter::All), text))
        });
        let text = status.map_or(text, |(_, rest)| rest);
        let (positions, needle, terms) = match mode {
            Mode::Focus | Mode::Destination { .. } => {
                let (positions, needle, terms) = Query::by_position(text, SearchLevel::Pane)?;
                let needle = if positions != Positions::default() {
                    needle
                } else {
                    text.trim().to_lowercase()
                };
                (positions, needle, Some(terms))
            }
            Mode::HostRoster(_) => (
                Positions::default(),
                text.trim().to_lowercase(),
                Some(Query::names_and_details(text)),
            ),
            _ => (Positions::default(), text.trim().to_lowercase(), None),
        };
        Some(Self {
            line_actions: mode == Mode::Text || filters.line_scope(mode).is_some(),
            filters,
            status: status.map(|(filter, _)| filter),
            positions,
            needle,
            terms,
        })
    }
}

pub(super) enum ProfileDetails {
    Hidden,
    Visible,
    Changed(String),
}

// Temporarily move a settled search into a comparison or the library. Keeping the
// picker preserves the list page, occurrence and context size without a rescan.
pub(super) struct TextReturn {
    active: Option<TabId>,
    origin: Option<clipboard_paste::Origin>,
    picker: Picker,
}

pub(super) struct Picker {
    mode: Mode,
    query: String,
    launch: Arc<()>,
    input: ElementRef<TextBox>,
    default_side: ElementRef<Button>,
    matches: Vec<Choice>,
    batch: reconnect::Batch,
    reconnect_report: Option<reconnect_report::Report>,
    open_panes: Option<open_panes::Scope>,
    open_tabs: Option<open_tabs::Scope>,
    profile_login: Option<profile_query::Login>,
    recent_return: Option<recent_addresses::Return>,
    reviewed_drafts: Vec<(TabId, close_review::Draft)>,
    command_drafts: Vec<(TabId, clipboard_paste::Origin)>,
    recent_addresses: Result<Vec<recent_addresses::Entry>, &'static str>,
    commands: CommandResults,
    edited_shortcut: Option<KeyAction>,
    palette_pin: std::cell::OnceCell<Callback<()>>,
    pub(super) palette_search_help: bool,
    pub(super) profile_details: ProfileDetails,
    pub(super) profile_action_status: Option<String>,
    bookmarks: bookmarks::State,
    saved_values: Option<saved_values::Editor>,
    draft_save: compose::Save,
    sftp_folders: Option<Result<SftpFolders, String>>,
    saved_sftp_searches: Option<Result<SftpSearchEntries, String>>,
    saved_manuals: Option<Result<command_reference::SavedManualLookup, String>>,
    saved_log_bookmarks: Option<Result<health::log_bookmarks::Lookup, String>>,
    diagnostic_baseline: Option<Arc<w11term::diagnostic_history::Entry>>,
    workspaces: workspace_search::State,
    saved_layouts: saved_layouts::State,
    text: text_search::Results,
    counts: Option<find_counts::Counts>,
    saved_find: Option<saved_find::State>,
    window_history: window_history::Search,
    selected: usize,
    preview: Option<Preview>,
    fuzzy_search: bool,
    running_output: Option<running_commands::OutputPreview>,
    pub(super) alert_output: bool,
    running_copy: Option<running_commands::CopyNotice>,
    running_interrupt: running_interrupt::State,
    _scope_timer: Option<crate::ui_timer::RetryTimer>,
    _running_timer: Option<crate::ui_timer::RetryTimer>,
}

impl Picker {
    pub(super) fn profile_login(&self) -> Option<&profile_query::Login> {
        self.profile_login.as_ref()
    }

    pub(super) fn diagnostic_baseline(&self) -> Option<&w11term::diagnostic_history::Entry> {
        self.diagnostic_baseline.as_deref()
    }

    fn fuzzy_search_label(&self) -> Option<&'static str> {
        let Mode::Commands(search) = self.mode else {
            return None;
        };
        if self.reviewing_running_interrupt() {
            return None;
        }
        search.fuzzy_search_label()
    }

    pub(super) fn fuzzy_search_control(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(label) = self.fuzzy_search_label() else {
            return View::empty();
        };
        let launch = self.launch.clone();
        CheckBox::new()
            .automation_name(label)
            .is_checked(self.fuzzy_search)
            .on_is_checked_changed(
                ctx.callback(move |checked| Message::PickerFuzzy(launch.clone(), checked)),
            )
            .content("Fuzzy search")
            .tooltip_with(title_tools::below("Fuzzy search · F6"))
    }

    fn selected_binding(&self) -> Option<KeyAction> {
        if self.mode != Mode::Commands(Search::Window) || self.saved_values.is_some() {
            return None;
        }
        self.commands.binding_at(self.selected)
    }

    pub(super) fn binding_button(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(action) = self.selected_binding() else {
            return View::empty();
        };
        let launch = self.launch.clone();
        let available = app.can_edit_binding(keyboard_settings::Target::Shortcut(action));
        let hint = if available {
            format!("Edit shortcut for {} · F4", action.binding().label)
        } else {
            "Finish the open Settings edit first".into()
        };
        title_tools::button("Edit shortcut")
            .is_enabled(available)
            .on_click(ctx.callback(move |_| Message::PaletteEditBinding(launch.clone(), action)))
            .content(FontIcon::new().glyph("\u{e70f}"))
            .tooltip_with(title_tools::below(hint))
    }

    pub(super) fn pin_move_button(
        &self,
        app: &TerminalApp,
        up: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (label, hint, glyph) = if up {
            ("Move pin up", "Move pin up · Ctrl+Up", "\u{e70e}")
        } else {
            ("Move pin down", "Move pin down · Ctrl+Down", "\u{e70d}")
        };
        let pair = app
            .pinned_palette_actions
            .move_pair(&self.commands, self.selected, up);
        let launch = self.launch.clone();
        let mut button = title_tools::button(label).is_enabled(pair.is_some());
        if let Some(pair) = pair {
            let pair = Arc::new(pair);
            button = button.on_click(
                ctx.callback(move |_| Message::PaletteMovePin(launch.clone(), up, pair.clone())),
            );
        }
        button
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(hint))
    }

    pub(super) fn palette_pin_callback(&self, ctx: &ViewContext<TerminalApp>) -> Callback<()> {
        self.palette_pin
            .get_or_init(|| {
                let launch = self.launch.clone();
                ctx.callback(move |_| Message::PaletteTogglePin(launch.clone()))
            })
            .clone()
    }

    pub(super) fn profile_pin_callback(
        &self,
        ctx: &ViewContext<TerminalApp>,
        id: command_palette::CommandId,
        pinned: bool,
    ) -> Callback<()> {
        let launch = self.launch.clone();
        ctx.callback(move |_| Message::PickerProfilePin(launch.clone(), id.clone(), pinned))
    }

    pub(super) fn sftp_pin_callback(
        &self,
        ctx: &ViewContext<TerminalApp>,
        id: command_palette::CommandId,
    ) -> Callback<()> {
        let launch = self.launch.clone();
        ctx.callback(move |_| Message::ToggleSftpPin(launch.clone(), id.clone()))
    }

    pub(super) fn palette_availability_control(
        &self,
        checked: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let launch = self.launch.clone();
        CheckBox::new()
            .automation_name("Available actions only")
            .is_checked(checked)
            .on_is_checked_changed(
                ctx.callback(move |checked| Message::PaletteAvailable(launch.clone(), checked)),
            )
            .content("Available actions only")
            .tooltip_with(title_tools::below("Available actions only · F6"))
    }

    pub(super) fn selected_closed_item(&self) -> Option<ClosedItem> {
        use command_palette::CommandId;
        let entry = self.commands.rows.get(self.selected)?;
        if !entry.enabled {
            return None;
        }
        match (self.mode, &entry.id) {
            (Mode::Commands(Search::ClosedTabs), CommandId::ReopenTabFromHistory(group)) => {
                Some(ClosedItem::Tab(*group))
            }
            (Mode::Commands(Search::ClosedPanes), CommandId::ReopenPaneFromHistory(id)) => {
                Some(ClosedItem::Pane(*id))
            }
            _ => None,
        }
    }

    pub(super) fn sftp_folder_error(&self, app: &TerminalApp) -> Option<&str> {
        let Mode::Commands(Search::SftpFolders(origin, scope)) = self.mode else {
            return None;
        };
        if app.sftp_folder_origin(scope) != Some(origin) {
            return Some("The SSH connection or SFTP path list changed. Reopen the search.");
        }
        self.sftp_folders
            .as_ref()?
            .as_ref()
            .err()
            .map(String::as_str)
    }

    pub(super) fn saved_sftp_search_error(&self, app: &TerminalApp) -> Option<&str> {
        let Mode::Commands(Search::SavedSftpSearches(origin)) = self.mode else {
            return None;
        };
        if app.sftp_saved_search_origin() != Some(origin) {
            return Some("The SSH connection or saved profile changed. Reopen the picker.");
        }
        self.saved_sftp_searches
            .as_ref()?
            .as_ref()
            .err()
            .map(String::as_str)
    }

    pub(super) fn saved_manual_status(&self) -> Option<&str> {
        if self.mode != Mode::Commands(command_palette::Search::SavedManuals) {
            return None;
        }
        match &self.saved_manuals {
            None => Some("Loading saved manuals…"),
            Some(Err(error)) => Some(error),
            Some(Ok(_)) => None,
        }
    }

    pub(super) fn saved_log_bookmark_status(&self) -> Option<&str> {
        if self.mode != Mode::Commands(Search::SavedLogBookmarks) {
            return None;
        }
        match &self.saved_log_bookmarks {
            None => Some("Loading saved log bookmarks…"),
            Some(Err(error)) => Some(error),
            Some(Ok(lookup)) => lookup.warning(),
        }
    }
    pub(super) fn placement(&self) -> Option<(TabId, PlacementTarget)> {
        match self.mode {
            Mode::Placement { source, target } => Some((source, target)),
            _ => None,
        }
    }

    fn filter(choices: Vec<Choice>, query: &PaneQuery) -> Vec<Choice> {
        let mut matches: Vec<_> = choices
            .into_iter()
            .filter_map(|mut choice| {
                if query.filters.unread && choice.unread == 0 {
                    return None;
                }
                if query.filters.watched && !choice.watches.has_one_shot() {
                    return None;
                }
                let rules = choice.watches.automatic;
                if query.filters.line_alerts
                    && !choice.watches.matching_line
                    && rules.matching_line.is_none()
                {
                    return None;
                }
                if !query
                    .filters
                    .notifications
                    .iter()
                    .all(|rule| rule.matches(rules))
                {
                    return None;
                }
                choice.notification_detail = (!query.filters.notifications.is_empty()
                    || (query.filters.line_alerts && rules.matching_line.is_some()))
                .then(|| NotificationFilter::detail(rules));
                if let Some(filter) = query.status
                    && !filter.matches(&choice)
                {
                    return None;
                }
                if query
                    .positions
                    .tab
                    .is_some_and(|n| n != choice.tab_number as u64)
                    || query
                        .positions
                        .pane
                        .is_some_and(|n| n != choice.pane_number as u64)
                {
                    return None;
                }
                let literal = choice.rank(&query.needle);
                let rank =
                    if let Some(terms) = query.terms.as_ref().filter(|terms| !terms.is_empty()) {
                        let names = choice.name_fields();
                        let tab_number = format!("Tab {}", choice.tab_number);
                        let pane_number = format!("Pane {}", choice.pane_number);
                        let fields = names
                            .into_iter()
                            .map(|name| (name, name != choice.destination))
                            .chain(
                                choice
                                    .watch_labels()
                                    .filter(|_| query.filters.watched || query.filters.line_alerts)
                                    .map(|label| (label, false)),
                            )
                            .chain(
                                choice
                                    .activity
                                    .iter()
                                    .map(|activity| (activity.label.as_str(), false)),
                            )
                            .chain(choice.connection.map(|phase| (phase.label(), false)))
                            .chain(
                                choice
                                    .notification_detail
                                    .as_deref()
                                    .map(|label| (label, false)),
                            )
                            .chain([
                                (choice.destination.as_str(), false),
                                (tab_number.as_str(), false),
                                (pane_number.as_str(), false),
                            ]);
                        let (rank, show_directory) = terms.rank_with_detail(
                            fields,
                            choice.directory.as_deref().unwrap_or_default(),
                        )?;
                        if !show_directory {
                            choice.directory = None;
                        }
                        (literal.unwrap_or(3), rank)
                    } else {
                        (literal?, Default::default())
                    };
                Some((rank, choice))
            })
            .collect();
        // Interruption searches group panes by the time they went down.
        // is:recent always applies visit order after filtering.
        if !query.filters.recent {
            matches.sort_by_key(|(rank, row)| {
                let dropped = row.interruption().map(|gap| gap.started_unix_ms);
                (std::cmp::Reverse(dropped), *rank)
            });
        }
        matches.into_iter().map(|(_, choice)| choice).collect()
    }

    fn in_visit_order(matches: Vec<Choice>, visits: impl Iterator<Item = u64>) -> Vec<Choice> {
        let mut local: std::collections::HashMap<_, _> = matches
            .into_iter()
            .filter(|row| row.window.is_none())
            .map(|row| (row.pane, row))
            .collect();
        visits.filter_map(|pane| local.remove(&pane)).collect()
    }

    fn replace_matches(&mut self, matches: Vec<Choice>) {
        self.selected = self
            .matches
            .get(self.selected)
            .and_then(|previous| matches.iter().position(|row| row.pane == previous.pane))
            .unwrap_or_else(|| self.selected.min(matches.len().saturating_sub(1)));
        self.batch.refresh(self.mode, &matches);
        self.matches = matches;
    }

    pub(super) fn move_by(&mut self, amount: isize) {
        if self.placement().is_some() || self.text.revealing || self.editing_history() {
            return;
        }
        self.text.copy_notice = None;
        if let Some(counts) = &mut self.counts {
            counts.notice = None;
        }
        self.profile_action_status = None;
        self.selected = self
            .selected
            .saturating_add_signed(amount)
            .min(self.result_count().saturating_sub(1));
    }

    fn result_count(&self) -> usize {
        match self.mode {
            Mode::Commands(_) => self.commands.rows.len(),
            Mode::Text => self.text.rows.len(),
            Mode::SavedFind => self.saved_find.as_ref().map_or(0, saved_find::State::len),
            Mode::Counts => self
                .counts
                .as_ref()
                .map_or(0, |counts| counts.visible.len()),
            _ => self.matches.len(),
        }
    }

    pub(super) fn page_delta(&self, pages: isize, app: &TerminalApp) -> Option<isize> {
        if self.text.revealing {
            return None;
        }
        let page_size = match self.mode {
            Mode::Placement { .. } => return None,
            Mode::Commands(search) => {
                command_palette::page_layout(&self.commands, search, app).page_size
            }
            Mode::Text => Self::text_page_size(app),
            Mode::Counts => find_counts::page_size(app),
            Mode::SavedFind => saved_find::page_size(app),
            _ => self.search_layout(app).page_size,
        };
        let current_page = self.selected / page_size;
        let target_page = current_page.checked_add_signed(pages)?;
        (target_page < self.result_count().div_ceil(page_size)).then(|| pages * page_size as isize)
    }

    pub(super) fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        if let Mode::Compose(origin) = self.mode {
            return self.draft_view(origin, app, ctx);
        }
        if let Some(editor) = &self.saved_values {
            return editor.view(app, ctx);
        }
        if let Some(editor) = self.bookmark_name_view(app.width, ctx) {
            return editor;
        }
        if let Some(editor) = self.history_edit_view(app.width, ctx) {
            return editor;
        }
        if let Some(counts) = &self.counts {
            return counts.view(self, app, ctx);
        }
        if let Some(saved) = &self.saved_find {
            return saved.view(self, app, ctx);
        }
        if self.mode == Mode::Text {
            return self.text_view(app, ctx);
        }
        if let Mode::Commands(search) = self.mode {
            return command_palette::view(
                &self.commands,
                self.selected,
                &self.query,
                &self.input,
                search,
                app,
                ctx,
            );
        }
        match self.placement() {
            Some((source, target)) => self.placement_view(source, target, app.width, ctx),
            None => self.search_view(app, ctx),
        }
    }

    fn placement_view(
        &self,
        source: TabId,
        target: PlacementTarget,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let caption = self
            .matches
            .get(self.selected)
            .map(Choice::caption)
            .unwrap_or_default();
        let side = |side, label, row, column| {
            let button = Button::new()
                .grid_row(row)
                .grid_column(column)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .automation_name(label)
                .on_click(ctx.callback(move |_| Message::PlacePane(source, target, side)));
            let button = if side == Direction::Right {
                button.element_ref(&self.default_side)
            } else {
                button
            };
            button.content(label)
        };
        let content = StackPanel::new().spacing(8.0).children((
            TextBlock::new()
                .text(format!("Place pane relative to {caption}"))
                .text_wrapping(TextWrapping::Wrap),
            TextBlock::new().text("Press an arrow key or choose a side."),
            Grid::new()
                .rows([GridLength::Auto, GridLength::Auto])
                .columns([GridLength::STAR, GridLength::STAR])
                .row_spacing(6.0)
                .column_spacing(6.0)
                .children((
                    side(Direction::Left, "Move left", 0, 0),
                    side(Direction::Right, "Move right", 0, 1),
                    side(Direction::Up, "Move above", 1, 0),
                    side(Direction::Down, "Move below", 1, 1),
                )),
            Button::new()
                .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerCancel)))
                .content("Cancel"),
        ));
        Self::overlay(content, (width - 32.0).clamp(1.0, 500.0))
    }

    fn search_layout(&self, app: &TerminalApp) -> PaneSearchLayout {
        let wide = app.width >= 800.0;
        let help_height = if self.palette_search_help {
            ((app.window_height - 232.0) * 0.55).clamp(60.0, 156.0)
        } else {
            0.0
        };
        let batch_height = if self.batch.visible() { 40.0 } else { 0.0 };
        let report_height = if self.reconnect_report.is_some() {
            40.0
        } else {
            0.0
        };
        let available_height = app.window_height - help_height - batch_height - report_height;
        let preview_height = if wide {
            (available_height - 160.0).clamp(0.0, 300.0)
        } else {
            ((available_height - 240.0) * 0.45).clamp(0.0, 170.0)
        };
        let preview_space = if wide || self.preview.is_none() {
            0.0
        } else {
            preview_height + 30.0
        };
        let row_height = if self
            .matches
            .first()
            .and_then(Choice::interruption)
            .is_some()
        {
            62.0
        } else {
            42.0
        };
        let page_size =
            ((available_height - 145.0 - preview_space) / row_height).clamp(1.0, 8.0) as usize;
        PaneSearchLayout {
            wide,
            help_height,
            preview_height,
            page_size,
        }
    }

    fn selected_address(&self) -> Option<(u64, &str)> {
        if !matches!(
            self.mode,
            Mode::Focus | Mode::Destination { .. } | Mode::HostRoster(_)
        ) {
            return None;
        }
        let row = self.matches.get(self.selected)?;
        row.copyable_ssh
            .then_some((row.pane, row.destination.as_str()))
    }

    fn search_view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let moving = matches!(self.mode, Mode::Destination { .. });
        let roster = matches!(self.mode, Mode::HostRoster(_));
        let PaneSearchLayout {
            wide,
            help_height,
            preview_height,
            page_size,
        } = self.search_layout(app);
        let first = self.selected / page_size * page_size;
        let (topic, heading, scope_help) = if roster {
            (
                "SSH host",
                "SSH host search syntax",
                "Only shown hosts in the current roster are searched. Combine a name with an SSH address.",
            )
        } else if moving {
            (
                "destination pane",
                "Destination pane search syntax",
                "Try cwd:here, ssh:here, addr:here, ssh:offline, ssh:interruptions, is:unread, is:watched, notify:any, notify:match, notify:failed, notify:long, notify:disconnect or is:waiting.",
            )
        } else {
            (
                "pane",
                "Pane search syntax",
                "Try is:recent, cwd:here, ssh:here, addr:here, ssh:offline, ssh:interruptions, ssh:batch, is:unread, is:watched, is:line-watch, notify:any, notify:match, notify:failed, notify:long, notify:disconnect or is:waiting.",
            )
        };
        let help_button = command_palette::search_help_button(
            topic,
            self.palette_search_help,
            true,
            ctx.callback(|_| Message::Shortcut(Shortcut::PickerSearchHelp)),
        );
        let selected = self.selected_address();
        let offered = selected.map(|(pane, address)| (pane, address.to_owned()));
        let copy = command_palette::copy_address_button(
            "pane",
            selected.map(|(_, address)| address),
            ctx.callback(move |_| {
                offered
                    .clone()
                    .map_or(Message::ControlIdle, |(pane, address)| {
                        Message::PickerCopyAddress(pane, address)
                    })
            }),
        );
        let scope = self.open_panes.as_ref();
        let line_scope = PaneFilters::parse(self.mode, &self.query)
            .0
            .line_scope(self.mode);
        let search = Grid::new()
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
                    .element_ref(&self.input)
                    .text(&self.query)
                    .placeholder_text(if let Some(scope) = scope {
                        scope.placeholder()
                    } else if moving {
                        "Find a destination by name, title, folder, profile or user@host".into()
                    } else if roster {
                        "Search shown SSH hosts by pane name, title, profile or user@host".into()
                    } else {
                        "Search by pane name, title, folder, profile or user@host".into()
                    })
                    .automation_name(if moving {
                        "Find destination pane"
                    } else if roster {
                        "Find SSH host in group"
                    } else {
                        "Find pane"
                    })
                    .on_text_changed(ctx.callback(Message::PickerQuery)),
                help_button,
                copy,
                self.compare_button(app, ctx),
                Grid::new()
                    .grid_column(4)
                    .children((self.stop_lines_menu(line_scope, ctx),)),
                Button::new()
                    .grid_column(5)
                    .style(ButtonStyle::Subtle)
                    .automation_name(
                        scope.map_or("Close pane picker", open_panes::Scope::back_label),
                    )
                    .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerCancel)))
                    .content(TextBlock::new().text(if scope.is_some() { "←" } else { "×" })),
            ));
        let mut children = Vec::new();
        for (i, row) in self.matches.iter().enumerate().skip(first).take(page_size) {
            let id = row.pane;
            let caption = row.caption();
            let title = TextBlock::new()
                .text(&caption)
                .text_trimming(TextTrimming::CharacterEllipsis);
            let (label, content): (_, View) = if let Some(gap) = row.interruption() {
                let detail = gap.detail();
                let label = format!("{caption}\n{detail}");
                let content = StackPanel::new().children((
                    title,
                    TextBlock::new()
                        .font_size(12.0)
                        .text(detail)
                        .text_trimming(TextTrimming::CharacterEllipsis),
                ));
                (label, content)
            } else {
                (caption, title.into())
            };
            let button = Button::new()
                .automation_name(&label)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .style(if i == self.selected {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Subtle
                })
                .on_click(ctx.callback(move |_| Message::PickerChoose(id)))
                .content(content)
                .tooltip_with(title_tools::below(label));
            let mut hit = Border::new();
            if i != self.selected {
                hit = hit.on_pointer_moved(ctx.callback(move |_| Message::PickerHover(id)));
            }
            let content = hit.content(button);
            let action = row
                .recovery_button(self.mode, &self.launch, ctx)
                .or_else(|| self.stop_line_button(row, line_scope, ctx));
            let content = match action {
                Some(action) => Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(4.0)
                    .children((content, action, self.batch.checkbox(row, self.mode, ctx))),
                None => content,
            };
            children.push(KeyedView::new(format!("pane-{id}"), content));
        }
        if self.matches.is_empty() {
            let (filters, _) = PaneFilters::parse(self.mode, &self.query);
            children.push(KeyedView::new(
                "empty",
                TextBlock::new().text(if moving && self.query.is_empty() {
                    "Open a terminal in another tab or window to move this pane."
                } else if roster {
                    "No matching SSH hosts in this roster"
                } else if let Some(scope) = scope {
                    scope.empty_label()
                } else if filters.batch && app.last_picker_reconnect.is_empty() {
                    "Use Reconnect checked in this window to start a batch."
                } else if filters.batch {
                    "No matching open panes in the last reconnect"
                } else if filters.recent {
                    "No matching recent panes in this window"
                } else if filters.here.folder {
                    "No matching panes in the current folder"
                } else if filters.here.login {
                    "No matching panes on the current SSH connection"
                } else if filters.here.address {
                    "No matching panes at this SSH address"
                } else if filters.line_alerts {
                    "No matching line alerts"
                } else {
                    "No matching panes"
                }),
            ));
        } else if self.matches.len() > page_size {
            let last = (first + page_size).min(self.matches.len());
            children.push(KeyedView::new(
                "pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(first > 0)
                            .automation_name("Previous pane results")
                            .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(-1))))
                            .content(TextBlock::new().text("‹"))
                            .tooltip_with(title_tools::below("Previous page · Page Up")),
                        TextBlock::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .text(format!("{}–{last} of {}", first + 1, self.matches.len())),
                        Button::new()
                            .is_enabled(last < self.matches.len())
                            .automation_name("Next pane results")
                            .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(1))))
                            .content(TextBlock::new().text("›"))
                            .tooltip_with(title_tools::below("Next page · Page Down")),
                    )),
            ));
        }
        let results = StackPanel::new().spacing(4.0).keyed_children(children);
        let body: View = match (&self.preview, self.matches.get(self.selected)) {
            (Some(preview), Some(row)) => {
                let label = format!("Preview of {}", row.caption());
                let visual: View = match &preview.canvas {
                    Some(canvas) if preview_height >= 48.0 => {
                        Border::new().height(preview_height).content(canvas.clone())
                    }
                    _ => TextBlock::new().text(&preview.summary).into(),
                };
                let preview = StackPanel::new()
                    .grid_column(if wide { 1 } else { 0 })
                    .grid_row(if wide { 0 } else { 1 })
                    .spacing(4.0)
                    .children((
                        TextBlock::new()
                            .text(&label)
                            .automation_name(format!("{label}. {}", preview.summary)),
                        visual,
                    ));
                if wide {
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::STAR])
                        .column_spacing(12.0)
                        .children((results, preview))
                } else {
                    Grid::new()
                        .rows([GridLength::Auto, GridLength::Auto])
                        .row_spacing(6.0)
                        .children((results, preview))
                }
            }
            _ => results,
        };
        let help = if self.palette_search_help {
            command_palette::search_guide(
                help_height,
                heading,
                [
                    "bldout matches Build output by letters in order.",
                    "'build matches a literal substring. 'ops' matches a whole word.",
                    r"^build matches the start of a name. ^pane\ 2$ matches the second pane of a tab.",
                    "!staging excludes a term. logs | build matches either term.",
                    scope_help,
                ],
            )
        } else {
            View::empty()
        };
        Self::overlay(
            StackPanel::new().spacing(6.0).children((
                search,
                help,
                self.batch.toolbar(ctx),
                self.reconnect_status(ctx),
                body,
            )),
            (app.width - 32.0).clamp(1.0, if wide { 1060.0 } else { 660.0 }),
        )
    }

    pub(super) fn overlay(content: View, width: f64) -> View {
        Border::new()
            .grid_row_span(2)
            .background(Color::argb(112, 0, 0, 0))
            .content(
                Border::new()
                    .vertical_alignment(VerticalAlignment::Top)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .width(width)
                    .margin(16.0)
                    .padding(12.0)
                    .corner_radius(8.0)
                    .background(Color::rgb(40, 42, 48))
                    .content(content),
            )
    }
}

impl TerminalApp {
    fn local_pane_search_entries(&self, mode: Mode) -> Vec<SearchPane> {
        let excluded = match mode {
            Mode::Destination { source } => self.tabs.group_id(source),
            _ => None,
        };
        let roster: Option<BTreeMap<_, _>> = match mode {
            Mode::HostRoster(group) => Some(
                self.roster_picker_hosts(group)
                    .into_iter()
                    .enumerate()
                    .map(|(index, (pane, address))| (pane, (index, address)))
                    .collect(),
            ),
            _ => None,
        };
        let mut choices = vec![];
        for (tab, header) in self.tabs.headers().into_iter().enumerate() {
            if excluded.is_some() && self.tabs.group_id(header.id) == excluded {
                continue;
            }
            if let Some(layout) = self.tabs.layout_for(header.id) {
                for (pane, leaf) in layout.leaves().into_iter().enumerate() {
                    if let Some(AppTab {
                        label,
                        page: Page::Terminal(live),
                    }) = self.tabs.get(leaf)
                    {
                        let pane_id = live.session.pane_id;
                        let destination = if let Some(roster) = &roster {
                            let Some((_, address)) = roster.get(&pane_id) else {
                                continue;
                            };
                            address.clone()
                        } else if let Source::Ssh(ssh) = &live.source {
                            profile_query::address(ssh)
                        } else {
                            source_label(&live.source)
                        };
                        choices.push(SearchPane {
                            shell: command_reference::pane_shell(Some(&live.source)),
                            direct_ssh: live.session.is_direct_ssh_shell(),
                            events: live.session.events.clone(),
                            choice: Choice {
                                line_watch: None,
                                unread: 0,
                                notification_detail: None,
                                activity: None,
                                connection: None,
                                recovery: None,
                                read_only: live.read_only.get(),
                                watches: if roster.is_none() {
                                    live.session.events.pane_watches()
                                } else {
                                    PaneWatches::default()
                                },
                                pane_name: live.pane_name.as_ref().map(|n| n.as_str().to_owned()),
                                tab_title: self.tabs.title_for(leaf).map(|t| t.as_str().to_owned()),
                                pane: pane_id,
                                group: header.group_id(),
                                label: label.clone(),
                                title: String::new(),
                                copyable_ssh: matches!(&live.source, Source::Ssh(ssh)
                                    if live_profile::matches_ssh_address(ssh, &destination)),
                                destination,
                                directory: None,
                                profile: live.profile_name.clone(),
                                ssh: matches!(live.source, Source::Ssh(_)),
                                tab_number: tab + 1,
                                pane_number: pane + 1,
                                window: None,
                                window_name: None,
                            },
                            source: PreviewSource::from_live(live),
                            directory_source: if roster.is_none() {
                                directory_split::DirectorySource::from_source(&live.source)
                            } else {
                                None
                            },
                        });
                    }
                }
            }
        }
        if let Some(roster) = roster {
            choices.sort_by_key(|entry| roster[&entry.pane()].0);
        }
        choices
    }

    pub(super) fn pane_search_entries(&self) -> Vec<SearchPane> {
        self.local_pane_search_entries(Mode::Focus)
    }

    fn picker_choices(&self, mode: Mode, query: &str) -> Vec<Choice> {
        let Some(query) = PaneQuery::new(mode, query) else {
            return Vec::new();
        };
        let Some(filter) = query.filters.here.filter(self) else {
            return Vec::new();
        };
        if matches!(mode, Mode::HostRoster(_)) {
            let choices = self
                .local_pane_search_entries(mode)
                .iter()
                .map(|entry| entry.row(None, None, &query))
                .collect();
            return Picker::filter(choices, &query);
        }
        let local = self.registry.window_id();
        let allowed = |window| query.positions.window.is_none_or(|filter| filter == window);
        let included = |entry: &&SearchPane| {
            (!query.filters.batch || self.last_picker_reconnect.contains(&entry.pane()))
                && filter.includes(entry)
        };
        let mut choices = Vec::new();
        if allowed(local) {
            choices.extend(
                self.local_pane_search_entries(mode)
                    .iter()
                    .filter(included)
                    .map(|entry| entry.row(None, self.window_name.as_ref(), &query)),
            );
        }
        if !query.filters.recent {
            for tab_windows::WindowEntries {
                window,
                name,
                entries,
            } in self.sibling_pane_search_entries()
            {
                if allowed(window) {
                    choices.extend(
                        entries
                            .iter()
                            .filter(included)
                            .map(|entry| entry.row(Some(window), name.as_ref(), &query)),
                    );
                }
            }
        }
        if query.filters.unread {
            let counts = self.unread_panes_by_window();
            for row in &mut choices {
                let key = (row.window.unwrap_or(local), row.pane);
                row.unread = counts.get(&key).copied().unwrap_or_default();
            }
        }
        let matches = Picker::filter(choices, &query);
        if query.filters.recent {
            Picker::in_visit_order(matches, self.tabs.recent_panes(AppTab::visited_terminal))
        } else {
            matches
        }
    }

    pub(super) fn open_command_palette(&mut self, ctx: &ComponentContext<Self>) {
        if matches!(self.tabs.active().map(|t| &t.page), Some(Page::Terminal(live)) if live.prompt_id.is_some() || live.session.prompts.current().is_some() || live.device_busy)
        {
            if self.picker.is_none() {
                self.keyboard.set_picker(None);
            }
            return;
        }
        self.start_picker(Mode::Commands(command_palette::Search::Window), ctx);
    }

    pub(super) fn open_saved_command_library(
        &mut self,
        target: command_palette::SavedCommandTarget,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_picker(
            Mode::Commands(command_palette::Search::SavedCommands(target)),
            ctx,
        );
    }

    pub(super) fn open_tab_search(&mut self, query: &str, ctx: &ComponentContext<Self>) {
        self.start_picker_from(Mode::Commands(Search::Tabs), None, None, query, ctx);
    }

    pub(super) fn open_alert_search(&mut self, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Commands(Search::Alerts), ctx);
    }

    pub(super) fn open_window_picker(&mut self, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Commands(command_palette::Search::Windows), ctx);
    }

    pub(super) fn open_drop_down_height(&mut self, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Commands(Search::DropDownHeight), ctx);
    }

    pub(super) fn open_scrollback_position(
        &mut self,
        origin: clipboard_paste::Origin,
        view: w11term::terminal::ScrollbackView,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_picker(
            Mode::Commands(Search::ScrollbackPosition(origin, view)),
            ctx,
        );
    }

    pub(super) fn open_title_bar_picker(&mut self, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Commands(Search::TitleBar), ctx);
    }

    pub(super) fn open_tab_positions(&mut self, group: TabId, ctx: &ComponentContext<Self>) {
        if self.tabs.can_reposition(group) && self.can_open_window_dialog() {
            self.start_picker(Mode::Commands(Search::TabPosition(group)), ctx);
        }
    }

    pub(super) fn open_closed_tab_search(&mut self, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Commands(command_palette::Search::ClosedTabs), ctx);
    }

    pub(super) fn find_unsaved_drafts(&mut self, ctx: &ComponentContext<Self>) {
        if !self.can_open_window_dialog() {
            // A prompt can arrive between keydown and dispatch. Release the
            // input handler's provisional search mode if the picker never opened.
            if self.picker.is_none() {
                self.keyboard.set_picker(None);
            }
            return;
        }
        // Reading editor contents can be expensive. Take the snapshot on
        // invocation only and reuse the identities for every search keystroke.
        let drafts = self
            .tabs
            .entries()
            .iter()
            .flat_map(|tab| tab.value.at_risk_drafts().map(move |kind| (tab.id, kind)))
            .collect();
        self.find_reviewed_drafts(drafts, ctx);
    }

    pub(super) fn find_reviewed_drafts(
        &mut self,
        mut drafts: Vec<(TabId, close_review::Draft)>,
        ctx: &ComponentContext<Self>,
    ) {
        // Limit both kinds of editor to the reviewed panes, including panes
        // that have an SFTP edit and a command draft at the same time.
        let mut commands = Vec::new();
        drafts.retain(|&(id, kind)| {
            if let close_review::Draft::Command(_) = kind {
                if let Some(origin) = self.hidden_command_draft(id) {
                    commands.push((id, origin));
                }
                return false;
            }
            true
        });
        self.close_picker(ctx);
        self.start_picker(Mode::Commands(Search::ReviewedDrafts), ctx);
        if let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| p.mode == Mode::Commands(Search::ReviewedDrafts))
        {
            picker.reviewed_drafts = drafts;
            picker.command_drafts = commands;
            self.refresh_open_commands();
        }
    }

    pub(super) fn open_closed_pane_search(&mut self, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Commands(command_palette::Search::ClosedPanes), ctx);
    }

    pub(super) fn active_window_search(&self) -> Option<(SearchScope, std::sync::Weak<()>)> {
        let picker = self.picker.as_ref()?;
        Some((picker.mode.window_search()?, Arc::downgrade(&picker.launch)))
    }

    pub(super) fn refresh_window_search(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &self.picker
            && picker.mode == Mode::Commands(Search::CommandHistory)
        {
            self.refresh_sibling_history(ctx);
            return;
        }
        match self
            .picker
            .as_ref()
            .and_then(|picker| picker.mode.window_search())
        {
            Some(SearchScope::Tabs) => {
                let picker = self.picker.as_ref().unwrap();
                let timer = self.watch_picker_scope(picker.mode, &picker.query, ctx);
                self.picker.as_mut().unwrap()._scope_timer = timer;
                self.refresh_open_commands();
            }
            Some(SearchScope::Panes)
                if matches!(
                    self.picker.as_ref().map(|p| p.mode),
                    Some(Mode::Commands(Search::Profiles(_)))
                ) =>
            {
                self.refresh_open_commands();
            }
            Some(SearchScope::Panes) => self.refresh_window_pane_search(ctx),
            None => {}
        }
    }

    pub(super) fn refresh_activity_search(&mut self, ctx: &ComponentContext<Self>) {
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| PaneQuery::uses_activity(picker.mode, &picker.query))
        {
            self.refresh_window_pane_search(ctx);
        }
    }

    pub(super) fn refresh_window_pane_search(&mut self, ctx: &ComponentContext<Self>) {
        self.load_window_panes(None, ctx);
    }

    fn load_window_panes(&mut self, preview: Option<u64>, ctx: &ComponentContext<Self>) {
        let Some(picker) = self
            .picker
            .as_ref()
            .filter(|picker| matches!(picker.mode, Mode::Focus | Mode::Destination { .. }))
        else {
            return;
        };
        let timer = self.watch_picker_scope(picker.mode, &picker.query, ctx);
        let matches =
            self.filtered_pane_choices(picker.mode, &picker.query, picker.open_panes.as_ref());
        let report = picker
            .reconnect_report
            .as_ref()
            .map(|_| self.reconnect_summary());
        let picker = self.picker.as_mut().unwrap();
        picker._scope_timer = timer;
        picker.replace_matches(matches);
        if let (Some(view), Some(summary)) = (&mut picker.reconnect_report, report) {
            view.summary = summary;
        }
        if let Some(id) = preview
            && let Some(index) = picker.matches.iter().position(|choice| choice.pane == id)
        {
            picker.selected = index;
        }
        self.sync_picker_preview(ctx);
    }

    pub(super) fn open_window_command_history(&mut self, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Commands(command_palette::Search::CommandHistory), ctx);
    }

    pub(super) fn open_split_profile_search(&mut self, axis: Axis, ctx: &ComponentContext<Self>) {
        if let Some(origin) = self.move_source() {
            self.start_profile_search(
                command_palette::ProfileDestination::Split { axis, origin },
                ctx,
            );
        } else if self.picker.is_none() {
            self.keyboard.set_picker(None);
        }
    }

    pub(super) fn start_profile_search(
        &mut self,
        destination: command_palette::ProfileDestination,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_picker(
            Mode::Commands(command_palette::Search::Profiles(destination)),
            ctx,
        );
    }

    pub(super) fn active_profile_address(&self) -> Option<String> {
        let active = self.tabs.active()?;
        if let Page::Terminal(_) = &active.page {
            return self.copyable_ssh_address(self.paste_origin());
        }
        let draft = tab_title::draft_destination(active)?;
        draft.exact.then_some(draft.address)
    }

    pub(super) fn find_matching_profiles(
        &mut self,
        offered: Option<&str>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        let login = self
            .active_profile_address()
            .filter(|address| offered.is_none_or(|expected| expected == address))
            .and_then(|address| profile_query::Login::parse(&address))
            .filter(|_| self.can_open_window_dialog());
        let Some(login) = login else {
            self.keyboard.set_picker(None);
            return;
        };
        self.start_profile_search(command_palette::ProfileDestination::Tab, ctx);
        if let Some(picker) = &mut self.picker {
            picker.profile_login = Some(login);
            self.refresh_open_commands();
        }
    }

    pub(super) fn open_saved_manual_search(&mut self, ctx: &ComponentContext<Self>) {
        if self.picker.is_some() || self.command_reference.has_work() {
            return;
        }
        self.start_picker(Mode::Commands(command_palette::Search::SavedManuals), ctx);
        let launch = self.picker.as_ref().unwrap().launch.clone();
        let rejected = Message::SavedManualsRead(
            launch.clone(),
            Err("Saved manual search worker unavailable".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                Message::SavedManualsRead(
                    launch,
                    command_reference::SavedManualLookup::load()
                        .map_err(|error| format!("{error:#}")),
                )
            },
            rejected,
        );
    }

    pub(super) fn open_saved_diagnostics_picker(
        &mut self,
        search: Search,
        ctx: &ComponentContext<Self>,
    ) {
        self.reload_diagnostics_history(ctx);
        self.start_picker(Mode::Commands(search), ctx);
    }

    pub(super) fn open_saved_log_bookmark_search(&mut self, ctx: &ComponentContext<Self>) {
        if self.picker.is_some() {
            return;
        }
        self.start_picker(Mode::Commands(Search::SavedLogBookmarks), ctx);
        let launch = self.picker.as_ref().unwrap().launch.clone();
        let rejected = Message::SavedLogBookmarksRead(
            launch.clone(),
            Err("Saved log bookmark search is unavailable".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                Message::SavedLogBookmarksRead(
                    launch,
                    health::log_bookmarks::Lookup::load().map_err(|error| format!("{error:#}")),
                )
            },
            rejected,
        );
    }

    pub(super) fn choose_diagnostic_baseline(
        &mut self,
        baseline: Arc<w11term::diagnostic_history::Entry>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_mut().filter(|picker| {
            picker.mode == Mode::Commands(Search::CompareDiagnosticHistory)
                && picker.diagnostic_baseline.is_none()
        }) else {
            return;
        };
        picker.diagnostic_baseline = Some(baseline);
        picker.query.clear();
        picker.selected = 0;
        self.refresh_open_commands();
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn refresh_saved_diagnostics_picker(&mut self) {
        if self.picker.as_ref().is_some_and(|picker| {
            matches!(picker.mode, Mode::Commands(search) if search.searches_diagnostics_history())
        }) {
            self.refresh_open_commands();
        }
    }

    pub(super) fn open_sftp_folder_search(
        &mut self,
        origin: clipboard_paste::Origin,
        scope: SftpFolderScope,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() || self.sftp_folder_origin(scope) != Some(origin) {
            return;
        }
        let folders = self
            .sftp_picker_folders(origin, scope)
            .map_err(|error| format!("{error:#}"));
        self.start_picker(Mode::Commands(Search::SftpFolders(origin, scope)), ctx);
        if let Some(picker) = &mut self.picker {
            picker.sftp_folders = Some(folders);
            self.refresh_open_commands();
        }
    }

    pub(super) fn open_saved_sftp_search_picker(
        &mut self,
        origin: clipboard_paste::Origin,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() || self.sftp_saved_search_origin() != Some(origin) {
            return;
        }
        let searches = self
            .sftp_saved_searches(origin)
            .map_err(|error| format!("{error:#}"));
        self.start_picker(Mode::Commands(Search::SavedSftpSearches(origin)), ctx);
        if let Some(picker) = &mut self.picker {
            picker.saved_sftp_searches = Some(searches);
            self.refresh_open_commands();
        }
    }

    pub(super) fn saved_manuals_read(
        &mut self,
        launch: &Arc<()>,
        result: Result<command_reference::SavedManualLookup, String>,
    ) {
        if let Some(picker) = self.picker.as_mut().filter(|picker| {
            picker.mode == Mode::Commands(command_palette::Search::SavedManuals)
                && Arc::ptr_eq(&picker.launch, launch)
        }) {
            picker.saved_manuals = Some(result);
            self.refresh_open_commands();
        }
    }

    pub(super) fn take_saved_manual_lookup(
        &mut self,
    ) -> Option<command_reference::SavedManualLookup> {
        self.picker
            .as_mut()
            .filter(|picker| picker.mode == Mode::Commands(command_palette::Search::SavedManuals))?
            .saved_manuals
            .take()?
            .ok()
    }

    pub(super) fn saved_log_bookmarks_read(
        &mut self,
        launch: &Arc<()>,
        result: Result<health::log_bookmarks::Lookup, String>,
    ) {
        if let Some(picker) = self.picker.as_mut().filter(|picker| {
            picker.mode == Mode::Commands(Search::SavedLogBookmarks)
                && Arc::ptr_eq(&picker.launch, launch)
        }) {
            picker.saved_log_bookmarks = Some(result);
            self.refresh_open_commands();
        }
    }

    pub(super) fn open_group_recent_commands(
        &mut self,
        group: TabId,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_picker(
            Mode::Commands(command_palette::Search::GroupRecent(group)),
            ctx,
        );
    }

    pub(super) fn open_group_run_picker(&mut self, group: TabId, ctx: &ComponentContext<Self>) {
        self.start_picker(
            Mode::Commands(command_palette::Search::GroupRuns(group)),
            ctx,
        );
    }

    pub(super) fn open_window_group_run_picker(
        &mut self,
        scope: host_groups::WindowRunScope,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_picker(
            Mode::Commands(command_palette::Search::WindowGroupRuns(scope)),
            ctx,
        );
        self.update_host_group_timer(ctx);
    }

    pub(super) fn window_group_run_picker_open(&self) -> bool {
        self.picker.as_ref().is_some_and(|picker| {
            matches!(
                picker.mode,
                Mode::Commands(command_palette::Search::WindowGroupRuns(_))
            )
        })
    }

    fn picker_command_rows(&self, mode: Mode, query: &str) -> CommandResults {
        let fuzzy = self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.mode == mode && picker.fuzzy_search);
        let rows = match mode {
            Mode::Commands(Search::Tabs) => {
                let (scope, terms) = Here::parse(mode, query);
                return scope
                    .filter(self)
                    .map_or_else(CommandResults::default, |filter| {
                        self.tab_search_rows(terms, &filter)
                    });
            }
            Mode::Commands(command_palette::Search::Windows) => {
                return self.window_search_rows(query);
            }
            Mode::Commands(Search::TabPosition(source)) => {
                let titles = self
                    .appearance
                    .read()
                    .unwrap()
                    .interaction
                    .application_tab_titles;
                command_palette::tab_position::rows(&self.tabs, source, query, |id| {
                    self.tab_label(id, titles).into_owned()
                })
            }
            Mode::Commands(Search::TitleBar) => {
                let appearance = self.appearance.read().unwrap();
                command_palette::title_bar::rows(query, &appearance.interaction)
            }
            Mode::Commands(Search::DropDownHeight) => {
                let windows = self.windows.borrow();
                command_palette::drop_down::rows(
                    query,
                    windows.drop_down_height(),
                    windows.drop_down(),
                )
            }
            Mode::Commands(Search::ScrollbackPosition(origin, view)) => {
                command_palette::scrollback_position::rows(
                    query,
                    origin,
                    view,
                    self.position_view(origin),
                )
            }
            Mode::Commands(command_palette::Search::ClosedTabs) => self.closed_tab_rows(query),
            Mode::Commands(Search::RecentAddresses) => self
                .picker
                .as_ref()
                .and_then(|picker| picker.recent_addresses.as_ref().ok())
                .map(|addresses| recent_addresses::rows(addresses, query))
                .unwrap_or_default(),
            Mode::Commands(Search::Alerts) => self.alert_rows(query),
            Mode::Commands(Search::ReviewedDrafts) => {
                let Some(picker) = &self.picker else {
                    return CommandResults::default();
                };
                self.reviewed_draft_rows(&picker.reviewed_drafts, &picker.command_drafts, query)
            }
            Mode::Commands(command_palette::Search::ClosedPanes) => self.closed_pane_rows(query),
            Mode::Commands(command_palette::Search::RunningCommands) => {
                self.running_command_rows(query, fuzzy)
            }
            Mode::Commands(command_palette::Search::CommandHistory) => {
                let options = self
                    .picker
                    .as_ref()
                    .filter(|p| p.mode == mode)
                    .map(|p| p.window_history.options)
                    .unwrap_or_default();
                self.window_command_history_rows(query, options)
            }
            Mode::Commands(command_palette::Search::Profiles(destination)) => {
                if self.profile_error.is_some() {
                    Vec::new()
                } else {
                    let login = self.picker.as_ref().and_then(Picker::profile_login);
                    return command_palette::profile_results(
                        &self.catalog,
                        destination,
                        query,
                        login,
                        self.profile_pane_counts(),
                    );
                }
            }
            Mode::Commands(command_palette::Search::Bookmarks(scope)) => {
                self.bookmark_rows(scope, query)
            }
            Mode::Commands(Search::SftpFolders(origin, scope)) => self
                .picker
                .as_ref()
                .filter(|_| self.sftp_folder_origin(scope) == Some(origin))
                .and_then(|picker| picker.sftp_folders.as_ref()?.as_ref().ok())
                .map(|folders| folders.search_rows(origin, query))
                .unwrap_or_default(),
            Mode::Commands(Search::SavedSftpSearches(origin)) => self
                .picker
                .as_ref()
                .filter(|_| self.sftp_saved_search_origin() == Some(origin))
                .and_then(|picker| picker.saved_sftp_searches.as_ref()?.as_ref().ok())
                .map(|searches| searches.search_rows(origin, query))
                .unwrap_or_default(),
            Mode::Commands(command_palette::Search::SavedManuals) => self
                .picker
                .as_ref()
                .filter(|picker| picker.mode == mode)
                .and_then(|picker| picker.saved_manuals.as_ref()?.as_ref().ok())
                .map(|lookup| lookup.rows(query))
                .unwrap_or_default(),
            Mode::Commands(Search::SavedDiagnostics) => {
                self.saved_diagnostic_rows(query, diagnostics::HistorySearch::Open)
            }
            Mode::Commands(Search::SavedLogBookmarks) => self
                .picker
                .as_ref()
                .filter(|picker| picker.mode == mode)
                .and_then(|picker| picker.saved_log_bookmarks.as_ref()?.as_ref().ok())
                .map(|lookup| lookup.rows(query))
                .unwrap_or_default(),
            Mode::Commands(Search::DeploymentInput(tab, revision, input)) => self
                .saved_diagnostic_rows(
                    query,
                    diagnostics::HistorySearch::Deployment(tab, revision, input),
                ),
            Mode::Commands(Search::CompareDiagnosticHistory) => {
                let baseline = self
                    .picker
                    .as_ref()
                    .filter(|picker| picker.mode == mode)
                    .and_then(|picker| picker.diagnostic_baseline.as_ref());
                let scope = baseline.map_or(
                    diagnostics::HistorySearch::Baseline,
                    diagnostics::HistorySearch::Candidate,
                );
                self.saved_diagnostic_rows(query, scope)
            }
            Mode::Commands(Search::PaneLayouts) => self.saved_layout_rows(query),
            Mode::Commands(command_palette::Search::Workspaces) => self
                .picker
                .as_ref()
                .filter(|picker| picker.mode == mode)
                .map(|picker| picker.workspaces.rows(&self.catalog, query))
                .unwrap_or_default(),
            Mode::Commands(command_palette::Search::SavedCommands(target)) => {
                self.saved_library_rows(target, query)
            }
            Mode::Commands(command_palette::Search::GroupRecent(group)) => {
                self.group_recent_command_rows(group, query, fuzzy)
            }
            Mode::Commands(command_palette::Search::GroupRuns(group)) => {
                self.group_run_rows(group, query, fuzzy)
            }
            Mode::Commands(command_palette::Search::WindowGroupRuns(scope)) => {
                self.window_group_run_rows(scope, query, fuzzy)
            }
            Mode::Commands(Search::Window) => {
                let edited = self
                    .picker
                    .as_ref()
                    .filter(|p| p.query == query)
                    .and_then(|p| p.edited_shortcut);
                return self.command_rows(query, edited);
            }
            _ => return self.command_rows(query, None),
        };
        rows.into()
    }

    pub(super) fn refresh_open_commands(&mut self) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.mode.has_commands()) else {
            return;
        };
        if picker.uses_history_worker() || picker.editing_history() {
            return;
        }
        let commands = self.picker_command_rows(picker.mode, &picker.query);
        let selected = picker
            .commands
            .rows
            .get(picker.selected)
            .and_then(|previous| commands.rows.iter().position(|row| row.id == previous.id))
            .unwrap_or_else(|| picker.selected.min(commands.rows.len().saturating_sub(1)));
        let picker = self.picker.as_mut().unwrap();
        picker.commands = commands;
        picker.selected = selected;
    }

    pub(super) fn toggle_palette_search_help(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = self
            .picker
            .as_mut()
            .filter(|picker| !picker.editing_history() && picker.mode.supports_search_syntax())
        {
            picker.palette_search_help = !picker.palette_search_help;
            picker.profile_details = ProfileDetails::Hidden;
            self.focus_picker_input(0, ctx);
        }
    }

    pub(super) fn toggle_profile_details(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = self.picker.as_mut()
            && matches!(picker.mode, Mode::Commands(Search::Profiles(_)))
        {
            picker.palette_search_help = false;
            picker.profile_details = match picker.profile_details {
                ProfileDetails::Hidden => ProfileDetails::Visible,
                _ => ProfileDetails::Hidden,
            };
            self.focus_picker_input(0, ctx);
        }
    }

    pub(super) fn toggle_picker_fuzzy(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &self.picker {
            let launch = picker.launch.clone();
            self.set_picker_fuzzy(&launch, !picker.fuzzy_search, ctx);
        }
    }

    pub(super) fn set_picker_fuzzy(
        &mut self,
        launch: &Arc<()>,
        enabled: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_mut().filter(|picker| {
            Arc::ptr_eq(&picker.launch, launch)
                && picker.fuzzy_search_label().is_some()
                && picker.fuzzy_search != enabled
        }) else {
            return;
        };
        picker.fuzzy_search = enabled;
        self.refresh_open_commands();
        self.refresh_running_command_output(false);
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn pin_picker_path(
        &mut self,
        offer: Option<(&Arc<()>, &command_palette::CommandId)>,
        ctx: &ComponentContext<Self>,
    ) {
        use command_palette::CommandId::OpenSftpFolder;
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        let Mode::Commands(Search::SftpFolders(origin, scope)) = picker.mode else {
            return;
        };
        let Some(row) = picker.commands.rows.get(picker.selected) else {
            return;
        };
        let OpenSftpFolder(current, source, path) = &row.id else {
            return;
        };
        if *current != origin
            || source.scope() != scope
            || !row.enabled
            || source.pin_action().is_none()
            || offer
                .is_some_and(|(launch, id)| !Arc::ptr_eq(launch, &picker.launch) || *id != row.id)
        {
            return;
        }
        let path = path.clone();
        let source = source.clone();
        let folders = self
            .toggle_sftp_pin(origin, &source, &path)
            .map_err(|error| format!("{error:#}"));
        self.picker.as_mut().unwrap().sftp_folders = Some(folders);
        self.refresh_open_commands();
        let picker = self.picker.as_mut().unwrap();
        if let Some(index) = picker
            .commands
            .rows
            .iter()
            .position(|row| matches!(&row.id, OpenSftpFolder(_, _, file) if *file == path))
        {
            picker.selected = index;
        }
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn toggle_picker_profile_pin(
        &mut self,
        offered: Option<(&Arc<()>, &command_palette::CommandId, bool)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let Some(row) = picker.commands.rows.get(picker.selected) else {
            return;
        };
        let command_palette::CommandId::LaunchProfile(_, name, _) = &row.id else {
            return;
        };
        let pinned = self.catalog.pinned_profiles.contains(name);
        if self.profile_error.is_some()
            || !row.enabled
            || offered.is_some_and(|(launch, id, was_pinned)| {
                !Arc::ptr_eq(launch, &picker.launch) || *id != row.id || pinned != was_pinned
            })
        {
            return;
        }
        let status = match self
            .store
            .set_profile_pin_if_current(name, !pinned, &self.catalog)
        {
            Ok(catalog) => {
                let name = w11term::diagnostic_text::approval_text_preview(name, 60);
                self.catalog = catalog;
                self.header.borrow_mut().take();
                self.bind_folder_shares();
                if pinned {
                    format!("Removed {name} from New Tab favorites")
                } else {
                    format!("Pinned {name} to New Tab")
                }
            }
            Err(_) => {
                self.refresh_profiles();
                "Could not update the New Tab pin. Check the profile and try again.".into()
            }
        };
        if let Some(picker) = &mut self.picker {
            picker.profile_action_status = Some(status);
        }
        self.refresh_open_commands();
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn edit_palette_shortcut(
        &mut self,
        offered: Option<(&Arc<()>, KeyAction)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        let Some(action) = picker.selected_binding() else {
            return;
        };
        if offered.is_some_and(|(launch, expected)| {
            !Arc::ptr_eq(launch, &picker.launch) || action != expected
        }) || !self.can_open_window_dialog()
        {
            return;
        }
        // Editing a binding does not execute the selected command. Its pane or
        // connection may be unavailable and the action can still be remapped.
        self.edit_binding_from_palette(action, picker.query.clone(), ctx);
    }

    pub(super) fn resume_shortcut_search(
        &mut self,
        query: String,
        action: KeyAction,
        ctx: &ComponentContext<Self>,
    ) {
        self.open_command_palette(ctx);
        let Some(picker) = &mut self.picker else {
            return;
        };
        if !query.is_empty() {
            picker.query = query;
            picker.edited_shortcut = Some(action);
            self.refresh_open_commands();
        }
        let picker = self.picker.as_mut().unwrap();
        if let Some(index) =
            (0..picker.commands.rows.len()).find(|&i| picker.commands.binding_at(i) == Some(action))
        {
            picker.selected = index;
            if !picker.commands.outside_search {
                picker.edited_shortcut = None;
            }
        } else {
            // A changed pane or availability filter may have removed the action.
            // Never arm a replacement command for Enter.
            self.close_picker(ctx);
        }
    }

    pub(super) fn move_palette_pin(
        &mut self,
        up: bool,
        offered: Option<(&Arc<()>, &[w11term::palette_pins::Entry; 2])>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_ref()
            .filter(|p| p.mode == Mode::Commands(Search::Window) && p.saved_values.is_none())
        else {
            return;
        };
        let Some(pair) =
            self.pinned_palette_actions
                .move_pair(&picker.commands, picker.selected, up)
        else {
            return;
        };
        if offered
            .is_some_and(|(launch, shown)| !Arc::ptr_eq(launch, &picker.launch) || *shown != pair)
        {
            return;
        }
        self.pinned_palette_actions.swap(&pair);
        self.refresh_open_commands();
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn toggle_palette_pin(
        &mut self,
        launch: Option<&Arc<()>>,
        ctx: &ComponentContext<Self>,
    ) {
        if launch.is_none()
            && self.picker.as_ref().is_some_and(|picker| {
                matches!(picker.mode, Mode::Commands(Search::SftpFolders(..)))
            })
        {
            return self.pin_picker_path(None, ctx);
        }
        let Some(picker) = self.picker.as_ref().filter(|picker| {
            picker.mode == Mode::Commands(command_palette::Search::Window)
                && launch.is_none_or(|launch| Arc::ptr_eq(&picker.launch, launch))
        }) else {
            return;
        };
        if let Some(row) = picker.commands.rows.get(picker.selected) {
            self.pinned_palette_actions.toggle(row);
            self.refresh_open_commands();
            self.focus_picker_input(0, ctx);
        }
    }

    pub(super) fn set_palette_available(
        &mut self,
        launch: Option<&Arc<()>>,
        enabled: bool,
        ctx: &ComponentContext<Self>,
    ) {
        if self.palette_available_only != enabled
            && self.picker.as_ref().is_some_and(|picker| {
                picker.mode == Mode::Commands(Search::Window)
                    && launch.is_none_or(|launch| Arc::ptr_eq(&picker.launch, launch))
            })
        {
            self.palette_available_only = enabled;
            self.picker.as_mut().unwrap().edited_shortcut = None;
            self.refresh_open_commands();
            self.focus_picker_input(0, ctx);
        }
    }

    pub(super) fn choose_command(
        &mut self,
        id: command_palette::CommandId,
        action: CommandAction,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &self.picker else { return };
        if picker.saved_values.is_some()
            || picker.editing_history()
            || !picker.mode.supports_action(action)
            || !picker.mode.has_commands()
            || !picker.commands.rows.iter().any(|r| r.id == id && r.enabled)
        {
            return;
        }
        // A profile, pane, selection, or remote connection can change while the palette is open.
        if matches!(picker.mode, Mode::Commands(search) if search.is_profiles()) {
            // A route or key can change on disk without changing the row's name or address.
            let previewed = match &id {
                command_palette::CommandId::LaunchProfile(_, name, _)
                    if action == CommandAction::Run
                        && !matches!(picker.profile_details, ProfileDetails::Hidden) =>
                {
                    Some((name, self.catalog.source(name)))
                }
                _ => None,
            };
            self.refresh_profiles();
            if let Some((name, source)) = previewed
                && source != self.catalog.source(name)
            {
                if let Some(picker) = &mut self.picker {
                    picker.profile_details = ProfileDetails::Changed(name.clone());
                }
                self.refresh_open_commands();
                self.focus_picker_input(0, ctx);
                return;
            }
        } else if picker.mode == Mode::Commands(Search::RecentAddresses) {
            self.reload_recent_addresses();
        }
        let Some(picker) = &self.picker else { return };
        if picker.uses_history_worker() {
            if let command_palette::CommandId::OpenWindowCommand(target, _) = &id
                && picker
                    .commands
                    .rows
                    .iter()
                    .any(|row| row.enabled && row.id == id)
                && self.history_result_available(*target)
            {
                self.run_palette_command(id, action, ctx);
            } else {
                self.search_window_history(None, ctx);
            }
            return;
        }
        let commands = self.picker_command_rows(picker.mode, &picker.query);
        if let CommandAction::FocusTabMatch(group) = action {
            let command_palette::CommandId::FocusWindow(window) = id else {
                return;
            };
            // A background tab can be renamed, moved, or replaced while the
            // same window row remains highlighted. Never substitute a new hit.
            if picker.commands.match_offer(picker.selected) == Some((&id, action))
                && commands.window_matches.get(&window) == Some(&group)
            {
                self.close_picker(ctx);
                self.request_window_tab(window, group, ctx);
            } else {
                self.refresh_open_commands();
                self.focus_picker_input(0, ctx);
            }
            return;
        }
        if let CommandAction::FocusPaneMatch(pane) = action {
            let command_palette::CommandId::FocusTab(window, group) = id else {
                return;
            };
            // Recheck both the highlighted tab and the winning pane. A new
            // folder report can change the match without changing the tab ID.
            if picker.commands.split_offer(picker.selected) == Some((&id, pane))
                && commands.preview_pane(&id) == Some(pane)
            {
                self.focus_matching_pane(window, group, pane, ctx);
            } else {
                self.refresh_open_commands();
                self.focus_picker_input(0, ctx);
            }
            return;
        }
        if let Some(row) = commands.rows.iter().find(|row| row.id == id && row.enabled) {
            if action == CommandAction::FillSavedCommand {
                return self.start_saved_command_values(row, ctx);
            }
            if action == CommandAction::ComposeSavedCommand {
                if let Some((target @ command_palette::SavedCommandTarget::Pane(Some(_)), entry)) =
                    row.saved_command()
                    && command_template::Form::parse(&entry.text).is_none()
                {
                    self.compose_palette_command(target, entry, entry.text.clone(), ctx);
                }
                return;
            }
            if action == CommandAction::ReviewSavedCommand {
                if let Some((target, entry)) = row.saved_command() {
                    self.review_palette_command(target, entry, entry.text.clone(), ctx);
                }
                return;
            }
            if matches!(
                action,
                CommandAction::CopyAlert
                    | CommandAction::ToggleAlertRead
                    | CommandAction::ViewAlertCommand
            ) {
                // A delayed button click must never act on the replacement at the same index.
                if let command_palette::CommandId::FocusAlert(arrival, target) = id
                    && picker
                        .commands
                        .rows
                        .get(picker.selected)
                        .is_some_and(|current| current.id == id)
                {
                    if action == CommandAction::ViewAlertCommand {
                        if let w11term::events::NoticeTarget::Pane { pane, .. } = target
                            && let Some(origin) = self.tabs.active_id()
                            && let Some(link) = self.inbox.arrival_command(arrival, target)
                        {
                            let saved = attention::HistoryReturn::Search {
                                origin,
                                arrival,
                                target,
                                query: picker.query.clone(),
                                preview: picker.alert_output,
                            };
                            if self.open_alert_history(pane, link, saved, ctx) {
                                return;
                            }
                        }
                    } else if action == CommandAction::CopyAlert {
                        self.copy_alert_message(arrival, target);
                    } else if self.inbox.toggle_arrival_unread(arrival, target) {
                        self.refresh_open_commands();
                    }
                }
                self.focus_picker_input(0, ctx);
                return;
            }
            if let command_palette::CommandId::OpenSftpFolder(origin, source, path) = &row.id
                && action != CommandAction::Run
            {
                if picker
                    .commands
                    .rows
                    .get(picker.selected)
                    .is_none_or(|selected| selected.id != id)
                {
                    return;
                }
                let result = match action {
                    CommandAction::FolderShell(destination) => {
                        self.open_sftp_picker_shell(*origin, source, path, destination, ctx)
                    }
                    CommandAction::CopySftpPath => {
                        let valid = self.check_sftp_picker_path(*origin, source, path);
                        if valid.is_ok() {
                            if let Err(error) = w11term::clipboard::write(path) {
                                self.window_error =
                                    Some(format!("Could not copy the remote path. {error:#}"));
                            }
                            self.focus_picker_input(0, ctx);
                        }
                        valid
                    }
                    CommandAction::Browse
                    | CommandAction::FollowLog
                    | CommandAction::ResumeFile => {
                        return self.run_palette_command(id, action, ctx);
                    }
                    _ => return,
                };
                if let Err(error) = result
                    && let Some(picker) = &mut self.picker
                {
                    picker.sftp_folders = Some(Err(format!("{error:#}")));
                    self.refresh_open_commands();
                    self.focus_picker_input(0, ctx);
                }
                return;
            }
            if action == CommandAction::MatchingProfiles {
                self.browse_recent_profiles(id, ctx);
                return;
            }
            if action == CommandAction::CopyProfileAddress {
                if picker
                    .commands
                    .rows
                    .get(picker.selected)
                    .is_some_and(|r| r.id == id)
                    && let Some(address) = row.profile_address(&self.catalog)
                {
                    self.write_ssh_address(address);
                }
                self.focus_picker_input(0, ctx);
                return;
            }
            if action == CommandAction::Browse {
                if let command_palette::CommandId::FocusWindow(window) = id {
                    let preview = commands.window_matches.get(&window).copied();
                    if preview != picker.commands.window_matches.get(&window).copied() {
                        self.refresh_open_commands();
                        self.focus_picker_input(0, ctx);
                        return;
                    }
                    self.show_window_tabs(window, preview, ctx);
                } else {
                    let address = commands.draft_address(&id);
                    if address != picker.commands.draft_address(&id) {
                        self.refresh_open_commands();
                        self.focus_picker_input(0, ctx);
                        return;
                    }
                    let preview = commands.preview_pane(&id);
                    self.show_open_panes(id, &row.label, preview, address, ctx);
                }
                return;
            }
            if action == CommandAction::EditProfile {
                // Match the exact offered destination against the refreshed catalog
                // before opening the editor, just as we do for a normal launch.
                if let command_palette::CommandId::ReviewRecentAddress(destination, _) = id {
                    self.close_picker(ctx);
                    match quick_connect::Draft::default().profile_for(&destination) {
                        Ok(profile) => self.open_profile_draft(profile, ctx),
                        Err(error) => self.window_error = Some(format!("{error:#}")),
                    }
                } else if let command_palette::CommandId::LaunchProfile(_, name, address) = id {
                    self.close_picker(ctx);
                    if address.is_some() {
                        self.edit_profile(name, ctx);
                    } else {
                        self.local_profile_action(local_profile::Action::Open(Some(name)), ctx);
                    }
                }
                return;
            }
            if picker.mode == Mode::Commands(command_palette::Search::Window) {
                self.recent_palette_actions.record(row);
            }
            self.run_palette_command(id, action, ctx);
        } else if let Some(picker) = &mut self.picker {
            picker.commands = commands;
            picker.move_by(0);
            if matches!(
                picker.mode,
                Mode::Commands(Search::Profiles(_) | Search::RecentAddresses)
            ) {
                self.focus_picker_input(0, ctx);
            }
        }
    }

    pub(super) fn open_picker(&mut self, query: &str, ctx: &ComponentContext<Self>) {
        self.start_picker_from(Mode::Focus, None, None, query, ctx);
    }

    pub(super) fn open_roster_picker(&mut self, group: TabId, ctx: &ComponentContext<Self>) {
        if self.host_group_command_target() == Some(group) {
            self.start_picker(Mode::HostRoster(group), ctx);
        }
    }

    pub(super) fn refresh_roster_picker(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = self
            .picker
            .as_ref()
            .filter(|picker| matches!(picker.mode, Mode::HostRoster(_)))
        else {
            return;
        };
        let matches = self.picker_choices(picker.mode, &picker.query);
        self.picker.as_mut().unwrap().replace_matches(matches);
        self.sync_picker_preview(ctx);
    }

    pub(super) fn open_picker_from_menu(
        &mut self,
        shortcut: Shortcut,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        self.update(Message::Shortcut(shortcut), ctx);
        self.restore_picker_focus_after_menu(ctx);
    }

    fn restore_picker_focus_after_menu(&self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &self.picker {
            let launch = picker.launch.clone();
            // WinUI's MenuFlyout restores focus to its owner when it closes.
            // Give the new editor a second chance after the close animation.
            ctx.spawn_background(move |_| {
                std::thread::sleep(Duration::from_millis(200));
                Message::PickerFocusAfterMenu(launch)
            });
        }
    }

    pub(super) fn focus_picker_after_menu(&self, launch: &Arc<()>) {
        if let Some(picker) = self.picker.as_ref().filter(|picker| {
            Arc::ptr_eq(&picker.launch, launch)
                && picker.placement().is_none()
                && (picker.query.is_empty() || picker.text.seeded)
                && !picker.text.revealing
        }) {
            let _ = picker.input.request_focus();
        }
    }

    pub(super) fn find_hint_in_all_panes(&mut self, query: String, ctx: &ComponentContext<Self>) {
        self.start_picker(Mode::Text, ctx);
        self.edit_text_query(query, ctx);
        if let Some(picker) = &mut self.picker {
            picker.text.seeded = true;
        }
    }

    pub(super) fn open_text_picker(&mut self, ctx: &ComponentContext<Self>) {
        if self.picker.is_some()
            || self.request_copy_mode_find(keyboard_copy::FindTarget::AllPanes, ctx)
        {
            return;
        }
        self.show_text_picker(self.find_selection(), ctx);
    }

    pub(super) fn show_text_picker(
        &mut self,
        selection: Option<w11term::interaction::FindSelection>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        if matches!(self.tabs.active().map(|t| &t.page), Some(Page::Terminal(live)) if live.device_busy || live.session.prompts.current().is_some())
        {
            self.keyboard.set_picker(None);
            return;
        }
        self.start_picker(Mode::Text, ctx);
        if let Some(picker) = &mut self.picker
            && let Some(Page::Terminal(live)) = self.tabs.active().map(|tab| &tab.page)
            && live.find_available()
            && let Some(query) = picker.text.inherit_open_find(&live.find)
        {
            self.edit_text_query(query, ctx);
            // A menu can return focus to its owner after the picker mounts.
            // Retry only while the initial text has not been edited.
            self.picker.as_mut().unwrap().text.seeded = true;
        } else if let Some(selection) = selection {
            self.seed_text_picker_from_selection(selection, ctx);
        }
    }

    pub(super) fn open_move_picker(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(source) = self.move_source() {
            self.start_picker(Mode::Destination { source }, ctx);
        } else if self.picker.is_none() {
            self.keyboard.set_picker(None);
        }
    }

    pub(super) fn move_source(&self) -> Option<TabId> {
        let id = self.tabs.active_id()?;
        let Page::Terminal(live) = &self.tabs.get(id)?.page else {
            return None;
        };
        (live.prompt_id.is_none() && live.session.prompts.current().is_none()).then_some(id)
    }

    fn start_picker(&mut self, mode: Mode, ctx: &ComponentContext<Self>) {
        self.start_picker_from(mode, None, None, "", ctx);
    }

    pub(super) fn browse_quick_connect_panes(
        &mut self,
        address: String,
        ctx: &ComponentContext<Self>,
    ) {
        let scope = open_panes::Scope::quick_connect(address);
        self.start_picker_from(Mode::Focus, None, Some(scope), "", ctx);
    }

    fn start_picker_from(
        &mut self,
        mode: Mode,
        previous: Option<WindowHistoryReturn>,
        open_panes: Option<open_panes::Scope>,
        initial_query: &str,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        // Claim keyboard focus before dismissing copy mode. Otherwise an
        // SSH app tracking focus sees a brief return to the terminal.
        self.set_picker_stage(mode);
        self.close_copy_mode();
        self.close_hints();
        if self.switcher.is_some() {
            self.finish_switcher(false, ctx);
        }
        if mode == Mode::Commands(command_palette::Search::Window) {
            self.pinned_palette_actions.reload();
        }
        let (matches, commands) = if previous.is_some() {
            (vec![], CommandResults::default())
        } else if mode.has_commands() {
            if matches!(
                mode,
                Mode::Commands(
                    command_palette::Search::Window
                        | command_palette::Search::Profiles(_)
                        | command_palette::Search::Workspaces
                )
            ) {
                self.refresh_profiles();
            }
            if matches!(
                mode,
                Mode::Commands(
                    command_palette::Search::Window | command_palette::Search::SavedCommands(_)
                )
            ) {
                self.reload_saved_commands();
            }
            if mode == Mode::Commands(Search::Window) {
                self.reload_palette_check_sets();
            }
            (vec![], self.picker_command_rows(mode, initial_query))
        } else if matches!(
            mode,
            Mode::Text | Mode::Counts | Mode::SavedFind | Mode::Compose(_)
        ) {
            (vec![], CommandResults::default())
        } else {
            let matches = self.filtered_pane_choices(mode, initial_query, open_panes.as_ref());
            (matches, CommandResults::default())
        };
        let active = self.tabs.active().and_then(AppTab::pane_id);
        let selected_tab = (mode == Mode::Commands(command_palette::Search::Tabs))
            .then(|| self.tabs.active_group_id())
            .flatten()
            .and_then(|group| {
                commands.rows.iter().position(|row| {
                    row.id == command_palette::CommandId::FocusTab(self.registry.window_id(), group)
                })
            });
        let selected = selected_tab
            .or_else(|| commands.rows.iter().position(|row| matches!(row.id, command_palette::CommandId::PlaceTab(choice) if choice.from == choice.to)))
            .or_else(|| matches.iter().position(|row| Some(row.pane) == active))
            .unwrap_or(0);
        let launch = Arc::new(());
        if let Some(scope) = mode.window_search() {
            self.watch_window_search(scope, &launch);
        }
        let running_timer = if mode == Mode::Commands(command_palette::Search::RunningCommands) {
            let sender = ctx.sender();
            let launch = launch.clone();
            crate::ui_timer::RetryTimer::with_next_delay(1000, move || {
                sender.send(Message::RunningCommandsTick(launch.clone()));
                1000
            })
            .ok()
        } else {
            None
        };
        self.picker = Some(Picker {
            mode,
            launch,
            input: ElementRef::new(),
            default_side: ElementRef::new(),
            query: initial_query.to_owned(),
            batch: reconnect::Batch::new(mode, &matches),
            reconnect_report: self.reconnect_report(mode, initial_query),
            matches,
            open_panes,
            open_tabs: None,
            profile_login: None,
            recent_return: None,
            reviewed_drafts: Vec::new(),
            command_drafts: Vec::new(),
            recent_addresses: Ok(Vec::new()),
            commands,
            edited_shortcut: None,
            palette_pin: std::cell::OnceCell::new(),
            palette_search_help: false,
            profile_details: ProfileDetails::Hidden,
            profile_action_status: None,
            bookmarks: bookmarks::State::default(),
            sftp_folders: None,
            saved_sftp_searches: None,
            saved_manuals: None,
            saved_log_bookmarks: None,
            diagnostic_baseline: None,
            saved_values: None,
            draft_save: compose::Save::default(),
            workspaces: workspace_search::State::default(),
            saved_layouts: saved_layouts::State::default(),
            text: text_search::Results::default(),
            counts: None,
            saved_find: None,
            window_history: window_history::Search::new(self, mode, previous.as_ref()),
            selected,
            preview: None,
            fuzzy_search: false,
            running_output: None,
            alert_output: false,
            running_copy: None,
            running_interrupt: Default::default(),
            _scope_timer: None,
            _running_timer: running_timer,
        });
        if let Some(previous) = previous {
            let picker = self.picker.as_mut().unwrap();
            picker.query = previous.query;
            picker.window_history.options = previous.options;
            self.search_window_history(Some(previous.selection), ctx);
        }
        self.sync_picker_preview(ctx);
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn resume_text_picker(&mut self, prior: TextReturn, ctx: &ComponentContext<Self>) {
        if self.picker.is_some()
            || self.switcher.is_some()
            || self.tabs.active_id() != prior.active
            || self.paste_origin() != prior.origin
            || !self.can_open_window_dialog()
            || matches!(self.tabs.active().map(|tab| &tab.page), Some(Page::Terminal(tab)) if !tab.find_available())
        {
            return;
        }
        self.picker = Some(prior.picker);
        self.set_picker_stage(Mode::Text);
        self.focus_picker_input(0, ctx);
        self.announce_text_selection();
    }

    fn set_picker_stage(&self, mode: Mode) {
        self.keyboard.set_picker(Some(match mode {
            Mode::Commands(command_palette::Search::Window) => PickerStage::Palette,
            Mode::Commands(Search::SavedCommands(_)) => PickerStage::SavedCommands,
            Mode::Commands(Search::Bookmarks(_)) => PickerStage::Bookmarks,
            Mode::Commands(Search::SftpFolders(_, SftpFolderScope::RecentFiles)) => {
                PickerStage::RecentSftpFiles
            }
            Mode::Commands(Search::SftpFolders(_, SftpFolderScope::RecentLogs)) => {
                PickerStage::RecentSftpLogs
            }
            Mode::Commands(Search::SftpFolders(
                _,
                SftpFolderScope::Bookmarks | SftpFolderScope::Visited,
            )) => PickerStage::SftpFolders,
            Mode::Focus => PickerStage::PaneSearch,
            Mode::Destination { .. } | Mode::HostRoster(_) => PickerStage::PaneDestination,
            Mode::Commands(Search::ClosedTabs | Search::ClosedPanes) => PickerStage::ClosedHistory,
            Mode::Commands(Search::Profiles(_) | Search::RecentAddresses) => PickerStage::Profiles,
            Mode::Commands(Search::Windows | Search::Tabs) => PickerStage::WindowsOrTabs,
            Mode::Commands(Search::Alerts) => PickerStage::Alerts,
            Mode::Commands(command_palette::Search::CommandHistory) => PickerStage::CommandHistory,
            Mode::Commands(command_palette::Search::RunningCommands) => {
                PickerStage::RunningCommands
            }
            Mode::Commands(search) if search.fuzzy_search_label().is_some() => {
                PickerStage::FuzzyCommands
            }
            _ if mode.supports_search_syntax() => PickerStage::SearchSyntax,
            Mode::Commands(_) => PickerStage::Commands,
            Mode::SavedFind => PickerStage::SavedFind,
            Mode::Compose(_) => PickerStage::ComposeCommand,
            Mode::Text => PickerStage::TextSearch,
            Mode::Counts => PickerStage::MatchCounts,
            Mode::Placement { .. } => PickerStage::Placement,
        }));
    }

    pub(super) fn restore_alert_search(
        &mut self,
        arrival: u64,
        target: w11term::events::NoticeTarget,
        query: String,
        preview: bool,
        ctx: &ComponentContext<Self>,
    ) {
        self.open_alert_search(ctx);
        self.filter_picker(query, ctx);
        if let Some(picker) = &mut self.picker
            && let Some(index) =
                picker.commands.rows.iter().position(|row| {
                    row.id == command_palette::CommandId::FocusAlert(arrival, target)
                })
        {
            picker.selected = index;
            picker.alert_output = preview;
        }
    }

    pub(super) fn toggle_alert_output(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = self
            .picker
            .as_ref()
            .filter(|p| p.mode == Mode::Commands(Search::Alerts))
        else {
            return;
        };
        if !picker.alert_output
            && picker
                .commands
                .rows
                .get(picker.selected)
                .and_then(|row| self.alert_command(&row.id))
                .is_none()
        {
            return;
        }
        let picker = self.picker.as_mut().unwrap();
        picker.alert_output = !picker.alert_output;
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn focus_picker_input(&self, attempt: u8, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        let sender = ctx.sender();
        let retry = move |result: Result<bool, FocusError>| {
            if !result.unwrap_or(false) && attempt < 4 {
                sender.send(Message::PickerFocus(attempt + 1));
            }
        };
        let queued = if let Some(editor) = &picker.saved_values {
            editor.focus(retry)
        } else if picker.placement().is_some() {
            picker.default_side.request_focus_result(retry)
        } else {
            picker.input.request_focus_result(retry)
        };
        if !queued && attempt < 4 {
            ctx.spawn_background(move |_| {
                std::thread::sleep(Duration::from_millis(20));
                Message::PickerFocus(attempt + 1)
            });
        }
    }

    pub(super) fn filter_picker(&mut self, query: String, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        if picker.saved_values.is_some()
            || picker.composing()
            || picker.editing_bookmark()
            || picker.editing_history()
            || picker.placement().is_some()
            || picker.query == query
            || picker.mode == Mode::Text
            || picker.mode == Mode::Counts
            || picker.mode == Mode::SavedFind
        {
            return;
        }
        if picker.mode == Mode::Commands(command_palette::Search::CommandHistory) {
            self.picker.as_mut().unwrap().query = query;
            self.search_window_history(None, ctx);
            return;
        }
        let timer = self.watch_picker_scope(picker.mode, &query, ctx);
        if picker.mode.has_commands() {
            let rows = self.picker_command_rows(picker.mode, &query);
            let picker = self.picker.as_mut().unwrap();
            picker._scope_timer = timer;
            if matches!(
                picker.mode,
                Mode::Commands(command_palette::Search::Bookmarks(_))
            ) {
                picker.bookmarks.reset_copy();
            }
            picker.commands = rows;
            picker.query = query;
            picker.edited_shortcut = None;
            picker.profile_action_status = None;
            picker.selected = 0;
            self.refresh_running_command_output(false);
            return;
        }
        let matches = self.filtered_pane_choices(picker.mode, &query, picker.open_panes.as_ref());
        let report = self.reconnect_report(picker.mode, &query);
        if let Some(picker) = &mut self.picker {
            picker._scope_timer = timer;
            picker.query = query;
            picker.batch = reconnect::Batch::new(picker.mode, &matches);
            picker.reconnect_report = report;
            picker.matches = matches;
            picker.selected = 0;
        }
        self.sync_picker_preview(ctx);
    }

    pub(super) fn hover_picker(&mut self, pane: u64, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &mut self.picker
            && picker.placement().is_none()
            && let Some(index) = picker.matches.iter().position(|row| row.pane == pane)
            && index != picker.selected
        {
            picker.selected = index;
            self.sync_picker_preview(ctx);
        }
    }

    pub(super) fn refresh_picker_font(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = &mut self.picker {
            picker.preview = None;
            self.sync_picker_preview(ctx);
        }
    }

    pub(super) fn sync_picker_preview(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        if picker.placement().is_some() {
            return;
        }
        let selected = picker.matches.get(picker.selected).and_then(|row| {
            let source = if let Some(window) = row.window {
                self.sibling_pane_preview(window, row.pane)?
            } else {
                let Page::Terminal(live) = &self.tabs.get(self.tab_for_pane(row.pane)?)?.page
                else {
                    return None;
                };
                PreviewSource::from_live(live)
            };
            Some((row.pane, source))
        });
        if selected
            .as_ref()
            .map(|(pane, source)| (*pane, source.font_size, source.blocked))
            == picker.preview.as_ref().map(|preview| {
                (
                    preview.pane,
                    preview.source.font_size,
                    preview.source.blocked,
                )
            })
        {
            return;
        }
        let preview = selected
            .map(|(pane, source)| Preview::new(pane, source, &self.appearance.read().unwrap()));
        self.picker.as_mut().unwrap().preview = preview;
        self.watch_picker_preview(ctx);
    }

    pub(super) fn watch_picker_preview(&mut self, ctx: &ComponentContext<Self>) -> bool {
        self.picker
            .as_mut()
            .and_then(|picker| picker.preview.as_mut())
            .is_none_or(|p| p.watch(ctx))
    }

    pub(super) fn picker_frame(
        &mut self,
        pane: u64,
        generation: u64,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(preview) = self
            .picker
            .as_mut()
            .and_then(|picker| picker.preview.as_mut())
        {
            preview.refresh(pane, generation, ctx);
        }
    }

    pub(super) fn accept_tab_match(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        if !matches!(picker.mode, Mode::Commands(Search::Tabs | Search::Windows)) {
            return;
        }
        let action = picker
            .commands
            .match_offer(picker.selected)
            .map_or(CommandAction::Run, |(_, action)| action);
        self.accept_picker(action, ctx);
    }

    // Both completed and running commands return to their picker only after
    // the user has retraced any nested folders in this visit.
    fn reveal_picker_directory(
        &mut self,
        pane: u64,
        generation: u64,
        tab: TabId,
        path: String,
        visit: file_drawer::CommandVisit,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_picker(ctx);
        if !self.tabs.select(tab) {
            return;
        }
        if self.files_from_health(pane, Some(generation)) {
            self.close_health();
        }
        self.file_action(FileAction::Reveal(pane, generation, path, None), ctx);
        if let Some(Page::Terminal(live)) = self.tabs.get_mut(tab).map(|tab| &mut tab.page)
            && live.files.open
            && live.session.ssh_connection_generation() == Some(generation)
        {
            live.files.begin_directory_visit(visit);
        }
        self.sync_selection(ctx);
        self.activate(ctx);
    }

    pub(super) fn accept_picker(&mut self, action: CommandAction, ctx: &ComponentContext<Self>) {
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.editing_bookmark() || p.editing_history())
        {
            return;
        }
        if self
            .picker
            .as_ref()
            .is_none_or(|p| !p.mode.supports_action(action))
        {
            return;
        }
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.mode == Mode::SavedFind)
        {
            self.accept_saved_find(false, ctx);
            return;
        }
        if let Some(picker) = &self.picker
            && picker.mode == Mode::Counts
        {
            self.use_count_value(None, false, ctx);
            return;
        }
        if let Some(picker) = &self.picker
            && picker.mode == Mode::Text
        {
            if let Some(action) = picker.text_choice() {
                self.pane_text_action(action, ctx);
            }
            return;
        }
        if let Some(picker) = &self.picker
            && picker.mode.has_commands()
        {
            if let Some(row) = picker.commands.rows.get(picker.selected) {
                self.choose_command(row.id.clone(), action, ctx);
            }
            return;
        }
        if let Some(pane) = self
            .picker
            .as_ref()
            .and_then(|picker| picker.matches.get(picker.selected))
            .map(|row| row.pane)
        {
            self.choose_picker_pane(pane, ctx);
        }
    }

    pub(super) fn reopen_separately(&mut self, item: ClosedItem, ctx: &ComponentContext<Self>) {
        if self.picker.as_ref().and_then(Picker::selected_closed_item) != Some(item) {
            return;
        }
        self.close_picker(ctx);
        match item {
            ClosedItem::Tab(group) => self.reopen_closed_tab_in_window(group, ctx),
            ClosedItem::Pane(id) => self.reopen_closed_pane(id, true, ctx),
        }
    }

    pub(super) fn forget_closed_item(&mut self, item: ClosedItem, ctx: &ComponentContext<Self>) {
        // A click can arrive after the selection changed or a window launch started.
        if self.picker.as_ref().and_then(Picker::selected_closed_item) != Some(item) {
            return;
        }
        match item {
            ClosedItem::Tab(group) => self
                .closed_tabs
                .retain(|tab| tab.group != group || tab.is_opening()),
            ClosedItem::Pane(id) => self.closed_panes.retain(|pane| pane.id != id),
        }
        self.header.borrow_mut().take();
        self.refresh_open_commands();
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn copy_tab_address(
        &mut self,
        offered: Option<command_palette::TabAddress>,
        ctx: &ComponentContext<Self>,
    ) {
        let selection = |picker: &Picker| {
            if picker.mode != Mode::Commands(Search::Tabs) {
                return None;
            }
            picker.commands.tab_address(picker.selected)
        };
        let Some(target) = self.picker.as_ref().and_then(selection) else {
            return;
        };
        if self.clipboard.is_open() || offered.as_ref().is_some_and(|old| old != &target) {
            return;
        }
        // A fresh folder report can move the match to another split in
        // the same tab. A draft can also change in another window.
        self.refresh_open_commands();
        if self.picker.as_ref().and_then(selection).as_ref() == Some(&target) {
            self.write_ssh_address(&target.address);
        }
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn copy_picker_address(
        &mut self,
        offered: Option<(u64, String)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((pane, address)) = self.picker.as_ref().and_then(Picker::selected_address) else {
            return;
        };
        if self.clipboard.is_open()
            || offered.is_some_and(|(id, text)| id != pane || text != address)
        {
            return;
        }
        // Refresh against the live filter. If a result disappeared the same
        // list index can now identify an entirely different SSH destination.
        let address = address.to_owned();
        if matches!(
            self.picker.as_ref().map(|p| p.mode),
            Some(Mode::HostRoster(_))
        ) {
            self.refresh_roster_picker(ctx);
        } else {
            self.refresh_window_pane_search(ctx);
        }
        if self.picker.as_ref().and_then(Picker::selected_address) == Some((pane, address.as_str()))
        {
            self.write_ssh_address(&address);
        }
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn choose_picker_pane(&mut self, pane: u64, ctx: &ComponentContext<Self>) {
        // Background panes can reconnect or change folders while the picker is open.
        if self.picker.as_ref().is_some_and(|picker| {
            picker.open_panes.is_some()
                || PaneQuery::uses_live_filters(picker.mode, &picker.query)
                || PaneQuery::uses_activity(picker.mode, &picker.query)
                || picker
                    .matches
                    .iter()
                    .any(|row| row.pane == pane && row.directory.is_some())
        }) {
            self.refresh_window_pane_search(ctx);
        }
        if let Some(Mode::HostRoster(group)) = self.picker.as_ref().map(|picker| picker.mode)
            && !self
                .roster_picker_hosts(group)
                .iter()
                .any(|(id, _)| *id == pane)
        {
            self.refresh_roster_picker(ctx);
            return;
        }
        let id = self.tab_for_pane(pane);
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some(index) = picker.matches.iter().position(|row| row.pane == pane) else {
            return;
        };
        if picker.placement().is_some() {
            return;
        }
        let choice = &picker.matches[index];
        let target = if let Some(window) = choice.window {
            Some(PlacementTarget::Sibling(PaneDestination {
                window,
                group: choice.group,
                pane,
            }))
        } else {
            id.map(PlacementTarget::Local)
        };
        let Some(target) = target else {
            // A pane can close while its previously rendered result is being chosen.
            picker.matches.retain(|row| row.pane != pane);
            picker.move_by(0);
            self.sync_picker_preview(ctx);
            return;
        };
        if let Mode::Destination { source } = picker.mode {
            if self.tabs.active_id() != Some(source)
                || matches!(target, PlacementTarget::Local(id) if self.tabs.group_id(source) == self.tabs.group_id(id))
            {
                self.close_picker(ctx);
                return;
            }
            picker.selected = index;
            picker.mode = Mode::Placement { source, target };
            picker._scope_timer = None;
            picker.preview = None;
            self.keyboard.set_picker_placement();
            self.focus_picker_input(0, ctx);
            return;
        }
        match target {
            PlacementTarget::Sibling(PaneDestination { window, group, .. }) => {
                self.focus_matching_pane(window, group, pane, ctx);
            }
            PlacementTarget::Local(id) => self.focus_picker_leaf(id, ctx),
        }
    }

    fn focus_matching_pane(
        &mut self,
        window: u64,
        group: TabId,
        pane: u64,
        ctx: &ComponentContext<Self>,
    ) {
        if window != self.registry.window_id() {
            self.close_picker(ctx);
            self.request_window_result(window, SearchTarget::Pane { group, pane });
        } else if let Some(id) = self.tab_for_pane(pane)
            && self.tabs.group_id(id) == Some(group)
        {
            self.focus_picker_leaf(id, ctx);
        } else {
            self.refresh_open_commands();
            self.focus_picker_input(0, ctx);
        }
    }

    fn focus_picker_leaf(&mut self, id: TabId, ctx: &ComponentContext<Self>) {
        self.tabs.select(id);
        if matches!(self.tabs.get(id), Some(AppTab { page: Page::Terminal(live), .. }) if live.find.open)
        {
            self.find(true, None, ctx);
        }
        self.sync_selection(ctx);
        if self.picker.is_some() {
            self.close_picker(ctx);
        } else {
            // Resume draft can come directly from a close dialog. Update
            // the active input target before placing Compose over the pane.
            self.activate(ctx);
        }
    }

    pub(super) fn place_pane(
        &mut self,
        source: TabId,
        target: PlacementTarget,
        side: Direction,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.as_ref().and_then(Picker::placement) != Some((source, target)) {
            return;
        }
        let target = match target {
            PlacementTarget::Local(target) => target,
            PlacementTarget::Sibling(target) => {
                self.close_picker(ctx);
                self.move_pane_to_window(source, Some((target, side)), ctx);
                return;
            }
        };
        let source_was_single = matches!(
            self.tabs.active_layout(),
            Some(w11term::pane_layout::Layout::Leaf(_))
        );
        let old_group = self.tabs.group_id(source);
        if self.move_source() == Some(source)
            && self.tabs.get(target).and_then(AppTab::pane_id).is_some()
            && self.tabs.move_to_existing_tab(source, target, side)
        {
            if source_was_single {
                self.mru_groups.retain(|g| Some(*g) != old_group);
            }
            self.sync_selection(ctx);
        }
        self.close_picker(ctx);
    }

    pub(super) fn cancel_picker(&mut self, ctx: &ComponentContext<Self>) {
        if self.picker.as_ref().is_some_and(Picker::editing_history) {
            self.finish_command_edit(false, ctx);
            return;
        }
        if self.cancel_saved_find(ctx) {
            return;
        }
        if self.picker.is_none() {
            return;
        }
        if let Some(picker) = &mut self.picker
            && picker.saved_values.take().is_some()
        {
            let mode = picker.mode;
            self.set_picker_stage(mode);
            self.focus_picker_input(0, ctx);
        } else if self.cancel_running_interrupt_review() {
            self.focus_picker_input(0, ctx);
        } else if !self.close_text_context(ctx)
            && !self.return_from_match_list(ctx)
            && !self.return_from_pane_search(ctx)
            && !self.return_from_tab_search(ctx)
            && !self.return_from_recent_profiles(ctx)
        {
            self.close_picker(ctx);
            // Restore the address field only after an explicit dismissal.
            // Accepting a result can hand keyboard input to another window.
            if self.picker.is_none()
                && let Some(tab) = self.tabs.active_id()
                && let Some(Page::QuickConnect(draft)) = self.tabs.get_mut(tab).map(|t| &mut t.page)
            {
                draft.activate(tab, ctx);
            }
        }
    }

    pub(super) fn close_picker(&mut self, ctx: &ComponentContext<Self>) {
        // Once Enter commits a reveal, its acknowledgement owns the next focus change.
        if self
            .picker
            .as_ref()
            .is_some_and(|p| !p.text.revealing && !p.bookmarks.revealing)
        {
            // Searching and moving the highlight never changed the active tab or pane.
            self.activate(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spoken_preview_skips_concealed_lines_and_separates_visible_words() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut terminal = w11term::terminal::create(
            TerminalSize {
                cols: 32,
                rows: 4,
                ..Default::default()
            },
            tx,
        );
        terminal.advance_bytes(
            "first\r\n\x1b[8mhidden line\x1b[28m\r\na\x1b[8m界e\u{301}\x1b[28mb".as_bytes(),
        );
        let snapshot = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        assert_eq!(preview_summary(&snapshot), "first / a  b");
    }

    #[test]
    fn spoken_preview_samples_the_cursor_neighborhood_on_large_sparse_screens() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut terminal = w11term::terminal::create(
            TerminalSize {
                cols: 500,
                rows: 64,
                ..Default::default()
            },
            tx,
        );
        terminal.advance_bytes(b"old headline\x1b[60;1Hunrelated footer\x1b[12;1Hbuild completed\x1b[13;465Hhidden-marker-live");
        let snapshot = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        assert_eq!(
            preview_summary(&snapshot),
            "build completed / hidden-marker-live"
        );

        terminal.advance_bytes(b"\x1b[30;1H");
        let snapshot = Snapshot::capture(&terminal, None, 2, 0, String::new(), 0);
        assert_eq!(preview_summary(&snapshot), "");
    }
    pub(super) fn row(pane: u64, title: &str, label: &str, destination: &str) -> Choice {
        Choice {
            read_only: false,
            line_watch: None,
            unread: 0,
            watches: PaneWatches::default(),
            notification_detail: None,
            activity: None,
            connection: None,
            recovery: None,
            pane,
            group: pane,
            pane_name: None,
            tab_title: None,
            title: title.into(),
            label: label.into(),
            profile: Some(label.into()),
            ssh: destination.contains('@'),
            destination: destination.into(),
            copyable_ssh: false,
            directory: None,
            tab_number: 1,
            pane_number: 1,
            window: None,
            window_name: None,
        }
    }
    #[test]
    fn profile_pane_identity_ignores_titles_and_requires_the_original_ssh_endpoint() {
        let mut pane = row(3, "Fleet", "Fleet !dev | prod", "ops@host:22");
        assert_eq!(
            pane.profile_key(),
            Some(("Fleet !dev | prod", Some("ops@host:22")))
        );
        pane.title = "Different name".into();
        pane.window = Some(23);
        assert_ne!(pane.profile_key(), Some(("Fleet", Some("ops@host:22"))));
        assert_ne!(
            pane.profile_key(),
            Some(("Fleet !dev | prod", Some("ops@host:2222")))
        );
        pane.ssh = false;
        assert_eq!(pane.profile_key(), Some(("Fleet !dev | prod", None)));
        pane.profile = None;
        assert_eq!(pane.profile_key(), None);
    }

    #[test]
    fn current_ssh_login_is_an_explicit_leading_pane_search_scope() {
        let scope = |mode, query| {
            let (scope, terms) = Here::parse(mode, query);
            scope.login.then_some(terms)
        };
        assert_eq!(scope(Mode::Focus, "  SSH:Here "), Some(""));
        assert_eq!(
            scope(Mode::Commands(Search::Tabs), " SSH:HERE Window 2 /srv"),
            Some("Window 2 /srv")
        );
        assert_eq!(scope(Mode::Commands(Search::Windows), "ssh:here"), None);
        assert_eq!(
            scope(
                Mode::Destination { source: 7 },
                "ssh:here  Window 2 ^db !log"
            ),
            Some("Window 2 ^db !log")
        );
        for literal in ["db ssh:here", "'ssh:here", "ssh:hereafter", "ssh:here:22"] {
            assert_eq!(scope(Mode::Focus, literal), None);
        }
        assert_eq!(scope(Mode::HostRoster(1), "ssh:here"), None);
        assert_eq!(scope(Mode::Text, "ssh:here"), None);
    }

    #[test]
    fn ssh_filters_match_only_actual_ssh_phases_and_keep_failure_text_out_of_results() {
        use w11term::events::SshConnectionPhase::*;
        let mut rows = vec![row(1, "ssh:offline", "SSH disconnected", "PowerShell")];
        for phase in [
            Queued,
            Connecting,
            Reconnecting { attempt: Some(2) },
            Connected,
            Disconnected,
            Stopped,
            Failed("private failure detail".into()),
        ] {
            let mut choice = row(rows.len() as u64 + 1, "Build", "west", "ops@dev");
            choice.connection = Some(ssh_status::Status::new(phase, None));
            choice.tab_number = 2;
            rows.push(choice);
        }
        rows[7].watches.command = true;
        let ids = |text| {
            Picker::filter(rows.clone(), &PaneQuery::new(Mode::Focus, text).unwrap())
                .iter()
                .map(|row| row.pane)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("ssh:all"), [2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(ids("ssh:pending"), [2, 3, 4]);
        assert_eq!(ids("ssh:queued"), [2]);
        assert_eq!(ids("ssh:connecting"), [3]);
        assert_eq!(ids(" SSH:RECONNECTING Tab 2 west"), [4]);
        assert_eq!(ids("ssh:connected"), [5]);
        assert_eq!(ids("ssh:offline"), [6, 7, 8]);
        assert_eq!(ids("ssh:disconnected"), [6]);
        assert_eq!(ids("ssh:stopped"), [7]);
        assert_eq!(ids("is:watched ssh:failed"), [8]);
        assert_eq!(ids("ssh:offline failed"), [8]);
        assert_eq!(ids("'ssh:offline"), [1]);
        assert!(ids("ssh:offline private").is_empty());
        assert!(ids("has:status").is_empty());
        assert!(rows[7].caption().contains("SSH failed"));
        assert!(!rows[7].caption().contains("private"));
        assert!(PaneQuery::uses_activity(
            Mode::Destination { source: 1 },
            "ssh:all"
        ));
        assert!(!PaneQuery::uses_activity(Mode::Focus, "ssh:offline-host"));
        assert!(!PaneQuery::uses_activity(
            Mode::HostRoster(1),
            "ssh:offline"
        ));
        assert!(!PaneQuery::uses_activity(Mode::Text, "ssh:all"));
    }

    #[test]
    fn interruption_search_orders_by_latest_loss_and_distinguishes_a_failed_first_login() {
        use w11term::events::SshConnectionPhase::*;
        let mut rows = Vec::new();
        for (phase, started, duration) in [
            (Failed("private failure".into()), None, None),
            (Connected, None, None),
            (Reconnecting { attempt: Some(4) }, Some(1000), None),
            (Connected, Some(3000), Some(3500)),
            (Stopped, Some(2000), None),
            (Failed("private failure".into()), Some(2000), None),
        ] {
            let mut choice = row(rows.len() as u64 + 1, "Build", "west", "ops@dev");
            let mut status = ssh_status::Status::new(phase, None);
            status.interruption = started.map(|started_unix_ms| ssh_status::Interruption {
                started_unix_ms,
                restored_after_ms: duration,
                count: 1,
            });
            choice.connection = Some(status);
            rows.push(choice);
        }
        let ids = |text| {
            Picker::filter(rows.clone(), &PaneQuery::new(Mode::Focus, text).unwrap())
                .iter()
                .map(|row| row.pane)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("ssh:interruptions"), [4, 5, 6, 3]);
        assert_eq!(ids("SSH:DOWN west"), [5, 6, 3]);
        assert_eq!(ids("ssh:restored ops@dev"), [4]);
        assert_eq!(ids("is:recent ssh:interruptions"), [3, 4, 5, 6]);
        assert!(ids("ssh:down private").is_empty());
        assert!(ids("ssh:restored staging").is_empty());
        assert!(PaneQuery::uses_activity(
            Mode::Focus,
            "addr:here ssh:interruptions"
        ));
        assert!(PaneQuery::uses_activity(
            Mode::Destination { source: 2 },
            "ssh:down"
        ));
        assert!(!PaneQuery::uses_activity(Mode::Text, "ssh:restored"));
    }

    #[test]
    fn interruption_details_use_local_time_and_only_show_a_final_duration() {
        let mut gap = ssh_status::Interruption {
            count: 1,
            started_unix_ms: 1_800_000_000_000,
            restored_after_ms: None,
        };
        let time = command_history::timestamp_label(gap.started_unix_ms).unwrap();
        assert_eq!(gap.detail(), format!("Down since {time} · 1 disconnect"));
        gap.count = 2;
        gap.restored_after_ms = Some(3500);
        assert_eq!(
            gap.detail(),
            format!("Recovered in 3.500 s · Dropped {time} · 2 disconnects")
        );
    }

    #[test]
    fn ssh_prompt_search_only_exposes_the_kind_and_keeps_the_transport_phase() {
        use w11term::{
            events::SshConnectionPhase,
            prompts::{AuthenticationEndpoint, Challenge, Prompt, Question},
        };
        let mut rows = vec![row(1, "ssh:prompt", "SSH sign-in required", "PowerShell")];
        for (question, label) in [
            (
                Question::HostKey {
                    host: "private hostname".into(),
                    port: 22,
                    host_key_alias: None,
                    algorithm: "private algorithm".into(),
                    fingerprint: "private fingerprint".into(),
                },
                "SSH host key required",
            ),
            (
                Question::authentication(
                    AuthenticationEndpoint::new("private", 22, "private", false),
                    "private instruction".into(),
                    vec![Challenge {
                        label: "private challenge".into(),
                        echo: false,
                    }],
                ),
                "SSH sign-in required",
            ),
            (
                Question::IdentityPassphrase {
                    identity: "private path".into(),
                    retry: true,
                },
                "SSH key passphrase required",
            ),
        ] {
            let mut entry = row(rows.len() as u64 + 1, "Fleet", "east", "admin@edge");
            entry.connection = Some(ssh_status::Status::new(
                SshConnectionPhase::Reconnecting { attempt: Some(2) },
                Some(&Prompt { id: 9, question }),
            ));
            assert!(entry.caption().contains(label));
            assert!(!entry.caption().contains("private"));
            rows.push(entry);
        }
        let mut plain = row(5, "SSH host key required", "west", "ops@host");
        plain.connection = Some(ssh_status::Status::new(
            SshConnectionPhase::Connecting,
            None,
        ));
        rows.push(plain);
        let ids = |text| {
            Picker::filter(rows.clone(), &PaneQuery::new(Mode::Focus, text).unwrap())
                .iter()
                .map(|row| row.pane)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("SSH:PROMPT"), [2, 3, 4]);
        assert_eq!(ids("ssh:prompt passphrase"), [4]);
        assert_eq!(ids("ssh:pending"), [2, 3, 4, 5]);
        assert_eq!(ids("ssh:reconnecting"), [2, 3, 4]);
        assert!(ids("ssh:prompt private").is_empty());
        assert!(ids("is:waiting").is_empty());
    }

    #[test]
    fn program_filters_use_live_state_and_preserve_search_scopes() {
        use taskbar::ActivityKind::*;
        let plain = row(1, "is:waiting Needs approval", "test", "admin@ops");
        let mut choices = vec![plain];
        for (kind, label) in [
            (Waiting, "Needs approval"),
            (Working, "31%"),
            (Paused, "Paused 68%"),
            (Error, "Error 42%"),
            (Done, "Done"),
        ] {
            let mut pane = row(choices.len() as u64 + 1, "Build", "west", "ops@dev");
            pane.tab_number = 2;
            pane.activity = Some(taskbar::Activity {
                kind,
                label: label.into(),
            });
            choices.push(pane);
        }
        choices[1].watches.matching_line = true;
        let ids = |text| {
            Picker::filter(choices.clone(), &PaneQuery::new(Mode::Focus, text).unwrap())
                .iter()
                .map(|row| row.pane)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("has:status"), [2, 3, 4, 5, 6]);
        assert_eq!(ids(" IS:WAITING Tab 2 west approval"), [2]);
        assert_eq!(ids("is:watched is:waiting"), [2]);
        assert_eq!(ids("has:status 31%"), [3]);
        assert_eq!(ids("is:working"), [3]);
        assert_eq!(ids("is:paused"), [4]);
        assert_eq!(ids("is:error"), [5]);
        assert_eq!(ids("is:done"), [6]);
        assert_eq!(ids("'is:waiting"), [1]);
        assert!(choices[1].caption().contains("Needs approval"));
        assert!(PaneQuery::uses_activity(
            Mode::Destination { source: 5 },
            "ssh:here is:watched is:working"
        ));
        assert!(!PaneQuery::uses_activity(Mode::Focus, "is:waiting-room"));
        assert!(!PaneQuery::uses_activity(Mode::HostRoster(1), "has:status"));
        assert!(!PaneQuery::uses_activity(Mode::Text, "is:error"));
    }

    #[test]
    fn recent_search_keeps_visit_order_across_filters_and_never_includes_sibling_windows() {
        let mut a = row(1, "api", "Production", "root@prod");
        let mut b = row(2, "is:recent", "Staging", "root@api");
        let mut sibling = row(3, "api", "Other", "root@api");
        a.unread = 2;
        b.watches.command = true;
        sibling.window = Some(9);
        let search = |text| {
            let query = PaneQuery::new(Mode::Focus, text).unwrap();
            let matches = Picker::filter(vec![a.clone(), b.clone(), sibling.clone()], &query);
            let rows = if query.filters.recent {
                Picker::in_visit_order(matches, [3, 2, 1].into_iter())
            } else {
                matches
            };
            rows.into_iter().map(|row| row.pane).collect::<Vec<_>>()
        };
        assert_eq!(search(" IS:RECENT  api"), [2, 1]);
        assert_eq!(search("is:unread is:recent"), [1]);
        assert_eq!(search("is:recent is:watched"), [2]);
        assert_eq!(search("'is:recent"), [2]);
        let query = PaneQuery::new(Mode::Focus, "is:recent ssh:here is:unread cwd:here").unwrap();
        assert!(query.filters.recent && query.filters.here.login && query.filters.here.folder);
        assert!(query.filters.unread);
        assert!(PaneQuery::uses_activity(
            Mode::Focus,
            "is:recent ssh:here ssh:connected"
        ));
        for mode in [
            Mode::HostRoster(1),
            Mode::Destination { source: 2 },
            Mode::Text,
        ] {
            assert!(!PaneQuery::uses_live_filters(mode, "is:recent"));
        }
        assert!(!PaneQuery::uses_live_filters(Mode::Focus, "is:recently"));
    }

    #[test]
    fn unread_filter_uses_source_counts_and_combines_with_watches_and_status() {
        let plain = row(1, "is:unread", "Logs", "root@ops");
        let mut watched = row(2, "Build", "prod", "root@ops");
        watched.watches.command = true;
        watched.unread = 2;
        watched.pane_number = 2;
        let mut local = row(3, "Windows PowerShell", "local", "powershell");
        local.unread = 1;
        assert!(watched.caption().contains("2 unread alerts"));
        assert!(local.caption().contains("1 unread alert  ·"));
        for mode in [Mode::Focus, Mode::Destination { source: 4 }] {
            let search = |q| {
                Picker::filter(
                    vec![plain.clone(), watched.clone(), local.clone()],
                    &PaneQuery::new(mode, q).unwrap(),
                )
                .into_iter()
                .map(|c| c.pane)
                .collect::<Vec<_>>()
            };
            assert_eq!(search(" IS:UNREAD  "), [2, 3]);
            assert_eq!(search("is:unread Pane 2 prod"), [2]);
            assert_eq!(search("is:unread is:watched"), [2]);
            assert_eq!(search("is:watched is:unread command"), [2]);
            assert_eq!(search("'is:unread"), [1]);
            assert!(search("is:unread is:working").is_empty());
            assert!(PaneQuery::uses_activity(
                mode,
                "ssh:here is:unread ssh:connected"
            ));
            assert!(!PaneQuery::uses_live_filters(mode, "is:unread-count"));
        }
        assert!(!PaneQuery::uses_live_filters(
            Mode::HostRoster(1),
            "is:unread"
        ));
    }

    #[test]
    fn automatic_rules_filter_independently_from_one_shot_watches_and_alert_counts() {
        let plain = row(1, "notify:long", "Logs", "root@ops");
        let mut ssh = row(2, "Build", "prod", "root@ops");
        ssh.unread = 2;
        ssh.watches.automatic = AutomaticAlerts {
            matching_line: Some(w11term::events::MatchInterval::Minute),
            failed_commands: true,
            long_commands: Some(75.try_into().unwrap()),
            ssh_disconnects: true,
        };
        let mut local = row(3, "PS", "local", "powershell");
        local.watches.automatic.long_commands = Some(Default::default());
        local.watches.command = true;
        let mut one_shot = row(4, "Deploy", "west", "root@ops");
        one_shot.watches.matching_line = true;
        for mode in [Mode::Focus, Mode::Destination { source: 8 }] {
            let search = |query| {
                Picker::filter(
                    vec![plain.clone(), ssh.clone(), local.clone(), one_shot.clone()],
                    &PaneQuery::new(mode, query).unwrap(),
                )
            };
            let ids = |query| {
                search(query)
                    .into_iter()
                    .map(|r| r.pane)
                    .collect::<Vec<_>>()
            };
            assert_eq!(ids("notify:any"), [2, 3]);
            assert_eq!(ids("notify:disconnect"), [2]);
            assert_eq!(ids("notify:match"), [2]);
            assert_eq!(ids("is:line-watch"), [2, 4]);
            assert_eq!(ids("is:line-watch notify:match"), [2]);
            assert_eq!(ids("is:line-watch is:watched"), [4]);
            assert_eq!(ids("is:line-watch 1m"), [2]);
            assert!(PaneQuery::uses_live_filters(mode, "is:line-watch"));
            assert!(ids("is:watched notify:match").is_empty());
            assert!(
                search("notify:match")[0]
                    .caption()
                    .contains("Matching line · 1m minimum")
            );
            assert_eq!(ids("NOTIFY:LONG notify:failed"), [2]);
            assert_eq!(ids("is:watched"), [3, 4]);
            assert_eq!(ids("is:watched notify:long"), [3]);
            assert_eq!(ids("notify:long is:unread"), [2]);
            assert_eq!(ids("notify:any 75s"), [2]);
            assert_eq!(ids("notify:long Tab 1 local"), [3]);
            assert_eq!(ids("'notify:long"), [1]);
            assert!(search("prod")[0].notification_detail.is_none());
            let caption = search("notify:failed")[0].caption();
            for label in ["Failed commands", "Long commands ≥ 75s", "SSH disconnects"] {
                assert!(caption.contains(label));
            }
            assert!(PaneQuery::uses_live_filters(mode, "notify:long"));
            assert!(!PaneQuery::uses_live_filters(mode, "notify:longer"));
        }
        assert!(!PaneQuery::uses_live_filters(
            Mode::HostRoster(1),
            "notify:failed"
        ));
        assert!(!PaneQuery::uses_live_filters(Mode::Text, "notify:any"));
    }

    #[test]
    fn watched_pane_filter_uses_real_watches_and_keeps_position_and_profile_terms() {
        let plain = row(1, "is:watched", "test", "admin@ops");
        let mut ssh = row(2, "Logs", "west", "root@ops");
        ssh.tab_number = 2;
        ssh.watches = PaneWatches {
            output: Some(OutputTrigger::QuietSeconds(60)),
            command: true,
            matching_line: true,
            automatic: AutomaticAlerts::default(),
        };
        let mut local = row(3, "Windows PowerShell", "local", "powershell");
        local.watches.output = Some(OutputTrigger::NextOutput);
        let ids = |query| {
            Picker::filter(
                vec![plain.clone(), ssh.clone(), local.clone()],
                &PaneQuery::new(Mode::Focus, query).unwrap(),
            )
            .iter()
            .map(|choice| choice.pane)
            .collect::<Vec<_>>()
        };
        assert_eq!(ids(" IS:WATCHED  "), [2, 3]);
        assert_eq!(ids("is:watched Tab 2 west"), [2]);
        assert_eq!(ids("is:watched quiet"), [2]);
        assert_eq!(ids("is:watched output"), [3]);
        assert_eq!(ids("'is:watched"), [1]);
        assert!(!PaneQuery::uses_live_filters(
            Mode::HostRoster(1),
            "is:watched"
        ));
        assert!(!PaneQuery::uses_live_filters(
            Mode::Focus,
            "is:watched-more"
        ));
        for label in ["Matching line", "Command finish", "Quiet 1m"] {
            assert!(ssh.caption().contains(label));
        }
    }

    #[test]
    fn search_matches_titles_profiles_and_destinations_with_exact_matches_first() {
        let choices = || {
            vec![
                row(1, "logs", "dev20", "root@host:22"),
                row(2, "BÜILD LOG", "dev2", "pilot@game:6792"),
                row(3, "dev2 cockpit", "play", "pilot@game:6789"),
            ]
        };
        let ids = |query| {
            Picker::filter(choices(), &PaneQuery::new(Mode::Focus, query).unwrap())
                .into_iter()
                .map(|row| row.pane)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("DEV2"), [2, 1, 3]);
        assert_eq!(ids(" üIlD "), [2]);
        assert_eq!(ids("PILOT@game"), [2, 3]);
        assert!(ids("missing").is_empty());
    }

    #[test]
    fn folder_search_respects_the_pane_and_only_explains_folder_matches() {
        let find = |mode, text| {
            let mut ssh = row(3, "Logs", "Production", "ops@conclav.io:22");
            ssh.directory = Some("/srv/Pilot's Work".into());
            let mut local = row(5, "Shell", "Windows", "PowerShell");
            local.directory = Some(r"C:\src\w11term".into());
            Picker::filter(vec![ssh, local], &PaneQuery::new(mode, text).unwrap())
        };
        let ssh = find(Mode::Focus, r"prdctn ^/srv/ Pilot's\ Work$");
        assert_eq!(ssh.len(), 1);
        assert_eq!(ssh[0].pane, 3);
        assert!(ssh[0].caption().contains("/srv/Pilot's Work"));
        let local = find(Mode::Destination { source: 9 }, r"^C:\src\w11term$");
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].pane, 5);
        assert!(local[0].caption().contains(r"C:\src\w11term"));
        assert!(find(Mode::Focus, "windows /srv/").is_empty());
        assert!(find(Mode::Focus, "logs !/srv").is_empty());
        assert!(find(Mode::Focus, "pltwrk").is_empty());
        assert!(!find(Mode::Focus, "logs")[0].caption().contains("/srv"));
    }

    #[test]
    fn focus_search_combines_name_abbreviations_with_literal_endpoint_terms() {
        let choices = || {
            vec![
                row(1, "Logs", "dev1", "pilot@game:6789"),
                row(2, "Build output", "dev2", "pilot@game:6792"),
                row(3, "bldout index", "tools", "user@server:22"),
            ]
        };
        let ids = |query, mode| {
            Picker::filter(choices(), &PaneQuery::new(mode, query).unwrap())
                .into_iter()
                .map(|choice| choice.pane)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("bldout", Mode::Focus), [3, 2]);
        assert_eq!(ids("BldOut PILOT@game 6792", Mode::Focus), [2]);
        assert_eq!(ids("dev2 pilot@game", Mode::Focus), [2]);
        assert!(ids("pltgm", Mode::Focus).is_empty());
        assert_eq!(ids("^build 6792$ !logs", Mode::Focus), [2]);
        assert_eq!(ids("'logs' | ^build !6789", Mode::Focus), [2]);
        assert_eq!(ids(r"^pane\ 1$ 'pilot@game !logs", Mode::Focus), [2]);
        assert!(PaneQuery::new(Mode::Focus, "Window 1 Window 2").is_none());
        assert_eq!(ids("bldout", Mode::Destination { source: 1 }), [3, 2]);
        assert_eq!(ids("bldout", Mode::HostRoster(3)), [3, 2]);
        assert_eq!(
            ids(
                "Window 2 bldout :6792$ !logs",
                Mode::Destination { source: 1 }
            ),
            [2]
        );
        let search = PaneQuery::new(Mode::Destination { source: 1 }, "Window 2").unwrap();
        assert_eq!(search.positions.window, Some(2));
        assert_eq!(ids("bldout :6792$ !logs", Mode::HostRoster(3)), [2]);
        assert!(
            PaneQuery::new(Mode::HostRoster(3), "Window 2")
                .unwrap()
                .positions
                .window
                .is_none()
        );
    }

    #[test]
    fn tab_and_pane_positions_filter_the_original_layout_before_ranking() {
        let choices = [(1, 1), (1, 10), (10, 1), (10, 10)]
            .into_iter()
            .enumerate()
            .map(|(index, (tab, pane))| {
                let mut choice = row(40 + index as u64, "Tab 1 Pane 1", "build", "ops@host:22");
                choice.tab_number = tab;
                choice.pane_number = pane;
                choice
            })
            .collect::<Vec<_>>();
        for mode in [Mode::Focus, Mode::Destination { source: 22 }] {
            let ids = |text| {
                Picker::filter(choices.clone(), &PaneQuery::new(mode, text).unwrap())
                    .into_iter()
                    .map(|row| row.pane)
                    .collect::<Vec<_>>()
            };
            assert_eq!(ids("Tab 1 Pane 1"), [40]);
            assert_eq!(ids("pane 10"), [41, 43]);
            assert_eq!(ids("tab 10 ops@host:22 pane 1"), [42]);
            assert!(ids("tab 2").is_empty());
            assert_eq!(ids(r"^tab\ 1\ pane\ 1$"), [40, 41, 42, 43]);
            assert!(PaneQuery::new(mode, "pane 1 pane 2").is_none());
        }
    }

    #[test]
    fn named_tab_matches_alongside_the_pane_title_and_profile() {
        let mut choice = row(7, "shell", "prod", "user@host");
        choice.tab_title = Some("Incident response".into());
        assert_eq!(choice.rank("incident response"), Some(0));
        assert_eq!(choice.rank("shell"), Some(0));
        assert!(choice.caption().contains("Incident response"));
    }

    #[test]
    fn individual_names_distinguish_identical_shells_and_keep_the_remote_title_searchable() {
        let mut first = row(7, "ops-shell", "prod", "user@host");
        let mut second = row(8, "ops-shell", "prod", "user@host");
        first.pane_name = Some("Déploy".into());
        second.pane_name = Some("Logs".into());
        for choice in [&mut first, &mut second] {
            choice.tab_title = Some("Operations".into());
        }
        assert!(first.caption().starts_with("Déploy  ·  ops-shell"));
        assert!(second.caption().starts_with("Logs  ·  ops-shell"));
        for choice in [&first, &second] {
            for query in ["ops-shell", "prod", "user@host", "operations"] {
                assert_eq!(choice.rank(query), Some(0));
            }
        }
        assert_eq!(
            Picker::filter(
                vec![second, first],
                &PaneQuery::new(Mode::Focus, "DÉPLOY").unwrap(),
            )[0]
            .pane,
            7
        );

        let mut choice = row(9, "Logs", "Logs", "user@host");
        choice.pane_name = Some("Logs".into());
        assert_eq!(choice.caption().matches("Logs").count(), 1);
        choice.pane_name = None;
        choice.title = "wezterm".into();
        assert!(choice.caption().starts_with("Logs  ·  user@host"));
    }
}
