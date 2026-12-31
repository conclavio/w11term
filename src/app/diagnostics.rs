use super::*;
use crate::app::file_drawer::folder_report::saved::deployment_compare::Input as DeploymentComparisonInput;
use std::{cell::RefCell, collections::VecDeque, path::Path};
use w11term::diagnostic_history::{Artifact, Catalog, Edit, Entry, Kind, SavedComparison};
pub(super) use w11term::diagnostic_text::{safe_text, ssh_endpoint};
use w11term::options::DiagnosticLaunch;
use w11term::syscall_trace::{Trace, TraceInput};

mod capture_clock;
mod deployment_package;
pub(super) use capture_clock::progress as capture_progress;
mod files;
pub(super) mod install;
mod search;
mod source;
mod tools;
pub(super) use search::{DeploymentInput, HistorySearch, baseline_caption};
pub(super) use source::SourceLink;

pub(super) const LABEL: &str = "Diagnostics overview";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Drawer {
    Overview,
    Triage,
    FlameGraph,
    PacketCapture,
}

pub enum Action {
    Open,
    Close,
    Tools(tools::Action),
    Install(install::Action),
    ResumeScratchpad(TabId, u64, Arc<()>),
    Recent(Arc<Entry>, RecentAction),
    RecentReady(Result<Catalog, String>),
    ReopenComparison(Arc<SavedComparison>),
    ForgetComparison(Arc<SavedComparison>),
    Files(files::Action),
    DeploymentPackage(deployment_package::Action),
}

pub enum RecentAction {
    Open,
    OpenExcerpt(usize),
    SaveExcerptZip,
    Pin(bool),
    CopyPaths,
    Forget,
    SetBaseline,
    ClearBaseline,
    Compare(Arc<Entry>),
}

fn packet_archive_source(artifact: &Artifact) -> Option<([&Path; 2], &Path)> {
    let paths = artifact.packet_excerpt_pair()?;
    let folder = paths[0]
        .parent()
        .filter(|folder| paths[1].parent() == Some(folder))?;
    Some((paths, folder))
}

fn remembered_trace(entry: &Entry) -> TraceInput {
    TraceInput::remembered(entry.artifact.paths.clone(), entry.capture_report.clone())
}

fn remembered_cpu_profile(entry: &Entry) -> flame_graph::ProfileInput {
    flame_graph::ProfileInput::remembered(
        entry.artifact.paths[0].clone(),
        entry.capture_report.clone(),
    )
}

fn remembered_packet_capture(entry: &Entry) -> packet_capture::CaptureInput {
    packet_capture::CaptureInput::remembered(
        entry.artifact.paths[0].clone(),
        entry.capture_report.clone(),
    )
}

#[derive(Default)]
pub(super) struct Recent {
    tools: Option<tools::Check>,
    entries: Vec<RecentRow>,
    comparisons: Vec<ComparisonRow>,
    baseline: Option<Arc<Entry>>,
    receipts: VecDeque<crate::diagnostic_writer::Receipt>,
    pending: bool,
    status: Option<String>,
    catalog_error: Option<String>,
    file_picker: Option<Arc<()>>,
    bundle_job: Option<timeline_bundle_job::Job>,
    deployment_package: deployment_package::State,
    file_menu: RefCell<Option<Menu>>,
}

type ControlReply = tokio::sync::oneshot::Sender<Result<serde_json::Value, String>>;

#[derive(Default)]
pub(super) struct ControlOpen(Option<PendingOpen>);

struct PendingOpen {
    ticket: Arc<()>,
    receipt: serde_json::Value,
    reply: ControlReply,
}

impl ControlOpen {
    pub(super) fn set_comparison(&mut self, ticket: &Arc<()>, comparison: bool) {
        if let Some(open) = self
            .0
            .as_mut()
            .filter(|open| Arc::ptr_eq(&open.ticket, ticket))
        {
            open.receipt["comparison"] = comparison.into();
        }
    }

    pub(super) fn finish<T>(&mut self, ticket: &Arc<()>, result: &Result<Option<T>, String>) {
        self.finish_with(ticket, result, |_, _| {});
    }

    pub(super) fn finish_with<T>(
        &mut self,
        ticket: &Arc<()>,
        result: &Result<Option<T>, String>,
        complete: impl FnOnce(&mut serde_json::Value, &T),
    ) {
        if let Some(mut open) = self.0.take_if(|open| Arc::ptr_eq(&open.ticket, ticket)) {
            let reply = match result {
                Ok(Some(value)) => {
                    complete(&mut open.receipt, value);
                    Ok(open.receipt)
                }
                Ok(None) => Err("Opening the diagnostic was canceled".into()),
                Err(error) => Err(error.clone()),
            };
            let _ = open.reply.send(reply);
        }
    }

    pub(super) fn cancel(&mut self, ticket: &Arc<()>) {
        self.finish::<()>(ticket, &Ok(None));
    }
}

struct RecentRow {
    entry: Arc<Entry>,
    menu: RefCell<Option<(BaselineMenu, Menu)>>,
}

struct ComparisonRow {
    comparison: Arc<SavedComparison>,
    menu: RefCell<Option<Menu>>,
}

// receive_catalog preserves the Arc when an unchanged item moves. Keep the
// native control and its callback with that item across asynchronous edits.
impl RecentRow {
    fn key(&self) -> String {
        format!("recent-{:p}", Arc::as_ptr(&self.entry))
    }
}

impl ComparisonRow {
    fn key(&self) -> String {
        format!("saved-comparison-{:p}", Arc::as_ptr(&self.comparison))
    }
}

#[derive(Clone, PartialEq, Eq)]
enum BaselineMenu {
    Unavailable,
    Choose,
    Selected,
    Compare(Arc<Entry>),
}

impl Recent {
    fn receive_catalog(&mut self, result: Result<Catalog, String>) {
        self.pending = false;
        let catalog = match result {
            Ok(catalog) => catalog,
            Err(error) => {
                self.catalog_error = Some(error);
                return;
            }
        };
        let mut comparisons = std::mem::take(&mut self.comparisons);
        self.comparisons = catalog
            .comparisons
            .into_iter()
            .map(|comparison| {
                if let Some(index) = comparisons
                    .iter()
                    .position(|row| *row.comparison == comparison)
                {
                    comparisons.swap_remove(index)
                } else {
                    ComparisonRow {
                        comparison: Arc::new(comparison),
                        menu: RefCell::new(None),
                    }
                }
            })
            .collect();
        let mut previous = std::mem::take(&mut self.entries);
        self.entries = catalog
            .entries
            .into_iter()
            .map(|entry| {
                if let Some(index) = previous.iter().position(|row| *row.entry == entry) {
                    previous.swap_remove(index)
                } else {
                    RecentRow {
                        entry: Arc::new(entry),
                        menu: RefCell::new(None),
                    }
                }
            })
            .collect();
        self.baseline = self
            .baseline
            .take()
            .and_then(|before| self.history_entry(&before.artifact));
        self.catalog_error = None;
    }

    fn history_entry(&self, artifact: &Artifact) -> Option<Arc<Entry>> {
        self.entries
            .iter()
            .find(|row| row.entry.artifact == *artifact)
            .map(|row| row.entry.clone())
    }

    fn baseline_menu(&self, entry: &Entry) -> BaselineMenu {
        if !entry.artifact.kind.supports_comparison()
            || entry.artifact.packet_excerpt_pair().is_some()
        {
            return BaselineMenu::Unavailable;
        }
        match self.baseline.as_ref() {
            Some(before) if before.artifact == entry.artifact => BaselineMenu::Selected,
            Some(before) if can_compare_history(&before.artifact, &entry.artifact) => {
                BaselineMenu::Compare(before.clone())
            }
            _ => BaselineMenu::Choose,
        }
    }
}

fn can_compare_history(before: &Artifact, after: &Artifact) -> bool {
    before.kind.supports_comparison()
        && before.kind == after.kind
        && before != after
        && before.packet_excerpt_pair().is_none()
        && after.packet_excerpt_pair().is_none()
}

pub(super) struct ScratchpadActivity {
    pub(super) ticket: Arc<()>,
    pub(super) pane: u64,
    pub(super) finished: bool,
    pub(super) summary: String,
}

pub(super) struct Activity {
    endpoint: String,
    state: ActivityState,
}

enum ActivityState {
    Running {
        ticket: Arc<()>,
        stopping: bool,
        progress: Option<String>,
        timing: Option<capture_clock::Timing>,
    },
    Finished(String),
}

impl Activity {
    pub(super) fn start(
        ticket: &Arc<()>,
        user: &str,
        host: &str,
        port: u16,
        capture_limit: Option<u8>,
    ) -> Self {
        Self {
            endpoint: ssh_endpoint(user, host, port),
            state: ActivityState::Running {
                ticket: ticket.clone(),
                stopping: false,
                progress: None,
                timing: capture_limit.map(capture_clock::Timing::start),
            },
        }
    }

    pub(super) fn stopping(&mut self) {
        if let ActivityState::Running { stopping, .. } = &mut self.state {
            *stopping = true;
        }
    }

    pub(super) fn record_progress(&mut self, ticket: &Arc<()>, update: String) {
        if let ActivityState::Running {
            ticket: active,
            progress,
            ..
        } = &mut self.state
            && Arc::ptr_eq(active, ticket)
        {
            *progress = Some(update);
        }
    }

    pub(super) fn running_progress(&self) -> Option<&str> {
        match &self.state {
            ActivityState::Running { progress, .. } => progress.as_deref(),
            ActivityState::Finished(_) => None,
        }
    }

    pub(super) fn finish<T>(
        &mut self,
        ticket: &Arc<()>,
        result: &Result<Option<T>, String>,
        completed: impl FnOnce(&T) -> Option<String>,
    ) {
        if matches!(&self.state, ActivityState::Running { ticket: active, .. } if Arc::ptr_eq(active, ticket))
        {
            self.state = ActivityState::Finished(match result {
                Ok(Some(outcome)) => completed(outcome).unwrap_or_else(|| "Completed".into()),
                Ok(None) => "Cancelled".into(),
                Err(error) => format!("Failed · {error}"),
            });
        }
    }

    fn summary(&self) -> &str {
        match &self.state {
            ActivityState::Running {
                stopping: false,
                progress,
                ..
            } => progress.as_deref().unwrap_or("Running"),
            ActivityState::Running { stopping: true, .. } => {
                "Stop requested · saving collected data"
            }
            ActivityState::Finished(summary) => summary,
        }
    }
}

pub(super) fn companion_checkbox(checked: bool, enabled: bool, on_change: Callback<bool>) -> View {
    CheckBox::new()
        .is_checked(checked)
        .is_enabled(enabled)
        .on_is_checked_changed(on_change)
        .content("Save JSON report alongside capture")
}

fn overview_action(label: &str, name: &str, glyph: &str, action: Callback<()>) -> View {
    overview_button(label, name, glyph, true, action)
}

fn overview_button(
    label: &str,
    name: &str,
    glyph: &str,
    enabled: bool,
    action: Callback<()>,
) -> View {
    Button::new()
        .is_enabled(enabled)
        .style(ButtonStyle::Subtle)
        .automation_name(name)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .padding(Thickness::xy(6.0, 4.0))
        .min_height(34.0)
        .on_click(action)
        .content(
            Grid::new()
                .columns([GridLength::Pixel(18.0), GridLength::Star(1.0)])
                .column_spacing(8.0)
                .children((
                    FontIcon::new().glyph(glyph),
                    TextBlock::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(label)
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .tooltip_with(title_tools::below(label)),
                )),
        )
}

fn overview_caption(text: &str) -> TextBlock {
    TextBlock::new()
        .text(text)
        .font_size(12.0)
        .foreground(Color::rgb(184, 184, 184))
}

fn overview_row_caption(text: &str) -> View {
    overview_caption(text)
        .margin(Thickness::new(32.0, 0.0, 0.0, 0.0))
        .text_trimming(TextTrimming::CharacterEllipsis)
        .tooltip_with(title_tools::below(text))
}

fn diagnostic_file_menu(
    row: &RecentRow,
    filename: &str,
    ready: bool,
    baseline: BaselineMenu,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let name = format!("File actions for {filename}");
    // Keep the open flyout's callback valid across terminal redraws.
    let mut cached = row.menu.borrow_mut();
    if cached
        .as_ref()
        .is_none_or(|(previous, _)| *previous != baseline)
    {
        let entry = row.entry.clone();
        let pin = if entry.pinned { "Unpin" } else { "Pin" };
        let copy = if entry.artifact.paths.len() == 1 {
            "Copy path"
        } else {
            "Copy paths"
        };
        let mut items = Vec::new();
        if entry.artifact.packet_excerpt_pair().is_some() {
            items.extend([
                MenuItem::item("open-before", "Open Before capture"),
                MenuItem::item("open-after", "Open After capture"),
            ]);
            if packet_archive_source(&entry.artifact).is_some() {
                items.push(MenuItem::item("save-pair-zip", "Save pair as ZIP…"));
            }
            items.push(MenuItem::separator("file-actions"));
        }
        items.extend([
            MenuItem::item("pin", pin),
            MenuItem::item("copy-paths", copy),
        ]);
        match &baseline {
            BaselineMenu::Unavailable => (),
            BaselineMenu::Selected => {
                items.push(MenuItem::item("clear-baseline", "Clear baseline"));
            }
            BaselineMenu::Choose | BaselineMenu::Compare(_) => {
                items.push(MenuItem::item("set-baseline", "Use as baseline"));
                items.push(if matches!(baseline, BaselineMenu::Compare(_)) {
                    MenuItem::item("compare", "Compare with baseline")
                } else {
                    MenuItem::disabled("compare", "Compare with baseline")
                });
            }
        }
        items.extend([
            MenuItem::separator("remove"),
            MenuItem::item("forget", "Forget"),
        ]);
        let stable_baseline = baseline.clone();
        let menu = Menu::new(
            items,
            ctx.callback(move |label: String| {
                let action = match label.as_str() {
                    "Open Before capture" => RecentAction::OpenExcerpt(0),
                    "Open After capture" => RecentAction::OpenExcerpt(1),
                    "Save pair as ZIP…" => RecentAction::SaveExcerptZip,
                    label if label == pin => RecentAction::Pin(!entry.pinned),
                    label if label == copy => RecentAction::CopyPaths,
                    "Use as baseline" => RecentAction::SetBaseline,
                    "Clear baseline" => RecentAction::ClearBaseline,
                    "Compare with baseline" => match &stable_baseline {
                        BaselineMenu::Compare(before) => RecentAction::Compare(before.clone()),
                        _ => return Message::ControlIdle,
                    },
                    "Forget" => RecentAction::Forget,
                    _ => return Message::ControlIdle,
                };
                Message::Diagnostics(Action::Recent(entry.clone(), action))
            }),
        );
        *cached = Some((baseline, menu));
    }
    title_tools::button(&name)
        .is_enabled(ready)
        .content(
            FontIcon::new()
                .glyph("\u{e712}")
                .tooltip_with(title_tools::below(name)),
        )
        .menu(
            cached
                .as_ref()
                .expect("file action menu initialized")
                .1
                .clone(),
        )
}

fn artifact_filename(artifact: &Artifact) -> String {
    if let Some([before, after]) = artifact.packet_excerpt_pair() {
        if before.parent() == after.parent()
            && let Some(folder) = before.parent().and_then(Path::file_name)
        {
            return format!(
                "Before + After · {}",
                triage::display_output(&folder.to_string_lossy())
            );
        }
        return format!("{} + {}", display_filename(before), display_filename(after));
    }
    diagnostic_filename(artifact.kind, &artifact.paths[0])
}

fn diagnostic_filename(kind: Kind, path: &Path) -> String {
    if kind == Kind::TriageBatch
        && let Some(folder) = path.parent().filter(|folder| folder.file_name().is_some())
    {
        return format!("{} · {}", display_filename(folder), display_filename(path));
    }
    display_filename(path)
}

fn comparison_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::TriageReport => "Linux triage reports",
        Kind::TriageBatch => "Linux triage batches",
        Kind::TriageComparisonBundle => "Linux triage comparisons",
        Kind::DeploymentEvidence => "Deployment evidence",
        Kind::DeploymentComparisonBundle => "Deployment comparison bundles",
        Kind::DeploymentSettingsPackage => "Deployment settings packages",
        Kind::HealthSnapshot => "SSH Health snapshots",
        Kind::DockerUsageSnapshot => "Docker usage snapshots",
        Kind::DockerUsageArchive => "Docker usage comparison archives",
        Kind::DockerUsageRecording => "Docker usage recordings",
        Kind::DockerUsageRecordingArchive => "Docker recording comparison archives",
        Kind::GroupHealthReport => "SSH group Health reports",
        Kind::GroupHealthRolloutSetup => "SSH group Health rollout setups",
        Kind::GroupHealthCheck => "SSH group Health check reports",
        Kind::GroupHealthWatch => "SSH group Health watches",
        Kind::GroupHealthWatchComparison => "SSH group Health watch comparison archives",
        Kind::HealthComparison => "SSH Health comparisons",
        Kind::HealthHistory => "SSH Health histories",
        Kind::HealthOomEvidence => "SSH OOM evidence bundles",
        Kind::HealthLog => "SSH log snapshots",
        Kind::HealthLogComparison => "SSH log comparisons",
        Kind::HealthLogTimeline => "SSH log timelines",
        Kind::FileComparison => "File and pane comparisons",
        Kind::HealthHistoryComparison => "SSH Health history comparisons",
        Kind::HealthProcessHandles => "SSH process handle reports",
        Kind::HealthProcessMemory => "SSH process memory reports",
        Kind::HealthProcessMemoryHistory => "SSH process memory histories",
        Kind::HealthProcessMemoryHistoryComparison => "SSH process memory history comparisons",
        Kind::HealthProcessMemoryComparison => "SSH process memory comparisons",
        Kind::HealthProcessStorageHistory => "SSH process storage I/O histories",
        Kind::HealthProcessStorageComparison => "SSH process storage I/O comparisons",
        Kind::CpuProfile => "CPU profiles",
        Kind::PacketCapture => "Packet captures",
        Kind::SyscallTrace => "Syscall traces",
    }
}

fn comparison_sides(comparison: &SavedComparison) -> String {
    let labels = comparison.sides.each_ref().map(|paths| {
        let filename = diagnostic_filename(comparison.kind, &paths[0]);
        if paths.len() == 1 {
            filename
        } else {
            format!("{filename} (+{})", paths.len() - 1)
        }
    });
    // Different capture folders often contain identically named files.
    if labels[0] == labels[1] {
        return comparison_paths(comparison);
    }
    labels.join(" → ")
}

fn comparison_paths(comparison: &SavedComparison) -> String {
    comparison
        .sides
        .each_ref()
        .map(|paths| {
            let path = triage::display_output(&paths[0].to_string_lossy());
            if paths.len() == 1 {
                path
            } else {
                format!("{path} (+{})", paths.len() - 1)
            }
        })
        .join(" → ")
}

// The eight-entry comparison history can contain several runs with the
// same two filenames. Give the overview and picker the same stable labels
// before applying any search terms.
fn comparison_labels<'a>(
    pairs: impl Iterator<Item = &'a Arc<SavedComparison>>,
) -> Vec<(&'a Arc<SavedComparison>, String)> {
    let names: Vec<_> = pairs.map(|pair| (pair, comparison_sides(pair))).collect();
    names
        .iter()
        .map(|&(pair, ref name)| {
            let collision = names.iter().any(|(other, label)| {
                pair.kind == other.kind && !Arc::ptr_eq(pair, other) && name == label
            });
            (
                pair,
                if collision {
                    comparison_paths(pair)
                } else {
                    name.clone()
                },
            )
        })
        .collect()
}

fn display_filename(path: &Path) -> String {
    triage::display_output(
        &path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy(),
    )
}

fn artifact_kind(artifact: &Artifact) -> &'static str {
    match artifact.kind {
        Kind::TriageReport => "Linux triage report",
        Kind::FileComparison => "File or pane comparison",
        Kind::TriageBatch => "Linux triage batch",
        Kind::TriageComparisonBundle => "Linux triage comparison",
        Kind::DeploymentEvidence => "Deployment evidence",
        Kind::DeploymentComparisonBundle => "Deployment comparison bundle",
        Kind::DeploymentSettingsPackage => "Deployment settings package",
        Kind::HealthSnapshot => "SSH Health snapshot",
        Kind::DockerUsageSnapshot => "Docker usage snapshot",
        Kind::DockerUsageArchive => "Docker usage comparison archive",
        Kind::DockerUsageRecording => "Docker usage recording",
        Kind::DockerUsageRecordingArchive => "Docker recording comparison archive",
        Kind::GroupHealthReport => "SSH group Health report",
        Kind::GroupHealthRolloutSetup => "SSH group Health rollout setup",
        Kind::GroupHealthCheck => "SSH group Health check report",
        Kind::GroupHealthWatch => "SSH group Health watch",
        Kind::GroupHealthWatchComparison => "SSH group Health watch comparison archive",
        Kind::HealthComparison => "SSH Health comparison",
        Kind::HealthHistory => "SSH Health history",
        Kind::HealthOomEvidence => "SSH OOM evidence",
        Kind::HealthLog => "SSH log snapshot",
        Kind::HealthLogComparison => "SSH log comparison",
        Kind::HealthLogTimeline => "SSH log timeline",
        Kind::HealthHistoryComparison => "SSH Health history comparison",
        Kind::HealthProcessHandles => "SSH process handles",
        Kind::HealthProcessMemory => "SSH process memory report",
        Kind::HealthProcessMemoryHistory => "SSH process memory history",
        Kind::HealthProcessMemoryHistoryComparison => "SSH process memory history comparison",
        Kind::HealthProcessMemoryComparison => "SSH process memory comparison",
        Kind::HealthProcessStorageHistory => "SSH process storage I/O history",
        Kind::HealthProcessStorageComparison => "SSH process storage I/O comparison",
        Kind::CpuProfile => "Folded CPU profile",
        Kind::PacketCapture if artifact.packet_excerpt_pair().is_some() => "Packet excerpts",
        Kind::PacketCapture => "Packet capture",
        Kind::SyscallTrace => "Syscall trace",
    }
}

fn artifact_location(artifact: &Artifact) -> String {
    match artifact.packet_excerpt_pair() {
        Some([before, after]) if before.parent() == after.parent() => {
            before.parent().unwrap_or(before).display().to_string()
        }
        Some([before, after]) => format!("{} + {}", before.display(), after.display()),
        None => artifact.paths[0].display().to_string(),
    }
}

pub(super) fn menu() -> MenuItem {
    MenuItem::submenu(
        "diagnostics",
        "Diagnostics",
        [
            MenuItem::item("diagnostics-overview", LABEL),
            MenuItem::separator("diagnostics-tools"),
            MenuItem::item("linux-triage", triage::LABEL),
            MenuItem::item("cpu-flame-graph", flame_graph::LABEL),
            MenuItem::item("packet-capture", packet_capture::LABEL),
            MenuItem::item("syscall-trace-viewer", syscall_view::LABEL),
        ],
    )
}

pub(super) fn header(
    title: &str,
    close_name: &str,
    close: Callback<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    header_with_action(title, close_name, close, None, None, ctx)
}

pub(super) fn header_with_action(
    title: &str,
    close_name: &str,
    close: Callback<()>,
    action: Option<View>,
    back: Option<(&str, Callback<()>)>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let heading = navigation_header(title, close_name, close, back, false, ctx);
    match action {
        Some(action) => StackPanel::new().spacing(4.0).children((heading, action)),
        None => heading,
    }
}

/// Back leaves the current comparison or draft. Home keeps it open so
/// returning from history restores the exact filters and selections.
pub(super) fn capture_header(
    title: &str,
    close_name: &str,
    close: Callback<()>,
    back: Option<(&str, Callback<()>)>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let nested = back.is_some();
    navigation_header(title, close_name, close, back, nested, ctx)
}

fn navigation_header(
    title: &str,
    close_name: &str,
    close: Callback<()>,
    back: Option<(&str, Callback<()>)>,
    show_overview: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    const HOME: &str = "Return to diagnostics overview";
    let overview = || ctx.callback(|_| Message::Diagnostics(Action::Open));
    let (back_name, back) = back.unwrap_or_else(|| (HOME, overview()));
    // A long comparison toolbar can consume both Auto columns and leave
    // the wrapping title with zero width. Its height then starves the report.
    let nav = |name: &str, glyph: &str, callback: Callback<()>| {
        title_tools::button(name)
            .width(32.0)
            .height(32.0)
            .on_click(callback)
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(name)),
            )
    };
    Grid::new()
        .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
        .column_spacing(4.0)
        .children((
            nav(back_name, "\u{e72b}", back),
            TextBlock::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .text(title)
                .font_size(18.0)
                .text_wrapping(TextWrapping::Wrap)
                .max_lines(2)
                .text_trimming(TextTrimming::CharacterEllipsis)
                .tooltip_with(title_tools::below(title)),
            StackPanel::new()
                .grid_column(2)
                .orientation(Orientation::Horizontal)
                .children((
                    if show_overview {
                        nav(HOME, "\u{e80f}", overview())
                    } else {
                        View::empty()
                    },
                    nav(close_name, "\u{e8bb}", close),
                )),
        ))
}

impl TerminalApp {
    pub(super) fn control_open_diagnostic(
        &mut self,
        launch: DiagnosticLaunch,
        reply: ControlReply,
        ctx: &ComponentContext<Self>,
    ) {
        if reply.is_closed() {
            return;
        }
        let kind = launch.kind();
        let comparison = launch.is_comparison();
        let mut receipt = serde_json::json!({
            "window_id": self.registry.window_id(),
            "kind": kind,
            "comparison": comparison,
        });
        match &launch {
            DiagnosticLaunch::ArchivedHealthLog { side, .. } => {
                receipt["side"] = serde_json::json!(side)
            }
            DiagnosticLaunch::TriageAt { location, .. } => {
                receipt["check"] = serde_json::json!(location.check);
                if let Some(line) = location.line {
                    receipt["stream"] = serde_json::json!(location.stream.as_str());
                    receipt["line"] = serde_json::json!(line);
                }
            }
            _ => {}
        }
        let busy = self
            .diagnostic_control
            .0
            .as_ref()
            .is_some_and(|job| !job.reply.is_closed())
            || (kind != Kind::SyscallTrace && self.diagnostic_ticket(kind).is_some());
        if !self.native_bound || self.incoming.is_some() || self.outgoing.is_some() || busy {
            let _ = reply.send(Err(
                "The window is busy opening another diagnostic or moving tabs".into(),
            ));
            return;
        }
        if let Some(reason) = self.triage.saved_open_blocker(kind) {
            let _ = reply.send(Err(reason.into()));
            return;
        }
        self.launch_diagnostic(launch, ctx);
        let Some(ticket) = self.diagnostic_ticket(kind) else {
            let _ = reply.send(Err("The diagnostic viewer did not start loading".into()));
            return;
        };
        self.diagnostic_control.0 = Some(PendingOpen {
            ticket,
            receipt,
            reply,
        });
    }

    pub(super) fn launch_diagnostic(
        &mut self,
        launch: DiagnosticLaunch,
        ctx: &ComponentContext<Self>,
    ) {
        match launch {
            DiagnosticLaunch::Open(artifact) => self.open_diagnostic_artifact(&artifact, ctx),
            DiagnosticLaunch::TriageAt { path, location } => {
                if self.prepare_saved_triage(Kind::TriageReport) {
                    self.triage_action(triage::Action::OpenReportAt(path, location), ctx);
                }
            }
            DiagnosticLaunch::HealthLogAt { path, location } => {
                self.open_saved_health_log(path, Some(location), ctx)
            }
            DiagnosticLaunch::ArchivedHealthLog {
                path,
                side,
                location,
            } => self.open_archived_health_log(path, side, location, ctx),
            DiagnosticLaunch::Compare { before, after } => {
                self.compare_saved_diagnostics(&before, &after, ctx)
            }
            DiagnosticLaunch::SyscallWithReports {
                before,
                after: None,
            } => self.open_saved_syscall_trace(before, ctx),
            DiagnosticLaunch::SyscallWithReports {
                before,
                after: Some(after),
            } => self.compare_saved_syscall_traces(before, after, ctx),
            DiagnosticLaunch::CpuWithReports {
                before,
                after: None,
            } => {
                self.open_saved_cpu_profile(before.into(), ctx);
            }
            DiagnosticLaunch::CpuWithReports {
                before,
                after: Some(after),
            } => {
                self.compare_saved_profiles(before.into(), after.into(), ctx);
            }
            DiagnosticLaunch::PacketWithReports {
                before,
                after: None,
            } => {
                self.open_saved_packet_capture(before.into(), ctx);
            }
            DiagnosticLaunch::PacketWithReports {
                before,
                after: Some(after),
            } => {
                self.compare_saved_packet_captures(
                    packet_capture::SavedComparison::Captures([before.into(), after.into()]),
                    ctx,
                );
            }
            DiagnosticLaunch::PacketExcerptFolder(folder) => {
                self.compare_saved_packet_captures(
                    packet_capture::SavedComparison::ExcerptFolder(folder),
                    ctx,
                );
            }
        }
    }

    fn diagnostic_ticket(&self, kind: Kind) -> Option<Arc<()>> {
        match kind {
            Kind::FileComparison => self
                .saved_file_comparison
                .as_ref()
                .map(|panel| panel.ticket()),
            Kind::CpuProfile => self.flame_graph.pending.clone(),
            Kind::TriageReport | Kind::TriageBatch | Kind::TriageComparisonBundle => {
                self.triage.pending.clone()
            }
            Kind::DeploymentEvidence | Kind::DeploymentComparisonBundle => {
                self.saved_deployment_open_ticket()
            }
            Kind::DeploymentSettingsPackage => self.diagnostics_recent.deployment_package.ticket(),
            Kind::HealthSnapshot
            | Kind::DockerUsageSnapshot
            | Kind::DockerUsageArchive
            | Kind::DockerUsageRecording
            | Kind::DockerUsageRecordingArchive
            | Kind::GroupHealthReport
            | Kind::GroupHealthRolloutSetup
            | Kind::GroupHealthCheck
            | Kind::GroupHealthWatch
            | Kind::GroupHealthWatchComparison
            | Kind::HealthComparison
            | Kind::HealthHistory
            | Kind::HealthOomEvidence
            | Kind::HealthLog
            | Kind::HealthLogComparison
            | Kind::HealthLogTimeline
            | Kind::HealthHistoryComparison
            | Kind::HealthProcessHandles
            | Kind::HealthProcessMemory
            | Kind::HealthProcessMemoryHistory
            | Kind::HealthProcessMemoryHistoryComparison
            | Kind::HealthProcessMemoryComparison
            | Kind::HealthProcessStorageHistory
            | Kind::HealthProcessStorageComparison => self.health.snapshot_ticket(),
            Kind::PacketCapture => self.packet_capture.pending.clone(),
            Kind::SyscallTrace => match &self.tabs.active()?.page {
                Page::SyscallTrace(page) => page.pending.clone(),
                _ => None,
            },
        }
    }

    pub(super) fn set_diagnostics_drawer(&mut self, drawer: Option<Drawer>) {
        self.diagnostics_open = drawer == Some(Drawer::Overview);
        if !self.diagnostics_open {
            self.diagnostics_recent.tools = None;
            self.diagnostics_recent.file_picker = None;
            self.diagnostics_recent.bundle_job = None;
            self.close_deployment_package_preview();
        }
        self.triage.set_open(drawer == Some(Drawer::Triage));
        self.triage.drawer_return = None;
        self.flame_graph.divider.cancel();
        self.flame_graph.open = drawer == Some(Drawer::FlameGraph);
        self.packet_capture
            .set_open(drawer == Some(Drawer::PacketCapture));
    }

    pub(super) fn diagnostics_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Open => {
                self.command_reference.close();
                self.set_diagnostics_drawer(Some(Drawer::Overview));
                self.diagnostics_recent.status = None;
                self.reload_diagnostics_history(ctx);
            }
            Action::Close => {
                self.diagnostics_open = false;
                self.diagnostics_recent.tools = None;
                self.diagnostics_recent.file_picker = None;
                self.diagnostics_recent.bundle_job = None;
                self.close_deployment_package_preview();
                self.close_empty_diagnostics_window(ctx);
            }
            Action::Tools(action) => self.diagnostic_tool_action(action, ctx),
            Action::Install(action) => self.diagnostic_install_action(action, ctx),
            Action::Files(action) => self.diagnostic_files_action(action, ctx),
            Action::DeploymentPackage(action) => self.deployment_package_action(action, ctx),
            Action::ResumeScratchpad(id, epoch, ticket)
                if self.diagnostics_open
                    && self.selection_epoch == epoch
                    && self.picker.is_none()
                    && self.switcher.is_none()
                    && self.can_open_window_dialog() =>
            {
                let Some(Page::OpenRouter(page)) = self.tabs.get(id).map(|tab| &tab.page) else {
                    return;
                };
                if page
                    .scratchpad_activity()
                    .is_some_and(|activity| Arc::ptr_eq(&ticket, &activity.ticket))
                {
                    self.set_diagnostics_drawer(None);
                    self.tabs.select(id);
                    self.sync_selection(ctx);
                    self.activate(ctx);
                }
            }
            Action::ReopenComparison(comparison) if self.diagnostics_open => {
                self.reopen_diagnostic_comparison(&comparison, ctx);
            }
            Action::ForgetComparison(comparison) if self.diagnostics_open => {
                self.edit_diagnostics_recent(Edit::ForgetComparison((*comparison).clone()), ctx);
            }
            Action::Recent(entry, RecentAction::Open) if self.diagnostics_open => {
                self.open_history_diagnostic(&entry.artifact, ctx);
            }
            Action::Recent(entry, action) if self.diagnostics_open => {
                let Some(entry) = self.history_diagnostic(&entry.artifact) else {
                    return;
                };
                match action {
                    RecentAction::OpenExcerpt(side) => {
                        if let Some(paths) = entry.artifact.packet_excerpt_pair()
                            && let Some(path) = paths.get(side)
                        {
                            self.open_saved_packet_capture(path.to_path_buf().into(), ctx);
                        }
                    }
                    RecentAction::SaveExcerptZip => {
                        self.browse_packet_zip_export(&entry.artifact, ctx)
                    }
                    RecentAction::Pin(pinned) => {
                        self.edit_diagnostics_recent(Edit::Pin(entry.artifact.clone(), pinned), ctx)
                    }
                    RecentAction::CopyPaths => self.copy_diagnostic_paths(&entry.artifact),
                    RecentAction::Forget => {
                        self.edit_diagnostics_recent(Edit::Forget(entry.artifact.clone()), ctx)
                    }
                    RecentAction::SetBaseline
                        if !matches!(
                            self.diagnostics_recent.baseline_menu(&entry),
                            BaselineMenu::Unavailable
                        ) =>
                    {
                        self.diagnostics_recent.baseline = Some(entry);
                        self.diagnostics_recent.status = None;
                    }
                    RecentAction::ClearBaseline
                        if matches!(
                            self.diagnostics_recent.baseline_menu(&entry),
                            BaselineMenu::Selected
                        ) =>
                    {
                        self.diagnostics_recent.baseline = None;
                    }
                    RecentAction::Compare(before) => {
                        if let BaselineMenu::Compare(current) =
                            self.diagnostics_recent.baseline_menu(&entry)
                            && current.artifact == before.artifact
                        {
                            self.compare_history_entries(&current, &entry, ctx);
                        }
                    }
                    _ => (),
                }
            }
            Action::RecentReady(result) if self.diagnostics_recent.pending => {
                self.diagnostics_recent.receive_catalog(result);
                self.receive_next_diagnostics_edit(ctx);
                self.refresh_saved_diagnostics_picker();
            }
            _ => (),
        }
    }

    pub(super) fn remember_diagnostic(
        &mut self,
        kind: Kind,
        paths: impl IntoIterator<Item = std::path::PathBuf>,
        ctx: &ComponentContext<Self>,
    ) {
        self.edit_diagnostics_recent(
            Edit::Remember(
                Artifact {
                    kind,
                    paths: paths.into_iter().collect(),
                },
                None,
            ),
            ctx,
        );
    }

    pub(super) fn remember_diagnostic_capture(
        &mut self,
        kind: Kind,
        path: std::path::PathBuf,
        report: Option<std::path::PathBuf>,
        ctx: &ComponentContext<Self>,
    ) {
        self.edit_diagnostics_recent(Edit::RememberCapture(kind, path, report), ctx);
    }

    pub(super) fn remember_diagnostic_comparison(
        &mut self,
        kind: Kind,
        sides: [Vec<std::path::PathBuf>; 2],
        ctx: &ComponentContext<Self>,
    ) {
        if sides[0] != sides[1] && sides.iter().all(|paths| !paths.is_empty()) {
            self.edit_diagnostics_recent(Edit::RememberComparison(kind, sides), ctx);
        }
    }

    pub(super) fn remember_syscall_trace(
        &mut self,
        trace: &Trace,
        saved_report: Option<std::path::PathBuf>,
        ctx: &ComponentContext<Self>,
    ) {
        let report = saved_report.or_else(|| trace.take_report_path_to_remember());
        self.edit_diagnostics_recent(
            Edit::Remember(
                Artifact {
                    kind: Kind::SyscallTrace,
                    paths: trace.paths(),
                },
                report,
            ),
            ctx,
        );
    }

    pub(super) fn remember_diagnostic_file(
        &mut self,
        kind: Kind,
        path: std::path::PathBuf,
        report: Option<std::path::PathBuf>,
        ctx: &ComponentContext<Self>,
    ) {
        self.edit_diagnostics_recent(
            Edit::Remember(
                Artifact {
                    kind,
                    paths: vec![path],
                },
                report,
            ),
            ctx,
        );
    }

    fn edit_diagnostics_recent(&mut self, edit: Edit, ctx: &ComponentContext<Self>) {
        self.diagnostics_recent
            .receipts
            .push_back(crate::diagnostic_writer::submit(edit));
        self.receive_next_diagnostics_edit(ctx);
    }

    pub(super) fn reload_diagnostics_history(&mut self, ctx: &ComponentContext<Self>) {
        self.edit_diagnostics_recent(Edit::Load, ctx);
    }

    fn history_diagnostic(&self, artifact: &Artifact) -> Option<Arc<Entry>> {
        self.diagnostics_recent.history_entry(artifact)
    }

    pub(super) fn open_history_diagnostic(
        &mut self,
        artifact: &Artifact,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(entry) = self.history_diagnostic(artifact) else {
            return;
        };
        match entry.artifact.kind {
            Kind::SyscallTrace => self.open_saved_syscall_trace(remembered_trace(&entry), ctx),
            Kind::CpuProfile => self.open_saved_cpu_profile(remembered_cpu_profile(&entry), ctx),
            Kind::PacketCapture if entry.artifact.paths.len() == 1 => {
                self.open_saved_packet_capture(remembered_packet_capture(&entry), ctx);
            }
            _ => self.open_diagnostic_artifact(&entry.artifact, ctx),
        }
    }

    pub(super) fn compare_history_diagnostics(
        &mut self,
        [before, after]: [&Artifact; 2],
        ctx: &ComponentContext<Self>,
    ) {
        if let (Some(before), Some(after)) = (
            self.history_diagnostic(before),
            self.history_diagnostic(after),
        ) && can_compare_history(&before.artifact, &after.artifact)
        {
            self.compare_history_entries(&before, &after, ctx);
        }
    }

    fn compare_history_entries(
        &mut self,
        before: &Entry,
        after: &Entry,
        ctx: &ComponentContext<Self>,
    ) {
        let started = match before.artifact.kind {
            Kind::SyscallTrace => {
                self.compare_saved_syscall_traces(
                    remembered_trace(before),
                    remembered_trace(after),
                    ctx,
                );
                return;
            }
            Kind::CpuProfile => self.compare_saved_profiles(
                remembered_cpu_profile(before),
                remembered_cpu_profile(after),
                ctx,
            ),
            Kind::PacketCapture => self.compare_saved_packet_captures(
                packet_capture::SavedComparison::Captures([
                    remembered_packet_capture(before),
                    remembered_packet_capture(after),
                ]),
                ctx,
            ),
            Kind::DeploymentEvidence
            | Kind::DeploymentSettingsPackage
            | Kind::TriageReport
            | Kind::TriageBatch
            | Kind::HealthSnapshot
            | Kind::DockerUsageSnapshot
            | Kind::DockerUsageRecording
            | Kind::GroupHealthReport
            | Kind::GroupHealthCheck
            | Kind::GroupHealthWatch
            | Kind::HealthHistory
            | Kind::HealthOomEvidence
            | Kind::HealthProcessHandles
            | Kind::HealthProcessMemory
            | Kind::HealthProcessMemoryHistory
            | Kind::HealthProcessStorageHistory
            | Kind::HealthLog => {
                self.compare_saved_diagnostics(&before.artifact, &after.artifact, ctx);
                return;
            }
            Kind::DeploymentComparisonBundle
            | Kind::TriageComparisonBundle
            | Kind::DockerUsageArchive
            | Kind::DockerUsageRecordingArchive
            | Kind::GroupHealthRolloutSetup
            | Kind::GroupHealthWatchComparison
            | Kind::HealthComparison
            | Kind::HealthHistoryComparison
            | Kind::HealthProcessMemoryComparison
            | Kind::HealthProcessMemoryHistoryComparison
            | Kind::HealthProcessStorageComparison
            | Kind::HealthLogComparison
            | Kind::HealthLogTimeline
            | Kind::FileComparison => {
                return;
            }
        };
        self.note_comparison_busy(started);
    }

    pub(super) fn reopen_diagnostic_comparison(
        &mut self,
        selected: &SavedComparison,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(comparison) = self
            .diagnostics_recent
            .comparisons
            .iter()
            .map(|row| &row.comparison)
            .find(|comparison| comparison.same_sources(selected))
        else {
            return;
        };
        let [before, after] = std::array::from_fn(|side| {
            let artifact = Artifact {
                kind: comparison.kind,
                paths: comparison.sides[side].clone(),
            };
            let capture_report = self
                .history_diagnostic(&artifact)
                .and_then(|entry| entry.capture_report.clone())
                .or_else(|| comparison.capture_reports[side].clone());
            Entry {
                artifact,
                pinned: false,
                capture_report,
            }
        });
        self.compare_history_entries(&before, &after, ctx);
    }

    fn receive_next_diagnostics_edit(&mut self, ctx: &ComponentContext<Self>) {
        let recent = &mut self.diagnostics_recent;
        if recent.pending {
            return;
        }
        let Some(receipt) = recent.receipts.pop_front() else {
            return;
        };
        recent.pending = true;
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = receipt
                    .recv()
                    .unwrap_or_else(|_| Err("Diagnostic history worker unavailable".into()));
                Message::Diagnostics(Action::RecentReady(result))
            },
            Message::Diagnostics(Action::RecentReady(Err(
                "Recent diagnostics worker unavailable".into(),
            ))),
        );
    }

    fn prepare_saved_triage(&mut self, kind: Kind) -> bool {
        if let Some(reason) = self.triage.saved_open_blocker(kind) {
            self.export.status = Some(reason.into());
            return false;
        }
        // Retire any pending PID lookup as well as an untouched inline form
        // before dispatching the saved open through the triage action guard.
        self.triage.trace = Default::default();
        self.set_diagnostics_drawer(Some(Drawer::Triage));
        true
    }

    pub(super) fn open_diagnostic_artifact(
        &mut self,
        artifact: &Artifact,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(paths) = artifact.packet_excerpt_pair() {
            let started = self.compare_saved_packet_captures(
                packet_capture::SavedComparison::ExcerptPair(paths.map(Path::to_path_buf)),
                ctx,
            );
            self.note_comparison_busy(started);
            return;
        }
        match (artifact.kind, artifact.paths.as_slice()) {
            (Kind::FileComparison, [path]) => {
                let started = self.open_saved_file_comparison(path.clone(), ctx);
                self.note_comparison_busy(started);
            }
            (Kind::DeploymentEvidence, [path]) => {
                let started = self.open_deployment_bundle_from_path(path.clone(), ctx);
                self.note_comparison_busy(started);
            }
            (Kind::DeploymentComparisonBundle, [path]) => {
                let started = self.open_deployment_comparison_input(
                    DeploymentComparisonInput::Bundle(path.clone()),
                    ctx,
                );
                self.note_comparison_busy(started);
            }
            (Kind::DeploymentSettingsPackage, [path]) => {
                let started = self.open_deployment_package_preview(
                    deployment_package::Input::Package(path.clone()),
                    ctx,
                );
                self.note_comparison_busy(started);
            }
            (Kind::HealthSnapshot, [path]) => self.open_saved_health_snapshot(path.clone(), ctx),
            (Kind::DockerUsageSnapshot, [path]) => self.open_saved_docker_usage(path.clone(), ctx),
            (Kind::DockerUsageArchive, [path]) => {
                self.open_archived_docker_usage(path.clone(), ctx)
            }
            (Kind::DockerUsageRecording, [path]) => {
                self.open_saved_docker_recording(path.clone(), ctx)
            }
            (Kind::DockerUsageRecordingArchive, [path]) => {
                self.open_archived_docker_recordings(path.clone(), ctx)
            }
            (Kind::GroupHealthReport, [path]) => {
                self.open_saved_group_health_report(path.clone(), ctx)
            }
            (Kind::GroupHealthRolloutSetup, [path]) => {
                self.open_saved_group_health_rollout_setup(path.clone(), ctx)
            }
            (Kind::GroupHealthCheck, [path]) => {
                self.open_saved_group_health_check(path.clone(), ctx)
            }
            (Kind::GroupHealthWatch, [path]) => {
                self.open_saved_group_health_watch(path.clone(), ctx)
            }
            (Kind::GroupHealthWatchComparison, [path]) => {
                self.open_saved_group_health_watch_comparison(path.clone(), ctx)
            }
            (Kind::HealthHistory, [path]) => self.open_saved_health_history(path.clone(), ctx),
            (Kind::HealthOomEvidence, [path]) => self.open_oom_evidence(path.clone(), ctx),
            (Kind::HealthProcessHandles, [path]) => {
                self.open_saved_health_handles(path.clone(), ctx)
            }
            (Kind::HealthProcessMemory, [path]) => {
                self.open_saved_process_memory(path.clone(), ctx)
            }
            (Kind::HealthProcessMemoryHistory, [path]) => {
                self.open_saved_process_memory_history(path.clone(), ctx)
            }
            (Kind::HealthProcessMemoryHistoryComparison, [path]) => {
                self.open_archived_process_memory_history_comparison(path.clone(), ctx)
            }
            (Kind::HealthProcessMemoryComparison, [path]) => {
                self.open_archived_process_memory_comparison(path.clone(), ctx)
            }
            (Kind::HealthProcessStorageHistory, [path]) => {
                self.open_saved_process_storage_history(path.clone(), ctx)
            }
            (Kind::HealthProcessStorageComparison, [path]) => {
                self.open_archived_process_storage_comparison(path.clone(), ctx)
            }
            (Kind::HealthLog, [path]) => self.open_saved_health_log(path.clone(), None, ctx),
            (Kind::HealthLogComparison, [path]) => {
                self.open_archived_health_log_comparison(path.clone(), ctx);
            }
            (Kind::HealthLogTimeline, [path]) => self.open_saved_log_timeline(path.clone(), ctx),
            (Kind::HealthHistoryComparison, [path]) => {
                self.open_archived_health_history_comparison(path.clone(), ctx)
            }
            (Kind::HealthComparison, [path]) => {
                self.open_archived_health_comparison(path.clone(), ctx)
            }
            (Kind::TriageReport, [path]) if self.prepare_saved_triage(artifact.kind) => {
                self.triage_action(triage::Action::OpenReport(Some(path.clone())), ctx);
            }
            (Kind::TriageBatch, [path]) if self.prepare_saved_triage(artifact.kind) => {
                self.triage_action(triage::Action::OpenBatch(path.clone()), ctx);
            }
            (Kind::TriageComparisonBundle, [path]) if self.prepare_saved_triage(artifact.kind) => {
                self.triage_action(triage::Action::OpenBundle(path.clone()), ctx);
            }
            (Kind::CpuProfile, [path]) => {
                self.open_saved_cpu_profile(path.clone().into(), ctx);
            }
            (Kind::PacketCapture, [path]) => {
                self.open_saved_packet_capture(path.clone().into(), ctx);
            }
            (Kind::SyscallTrace, paths) => {
                self.open_saved_syscall_trace(paths.to_vec().into(), ctx);
            }
            _ => (),
        }
    }

    fn open_saved_cpu_profile(
        &mut self,
        input: flame_graph::ProfileInput,
        ctx: &ComponentContext<Self>,
    ) {
        self.set_diagnostics_drawer(Some(Drawer::FlameGraph));
        self.flame_graph_action(flame_graph::Action::OpenFile(Some(input)), ctx);
    }

    fn open_saved_packet_capture(
        &mut self,
        input: packet_capture::CaptureInput,
        ctx: &ComponentContext<Self>,
    ) {
        self.set_diagnostics_drawer(Some(Drawer::PacketCapture));
        self.packet_capture_action(packet_capture::Action::OpenCaptureFile(Some(input)), ctx);
    }

    fn copy_diagnostic_paths(&mut self, artifact: &Artifact) {
        let result = artifact
            .paths
            .iter()
            .map(|path| {
                path.to_str()
                    .context("This path cannot be represented as text")
            })
            .collect::<anyhow::Result<Vec<_>>>()
            .and_then(|paths| w11term::clipboard::write(&paths.join("\r\n")));
        self.diagnostics_recent.status = Some(match result {
            Ok(()) if artifact.paths.len() == 1 => "Copied file path".into(),
            Ok(()) => format!("Copied {} file paths", artifact.paths.len()),
            Err(error) => format!("Could not copy file paths · {error:#}"),
        });
    }

    pub(super) fn compare_saved_diagnostics(
        &mut self,
        before: &Artifact,
        after: &Artifact,
        ctx: &ComponentContext<Self>,
    ) {
        let started = match (before.kind, before.paths.as_slice(), after.paths.as_slice()) {
            (Kind::DeploymentSettingsPackage, [before], [after]) => self
                .open_deployment_package_preview(
                    deployment_package::Input::Pair([before.clone(), after.clone()]),
                    ctx,
                ),
            (Kind::DeploymentEvidence, [before], [after]) => self.open_deployment_comparison_input(
                DeploymentComparisonInput::Pair([before.clone(), after.clone()]),
                ctx,
            ),
            (Kind::TriageReport, [before], [after])
                if self.prepare_saved_triage(Kind::TriageReport) =>
            {
                self.compare_saved_triage_reports(before.clone(), after.clone(), ctx)
            }
            (Kind::TriageBatch, [before], [after])
                if self.prepare_saved_triage(Kind::TriageBatch) =>
            {
                self.triage
                    .compare_saved_batches([before.clone(), after.clone()], ctx)
            }
            (Kind::HealthSnapshot, [before], [after]) => {
                self.compare_saved_health_snapshots([before.clone(), after.clone()], ctx)
            }
            (Kind::DockerUsageSnapshot, [before], [after]) => {
                self.compare_saved_docker_usage([before.clone(), after.clone()], ctx)
            }
            (Kind::DockerUsageRecording, [before], [after]) => {
                self.compare_saved_docker_recordings([before.clone(), after.clone()], ctx)
            }
            (Kind::GroupHealthReport, [before], [after]) => {
                self.compare_saved_group_health_reports([before.clone(), after.clone()], ctx)
            }
            (Kind::GroupHealthCheck, [before], [after]) => {
                self.compare_saved_group_health_checks([before.clone(), after.clone()], ctx)
            }
            (Kind::GroupHealthWatch, [before], [after]) => {
                self.compare_saved_group_health_watches([before.clone(), after.clone()], ctx)
            }
            (Kind::HealthHistory, [before], [after]) => {
                self.compare_saved_health_histories([before.clone(), after.clone()], ctx)
            }
            (Kind::HealthOomEvidence, [before], [after]) => {
                self.compare_saved_oom_evidence([before.clone(), after.clone()], ctx)
            }
            (Kind::HealthProcessHandles, [before], [after]) => {
                self.compare_saved_health_handles([before.clone(), after.clone()], ctx)
            }
            (Kind::HealthProcessMemory, [before], [after]) => {
                self.compare_saved_process_memory([before.clone(), after.clone()], ctx)
            }
            (Kind::HealthProcessMemoryHistory, [before], [after]) => {
                self.compare_process_memory_histories([before.clone(), after.clone()], ctx)
            }
            (Kind::HealthProcessStorageHistory, [before], [after]) => {
                self.compare_saved_process_storage_histories([before.clone(), after.clone()], ctx)
            }
            (Kind::HealthLog, [before], [after]) => {
                self.compare_saved_health_logs([before.clone(), after.clone()], ctx)
            }
            (Kind::CpuProfile, [before], [after]) => {
                self.compare_saved_profiles(before.clone().into(), after.clone().into(), ctx)
            }
            (Kind::PacketCapture, [before], [after]) => self.compare_saved_packet_captures(
                packet_capture::SavedComparison::Captures([
                    before.clone().into(),
                    after.clone().into(),
                ]),
                ctx,
            ),
            (Kind::SyscallTrace, before, after) => {
                self.compare_saved_syscall_traces(
                    before.to_vec().into(),
                    after.to_vec().into(),
                    ctx,
                );
                true
            }
            _ => return,
        };
        self.note_comparison_busy(started);
    }

    fn note_comparison_busy(&mut self, started: bool) {
        if !started {
            self.diagnostics_recent.status =
                Some("Wait for the current diagnostics job to finish.".into());
        }
    }

    pub(super) fn with_diagnostics(&self, content: View, ctx: &ViewContext<Self>) -> View {
        let width = (self.workspace_width() * 0.38).clamp(270.0, 460.0);
        self.diagnostics_layout(content, "diagnostics", self.diagnostics_view(ctx), width)
    }

    pub(super) fn diagnostics_title(&self) -> Option<&'static str> {
        if let Some(panel) = &self.saved_file_comparison {
            return Some(panel.title());
        }
        if let Some(title) = self.health.snapshot_title() {
            return Some(title);
        }
        [
            (self.packet_capture.open, packet_capture::LABEL),
            (self.flame_graph.open, flame_graph::LABEL),
            (self.triage.open, triage::LABEL),
            (self.diagnostics_open, LABEL),
        ]
        .into_iter()
        .find_map(|(open, label)| open.then_some(label))
    }

    pub(super) fn diagnostics_window_is_empty(&self) -> bool {
        self.tabs.active_id().is_none() && self.incoming.is_none() && self.outgoing.is_none()
    }

    pub(super) fn close_empty_diagnostics_window(&self, ctx: &ComponentContext<Self>) {
        if self.diagnostics_window_is_empty() {
            let _ = ctx.window().request_close();
        }
    }

    pub(super) fn diagnostics_layout(
        &self,
        content: View,
        key: &'static str,
        panel: View,
        width: f64,
    ) -> View {
        self.sidebar_layout(content, key, panel, width, None)
    }

    pub(super) fn sidebar_focus_id(&self, key: &str) -> String {
        let pane = self
            .tabs
            .active()
            .and_then(AppTab::pane_id)
            .unwrap_or_default();
        format!("w11term-{key}-{pane}")
    }

    pub(super) fn sidebar_layout(
        &self,
        content: View,
        key: &'static str,
        panel: View,
        width: f64,
        divider: Option<(f64, View)>,
    ) -> View {
        let frame = Border::new()
            .automation_id(self.sidebar_focus_id(key))
            .background(Color::rgb(35, 35, 35));
        if self.diagnostics_window_is_empty() {
            return frame.content(panel);
        }
        let mut columns = vec![GridLength::Star(1.0)];
        let mut children = vec![KeyedView::new("terminal", Border::new().content(content))];
        if let Some((thickness, view)) = divider {
            columns.push(GridLength::Pixel(thickness));
            children.push(KeyedView::new(
                "sidebar-divider",
                Border::new().grid_column(1).content(view),
            ));
        }
        let panel_column = columns.len();
        columns.push(GridLength::Pixel(width));
        children.push(KeyedView::new(
            key,
            frame.grid_column(panel_column as i32).content(panel),
        ));
        Grid::new().columns(columns).keyed_children(children)
    }

    fn diagnostics_view(&self, ctx: &ViewContext<Self>) -> View {
        let connection = self.triage_session().and_then(Session::ssh_connection);
        let destination = match connection {
            Some(connection) => {
                let options = connection.options();
                let endpoint = ssh_endpoint(&options.user, &options.host, options.port);
                format!("SSH pane · {endpoint}")
            }
            None => "Select a connected Linux SSH pane to run diagnostics.".into(),
        };
        let tool = |label: &str, glyph: &str, action: fn() -> Message| {
            KeyedView::new(
                label,
                overview_action(label, label, glyph, ctx.callback(move |_| action())),
            )
        };
        let tools = [
            self.diagnostic_tool_header(ctx),
            tool(triage::LABEL, "\u{e9d9}", || {
                Message::Triage(triage::Action::Open)
            }),
            tool(flame_graph::LABEL, "\u{e9d2}", || {
                Message::FlameGraph(flame_graph::Action::Open)
            }),
            tool(packet_capture::LABEL, "\u{e968}", || {
                Message::PacketCapture(packet_capture::Action::Open)
            }),
            tool(syscall_view::LABEL, "\u{e8fd}", || {
                Message::SyscallView(syscall_view::Action::Show)
            }),
        ];
        let activity = self.diagnostics_activity_rows(ctx);
        let pinned = self.diagnostics_stored_rows(true, ctx);
        let recent = self.diagnostics_stored_rows(false, ctx);
        let baseline = self.diagnostics_recent.baseline.as_ref().map(|entry| {
            KeyedView::new(
                "diagnostic-baseline",
                TextBlock::new()
                    .text(format!("Baseline · {}", artifact_filename(&entry.artifact)))
                    .text_wrapping(TextWrapping::Wrap),
            )
        });
        let history = &self.diagnostics_recent;
        let bundle_progress = self.diagnostics_recent.bundle_job.as_ref().map(|job| {
            let worker = job.worker();
            KeyedView::new(
                "timeline-bundle-restore-progress",
                job.view(ctx.callback(move |_| {
                    Message::Diagnostics(Action::Files(files::Action::CancelBundle(worker.clone())))
                })),
            )
        });
        let status = [
            ("recent-catalog-error", history.catalog_error.as_deref()),
            ("recent-status", history.status.as_deref()),
        ]
        .into_iter()
        .filter_map(|(key, status)| {
            status.map(|status| {
                KeyedView::new(
                    key,
                    TextBlock::new()
                        .text(triage::display_output(status))
                        .text_wrapping(TextWrapping::Wrap),
                )
            })
        });
        let close = "Close diagnostics overview";
        Grid::new()
            .rows([GridLength::Auto, GridLength::Auto, GridLength::Star(1.0)])
            .children((
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(8.0)
                    .margin(Thickness::new(12.0, 10.0, 12.0, 8.0))
                    .children((
                        StackPanel::new().spacing(2.0).children((
                            TextBlock::new()
                                .automation_name("Diagnostics overview panel")
                                .text("Diagnostics")
                                .font_size(18.0),
                            overview_caption(&triage::display_output(&destination))
                                .text_wrapping(TextWrapping::Wrap),
                        )),
                        title_tools::button(close)
                            .grid_column(1)
                            .on_click(ctx.callback(|_| Message::Diagnostics(Action::Close)))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e8bb}")
                                    .tooltip_with(title_tools::below(close)),
                            ),
                    )),
                Border::new()
                    .grid_row(1)
                    .margin(Thickness::new(12.0, 0.0, 12.0, 8.0))
                    .content(self.diagnostics_file_toolbar(ctx)),
                Border::new()
                    .grid_row(2)
                    .padding(Thickness::new(12.0, 0.0, 12.0, 12.0))
                    .content(
                        ScrollViewer::new().content(
                            StackPanel::new().spacing(5.0).keyed_children(
                                bundle_progress
                                    .into_iter()
                                    .chain(
                                        history
                                            .deployment_package
                                            .view(self.deployment_package_review_target(), ctx),
                                    )
                                    .chain(status)
                                    .chain(baseline)
                                    .chain(activity)
                                    .chain(self.diagnostics_comparison_rows(ctx))
                                    .chain(tools)
                                    .chain(pinned)
                                    .chain(recent),
                            ),
                        ),
                    ),
            ))
    }

    fn diagnostics_comparison_rows(&self, ctx: &ViewContext<Self>) -> Vec<KeyedView> {
        let recent = &self.diagnostics_recent;
        if recent.comparisons.is_empty() {
            return Vec::new();
        }
        let mut rows = vec![KeyedView::new(
            "comparison-history-heading",
            TextBlock::new().text("Recent comparisons").font_size(16.0),
        )];
        let labels = comparison_labels(recent.comparisons.iter().map(|row| &row.comparison));
        for (row, (comparison, sides)) in recent.comparisons.iter().zip(labels) {
            let kind = comparison_kind(comparison.kind);
            let caption = format!("{kind} · {sides}");
            let more = format!("Comparison actions for {caption}");
            let open = comparison.clone();
            let menu = row
                .menu
                .borrow_mut()
                .get_or_insert_with(|| {
                    let selected = comparison.clone();
                    Menu::new(
                        [MenuItem::item("forget", "Forget comparison")],
                        ctx.callback(move |label: String| {
                            if label == "Forget comparison" {
                                Message::Diagnostics(Action::ForgetComparison(selected.clone()))
                            } else {
                                Message::ControlIdle
                            }
                        }),
                    )
                })
                .clone();
            rows.push(KeyedView::new(
                row.key(),
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        StackPanel::new().children((
                            overview_button(
                                kind,
                                &format!("Reopen comparison {caption}"),
                                "\u{e8ab}",
                                !recent.pending,
                                ctx.callback(move |_| {
                                    Message::Diagnostics(Action::ReopenComparison(open.clone()))
                                }),
                            ),
                            overview_row_caption(&sides),
                        )),
                        Border::new().grid_column(1).content(
                            title_tools::button(&more)
                                .is_enabled(!recent.pending)
                                .content(
                                    FontIcon::new()
                                        .glyph("\u{e712}")
                                        .tooltip_with(title_tools::below(more)),
                                )
                                .menu(menu),
                        ),
                    )),
            ));
        }
        rows
    }

    fn diagnostics_stored_rows(&self, pinned: bool, ctx: &ViewContext<Self>) -> Vec<KeyedView> {
        let recent = &self.diagnostics_recent;
        let mut rows = Vec::new();
        for row in recent
            .entries
            .iter()
            .filter(|row| row.entry.pinned == pinned)
        {
            let entry = &row.entry;
            if rows.is_empty() {
                rows.push(KeyedView::new(
                    if pinned {
                        "pinned-heading"
                    } else {
                        "recent-heading"
                    },
                    TextBlock::new()
                        .text(if pinned {
                            "Pinned files"
                        } else {
                            "Recent files"
                        })
                        .font_size(16.0),
                ));
            }
            let artifact = &entry.artifact;
            let filename = artifact_filename(artifact);
            let kind = artifact_kind(artifact);
            let count = artifact.paths.len();
            let scope = if entry.capture_report.is_some() {
                " · Capture report".to_owned()
            } else if count > 1 {
                format!(" · {count} files")
            } else {
                String::new()
            };
            let detail =
                triage::display_output(&format!("{kind}{scope} · {}", artifact_location(artifact)));
            let open = entry.clone();
            let menu = diagnostic_file_menu(
                row,
                &filename,
                !recent.pending,
                recent.baseline_menu(entry),
                ctx,
            );
            rows.push(KeyedView::new(
                row.key(),
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        StackPanel::new().children((
                            overview_button(
                                &filename,
                                &format!("Reopen {filename}"),
                                "\u{e8a5}",
                                !recent.pending,
                                ctx.callback(move |_| {
                                    Message::Diagnostics(Action::Recent(
                                        open.clone(),
                                        RecentAction::Open,
                                    ))
                                }),
                            ),
                            overview_row_caption(&detail),
                        )),
                        Border::new().grid_column(1).content(menu),
                    )),
            ));
        }
        rows
    }

    fn diagnostics_activity_rows(&self, ctx: &ViewContext<Self>) -> Vec<KeyedView> {
        let row = |label, key, activity: &Activity, open: Callback<()>| {
            let item = KeyedView::new(
                key,
                StackPanel::new().children((
                    overview_action(
                        &format!("{label} activity"),
                        &format!("Open {label} activity"),
                        "\u{e917}",
                        open,
                    ),
                    overview_row_caption(&triage::display_output(&activity.endpoint)),
                    overview_row_caption(&triage::display_output(activity.summary())),
                    Border::new()
                        .margin(Thickness::new(32., 0., 0., 0.))
                        .content(activity.clock()),
                )),
            );
            (matches!(activity.state, ActivityState::Finished(_)), item)
        };
        let drawers: [(_, _, fn() -> Message); 3] = [
            (triage::LABEL, self.triage.activity.as_ref(), || {
                Message::Triage(triage::Action::Open)
            }),
            (
                flame_graph::LABEL,
                self.flame_graph.activity.as_ref(),
                || Message::FlameGraph(flame_graph::Action::Open),
            ),
            (
                packet_capture::LABEL,
                self.packet_capture.activity.as_ref(),
                || Message::PacketCapture(packet_capture::Action::Open),
            ),
        ];
        let mut rows: Vec<_> = drawers
            .into_iter()
            .filter_map(|(label, activity, open)| {
                Some(row(
                    label,
                    format!("activity-{label}"),
                    activity?,
                    ctx.callback(move |_| open()),
                ))
            })
            .collect();
        for tab in self.tabs.entries() {
            if let Page::OpenRouter(page) = &tab.value.page
                && let Some(activity) = page.scratchpad_activity()
            {
                let id = tab.id;
                let epoch = self.selection_epoch;
                let ticket = activity.ticket;
                rows.push((
                    activity.finished,
                    KeyedView::new(
                        format!("activity-scratchpad-{id}"),
                        StackPanel::new().children((
                            overview_action(
                                "SSH scratchpad",
                                "Open SSH scratchpad activity",
                                "\u{e917}",
                                ctx.callback(move |_| {
                                    Message::Diagnostics(Action::ResumeScratchpad(
                                        id,
                                        epoch,
                                        ticket.clone(),
                                    ))
                                }),
                            ),
                            overview_row_caption(&format!("SSH pane {}", activity.pane)),
                            overview_row_caption(&activity.summary),
                        )),
                    ),
                ));
            }
            if let Page::SyscallTrace(page) = &tab.value.page
                && let Some(activity) = page.diagnostics_activity()
            {
                let id = tab.id;
                rows.push(row(
                    "Syscall capture",
                    format!("activity-syscall-{id}"),
                    activity,
                    ctx.callback(move |_| Message::SyscallView(syscall_view::Action::Resume(id))),
                ));
            }
        }
        if rows.is_empty() {
            return Vec::new();
        }
        rows.sort_by_key(|(finished, _)| *finished);
        std::iter::once(KeyedView::new(
            "activity-heading",
            TextBlock::new().text("Activity").font_size(16.0),
        ))
        .chain(rows.into_iter().map(|(_, row)| row))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triage_batch_history_disambiguates_identical_folder_names_in_either_order() {
        let a = "January/fleet/summary.json";
        let b = "February/fleet/summary.json";
        let mut comparison = SavedComparison {
            kind: Kind::TriageBatch,
            sides: [vec![a.into()], vec![b.into()]],
            capture_reports: [None, None],
        };
        assert_eq!(comparison_sides(&comparison), format!("{a} → {b}"));
        comparison.sides.reverse();
        assert_eq!(comparison_sides(&comparison), format!("{b} → {a}"));
        comparison.sides[0][0] = "dev/summary.json".into();
        assert_eq!(
            comparison_sides(&comparison),
            "dev · summary.json → fleet · summary.json"
        );
    }

    #[test]
    fn recent_buttons_follow_the_file_and_comparison_across_catalog_updates() {
        let mut recent = Recent::default();
        let catalog = || {
            let mut catalog = Catalog::default();
            for name in ["one", "two"] {
                let paths = vec![format!("{name}.json").into()];
                catalog.entries.push(Entry {
                    artifact: Artifact {
                        kind: Kind::TriageReport,
                        paths: paths.clone(),
                    },
                    pinned: false,
                    capture_report: None,
                });
                catalog.comparisons.push(SavedComparison {
                    kind: Kind::TriageReport,
                    sides: [vec!["baseline.json".into()], paths],
                    capture_reports: [None, None],
                });
            }
            catalog
        };
        recent.receive_catalog(Ok(catalog()));
        let mut catalog = catalog();
        let first = recent.entries[0].key();
        let pair = recent.comparisons[0].key();
        catalog.entries.reverse();
        catalog.comparisons.reverse();
        recent.receive_catalog(Ok(catalog));
        assert_ne!(recent.entries[0].key(), first);
        assert_ne!(recent.comparisons[0].key(), pair);
        assert_eq!(recent.entries[1].key(), first);
        assert_eq!(recent.comparisons[1].key(), pair);
    }

    #[test]
    fn a_history_refresh_preserves_feedback_from_an_independent_file_operation() {
        let saved = "Saved packet excerpt ZIP · shared.zip";
        let mut recent = Recent {
            pending: true,
            status: Some(saved.into()),
            ..Recent::default()
        };
        recent.receive_catalog(Err("Recent diagnostics are unavailable".into()));
        assert!(!recent.pending);
        assert_eq!(recent.status.as_deref(), Some(saved));
        assert_eq!(
            recent.catalog_error.as_deref(),
            Some("Recent diagnostics are unavailable")
        );

        recent.pending = true;
        recent.receive_catalog(Ok(Catalog::default()));
        assert!(!recent.pending);
        assert_eq!(recent.status.as_deref(), Some(saved));
        assert!(recent.catalog_error.is_none());
    }

    #[test]
    fn activity_retains_original_endpoint_and_ignores_unrelated_completion() {
        let ticket = Arc::new(());
        let mut activity = Activity::start(&ticket, "pilot", "2001:db8::1", 2222, None);
        assert_eq!(activity.endpoint, "pilot@[2001:db8::1]:2222");
        assert_eq!(activity.summary(), "Running");
        activity.record_progress(&Arc::new(()), "Unrelated".into());
        assert_eq!(activity.summary(), "Running");
        activity.record_progress(&ticket, "4 of 10 checks finished".into());
        assert_eq!(activity.summary(), "4 of 10 checks finished");
        activity.stopping();
        let saved = Ok(Some("Saved"));
        let summary = |outcome: &&str| Some((*outcome).into());
        activity.finish(&Arc::new(()), &saved, summary);
        assert_eq!(activity.summary(), "Stop requested · saving collected data");
        activity.finish(&ticket, &saved, summary);
        activity.stopping();
        activity.finish(&ticket, &Err("Late callback".into()), summary);
        activity.record_progress(&ticket, "Late progress".into());
        assert_eq!(activity.summary(), "Saved");
    }
}
