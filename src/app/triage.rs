use super::*;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Weak;
use std::time::Instant;
use w11term::diagnostic_history::Kind as ArtifactKind;
use w11term::ssh::{
    CaptureStop, TriageBatch, TriageBatchComparison, TriagePlan, TriageReport, TriageResource,
    TriageSampleStatus, TriageStreamLimit,
};
pub(super) use w11term::triage_comparison::display_output;
use w11term::triage_comparison::{
    Comparison as TriageComparison, FindingTimeline, Scope, local_sample_output, local_window,
    status_label,
};
use w11term::triage_search::{Location, Stream};

pub(super) const LABEL: &str = "Linux performance triage";
mod batch;
mod batch_budget;
mod compare;
mod find;
pub(super) use find::match_excerpt;
mod findings;
mod journal;
mod pages;
pub(super) use journal::Reading as JournalReading;
mod processes;
pub(super) mod reading;
mod source;
mod trace;
use flame_graph::Connection;
pub(crate) use source::VisibleLines;
pub(super) use source::{Excerpt, Focus, TablePosition};

#[derive(Default)]
pub(super) struct SearchActions {
    pub current: Option<View>,
    pub pins: Option<View>,
}

pub(super) struct SampleActions {
    pub sample: View,
    pub search: SearchActions,
    pub pinned: Option<View>,
    pub ranking: Option<View>,
}

impl Default for SampleActions {
    fn default() -> Self {
        Self {
            sample: View::empty(),
            search: SearchActions::default(),
            pinned: None,
            ranking: None,
        }
    }
}

pub enum Action {
    Open,
    Close,
    Review,
    ReviewRepeat,
    CancelRepeat,
    StreamLimit(Arc<TriagePlan>, TriageStreamLimit),
    Run(Arc<TriagePlan>),
    Progress(Arc<()>, usize, usize),
    Stop(Arc<()>),
    OpenReport(Option<PathBuf>),
    OpenReportAt(PathBuf, Location),
    OpenBatch(PathBuf),
    OpenBatchReport(Arc<batch::BatchView>, usize),
    ToggleHostMetrics(Arc<batch::BatchView>),
    CopyHostMetrics(Arc<batch::BatchView>),
    ReviewHostMetrics(Arc<batch::BatchView>),
    HostMetric(Arc<batch::BatchView>, usize, usize),
    CompareBatch(Arc<TriageBatch>),
    CompareBatchReports(Arc<TriageBatchComparison>, usize),
    CheckBatchBudgets(Arc<TriageBatchComparison>),
    ComparisonBudget(compare::budget::Request),
    BudgetMeasurement(Weak<()>, Result<String, &'static str>),
    SaveBatchVerdict(Arc<TriageBatchComparison>, Arc<batch_budget::Verdict>),
    BackToBatch,
    OpenBundle(PathBuf),
    SaveReport,
    CompareReport,
    SwapComparison(Arc<TriageComparison>),
    BackFromComparison,
    ExportComparison,
    SaveComparisonBundle(Option<Arc<compare::budget::Verdict>>),
    ComparisonChange(Arc<[usize]>, usize),
    InspectComparison(compare::Inspect),
    ComparisonPage(Arc<[usize]>, usize),
    ComparisonFilter(Arc<()>, compare::EditFilter),
    ComparisonIntervalsExpanded(Arc<()>, bool),
    ComparisonColumnsExpanded(Arc<()>, bool),
    CopyComparisonColumns(compare::ColumnTarget),
    ReviewComparisonColumns(compare::ColumnTarget),
    ComparisonIntervalSelected(Arc<[usize]>, usize, Option<usize>),
    ComparisonScope(Arc<TriageComparison>, Scope),
    Sample(usize),
    Find(find::Event),
    OutputPage(pages::Turn),
    StepSource(source::Step),
    ReadingAction(source::ReadingAction),
    OpenJournal(journal::Request),
    BackToSample,
    LocalTimestamps(bool),
    Resource(usize),
    Finding(usize),
    InspectFindingInterval(Weak<FindingTimeline>, usize),
    PeakList(Weak<FindingTimeline>, source::ListAction),
    CaptureInterface(usize, Weak<TriageReport>),
    InspectProcess(NonZeroU32, Weak<TriageReport>),
    Profile(NonZeroU32, Weak<TriageReport>),
    Lookup(NonZeroU32, Weak<TriageReport>, trace::Destination),
    LookupReady(Arc<()>, NonZeroU32, trace::Destination, Result<u64, String>),
    ReturnFromTrace(TabId),
    ReturnToSource(Weak<TriageReport>, u64),
    ReturnToReview(Weak<TriagePlan>, diagnostics::SourceLink),
    OpenRouter,
    OpenRouterComparison,
    ReviewBudget(Arc<compare::budget::Verdict>),
    Finished(Arc<()>, Result<Option<Outcome>, String>),
}

#[derive(Clone, Copy)]
pub struct LiveReport {
    connection: Connection,
    started: Instant,
    transport: u64,
}

impl LiveReport {
    fn matches(self, connection: Connection, transport: u64) -> bool {
        self.connection == connection && self.transport == transport
    }
}

pub enum Outcome {
    Report {
        report: Arc<TriageReport>,
        path: Option<PathBuf>,
        source: Option<LiveReport>,
        initial: Option<(usize, Option<Focus>)>,
    },
    OpenedBatch(Arc<TriageBatch>),
    HostMetrics(Arc<batch::BatchView>),
    OpenedBatchReport {
        batch: Arc<batch::BatchView>,
        report: Arc<TriageReport>,
        path: PathBuf,
    },
    ComparedBatches(Arc<TriageBatchComparison>),
    ComparedBatchReports {
        comparison: Box<compare::Comparison>,
        endpoint: String,
    },
    CheckedBatchBudgets(Arc<batch_budget::Verdict>),
    CheckedBudgets(
        Arc<TriageComparison>,
        Arc<compare::budget::Verdict>,
        Option<PathBuf>,
    ),
    SavedBudgetSettings(Arc<compare::budget::Verdict>, PathBuf),
    SavedBudgetVerdict,
    SavedBatchVerdict,
    Saved(PathBuf),
    Compared {
        comparison: Box<compare::Comparison>,
        install_baseline: bool,
    },
    OpenedBundle {
        comparison: Box<compare::Comparison>,
        path: PathBuf,
    },
}

struct Review {
    connection: Connection,
    // The exact preview owns its callbacks, including when a new review
    // targets the same connection and returns to the same limit.
    plan: Arc<TriagePlan>,
}

impl Review {
    fn new(pane: u64, target: w11term::ssh::TriageTarget) -> Self {
        // Interactive captures feed the analysis preview. Fleet runs and
        // unattended clients retain their smaller budget.
        let plan = Arc::new(
            target
                .with_stream_limit(TriageStreamLimit::Kib256)
                .preview(),
        );
        Self {
            connection: Connection {
                pane,
                generation: plan.connection_generation,
            },
            plan,
        }
    }
}

enum Content {
    Review(Review),
    Batch(Arc<batch::BatchView>),
    BatchComparison {
        model: Arc<TriageBatchComparison>,
        verdict: Option<Arc<batch_budget::Verdict>>,
    },
    Report {
        report: Arc<TriageReport>,
        path: Option<PathBuf>,
    },
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) open: bool,
    // A Health preview is provisional until Run. Preserve even an unsaved
    // report and its selected sample when the user leaves without collecting.
    before_health_review: Option<Box<Panel>>,
    pub(super) activity: Option<diagnostics::Activity>,
    content: Option<Content>,
    batch_return: Option<Arc<batch::BatchView>>,
    repeat: Option<Review>,
    comparison: Option<compare::Comparison>,
    sample: usize,
    output_pages: [pages::Pages; 2],
    search: Option<find::Search>,
    original_timestamps: bool,
    resource: TriageResource,
    source: Option<source::Selection>,
    status: Option<String>,
    pub(super) pending: Option<Arc<()>>,
    stop: Option<CaptureStop>,
    progress_timer: Option<crate::ui_timer::RetryTimer>,
    last_path: Option<PathBuf>,
    profile_source: Option<LiveReport>,
    pub(super) trace: trace::State,
    pub(super) drawer_return: Option<Weak<TriageReport>>,
    busy_processes: Vec<processes::Process>,
}

fn message(action: Action) -> Message {
    Message::Triage(action)
}

fn detail(key: impl Into<String>, text: impl Into<String>) -> KeyedView {
    KeyedView::new(
        key.into(),
        TextBlock::new()
            .text(text.into())
            .text_wrapping(TextWrapping::Wrap),
    )
}

fn local_time_toggle(local_timestamps: bool, ctx: &ViewContext<TerminalApp>) -> View {
    CheckBox::new()
        .min_width(0.0)
        .automation_name("Windows local timestamps")
        .is_checked(local_timestamps)
        .on_is_checked_changed(ctx.callback(|local| message(Action::LocalTimestamps(local))))
        .content(
            TextBlock::new()
                .text("Local time")
                .text_wrapping(TextWrapping::Wrap),
        )
        .tooltip_with(title_tools::below(
            "Show sample times in the Windows time zone. Clear to see the original clocks.",
        ))
}

pub(super) fn fallback_label(source: &str) -> String {
    if source == "/proc/meminfo" {
        return "Snapshot from /proc/meminfo · free unavailable".into();
    }
    if source == "/proc/loadavg" {
        return "Snapshot from /proc/loadavg · uptime unavailable".into();
    }
    if source == "/proc/PID/stat" {
        return "Fallback stdout · /proc/PID/stat · Interval CPU usage. 100% means one logical CPU.".into();
    }
    format!("Fallback stdout · Two {source} snapshots about 2 seconds apart")
}

// Keep the citation parser's exact stream heading and original line numbers.
// Only stdout comes from /proc. Stderr belongs to the failed tool check.
pub(super) fn excerpt_heading(id: &str, stream: &str, source: Option<&str>) -> String {
    let mut heading = format!("\n{id} {stream} excerpt\n");
    if stream == "stdout"
        && let Some(source) = source
    {
        heading.push_str(&format!("[{}]\n", fallback_label(source)));
        if source == "/proc/PID/stat" {
            heading.push_str(
                "[proc-cpu-v1 · ticks/s · start uptime (s) · end uptime (s) · matched process count]\n\
                 [Active rows give PID, start ticks, user and system ticks before, user and system ticks after, then name.]\n",
            );
        }
    }
    heading
}

fn endpoint(plan: &TriagePlan) -> String {
    format!(
        "{}@{}:{}\nHost key {}",
        plan.user, plan.host, plan.port, plan.host_key_fingerprint
    )
}

impl Panel {
    pub(super) fn can_review_from_health(&self) -> bool {
        !self.open
            && self.before_health_review.is_none()
            && self.pending.is_none()
            && self.trace.pending.is_none()
            && self.trace.draft.is_none()
            && self.repeat.is_none()
            && self.comparison.is_none()
    }

    pub(super) fn preview_from_health(&mut self, pane: u64, target: w11term::ssh::TriageTarget) {
        debug_assert!(self.can_review_from_health());
        self.begin_health_review(Review::new(pane, target));
    }

    pub(super) fn health_return_source(&self) -> Option<Connection> {
        if !self.open || self.comparison.is_some() {
            return None;
        }
        // Only the Health panel decides whether it owns this session. Starting
        // collection drops the previous visit but keeps the running plan.
        match self.content.as_ref()? {
            Content::Review(review) => Some(review.connection),
            Content::Report { .. } => self.profile_source.map(|source| source.connection),
            _ => None,
        }
    }

    fn begin_health_review(&mut self, review: Review) {
        let previous = std::mem::take(self);
        self.original_timestamps = previous.original_timestamps;
        self.last_path = previous.last_path.clone();
        self.before_health_review = Some(Box::new(previous));
        self.content = Some(Content::Review(review));
    }

    pub(super) fn set_open(&mut self, open: bool) {
        if !open && let Some(previous) = self.before_health_review.take() {
            *self = *previous;
        }
        self.open = open;
        if !open {
            self.search = None;
            if let Some(view) = &mut self.comparison {
                view.inspection = None;
                view.cancel_limit();
            }
            if let Some(source) = &mut self.source {
                source.search = None;
            }
        }
    }

    pub(super) fn saved_open_blocker(&self, kind: ArtifactKind) -> Option<&'static str> {
        (matches!(kind, ArtifactKind::TriageReport | ArtifactKind::TriageBatch | ArtifactKind::TriageComparisonBundle)
            && self.trace.draft.as_ref().is_some_and(|draft| !draft.is_pristine()))
            .then_some("Finish or dismiss the syscall trace draft in Linux performance triage before opening a saved report.")
    }

    pub(super) fn back_message(&self, parent: Option<Message>) -> Message {
        if self.pending.is_none() {
            if self.inspecting_comparison() {
                return message(Action::BackToSample);
            }
            if let Some(search) = &self.search
                && self.report_selection().is_some()
            {
                return search.close();
            }
            if self.report_selection().is_some_and(
                |(_, _, focus)| matches!(focus, Some(f) if !matches!(f, Focus::Finding { .. })),
            ) {
                return message(Action::BackToSample);
            }
            if self.comparison.is_some() {
                return message(Action::BackFromComparison);
            }
            if self.repeat.is_some() {
                return message(Action::CancelRepeat);
            }
            if self.batch_return.is_some()
                || matches!(self.content, Some(Content::BatchComparison { .. }))
            {
                return message(Action::BackToBatch);
            }
        }
        parent.unwrap_or(Message::Diagnostics(diagnostics::Action::Open))
    }

    pub(super) fn report_selection(&self) -> Option<(&Arc<TriageReport>, usize, Option<Focus>)> {
        if !self.open || self.trace.draft.is_some() {
            return None;
        }
        Some((self.report_source()?, self.sample, self.evidence_line()))
    }

    fn evidence_line(&self) -> Option<Focus> {
        self.source.as_ref().map(|source| source.focus)
    }

    pub(super) fn scratchpad_source(&self, report: &Arc<TriageReport>) -> Option<(u64, u64)> {
        let source = self.profile_source?.connection;
        Arc::ptr_eq(report, self.report_source()?).then_some((source.pane, source.generation))
    }

    // Only read-only tool discovery can cross shells. Process actions and
    // scratchpad commands still require the original pane and generation.
    pub(super) fn tool_transport(&self, report: &Arc<TriageReport>) -> Option<u64> {
        Arc::ptr_eq(report, self.report_source()?).then_some(self.profile_source?.transport)
    }

    pub(super) fn report_source(&self) -> Option<&Arc<TriageReport>> {
        let Content::Report { report, .. } = self.content.as_ref()? else {
            return None;
        };
        (self.pending.is_none() && self.repeat.is_none() && self.comparison.is_none())
            .then_some(report)
    }

    fn inspecting_comparison(&self) -> bool {
        self.comparison
            .as_ref()
            .is_some_and(|c| c.inspection.is_some())
    }

    pub(super) fn keyboard_search(&self) -> Option<SearchField> {
        if self.inspecting_comparison()
            || self
                .comparison
                .as_ref()
                .is_some_and(compare::Comparison::editing_budget)
        {
            return None;
        }
        if self.open && self.comparison.is_some() {
            Some(SearchField::TriageComparison)
        } else if let Some(search) = &self.search
            && self.report_selection().is_some()
        {
            Some(SearchField::TriageSearch(search.id))
        } else {
            None
        }
    }

    fn select_sample(&mut self, index: usize, focus: Option<Focus>) {
        let Some(Content::Report { report, .. }) = &self.content else {
            return;
        };
        let Some(sample) = report.collection.samples.get(index) else {
            return;
        };
        self.sample = index;
        self.search = None;
        self.output_pages =
            [&sample.stdout, &sample.stderr].map(|stream| pages::Pages::new(&stream.text));
        self.focus_line(focus);
    }

    fn select_finding(&mut self, index: usize) {
        if let Some(Content::Report { report, .. }) = &self.content
            && let Some(finding) = report.findings.get(index)
            && let Some(sample) = report
                .collection
                .samples
                .iter()
                .position(|sample| sample.id == finding.sample_id)
        {
            self.select_sample(
                sample,
                finding
                    .evidence_anchor()
                    .map(|line| Focus::Finding { index, line }),
            );
        }
    }

    fn load_report(
        &mut self,
        report: Arc<TriageReport>,
        path: Option<PathBuf>,
        source: Option<LiveReport>,
    ) {
        if let Some(path) = &path {
            self.activity = None;
            self.last_path = Some(path.clone());
        }
        self.busy_processes = processes::busy_processes(&report);
        self.profile_source = source;
        self.trace = trace::State::default();
        self.content = Some(Content::Report { report, path });
        self.batch_return = None;
        self.repeat = None;
        self.comparison = None;
        self.select_sample(0, None);
        self.resource = TriageResource::default();
    }

    fn begin(&mut self, status: &str) -> Arc<()> {
        // Once work starts, this panel owns its completion ticket even if
        // the drawer closes before the result arrives.
        self.before_health_review = None;
        self.search = None;
        let ticket = Arc::new(());
        self.pending = Some(ticket.clone());
        self.status = Some(status.into());
        ticket
    }

    fn current_review(
        &mut self,
        source: Connection,
        plan: &Arc<TriagePlan>,
    ) -> Option<&mut Review> {
        self.review_owner(plan)
            .filter(|review| source == review.connection)
    }

    fn review_owner(&mut self, plan: &Arc<TriagePlan>) -> Option<&mut Review> {
        if !self.open || self.pending.is_some() || self.comparison.is_some() {
            return None;
        }
        let review = match (&mut self.repeat, &mut self.content) {
            (Some(review), Some(Content::Report { .. }))
            | (None, Some(Content::Review(review))) => review,
            _ => return None,
        };
        Arc::ptr_eq(&review.plan, plan).then_some(review)
    }

    fn view(
        &self,
        app: &TerminalApp,
        panel_width: f64,
        export_idle: bool,
        attachments: SampleActions,
        tool_help: Option<KeyedView>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let active = app.profile_connection();
        let idle = self.pending.is_none();
        if let Some(view) = &self.comparison
            && let Some(inspection) = &view.inspection
        {
            return source::view(
                &view.model.reports()[inspection.side],
                inspection.probe,
                &inspection.selection,
                SampleActions::default(),
                source::Presentation {
                    app,
                    comparison_side: Some(&inspection.context()),
                    panel_width,
                    local_timestamps: !self.original_timestamps,
                },
                ctx,
            );
        }
        if let Some((report, index, _)) = self.report_selection()
            && let Some(source) = &self.source
            && !matches!(source.focus, Focus::Finding { .. })
        {
            return source::view(
                report,
                index,
                source,
                attachments,
                source::Presentation {
                    app,
                    comparison_side: None,
                    panel_width,
                    local_timestamps: !self.original_timestamps,
                },
                ctx,
            );
        }
        let send = |action: fn() -> Action| ctx.callback(move |_| message(action()));
        let button = |label: &str, enabled, action: fn() -> Action| {
            Button::new()
                .is_enabled(enabled)
                .on_click(send(action))
                .content(label)
        };
        let mut fields = Vec::new();
        if self.before_health_review.is_none()
            && self.comparison.is_none()
            && self.repeat.is_none()
            && !matches!(
                self.content,
                Some(Content::Batch(_) | Content::BatchComparison { .. })
            )
        {
            fields.extend([
                KeyedView::new(
                    "files",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            button("Open report", idle, || Action::OpenReport(None)),
                            button(
                                "Save report",
                                idle && matches!(self.content, Some(Content::Report { .. })),
                                || Action::SaveReport,
                            ),
                        )),
                ),
                KeyedView::new(
                    "review",
                    button("Review selected SSH pane", idle && active.is_some(), || {
                        Action::Review
                    }),
                ),
            ]);
        }
        if let Some(status) = &self.status {
            fields.push(detail("status", display_output(status)));
        }
        if let Some(progress) = self
            .activity
            .as_ref()
            .and_then(diagnostics::Activity::running_progress)
        {
            fields.push(detail("progress", progress));
        }
        if let Some((stop, ticket)) = self.stop.as_ref().zip(self.pending.as_ref()) {
            let ticket = ticket.clone();
            fields.push(KeyedView::new(
                "stop",
                Button::new()
                    .is_enabled(!stop.is_requested())
                    .on_click(ctx.callback(move |_| message(Action::Stop(ticket.clone()))))
                    .content("Stop and keep report"),
            ));
        }
        if self.comparison.is_none()
            && self.repeat.is_none()
            && matches!(self.content, Some(Content::Report { .. }))
        {
            fields.push(KeyedView::new(
                "local-timestamps",
                CheckBox::new()
                    .automation_name("Windows local timestamps")
                    .is_checked(!self.original_timestamps)
                    .on_is_checked_changed(
                        ctx.callback(|local| message(Action::LocalTimestamps(local))),
                    )
                    .content("Windows local timestamps"),
            ));
        }
        match (&self.comparison, &self.content, &self.repeat) {
            (Some(comparison), _, _) => {
                fields.extend(comparison.fields(
                    app,
                    idle,
                    !self.original_timestamps,
                    panel_width,
                    ctx,
                ));
            }
            (None, Some(Content::Review(review)), None) | (None, _, Some(review)) => {
                let ready = active == Some(review.connection);
                let plan = &review.plan;
                let repeating = self.repeat.is_some();
                if idle && !ready {
                    let owner = Arc::downgrade(plan);
                    if let Some(link) = diagnostics::SourceLink::view(
                        app,
                        review.connection,
                        "triage review",
                        ctx,
                        move |link| message(Action::ReturnToReview(owner.clone(), link)),
                    ) {
                        fields.push(link);
                    } else {
                        fields.push(detail("source-ended", if repeating {
                            "The reviewed SSH session ended. Cancel the repeat and review a connected pane."
                        } else if self.before_health_review.is_some() {
                            "The reviewed SSH session ended. Go back and open a new review from SSH Health."
                        } else {
                            "The reviewed SSH session ended. Review a connected SSH pane."
                        }));
                    }
                }
                if repeating && let Some(Content::Report { report, path }) = &self.content {
                    let name = path.as_ref().and_then(|path| path.file_name()).map_or_else(
                        || "Current collection".into(),
                        |name| name.to_string_lossy(),
                    );
                    fields.push(detail(
                        "repeat-baseline",
                        display_output(&format!("Before · {name}")),
                    ));
                    if let Some(time) = local_window(
                        Some(report.collection.started_unix_ms),
                        Some(report.collection.finished_unix_ms),
                    ) {
                        fields.push(detail("repeat-baseline-window", time));
                    }
                    if report.target.probes != plan.probes {
                        fields.push(detail(
                            "repeat-recipe",
                            "The new run uses the current sampling recipe. Changed checks are marked in the comparison.",
                        ));
                    }
                    fields.push(KeyedView::new(
                        "cancel-repeat",
                        button("Cancel repeat", idle, || Action::CancelRepeat),
                    ));
                }
                let choices = TriageStreamLimit::ALL;
                let selected = choices
                    .iter()
                    .position(|limit| limit.bytes() == plan.max_bytes_per_stream);
                let picker = plan.clone();
                let run = plan.clone();
                fields.extend([
                    detail("endpoint", endpoint(plan)),
                    detail(
                        "bounds",
                        format!(
                            "{}-second deadline · up to {} KiB across {} checks",
                            plan.deadline_seconds,
                            plan.max_bytes_per_stream / 1024 * 2 * plan.probes.len(),
                            plan.probes.len(),
                        ),
                    ),
                    KeyedView::new(
                        "stream-limit",
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(8.0)
                            .children((
                                TextBlock::new()
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .text_wrapping(TextWrapping::Wrap)
                                    .text("Per check, separately for stdout and stderr"),
                                ComboBox::new()
                                    .grid_column(1)
                                    .automation_name("Triage limit per stream")
                                    .is_enabled(idle && ready)
                                    .items_source(choices.map(|limit| limit.label()))
                                    .selected_index(selected)
                                    .on_selection_changed(ctx.callback(
                                        move |index: Option<usize>| {
                                            index
                                                .filter(|i| Some(*i) != selected)
                                                .and_then(|i| choices.get(i))
                                                .map_or(Message::ControlIdle, |&limit| {
                                                    message(Action::StreamLimit(
                                                        picker.clone(),
                                                        limit,
                                                    ))
                                                })
                                        },
                                    )),
                            )),
                    ),
                ]);
                if plan
                    .probes
                    .iter()
                    .any(|probe| probe.fallback_source().is_some())
                {
                    fields.push(detail(
                        "fallback-preview",
                        "If free or uptime is missing, triage reads /proc/meminfo or /proc/loadavg once. For missing vmstat, mpstat, pidstat, iostat or sar, it reads counters twice, about 2 seconds apart. Process readings include PIDs and names.",
                    ));
                }
                fields.extend([
                    KeyedView::new(
                        "run",
                        Button::new()
                            .is_enabled(idle && ready && selected.is_some())
                            .on_click(ctx.callback(move |_| message(Action::Run(run.clone()))))
                            .content(if repeating {
                                "Run and compare"
                            } else {
                                "Run triage"
                            }),
                    ),
                    detail(
                        "commands",
                        plan.probes
                            .iter()
                            .map(|probe| probe.command.as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                ]);
            }
            (None, Some(Content::Report { report, .. }), None) => {
                fields.extend(app.triage_source_link(ctx));
                fields.push(KeyedView::new(
                    "compare-report",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            button("Compare reports", idle, || Action::CompareReport),
                            button("Repeat and compare", idle && active.is_some(), || {
                                Action::ReviewRepeat
                            }),
                        )),
                ));
                self.report_view(report, app, attachments, tool_help, &mut fields, ctx);
            }
            (None, Some(Content::Batch(batch)), None) => {
                fields.extend(batch::fields(
                    batch,
                    idle,
                    export_idle && app.can_start_analysis(),
                    panel_width,
                    ctx,
                ));
            }
            (None, Some(Content::BatchComparison { model, verdict }), None) => {
                fields.extend(batch::comparison_fields(model, verdict.as_ref(), idle, ctx));
            }
            (None, None, None) if self.status.is_none() => {
                fields.push(detail(
                    "empty",
                    "Select a connected Linux SSH pane or open a saved report.",
                ));
            }
            (None, None, None) => (),
        }
        let close = send(|| Action::Close);
        let heading = if let Some(comparison) = &self.comparison {
            let back = if comparison.editing_budget() {
                "Cancel limit"
            } else if comparison.inspecting_budget() {
                "Back to budget results"
            } else if matches!(self.content, Some(Content::BatchComparison { .. })) {
                "Back to batch comparison"
            } else {
                "Back to report"
            };
            StackPanel::new().spacing(4.0).children((
                diagnostics::capture_header(
                    LABEL,
                    "Close performance triage",
                    close,
                    idle.then(|| (back, send(|| Action::BackFromComparison))),
                    ctx,
                ),
                comparison.toolbar(idle, export_idle, !self.original_timestamps, ctx),
            ))
        } else {
            let back_to_batch = self.repeat.is_none()
                && (self.batch_return.is_some()
                    || matches!(self.content, Some(Content::BatchComparison { .. })));
            diagnostics::header_with_action(
                LABEL,
                "Close performance triage",
                close,
                None,
                back_to_batch.then(|| ("Back to batch", send(|| Action::BackToBatch))),
                ctx,
            )
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .keyed_children([
                KeyedView::new("heading", Border::new().margin(12.0).content(heading)),
                KeyedView::new(
                    "body",
                    Border::new().grid_row(1).padding(12.0).content(
                        ScrollViewer::new()
                            .content(StackPanel::new().spacing(8.0).keyed_children(fields)),
                    ),
                ),
            ])
    }

    fn report_view(
        &self,
        report: &TriageReport,
        app: &TerminalApp,
        attachments: SampleActions,
        tool_help: Option<KeyedView>,
        fields: &mut Vec<KeyedView>,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let collection = &report.collection;
        let ok = collection
            .samples
            .iter()
            .filter(|sample| {
                sample.status == TriageSampleStatus::Ok
                    && !sample.stdout.at_byte_limit
                    && !sample.stderr.at_byte_limit
            })
            .count();
        fields.extend([
            detail("report-endpoint", display_output(&endpoint(&report.target))),
            detail(
                "report-summary",
                format!("{ok} of {} checks complete", collection.samples.len()),
            ),
        ]);
        let fallbacks = collection
            .samples
            .iter()
            .filter(|sample| sample.fallback_source().is_some())
            .count();
        if fallbacks > 0 {
            fields.push(detail(
                "fallback-count",
                format!("/proc fallbacks · {fallbacks}"),
            ));
        }
        if let Some(time) = local_window(
            Some(collection.started_unix_ms),
            Some(collection.finished_unix_ms),
        ) {
            fields.push(detail("report-time", time));
        }
        if collection.stopped_by_user {
            fields.push(detail("stop-reason", "Stopped by request"));
        }
        if let Some(elapsed) = collection
            .finished_unix_ms
            .checked_sub(collection.started_unix_ms)
        {
            fields.push(detail(
                "elapsed",
                format!("Collected in {:.1} seconds", elapsed as f64 / 1000.0),
            ));
        }
        self.findings_view(report, app, fields, ctx);
        if let Some(sample) = collection.samples.get(self.sample)
            && let Some(Focus::Finding { index, line }) = self.evidence_line()
            && let Some(finding) = report.findings.get(index)
            && finding.sample_id == sample.id
            && finding.evidence_anchor() == Some(line)
        {
            if self.search.is_none()
                && let Some(source) = &self.source
            {
                source.finding_views(&sample.id, ctx, attachments.ranking, fields);
            }
            let pairs = finding.evidence_pairs();
            if !pairs.is_empty() {
                fields.push(app.evidence_heading(
                    "evidence-line".into(),
                    format!("Evidence · {}", sample.id),
                    None,
                    ctx,
                ));
            }
            let mut row = |n: usize, label: String| {
                if let Some(text) = sample.stdout.text.lines().nth(n.saturating_sub(1)) {
                    let heading = format!("evidence-label-{n}");
                    fields.push(if pairs.is_empty() {
                        app.evidence_heading(heading, label, Some(text), ctx)
                    } else {
                        detail(heading, label)
                    });
                    let key = format!("evidence-{n}");
                    fields.push(
                        reading::view(
                            &key,
                            report,
                            self.sample,
                            n,
                            (!self.original_timestamps).then_some(text),
                            finding.metric(),
                            app.triage_view_width(),
                        )
                        .unwrap_or_else(|| {
                            KeyedView::new(
                                key,
                                TextBlock::new()
                                    .text(self.sample_stdout(
                                        report,
                                        &log_text::preview(text.trim().into(), None),
                                    ))
                                    .text_wrapping(TextWrapping::Wrap)
                                    .is_text_selection_enabled(true),
                            )
                        }),
                    );
                }
            };
            if pairs.is_empty() {
                row(line, format!("Evidence · {} output line {line}", sample.id));
            } else {
                for &[before, after] in pairs {
                    row(before, format!("Before · Line {before}"));
                    row(after, format!("After · Line {after}"));
                }
            }
        }
        self.profile_table(
            app.profile_connection(),
            app.triage_view_width(),
            fields,
            ctx,
        );
        fields.push(KeyedView::new(
            "openrouter",
            Button::new()
                .is_enabled(self.pending.is_none())
                .on_click(ctx.callback(|_| message(Action::OpenRouter)))
                .content("Review report with OpenRouter…"),
        ));
        fields.push(KeyedView::new(
            "samples",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    ComboBox::new()
                        .automation_name("Triage samples")
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .items_source(collection.samples.iter().map(|sample| {
                            let mut label =
                                format!("{} · {}", sample.id, status_label(sample.status));
                            if let Some(source) = sample.fallback_source() {
                                label.push_str(&format!(" · {source}"));
                            }
                            label
                        }))
                        .selected_index(self.sample)
                        .on_selection_changed(ctx.callback(|index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                message(Action::Sample(index))
                            })
                        })),
                    attachments.sample,
                    StackPanel::new().grid_column(2).children((
                        match (self.search.is_none(), self.report_source()) {
                            (true, Some(owner)) => find::button(Arc::downgrade(owner), ctx),
                            _ => View::empty(),
                        },
                    )),
                )),
        ));
        if let Some(search) = &self.search {
            search.fields(report, attachments.search, fields, ctx);
        }
        let Some((probe, sample)) = report
            .target
            .probes
            .get(self.sample)
            .zip(collection.samples.get(self.sample))
        else {
            return;
        };
        fields.push(detail("command", display_output(&probe.command)));
        fields.push(detail(
            "sampling",
            sample
                .fallback_source()
                .map_or_else(|| display_output(&probe.sampling), fallback_label),
        ));
        if let Some(time) = local_window(sample.started_unix_ms, sample.finished_unix_ms) {
            fields.push(detail("sample-time", time));
        }
        fields.push(detail(
            "sample-status",
            sample.exit_status.map_or_else(
                || status_label(sample.status).into(),
                |exit| format!("{} · Exit {exit}", status_label(sample.status)),
            ),
        ));
        fields.extend(tool_help);
        for ((key, label, output), pages) in [
            ("stdout", "Output", &sample.stdout),
            ("stderr", "Standard error", &sample.stderr),
        ]
        .into_iter()
        .zip(&self.output_pages)
        {
            if !output.text.is_empty() {
                fields.push(detail(
                    format!("{key}-label"),
                    if output.at_byte_limit {
                        format!("{label} · Byte limit reached")
                    } else {
                        label.into()
                    },
                ));
                fields.extend(pages.controls(key, self.pending.is_none(), ctx));
                fields.push(KeyedView::new(
                    key,
                    TextBlock::new()
                        .text(pages.render(&output.text, |part| {
                            if key == "stdout" {
                                self.sample_stdout(report, part)
                            } else {
                                display_output(part)
                            }
                        }))
                        .text_wrapping(TextWrapping::Wrap)
                        .is_text_selection_enabled(true),
                ));
            }
        }
    }

    fn sample_stdout(&self, report: &TriageReport, text: &str) -> String {
        if self.original_timestamps {
            display_output(text)
        } else {
            display_output(&local_sample_output(report, self.sample, text))
        }
    }

    fn profile_table(
        &self,
        active: Option<Connection>,
        panel_width: f64,
        fields: &mut Vec<KeyedView>,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let (Some(first), Some(report)) = (self.busy_processes.first(), self.report_source())
        else {
            return;
        };
        if self.resource != TriageResource::Cpu {
            return;
        }
        let ready =
            active.is_some() && active == self.profile_source.map(|source| source.connection);
        let saved = self.profile_source.is_none();
        fields.push(detail("busy-processes", "Busy processes during triage"));
        fields.push(detail(
            "profile-hint",
            if saved {
                "Select a process to inspect its CPU reading in the saved report."
            } else if ready {
                self.trace.notice.as_deref().unwrap_or(
                    "Select a row to profile CPU. Use the icons for recorded readings, SSH Health or syscall tracing.",
                )
            } else {
                "Recorded readings are available. Return to the original shell for live process actions."
            },
        ));
        fields.push(KeyedView::new(
            "busy-columns",
            trace::row(
                health::ranking_row("PID", "Name", first.column(), true),
                View::empty(),
                saved,
                panel_width,
            ),
        ));
        for process in &self.busy_processes {
            let pid = process.pid;
            let owner = Arc::downgrade(report);
            let label = display_output(&format!(
                "{} · PID {pid} · {}",
                process.command,
                process.cpu_label()
            ));
            let row = health::ranking_row(
                &pid.to_string(),
                &display_output(&process.command),
                &process.value(),
                false,
            );
            let (content, action) = if saved {
                (
                    health::process_button(
                        row,
                        format!("Inspect {label}"),
                        true,
                        ctx.callback(move |_| message(Action::InspectProcess(pid, owner.clone()))),
                    ),
                    View::empty(),
                )
            } else {
                let tool = |label: String, glyph: &'static str, destination| {
                    let owner = owner.clone();
                    title_tools::button(&label)
                        .width(32.0)
                        .is_enabled(ready && self.trace.pending.is_none())
                        .on_click(ctx.callback(move |_| {
                            message(Action::Lookup(pid, owner.clone(), destination))
                        }))
                        .content(FontIcon::new().glyph(glyph))
                        .tooltip_with(title_tools::below(label))
                };
                let inspect_label = format!("Show recorded CPU for PID {pid}");
                let recorded = owner.clone();
                let tools = StackPanel::new()
                    .grid_column(1)
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        title_tools::button(&inspect_label)
                            .width(32.0)
                            .is_enabled(self.trace.pending.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::InspectProcess(pid, recorded.clone()))
                            }))
                            .content(FontIcon::new().glyph("\u{e9d2}"))
                            .tooltip_with(title_tools::below(inspect_label)),
                        tool(
                            format!("Inspect PID {pid} in SSH Health"),
                            "\u{e946}",
                            trace::Destination::Health,
                        ),
                        tool(
                            format!("Trace syscalls for PID {pid}"),
                            "\u{e9d9}",
                            trace::Destination::Trace,
                        ),
                    ));
                (
                    health::process_button(
                        row,
                        format!("Profile {label}"),
                        ready,
                        ctx.callback(move |_| message(Action::Profile(pid, owner.clone()))),
                    ),
                    tools,
                )
            };
            fields.push(KeyedView::new(
                format!("profile-pid-{pid}"),
                trace::row(content, action, saved, panel_width),
            ));
        }
    }

    fn capture_interface(finding: &w11term::ssh::TriageFinding) -> Option<&str> {
        finding
            .peak_traffic_interface()
            .filter(|name| w11term::control::PacketCaptureOptions::supports_named_interface(name))
    }

    fn findings_view(
        &self,
        report: &TriageReport,
        app: &TerminalApp,
        fields: &mut Vec<KeyedView>,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let selected = TriageResource::ALL
            .iter()
            .position(|resource| *resource == self.resource);
        fields.push(detail("findings-label", "Findings by resource"));
        fields.push(KeyedView::new(
            "findings-resources",
            ComboBox::new()
                .automation_name("Triage resources")
                .items_source(TriageResource::ALL.map(|resource| resource.label()))
                .selected_index(selected)
                .on_selection_changed(ctx.callback(|index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(Action::Resource(index))
                    })
                })),
        ));
        let findings = report
            .findings
            .iter()
            .enumerate()
            .filter(|(_, finding)| finding.resource == self.resource);
        fields.push(findings::table(findings.clone(), self.evidence_line(), ctx));
        for (index, finding) in findings {
            if let Some(origin) = self.profile_source
                && let Some(report) = self.report_source()
                && let Some(name) = Self::capture_interface(finding)
            {
                let owner = Arc::downgrade(report);
                let label = format!("Review packet capture on {name}");
                fields.push(KeyedView::new(
                    format!("capture-interface-{index}"),
                    Button::new()
                        .automation_name(&label)
                        .is_enabled(app.can_prepare_triage_capture(origin))
                        .on_click(ctx.callback(move |_| {
                            message(Action::CaptureInterface(index, owner.clone()))
                        }))
                        .content(label),
                ));
            }
        }
    }
}

impl TerminalApp {
    pub(super) fn compare_saved_triage_reports(
        &mut self,
        before: PathBuf,
        after: PathBuf,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.triage.pending.is_some() {
            return false;
        }
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
        let ticket = self.triage.begin("Comparing saved Linux triage reports…");
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Triage comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let baseline = TriageReport::load(&before)
                        .with_context(|| format!("Opening before report {}", before.display()))?;
                    let candidate = TriageReport::load(&after)
                        .with_context(|| format!("Opening after report {}", after.display()))?;
                    Ok(Some(Outcome::Compared {
                        comparison: Box::new(compare::Comparison::new(
                            [Arc::new(baseline), Arc::new(candidate)],
                            [Some(before), Some(after)],
                        )),
                        install_baseline: true,
                    }))
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
        true
    }

    pub(super) fn triage_session(&self) -> Option<&Session> {
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        Some(&live.session)
    }

    fn triage_origin_tab(&self, origin: LiveReport) -> Option<TabId> {
        let tab = self.tab_for_pane(origin.connection.pane)?;
        let Page::Terminal(live) = &self.tabs.get(tab)?.page else {
            return None;
        };
        let connection = Connection {
            pane: live.session.pane_id,
            generation: live.session.health_connection_generation()?,
        };
        let link = live.session.ssh_connection_at(connection.generation)?;
        origin
            .matches(connection, link.transport_id())
            .then_some(tab)
    }

    fn triage_source_link(&self, ctx: &ViewContext<Self>) -> Option<KeyedView> {
        let (report, _, _) = self.triage.report_selection()?;
        let origin = self.triage.profile_source?;
        let Some(tab) = self.triage_origin_tab(origin) else {
            return Some(detail(
                "source-pane",
                "The shell that collected this report is no longer connected.",
            ));
        };
        if self.tabs.active_id() == Some(tab) {
            return None;
        }
        let pane = origin.connection.pane;
        let epoch = self.selection_epoch;
        let report = Arc::downgrade(report);
        Some(KeyedView::new(
            "source-pane",
            HyperlinkButton::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name(format!("Return to triage source pane {pane}"))
                .on_click(
                    ctx.callback(move |_| message(Action::ReturnToSource(report.clone(), epoch))),
                )
                .content(format!("Return to source pane {pane}")),
        ))
    }

    fn triage_panel_width(&self) -> f64 {
        if self.triage.comparison.is_some()
            || matches!(&self.triage.content, Some(Content::Batch(page)) if page.expanded())
        {
            (self.workspace_width() * 0.67).clamp(265.0, 1000.0)
        } else {
            (self.workspace_width() * 0.4).clamp(265.0, 520.0)
        }
    }

    /// A diagnostics window without tabs gives the panel all of its space.
    fn triage_view_width(&self) -> f64 {
        if self.diagnostics_window_is_empty() {
            self.workspace_width()
        } else {
            self.triage_panel_width()
        }
    }

    pub(super) fn with_triage(&self, content: View, ctx: &ViewContext<Self>) -> View {
        let panel = if let Some(draft) = &self.triage.trace.draft {
            draft.view(self, ctx)
        } else {
            self.triage.view(
                self,
                self.triage_view_width(),
                self.export.pending.is_none(),
                self.triage_sample_actions(ctx),
                self.triage_tool_help(ctx),
                ctx,
            )
        };
        self.diagnostics_layout(content, "triage", panel, self.triage_panel_width())
    }

    fn can_prepare_triage_capture(&self, origin: LiveReport) -> bool {
        self.packet_capture.pending.is_none()
            && self.profile_connection() == Some(origin.connection)
            && self
                .triage_origin_tab(origin)
                .is_some_and(|tab| self.tabs.active_id() == Some(tab))
    }

    pub(super) fn triage_drawer_return(&self) -> Option<Connection> {
        let report = self.triage.drawer_return.as_ref()?.upgrade()?;
        let origin = self.triage.profile_source?;
        if !Arc::ptr_eq(&report, self.triage.report_source()?) {
            return None;
        }
        // Keep the route off-pane only for a draft bound to the original shell.
        let draft = if self.flame_graph.open {
            self.flame_graph.triage_review_source()
        } else if self.packet_capture.open {
            self.packet_capture.triage_review_source()
        } else {
            return None;
        };
        let tab = self.triage_origin_tab(origin)?;
        (self.tabs.active_id() == Some(tab) || draft == Some(origin.connection))
            .then_some(origin.connection)
    }

    pub(super) fn triage_drawer_back(&self) -> Option<Message> {
        let source = self.triage_drawer_return()?;
        (self.profile_connection() == Some(source)).then(|| message(Action::Open))
    }

    pub(super) fn triage_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if let Action::ReturnToReview(owner, link) = action {
            if let Some(plan) = owner.upgrade() {
                let current = self
                    .triage
                    .review_owner(&plan)
                    .map(|review| review.connection);
                link.follow(self, current, ctx);
            }
            return;
        }
        if let Action::ReturnToSource(owner, epoch) = action {
            // Revalidate at click time. A queued link must not redirect the user
            // after a pane switch, a reconnect, or a different report opening.
            if epoch == self.selection_epoch
                && self.picker.is_none()
                && self.switcher.is_none()
                && self.can_open_window_dialog()
                && let Some((report, _, _)) = self.triage.report_selection()
                && owner.ptr_eq(&Arc::downgrade(report))
                && let Some(origin) = self.triage.profile_source
                && let Some(tab) = self.triage_origin_tab(origin)
                && self.tabs.active_id() != Some(tab)
                && self.tabs.select(tab)
            {
                self.sync_selection(ctx);
                self.activate(ctx);
            }
            return;
        }
        if let Action::ReturnFromTrace(viewer) = action {
            self.resume_triage_from_trace(viewer, ctx);
            return;
        }
        if self.triage.trace.draft.is_some() && !matches!(action, Action::Close) {
            return;
        }
        if let Action::OpenJournal(request) = action {
            self.open_triage_journal(request, ctx);
            return;
        }
        // Hidden list controls can still send selection events as they unmount.
        // Guard the comparison only. Saved diagnostics must still open normally.
        if let Some(view) = &mut self.triage.comparison
            && (view.inspection.is_some() || view.editing_budget())
        {
            match &action {
                Action::StepSource(step) => {
                    if let Some(inspection) = &mut view.inspection {
                        inspection.selection.apply(step);
                    }
                    return;
                }
                Action::BackToSample => {
                    view.inspection = None;
                    return;
                }
                Action::ComparisonBudget(_) | Action::BackFromComparison
                    if view.inspection.is_some() =>
                {
                    return;
                }
                Action::ComparisonChange(..)
                | Action::InspectComparison(_)
                | Action::SaveComparisonBundle(_)
                | Action::ExportComparison
                | Action::ComparisonPage(..)
                | Action::ComparisonScope(..)
                | Action::ComparisonFilter(..)
                | Action::ComparisonIntervalsExpanded(..)
                | Action::ComparisonColumnsExpanded(..)
                | Action::CopyComparisonColumns(..)
                | Action::ReviewComparisonColumns(..)
                | Action::ComparisonIntervalSelected(..)
                | Action::SwapComparison(_)
                | Action::ReviewBudget(_)
                | Action::OpenRouterComparison => return,
                _ => {}
            }
        }
        if let Action::Find(event) = action {
            self.triage.find_event(event, ctx);
            return;
        }
        if let Action::LookupReady(ticket, pid, destination, result) = action {
            self.finish_triage_process_lookup(ticket, pid, destination, result, ctx);
            return;
        }
        if let Action::ReviewHostMetrics(page) = action {
            if self.triage.open
                && self.triage.current_batch(&page)
                && self.export.pending.is_none()
                && let Some(table) = &page.summary
            {
                self.review_detached_text(
                    w11term::openrouter::Task::TriageHosts,
                    table.clone(),
                    ctx,
                );
            }
            return;
        }
        if let Action::ReviewComparisonColumns(target) = action {
            if self.triage.open
                && self.triage.pending.is_none()
                && self.can_review_triage_columns()
                && let Some(comparison) = &self.triage.comparison
                && let Some((evidence, source)) = comparison.column_preview(&target)
            {
                self.review_triage_comparison_with_openrouter(evidence, source, ctx);
            }
            return;
        }
        if let Action::ReviewBudget(verdict) = action {
            if self.triage.open
                && self.triage.pending.is_none()
                && let Some(view) = &self.triage.comparison
                && let Some((evidence, source)) = view.budget_preview(&verdict)
            {
                self.review_triage_comparison_with_openrouter(evidence, source, ctx);
            }
            return;
        }
        if matches!(action, Action::OpenRouterComparison) {
            if self.triage.pending.is_none()
                && let Some(comparison) = &self.triage.comparison
            {
                let (evidence, source) = comparison.openrouter_preview();
                self.review_triage_comparison_with_openrouter(evidence, source, ctx);
            }
            return;
        }
        if matches!(action, Action::OpenRouter) {
            if self.triage.pending.is_none()
                && self.triage.comparison.is_none()
                && let Some(Content::Report { report, .. }) = &self.triage.content
            {
                let report = report.clone();
                self.review_triage_with_openrouter(&report, Some(self.triage.sample), None, ctx);
            }
            return;
        }
        if let Action::CaptureInterface(index, owner) = action {
            if let Some((current, _, _)) = self.triage.report_selection()
                && owner.ptr_eq(&Arc::downgrade(current))
                && self.triage.resource == TriageResource::Network
                && let Some(origin) = self.triage.profile_source
                && self.can_prepare_triage_capture(origin)
                && let Some(name) = current
                    .findings
                    .get(index)
                    .and_then(Panel::capture_interface)
            {
                self.show_triage_packet_capture(origin.connection, name.to_owned(), ctx);
                self.triage.drawer_return = Some(owner);
            }
            return;
        }
        if let Action::Profile(pid, ref owner) | Action::Lookup(pid, ref owner, _) = action {
            if let Some((current, _, _)) = self.triage.report_selection()
                && let Some(report) = owner.upgrade()
                && Arc::ptr_eq(current, &report)
                && let Some(LiveReport {
                    connection: source,
                    started,
                    ..
                }) = self.triage.profile_source
                && self.triage.resource == TriageResource::Cpu
                && self.profile_connection() == Some(source)
                && let Some(process) = self
                    .triage
                    .busy_processes
                    .iter()
                    .find(|process| process.pid == pid)
            {
                if let Action::Lookup(_, _, destination) = action {
                    self.lookup_triage_process(
                        (source, started),
                        pid,
                        process.command.clone(),
                        process.start_ticks(),
                        destination,
                        ctx,
                    );
                } else if self.flame_graph.pending.is_none() {
                    self.show_triage_process_profile(source, pid, process.start_ticks());
                    self.triage.drawer_return = Some(owner.clone());
                }
            }
            return;
        }
        if matches!(action, Action::Open) {
            self.command_reference.close();
            self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
            if self.triage.content.is_some() || self.triage.pending.is_some() {
                return;
            }
        }
        if matches!(action, Action::Open | Action::Review | Action::ReviewRepeat) {
            if self.triage.pending.is_some()
                || self.triage.comparison.is_some()
                || self.triage.repeat.is_some()
            {
                return;
            }
            let baseline = if matches!(action, Action::ReviewRepeat) {
                let Some(Content::Report { report, .. }) = &self.triage.content else {
                    return;
                };
                Some(report)
            } else {
                None
            };
            let target = self
                .triage_session()
                .map(|session| (session.pane_id, session.triage_target()));
            match target {
                Some((pane, Ok(target))) => {
                    let review = Review::new(pane, target);
                    if let Some(report) = baseline
                        && !report.target.same_endpoint(&review.plan)
                    {
                        self.triage.status = Some(format!(
                            "Select a connected SSH pane matching the baseline.\n{}",
                            endpoint(&report.target),
                        ));
                        return;
                    }
                    self.triage.search = None;
                    if baseline.is_some() {
                        self.triage.repeat = Some(review);
                    } else {
                        self.triage.activity = None;
                        self.triage.batch_return = None;
                        self.triage.content = Some(Content::Review(review));
                    }
                    self.triage.status = None;
                }
                Some((_, Err(error))) if !matches!(action, Action::Open) => {
                    self.triage.status = Some(format!("{error:#}"));
                }
                _ => (),
            }
            return;
        }
        if let Action::Run(ref plan) | Action::StreamLimit(ref plan, _) = action {
            let Some(session) = self.triage_session() else {
                return;
            };
            let Ok(target) = session.triage_target() else {
                return;
            };
            let source = Connection {
                pane: session.pane_id,
                generation: target.connection_generation(),
            };
            let Some(link) = session.ssh_connection_at(source.generation) else {
                return;
            };
            let transport = link.transport_id();
            let Some(review) = self.triage.current_review(source, plan) else {
                return;
            };
            if let Action::StreamLimit(_, limit) = action {
                if limit.bytes() != plan.max_bytes_per_stream {
                    review.plan = Arc::new(target.with_stream_limit(limit).preview());
                }
                return;
            }
            let Some(limit) = TriageStreamLimit::from_bytes(plan.max_bytes_per_stream) else {
                return;
            };
            let target = target.with_stream_limit(limit);
            let baseline = match &self.triage.content {
                Some(Content::Report { report, path }) => Some((report.clone(), path.clone())),
                _ => None,
            };
            let (user, host, port) = (plan.user.clone(), plan.host.clone(), plan.port);
            let total = plan.probes.len();
            let ticket = self.triage.begin("Collecting Linux performance samples…");
            self.triage.activity = Some(diagnostics::Activity::start(
                &ticket, &user, &host, port, None,
            ));
            let stop = CaptureStop::default();
            self.triage.stop = Some(stop.clone());
            let (progress, observed) = tokio::sync::watch::channel(0);
            let sender = ctx.sender();
            let running = ticket.clone();
            let mut delivered = 0;
            self.triage.progress_timer = crate::ui_timer::RetryTimer::new(move || {
                let count = *observed.borrow();
                if count > delivered
                    && sender.send(message(Action::Progress(running.clone(), count, total)))
                {
                    delivered = count;
                }
            })
            .ok();
            let rejected = message(Action::Finished(
                ticket.clone(),
                Err("Triage worker unavailable".into()),
            ));
            ctx.spawn_background_with_rejection(
                move |_| {
                    let started = Instant::now();
                    let result = target
                        .collect_blocking_with_progress(&stop, progress)
                        .map(|report| {
                            let report = Arc::new(report);
                            Some(match baseline {
                                Some((before, path)) => Outcome::Compared {
                                    comparison: Box::new(compare::Comparison::new(
                                        [before, report],
                                        [path, None],
                                    )),
                                    install_baseline: false,
                                },
                                None => Outcome::Report {
                                    report,
                                    path: None,
                                    source: Some(LiveReport {
                                        connection: source,
                                        started,
                                        transport,
                                    }),
                                    initial: None,
                                },
                            })
                        })
                        .map_err(|error| format!("{error:#}"));
                    message(Action::Finished(ticket, result))
                },
                rejected,
            );
            return;
        }
        let panel = &mut self.triage;
        match action {
            Action::CancelRepeat if panel.pending.is_none() && panel.repeat.is_some() => {
                panel.repeat = None;
                panel.status = None;
            }
            Action::StepSource(step) => panel.step_source(&step),
            Action::ReadingAction(request)
                if panel.pending.is_none() && panel.comparison.is_none() =>
            {
                panel.apply_reading_action(request)
            }
            Action::BackToSample if panel.comparison.is_none() => panel.back_to_sample(),
            Action::InspectFindingInterval(owner, interval) => {
                panel.inspect_finding_interval(&owner, interval);
            }
            Action::PeakList(owner, action) => panel.peak_list(&owner, action),
            Action::InspectComparison(request) if panel.open && panel.pending.is_none() => {
                if let Some(view) = &mut panel.comparison {
                    view.inspect(request);
                }
            }
            Action::Close => {
                if !matches!(panel.evidence_line(), Some(Focus::Finding { .. })) {
                    panel.source = None;
                }
                panel.set_open(false);
                self.close_empty_diagnostics_window(ctx);
            }
            Action::Progress(ticket, count, total) => {
                if let Some(activity) = &mut panel.activity {
                    activity
                        .record_progress(&ticket, format!("{count} of {total} checks finished"));
                }
            }
            Action::Stop(ticket)
                if panel
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &ticket)) =>
            {
                if let Some(stop) = &panel.stop {
                    stop.request();
                    if let Some(activity) = &mut panel.activity {
                        activity.stopping();
                    }
                    panel.status = Some("Stop requested. Waiting for collected samples…".into());
                }
            }
            Action::Sample(index) if panel.comparison.is_none() && index != panel.sample => {
                panel.select_sample(index, None);
            }
            Action::OutputPage(turn)
                if matches!(
                    panel.report_selection(),
                    Some((_, _, None | Some(Focus::Finding { .. })))
                ) =>
            {
                for pages in &mut panel.output_pages {
                    if pages.apply(&turn) {
                        panel.search = None;
                    }
                }
            }
            Action::LocalTimestamps(local) => panel.original_timestamps = !local,
            Action::Resource(index) if panel.comparison.is_none() => {
                if let Some(resource) = TriageResource::ALL.get(index) {
                    panel.resource = *resource;
                }
            }
            Action::InspectProcess(pid, owner) => panel.inspect_process(pid, &owner),
            Action::Finding(index) if panel.comparison.is_none() => {
                panel.select_finding(index);
            }
            Action::SwapComparison(revision) if panel.pending.is_none() => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.swap(&revision);
                }
            }
            Action::BackFromComparison if panel.pending.is_none() => {
                if panel
                    .comparison
                    .as_mut()
                    .is_some_and(|view| view.cancel_limit() || view.return_to_budgets())
                {
                    return;
                }
                if let Some(comparison) = panel.comparison.take() {
                    if matches!(panel.content, Some(Content::BatchComparison { .. })) {
                        panel.status = Some(batch::COMPARED_BATCHES.into());
                    } else if let Some((report, path)) = comparison.swapped_baseline() {
                        panel.load_report(report, path, None);
                    }
                }
            }
            Action::ExportComparison if panel.pending.is_none() => {
                if let Some(view) = panel.comparison.as_ref() {
                    let comparison = view.model.clone();
                    let filter = view.filter.clone();
                    self.begin_comparison_export(
                        text_export::Subject::TriageComparison,
                        move |output, format| match format {
                            file_picker::ComparisonFormat::Text => {
                                comparison.write_filtered_report(&filter, output)
                            }
                            file_picker::ComparisonFormat::Json => {
                                comparison.write_filtered_json(&filter, output)
                            }
                        },
                        ctx,
                    );
                }
            }
            Action::SaveComparisonBundle(requested) if panel.pending.is_none() && panel.open => {
                if let Some(view) = panel.comparison.as_ref() {
                    let limits = if let Some(verdict) = requested {
                        let Some(limits) = view.bundle_limits(&verdict) else {
                            return;
                        };
                        Some(limits)
                    } else {
                        None
                    };
                    let comparison = view.model.clone();
                    let filter = view.filter.clone();
                    let position = view.bundle_position();
                    self.begin_text_export(
                        text_export::Subject::TriageComparisonBundle,
                        move |output| {
                            comparison.write_bundle_with_budgets(
                                &filter,
                                position,
                                limits.as_deref(),
                                output,
                            )
                        },
                        ctx,
                    );
                }
            }
            Action::ComparisonChange(marker, index) if panel.pending.is_none() => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.select(&marker, index);
                }
            }
            Action::ComparisonPage(marker, start) if panel.pending.is_none() => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.turn_page(&marker, start);
                }
            }
            Action::ComparisonFilter(visit, edit) if panel.pending.is_none() => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.edit_filter(&visit, edit);
                }
            }
            Action::ComparisonIntervalsExpanded(visit, expanded) if panel.pending.is_none() => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.expand_intervals(&visit, expanded);
                }
            }
            Action::ComparisonColumnsExpanded(visit, expanded) if panel.pending.is_none() => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.expand_columns(&visit, expanded);
                }
            }
            Action::CopyComparisonColumns(target) if panel.pending.is_none() => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.copy_columns(target);
                }
            }
            Action::ComparisonIntervalSelected(page, change, interval)
                if panel.pending.is_none() =>
            {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.select_interval(&page, change, interval);
                }
            }
            Action::ComparisonScope(marker, scope) if panel.pending.is_none() => {
                if let Some(comparison) = &mut panel.comparison {
                    comparison.set_scope(&marker, scope);
                }
            }
            Action::BackToBatch if panel.pending.is_none() && panel.comparison.is_none() => {
                let batch = match &panel.content {
                    Some(Content::BatchComparison { model, .. }) => {
                        Some(batch::BatchView::new(model.before().clone()))
                    }
                    _ => panel.batch_return.take(),
                };
                if let Some(batch) = batch {
                    panel.restore_batch(batch);
                }
            }
            Action::CopyHostMetrics(page) if panel.open && panel.current_batch(&page) => {
                if let Some(table) = &page.summary {
                    panel.status = Some(match w11term::clipboard::write(table) {
                        Ok(()) => "Copied host metrics as Markdown".into(),
                        Err(error) => format!("Could not copy host metrics · {error}"),
                    });
                }
            }
            Action::ToggleHostMetrics(page) if panel.current_batch(&page) => {
                panel.toggle_host_metrics(page, ctx);
            }
            Action::HostMetric(page, host, index) if panel.current_batch(&page) => {
                if let Some((report, path)) = page.report(host)
                    && let Some(finding) = report.findings.get(index)
                {
                    let resource = finding.resource;
                    panel.open_member(page, report, path.clone());
                    panel.resource = resource;
                    panel.select_finding(index);
                    self.remember_diagnostic(ArtifactKind::TriageReport, [path], ctx);
                }
            }
            Action::OpenBatchReport(batch, index) if panel.current_batch(&batch) => {
                panel.open_batch_report(batch, index, ctx);
            }
            Action::CompareBatch(before)
                if panel.pending.is_none()
                    && matches!(&panel.content, Some(Content::Batch(current)) if Arc::ptr_eq(&before, &current.source)) =>
            {
                if let Some(owner) = self.keyboard.hwnd() {
                    panel.compare_batch(
                        batch::Pair::ChooseAfter {
                            before,
                            owner: owner.0 as usize,
                        },
                        ctx,
                    );
                }
            }
            Action::CompareBatchReports(comparison, index)
                if panel.pending.is_none()
                    && panel.comparison.is_none()
                    && matches!(&panel.content, Some(Content::BatchComparison { model, .. }) if Arc::ptr_eq(&comparison, model)) =>
            {
                panel.compare_batch_reports(comparison, index, ctx);
            }
            Action::BudgetMeasurement(token, value) => {
                if let Some(view) = &mut panel.comparison {
                    view.set_measurement(&token, value);
                }
            }
            Action::ComparisonBudget(request) if panel.pending.is_none() && panel.open => {
                if let Some(owner) = self.keyboard.hwnd() {
                    panel.budget_request(request, owner.0 as usize, ctx);
                }
            }
            Action::CheckBatchBudgets(comparison)
                if panel.pending.is_none()
                    && panel.comparison.is_none()
                    && matches!(&panel.content, Some(Content::BatchComparison { model, .. }) if Arc::ptr_eq(&comparison, model)) =>
            {
                if let Some(owner) = self.keyboard.hwnd() {
                    panel.check_batch_budgets(comparison, owner.0 as usize, ctx);
                }
            }
            Action::SaveBatchVerdict(comparison, verdict)
                if panel.pending.is_none()
                    && panel.comparison.is_none()
                    && matches!(&panel.content, Some(Content::BatchComparison { model, verdict: Some(current) })
                        if Arc::ptr_eq(&comparison, model) && Arc::ptr_eq(&verdict, current)) =>
            {
                if let Some(owner) = self.keyboard.hwnd() {
                    panel.save_batch_verdict(
                        comparison.paths()[1].to_owned(),
                        verdict,
                        owner.0 as usize,
                        ctx,
                    );
                }
            }
            Action::OpenReport(_)
            | Action::OpenReportAt(..)
            | Action::OpenBatch(_)
            | Action::OpenBundle(_)
            | Action::SaveReport
            | Action::CompareReport
                if panel.pending.is_none() =>
            {
                let recent = match &action {
                    Action::OpenReport(path) => path.clone(),
                    Action::OpenReportAt(path, _) => Some(path.clone()),
                    Action::OpenBatch(path) | Action::OpenBundle(path) => Some(path.clone()),
                    _ => None,
                };
                if (panel.comparison.is_some() || panel.repeat.is_some()) && recent.is_none() {
                    return;
                }
                let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
                    return;
                };
                let compare = matches!(action, Action::CompareReport);
                let save = matches!(action, Action::SaveReport);
                let bundle = matches!(action, Action::OpenBundle(_));
                let batch = matches!(action, Action::OpenBatch(_));
                let location = match action {
                    Action::OpenReportAt(_, location) => Some(location),
                    _ => None,
                };
                let report = if save || compare {
                    let Some(Content::Report { report, path }) = &panel.content else {
                        return;
                    };
                    Some((report.clone(), path.clone()))
                } else {
                    None
                };
                let path = panel
                    .last_path
                    .clone()
                    .unwrap_or_else(|| self.store.path().into());
                let purpose = if save {
                    file_picker::Purpose::SaveTriageReport(path)
                } else if compare {
                    file_picker::Purpose::CompareTriageReport(path)
                } else {
                    file_picker::Purpose::OpenTriageReport(path)
                };
                let ticket = panel.begin(if bundle {
                    "Opening Linux triage comparison…"
                } else if batch {
                    "Opening Linux triage batch…"
                } else if recent.is_some() {
                    "Opening Linux triage report…"
                } else {
                    "Choosing a triage report file…"
                });
                let rejected = message(Action::Finished(
                    ticket.clone(),
                    Err("Triage file picker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |scope| {
                        let result = (|| -> anyhow::Result<_> {
                            let file = if let Some(path) = recent {
                                path
                            } else {
                                let Some(file) = file_picker::pick(owner, purpose)? else {
                                    return Ok(None);
                                };
                                file.path
                            };
                            if scope.is_cancelled() {
                                return Ok(None);
                            }
                            Ok(Some(match report {
                                Some((before, before_path)) if compare => {
                                    let after = Arc::new(TriageReport::load(&file)?);
                                    Outcome::Compared {
                                        comparison: Box::new(compare::Comparison::new(
                                            [before, after],
                                            [before_path, Some(file)],
                                        )),
                                        install_baseline: false,
                                    }
                                }
                                Some((report, _)) => {
                                    report.save(&file)?;
                                    Outcome::Saved(file)
                                }
                                None if bundle => {
                                    let comparison = compare::Comparison::open_bundle(&file)?;
                                    Outcome::OpenedBundle {
                                        comparison: Box::new(comparison),
                                        path: file,
                                    }
                                }
                                None if batch => {
                                    Outcome::OpenedBatch(Arc::new(TriageBatch::load(&file)?))
                                }
                                None => {
                                    let report = Arc::new(TriageReport::load(&file)?);
                                    let initial = if let Some(location) = location {
                                        let index = location.resolve(&report)?;
                                        let focus =
                                            location.line.map(|line| match location.stream {
                                                Stream::Stdout => Focus::Stdout(line.get()),
                                                Stream::Stderr => Focus::Stderr(line.get()),
                                            });
                                        Some((index, focus))
                                    } else {
                                        None
                                    };
                                    Outcome::Report {
                                        report,
                                        path: Some(file),
                                        source: None,
                                        initial,
                                    }
                                }
                            }))
                        })()
                        .map_err(|error| format!("{error:#}"));
                        message(Action::Finished(ticket, result))
                    },
                    rejected,
                );
            }
            Action::Finished(ticket, result)
                if panel
                    .pending
                    .take_if(|pending| Arc::ptr_eq(pending, &ticket))
                    .is_some() =>
            {
                panel.stop = None;
                panel.progress_timer = None;
                panel.status = None;
                self.diagnostic_control.finish(&ticket, &result);
                if let Some(activity) = &mut panel.activity {
                    activity.finish(&ticket, &result, |outcome| {
                        let collected = "Collected Linux performance report";
                        let stopped = match outcome {
                            Outcome::Report { report, .. } => report.collection.stopped_by_user,
                            Outcome::Compared { comparison, .. } => {
                                comparison.model.reports()[1].collection.stopped_by_user
                            }
                            _ => false,
                        };
                        Some(if stopped {
                            format!("{collected}\nStopped by request")
                        } else {
                            collected.into()
                        })
                    });
                }
                match result {
                    Ok(Some(Outcome::Report {
                        report,
                        path,
                        source,
                        initial,
                    })) => {
                        panel.load_report(report, path.clone(), source);
                        if let Some((index, focus)) = initial {
                            panel.select_sample(index, focus);
                        }
                        if let Some(path) = path {
                            panel.status = Some("Opened Linux triage report".into());
                            self.remember_diagnostic(ArtifactKind::TriageReport, [path], ctx);
                        }
                    }
                    Ok(Some(Outcome::OpenedBatch(batch))) => {
                        let path = batch.path().to_owned();
                        panel.load_batch(batch);
                        self.remember_diagnostic(ArtifactKind::TriageBatch, [path], ctx);
                    }
                    Ok(Some(Outcome::HostMetrics(page))) => {
                        panel.restore_batch(page);
                    }
                    Ok(Some(Outcome::OpenedBatchReport {
                        batch,
                        report,
                        path,
                    })) => {
                        panel.open_member(batch, report, path.clone());
                        self.remember_diagnostic(ArtifactKind::TriageReport, [path], ctx);
                    }
                    Ok(Some(Outcome::ComparedBatches(comparison))) => {
                        let [before, after] = comparison.paths().map(std::path::Path::to_path_buf);
                        panel.load_batch_comparison(comparison);
                        for path in [&before, &after] {
                            self.remember_diagnostic(
                                ArtifactKind::TriageBatch,
                                [path.clone()],
                                ctx,
                            );
                        }
                        self.remember_diagnostic_comparison(
                            ArtifactKind::TriageBatch,
                            [vec![before], vec![after]],
                            ctx,
                        );
                    }
                    Ok(Some(Outcome::ComparedBatchReports {
                        comparison,
                        endpoint,
                    })) => {
                        panel.comparison = Some(*comparison);
                        panel.status =
                            Some(format!("Compared Linux triage reports for {endpoint}"));
                    }
                    Ok(Some(Outcome::CheckedBudgets(model, result, settings))) => {
                        if let Some(view) = &mut panel.comparison
                            && Arc::ptr_eq(&model, &view.model)
                        {
                            view.set_budgets(result, settings.into());
                        }
                    }
                    Ok(Some(Outcome::SavedBudgetSettings(result, path))) => {
                        if let Some(view) = &mut panel.comparison {
                            view.settings_saved(&result, path);
                        }
                    }
                    Ok(Some(Outcome::SavedBudgetVerdict)) => {
                        panel.status = Some("Saved triage budget verdict".into());
                    }
                    Ok(Some(Outcome::CheckedBatchBudgets(result))) => {
                        if let Some(Content::BatchComparison { verdict, .. }) = &mut panel.content {
                            *verdict = Some(result);
                            panel.status = Some(batch::COMPARED_BATCHES.into());
                        }
                    }
                    Ok(Some(Outcome::SavedBatchVerdict)) => {
                        panel.status = Some("Saved fleet budget verdict".into());
                    }
                    Ok(Some(Outcome::Saved(path))) => {
                        if let Some(Content::Report { path: source, .. }) = &mut panel.content {
                            *source = Some(path.clone());
                        }
                        panel.last_path = Some(path.clone());
                        panel.status = Some("Saved Linux triage report".into());
                        self.remember_diagnostic(ArtifactKind::TriageReport, [path], ctx);
                    }
                    Ok(Some(Outcome::Compared {
                        comparison,
                        install_baseline,
                    })) => {
                        panel.repeat = None;
                        let (report, before) = comparison.model.before_source();
                        if install_baseline {
                            panel.load_report(report, before.clone(), None);
                        }
                        let after = comparison.model.after_path().map(std::path::Path::to_owned);
                        panel.comparison = Some(*comparison);
                        if install_baseline && let Some(before) = &before {
                            self.remember_diagnostic(
                                ArtifactKind::TriageReport,
                                [before.clone()],
                                ctx,
                            );
                        }
                        if let Some(after) = &after {
                            self.remember_diagnostic(
                                ArtifactKind::TriageReport,
                                [after.clone()],
                                ctx,
                            );
                        }
                        if let (Some(before), Some(after)) = (before, after) {
                            self.remember_diagnostic_comparison(
                                ArtifactKind::TriageReport,
                                [vec![before], vec![after]],
                                ctx,
                            );
                        }
                    }
                    Ok(Some(Outcome::OpenedBundle { comparison, path })) => {
                        let (report, _) = comparison.model.before_source();
                        panel.load_report(report, None, None);
                        panel.last_path = Some(path.clone());
                        panel.comparison = Some(*comparison);
                        self.remember_diagnostic(ArtifactKind::TriageComparisonBundle, [path], ctx);
                    }
                    Ok(None) => (),
                    Err(error) => panel.status = Some(error),
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn process_report(output: &str, fallback: Option<&str>) -> TriageReport {
        let probe = serde_json::json!({"id":"uptime", "command":"uptime", "sampling":""});
        serde_json::from_value(serde_json::json!({
            "version": 1,
            "target": {
                "connection_generation": 1, "host": "example", "user": "test", "port": 22,
                "host_key_fingerprint": "SHA256:fixture", "deadline_seconds": 60,
                "max_bytes_per_stream": 16384, "probes": vec![probe; 10]
            },
            "collection": {
                "started_unix_ms": 1000, "finished_unix_ms": 3000, "supervisor_status": 0,
                "samples": [{
                    "id": "pidstat", "status": "missing", "exit_status": 127,
                    "started_unix_ms": 1000, "finished_unix_ms": 3000,
                    "fallback_source": fallback,
                    "stdout": {"text": output, "at_byte_limit": false},
                    "stderr": {"text": "pidstat unavailable", "at_byte_limit": false}
                }, {
                    "id": "top", "status": "ok", "exit_status": 0,
                    "stdout": {"text": "PID %CPU COMMAND\n13 240 stale\n", "at_byte_limit": false},
                    "stderr": {"text": "", "at_byte_limit": false}
                }]
            }
        }))
        .unwrap()
    }

    #[test]
    fn triage_return_requires_the_original_pane_generation_and_transport() {
        let connection = Connection {
            pane: 8,
            generation: 3,
        };
        let origin = LiveReport {
            connection,
            started: Instant::now(),
            transport: 17,
        };
        assert!(origin.matches(connection, 17));
        assert!(!origin.matches(
            Connection {
                pane: 9,
                ..connection
            },
            17
        ));
        assert!(!origin.matches(
            Connection {
                generation: 4,
                ..connection
            },
            17
        ));
        assert!(!origin.matches(connection, 18));
    }

    fn preview(source: Connection, limit: usize) -> Arc<TriagePlan> {
        let probe = serde_json::json!({"id": "uptime", "command": "uptime", "sampling": ""});
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "connection_generation": source.generation, "host": "example", "user": "test",
                "port": 22, "host_key_fingerprint": "SHA256:fixture", "deadline_seconds": 60,
                "max_bytes_per_stream": limit, "probes": vec![probe; 10],
            }))
            .unwrap(),
        )
    }

    #[test]
    fn health_preview_only_holds_the_previous_visit_until_a_job_starts() {
        let source = Connection {
            pane: 4,
            generation: 12,
        };
        let review = || Review {
            connection: source,
            plan: preview(source, 256 * 1024),
        };
        let mut panel = Panel {
            status: Some("previous report".into()),
            original_timestamps: true,
            ..Panel::default()
        };
        assert!(panel.can_review_from_health());
        panel.begin_health_review(review());
        panel.set_open(true);
        assert!(panel.status.is_none() && panel.original_timestamps);
        assert!(panel.health_return_source() == Some(source));
        assert!(!panel.can_review_from_health());
        panel.set_open(false);
        assert!(panel.health_return_source().is_none());
        assert_eq!(panel.status.as_deref(), Some("previous report"));
        panel.begin_health_review(review());
        panel.set_open(true);
        let ticket = panel.begin("Collecting");
        assert!(panel.before_health_review.is_none());
        assert!(panel.health_return_source() == Some(source));
        panel.set_open(false);
        assert!(panel.health_return_source().is_none());
        assert_eq!(panel.status.as_deref(), Some("Collecting"));
        assert!(Arc::ptr_eq(panel.pending.as_ref().unwrap(), &ticket));
        assert!(!panel.can_review_from_health());
    }

    #[test]
    fn stream_selection_and_run_require_the_current_idle_review() {
        let source = Connection {
            pane: 2,
            generation: 8,
        };
        let preview = |limit| preview(source, limit);
        let original = preview(16 * 1024);
        let mut panel = Panel {
            open: true,
            content: Some(Content::Review(Review {
                connection: source,
                plan: original.clone(),
            })),
            ..Panel::default()
        };
        for other in [
            Connection { pane: 3, ..source },
            Connection {
                generation: 9,
                ..source
            },
        ] {
            assert!(panel.current_review(other, &original).is_none());
        }
        let larger = preview(256 * 1024);
        assert!(panel.review_owner(&original).unwrap().connection == source);
        panel.current_review(source, &original).unwrap().plan = larger.clone();
        assert!(panel.review_owner(&original).is_none());
        assert!(panel.current_review(source, &original).is_none());
        let fresh = preview(16 * 1024);
        panel.current_review(source, &larger).unwrap().plan = fresh.clone();
        assert!(panel.current_review(source, &original).is_none());
        assert!(panel.current_review(source, &larger).is_none());
        assert!(panel.current_review(source, &fresh).is_some());
        panel.open = false;
        assert!(panel.current_review(source, &fresh).is_none());
        panel.open = true;
        panel.pending = Some(Arc::new(()));
        assert!(panel.current_review(source, &fresh).is_none());
        assert!(panel.review_owner(&fresh).is_none());
    }
}
