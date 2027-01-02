use super::*;
use std::path::PathBuf;
use tokio::sync::oneshot;
use w11term::diagnostic_text::{bytes, spreadsheet_cell};
use w11term::ssh::health::{JournalSeverity, Process, ProcessScope, Processes, Snapshot};

mod block_io;
mod capture;
pub(super) use capture::Capture;
mod command_logs;
mod disk;
pub(in crate::app) mod group_comparison;
mod group_saved;
mod history_comparison;
mod interruption;
mod inventory;
mod inventory_control;
mod journal_services;
mod live_sampling;
pub(super) mod log_bookmarks;
mod log_comparison;
mod log_timeline;
mod network;
mod oom;
mod oom_comparison;
mod pressure;
mod process_arguments;
mod process_executable;
mod process_handles;
mod process_inspection;
mod process_list;
mod process_storage_history;
mod process_tools;
mod recent;
mod recording;
mod report;
mod resource_history;
pub(super) use resource_history::chart as history_chart;
mod saved;
mod saved_docker_usage;
mod saved_logs;
mod selection;
mod spike;
mod width;
pub(super) use inventory::snapshot;
pub(super) use inventory::{InventoryTarget, LogDestination};
pub(super) use process_list::review::ReviewedProcesses;
pub(super) use resource_history::saved_view::{IntervalReview, review_offset};
pub(super) use saved::artifact_kind as saved_artifact_kind;
pub(super) use selection::Lookup;

pub(super) const LABEL: &str = "SSH Health";
const POLL: Duration = w11term::ssh::health::HISTORY_INTERVAL;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Connection {
    pane: u64,
    generation: u64,
}

/// Live Health context for a local placeholder preview. A process includes
/// its start tick so queued actions cannot match a replacement with the same PID.
#[derive(Clone, PartialEq, Eq)]
pub enum CheckSubject {
    Process(std::num::NonZeroU32, u64),
    Service(w11term::ssh::health::ServiceUnit),
    Container(w11term::ssh::health::ContainerId),
    Interface(w11term::ssh::health::NamedInterface),
    BlockDevice(w11term::ssh::health::NamedBlockDevice),
}

enum Resource {
    Cpu,
    Memory,
    Disk,
    Pressure,
    Network,
    BlockIo,
}

#[derive(Clone, Copy)]
pub enum OverviewChecks {
    Cpu,
    Memory,
    Pressure(w11term::ssh::triage_intervals::PressureChecks),
}

impl OverviewChecks {
    fn commands(self) -> [String; 2] {
        use w11term::ssh::triage_intervals::{CPU, LOADAVG, MEMINFO, MEMORY};
        match self {
            Self::Cpu => [LOADAVG, CPU],
            Self::Memory => [MEMINFO, MEMORY],
            Self::Pressure(checks) => return checks.commands(),
        }
        .map(str::to_owned)
    }

    fn button(self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let (label, hint) = match self {
            Self::Cpu => (
                "Review CPU checks in SSH scratchpad",
                "Review load averages and a two-second per-core CPU sample.",
            ),
            Self::Memory => (
                "Review memory checks in SSH scratchpad",
                "Review memory, paging, swap and major faults.",
            ),
            Self::Pressure(_) => (
                "Review pressure checks in SSH scratchpad",
                "Review rolling pressure averages and measure stall time over two seconds.",
            ),
        };
        process_tools::checks_button(app, ctx, label, hint, true, move |origin| {
            Message::Health(Action::CheckOverview(origin, self))
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Overview,
    Processes,
    Services,
    Containers,
}

pub enum Action {
    Switch(Section, Section),
    Open,
    Close,
    Poll,
    Refresh(flame_graph::Connection),
    PauseSampling(flame_graph::Connection, bool),
    Spike(flame_graph::Connection, spike::Edit),
    FocusBackgroundWatch(TabId, Arc<()>),
    CancelBackgroundWatch(Arc<()>),
    InspectSpike(spike::Request),
    Expanded(usize, bool),
    CorePage(usize),
    Sample(Arc<()>, Result<Box<Snapshot>, String>),
    Disk(disk::Action),
    Inventory(inventory::Action),
    Control(inventory_control::Action),
    GroupComparison(group_comparison::Target, group_comparison::Action),
    GroupSaved(group_saved::Action),
    Processes(process_list::Action),
    CaptureInspected(Arc<()>, process_tools::Tool),
    ReviewProcessChecks(Arc<()>, clipboard_paste::Origin, std::num::NonZeroU32, u64),
    ReviewTriage(flame_graph::Connection),
    ReturnFromCapture,
    InspectedService(Arc<()>, inventory::ProcessDestination),
    InspectedShell(
        Arc<()>,
        directory_split::SharedSshOrigin,
        directory_split::Destination,
    ),
    ProcessArguments(Arc<()>, process_arguments::Edit),
    RevealProcessRow(Arc<()>),
    ShowExecutable(Arc<()>, String),
    ExecutableChecked(Arc<()>, Result<(String, String), String>),
    ProcessHandles(process_handles::Action),
    ProcessInspection(process_inspection::Action),
    SavedProcessMemory(process_inspection::review::Action),
    SavedProcessStorageLoaded(
        Arc<()>,
        Result<Option<Box<process_storage_history::Loaded>>, String>,
    ),
    ProcessStorageHistory(process_storage_history::HistoryAction),
    CaptureInterface(flame_graph::Connection, network::InterfaceId),
    ToggleNetworkHistory(flame_graph::Connection, network::InterfaceId),
    CheckInterface(
        clipboard_paste::Origin,
        w11term::ssh::health::NamedInterface,
    ),
    CheckOverview(clipboard_paste::Origin, OverviewChecks),
    CheckBlockDevice(
        clipboard_paste::Origin,
        w11term::ssh::health::NamedBlockDevice,
    ),
    ToggleDiskHistory(flame_graph::Connection, disk::Device),
    OpenOomJournal(oom::Request),
    InterruptionJournal(interruption::Request),
    SavedPeakJournal(saved_logs::PeakRequest),
    SaveSnapshot(flame_graph::Connection),
    SavedDockerUsage(saved_docker_usage::Action),
    SaveHistory(flame_graph::Connection),
    InspectRecent(flame_graph::Connection, Option<resource_history::Peak>),
    Recording(recording::Action),
    CompareLive(flame_graph::Connection),
    LiveComparisonLoaded(Arc<()>, Result<Option<Box<saved::Loaded>>, String>),
    ReturnFromLiveComparison(Arc<()>),
    ExportSavedComparison(Arc<()>),
    SaveComparisonArchive(Arc<()>),
    SavedExpanded(Arc<()>, usize, bool),
    ReviewSavedSection(
        Arc<()>,
        usize,
        bool,
        Option<openrouter_assistance::QuoteTarget>,
    ),
    SavedChangesOnly(Arc<()>, bool),
    SavedLoaded(Arc<()>, Result<Option<Box<saved::Loaded>>, String>),
    SavedHistoryLoaded(
        Arc<()>,
        Result<Option<Box<resource_history::saved_view::Loaded>>, String>,
    ),
    SavedHistoryExpanded(Arc<()>, usize, bool),
    OpenOomBundleJournal(Arc<()>, Option<std::num::NonZeroUsize>),
    OomComparison(oom_comparison::Action),
    SavedHistoryInterval(Arc<()>, resource_history::saved_view::Pick),
    SavedHistoryPeak(Arc<()>, usize),
    SavedHistoryRange(Arc<()>, resource_history::saved_view::RangeNavigation),
    SavedHistorySource(Arc<()>, resource_history::saved_view::ChartSource),
    ReviewSavedHistoryInterval(Arc<()>, resource_history::saved_view::IntervalReview),
    SavedIntervalLogs(resource_history::saved_view::LogRequest),
    BackFromIntervalLog(u64),
    BackFromComparisonLog(u64),
    SavedLogLoaded(
        Arc<()>,
        Result<Option<Box<inventory::saved_log::Loaded>>, String>,
    ),
    LocateSavedLogBookmark(Arc<()>),
    SavedLogBookmarkLocated(Arc<()>, Result<Option<PathBuf>, String>),
    ToggleSavedHistoryBaseline(Arc<()>),
    CompareSavedHistoryIntervals(Arc<()>, usize, usize),
    SavedHistoryChangesOnly(Arc<()>, bool),
    SavedHistoryProcessReview(Arc<()>, IntervalReview, bool),
    SavedHistoryTrace(Arc<()>, resource_history::saved_view::TraceAction),
    SavedProcessSearch(Arc<()>, resource_history::saved_view::SearchAction),
    SavedHistoryFullRange(Arc<()>, bool),
    ExportSavedHistoryIntervals(Arc<()>),
    SavedHistoryOomBudget(
        Arc<()>,
        resource_history::saved_view::oom_budget::BudgetAction,
    ),
    HistoryComparison(history_comparison::Action),
    LogComparison(log_comparison::Action),
    LogTimeline(log_timeline::Action),
    ReturnFromSavedLog(Arc<()>),
    Resize(u64, width::Action),
}

enum SampleMatch {
    Processes(usize),
    Spike(spike::Hit),
}

impl SampleMatch {
    fn record(self, session: &Session, generation: u64) {
        match self {
            Self::Processes(count) => session.events.record_process_match(generation, count),
            Self::Spike(hit) => session.events.record_health_spike(generation, hit),
        }
    }
}

struct Pending {
    source: Connection,
    ticket: Arc<()>,
    _cancel: oneshot::Sender<()>,
    processes: ProcessScope,
    slot_at: Instant,
    started_at: chrono::DateTime<chrono::FixedOffset>,
}

struct Reading {
    // A held spike stays the visible reading, even as later intervals arrive.
    after: Option<Box<spike::after_spike::Capture>>,
    snapshot: Arc<Snapshot>,
    previous_snapshot: Option<Arc<Snapshot>>,
    previous_timestamp: Option<chrono::DateTime<chrono::FixedOffset>>,
    cpu: Option<u8>,
    core_usage: Arc<[(u32, Option<u8>)]>,
    history: resource_history::Window,
    network_peak: Option<Arc<resource_history::NetworkPeak>>,
    oom_increase: Option<w11term::ssh::health::OomIncrease>,
    mounts: disk::MountRows,
    network: Option<network::Rows>,
    block_io: Option<block_io::Rows>,
    rankings: Option<Rankings>,
    started_at: chrono::DateTime<chrono::FixedOffset>,
    timestamp: chrono::DateTime<chrono::FixedOffset>,
}

struct RankedProcess {
    pid: u32,
    started: u64,
    name: String,
    amount: u64,
}

impl RankedProcess {
    fn value(&self, cpu: bool) -> String {
        Self::format(self.amount, cpu)
    }

    fn format(amount: u64, cpu: bool) -> String {
        if cpu {
            format!("{}.{}%", amount / 10, amount % 10)
        } else {
            bytes(amount)
        }
    }
}

#[derive(Clone, Copy)]
pub struct RankedTarget {
    source: flame_graph::Connection,
    cpu: bool,
    pid: u32,
    started: u64,
}

impl RankedTarget {
    fn table_open(self, panel: &Panel) -> bool {
        let resource = if self.cpu {
            Resource::Cpu
        } else {
            Resource::Memory
        };
        panel.resource_is_open(resource, self.source)
    }

    fn current(self, panel: &Panel) -> Option<&RankedProcess> {
        if !self.table_open(panel) {
            return None;
        }
        self.in_ranking(panel.reading.as_ref()?.rankings.as_ref()?)
    }

    fn in_ranking(self, rankings: &Rankings) -> Option<&RankedProcess> {
        let rows = if self.cpu {
            rankings.cpu.as_ref()?
        } else {
            &rankings.memory
        };
        rows.iter()
            .find(|row| (row.pid, row.started) == (self.pid, self.started))
    }
}

struct Rankings {
    cpu: Option<Arc<[RankedProcess]>>,
    memory: Arc<[RankedProcess]>,
    cpu_partial: bool,
    memory_partial: bool,
    process_rows: Arc<[process_list::Row]>,
    storage: Option<process_list::StorageCoverage>,
}

enum SharedView {
    Inventory(inventory::SharedView, Option<SharedProcessTool>),
    Process(Box<process_list::details::SharedProcess>),
    PausedList(Box<process_list::Browser>),
    Disk(Box<disk::SharedDisk>),
}

// Both the process list and a systemd service can own the same inspectors.
// Only transfer a completed child bound to the current visit and process.
enum SharedProcessTool {
    Inspector(Box<process_inspection::Browser>),
    Handles(Box<process_handles::Browser>),
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) open: bool,
    saved: Option<saved::ViewState>,
    sftp_review: Option<Box<inventory::SftpReview>>,
    log_inspection: Option<saved::ViewState>,
    pinned_saved_log: Option<Connection>,
    log_comparison_origin: Option<log_comparison::Origin>,
    command_logs: Option<command_logs::Context>,
    files_return: Option<Connection>,
    process_return_row: Option<process_tools::ReturnRow>,
    timeline_jump: Option<log_timeline::Jump>,
    capture_return: Option<Capture>,
    pub(super) trace_draft: Option<syscall_view::ProcessDraft>,
    baseline_picker: Option<Arc<()>>,
    baseline_error: Option<String>,
    connection: Option<Connection>,
    // Live measurements belong to the transport. Actions still belong to a
    // specific pane and generation, including when splitting a shell.
    transport: Option<u64>,
    recent: recent::Connections,
    suspended_reading: Option<Box<Reading>>,
    suspended_view: Option<SharedView>,
    endpoint: Option<String>,
    expanded: [bool; 6],
    core_page: usize,
    timer: Option<crate::ui_timer::RetryTimer>,
    pending: Option<Pending>,
    sampling: live_sampling::Schedule,
    spike: spike::Watch,
    history: resource_history::History,
    recording: recording::State,
    network_history: Option<network::InterfaceId>,
    disk_history: Option<disk::Device>,
    // Network and Disk I/O histories can be open at the same time.
    prefer_disk_checks: bool,
    reading: Option<Reading>,
    error: Option<String>,
    disk: Option<disk::Navigation>,
    device_mounts: Option<disk::DeviceMounts>,
    disk_revision: u64,
    inventory: Option<inventory::Browser>,
    inventory_preferences: inventory::Preferences,
    processes: Option<process_list::Browser>,
    process_preferences: process_list::Preferences,
    executable: Option<process_executable::Check>,
    handles: Option<process_handles::Browser>,
    process_inspection: Option<process_inspection::Browser>,
    inventory_control: inventory_control::Operations,
    resize: width::Resize,
}

impl Panel {
    pub(super) fn inventory_filter(&self, app: &TerminalApp) -> Option<crate::input::SearchField> {
        if !self.open {
            return None;
        }
        if let Some(id) = self.log_search_id() {
            return Some(crate::input::SearchField::HealthLog(id));
        }
        if let Some(saved::ViewState::LogComparison(log_comparison::State::Ready(browser))) =
            &self.saved
        {
            return Some(crate::input::SearchField::LogComparison(browser.view_id));
        }
        self.has_inventory_filter(app)
            .then_some(crate::input::SearchField::HealthInventory)
    }

    fn has_inventory_filter(&self, app: &TerminalApp) -> bool {
        matches!(
            &self.saved,
            Some(saved::ViewState::HistoryComparison(
                history_comparison::State::Ready(_)
            ))
        ) || matches!(&self.saved, Some(saved::ViewState::History(state)) if state.has_process_filter())
            || matches!(&self.saved, Some(saved::ViewState::DockerUsage(state)) if state.has_filter())
            || matches!(
                &self.saved,
                Some(saved::ViewState::Handles(
                    process_handles::review::State::Ready(_)
                ))
            )
            || (self.saved.is_none()
                && self.connection.is_some()
                && (self.has_limit_editor()
                    || self.has_mount_filter()
                    || self.handles.is_some()
                    || self
                        .process_inspection
                        .as_ref()
                        .is_some_and(process_inspection::Browser::has_filter)
                    || self.inventory.as_ref().map_or(
                        self.processes.as_ref().is_some_and(|browser| {
                            browser
                                .inspection()
                                .is_none_or(|view| view.has_search_field())
                        }),
                        |browser| browser.has_search_field(app),
                    )))
    }

    pub(super) fn showing_snapshot(&self) -> bool {
        self.open && self.saved.is_some()
    }

    pub(super) fn snapshot_title(&self) -> Option<&'static str> {
        self.saved
            .as_ref()
            .filter(|_| self.open)
            .map(saved::ViewState::title)
    }

    pub(super) fn snapshot_ticket(&self) -> Option<Arc<()>> {
        self.saved.as_ref().and_then(saved::ViewState::pending)
    }

    pub(super) fn close(&mut self, control: &mut diagnostics::ControlOpen) {
        if let Some(ticket) = self.snapshot_ticket() {
            control.cancel(&ticket);
        }
        self.open = false;
        self.saved = None;
        self.sftp_review = None;
        self.log_inspection = None;
        self.pinned_saved_log = None;
        self.log_comparison_origin = None;
        self.command_logs = None;
        self.files_return = None;
        self.process_return_row = None;
        self.timeline_jump = None;
        self.capture_return = None;
        self.resize.close();
        self.timer = None;
        self.inventory = None;
        self.processes = None;
        self.select(None, None);
    }

    fn select(&mut self, connection: Option<Connection>, endpoint: Option<String>) {
        self.recent = Default::default();
        self.change_transport(None, connection, endpoint);
    }

    fn reset_pane(&mut self, connection: Option<Connection>, endpoint: Option<String>) {
        let was_connected = self.connection.is_some();
        self.trace_draft = None;
        self.connection = connection;
        self.executable = None;
        self.handles = None;
        self.process_inspection = None;
        if self
            .inventory
            .as_ref()
            .is_some_and(inventory::Browser::is_process_service)
        {
            self.inventory = None;
        } else if let Some(inventory) = &mut self.inventory {
            // While a split connects, keep the old preferences private. Only
            // a verified sibling can reuse them, with a new inventory read.
            inventory.reset(connection.map(|_| &self.inventory_preferences));
        }
        if let Some(processes) = &mut self.processes {
            if connection.is_none() {
                *processes = process_list::Browser::default();
            } else if !was_connected
                || (self.reading.is_none() && !processes.watching_across_tabs())
                || processes.inspection().is_some()
            {
                *processes = self.process_preferences.open(self.reading.as_ref());
            } else {
                // Retain the live list and expanded branches, but discard
                // callbacks bound to the previously focused pane.
                processes.visit = Arc::new(());
            }
        }
        self.endpoint = endpoint;
        self.disk = None;
        self.device_mounts = None;
        self.baseline_picker = None;
        self.baseline_error = None;
    }

    fn take_shared_process_tool(&mut self) -> Option<SharedProcessTool> {
        if let Some(view) = self
            .process_inspection
            .take()
            .filter(|view| view.matches_live(self))
        {
            return view
                .prepare_for_sibling()
                .map(Box::new)
                .map(SharedProcessTool::Inspector);
        }
        self.handles
            .take()
            .filter(|view| view.matches_live(self))
            .and_then(process_handles::Browser::prepare_for_sibling)
            .map(Box::new)
            .map(SharedProcessTool::Handles)
    }

    fn restore_shared_process_tool(
        &mut self,
        tool: Option<SharedProcessTool>,
        source: Connection,
        owner: Arc<()>,
    ) {
        match tool {
            Some(SharedProcessTool::Inspector(mut view)) => {
                view.rebind(source, owner);
                if view.matches_live(self) {
                    self.process_inspection = Some(*view);
                }
            }
            Some(SharedProcessTool::Handles(mut view)) => {
                view.rebind(source, owner);
                if view.matches_live(self) {
                    self.handles = Some(*view);
                }
            }
            None => {}
        }
    }

    fn take_shared_view(&mut self) -> Option<SharedView> {
        if self.inventory.is_some() {
            // A change finishes on its original pane. Let a sibling load
            // fresh inventory instead of keeping the pre-change details.
            if self.inventory_control.busy() {
                return None;
            }
            // Verify the old owner before the inventory renews its visit.
            let child = self.take_shared_process_tool();
            let view = self.inventory.as_mut()?.take_shared_view()?;
            return Some(SharedView::Inventory(view, child));
        }
        if self.processes.is_some() {
            if let Some(list) = self.take_paused_list() {
                return Some(SharedView::PausedList(list));
            }
            return self.take_shared_process().map(SharedView::Process);
        }
        self.take_shared_disk().map(SharedView::Disk)
    }

    fn select_live(&mut self, connection: Connection, endpoint: String, transport: u64) {
        if self.transport == Some(transport) {
            let view = self
                .suspended_view
                .take()
                .or_else(|| self.take_shared_view());
            if let Some(reading) = self.suspended_reading.take() {
                self.reading = Some(*reading);
            }
            self.reset_pane(Some(connection), Some(endpoint));
            match view {
                Some(SharedView::Inventory(view, child))
                    if let Some(browser) = &mut self.inventory =>
                {
                    browser.restore_shared_view(view);
                    if let Some(owner) = browser.main_process_visit() {
                        self.restore_shared_process_tool(child, connection, owner);
                    }
                }
                Some(SharedView::Process(process))
                    if self.inventory.is_none() && self.processes.is_some() =>
                {
                    self.restore_shared_process(*process, connection);
                }
                Some(SharedView::PausedList(list))
                    if self.inventory.is_none() && self.processes.is_some() =>
                {
                    self.processes = Some(*list);
                }
                Some(SharedView::Disk(disk))
                    if self.inventory.is_none() && self.processes.is_none() =>
                {
                    self.restore_shared_disk(*disk);
                }
                _ => {}
            }
        } else {
            self.change_transport(Some(transport), Some(connection), Some(endpoint));
        }
    }

    // A new split receives focus before SSH has acknowledged its shell. Hide
    // the old sample until we know whether the new pane reused its transport.
    fn suspend_live(&mut self) {
        // Login can take a long time. Keep an opted-in watch sampling on
        // the known transport while the new tab is still authenticating.
        if self.spike.across_tabs()
            || self
                .processes
                .as_ref()
                .is_some_and(process_list::Browser::watching_across_tabs)
        {
            self.change_transport(None, None, None);
            return;
        }
        self.suspended_reading = self.reading.take().map(Box::new);
        self.suspended_view = self.take_shared_view();
        self.pending = None;
        self.reset_pane(None, None);
    }

    // Keep the failure with its retry deadline, but don't display a host's
    // error while a connecting pane's identity is still unknown.
    fn sample_error(&self) -> Option<&str> {
        self.connection?;
        self.error.as_deref()
    }

    fn can_control_sampling(&self, source: flame_graph::Connection) -> bool {
        self.open
            && self.saved.is_none()
            && self.spike_scan().is_none()
            && self.inventory.is_none()
            && self
                .processes
                .as_ref()
                .and_then(process_list::Browser::inspection)
                .is_none()
            && self.connection
                == Some(Connection {
                    pane: source.pane,
                    generation: source.generation,
                })
    }

    fn resource_is_open(&self, resource: Resource, source: flame_graph::Connection) -> bool {
        self.open
            && self.saved.is_none()
            && self.inventory.is_none()
            && self.processes.is_none()
            && self.device_mounts.is_none()
            && self.expanded[resource as usize]
            && self.connection
                == Some(Connection {
                    pane: source.pane,
                    generation: source.generation,
                })
    }

    fn process_scope(&self) -> ProcessScope {
        if self.spike.collecting() {
            return self.spike.process_scope();
        }
        if self.spike.process_scope() == ProcessScope::Storage
            || self
                .processes
                .as_ref()
                .is_some_and(process_list::Browser::wants_storage)
        {
            ProcessScope::Storage
        } else if self.processes.is_some()
            || self.expanded[Resource::Cpu as usize]
            || self.expanded[Resource::Memory as usize]
        {
            ProcessScope::Basic
        } else {
            ProcessScope::None
        }
    }

    fn set_expanded(&mut self, index: usize, open: bool) {
        let was_sampling_processes = self.process_scope();
        self.expanded[index] = open;
        if index == Resource::Disk as usize
            && !open
            && self.device_mounts.is_none()
            && self.spike_scan().is_none()
        {
            if self.inline_scan_watch().is_some() {
                self.spike.cancel_wait();
            }
            self.disk = None;
        }
        self.adjust_process_sampling(was_sampling_processes);
    }

    fn adjust_process_sampling(&mut self, previous: ProcessScope) {
        let next = self.process_scope();
        if next == previous {
            return;
        }
        let now = Instant::now();
        let canceled = self.pending.as_ref().is_some_and(|pending| {
            pending.processes != next
                && pending.processes != ProcessScope::None
                && (next == ProcessScope::None || pending.processes == ProcessScope::Storage)
        });
        if canceled {
            self.pending = None;
        }
        self.sampling.scope_changed(next, canceled, now);
    }

    fn open_processes(&mut self, ranking: Option<process_list::Order>) {
        if self.connection.is_some()
            && self.saved.is_none()
            && self.inventory.is_none()
            && self.device_mounts.is_none()
            && self.processes.is_none()
        {
            self.disk = None;
            self.processes = Some(match ranking {
                Some(order) => process_list::Preferences::ranked(order).open(self.reading.as_ref()),
                None => self.process_preferences.open(self.reading.as_ref()),
            });
        }
    }

    fn process_action(&mut self, action: process_list::Action) {
        use process_list::Action;
        let was = self.process_scope();
        match action {
            Action::Open => self.open_processes(None),
            Action::OpenStorage(source) if self.resource_is_open(Resource::BlockIo, source) => {
                self.open_processes(Some(process_list::Order::Storage));
            }
            Action::OpenMajorFaults(source) if self.resource_is_open(Resource::Memory, source) => {
                self.open_processes(Some(process_list::Order::MajorFaults));
            }
            Action::AcrossTabs(visit, enabled) => {
                if self.connection.is_some()
                    && !self.sampling.paused()
                    && (!enabled || self.recent.has_watch_slot())
                    && let Some(browser) = self.process_browser(&visit)
                {
                    browser.set_across_tabs(enabled);
                }
            }
            Action::WatchEarlier(visit, query, enabled) => {
                if self.connection.is_some()
                    && !self.sampling.paused()
                    && let Some(browser) = self.process_browser(&visit)
                {
                    browser.watch_earlier(&query, enabled);
                }
            }
            Action::WatchMatch(visit, query, enabled) => {
                if self.connection.is_some()
                    && !self.sampling.paused()
                    && let Some(browser) = self.process_browser(&visit)
                {
                    browser.watch_match(&query, enabled);
                }
            }
            Action::CopyTable(visit, revision) => {
                if let Some(reading) = self.reading.as_ref() {
                    let stamp = reading
                        .timestamp
                        .format("%Y-%m-%d %H:%M:%S %:z")
                        .to_string();
                    if self.connection.is_some()
                        && let Some(browser) = self.process_browser(&visit)
                    {
                        browser.copy_table(&revision, &stamp);
                    }
                }
            }
            Action::Back(visit)
                if self.processes.as_ref().is_some_and(|browser| {
                    browser.inspection().is_none() && Arc::ptr_eq(&browser.visit, &visit)
                }) =>
            {
                self.processes = None;
            }
            _ => {
                if let Some(browser) = &mut self.processes
                    && self.connection.is_some()
                {
                    browser.edit(action, &mut self.process_preferences);
                }
            }
        }
        self.adjust_process_sampling(was);
    }

    fn process_browser(&mut self, visit: &Arc<()>) -> Option<&mut process_list::Browser> {
        self.processes
            .as_mut()
            .filter(|browser| browser.inspection().is_none() && Arc::ptr_eq(&browser.visit, visit))
    }

    fn finish(
        &mut self,
        result: Result<Box<Snapshot>, String>,
        pending: Pending,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Option<(Connection, SampleMatch)> {
        let connection = self.connection?;
        let mut matched = None;
        let now = Instant::now();
        match result {
            Ok(snapshot) if self.spike.collecting() => {
                let finished = self.reading.as_mut().is_none_or(|trigger| {
                    trigger.collect_interval(snapshot, &mut self.history, &pending, connection, ctx)
                });
                self.error = None;
                self.sampling.completed(
                    pending.slot_at,
                    pending.processes,
                    self.spike.process_scope(),
                    now,
                );
                if finished {
                    self.finish_capture();
                }
            }
            Ok(snapshot) => {
                if self.disk.as_ref().is_some_and(|disk| {
                    !disk.valid_for_sample(
                        &snapshot,
                        self.reading
                            .as_ref()
                            .map(|reading| reading.snapshot.as_ref()),
                    )
                }) || self
                    .device_mounts
                    .as_ref()
                    .is_some_and(|mounts| !mounts.available(&snapshot))
                {
                    self.disk = None;
                }
                let mut reading = Reading::new(
                    Arc::from(snapshot),
                    &mut self.history,
                    resource_history::SampleTime {
                        slot_at: pending.slot_at,
                        observed_at: now,
                    },
                    pending.started_at,
                    self.reading.as_ref().map(Reading::latest_sample),
                    connection,
                    ctx.sender(),
                );
                if self.network_history.as_ref().is_some_and(|id| {
                    reading
                        .network
                        .as_ref()
                        .is_none_or(|rows| !rows.contains(id))
                }) {
                    self.network_history = None;
                }
                if self.disk_history.as_ref().is_some_and(|id| {
                    reading
                        .block_io
                        .as_ref()
                        .is_none_or(|rows| !rows.contains(id))
                }) {
                    self.disk_history = None;
                }
                if self.section() == Some(Section::Overview)
                    && let Some(trigger) = self.spike.observe(&reading)
                {
                    matched = Some((connection, SampleMatch::Spike(trigger.hit)));
                    self.show_spike_history(trigger, &reading);
                    if !self.spike.begin_capture(&mut reading, pending.slot_at) {
                        self.set_sampling_paused(true);
                    }
                }
                self.reading = Some(reading);
                if let Some(browser) = &mut self.processes {
                    browser.replace(self.reading.as_ref());
                    if let Some(count) = browser.hold_match() {
                        matched = Some((connection, SampleMatch::Processes(count)));
                        self.set_sampling_paused(true);
                    }
                }
                self.error = None;
                let requested = self.process_scope();
                self.sampling
                    .completed(pending.slot_at, pending.processes, requested, now);
            }
            // Closing the original shell can invalidate its sample lease while
            // a sibling is still connected. Retry on the current pane.
            Err(_) if pending.source != connection => {
                self.spike.reset_progress();
                self.refresh_live_sample();
            }
            Err(error) => self.sample_failed(error, now),
        }
        matched
    }

    fn sample_failed(&mut self, error: String, now: Instant) {
        self.spike.reset_progress();
        self.history.interrupt();
        self.error = Some(error);
        self.sampling.failed(now);
    }

    fn refresh_live_sample(&mut self) {
        self.sampling.refresh();
    }
}

impl Reading {
    fn new(
        snapshot: Arc<Snapshot>,
        history: &mut resource_history::History,
        sample_time: resource_history::SampleTime,
        started_at: chrono::DateTime<chrono::FixedOffset>,
        previous: Option<&Self>,
        connection: Connection,
        sender: LocalSender<Message>,
    ) -> Self {
        let previous = previous.filter(|before| snapshot.can_compare_counters(&before.snapshot));
        let before = previous.map(|reading| &reading.snapshot);
        let network = snapshot
            .network
            .as_ref()
            .map(|network| network::Rows::new(network, previous));
        let mounts = disk::MountRows::new(
            &snapshot.mounts,
            snapshot.block_io.as_ref(),
            previous.map(|before| &before.mounts),
            connection,
            sender,
        );
        let block_io = snapshot
            .block_io
            .as_ref()
            .map(|sample| block_io::Rows::new(sample, &mounts, previous));
        let timestamp = chrono::Local::now().fixed_offset();
        let (current_oom, oom_increase) = oom::observe(&snapshot, previous, started_at, timestamp);
        let rankings = match &snapshot.processes {
            Processes::Sample(sample) => {
                let previous = before.and_then(|before| match &before.processes {
                    Processes::Sample(previous) => Some(previous),
                    _ => None,
                });
                let measurements = sample.readings(previous);
                let cpu = measurements.top_cpu().map(|ranked| {
                    ranked
                        .into_iter()
                        .map(|(process, usage)| ranked_process(process, usage))
                        .collect()
                });
                let memory = sample
                    .top_memory()
                    .into_iter()
                    .map(|process| ranked_process(process, process.resident_bytes))
                    .collect();
                Some(Rankings {
                    cpu,
                    memory,
                    cpu_partial: sample.partial
                        || previous.is_some_and(|previous| previous.partial),
                    memory_partial: sample.partial,
                    process_rows: measurements
                        .iter()
                        .map(|(process, cpu)| {
                            process_list::Row::from_reading(
                                process,
                                cpu,
                                measurements.storage_rates(process),
                                measurements.major_millifaults_per_second(process),
                            )
                        })
                        .collect(),
                    storage: sample.readable_storage().map(|readable| {
                        process_list::StorageCoverage {
                            readable,
                            elapsed: measurements.storage_elapsed(),
                        }
                    }),
                })
            }
            _ => None,
        };
        let sample = history.observe(
            sample_time,
            resource_history::Observation {
                timestamp,
                oom_increase: current_oom,
                rankings: rankings.as_ref(),
            },
            &snapshot,
            before.map(Arc::as_ref),
            network.iter().flat_map(network::Rows::measurements),
            block_io.iter().flat_map(block_io::Rows::measurements),
        );
        Self {
            after: None,
            snapshot,
            previous_snapshot: previous.map(|before| before.snapshot.clone()),
            previous_timestamp: previous.map(|before| before.timestamp),
            cpu: sample.total,
            core_usage: sample.cores,
            network_peak: sample.window.network_peak().map(Arc::new),
            history: sample.window,
            // A journal bundle must match the whole interval saved in history.
            // Only the fresh delta above contributes to the next history update.
            oom_increase: sample.oom_interval.or(oom_increase),
            mounts,
            network,
            block_io,
            rankings,
            started_at,
            timestamp,
        }
    }
}

impl Panel {
    fn section(&self) -> Option<Section> {
        if !self.open
            || self.saved.is_some()
            || self.handles.is_some()
            || self.process_inspection.is_some()
            || self.log_inspection.is_some()
            || self.command_logs.is_some()
            || self.device_mounts.is_some()
            || self.spike_scan().is_some()
        {
            return None;
        }
        if let Some(inventory) = &self.inventory {
            return inventory.section();
        }
        match &self.processes {
            Some(processes) => processes
                .inspection()
                .is_none()
                .then_some(Section::Processes),
            None => Some(Section::Overview),
        }
    }
}

impl Section {
    fn tabs(self, connected: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let tab = |column, section, title: &'static str, name: &'static str| {
            let active = section == self;
            let content = if section == Self::Overview {
                FontIcon::new()
                    .glyph("\u{e80f}")
                    .tooltip_with(title_tools::below(name))
            } else {
                TextBlock::new()
                    .text(title)
                    .font_size(12.0)
                    .text_trimming(TextTrimming::CharacterEllipsis)
                    .tooltip_with(title_tools::below(title))
            };
            Grid::new().grid_column(column).children((
                Button::new()
                    .automation_name(name)
                    .style(if active {
                        ButtonStyle::Default
                    } else {
                        ButtonStyle::Subtle
                    })
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .height(34.0)
                    .padding(Thickness::xy(2.0, 3.0))
                    .is_enabled(connected || section == Self::Overview)
                    .on_click(ctx.callback(move |_| Message::Health(Action::Switch(self, section))))
                    .content(content),
                if active {
                    Border::new()
                        .height(3.0)
                        .width(22.0)
                        .corner_radius(1.5)
                        .vertical_alignment(VerticalAlignment::Bottom)
                        .background(Color::rgb(137, 195, 240))
                        .into()
                } else {
                    View::empty()
                },
            ))
        };
        Border::new()
            .grid_row(1)
            .margin(Thickness::new(10.0, 0.0, 10.0, 6.0))
            .corner_radius(6.0)
            .background(Color::rgb(29, 31, 35))
            .padding(2.0)
            .content(
                Grid::new()
                    .columns([
                        GridLength::Pixel(32.0),
                        GridLength::Star(1.1),
                        GridLength::STAR,
                        GridLength::Star(1.15),
                    ])
                    .children((
                        tab(
                            0,
                            Self::Overview,
                            "",
                            if self == Self::Overview {
                                "Health overview"
                            } else {
                                "Back to Health"
                            },
                        ),
                        tab(1, Self::Processes, "Processes", process_list::TITLE),
                        tab(2, Self::Services, "Services", "Systemd services"),
                        tab(3, Self::Containers, "Containers", "Docker containers"),
                    )),
            )
    }
}

fn ranked_process(process: &Process, amount: u64) -> RankedProcess {
    let name = diagnostics::safe_text(&process.name);
    RankedProcess {
        pid: process.pid,
        started: process.start_ticks(),
        name: if name.is_empty() { "—".into() } else { name },
        amount,
    }
}

pub(super) fn ranking_row(pid: &str, name: &str, value: &str, header: bool) -> View {
    let cell = |column, text: &str| {
        let cell = TextBlock::new()
            .grid_column(column)
            .text(text)
            .font_size(if header { 12.0 } else { 13.0 })
            .text_trimming(TextTrimming::CharacterEllipsis)
            .horizontal_alignment(if column == 2 {
                HorizontalAlignment::Right
            } else {
                HorizontalAlignment::Stretch
            });
        let cell = if header {
            cell.font_weight(FontWeight::SEMI_BOLD)
                .foreground(Color::rgb(181, 201, 222))
        } else {
            cell
        };
        cell.tooltip_with(title_tools::below(text))
    };
    Border::new()
        .background(if header {
            Color::rgb(42, 47, 54)
        } else {
            Color::rgb(35, 37, 41)
        })
        .padding(Thickness::xy(5.0, 4.0))
        .content(
            Grid::new()
                .columns([
                    GridLength::Pixel(54.0),
                    GridLength::STAR,
                    GridLength::Pixel(72.0),
                ])
                .column_spacing(4.0)
                .children((cell(0, pid), cell(1, name), cell(2, value))),
        )
}

pub(super) fn process_button(
    content: View,
    label: String,
    enabled: bool,
    click: windows_reactor::Callback<()>,
) -> View {
    Grid::new().children((
        content,
        Button::new()
            .automation_name(&label)
            .style(ButtonStyle::Subtle)
            .is_enabled(enabled)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .vertical_alignment(VerticalAlignment::Stretch)
            .padding(Thickness::xy(0.0, 0.0))
            .on_click(click)
            .content("")
            .tooltip_with(title_tools::below(label)),
    ))
}

fn process_ranking(
    health: &Panel,
    reading: &Reading,
    cpu: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let (title, measurement) = if cpu {
        ("Top CPU processes", "100% is one logical CPU")
    } else {
        (
            "Top memory processes",
            "Resident memory includes shared pages",
        )
    };
    let (rows, partial, status) = match (&reading.rankings, &reading.snapshot.processes) {
        (Some(ranked), _) if cpu => (
            ranked.cpu.as_deref().unwrap_or_default(),
            ranked.cpu_partial,
            if ranked.cpu.is_some() {
                "No CPU activity in sampled processes"
            } else {
                "Waiting for a second process sample…"
            },
        ),
        (Some(ranked), _) => (
            ranked.memory.as_ref(),
            ranked.memory_partial,
            "No resident memory reported",
        ),
        (None, Processes::Unavailable) => (&[][..], false, "Process readings are unavailable"),
        (None, _) => (&[][..], false, "Waiting for process data…"),
    };
    StackPanel::new()
        .margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
        .spacing(4.0)
        .keyed_children(
            [
                KeyedView::new(
                    "heading",
                    health.ranking_item(cpu, None, TextBlock::new().text(title).into(), ctx),
                ),
                KeyedView::new("measurement", caption(measurement)),
            ]
            .into_iter()
            .chain(partial.then(|| KeyedView::new("partial", caption("Partial process sample"))))
            .chain(
                rows.is_empty()
                    .then(|| KeyedView::new("status", caption(status))),
            )
            .chain((!rows.is_empty()).then(|| {
                KeyedView::new(
                    "columns",
                    ranking_row("PID", "Name", if cpu { "CPU %" } else { "RSS" }, true),
                )
            }))
            .chain(rows.iter().map(|row| {
                let key = format!("ranked-{}-{}", row.pid, row.started);
                let content = ranking_row(&row.pid.to_string(), &row.name, &row.value(cpu), false);
                let Some(Connection { pane, generation }) = health.connection else {
                    return KeyedView::new(key, content);
                };
                let target = RankedTarget {
                    source: flame_graph::Connection { pane, generation },
                    cpu,
                    pid: row.pid,
                    started: row.started,
                };
                let metric = if cpu { "CPU" } else { "memory" };
                let label = format!("Inspect {metric} process {} · PID {}", row.name, row.pid);
                KeyedView::new(
                    key,
                    health.ranking_item(
                        cpu,
                        Some(row),
                        process_button(
                            content,
                            label,
                            true,
                            ctx.callback(move |_| {
                                Message::Health(Action::Processes(process_list::Action::Details(
                                    process_list::details::Action::Ranked(target),
                                )))
                            }),
                        ),
                        ctx,
                    ),
                )
            })),
        )
}

fn percent(value: Option<u8>) -> String {
    value.map_or_else(|| "Measuring…".into(), |value| format!("{value}%"))
}

fn memory_activity_view(reading: &Reading) -> View {
    let rates = reading
        .snapshot
        .memory_activity(reading.previous_snapshot.as_deref());
    if !rates.available() {
        return caption("No comparable swap or fault readings").into();
    }
    StackPanel::new().keyed_children(
        w11term::ssh::health::memory_activity::Metric::ALL
            .into_iter()
            .map(|metric| {
                let value = rates
                    .get(metric)
                    .map_or_else(|| "—".into(), |value| metric.format(value));
                KeyedView::new(metric.label(), detail(metric.label(), &value))
            }),
    )
}

fn detail(label: &str, value: &str) -> View {
    detail_with_caption(label, caption(value).into())
}

fn detail_with_caption(label: &str, subtitle: View) -> View {
    StackPanel::new()
        .spacing(2.0)
        .margin(Thickness::xy(0.0, 4.0))
        .children((
            TextBlock::new()
                .text(label)
                .text_trimming(TextTrimming::CharacterEllipsis)
                .tooltip_with(title_tools::below(label)),
            subtitle,
        ))
}

// The log reader and the multi-file timeline show the same signed seconds.
fn log_elapsed(delta: chrono::TimeDelta) -> String {
    if delta.is_zero() {
        return "0 s".into();
    }
    let sign = if delta < chrono::TimeDelta::zero() {
        "−"
    } else {
        "+"
    };
    let elapsed = delta.abs();
    let seconds = elapsed.num_seconds();
    let fraction = elapsed.subsec_nanos();
    if fraction == 0 {
        format!("{sign}{seconds} s")
    } else {
        let digits = format!("{fraction:09}");
        format!("{sign}{seconds}.{} s", digits.trim_end_matches('0'))
    }
}

fn caption(value: &str) -> TextBlock {
    TextBlock::new()
        .text(value)
        .font_size(12.0)
        .foreground(Color::rgb(184, 184, 184))
        .text_wrapping(TextWrapping::Wrap)
}

fn journal_severity_combo(severity: JournalSeverity) -> ComboBox {
    ComboBox::new()
        .items_source(JournalSeverity::OPTIONS.map(JournalSeverity::label))
        .selected_index(
            JournalSeverity::OPTIONS
                .iter()
                .position(|option| *option == severity),
        )
}

impl TerminalApp {
    fn can_reveal_health_path(&self, source: Connection) -> bool {
        matches!(
            self.tabs.active().map(|tab| &tab.page),
            Some(Page::Terminal(live))
                if live.session.pane_id == source.pane
                    && live.session.health_connection_generation() == Some(source.generation)
                    && live.files.can_reveal_path()
        )
    }

    pub(super) fn health_back_message(&self) -> Option<Message> {
        let panel = &self.health;
        if let Some(draft) = &panel.trace_draft {
            return draft.back_message();
        }
        if let Some(saved) = &panel.saved {
            return Some(saved.back_message(panel.log_comparison_origin));
        }
        if self.reviewing_comparison_log() {
            return Some(Message::Health(Action::BackFromComparisonLog(
                panel.log_search_id()?,
            )));
        }
        if panel.sftp_review.is_some() || self.reviewing_local_log() {
            return None;
        }
        let action = if panel.log_inspection.is_none()
            && let Some(handles) = &panel.handles
        {
            Action::ProcessHandles(process_handles::Action::Back(handles.visit.clone()))
        } else if panel.log_inspection.is_none()
            && let Some(tool) = &panel.process_inspection
        {
            tool.back_action()
        } else if panel.inventory.is_some() {
            Action::Inventory(inventory::Action::Back)
        } else if let Some(processes) = &panel.processes {
            Action::Processes(if let Some(details) = processes.inspection() {
                details.back_action()
            } else {
                process_list::Action::Back(processes.visit.clone())
            })
        } else if let Some(ticket) = panel.inline_scan_watch() {
            Action::Disk(disk::Action::CancelWatch(ticket.clone()))
        } else if let Some(disk) = &panel.disk {
            Action::Disk(disk.back_action())
        } else if let Some(mounts) = &panel.device_mounts {
            Action::Disk(mounts.back_action())
        } else {
            Action::Close
        };
        Some(Message::Health(action))
    }

    pub(super) fn close_health(&mut self) {
        self.health.close(&mut self.diagnostic_control);
    }

    fn show_files_from_health(
        &mut self,
        source: Connection,
        action: FileAction,
        ctx: &ComponentContext<Self>,
    ) {
        self.health.resize.close();
        self.health.open = false;
        self.health.process_return_row = None;
        self.file_action(action, ctx);
        if let Some(id) = self.tabs.active_id()
            && let Some(Page::Terminal(live)) = self.tabs.get_mut(id).map(|tab| &mut tab.page)
            && live.session.pane_id == source.pane
            && live.files.open
        {
            live.files.begin_parent_visit();
            self.health.files_return = Some(source);
        } else {
            self.health.open = true;
        }
    }

    pub(super) fn files_from_health(&self, pane: u64, generation: Option<u64>) -> bool {
        self.health
            .files_return
            .is_some_and(|source| source.pane == pane && generation == Some(source.generation))
    }

    pub(super) fn resume_health_after_files(&mut self, pane: u64, generation: Option<u64>) {
        let Some(source) = self
            .health
            .files_return
            .take_if(|source| source.pane == pane)
        else {
            return;
        };
        if generation == Some(source.generation) {
            self.health.open = true;
        } else {
            self.close_health();
        }
    }

    fn start_live_health(&mut self, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.show_live_health(ctx);
    }

    fn show_live_health(&mut self, ctx: &ComponentContext<Self>) {
        self.health.open = true;
        let sender = ctx.sender();
        self.health.timer = crate::ui_timer::RetryTimer::with_next_delay(1000, move || {
            sender.send(Message::Health(Action::Poll));
            1000
        })
        .ok();
    }

    pub(super) fn health_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Open if !self.health.open || self.health.saved.is_some() => {
                self.start_live_health(ctx);
            }
            Action::Close if self.reviewing_comparison_log() => {
                // Closing just the local preview leaves the existing Back
                // route to the exact log and its parent inspection intact.
                if let Some(id) = self.tabs.active_id() {
                    self.preserve_health_for_capture(Capture::Inspection(id));
                }
            }
            Action::Close => {
                let saved = self.health.showing_snapshot();
                self.close_health();
                if saved {
                    self.close_empty_diagnostics_window(ctx);
                }
            }
            Action::Switch(from, to) if self.health.section() == Some(from) && from != to => {
                if to != Section::Overview && self.health.connection.is_none() {
                    return;
                }
                if self.health.inventory.take().is_some() {
                    self.health.refresh_live_sample();
                }
                if let Some(processes) = &self.health.processes {
                    self.health
                        .process_action(process_list::Action::Back(processes.visit.clone()));
                }
                match to {
                    Section::Overview => (),
                    Section::Processes => self.health.process_action(process_list::Action::Open),
                    Section::Services => self.health_inventory_action(
                        inventory::Action::Open(inventory::Kind::Systemd),
                        ctx,
                    ),
                    Section::Containers => self.health_inventory_action(
                        inventory::Action::Open(inventory::Kind::Docker),
                        ctx,
                    ),
                }
            }
            Action::Poll => {
                self.health.recent.prune();
                if matches!(
                    self.health.section(),
                    Some(Section::Overview | Section::Processes)
                ) {
                    self.poll_background_watches(ctx);
                }
            }
            Action::FocusBackgroundWatch(from, visit)
                if self.tabs.active_id() == Some(from)
                    && matches!(
                        self.health.section(),
                        Some(Section::Overview | Section::Processes)
                    ) =>
            {
                self.focus_background_watch(&visit, ctx);
            }
            Action::CancelBackgroundWatch(id) => self.health.recent.cancel_watch(&id),
            Action::Refresh(source)
                if self.health.can_control_sampling(source)
                    && self.health.pending.is_none()
                    && !self.health.spike.collecting() =>
            {
                self.health.sampling.request_reading();
                self.health.spike.release();
                if let Some(browser) = &mut self.health.processes {
                    browser.unlink_review();
                    browser.release_match();
                }
            }
            Action::PauseSampling(source, paused)
                if self.health.can_control_sampling(source) && !self.health.spike.collecting() =>
            {
                self.health.spike = Default::default();
                if let Some(browser) = &mut self.health.processes {
                    browser.clear_watch();
                    browser.unlink_review();
                }
                self.health.set_sampling_paused(paused);
            }
            Action::Spike(source, edit) if self.health.spike_source() == Some(source) => {
                if !matches!(edit, spike::Edit::AcrossTabs(true))
                    || self.health.recent.has_watch_slot()
                {
                    self.health.edit_spike(edit);
                }
            }
            Action::InspectSpike(request) => self.inspect_spike(request, ctx),
            Action::Expanded(index, open) => self.health.set_expanded(index, open),
            Action::CorePage(page) => self.health.core_page = page,
            Action::Disk(action)
                if self.health.inventory.is_none() && self.health.processes.is_none() =>
            {
                self.health_disk_action(action, ctx)
            }
            Action::Inventory(action) if self.health.device_mounts.is_none() => {
                self.health_inventory_action(action, ctx)
            }
            Action::Control(action) => self.health_control_action(action, ctx),
            Action::GroupComparison(target, action) => {
                self.group_comparison_action(target, action, ctx);
            }
            Action::GroupSaved(action) => self.group_saved_action(action, ctx),
            Action::Processes(process_list::Action::Capture(visit, pid, started, tool))
                if self.health.open && self.health.inventory.is_none() =>
            {
                if let Some((pid, Connection { pane, generation }, _)) =
                    self.selected_health_process(&visit, pid, started)
                {
                    self.capture_health_process(
                        flame_graph::Connection { pane, generation },
                        pid,
                        started,
                        tool,
                    );
                }
            }
            Action::Processes(process_list::Action::Journal(visit, pid, started))
                if self.health.open && self.health.inventory.is_none() =>
            {
                self.open_process_service_journal(&visit, pid, started);
            }
            Action::Processes(process_list::Action::ReviewPage(visit, revision, page, target))
                if self.health.open && self.health.inventory.is_none() =>
            {
                if self.health.sampling.paused()
                    && self.health.pending.is_none()
                    && let Some(source) = self.health.connection
                    && let Some(session) = self.triage_session()
                    && session.pane_id == source.pane
                    && session.health_connection_generation() == Some(source.generation)
                    && let Some(browser) = self.health.process_browser(&visit)
                    && let Some((text, key)) = browser.review_page(&revision, page)
                {
                    let origin = browser.link_review(source, key);
                    self.review_process_page(text, origin, target, ctx);
                }
            }
            Action::Processes(process_list::Action::Details(action))
                if self.health.open && self.health.inventory.is_none() =>
            {
                self.process_details_action(action, ctx);
            }
            Action::Processes(action) if self.health.open && self.health.inventory.is_none() => {
                self.health.process_action(action)
            }
            Action::CaptureInspected(owner, tool) => self.capture_inspected_process(&owner, tool),
            Action::ReviewProcessChecks(owner, origin, pid, started) => {
                if self.inspection_checks_origin() == Some(origin)
                    && let Some((_, current_pid, current_start)) = self.inspected_process(&owner)
                    && (current_pid, current_start) == (pid, started)
                {
                    self.review_health_checks(
                        origin,
                        w11term::ssh::health::process_scratchpad_checks(pid, started),
                        ctx,
                    );
                }
            }
            Action::InspectedShell(owner, origin, destination) => {
                self.open_inspected_shell(&owner, origin, destination, ctx)
            }
            Action::ProcessArguments(owner, edit) => self.edit_process_arguments(&owner, edit, ctx),
            Action::RevealProcessRow(ticket) => self.reveal_process_row(&ticket),
            Action::ReviewTriage(source) => self.review_health_triage(source),
            Action::ReturnFromCapture => self.resume_after_capture(ctx),
            Action::ShowExecutable(owner, path) => self.check_executable(owner, path, ctx),
            Action::ExecutableChecked(ticket, result) => {
                self.executable_checked(ticket, result, ctx)
            }
            Action::InspectedService(owner, destination) => {
                self.open_inspected_service(&owner, destination)
            }
            Action::ProcessHandles(action)
                if self.health.open || self.health.files_return.is_some() =>
            {
                self.process_handles_action(action, ctx);
            }
            Action::ProcessInspection(action)
                if self.health.open
                    && (self.health.saved.is_none()
                        || matches!(
                            action,
                            process_inspection::Action::StorageSample(..)
                                | process_inspection::Action::ThreadSample(..)
                                | process_inspection::Action::MemorySample(..)
                                | process_inspection::Action::Loaded(..)
                        )) =>
            {
                self.process_inspection_action(action, ctx);
            }
            Action::SavedProcessMemory(action) => self.process_memory_review_action(action, ctx),
            Action::SavedPeakJournal(request) => self.open_saved_peak_journal(request),
            Action::SavedProcessStorageLoaded(ticket, result) => {
                self.saved_process_storage_history_loaded(ticket, result, ctx);
            }
            Action::ProcessStorageHistory(action) => {
                self.process_storage_history_action(action, ctx)
            }
            Action::CaptureInterface(source, id) => self.capture_health_interface(source, id),
            Action::ToggleNetworkHistory(source, id) => self.toggle_network_history(source, id),
            Action::CheckInterface(origin, interface) => {
                if self.inspection_checks_origin() == Some(origin)
                    && self.health.inspected_interface().as_ref() == Some(&interface)
                {
                    self.health.prefer_disk_checks = false;
                    self.review_health_checks(origin, interface.scratchpad_checks(), ctx);
                }
            }
            Action::CheckOverview(origin, checks) => {
                let resource = match checks {
                    OverviewChecks::Cpu => Resource::Cpu,
                    OverviewChecks::Memory => Resource::Memory,
                    OverviewChecks::Pressure(requested) => {
                        // A later Health sample may have changed the available files.
                        let current = self.health.reading.as_ref().and_then(|reading| {
                            w11term::ssh::triage_intervals::PressureChecks::available(
                                &reading.snapshot.pressure,
                            )
                        });
                        if current != Some(requested) {
                            return;
                        }
                        Resource::Pressure
                    }
                };
                let source = flame_graph::Connection {
                    pane: origin.pane,
                    generation: origin.connection,
                };
                if self.inspection_checks_origin() == Some(origin)
                    && self.health.resource_is_open(resource, source)
                    && self.health.reading.is_some()
                {
                    self.review_health_checks(origin, checks.commands(), ctx);
                }
            }
            Action::CheckBlockDevice(origin, device) => {
                if self.inspection_checks_origin() == Some(origin)
                    && self.health.inspected_block_device().as_ref() == Some(&device)
                {
                    self.health.prefer_disk_checks = true;
                    self.review_health_checks(origin, device.scratchpad_checks(), ctx);
                }
            }
            Action::ToggleDiskHistory(source, id) => self.toggle_disk_history(source, id),
            Action::OpenOomJournal(request) => {
                self.open_oom_journal(request);
            }
            Action::InterruptionJournal(request) => self.open_interruption_journal(request),
            Action::SaveSnapshot(source) => self.save_health_snapshot(source, ctx),
            Action::SaveHistory(source) => self.save_health_history(source, ctx),
            Action::InspectRecent(source, peak) => self.inspect_recent_health(source, peak, ctx),
            Action::Recording(action) => self.health_recording_action(action, ctx),
            Action::CompareLive(source) => self.compare_live_health(source, ctx),
            Action::LiveComparisonLoaded(ticket, result) => {
                self.live_health_comparison_loaded(ticket, result, ctx);
            }
            Action::ReturnFromLiveComparison(visit) => {
                self.return_from_live_comparison(&visit, ctx)
            }
            Action::ExportSavedComparison(visit) => {
                self.export_saved_health_comparison(&visit, ctx)
            }
            Action::SaveComparisonArchive(visit) => {
                self.save_health_comparison_archive(&visit, ctx)
            }
            Action::ReviewSavedSection(visit, index, filtered, target) => {
                self.review_saved_health_section(&visit, index, filtered, target, ctx)
            }
            Action::SavedExpanded(visit, index, open) => {
                if let Some(saved::ViewState::Ready {
                    visit: current,
                    expanded,
                    ..
                }) = &mut self.health.saved
                    && Arc::ptr_eq(current, &visit)
                    && let Some(value) = expanded.get_mut(index)
                {
                    *value = open;
                }
            }
            Action::SavedChangesOnly(visit, filtered) => {
                if let Some(saved::ViewState::Ready {
                    visit: current,
                    changes_only,
                    ..
                }) = &mut self.health.saved
                    && Arc::ptr_eq(current, &visit)
                {
                    *changes_only = filtered;
                }
            }
            Action::SavedLoaded(ticket, result) => self.health_snapshot_loaded(ticket, result, ctx),
            Action::SavedDockerUsage(action) => self.saved_docker_usage_action(action, ctx),
            Action::SavedHistoryLoaded(ticket, result) => {
                self.health_history_loaded(ticket, result, ctx)
            }
            Action::SavedHistoryExpanded(visit, section, open) => {
                self.expand_saved_health_history(&visit, section, open)
            }
            Action::OpenOomBundleJournal(visit, line) => {
                self.inspect_oom_bundle_journal(&visit, line, ctx)
            }
            Action::OomComparison(action) => self.oom_comparison_action(action, ctx),
            Action::SavedHistoryInterval(visit, pick) => {
                self.select_saved_health_interval(&visit, pick)
            }
            Action::SavedHistoryPeak(visit, index) => self.jump_to_saved_health_peak(&visit, index),
            Action::SavedHistoryRange(visit, navigation) => {
                self.navigate_health_range(&visit, navigation)
            }
            Action::SavedHistorySource(visit, source) => {
                self.select_saved_history_source(&visit, source)
            }
            Action::BackFromComparisonLog(view) => {
                if self.reviewing_comparison_log()
                    && self.health.log_search_id() == Some(view)
                    && let Some(id) = self.tabs.active_id()
                {
                    self.preserve_health_for_capture(Capture::Inspection(id));
                    self.resume_after_capture(ctx);
                }
            }
            Action::BackFromIntervalLog(view) => {
                if self.reviewing_interval_log() && self.health.log_search_id() == Some(view) {
                    self.return_from_saved_health_logs();
                }
            }
            Action::ReviewSavedHistoryInterval(visit, review) => {
                self.review_saved_health_interval(&visit, review, ctx)
            }
            Action::SavedIntervalLogs(request) => self.open_health_interval_logs(request),
            Action::SavedLogLoaded(ticket, result) => {
                self.saved_health_log_loaded(ticket, result, ctx)
            }
            Action::ToggleSavedHistoryBaseline(visit) => self.toggle_saved_health_baseline(&visit),
            Action::CompareSavedHistoryIntervals(visit, selected, other) => {
                self.compare_saved_health_intervals(&visit, selected, other)
            }
            Action::SavedHistoryChangesOnly(visit, enabled) => self
                .set_saved_history_filter(&visit, |inspection| inspection.changes_only = enabled),
            Action::SavedHistoryProcessReview(visit, review, enabled) => {
                self.toggle_process_review(&visit, review, enabled)
            }
            Action::SavedHistoryTrace(visit, action) => self.trace_saved_process(&visit, action),
            Action::SavedProcessSearch(visit, action) => {
                self.search_saved_processes(&visit, action)
            }
            Action::SavedHistoryFullRange(visit, enabled) => {
                self.set_saved_history_filter(&visit, |inspection| inspection.full_range = enabled)
            }
            Action::ExportSavedHistoryIntervals(visit) => {
                self.export_saved_health_intervals(&visit, ctx)
            }
            Action::SavedHistoryOomBudget(visit, action) => {
                self.saved_history_oom_budget(&visit, action, ctx)
            }
            Action::HistoryComparison(action) => self.health_history_comparison_action(action, ctx),
            Action::LogComparison(action) => self.health_log_comparison_action(action, ctx),
            Action::LogTimeline(action) => self.health_log_timeline_action(action, ctx),
            Action::ReturnFromSavedLog(ticket) => self.return_from_saved_log(&ticket, ctx),
            Action::LocateSavedLogBookmark(visit) => self.locate_saved_log_bookmark(&visit, ctx),
            Action::SavedLogBookmarkLocated(visit, result) => {
                self.saved_log_bookmark_located(&visit, result, ctx)
            }
            Action::Resize(epoch, action) => self.resize_health(epoch, action),
            Action::Sample(ticket, result)
                if self
                    .health
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, &ticket)) =>
            {
                let pending = self.health.pending.take().unwrap();
                if let Some((source, matched)) = self.health.finish(result, pending, ctx)
                    && let Some(session) = self.triage_session()
                    && session.pane_id == source.pane
                    && session.health_connection_generation() == Some(source.generation)
                {
                    matched.record(session, source.generation);
                }
            }
            Action::Sample(ticket, result) => self.finish_background_watch(&ticket, result, ctx),
            _ => {}
        }
    }

    fn select_health_connection(&mut self, connection: Connection, ctx: &ComponentContext<Self>) {
        let link = self.triage_session().and_then(|session| {
            (session.pane_id == connection.pane)
                .then(|| session.ssh_connection_at(connection.generation))?
        });
        let Some(link) = link else {
            self.health.change_transport(None, None, None);
            return;
        };
        let (host, user, port, _) = link.verified_endpoint();
        self.health.select_live(
            connection,
            diagnostics::ssh_endpoint(user, host, port),
            link.transport_id(),
        );
        self.health.recent.observe(link.transport_changes());
        if let Some(scan) = &mut self.health.disk {
            scan.bind_visit(ctx.sender());
        }
        if let Some(stream) = self
            .health
            .inventory
            .as_ref()
            .and_then(inventory::Browser::active_follow)
            && let Some(session) = self
                .triage_session()
                .filter(|session| session.pane_id == connection.pane)
            && let Ok(target) = session.health_target(connection.generation)
        {
            // Losing a race with retirement leaves the final lines in place.
            // Never restart a finished follow or issue a new exec request.
            stream.move_to_sibling(target);
        }
        if let Some(reading) = &mut self.health.reading {
            // Virtual mount rows capture the original pane in their callbacks.
            reading.mounts = disk::MountRows::new(
                &reading.snapshot.mounts,
                reading.snapshot.block_io.as_ref(),
                Some(&reading.mounts),
                connection,
                ctx.sender(),
            );
        }
    }

    pub(super) fn reconcile_health(&mut self, ctx: &ComponentContext<Self>) {
        if self.health.section() != Some(Section::Overview) {
            self.health.finish_capture();
            self.health.spike.cancel_wait();
        }
        self.health.recent.keep_watches_for(self.health.section());
        self.reconcile_scratchpad_visit(ctx);
        self.release_stale_capture();
        // Closing or moving the source pane can bypass Files' close action.
        // Keep a covered inspector only while its original SSH session exists.
        if self.health.files_return.is_some_and(|source| {
            self.history_log_session(source.pane, source.generation)
                .is_none()
        }) {
            self.close_health();
            return;
        }
        if self
            .health
            .executable
            .as_ref()
            .is_some_and(|check| !check.current(self))
        {
            self.health.executable = None;
        }
        // The local SFTP index belongs to one analysis. Hide the sidebar on
        // other tabs, and release the file when that conversation is replaced.
        if let Some(source) = &self.health.sftp_review {
            let Some(owner) = self.log_review_tab(source.view_id()) else {
                self.close_health();
                return;
            };
            if self.tabs.active_id() != Some(owner) {
                if self.health.open {
                    self.health.resize.close();
                    self.health.open = false;
                }
                return;
            }
            self.health.open = true;
        }
        if !self.health.open {
            return;
        }
        if self.command_reference.open
            || self.diagnostics_open
            || self.triage.open
            || self.flame_graph.open
            || self.packet_capture.open
        {
            self.close_health();
            return;
        }
        if self.health.saved.is_some() {
            return;
        }
        // Analysis can browse a paused document, but must never poll the
        // source connection or switch the document to another active pane.
        if self.health.sftp_review.is_some() {
            return;
        }
        if self.reviewing_local_log() {
            if !self.health.connection.is_some_and(|source| {
                self.history_log_session(source.pane, source.generation)
                    .is_some()
            }) && !self.return_from_saved_health_logs()
            {
                self.close_health();
            }
            return;
        }
        // A saved journal temporarily replaces the browser that owns the live inspector.
        if self.health.log_inspection.is_none() {
            if self
                .health
                .handles
                .as_ref()
                .is_some_and(|handles| !handles.matches_live(&self.health))
            {
                self.health.handles = None;
            }
            if self
                .health
                .process_inspection
                .as_ref()
                .is_some_and(|memory| !memory.matches_live(&self.health))
            {
                self.health.process_inspection = None;
            }
        }
        if let Some(logs) = self.health.command_logs {
            if self.health_log_session().is_some() {
                self.poll_descriptor_watch(ctx);
                self.poll_process_watch(ctx);
                self.reconcile_inventory(logs.source, ctx);
            } else {
                self.close_health();
            }
            return;
        }
        // A log opened beside a Health analysis can load from its verified
        // background SSH session. Leaving the conversation restores normal
        // pane matching. A different terminal must never inherit the pin.
        if self.health.pinned_saved_log.is_some()
            && matches!(
                self.health.log_inspection,
                Some(saved::ViewState::History(_))
            )
            && !self.reviewing_interval_log()
        {
            self.health.pinned_saved_log = None;
        }
        if let Some(source) = self.health.pinned_saved_log {
            if self.health_log_session().is_some() {
                self.poll_descriptor_watch(ctx);
                self.poll_process_watch(ctx);
                self.reconcile_inventory(source, ctx);
            } else {
                self.return_from_saved_health_logs();
            }
            return;
        }
        let connection = self.triage_session().and_then(|session| {
            let generation = session.health_connection_generation()?;
            Some(Connection {
                pane: session.pane_id,
                generation,
            })
        });
        if self.health.connection != connection
            || (connection.is_none() && self.health.transport.is_some())
        {
            // A historical log range belongs to the pane used to open it.
            if self.leave_triage_journal() || self.return_from_saved_health_logs() {
                return;
            }
            if let Some(connection) = connection {
                self.select_health_connection(connection, ctx);
            } else if self.health.transport.is_some()
                && self.triage_session().is_some_and(|session| {
                    matches!(
                        session.events.ssh_connection_phase(),
                        Some(w11term::events::SshConnectionPhase::Connecting)
                    )
                })
            {
                if self.health.connection.is_some() {
                    self.health.suspend_live();
                }
            } else {
                self.health.change_transport(None, None, None);
            }
            if self.health.connection.is_none() {
                return;
            }
        }
        if self.health.trace_draft.is_some() {
            // Keep the inspected sample intact until the user returns or
            // chooses a destination. The draft has its own review channel.
            return;
        }
        let Some(connection) = connection else { return };
        // A tab switch or a delayed UI message can restore this watch before
        // the next timer tick. Check the deadline before starting any probe.
        if self.health.spike.collecting()
            && self
                .health
                .reading
                .as_ref()
                .is_none_or(|r| r.capture_expired(Instant::now()))
        {
            self.health.finish_capture();
        }
        self.poll_descriptor_watch(ctx);
        self.poll_process_watch(ctx);
        if self.health.inventory.is_some() {
            self.reconcile_inventory(connection, ctx);
            return;
        }
        if self
            .health
            .processes
            .as_ref()
            .and_then(process_list::Browser::inspection)
            .is_some_and(process_list::details::Inspection::loading)
        {
            return;
        }
        if self.health.pending.is_some()
            || self
                .health
                .disk
                .as_ref()
                .is_some_and(disk::Navigation::scanning)
            || self.health.sampling.is_waiting(Instant::now())
        {
            return;
        }
        let Some(session) = self.triage_session() else {
            return;
        };
        let target = match session.health_target(connection.generation) {
            Ok(target) => target,
            Err(error) => {
                self.health.sample_failed(error.to_string(), Instant::now());
                return;
            }
        };
        let processes = self.health.process_scope();
        self.health.pending = Some(Self::start_health_probe(
            connection,
            target,
            processes,
            &mut self.health.sampling,
            ctx,
        ));
    }

    fn start_health_probe(
        connection: Connection,
        target: w11term::ssh::health::Target,
        processes: ProcessScope,
        sampling: &mut live_sampling::Schedule,
        ctx: &ComponentContext<Self>,
    ) -> Pending {
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        let slot_at = sampling.begin(processes, Instant::now());
        let pending = Pending {
            source: connection,
            ticket: ticket.clone(),
            _cancel: cancel,
            processes,
            slot_at,
            started_at: chrono::Local::now().fixed_offset(),
        };
        let rejected = Message::Health(Action::Sample(
            ticket.clone(),
            Err("SSH Health worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target
                    .sample_blocking(processes, canceled)
                    .map(Box::new)
                    .map_err(|error| format!("{error:#}"));
                Message::Health(Action::Sample(ticket, result))
            },
            rejected,
        );
        pending
    }

    fn health_view(&self, ctx: &ViewContext<Self>) -> View {
        let health = &self.health;
        if let Some(draft) = &health.trace_draft {
            return draft.view(self, ctx);
        }
        if let Some(saved) = &health.saved {
            return saved.view(self, ctx);
        }
        if self.reviewing_local_log()
            && let Some(view) = self.local_log_review_view(ctx)
        {
            return view;
        }
        let inventory = health.inventory.as_ref();
        let processes = health.processes.as_ref();
        let inspection = processes.and_then(process_list::Browser::inspection);
        let reviewing_journal = health.log_inspection.is_some();
        let handles = health.handles.as_ref().filter(|_| !reviewing_journal);
        let process_tool = health
            .process_inspection
            .as_ref()
            .filter(|_| !reviewing_journal);
        let spike_scan = health.spike_scan();
        let (title, refresh) = if handles.is_some() {
            (process_handles::TITLE, process_handles::REFRESH)
        } else if let Some(tool) = process_tool {
            tool.labels()
        } else if let Some(inventory) = inventory {
            (inventory.title(), inventory.refresh_label())
        } else if inspection.is_some() {
            ("Process details", process_list::REFRESH)
        } else if processes.is_some() {
            (process_list::TITLE, process_list::REFRESH)
        } else if health.device_mounts.is_some() {
            ("Device mounts", "Refresh SSH Health")
        } else if spike_scan.is_some() {
            ("Current disk use", "Refresh SSH Health")
        } else {
            ("Health", "Refresh SSH Health")
        };
        let close = "Close SSH Health";
        let endpoint = health
            .endpoint
            .as_deref()
            .unwrap_or("Select a connected Linux SSH pane");
        let mut body = Vec::new();
        let can_export = self.export.pending.is_none();
        let files_allowed = health
            .connection
            .is_some_and(|source| self.can_reveal_health_path(source));
        if !reviewing_journal {
            body.extend(health.recording.status(can_export, ctx));
        }
        if let Some(status) = health.inventory_control.status() {
            body.push(KeyedView::new("control-outcome", caption(&status)));
        }
        if let Some(handles) = handles {
            body.extend(handles.view(Some(self), ctx));
        } else if let Some(tool) = process_tool {
            body.extend(tool.view(self, ctx));
        } else if let Some(inventory) = inventory {
            body.extend(inventory.view(
                self,
                health.connection.is_some(),
                self.control_connection().is_some() && !health.inventory_control.busy(),
                can_export,
                files_allowed,
                ctx,
            ));
        } else if let Some(inspection) = inspection {
            body.extend(inspection.view(self, ctx));
        } else if let Some(processes) = processes {
            body.extend(sampling_label(health, can_export, false, ctx));
            body.extend(self.background_watch_rows(ctx));
            body.extend(processes.view(self, ctx));
        } else if let Some(device_mounts) = &health.device_mounts {
            body.extend(sampling_label(health, can_export, false, ctx));
            body.push(KeyedView::new(
                "device-mounts",
                device_mounts.view(self, files_allowed, ctx),
            ));
        } else if let Some(scan) = spike_scan {
            body.push(KeyedView::new(
                "spike-scan",
                StackPanel::new().spacing(6.).children((
                    caption("Live directory scan · The spike reading stays paused"),
                    scan.view(self, files_allowed, ctx),
                )),
            ));
        } else {
            body.extend(sampling_label(health, can_export, true, ctx));
            if health.inline_scan_watch().is_none() {
                body.extend(health.spike_view(self, ctx));
            }
            body.extend(self.background_watch_rows(ctx));
            body.extend(self.interruption_journals(ctx));
            if let Some(reading) = &health.reading {
                body.extend(health_resources(
                    self,
                    reading,
                    can_export,
                    files_allowed,
                    ctx,
                ));
            }
        }
        if handles.is_none()
            && inventory.is_none()
            && let Some(error) = health.sample_error()
        {
            body.insert(
                0,
                KeyedView::new("health-error", caption(&triage::display_output(error))),
            );
        }
        if handles.is_none()
            && inventory.is_none()
            && let Some(error) = &health.baseline_error
        {
            body.insert(0, KeyedView::new("baseline-error", caption(error)));
        }
        Grid::new()
            .rows([GridLength::Auto, GridLength::Auto, GridLength::Star(1.0)])
            .children((
                Grid::new()
                    .margin(10.0)
                    .columns([
                        GridLength::Star(1.0),
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .children((
                        StackPanel::new().spacing(3.0).children((
                            TextBlock::new()
                                .text(title)
                                .automation_name("SSH Health panel")
                                .font_size(18.0),
                            caption(&triage::display_output(endpoint)),
                        )),
                        if let Some(handles) = handles {
                            handles.export_menu(can_export, ctx)
                        } else if let Some(tool) = process_tool {
                            tool.header_buttons(&health.recording, can_export, ctx)
                        } else if spike_scan.is_some() {
                            View::empty()
                        } else {
                            inventory.map_or_else(
                                || {
                                    report::snapshot_buttons(
                                        health,
                                        self.export.pending.is_none(),
                                        ctx,
                                    )
                                },
                                |view| {
                                    health
                                        .connection
                                        .and_then(|_| {
                                            view.docker_recording_button(&health.recording, ctx)
                                        })
                                        .unwrap_or_else(|| view.follow_button(ctx))
                                },
                            )
                        },
                        if let Some(tool) = process_tool {
                            tool.refresh_button(ctx)
                        } else if let Some(details) =
                            inspection.filter(|_| inventory.is_none() && handles.is_none())
                        {
                            details.refresh_button(ctx)
                        } else if spike_scan.is_some() {
                            View::empty()
                        } else {
                            title_tools::button(refresh)
                                .grid_column(2)
                                .is_enabled(handles.map_or_else(
                                    || {
                                        health.connection.is_some()
                                            && inventory.map_or_else(
                                                || {
                                                    health.pending.is_none()
                                                        && !health.spike.collecting()
                                                },
                                                inventory::Browser::can_refresh,
                                            )
                                    },
                                    |handles| !handles.pending(),
                                ))
                                .on_click(ctx.callback({
                                    let inventory = inventory.is_some();
                                    let handles = handles.map(|browser| browser.visit.clone());
                                    let source = health.connection;
                                    move |_| {
                                        Message::Health(if let Some(visit) = &handles {
                                            Action::ProcessHandles(
                                                process_handles::Action::Refresh(visit.clone()),
                                            )
                                        } else if inventory {
                                            Action::Inventory(inventory::Action::Refresh)
                                        } else if let Some(Connection { pane, generation }) = source
                                        {
                                            Action::Refresh(flame_graph::Connection {
                                                pane,
                                                generation,
                                            })
                                        } else {
                                            return Message::ControlIdle;
                                        })
                                    }
                                }))
                                .content(
                                    FontIcon::new()
                                        .glyph("\u{e72c}")
                                        .tooltip_with(title_tools::below(refresh)),
                                )
                        },
                        if self.diagnostics_window_is_empty() {
                            View::empty()
                        } else {
                            health.resize.menu(
                                self.workspace_width(),
                                self.appearance.read().unwrap().ssh_health_width,
                                self.health_triage_source(),
                                health.spike_source(),
                                ctx,
                            )
                        },
                        title_tools::button(close)
                            .grid_column(4)
                            .on_click(ctx.callback(|_| Message::Health(Action::Close)))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e8bb}")
                                    .tooltip_with(title_tools::below(close)),
                            ),
                    )),
                health.section().map_or_else(View::empty, |section| {
                    section.tabs(health.connection.is_some(), ctx)
                }),
                ScrollViewer::new()
                    .grid_row(2)
                    .margin(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(StackPanel::new().spacing(7.0).keyed_children(body)),
            ))
    }
}

fn sampling_label(
    health: &Panel,
    can_export: bool,
    show_record: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Option<KeyedView> {
    let live = health
        .connection
        .map(|Connection { pane, generation }| flame_graph::Connection { pane, generation });
    let source = live.filter(|_| show_record);
    let paused = health.sampling.paused();
    if health.reading.is_none() && source.is_none() && !paused {
        return None;
    }
    let status = match (paused, health.error.is_some()) {
        _ if health.spike.collecting() => "Spike at",
        (true, true) => "Paused · Stale",
        (true, false) => "Paused",
        (false, true) => "Stale · Last sampled",
        (false, false) => "Last sampled",
    };
    let label = if let Some(reading) = &health.reading {
        format!(
            "{status} {}",
            reading.timestamp.format("%Y-%m-%d %H:%M:%S %:z")
        )
    } else if health.pending.is_some() {
        "Collecting host health…".into()
    } else {
        String::new()
    };
    let save = health.reading.as_ref().map_or_else(View::empty, |_| {
        report::history_button(health, can_export, ctx)
    });
    let record = source.map_or_else(View::empty, |source| health.recording.button(source, ctx));
    let pause = live
        .filter(|_| !health.spike.collecting())
        .filter(|_| health.reading.is_some() || paused)
        .map_or_else(View::empty, |source| -> View {
            let (name, glyph, help) = if paused {
                (
                    "Resume SSH Health sampling",
                    "\u{e768}",
                    "Resume live readings · Refresh takes one sample while paused",
                )
            } else {
                (
                    "Pause SSH Health sampling",
                    "\u{e769}",
                    "Pause live readings · Recordings and process watches continue",
                )
            };
            title_tools::button(name)
                .width(32.0)
                .height(28.0)
                .on_click(
                    ctx.callback(move |_| Message::Health(Action::PauseSampling(source, !paused))),
                )
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(help)),
                )
        });
    let stamp: View = if let Some(source) = source.filter(|_| health.reading.is_some()) {
        Button::new()
            .style(ButtonStyle::Subtle)
            .padding(Thickness::new(3., 0., 3., 0.))
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(can_export && health.baseline_picker.is_none())
            .automation_name("Inspect recent SSH Health history")
            .on_click(ctx.callback(move |_| Message::Health(Action::InspectRecent(source, None))))
            .content(
                Grid::new()
                    .columns([GridLength::Auto, GridLength::STAR])
                    .column_spacing(5.)
                    .children((
                        FontIcon::new().glyph("\u{e9d9}"),
                        caption(&label)
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center)
                            .tooltip_with(title_tools::below(
                                "Inspect the last two minutes · Pauses live sampling",
                            )),
                    )),
            )
    } else {
        caption(&label)
            .vertical_alignment(VerticalAlignment::Center)
            .into()
    };
    Some(KeyedView::new(
        "last-sampled",
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                stamp,
                StackPanel::new()
                    .grid_column(1)
                    .orientation(Orientation::Horizontal)
                    .children((pause, save, record)),
            )),
    ))
}

fn health_resources(
    app: &TerminalApp,
    reading: &Reading,
    can_export: bool,
    files_allowed: bool,
    ctx: &ViewContext<TerminalApp>,
) -> [KeyedView; 8] {
    let health = &app.health;
    let snapshot = &reading.snapshot;
    let sender = ctx.sender();
    let links = health
        .connection
        .filter(|_| can_export && health.baseline_picker.is_none())
        .map(|Connection { pane, generation }| {
            resource_history::Links::new(
                &reading.history,
                flame_graph::Connection { pane, generation },
                &sender,
            )
        });
    let expand = |resource: Resource, label: &str, caption: String, content: &dyn Fn() -> View| {
        let index = resource as usize;
        let expanded = health.expanded[index];
        let mut header = detail(label, &caption);
        if index == Resource::Memory as usize && !expanded {
            header = oom::memory_header(header, reading.history.observed_oom_kills());
        }
        KeyedView::new(
            label,
            Expander::new()
                .automation_name(label)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_expanded(expanded)
                .on_is_expanded_changed(
                    ctx.callback(move |open| Message::Health(Action::Expanded(index, open))),
                )
                .slots([
                    SlotView::new(ExpanderSlot::Header, header),
                    SlotView::new(
                        ExpanderSlot::Content,
                        if expanded { content() } else { View::empty() },
                    ),
                ]),
        )
    };
    let memory = &snapshot.memory;
    let mut disk = reading.snapshot.root_used_percent().map_or_else(
        || format!("{} mountpoints", snapshot.mounts.len()),
        |used| format!("/ · {used}% used"),
    );
    if let Some(inodes) = snapshot.root_inodes() {
        disk.push_str(&format!(" · {}% inodes used", inodes.used_percent()));
    }
    if disk::coverage_incomplete(snapshot) {
        disk.push_str(" · Incomplete coverage");
    }
    let seconds = snapshot.uptime_seconds;
    let [one, five, fifteen] = snapshot.load;
    [
        expand(Resource::Cpu, "CPU", percent(reading.cpu), &|| {
            StackPanel::new().children((
                reading
                    .history
                    .cpu_overview(OverviewChecks::Cpu.button(app, ctx), links),
                resource_history::core_rows(reading, health.core_page, ctx, links),
                process_ranking(health, reading, true, ctx),
            ))
        }),
        expand(
            Resource::Memory,
            "Memory",
            format!(
                "{} available of {}",
                bytes(memory.available),
                bytes(memory.total)
            ),
            &|| {
                let show_faults = health.connection.map_or_else(View::empty, |connection| {
                    let source = flame_graph::Connection {
                        pane: connection.pane,
                        generation: connection.generation,
                    };
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .on_click(ctx.callback(move |_| {
                            Message::Health(Action::Processes(
                                process_list::Action::OpenMajorFaults(source),
                            ))
                        }))
                        .content("Rank processes by major faults")
                });
                StackPanel::new().children((
                    reading
                        .history
                        .memory_overview(OverviewChecks::Memory.button(app, ctx), links),
                    detail("Used (from available)", &bytes(memory.used())),
                    detail("Free", &bytes(memory.free)),
                    detail("Cache and reclaimable memory", &bytes(memory.cache)),
                    detail("Buffers", &bytes(memory.buffers)),
                    detail(
                        "In use excluding cache and buffers",
                        &bytes(memory.in_use_excluding_cache()),
                    ),
                    detail(
                        "Swap used",
                        &format!(
                            "{} of {}",
                            bytes(memory.swap_total - memory.swap_free),
                            bytes(memory.swap_total)
                        ),
                    ),
                    memory_activity_view(reading),
                    show_faults,
                    oom::view(reading, health.connection, ctx),
                    process_ranking(health, reading, false, ctx),
                ))
            },
        ),
        expand(Resource::Disk, "Disk", disk, &|| {
            let body = health.disk.as_ref().map_or_else(
                || reading.mounts.all.view(ctx),
                |disk| disk.view(app, files_allowed, ctx),
            );
            disk::with_coverage(snapshot, body)
        }),
        expand(
            Resource::BlockIo,
            "Disk I/O",
            block_io::summary(reading.block_io.as_ref()).into(),
            &|| block_io::view(reading, app, links.is_some(), ctx),
        ),
        expand(
            Resource::Pressure,
            "Pressure stalls",
            pressure::summary(&snapshot.pressure),
            &|| pressure::view(&snapshot.pressure, &reading.history, app, ctx, links),
        ),
        expand(
            Resource::Network,
            "Network",
            network::summary(reading),
            &|| network::view(reading, app, can_export, ctx),
        ),
        KeyedView::new(
            "load",
            detail(
                "Load average",
                &format!("{one:.2} / {five:.2} / {fifteen:.2}"),
            ),
        ),
        KeyedView::new(
            "uptime",
            detail(
                "Uptime",
                &format!(
                    "{}d {:02}h {:02}m",
                    seconds / 86_400,
                    seconds / 3600 % 24,
                    seconds / 60 % 60
                ),
            ),
        ),
    ]
}
