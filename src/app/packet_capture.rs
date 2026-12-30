use super::*;
use crate::app::openrouter_assistance::packets::Origin as PacketOrigin;
use chrono::{DateTime, Local, TimeZone};
use diagnostics::install::{Location, Offer};
use std::{
    num::{NonZeroU32, NonZeroU64},
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
};
use w11term::{
    control::PacketCaptureOptions,
    diagnostic_history::Kind as ArtifactKind,
    ssh::{
        CaptureReportDetails, CaptureReportVerification, CaptureStop, LocalPacketCapture,
        PacketCapture, PacketCaptureComparison, PacketCaptureExcerpt, PacketCaptureExcerptPair,
        PacketCaptureExcerptPairPlan, PacketCaptureExcerptPlan, PacketCaptureInterfaces,
        PacketCapturePlan, PacketCaptureScope, PacketConversationEndpoints, ToolUnavailable,
        ip_protocol_label, open_capture_comparison_in_wireshark, open_capture_in_wireshark,
        open_capture_interval_in_wireshark, open_capture_pair_in_wireshark,
        verify_packet_capture_report,
    },
};

mod compare;
mod conversations;
mod plot;
mod report;
mod timeline;
pub(super) use report::CaptureInput;
use report::OpenedCapture;

pub(super) const LABEL: &str = "Packet capture";
const WIRESHARK_DOWNLOAD: &str = "https://www.wireshark.org/download.html";
const HEALTH_INTERFACE_PANE_HINT: &str =
    "Return to the SSH pane where you selected this interface, or choose an interface here.";
const HEALTH_SOCKET_PANE_HINT: &str = "Return to the SSH pane where you selected this socket.";

#[derive(Clone, Copy)]
pub enum Field {
    Interface,
    Filter,
    Seconds,
    Snapshot,
    Budget,
    PacketLimit,
    RotateFiles,
    Scratch,
}

pub enum Action {
    Open,
    Close,
    NewCapture,
    ReturnToSource(diagnostics::SourceLink),
    EditReview,
    Edit(Field, String),
    ListInterfaces,
    Interfaces(
        Arc<()>,
        flame_graph::Connection,
        anyhow::Result<PacketCaptureInterfaces>,
    ),
    SelectInterface(flame_graph::Connection, String),
    SelectSavedInterface(PathBuf, usize),
    LocalTimeline(Arc<LocalPacketCapture>, timeline::Change),
    ProtocolsExpanded(bool),
    LocalConversations(
        Arc<LocalPacketCapture>,
        compare::ConversationView,
        conversations::Change,
    ),
    LimitConversationInterval(PathBuf, bool),
    Tmpfs(bool),
    Review,
    Companion(Arc<()>, bool),
    Save,
    SaveReport,
    VerifyReport,
    ReuseSettings,
    SettingsExpanded(bool),
    OpenSettings,
    SaveSettings,
    Stop(Arc<()>),
    OpenCaptureFile(Option<CaptureInput>),
    CompareCapture,
    CompareRepeat,
    Comparison(Arc<()>, compare::Change),
    BackToCapture,
    ChooseWireshark,
    WiresharkDownloadPage,
    OpenWireshark,
    Finished(Arc<()>, Result<Option<Outcome>, String>),
}

#[derive(Clone, Copy)]
pub enum PairDestination {
    Wireshark,
    Excerpt,
}

pub(super) enum SavedComparison {
    Captures([CaptureInput; 2]),
    ExcerptPair([PathBuf; 2]),
    ExcerptFolder(PathBuf),
    ExcerptArchive { archive: PathBuf, parent: PathBuf },
}

#[derive(Clone, Copy)]
enum ComparisonSource {
    CurrentBaseline,
    SavedCaptures,
    SavedExcerptPair,
}

pub enum ComparisonHistory {
    Captures([Option<PathBuf>; 2]),
    ExcerptPair,
}

pub enum Outcome {
    Reviewed(u64, Box<PacketCapturePlan>),
    TcpdumpMissing(flame_graph::Connection, ToolUnavailable),
    Destination(PathBuf),
    Saved(Box<Recording>, Option<Arc<report::Status>>),
    ReportSaved(PathBuf, anyhow::Result<CaptureReportVerification>),
    ReportVerified(
        PathBuf,
        CaptureReportVerification,
        Option<Arc<LocalPacketCapture>>,
    ),
    SettingsLoaded(PathBuf, PacketCaptureOptions),
    SettingsSaved(PathBuf),
    ExcerptSaved(PacketCaptureExcerpt),
    ExcerptPairSaved(PacketCaptureExcerptPair),
    Loaded(OpenedCapture),
    Compared {
        comparison: Arc<PacketCaptureComparison>,
        captures: [Arc<LocalPacketCapture>; 2],
        install_before: bool,
        reports: [Option<Arc<report::Status>>; 2],
        history: ComparisonHistory,
    },
    Swapped(Arc<()>, compare::SwappedComparison),
    ComparedElapsed(Arc<()>, RangeInclusive<usize>, Arc<PacketCaptureComparison>),
    Wireshark(PathBuf),
    WiresharkMissing,
    Opened,
    OpenedBoth,
}

#[derive(Clone, Copy)]
enum FileChoice {
    Capture,
    Compare,
    Save,
    Wireshark,
    OpenSettings,
    SaveSettings,
}

enum WiresharkFilter {
    Interval(Range<i128>),
    Conversation(PacketConversationEndpoints, Option<Range<i128>>),
}

struct ComparisonInputs {
    captures: [PathBuf; 2],
    endpoints: Option<PacketConversationEndpoints>,
    intervals: [Option<Range<i128>>; 2],
}

pub struct Recording {
    receipt: PacketCapture,
    analysis: Result<Arc<LocalPacketCapture>, String>,
}

enum LoadedCapture {
    Captured(Box<Recording>),
    Local(Arc<LocalPacketCapture>),
}

impl LoadedCapture {
    fn path(&self) -> &Path {
        match self {
            Self::Captured(saved) => &saved.receipt.path,
            Self::Local(capture) => &capture.path,
        }
    }
}

#[derive(Clone)]
struct SavedCaptureFile {
    path: PathBuf,
    bytes: u64,
    sha256: String,
    report: Option<Arc<report::Status>>,
}

impl SavedCaptureFile {
    fn open_verified(self) -> anyhow::Result<OpenedCapture> {
        let capture = LocalPacketCapture::open_verified(self.path, self.bytes, &self.sha256)?;
        Ok(OpenedCapture::with_report(Arc::new(capture), self.report))
    }

    fn from_capture(capture: &PacketCapture, report: Option<Arc<report::Status>>) -> Self {
        Self {
            path: capture.path.clone(),
            bytes: capture.bytes,
            sha256: capture.sha256.clone(),
            report,
        }
    }
}

struct Inputs {
    interface: String,
    filter: String,
    seconds: String,
    snapshot: String,
    budget: String,
    packet_limit: String,
    rotate_files: String,
    scratch: String,
    tmpfs: bool,
}

impl Default for Inputs {
    fn default() -> Self {
        Self {
            interface: String::new(),
            filter: String::new(),
            seconds: PacketCaptureOptions::DEFAULT_SECONDS.to_string(),
            snapshot: PacketCaptureOptions::DEFAULT_SNAP_LENGTH.to_string(),
            budget: PacketCaptureOptions::DEFAULT_MAX_MIB.to_string(),
            packet_limit: String::new(),
            rotate_files: String::new(),
            scratch: String::new(),
            tmpfs: false,
        }
    }
}

impl Inputs {
    fn options(&self) -> anyhow::Result<PacketCaptureOptions> {
        PacketCaptureOptions {
            interface: self.interface.trim().into(),
            filter: self.filter.clone(),
            seconds: self
                .seconds
                .trim()
                .parse()
                .context("Enter a duration from 1 to 60 seconds")?,
            snap_length: self
                .snapshot
                .trim()
                .parse()
                .context("Enter a snap length from 64 to 262144 bytes")?,
            max_mib: self
                .budget
                .trim()
                .parse()
                .context("Enter a capture budget from 1 to 64 MiB")?,
            packet_limit: if self.packet_limit.trim().is_empty() {
                None
            } else {
                Some(
                    self.packet_limit
                        .trim()
                        .parse()
                        .context("Enter a positive packet limit")?,
                )
            },
            rotate_files: if self.rotate_files.trim().is_empty() {
                None
            } else {
                Some(
                    self.rotate_files
                        .trim()
                        .parse()
                        .context("Enter 2 to 16 rolling capture files")?,
                )
            },
            scratch_directory: if self.scratch.is_empty() {
                PacketCaptureOptions::default_scratch_directory(self.tmpfs).into()
            } else {
                self.scratch.clone()
            },
            require_tmpfs: self.tmpfs,
        }
        .validate()
    }
}

impl From<PacketCaptureOptions> for Inputs {
    fn from(options: PacketCaptureOptions) -> Self {
        Self {
            interface: options.interface,
            filter: options.filter,
            seconds: options.seconds.to_string(),
            snapshot: options.snap_length.to_string(),
            budget: options.max_mib.to_string(),
            packet_limit: options
                .packet_limit
                .map(|limit| limit.to_string())
                .unwrap_or_default(),
            rotate_files: options
                .rotate_files
                .map(|files| files.to_string())
                .unwrap_or_default(),
            scratch: options.scratch_directory,
            tmpfs: options.require_tmpfs,
        }
    }
}

struct Review {
    pane: u64,
    plan: PacketCapturePlan,
    ticket: Arc<()>,
    companion: bool,
}

impl Review {
    fn source(&self) -> flame_graph::Connection {
        flame_graph::Connection {
            pane: self.pane,
            generation: self.plan.connection_generation,
        }
    }

    fn matches(&self, active: Option<flame_graph::Connection>) -> bool {
        active == Some(self.source())
    }
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) open: bool,
    pub(super) activity: Option<diagnostics::Activity>,
    inputs: Inputs,
    bound_source: Option<CaptureSource>,
    interface_input: ElementRef<TextBox>,
    settings_expanded: bool,
    interfaces: Option<(flame_graph::Connection, PacketCaptureInterfaces)>,
    discovery: Option<Arc<()>>,
    tcpdump_missing: Option<Offer>,
    scroll_revision: u64,
    review: Option<Review>,
    loaded: Option<LoadedCapture>,
    report: Option<Arc<report::Status>>,
    repeat_draft: Option<SavedCaptureFile>,
    repeat_original: Option<SavedCaptureFile>,
    comparison: Option<compare::Comparison>,
    saved_interface: usize,
    timeline_expanded: bool,
    timeline_anchor: ElementRef<Grid>,
    timeline_range: Option<RangeInclusive<usize>>,
    timeline_metric: plot::Metric,
    protocols_expanded: bool,
    ip_conversations: conversations::List,
    transport_conversations: conversations::List,
    limit_conversation_interval: bool,
    wireshark: Option<PathBuf>,
    wireshark_missing: bool,
    pub(super) pending: Option<Arc<()>>,
    stop: Option<CaptureStop>,
    status: Option<String>,
}

#[derive(Clone, Copy)]
struct CaptureSource {
    connection: flame_graph::Connection,
    origin: InterfaceOrigin,
}

#[derive(Clone, Copy)]
enum InterfaceOrigin {
    Suggested,
    Health(PacketCaptureScope),
    // sar provides a device name, but no interface index. Verify the
    // literal name against fresh discovery on the report's own shell.
    Triage,
}

fn message(action: Action) -> Message {
    Message::PacketCapture(action)
}

fn wireshark_help(ctx: &ViewContext<TerminalApp>) -> KeyedView {
    KeyedView::new(
        "wireshark-help",
        StackPanel::new().spacing(4.0).children((
            TextBlock::new().text("Wireshark was not found."),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .automation_name("Choose Wireshark executable…")
                        .on_click(ctx.callback(|_| message(Action::ChooseWireshark)))
                        .content("Browse…"),
                    HyperlinkButton::new()
                        .automation_name("Open Wireshark download page")
                        .on_click(ctx.callback(|_| message(Action::WiresharkDownloadPage)))
                        .content("Download page"),
                )),
        )),
    )
}

fn stop_reason(reason: &str) -> &'static str {
    match reason {
        "stopped" => "Stopped by request",
        "time-limit" => "Time limit reached",
        "packet-limit" => "Packet limit reached",
        "byte-budget" => "Packet ceiling for the byte budget reached",
        _ => "Capture ended",
    }
}

fn text(key: &str, value: impl Into<String>) -> KeyedView {
    KeyedView::new(
        key,
        TextBlock::new()
            .text(value.into())
            .text_wrapping(TextWrapping::Wrap),
    )
}

fn report_text(value: &str) -> String {
    let mut chars = value.chars();
    let mut display = chars
        .by_ref()
        .take(1024)
        .map(|ch| match ch {
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => '�',
            ch if ch.is_control() => '�',
            ch => ch,
        })
        .collect::<String>();
    if chars.next().is_some() {
        display.push('…');
    }
    display
}

fn verified_report_view(path: &Path, details: &CaptureReportDetails) -> Vec<KeyedView> {
    let review = &details.reviewed;
    let options = &review.options;
    let mut rows = vec![
        text("capture-report-heading", "Details from capture report"),
        text(
            "capture-report-file",
            format!(
                "{}\nOriginal capture {}",
                path.display(),
                report_text(&details.file_name)
            ),
        ),
        text(
            "capture-report-endpoint",
            format!(
                "Recorded SSH {}@{}:{}\nHost key {}",
                report_text(&review.user),
                report_text(&review.host),
                review.port,
                report_text(&review.host_key_fingerprint)
            ),
        ),
        text(
            "capture-report-settings",
            format!(
                "Interface {} · {}-byte snap length · {} seconds · {} MiB",
                report_text(&options.interface),
                options.snap_length,
                options.seconds,
                options.max_mib
            ),
        ),
        text(
            "capture-report-filter",
            if options.filter.is_empty() {
                "Capture filter · none".into()
            } else {
                format!("Capture filter · {}", report_text(&options.filter))
            },
        ),
        text(
            "capture-report-count",
            format!(
                "{} · {} packets saved",
                stop_reason(&details.stop_reason),
                details.packets
            ),
        ),
    ];
    let counts = [
        details
            .received_by_filter
            .map(|count| format!("Packets received by filter {count}")),
        details
            .dropped_by_kernel
            .map(|count| format!("Packets dropped by kernel {count}")),
    ];
    let counts = counts.into_iter().flatten().collect::<Vec<_>>();
    if !counts.is_empty() {
        rows.push(text("capture-report-counters", counts.join(" · ")));
    }
    if let Some(rotation) = &details.rotation {
        rows.push(text(
            "capture-report-rotation",
            format!(
                "Rolling capture · {} captured · {} files kept · {} overwritten",
                rotation.captured_packets, rotation.retained_files, rotation.overwritten_files
            ),
        ));
    }
    rows
}

impl Panel {
    pub(super) fn set_open(&mut self, open: bool) {
        self.open = open;
        if !open {
            self.discovery = None;
        }
    }

    pub(super) fn back_message(&self, parent: Option<Message>) -> Message {
        if self.pending.is_none() {
            if self.comparison.is_some() {
                return message(Action::BackToCapture);
            }
            if self.review.is_some() {
                return message(Action::EditReview);
            }
        }
        parent.unwrap_or(Message::Diagnostics(diagnostics::Action::Open))
    }

    fn begin(&mut self, status: &str) -> Arc<()> {
        let ticket = Arc::new(());
        self.discovery = None;
        self.tcpdump_missing = None;
        self.pending = Some(ticket.clone());
        self.status = Some(status.into());
        ticket
    }

    fn install_local(&mut self, source: OpenedCapture) {
        self.activity = None;
        self.install_recording(LoadedCapture::Local(source.capture), source.report);
        self.repeat_original = None;
    }

    fn install_recording(&mut self, capture: LoadedCapture, report: Option<Arc<report::Status>>) {
        self.scroll_revision = self.scroll_revision.wrapping_add(1);
        self.review = None;
        self.loaded = Some(capture);
        self.report = report;
        self.repeat_draft = None;
        self.comparison = None;
        self.saved_interface = 0;
        self.timeline_expanded = false;
        self.timeline_range = None;
        self.timeline_metric = plot::Metric::default();
        self.protocols_expanded = false;
        self.ip_conversations = conversations::List::default();
        self.transport_conversations = conversations::List::default();
        self.limit_conversation_interval = false;
    }

    fn reusable_settings(&self) -> Option<(&PacketCaptureOptions, u64, &str)> {
        match self.loaded.as_ref()? {
            LoadedCapture::Captured(saved) => {
                let capture = &saved.receipt;
                Some((capture.options(), capture.bytes, &capture.sha256))
            }
            LoadedCapture::Local(_) => {
                let report = self.report.as_ref()?.verified()?;
                let details = report.details.as_ref()?;
                Some((&details.reviewed.options, report.bytes, &report.sha256))
            }
        }
    }

    fn reuse_capture_settings(&mut self) {
        let Some((loaded, (options, bytes, sha256))) =
            self.loaded.as_ref().zip(self.reusable_settings())
        else {
            return;
        };
        match options.clone().validate() {
            Ok(options) => {
                self.repeat_draft = Some(SavedCaptureFile {
                    path: loaded.path().to_owned(),
                    bytes,
                    sha256: sha256.to_owned(),
                    report: self.report.clone(),
                });
                self.inputs = options.into();
                self.bound_source = None;
                self.review = None;
                self.status = Some(
                    "Capture settings restored. Review the selected SSH pane before capturing."
                        .into(),
                );
                let _ = self.interface_input.request_bring_into_view();
                let _ = self.interface_input.request_focus();
            }
            Err(error) => {
                self.status = Some(format!("Invalid recorded capture settings: {error:#}"))
            }
        }
    }

    fn missing_tcpdump(&mut self, source: flame_graph::Connection, help: ToolUnavailable) {
        self.status = None;
        self.wireshark_missing = false;
        self.tcpdump_missing = Some(Offer::capture(source, help));
        if self
            .interfaces
            .as_ref()
            .is_some_and(|(bound, _)| *bound == source)
        {
            self.interfaces = None;
        }
        if self
            .review
            .as_ref()
            .is_some_and(|review| review.matches(Some(source)))
        {
            self.review = None;
        }
    }

    fn install_interfaces(
        &mut self,
        source: flame_graph::Connection,
        list: PacketCaptureInterfaces,
    ) {
        if self.inputs.interface.is_empty()
            && self.bound_source.is_none()
            && self.review.is_none()
            && let Some(primary) = list
                .interfaces
                .first()
                .filter(|entry| entry.recommendation.is_some())
        {
            self.inputs.interface.clone_from(&primary.name);
            // Like a Health selection, never silently carry an inferred device
            // to a different pane or a later SSH generation.
            self.bound_source = Some(CaptureSource {
                connection: source,
                origin: InterfaceOrigin::Suggested,
            });
        }
        self.status = if list.interfaces.is_empty() {
            Some("No interfaces reported. Enter an interface name manually.".into())
        } else if list.truncated {
            Some("Showing 512 interfaces. You can also enter a name manually.".into())
        } else {
            None
        };
        self.interfaces = Some((source, list));
    }

    fn can_review_from(&self, active: Option<flame_graph::Connection>) -> bool {
        let Some(active) = active else { return false };
        let Some(source) = self.bound_source else {
            return true;
        };
        if active != source.connection {
            return false;
        }
        !matches!(source.origin, InterfaceOrigin::Triage)
            || (self.discovery.is_none()
                && self.interfaces.as_ref().is_some_and(|(bound, list)| {
                    *bound == active
                        && list
                            .interfaces
                            .iter()
                            .any(|entry| entry.name == self.inputs.interface)
                }))
    }

    fn capture_scope(&self) -> Option<PacketCaptureScope> {
        match self.bound_source?.origin {
            InterfaceOrigin::Health(scope) => Some(scope),
            _ => None,
        }
    }

    pub(super) fn triage_review_source(&self) -> Option<flame_graph::Connection> {
        let source = self.bound_source?;
        matches!(source.origin, InterfaceOrigin::Triage).then_some(source.connection)
    }

    pub(super) fn health_review_source(&self) -> Option<flame_graph::Connection> {
        // Discovery pins its suggested device to a shell too, but only a
        // selection from Health has an interface index or socket identity.
        let source = self.bound_source?;
        (self.open && self.comparison.is_none() && self.capture_scope().is_some())
            .then_some(source.connection)
    }

    fn source_away_from(
        &self,
        active: Option<flame_graph::Connection>,
    ) -> Option<flame_graph::Connection> {
        if self.comparison.is_some() || self.pending.is_some() || self.discovery.is_some() {
            return None;
        }
        let source = self
            .review
            .as_ref()
            .map(Review::source)
            .or_else(|| self.bound_source.map(|s| s.connection))?;
        (active != Some(source)).then_some(source)
    }

    fn is_socket_capture(&self) -> bool {
        matches!(self.capture_scope(), Some(PacketCaptureScope::Socket(_)))
    }

    fn source_hint(&self) -> &'static str {
        if self.is_socket_capture() {
            HEALTH_SOCKET_PANE_HINT
        } else {
            HEALTH_INTERFACE_PANE_HINT
        }
    }

    fn conversation_interval_checkbox(
        &self,
        capture: &LocalPacketCapture,
        label: &str,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let timeline = capture.summary.timeline.as_ref()?;
        let start = timeline.start_unix_ns()?;
        let interval = timeline.selection(self.timeline_range.clone())?.bounds;
        let path = capture.path.clone();
        Some(KeyedView::new(
            "conversation-interval",
            CheckBox::new()
                .is_checked(self.limit_conversation_interval)
                .is_enabled(idle)
                .on_is_checked_changed(ctx.callback(move |checked| {
                    message(Action::LimitConversationInterval(path.clone(), checked))
                }))
                .content(format!(
                    "{label} · +{} to +{} s",
                    seconds_text(interval.start.abs_diff(start)),
                    seconds_text(interval.end.abs_diff(start))
                )),
        ))
    }

    fn view(&self, app: &TerminalApp, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let active = app.profile_connection();
        let idle = self.pending.is_none();
        if let Some(comparison) = &self.comparison {
            return comparison.view(self, export_idle, ctx);
        }
        let show_help = idle && self.wireshark_missing;
        let button = |label: &str, enabled, action: fn() -> Action| {
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| message(action())))
                .content(label)
        };
        let input = |key, field, label, value: &str| {
            let editor = TextBox::new()
                .automation_name(label)
                .is_enabled(idle)
                .text(value)
                .on_text_changed(ctx.callback(move |value| message(Action::Edit(field, value))));
            let editor = if matches!(field, Field::Interface) {
                editor.element_ref(&self.interface_input)
            } else {
                editor
            };
            KeyedView::new(
                key,
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new()
                        .text(label)
                        .text_wrapping(TextWrapping::Wrap),
                    editor,
                )),
            )
        };
        let inputs = &self.inputs;
        let destination = PacketCaptureOptions::default_scratch_directory(inputs.tmpfs);
        let mut fields = vec![
            KeyedView::new(
                "settings-files",
                Expander::new()
                    .automation_name("Capture settings files")
                    .automation_id("packet-capture-settings")
                    .is_expanded(self.settings_expanded)
                    .on_is_expanded_changed(
                        ctx.callback(|expanded| message(Action::SettingsExpanded(expanded))),
                    )
                    .slots([
                        SlotView::new(
                            ExpanderSlot::Header,
                            TextBlock::new().text("Capture settings files"),
                        ),
                        SlotView::new(
                            ExpanderSlot::Content,
                            StackPanel::new().spacing(6.0).children((
                                button("Load settings…", idle, || Action::OpenSettings),
                                button(
                                    "Save settings…",
                                    idle && !inputs.interface.trim().is_empty(),
                                    || Action::SaveSettings,
                                ),
                            )),
                        ),
                    ]),
            ),
            input(
                "interface",
                Field::Interface,
                "Linux network interface",
                &inputs.interface,
            ),
            KeyedView::new(
                "list-interfaces",
                button(
                    "List capture interfaces",
                    idle && active.is_some() && self.discovery.is_none(),
                    || Action::ListInterfaces,
                ),
            ),
        ];
        if let Some((source, list)) = &self.interfaces
            && Some(*source) == active
            && !list.interfaces.is_empty()
        {
            if let Some(primary) = list.interfaces.first()
                && let Some(reason) = primary.recommendation
            {
                fields.push(text(
                    "suggestion",
                    format!("Suggested · {} · {reason}", primary.name),
                ));
            }
            let source = *source;
            let same_connection = self.can_review_from(active);
            let selected = list
                .interfaces
                .iter()
                .position(|entry| same_connection && entry.name == inputs.interface);
            let names: Vec<_> = list
                .interfaces
                .iter()
                .map(|entry| entry.name.clone())
                .collect();
            let labels = list.interfaces.iter().map(|entry| {
                if entry.detail.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{} · {}", entry.name, entry.detail)
                }
            });
            fields.push(KeyedView::new(
                "interfaces",
                ComboBox::new()
                    .automation_name("Capture interfaces")
                    .placeholder_text("Choose an interface")
                    .is_enabled(idle)
                    .items_source(labels)
                    .selected_index(selected)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|index| names.get(index))
                            .map_or(Message::ControlIdle, |name| {
                                message(Action::SelectInterface(source, name.clone()))
                            })
                    })),
            ));
        }
        fields.extend([
            input(
                "filter",
                Field::Filter,
                "Capture filter (optional)",
                &inputs.filter,
            ),
            input(
                "seconds",
                Field::Seconds,
                "Duration in seconds",
                &inputs.seconds,
            ),
            input(
                "snapshot",
                Field::Snapshot,
                "Snap length in bytes",
                &inputs.snapshot,
            ),
            input(
                "budget",
                Field::Budget,
                "Maximum capture size in MiB",
                &inputs.budget,
            ),
            input(
                "packet-limit",
                Field::PacketLimit,
                "Packet limit (optional)",
                &inputs.packet_limit,
            ),
            input(
                "rotate-files",
                Field::RotateFiles,
                "Rolling capture files (optional)",
                &inputs.rotate_files,
            ),
            KeyedView::new(
                "tmpfs",
                CheckBox::new()
                    .is_checked(inputs.tmpfs)
                    .is_enabled(idle)
                    .on_is_checked_changed(ctx.callback(|checked| message(Action::Tmpfs(checked))))
                    .content("Use RAM-backed scratch storage"),
            ),
            input(
                "scratch",
                Field::Scratch,
                "Remote scratch directory (optional)",
                &inputs.scratch,
            ),
            text(
                "scratch-default",
                format!("Default scratch directory {destination}"),
            ),
        ]);
        let mut review_details = Vec::new();
        if self.is_socket_capture() {
            fields.push(KeyedView::new(
                "new-capture",
                button("Start a new capture", idle, || Action::NewCapture),
            ));
        }
        if let Some(review) = &self.review {
            let plan = &review.plan;
            let ready = review.matches(active);
            let ticket = review.ticket.clone();
            let limit = plan.effective_packet_limit.map_or_else(
                || "No packet limit".into(),
                |count| format!("Packet ceiling {count}"),
            );
            if let Some(PacketCaptureScope::Interface(index)) = self.capture_scope() {
                review_details.push(text(
                    "health-interface",
                    format!(
                        "SSH Health interface {} · Linux index {index}",
                        plan.options.interface
                    ),
                ));
            }
            review_details.extend([
                text(
                    "endpoint",
                    format!(
                        "{}@{}:{}\nHost key {}",
                        plan.user, plan.host, plan.port, plan.host_key_fingerprint
                    ),
                ),
                KeyedView::new(
                    "companion",
                    diagnostics::companion_checkbox(
                        review.companion,
                        idle && ready,
                        ctx.callback(move |checked| {
                            message(Action::Companion(ticket.clone(), checked))
                        }),
                    ),
                ),
                text(
                    "companion-details",
                    "Includes SSH endpoint, filter, packet counters and SHA-256.",
                ),
                text(
                    "reviewed-scratch",
                    format!("{} ({})", plan.scratch_directory, plan.scratch_filesystem),
                ),
                text(
                    "limits",
                    format!(
                        "{} seconds · {} MiB · {limit}",
                        plan.options.seconds, plan.options.max_mib
                    ),
                ),
                text(
                    "arguments",
                    format!("tcpdump {}", serde_json::json!(&plan.tcpdump_arguments)),
                ),
            ]);
            if let Some(rotation) = plan.rotation {
                review_details.push(text("rotation", format!(
                    "Keep up to {} files · {} bytes per file. The oldest file is replaced when the buffer fills.",
                    rotation.files, rotation.bytes_per_file
                )));
            }
        }
        let mut files = Vec::new();
        if self.reusable_settings().is_some() {
            files.push(KeyedView::new(
                "reuse-capture-settings",
                button("Reuse capture settings", idle, || Action::ReuseSettings),
            ));
        }
        if self.repeat_original.is_some() {
            files.push(KeyedView::new(
                "compare-repeat-capture",
                button("Compare with original capture", idle, || {
                    Action::CompareRepeat
                }),
            ));
        }
        if let Some(LoadedCapture::Captured(recording)) = &self.loaded {
            let saved = &recording.receipt;
            let reason = stop_reason(saved.stop_reason);
            let packets = if saved.rotation.is_some() {
                "Packets retained"
            } else {
                "Packets captured"
            };
            files.insert(
                0,
                text(
                    "saved-counts",
                    format!(
                        "{reason}\n{packets} {} · {} bytes",
                        saved.packets, saved.bytes
                    ),
                ),
            );
            files.insert(1, text("saved-path", saved.path.display().to_string()));
            files.extend([KeyedView::new(
                "save-capture-report",
                button("Save capture report…", idle, || Action::SaveReport),
            )]);
            if let Some(dropped) = saved.dropped_by_kernel {
                files.push(text(
                    "drops",
                    format!("Packets dropped by kernel {dropped}"),
                ));
            }
            if let Some(rotation) = &saved.rotation {
                files.push(text(
                    "rotation-saved",
                    format!(
                        "Rolling capture · {} captured · {} files kept · {} overwritten",
                        rotation.captured_packets,
                        rotation.retained_files,
                        rotation.overwritten_files
                    ),
                ));
            }
            if let Err(reason) = &recording.analysis {
                files.push(text(
                    "analysis-unavailable",
                    format!("Packet details unavailable · {reason}"),
                ));
            }
        }
        if let Some(capture) = self.local_recording() {
            let summary = &capture.summary;
            let stats = &summary.stats;
            if matches!(self.loaded, Some(LoadedCapture::Local(_))) {
                files.extend([
                    text("local-capture-path", capture.path.display().to_string()),
                    text(
                        "local-capture-details",
                        format!("{} · {} bytes", capture.format_label(), capture.bytes),
                    ),
                    text(
                        "local-packet-counts",
                        format!(
                            "Packets {} · {} captured bytes · {} truncated · {} original bytes",
                            stats.packets,
                            stats.captured_bytes,
                            stats.truncated_packets,
                            stats.original_bytes
                        ),
                    ),
                ]);
            } else if stats.truncated_packets != 0 {
                files.push(text(
                    "truncated-packets",
                    format!("Truncated packets {}", stats.truncated_packets),
                ));
            }
            if let Some(span) = stats.span_ns() {
                files.push(text(
                    "local-packet-span",
                    format!(
                        "Timestamp span {} s · {} of {} packets timestamped",
                        seconds_text(span),
                        stats.timestamped_packets,
                        stats.packets
                    ),
                ));
            } else if stats.packets != 0 {
                files.push(text("local-packet-span", "No usable packet timestamps"));
            }
            if let Some((first, last)) = stats.timestamp_bounds_ns()
                && let (Some(first), Some(last)) =
                    (packet_time(first, &Local), packet_time(last, &Local))
            {
                files.push(text(
                    "local-packet-dates",
                    format!("First packet {first} · Last packet {last}"),
                ));
            }
            files.extend(self.timeline_view(capture, idle, ctx));
            if stats.packets != 0 {
                let protocols = &summary.ip_protocols;
                let mut rows = Vec::new();
                if self.protocols_expanded {
                    rows.push(text(
                        "coverage",
                        format!(
                            "Unclassified packets {} · Unresolved IP protocols {} · Fragmented IP packets {}",
                            protocols.unclassified_packets,
                            protocols.unresolved_protocol_packets,
                            protocols.fragmented_packets,
                        ),
                    ));
                    let mut ranked: Vec<_> = protocols.by_number.iter().collect();
                    ranked.sort_unstable_by_key(|&(number, traffic)| {
                        (std::cmp::Reverse(traffic.captured_bytes), *number)
                    });
                    rows.extend(ranked.into_iter().map(|(&number, traffic)| {
                        let name = ip_protocol_label(number);
                        text(
                            &format!("protocol-{number}"),
                            format!(
                                "{name} · {} packets · {} captured bytes",
                                traffic.packets, traffic.captured_bytes
                            ),
                        )
                    }));
                    let tcp_packets = protocols.tcp_packets();
                    if tcp_packets != 0 {
                        let flags = &protocols.tcp_flags;
                        rows.extend([
                            text(
                                "tcp-coverage",
                                format!(
                                    "TCP flags available on {} of {} TCP packets",
                                    flags.decoded_headers, tcp_packets
                                ),
                            ),
                            text(
                                "tcp-counts",
                                format!(
                                    "SYN without ACK {} · SYN-ACK {} · RST {} · FIN {}",
                                    flags.syn_without_ack, flags.syn_ack, flags.rst, flags.fin
                                ),
                            ),
                        ]);
                    }
                }
                files.push(KeyedView::new(
                    "local-protocols",
                    Expander::new()
                        .automation_name("IP protocols")
                        .automation_id("packet-ip-protocols")
                        .is_expanded(self.protocols_expanded)
                        .on_is_expanded_changed(
                            ctx.callback(|expanded| message(Action::ProtocolsExpanded(expanded))),
                        )
                        .slots([
                            SlotView::new(
                                ExpanderSlot::Header,
                                TextBlock::new().text("IP protocols"),
                            ),
                            SlotView::new(
                                ExpanderSlot::Content,
                                StackPanel::new().spacing(6.0).keyed_children(rows),
                            ),
                        ]),
                ));
            }
            files.extend(self.conversation_browser(
                capture,
                compare::ConversationView::Ip,
                idle,
                ctx,
            ));
            files.extend(self.conversation_browser(
                capture,
                compare::ConversationView::Transport,
                idle,
                ctx,
            ));
            if !summary.interfaces.is_empty() {
                let mut types: Vec<_> = summary
                    .link_types
                    .iter()
                    .copied()
                    .take(8)
                    .map(link_type)
                    .collect();
                let more = summary.link_types.len().saturating_sub(types.len());
                if more != 0 {
                    types.push(format!("{more} more"));
                }
                files.push(text(
                    "local-link-types",
                    format!(
                        "Interfaces {} · {}",
                        summary.interfaces.len(),
                        types.join(", ")
                    ),
                ));
            }
            let multiple_interfaces = summary.interfaces.len() > 1;
            if multiple_interfaces {
                let labels = summary.interfaces.iter().map(|interface| {
                    let mut label = format!("Interface {}", interface.interface_id);
                    if let Some(section) = interface.section {
                        label = format!("Section {section} · {label}");
                    }
                    if let Some(name) = &interface.name {
                        label.push_str(" · ");
                        label.push_str(name);
                    }
                    label
                });
                let path = capture.path.clone();
                files.push(KeyedView::new(
                    "saved-interfaces",
                    ComboBox::new()
                        .automation_name("Saved capture interfaces")
                        .items_source(labels)
                        .selected_index(Some(self.saved_interface))
                        .is_enabled(idle)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                message(Action::SelectSavedInterface(path.clone(), index))
                            })
                        })),
                ));
            }
            if let Some(interface) = summary.interfaces.get(self.saved_interface) {
                let snap = interface.snap_length.map_or_else(
                    || "Unlimited snap length".into(),
                    |length| format!("Snap length {length} bytes"),
                );
                let details = if multiple_interfaces {
                    format!("{} · {snap}", link_type(interface.link_type))
                } else {
                    snap
                };
                let label = match &interface.name {
                    Some(name) => format!("{name} · {details}"),
                    None => details,
                };
                files.push(text("saved-interface-link", label));
                if multiple_interfaces {
                    let stats = &interface.stats;
                    files.push(text(
                        "saved-interface-counts",
                        format!(
                            "Interface packets {} · {} captured bytes · {} truncated · {} original bytes",
                            stats.packets, stats.captured_bytes, stats.truncated_packets, stats.original_bytes
                        ),
                    ));
                    if let Some(span) = stats.span_ns() {
                        files.push(text(
                            "saved-interface-span",
                            format!(
                                "Interface span {} s · {} of {} packets timestamped",
                                seconds_text(span),
                                stats.timestamped_packets,
                                stats.packets
                            ),
                        ));
                    } else if stats.packets != 0 {
                        files.push(text(
                            "saved-interface-span",
                            "No usable timestamps on this interface",
                        ));
                    }
                }
                if let Some(snapshot) = &interface.capture_statistics {
                    let counters = &snapshot.counters;
                    let reported = [
                        ("Received", counters.received),
                        ("Filter accepted", counters.filter_accepted),
                        ("Delivered", counters.delivered),
                    ];
                    let drops = [
                        ("Interface drops", counters.interface_dropped),
                        ("OS drops", counters.os_dropped),
                    ];
                    for (key, values) in [
                        ("capture-reported-counts", reported.as_slice()),
                        ("capture-reported-drops", drops.as_slice()),
                    ] {
                        let counters: Vec<_> = values
                            .iter()
                            .filter_map(|(label, value)| {
                                value.map(|value| format!("{label} {value}"))
                            })
                            .collect();
                        if !counters.is_empty() {
                            files.push(text(key, format!("Reported · {}", counters.join(" · "))));
                        }
                    }
                }
            }
            if let Some(issue) = &summary.issue {
                files.push(text(
                    "local-summary-issue",
                    format!("Partial packet summary · {issue}"),
                ));
            }
        }
        if self.loaded.is_some() {
            files.extend([
                KeyedView::new(
                    "verify-capture-report",
                    button("Verify capture report…", idle, || Action::VerifyReport),
                ),
                KeyedView::new(
                    "compare-captures",
                    button("Compare captures…", idle, || Action::CompareCapture),
                ),
            ]);
            if !show_help {
                files.push(KeyedView::new(
                    "choose-wireshark",
                    button("Choose Wireshark executable…", idle, || {
                        Action::ChooseWireshark
                    }),
                ));
            }
        }
        if let Some(report) = &self.report {
            files.extend(report.fields());
        }
        files.push(KeyedView::new(
            "open-capture-file",
            button("Open capture file…", idle, || {
                Action::OpenCaptureFile(None)
            }),
        ));
        // Stage changes remount just the scroller at its top. Keep the
        // current step, operation state and primary action in a fixed header.
        let mut bar = Vec::new();
        let mut body = review_details;
        let stage = format!("capture-body-{}", self.scroll_revision);
        if self.review.is_some() || self.triage_review_source().is_some() {
            body.append(&mut fields);
        }
        body.append(&mut files);
        body.append(&mut fields);
        if let Some(status) = &self.status {
            bar.push(KeyedView::new(
                "status",
                ScrollViewer::new().max_height(74.0).content(
                    TextBlock::new()
                        .text(status)
                        .text_wrapping(TextWrapping::Wrap),
                ),
            ));
        }
        if show_help {
            bar.push(wireshark_help(ctx));
        } else if idle
            && let Some(offer) = &self.tcpdump_missing
            && Some(offer.source) == active
        {
            bar.push(KeyedView::new(
                "tcpdump-install",
                offer.view(Location::Tcpdump, app, ctx),
            ));
        } else if self.discovery.is_some() {
            bar.push(text(
                "discovery",
                if self.triage_review_source().is_some() {
                    "Checking the interface from Linux triage…"
                } else {
                    "Finding the primary network interface…"
                },
            ));
        } else if let Some(source) = self.source_away_from(active) {
            if let Some(link) =
                diagnostics::SourceLink::view(app, source, "packet capture", ctx, |link| {
                    message(Action::ReturnToSource(link))
                })
            {
                bar.push(link);
            } else {
                let hint = if self.is_socket_capture() {
                    "The original SSH session ended. Select the socket again in Health or start a new capture."
                } else if self.bound_source.is_some() {
                    "The original SSH session ended. Choose an interface on the current connection."
                } else {
                    "The original SSH session ended. Review the settings on the current connection."
                };
                bar.push(text("source-ended", hint));
            }
        } else if self.stop.is_none() && self.status.is_none() {
            if active.is_none() {
                bar.push(text("choose-pane", "Select a connected Linux SSH pane."));
            } else if self.triage_review_source().is_some() && !self.can_review_from(active) {
                bar.push(text("missing-device", "The triage interface was not confirmed. Refresh the interface list or choose another device."));
            } else if inputs.interface.trim().is_empty() {
                bar.push(text(
                    "choose-interface",
                    "Choose or enter a network interface to review.",
                ));
            }
        }
        if !idle || self.discovery.is_some() {
            bar.push(KeyedView::new(
                "progress",
                diagnostics::capture_progress("Packet capture progress", self.activity.as_ref()),
            ));
        }
        if let Some((stop, ticket)) = self.stop.as_ref().zip(self.pending.as_ref()) {
            let ticket = ticket.clone();
            bar.push(KeyedView::new(
                "stop",
                Button::new()
                    .is_enabled(!stop.is_requested())
                    .on_click(ctx.callback(move |_| message(Action::Stop(ticket.clone()))))
                    .content("Stop and save"),
            ));
        } else if let Some(review) = &self.review {
            let plan = &review.plan;
            bar.push(text(
                "review-destination",
                format!(
                    "{} · {} · {} s · {} MiB",
                    report_text(&plan.host),
                    plan.options.interface,
                    plan.options.seconds,
                    plan.options.max_mib
                ),
            ));
            bar.push(KeyedView::new(
                "save",
                button(
                    "Capture and save…",
                    idle && review.matches(active),
                    || Action::Save,
                ),
            ));
        } else if self.loaded.is_some() {
            bar.push(KeyedView::new(
                "open",
                button("Open in Wireshark", idle, || Action::OpenWireshark),
            ));
        }
        if self.stop.is_none()
            && self
                .review
                .as_ref()
                .is_none_or(|review| !review.matches(active))
        {
            bar.push(KeyedView::new(
                "review",
                button(
                    "Review packet capture",
                    idle && self.can_review_from(active) && !inputs.interface.trim().is_empty(),
                    || Action::Review,
                ),
            ));
        }
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .keyed_children([
                KeyedView::new(
                    "capture-header",
                    Border::new()
                        .margin(Thickness::new(12.0, 8.0, 12.0, 0.0))
                        .content(StackPanel::new().spacing(6.0).children((
                            diagnostics::header(
                                LABEL,
                                "Close packet capture",
                                ctx.callback(|_| message(Action::Close)),
                                ctx,
                            ),
                            StackPanel::new().spacing(5.0).keyed_children(bar),
                        ))),
                ),
                KeyedView::new(
                    stage,
                    Border::new().grid_row(1).padding(12.0).content(
                        ScrollViewer::new()
                            .content(StackPanel::new().spacing(8.0).keyed_children(body)),
                    ),
                ),
            ])
    }
}

#[cfg(test)]
fn timeline_fixture(path: &Path, timestamps: &[u32]) -> LocalPacketCapture {
    // A tiny synthetic classic pcap with one-byte records.
    let mut file = vec![
        0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 0, 0, 0, 101, 0, 0, 0,
    ];
    for &micros in timestamps {
        for field in [123456789, micros, 1, 1] {
            file.extend(field.to_le_bytes());
        }
        file.push(0);
    }
    std::fs::write(path, file).unwrap();
    LocalPacketCapture::open(path.to_owned()).unwrap()
}

fn seconds_text(ns: u128) -> String {
    let fraction = format!("{:09}", ns % 1_000_000_000);
    let digits = fraction.trim_end_matches('0').len().max(3);
    format!("{}.{}", ns / 1_000_000_000, &fraction[..digits])
}

fn packet_time(unix_ns: i128, zone: &impl TimeZone) -> Option<String> {
    let seconds = i64::try_from(unix_ns.div_euclid(1_000_000_000)).ok()?;
    let nanos = unix_ns.rem_euclid(1_000_000_000) as u32;
    let time = DateTime::from_timestamp(seconds, nanos)?
        .with_timezone(zone)
        .fixed_offset();
    time.naive_utc().checked_add_offset(*time.offset())?;
    Some(time.format("%Y-%m-%d %H:%M:%S%.f %:z").to_string())
}

fn packet_interval_times(interval: Range<i128>, zone: &impl TimeZone) -> Option<String> {
    let start = packet_time(interval.start, zone)?;
    let end = packet_time(interval.end, zone)?;
    Some(format!("{start} to before {end}"))
}

fn link_type(value: u16) -> String {
    match value {
        0 => "BSD loopback",
        1 => "Ethernet",
        101 => "Raw IP",
        105 => "IEEE 802.11",
        108 => "OpenBSD loopback",
        113 => "Linux cooked",
        127 => "IEEE 802.11 with Radiotap",
        276 => "Linux cooked v2",
        _ => return format!("Link type {value}"),
    }
    .into()
}

fn resolve_wireshark(
    configured: Option<PathBuf>,
    program_files: impl IntoIterator<Item = PathBuf>,
) -> Option<PathBuf> {
    // Never silently substitute a different viewer for an explicit choice.
    if let Some(path) = configured {
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    program_files
        .into_iter()
        .map(|root| root.join("Wireshark").join("Wireshark.exe"))
        .find(|path| path.is_absolute() && path.is_file())
}

impl TerminalApp {
    pub(super) fn compare_saved_packet_captures(
        &mut self,
        saved: SavedComparison,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.packet_capture.pending.is_some() {
            return false;
        }
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::PacketCapture));
        let status = if matches!(saved, SavedComparison::ExcerptArchive { .. }) {
            "Importing packet excerpt ZIP…"
        } else {
            "Comparing saved packet captures…"
        };
        let ticket = self.packet_capture.begin(status);
        work(ctx, ticket, move || {
            let outcome = match saved {
                SavedComparison::Captures([before, after]) => {
                    let before =
                        OpenedCapture::open(before).context("Opening the before capture")?;
                    compare_captures(before, after, ComparisonSource::SavedCaptures)?
                }
                SavedComparison::ExcerptPair(paths) => compare_excerpt_pair(paths)?,
                SavedComparison::ExcerptFolder(folder) => {
                    compare_excerpt_pair(PacketCaptureExcerptPair::paths_in(&folder)?)?
                }
                SavedComparison::ExcerptArchive { archive, parent } => {
                    let (_, captures) =
                        PacketCaptureExcerptPair::unpack_and_open(&archive, &parent)?;
                    build_excerpt_comparison(captures)
                }
            };
            Ok(Some(outcome))
        });
        true
    }

    pub(super) fn reviewed_packets_available(&self, revision: &PacketOrigin) -> bool {
        let panel = &self.packet_capture;
        panel.open
            && panel.pending.is_none()
            && match revision {
                PacketOrigin::Compared(revision) => panel
                    .comparison
                    .as_ref()
                    .is_some_and(|view| view.matches_review(revision)),
                PacketOrigin::Local(source) => panel
                    .local_recording()
                    .is_some_and(|capture| source.ptr_eq(&Arc::downgrade(capture))),
            }
    }

    pub(super) fn selected_packet_range(
        &self,
        revision: &PacketOrigin,
    ) -> Option<RangeInclusive<usize>> {
        if !self.reviewed_packets_available(revision) {
            return None;
        }
        let panel = &self.packet_capture;
        if let Some(view) = &panel.comparison {
            return view.review_range();
        }
        panel.selected_local_bins()
    }

    pub(super) fn packet_range_summary(
        &self,
        range: RangeInclusive<usize>,
    ) -> Option<(String, String)> {
        let panel = &self.packet_capture;
        if let Some(view) = &panel.comparison {
            return view.range_summary(range);
        }
        if panel.selected_local_bins()? != range {
            return None;
        }
        timeline::review::summary(panel.local_recording()?, range)
    }

    pub(super) fn inspect_packet_range(&mut self, range: RangeInclusive<usize>) {
        let panel = &mut self.packet_capture;
        if let Some(view) = panel.comparison.as_mut() {
            view.inspect_range(range);
        } else if let Some(capture) = panel.local_recording()
            && let Some(chart) = &capture.summary.timeline
            && let Some(selection) = chart.selection(Some(range))
        {
            panel.timeline_expanded = true;
            panel.timeline_range = Some(selection.bins);
            let _ = panel.timeline_anchor.request_bring_into_view();
        }
    }

    pub(super) fn with_packet_capture(&self, content: View, ctx: &ViewContext<Self>) -> View {
        let review_visible = (self.packet_capture.comparison.is_some()
            || self.packet_capture.local_recording().is_some())
            && self
                .tabs
                .active()
                .is_some_and(|tab| matches!(tab.page, Page::OpenRouter(_)));
        let width = if review_visible {
            (self.workspace_width() * 0.5).clamp(285.0, 850.0)
        } else {
            (self.workspace_width() * 0.4).clamp(285.0, 520.0)
        };
        let panel = self
            .packet_capture
            .view(self, self.export.pending.is_none(), ctx);
        self.diagnostics_layout(content, "packet-capture", panel, width)
    }

    pub(super) fn open_health_packet_capture(
        &mut self,
        source: flame_graph::Connection,
        name: String,
        index: NonZeroU32,
    ) {
        self.open_health_capture(
            source,
            name,
            String::new(),
            PacketCaptureScope::Interface(index),
        );
    }

    pub(super) fn open_health_socket_capture(
        &mut self,
        source: flame_graph::Connection,
        filter: String,
        namespace: NonZeroU64,
    ) {
        self.open_health_capture(
            source,
            "any".into(),
            filter,
            PacketCaptureScope::Socket(namespace),
        );
    }

    fn open_health_capture(
        &mut self,
        source: flame_graph::Connection,
        name: String,
        filter: String,
        scope: PacketCaptureScope,
    ) {
        if self.profile_connection() != Some(source) || self.packet_capture.pending.is_some() {
            return;
        }
        self.command_reference.close();
        self.preserve_health_for_capture(health::Capture::Packets);
        self.prepare_bound_capture(source, name, filter, InterfaceOrigin::Health(scope));
    }

    pub(super) fn show_triage_packet_capture(
        &mut self,
        source: flame_graph::Connection,
        name: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.command_reference.close();
        self.prepare_bound_capture(source, name, String::new(), InterfaceOrigin::Triage);
        self.list_packet_interfaces(ctx);
    }

    fn prepare_bound_capture(
        &mut self,
        source: flame_graph::Connection,
        name: String,
        filter: String,
        origin: InterfaceOrigin,
    ) {
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::PacketCapture));
        let panel = &mut self.packet_capture;
        panel.inputs = Inputs {
            interface: name,
            filter,
            ..Inputs::default()
        };
        panel.bound_source = Some(CaptureSource {
            connection: source,
            origin,
        });
        panel.scroll_revision = panel.scroll_revision.wrapping_add(1);
        panel.wireshark_missing = false;
        panel.discovery = None;
        panel.interfaces = None;
        panel.tcpdump_missing = None;
        panel.review = None;
        panel.repeat_draft = None;
        panel.comparison = None;
        panel.status = None;
    }

    pub(super) fn packet_capture_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Open => {
                self.command_reference.close();
                self.set_diagnostics_drawer(Some(diagnostics::Drawer::PacketCapture));
                let panel = &self.packet_capture;
                if panel.pending.is_none()
                    && panel.discovery.is_none()
                    && panel.comparison.is_none()
                    && panel.review.is_none()
                    && panel.bound_source.is_none()
                    && panel.inputs.interface.is_empty()
                    && self.profile_connection().is_some()
                {
                    self.list_packet_interfaces(ctx);
                }
            }
            Action::Interfaces(ticket, source, result) => {
                let active = self.profile_connection();
                let panel = &mut self.packet_capture;
                if panel
                    .discovery
                    .take_if(|t| Arc::ptr_eq(t, &ticket))
                    .is_some()
                    && panel.open
                    && active == Some(source)
                {
                    match result {
                        Ok(list) => panel.install_interfaces(source, list),
                        Err(error) => match error.downcast::<ToolUnavailable>() {
                            Ok(help) => panel.missing_tcpdump(source, help),
                            Err(error) => {
                                panel.status = Some(format!(
                                    "Interface discovery failed. Enter a name manually or retry. {error:#}"
                                ))
                            }
                        },
                    }
                }
            }
            Action::Close => {
                self.packet_capture.set_open(false);
                self.close_empty_diagnostics_window(ctx);
            }
            Action::Stop(ticket) => {
                let panel = &mut self.packet_capture;
                if panel
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &ticket))
                    && let Some(stop) = &panel.stop
                {
                    stop.request();
                    if let Some(activity) = &mut panel.activity {
                        activity.stopping();
                    }
                    panel.status = Some("Stop requested. Saving the completed capture…".into());
                }
            }
            Action::Finished(ticket, result) => self.packet_capture_finished(ticket, result, ctx),
            action
                if self.packet_capture.open
                    && (self.packet_capture.pending.is_none()
                        || matches!(
                            action,
                            Action::LocalConversations(
                                _,
                                _,
                                conversations::Change::Expanded(_)
                                    | conversations::Change::Select { .. }
                            ) | Action::ProtocolsExpanded(_)
                                | Action::LocalTimeline(_, timeline::Change::Expanded(_))
                                | Action::SettingsExpanded(_)
                                | Action::Comparison(_, compare::Change::Pair { .. })
                                | Action::Comparison(_, compare::Change::ProtocolsExpanded(_))
                                | Action::Comparison(_, compare::Change::TimelineExpanded(_))
                        )) =>
            {
                self.packet_capture_input(action, ctx);
            }
            _ => (),
        }
    }

    pub(super) fn tcpdump_install_offer(&mut self) -> Option<&mut Offer> {
        let active = self.profile_connection()?;
        let panel = &mut self.packet_capture;
        if !panel.open
            || panel.pending.is_some()
            || panel.wireshark_missing
            || panel.comparison.is_some()
        {
            return None;
        }
        panel
            .tcpdump_missing
            .as_mut()
            .filter(|offer| offer.source == active)
    }

    fn packet_capture_input(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let active = self.profile_connection();
        let panel = &mut self.packet_capture;
        match action {
            Action::ReturnToSource(link) => {
                let current = panel.source_away_from(active);
                link.follow(self, current, ctx);
            }
            Action::EditReview => {
                panel.review = None;
                panel.status = None;
                let _ = panel.interface_input.request_bring_into_view();
            }
            Action::NewCapture if panel.is_socket_capture() => {
                panel.inputs = Inputs::default();
                panel.bound_source = None;
                panel.review = None;
                panel.status = None;
            }
            Action::Edit(field, value) => {
                let current = match field {
                    Field::Interface => &mut panel.inputs.interface,
                    Field::Filter => &mut panel.inputs.filter,
                    Field::Seconds => &mut panel.inputs.seconds,
                    Field::Snapshot => &mut panel.inputs.snapshot,
                    Field::Budget => &mut panel.inputs.budget,
                    Field::PacketLimit => &mut panel.inputs.packet_limit,
                    Field::RotateFiles => &mut panel.inputs.rotate_files,
                    Field::Scratch => &mut panel.inputs.scratch,
                };
                if *current != value {
                    *current = value;
                    if matches!(field, Field::Interface) && !panel.is_socket_capture() {
                        panel.bound_source = None;
                        panel.discovery = None;
                    }
                    panel.review = None;
                    panel.status = None;
                }
            }
            Action::Tmpfs(checked) if checked != panel.inputs.tmpfs => {
                panel.inputs.tmpfs = checked;
                panel.review = None;
                panel.status = None;
            }
            Action::ListInterfaces if panel.discovery.is_none() => self.list_packet_interfaces(ctx),
            Action::SelectInterface(source, name) if active == Some(source) => {
                if (panel.inputs.interface != name || !panel.can_review_from(active))
                    && panel.interfaces.as_ref().is_some_and(|(bound, list)| {
                        *bound == source && list.interfaces.iter().any(|entry| entry.name == name)
                    })
                {
                    panel.discovery = None;
                    panel.inputs.interface = name;
                    if !panel.is_socket_capture() {
                        panel.bound_source = None;
                    }
                    panel.review = None;
                    panel.status = None;
                }
            }
            Action::SelectSavedInterface(path, index) => {
                if let Some(capture) = panel.local_recording()
                    && capture.path == path
                    && index < capture.summary.interfaces.len()
                {
                    panel.saved_interface = index;
                }
            }
            Action::LocalTimeline(capture, change) => {
                self.local_timeline_action(capture, change, ctx)
            }
            Action::ProtocolsExpanded(expanded) => panel.protocols_expanded = expanded,
            Action::LocalConversations(capture, view, change) => {
                if !panel
                    .local_recording()
                    .is_some_and(|current| Arc::ptr_eq(current, &capture))
                {
                    return;
                }
                if let Some((endpoints, destination)) = panel
                    .conversation_list_mut(view)
                    .update(&capture, view, change)
                {
                    self.local_conversation(capture, endpoints, destination, ctx);
                }
            }
            Action::LimitConversationInterval(path, limit) => {
                if let Some(capture) = panel.local_recording()
                    && capture.path == path
                    && capture.summary.timeline.is_some()
                {
                    panel.limit_conversation_interval = limit;
                }
            }
            Action::Review => self.review_packet_capture(ctx),
            Action::Companion(ticket, checked) => {
                if let Some(review) = &mut panel.review
                    && Arc::ptr_eq(&ticket, &review.ticket)
                    && review.matches(active)
                {
                    review.companion = checked;
                }
            }
            Action::Save => self.choose_capture_file(FileChoice::Save, ctx),
            Action::SaveReport => self.save_packet_report(ctx),
            Action::VerifyReport => self.verify_packet_report(ctx),
            Action::ReuseSettings => {
                panel.discovery = None;
                panel.reuse_capture_settings();
            }
            Action::SettingsExpanded(expanded) => panel.settings_expanded = expanded,
            Action::OpenSettings => self.choose_capture_file(FileChoice::OpenSettings, ctx),
            Action::SaveSettings => self.choose_capture_file(FileChoice::SaveSettings, ctx),
            Action::OpenCaptureFile(None) => self.choose_capture_file(FileChoice::Capture, ctx),
            Action::OpenCaptureFile(Some(input)) => {
                let ticket = panel.begin("Opening packet capture…");
                work(ctx, ticket, move || {
                    Ok(Some(Outcome::Loaded(OpenedCapture::open(input)?)))
                });
            }
            Action::CompareCapture => self.choose_capture_file(FileChoice::Compare, ctx),
            Action::CompareRepeat => self.compare_repeated_packet_capture(ctx),
            Action::Comparison(revision, compare::Change::Swap) => {
                let Some(request) = panel
                    .comparison
                    .as_ref()
                    .and_then(|comparison| comparison.swap_request(&revision))
                else {
                    return;
                };
                let ticket = panel.begin("Swapping packet captures…");
                work(ctx, ticket, move || {
                    Ok(Some(Outcome::Swapped(revision, request.compare()?)))
                });
            }
            Action::Comparison(revision, compare::Change::OpenRouter) => {
                if let Some(evidence) = panel
                    .comparison
                    .as_ref()
                    .and_then(|comparison| comparison.openrouter_preview(&revision))
                {
                    self.review_packets_with_openrouter(evidence, ctx);
                }
            }
            Action::Comparison(revision, compare::Change::Export) => {
                if let Some(comparison) = panel
                    .comparison
                    .as_ref()
                    .and_then(|comparison| comparison.export_model(&revision))
                {
                    self.begin_comparison_export(
                        text_export::Subject::PacketComparison,
                        move |output, format| match format {
                            file_picker::ComparisonFormat::Text => comparison.write_report(output),
                            file_picker::ComparisonFormat::Json => comparison.write_json(output),
                        },
                        ctx,
                    );
                }
            }
            Action::Comparison(revision, compare::Change::CompareElapsed(range)) => {
                let Some((paths, interval, model)) = panel
                    .comparison
                    .as_ref()
                    .and_then(|comparison| comparison.elapsed_request(&revision, &range))
                else {
                    return;
                };
                let ticket = panel.begin("Comparing the selected elapsed interval…");
                work(ctx, ticket, move || {
                    let comparison = Arc::new(model.rescan_elapsed(paths, interval)?);
                    Ok(Some(Outcome::ComparedElapsed(revision, range, comparison)))
                });
            }
            Action::Comparison(revision, compare::Change::SaveTimelineExcerpt(side, range)) => {
                let Some((path, bounds, model)) = panel
                    .comparison
                    .as_ref()
                    .and_then(|comparison| comparison.excerpt_request(&revision, side, &range))
                else {
                    return;
                };
                self.save_capture_excerpt(move || model.prepare_excerpt(side, path, bounds), ctx);
            }
            Action::Comparison(revision, compare::Change::SaveConversationExcerpt(selection)) => {
                let Some(prepare) = panel
                    .comparison
                    .as_ref()
                    .and_then(|comparison| comparison.pair_excerpt_job(&revision, &selection))
                else {
                    return;
                };
                self.save_capture_excerpt(prepare, ctx);
            }
            Action::Comparison(revision, compare::Change::OpenBoth(selection)) => {
                let Some(request) = panel
                    .comparison
                    .as_ref()
                    .and_then(|comparison| comparison.both_inputs(&revision, selection))
                else {
                    return;
                };
                self.open_packet_comparison_viewers(request, ctx);
            }
            Action::Comparison(revision, compare::Change::SaveBoth(selection)) => {
                let Some(prepare) = panel
                    .comparison
                    .as_ref()
                    .and_then(|comparison| comparison.both_excerpt_job(&revision, selection))
                else {
                    return;
                };
                self.save_paired_capture_excerpts(prepare, ctx);
            }
            Action::Comparison(revision, change) => {
                if let Some((capture, filter)) = panel
                    .comparison
                    .as_mut()
                    .and_then(|comparison| comparison.update(&revision, change))
                {
                    self.open_packet_viewer(capture, Some(filter), ctx);
                }
            }
            Action::BackToCapture => {
                if let Some(baseline) = panel
                    .comparison
                    .take()
                    .and_then(|comparison| comparison.swapped_baseline())
                {
                    panel.install_local(baseline);
                }
            }
            Action::ChooseWireshark => self.choose_capture_file(FileChoice::Wireshark, ctx),
            Action::WiresharkDownloadPage if panel.wireshark_missing => {
                Self::open_link(WIRESHARK_DOWNLOAD);
            }
            Action::OpenWireshark => {
                let Some(capture) = &panel.loaded else { return };
                let path = capture.path().to_owned();
                self.open_packet_viewer(path, None, ctx);
            }
            _ => (),
        }
    }

    fn local_conversation(
        &mut self,
        local: Arc<LocalPacketCapture>,
        endpoints: PacketConversationEndpoints,
        destination: PairDestination,
        ctx: &ComponentContext<Self>,
    ) {
        let panel = &self.packet_capture;
        let interval = if panel.limit_conversation_interval {
            let Some(interval) = panel.local_interval(&local) else {
                return;
            };
            Some(interval)
        } else {
            None
        };
        match destination {
            PairDestination::Wireshark => self.open_packet_viewer(
                local.path.clone(),
                Some(WiresharkFilter::Conversation(endpoints, interval)),
                ctx,
            ),
            PairDestination::Excerpt => {
                self.save_capture_excerpt(
                    move || local.prepare_conversation_excerpt(endpoints, interval),
                    ctx,
                );
            }
        }
    }

    fn with_wireshark(
        &mut self,
        status: &str,
        ctx: &ComponentContext<Self>,
        launch: impl FnOnce(&Path) -> anyhow::Result<Outcome> + Send + 'static,
    ) {
        let configured = self.packet_capture.wireshark.clone();
        let ticket = self.packet_capture.begin(status);
        work(ctx, ticket, move || {
            let roots = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from);
            let Some(executable) = resolve_wireshark(configured, roots) else {
                return Ok(Some(Outcome::WiresharkMissing));
            };
            launch(&executable).map(Some)
        });
    }

    fn open_packet_viewer(
        &mut self,
        capture: PathBuf,
        filter: Option<WiresharkFilter>,
        ctx: &ComponentContext<Self>,
    ) {
        self.with_wireshark("Opening Wireshark…", ctx, move |executable| {
            match filter {
                None => open_capture_in_wireshark(&capture, executable),
                Some(WiresharkFilter::Interval(interval)) => {
                    open_capture_interval_in_wireshark(&capture, executable, interval)
                }
                Some(WiresharkFilter::Conversation(endpoints, interval)) => {
                    open_capture_pair_in_wireshark(&capture, executable, endpoints, interval)
                }
            }?;
            Ok(Outcome::Opened)
        });
    }

    fn open_packet_comparison_viewers(
        &mut self,
        request: ComparisonInputs,
        ctx: &ComponentContext<Self>,
    ) {
        self.with_wireshark(
            "Opening both captures in Wireshark…",
            ctx,
            move |executable| {
                open_capture_comparison_in_wireshark(
                    request.captures.each_ref().map(PathBuf::as_path),
                    executable,
                    request.endpoints,
                    request.intervals,
                )?;
                Ok(Outcome::OpenedBoth)
            },
        );
    }

    fn save_capture_excerpt(
        &mut self,
        prepare: impl FnOnce() -> anyhow::Result<PacketCaptureExcerptPlan> + Send + 'static,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let ticket = self.packet_capture.begin("Saving capture excerpt…");
        work(ctx, ticket, move || {
            let plan = prepare()?;
            let purpose =
                file_picker::Purpose::SavePacketExcerpt(plan.source().to_owned(), plan.extension());
            let Some(file) = file_picker::pick(owner, purpose)? else {
                return Ok(None);
            };
            Ok(Some(Outcome::ExcerptSaved(plan.save(file.path)?)))
        });
    }

    fn save_paired_capture_excerpts(
        &mut self,
        prepare: impl FnOnce() -> anyhow::Result<PacketCaptureExcerptPairPlan> + Send + 'static,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let ticket = self.packet_capture.begin("Saving paired packet excerpts…");
        work(ctx, ticket, move || {
            let plan = prepare()?;
            let purpose = file_picker::Purpose::PacketExcerptFolder {
                path: plan.before_source().to_owned(),
                mode: file_picker::PacketExcerptFolderMode::Export,
            };
            let Some(folder) = file_picker::pick(owner, purpose)? else {
                return Ok(None);
            };
            Ok(Some(Outcome::ExcerptPairSaved(plan.save(&folder.path)?)))
        });
    }

    fn list_packet_interfaces(&mut self, ctx: &ComponentContext<Self>) {
        if self.packet_capture.triage_review_source().is_some() {
            // A refresh invalidates both the old match and any plan made
            // with it, including when discovery fails or the device is gone.
            self.packet_capture.review = None;
            self.packet_capture.interfaces = None;
        }
        self.packet_capture.tcpdump_missing = None;
        self.packet_capture.status = None;
        let result = (|| -> anyhow::Result<_> {
            let session = self
                .triage_session()
                .context("Select a connected Linux SSH pane")?;
            let target = session.triage_target()?;
            let source = flame_graph::Connection {
                pane: session.pane_id,
                generation: target.connection_generation(),
            };
            Ok((source, target))
        })();
        let panel = &mut self.packet_capture;
        let (source, target) = match result {
            Ok(value) => value,
            Err(error) => {
                panel.status = Some(format!("{error:#}"));
                return;
            }
        };
        let ticket = Arc::new(());
        panel.discovery = Some(ticket.clone());
        let rejected = message(Action::Interfaces(
            ticket.clone(),
            source,
            Err(anyhow::anyhow!("Worker unavailable")),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target.list_packet_interfaces_blocking();
                message(Action::Interfaces(ticket, source, result))
            },
            rejected,
        );
    }

    fn review_packet_capture(&mut self, ctx: &ComponentContext<Self>) {
        let result = self.packet_capture.inputs.options().and_then(|options| {
            let session = self
                .triage_session()
                .context("Select a connected Linux SSH pane")?;
            let target = session.triage_target()?;
            let source = flame_graph::Connection {
                pane: session.pane_id,
                generation: target.connection_generation(),
            };
            anyhow::ensure!(
                self.packet_capture.can_review_from(Some(source)),
                "{}",
                self.packet_capture.source_hint()
            );
            Ok((source, target, options))
        });
        let panel = &mut self.packet_capture;
        panel.review = None;
        panel.tcpdump_missing = None;
        let (source, target, options) = match result {
            Ok(review) => review,
            Err(error) => {
                panel.status = Some(format!("{error:#}"));
                return;
            }
        };
        let ticket = panel.begin("Reviewing the packet capture…");
        let scope = panel.capture_scope();
        work(ctx, ticket, move || {
            match target.preview_bound_packet_capture_blocking(options, scope) {
                Ok(plan) => Ok(Some(Outcome::Reviewed(source.pane, Box::new(plan)))),
                Err(error) => error
                    .downcast::<ToolUnavailable>()
                    .map(|help| Some(Outcome::TcpdumpMissing(source, help))),
            }
        });
    }

    fn choose_capture_file(&mut self, choice: FileChoice, ctx: &ComponentContext<Self>) {
        let active = self.profile_connection();
        let panel = &mut self.packet_capture;
        match choice {
            FileChoice::Wireshark | FileChoice::Compare if panel.loaded.is_none() => return,
            FileChoice::Save
                if !panel
                    .review
                    .as_ref()
                    .is_some_and(|review| review.matches(active)) =>
            {
                return;
            }
            _ => (),
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let settings = if matches!(choice, FileChoice::SaveSettings) {
            match panel.inputs.options() {
                Ok(options) => Some(options),
                Err(error) => {
                    panel.status = Some(format!("{error:#}"));
                    return;
                }
            }
        } else {
            None
        };
        let initial = self.store.path();
        let capture = || {
            panel
                .loaded
                .as_ref()
                .map_or_else(|| initial.into(), |capture| capture.path().into())
        };
        let purpose = match choice {
            FileChoice::Wireshark => file_picker::Purpose::WiresharkExecutable(
                panel.wireshark.clone().unwrap_or_else(|| initial.into()),
            ),
            FileChoice::Capture => file_picker::Purpose::OpenPacketCapture(capture()),
            FileChoice::Compare => file_picker::Purpose::ComparePacketCapture(capture()),
            FileChoice::Save => file_picker::Purpose::SavePacketCapture(capture()),
            FileChoice::OpenSettings | FileChoice::SaveSettings => {
                file_picker::Purpose::CaptureSettings {
                    current: initial.into(),
                    kind: file_picker::CaptureFileKind::Packet,
                    save: matches!(choice, FileChoice::SaveSettings),
                }
            }
        };
        let before = if matches!(choice, FileChoice::Compare) {
            panel.loaded.as_ref().map(|capture| match capture {
                LoadedCapture::Local(capture) => Ok(OpenedCapture::with_report(
                    Arc::clone(capture),
                    panel.report.clone(),
                )),
                LoadedCapture::Captured(saved) => Err(SavedCaptureFile::from_capture(
                    &saved.receipt,
                    panel.report.clone(),
                )),
            })
        } else {
            None
        };
        let ticket = panel.begin("Choosing a Windows file…");
        work(ctx, ticket, move || {
            let Some(file) = file_picker::pick(owner, purpose)? else {
                return Ok(None);
            };
            Ok(Some(match choice {
                FileChoice::Capture => Outcome::Loaded(OpenedCapture::open(file.path.into())?),
                FileChoice::Compare => {
                    let before = match before.context("Open a before capture first")? {
                        Ok(before) => before,
                        Err(source) => if source.report.is_some() {
                            source.open_verified()
                        } else {
                            LocalPacketCapture::open(source.path).map(OpenedCapture::plain)
                        }
                        .context("Opening the before capture")?,
                    };
                    compare_captures(before, file.path.into(), ComparisonSource::CurrentBaseline)?
                }
                FileChoice::Save => Outcome::Destination(file.path),
                FileChoice::Wireshark => Outcome::Wireshark(file.path),
                FileChoice::OpenSettings => {
                    let options = PacketCaptureOptions::load_settings(&file.path)?;
                    Outcome::SettingsLoaded(file.path, options)
                }
                FileChoice::SaveSettings => {
                    settings
                        .context("Choose capture settings to save")?
                        .save_settings(&file.path)?;
                    Outcome::SettingsSaved(file.path)
                }
            }))
        });
    }

    fn save_packet_report(&mut self, ctx: &ComponentContext<Self>) {
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let panel = &mut self.packet_capture;
        let Some(LoadedCapture::Captured(capture)) = &panel.loaded else {
            return;
        };
        let capture = capture.receipt.clone();
        let ticket = panel.begin("Choosing a packet capture report file…");
        work(ctx, ticket, move || {
            let purpose = file_picker::Purpose::CaptureReport {
                capture: capture.path.clone(),
                kind: file_picker::CaptureReportKind::Packet,
                save: true,
            };
            let Some(file) = file_picker::pick(owner, purpose)? else {
                return Ok(None);
            };
            capture.save_report(&file.path)?;
            let verification = report::verify_saved(&capture, &file.path);
            Ok(Some(Outcome::ReportSaved(file.path, verification)))
        });
    }

    fn compare_repeated_packet_capture(&mut self, ctx: &ComponentContext<Self>) {
        let panel = &mut self.packet_capture;
        let Some(original) = panel.repeat_original.clone() else {
            return;
        };
        let Some(LoadedCapture::Captured(repeated)) = &panel.loaded else {
            return;
        };
        let repeated = SavedCaptureFile::from_capture(&repeated.receipt, panel.report.clone());
        let ticket = panel.begin("Comparing the original and repeated captures…");
        work(ctx, ticket, move || {
            let before = original
                .open_verified()
                .context("Opening the original capture")?;
            let after = repeated
                .open_verified()
                .context("Opening the repeated capture")?;
            Ok(Some(build_capture_comparison(
                before,
                after,
                ComparisonSource::CurrentBaseline,
            )))
        });
    }

    fn verify_packet_report(&mut self, ctx: &ComponentContext<Self>) {
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let panel = &mut self.packet_capture;
        let Some(capture) = &panel.loaded else { return };
        let saved = match capture {
            LoadedCapture::Captured(saved) => Some(saved.receipt.sha256.clone()),
            LoadedCapture::Local(_) => None,
        };
        let capture = capture.path().to_owned();
        let ticket = panel.begin("Choosing a packet capture report to verify…");
        work(ctx, ticket, move || {
            let purpose = file_picker::Purpose::CaptureReport {
                capture: capture.clone(),
                kind: file_picker::CaptureReportKind::Packet,
                save: false,
            };
            let Some(file) = file_picker::pick(owner, purpose)? else {
                return Ok(None);
            };
            let (verified, reloaded) = if let Some(sha256) = saved {
                let verified = verify_packet_capture_report(&capture, &file.path)?;
                anyhow::ensure!(
                    verified.sha256 == sha256,
                    "The capture file changed after it was saved. Reopen it before verifying its report."
                );
                (verified, None)
            } else {
                let (capture, verified) =
                    LocalPacketCapture::open_with_report(capture, &file.path)?;
                (verified, Some(Arc::new(capture)))
            };
            Ok(Some(Outcome::ReportVerified(file.path, verified, reloaded)))
        });
    }

    fn packet_capture_finished(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Outcome>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        let panel = &mut self.packet_capture;
        if panel
            .pending
            .take_if(|pending| Arc::ptr_eq(pending, &ticket))
            .is_none()
        {
            return;
        }
        panel.status = None;
        panel.stop = None;
        if !matches!(result, Ok(None)) {
            panel.wireshark_missing = matches!(result, Ok(Some(Outcome::WiresharkMissing)));
        }
        self.diagnostic_control.finish(&ticket, &result);
        if let Some(activity) = &mut panel.activity {
            activity.finish(&ticket, &result, |outcome| match outcome {
                Outcome::Saved(capture, report) => Some(format!(
                    "Saved packet capture\n{}{}\n{}",
                    stop_reason(capture.receipt.stop_reason),
                    match report.as_deref() {
                        Some(report::Status::Verified(path, _)) =>
                            format!("\nVerified report · {}", path.display()),
                        Some(report::Status::Unavailable(warning)) => format!("\n{warning}"),
                        None => String::new(),
                    },
                    capture.receipt.path.display(),
                )),
                _ => None,
            });
        }
        match result {
            Ok(Some(Outcome::TcpdumpMissing(source, help))) => panel.missing_tcpdump(source, help),
            Ok(Some(Outcome::Reviewed(pane, plan))) => {
                panel.scroll_revision = panel.scroll_revision.wrapping_add(1);
                panel.review = Some(Review {
                    pane,
                    plan: *plan,
                    ticket,
                    companion: false,
                })
            }
            Ok(Some(Outcome::Destination(path))) if panel.open => {
                self.save_packet_capture(path, ctx)
            }
            Ok(Some(Outcome::Saved(capture, report))) => {
                let path = capture.receipt.path.clone();
                let verified = match report.as_deref() {
                    Some(report::Status::Verified(path, _)) => Some(path.clone()),
                    _ => None,
                };
                panel.repeat_original = panel.repeat_draft.take();
                panel.install_recording(LoadedCapture::Captured(capture), report);
                panel.status = Some(
                    match panel.report.as_deref() {
                        Some(report::Status::Unavailable(_)) => {
                            "Saved packet capture · Check the report warning"
                        }
                        _ => "Saved packet capture",
                    }
                    .into(),
                );
                self.remember_diagnostic_capture(ArtifactKind::PacketCapture, path, verified, ctx);
            }
            Ok(Some(Outcome::ReportSaved(path, verification))) => {
                let saved = format!("Saved packet capture report · {}", path.display());
                match verification {
                    Ok(verified) => {
                        panel.status = Some(saved);
                        if let Some(LoadedCapture::Captured(capture)) = &panel.loaded {
                            let capture = capture.receipt.path.clone();
                            panel.report =
                                Some(Arc::new(report::Status::Verified(path.clone(), verified)));
                            self.remember_diagnostic_file(
                                ArtifactKind::PacketCapture,
                                capture,
                                Some(path),
                                ctx,
                            );
                        }
                    }
                    Err(error) => {
                        panel.status = Some(format!(
                            "{saved} · Could not verify the capture file · {error:#}"
                        ));
                    }
                }
            }
            Ok(Some(Outcome::ReportVerified(path, verified, reloaded))) => {
                let report = Some(Arc::new(report::Status::Verified(path.clone(), verified)));
                if let Some(capture) = reloaded {
                    panel.install_local(OpenedCapture::with_report(capture, report));
                } else {
                    panel.report = report;
                }
                if let Some(capture) = &panel.loaded {
                    let capture = capture.path().to_owned();
                    self.remember_diagnostic_file(
                        ArtifactKind::PacketCapture,
                        capture,
                        Some(path),
                        ctx,
                    );
                }
            }
            Ok(Some(Outcome::SettingsLoaded(path, settings))) => {
                panel.inputs = settings.into();
                panel.bound_source = None;
                panel.review = None;
                panel.repeat_draft = None;
                panel.status = Some(format!(
                    "Loaded packet capture settings · {}",
                    path.display()
                ));
            }
            Ok(Some(Outcome::SettingsSaved(path))) => {
                panel.status = Some(format!(
                    "Saved packet capture settings · {}",
                    path.display()
                ));
            }
            Ok(Some(Outcome::Loaded(mut capture))) => {
                let path = capture.capture.path.clone();
                let report = capture.report_to_remember.take();
                panel.install_local(capture);
                self.remember_diagnostic_file(ArtifactKind::PacketCapture, path, report, ctx);
            }
            Ok(Some(Outcome::ExcerptSaved(excerpt))) => {
                let unit = if excerpt.packets == 1 {
                    "packet"
                } else {
                    "packets"
                };
                panel.status = Some(format!(
                    "Saved capture excerpt · {} {unit} · {}",
                    excerpt.packets,
                    excerpt.path.display()
                ));
                self.remember_diagnostic_capture(
                    ArtifactKind::PacketCapture,
                    excerpt.path,
                    None,
                    ctx,
                );
            }
            Ok(Some(Outcome::Compared {
                comparison,
                captures,
                install_before,
                reports,
                history,
            })) => {
                if install_before {
                    panel.install_local(OpenedCapture::with_report(
                        captures[0].clone(),
                        reports[0].clone(),
                    ));
                }
                let paths = captures.each_ref().map(|capture| capture.path.clone());
                panel.comparison = Some(compare::Comparison::new(comparison, captures, reports));
                match history {
                    ComparisonHistory::Captures(reports) => {
                        for (path, report) in paths.iter().cloned().zip(reports) {
                            self.remember_diagnostic_file(
                                ArtifactKind::PacketCapture,
                                path,
                                report,
                                ctx,
                            );
                        }
                        self.remember_diagnostic_comparison(
                            ArtifactKind::PacketCapture,
                            paths.map(|path| vec![path]),
                            ctx,
                        );
                    }
                    ComparisonHistory::ExcerptPair => {
                        self.remember_diagnostic(ArtifactKind::PacketCapture, paths, ctx);
                    }
                }
            }
            Ok(Some(Outcome::Swapped(revision, swapped))) => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.install_swapped(&revision, swapped);
                }
            }
            Ok(Some(Outcome::Wireshark(path))) => {
                panel.status = Some(format!("Wireshark executable {}", path.display()));
                panel.wireshark = Some(path);
            }
            Ok(Some(Outcome::ComparedElapsed(revision, range, model))) => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.install_elapsed(&revision, range, model);
                }
            }
            Ok(Some(Outcome::Opened)) => panel.status = Some("Opened capture in Wireshark".into()),
            Ok(Some(Outcome::OpenedBoth)) => {
                panel.status = Some("Opened both captures in Wireshark".into());
            }
            Ok(Some(Outcome::ExcerptPairSaved(pair))) => {
                let [before, after] = pair.excerpts;
                panel.status = Some(format!(
                    "Saved paired packet excerpts · Before {} packets · After {} packets · {}",
                    before.packets,
                    after.packets,
                    pair.folder.display(),
                ));
                self.remember_diagnostic(
                    ArtifactKind::PacketCapture,
                    [before.path, after.path],
                    ctx,
                );
            }
            Ok(_) => (),
            Err(error) => panel.status = Some(error),
        }
    }

    fn save_packet_capture(&mut self, path: PathBuf, ctx: &ComponentContext<Self>) {
        let result = (|| -> anyhow::Result<_> {
            let review = self
                .packet_capture
                .review
                .as_ref()
                .filter(|review| review.matches(self.profile_connection()))
                .context("The reviewed SSH connection changed. Review again.")?;
            let target = self
                .triage_session()
                .context("Select the reviewed SSH pane")?
                .triage_target()?;
            Ok((target, review.pane, review.plan.clone(), review.companion))
        })();
        let panel = &mut self.packet_capture;
        let (target, pane, plan, companion) = match result {
            Ok(job) => job,
            Err(error) => {
                panel.status = Some(format!("{error:#}"));
                return;
            }
        };
        let ticket = panel.begin(&format!(
            "Capturing on {} · up to {} s. The file will transfer and verify automatically.",
            plan.options.interface, plan.options.seconds
        ));
        panel.activity = Some(diagnostics::Activity::start(
            &ticket,
            &plan.user,
            &plan.host,
            plan.port,
            Some(plan.options.seconds),
        ));
        let stop = CaptureStop::default();
        panel.stop = Some(stop.clone());
        work(ctx, ticket, move || {
            let capture = target.save_packet_capture_with_stop_blocking(pane, plan, path, stop)?;
            let (recording, report) = report::inspect_recording(capture, companion);
            Ok(Some(Outcome::Saved(recording, report)))
        });
    }
}

fn compare_captures(
    before: OpenedCapture,
    after: CaptureInput,
    source: ComparisonSource,
) -> anyhow::Result<Outcome> {
    let after = OpenedCapture::open(after).context("Opening the after capture")?;
    Ok(build_capture_comparison(before, after, source))
}

fn compare_excerpt_pair(paths: [PathBuf; 2]) -> anyhow::Result<Outcome> {
    Ok(build_excerpt_comparison(PacketCaptureExcerptPair::open(
        paths,
    )?))
}

fn build_excerpt_comparison(captures: [LocalPacketCapture; 2]) -> Outcome {
    let [before, after] = captures.map(OpenedCapture::plain);
    build_capture_comparison(before, after, ComparisonSource::SavedExcerptPair)
}

fn build_capture_comparison(
    before: OpenedCapture,
    after: OpenedCapture,
    source: ComparisonSource,
) -> Outcome {
    Outcome::Compared {
        comparison: Arc::new(PacketCaptureComparison::new(
            &before.capture,
            &after.capture,
        )),
        captures: [before.capture, after.capture],
        install_before: !matches!(source, ComparisonSource::CurrentBaseline),
        reports: [before.report, after.report],
        history: match source {
            ComparisonSource::SavedExcerptPair => ComparisonHistory::ExcerptPair,
            _ => ComparisonHistory::Captures([before.report_to_remember, after.report_to_remember]),
        },
    }
}

fn work(
    ctx: &ComponentContext<TerminalApp>,
    ticket: Arc<()>,
    task: impl FnOnce() -> anyhow::Result<Option<Outcome>> + Send + 'static,
) {
    let rejected = message(Action::Finished(
        ticket.clone(),
        Err("Packet capture worker unavailable".into()),
    ));
    ctx.spawn_background_with_rejection(
        move |scope| {
            let result = if scope.is_cancelled() {
                Ok(None)
            } else {
                task()
            };
            message(Action::Finished(
                ticket,
                result.map_err(|error| format!("{error:#}")),
            ))
        },
        rejected,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_triage_draft_requires_its_exact_device_on_the_original_connection() {
        let connection = flame_graph::Connection {
            pane: 8,
            generation: 1,
        };
        let reconnected = flame_graph::Connection {
            generation: 2,
            ..connection
        };
        let mut panel = Panel {
            open: true,
            bound_source: Some(CaptureSource {
                connection,
                origin: InterfaceOrigin::Triage,
            }),
            inputs: Inputs {
                interface: "eth1".into(),
                ..Inputs::default()
            },
            ..Panel::default()
        };
        let list = |name: &str| PacketCaptureInterfaces {
            interfaces: vec![w11term::ssh::PacketCaptureInterface {
                name: name.into(),
                detail: String::new(),
                recommendation: Some("default route"),
            }],
            truncated: false,
        };
        assert!(!panel.can_review_from(Some(connection)));
        panel.install_interfaces(connection, list("eth10"));
        assert_eq!(panel.inputs.interface, "eth1");
        assert!(!panel.can_review_from(Some(connection)));
        panel.install_interfaces(reconnected, list("eth1"));
        assert!(!panel.can_review_from(Some(connection)));
        assert!(!panel.can_review_from(Some(reconnected)));
        panel.install_interfaces(connection, list("eth1"));
        assert!(panel.can_review_from(Some(connection)));
        assert!(!panel.can_review_from(Some(reconnected)));
        assert!(panel.health_review_source().is_none());
        panel.discovery = Some(Arc::new(()));
        assert!(!panel.can_review_from(Some(connection)));
        panel.set_open(false);
        assert!(panel.discovery.is_none());
    }

    #[test]
    fn a_packet_status_message_keeps_the_route_to_the_source() {
        let connection = flame_graph::Connection {
            pane: 2,
            generation: 3,
        };
        let mut panel = Panel {
            bound_source: Some(CaptureSource {
                connection,
                origin: InterfaceOrigin::Suggested,
            }),
            status: Some("Saved packet capture settings".into()),
            ..Panel::default()
        };
        assert!(panel.source_away_from(None) == Some(connection));
        assert!(panel.source_away_from(Some(connection)).is_none());
        panel.open = true;
        assert!(panel.health_review_source().is_none());
        panel.bound_source.as_mut().unwrap().origin =
            InterfaceOrigin::Health(PacketCaptureScope::Interface(NonZeroU32::new(2).unwrap()));
        panel.begin("Reviewing");
        assert!(panel.source_away_from(None).is_none());
        assert!(panel.health_review_source() == Some(connection));
        panel.open = false;
        assert!(panel.health_review_source().is_none());
    }

    #[test]
    fn wireshark_search_rechecks_standard_locations_after_installation() {
        let dir = tempfile::tempdir().unwrap();
        let roots = [dir.path().join("x86"), dir.path().join("x64")];
        let viewer = roots[1].join("Wireshark").join("Wireshark.exe");
        assert_eq!(resolve_wireshark(None, roots.clone()), None);
        std::fs::create_dir_all(viewer.parent().unwrap()).unwrap();
        std::fs::write(&viewer, []).unwrap();
        assert_eq!(resolve_wireshark(None, roots), Some(viewer));
    }

    #[test]
    fn missing_custom_viewer_never_falls_back_to_another_executable() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let standard = root.join("Wireshark").join("Wireshark.exe");
        std::fs::create_dir_all(standard.parent().unwrap()).unwrap();
        std::fs::write(&standard, []).unwrap();
        let selected = root.join("custom.exe");
        assert_eq!(
            resolve_wireshark(Some(selected.clone()), [root.clone()]),
            None
        );
        std::fs::write(&selected, []).unwrap();
        assert_eq!(
            resolve_wireshark(Some(selected.clone()), [root]),
            Some(selected)
        );
    }
}
