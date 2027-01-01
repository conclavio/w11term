use super::{
    Action as ViewerAction, CapturedProfile, Outcome, Panel, Profile, ProfileSource, message,
    report, text,
};
use crate::app::*;
use diagnostics::install::{Location, Offer};
use std::num::NonZeroU32;
use std::path::PathBuf;
use w11term::{
    control::{CpuCallGraph, CpuProfileOptions},
    diagnostic_text::approval_text,
    ssh::{
        CaptureStop, CpuCaptureSettings, CpuLaunchOptions, CpuLaunchPlan, CpuProfileCaptureReport,
        CpuProfilePlan, PerfUnavailable, TriageTarget,
    },
};

pub(super) mod settings;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub pane: u64,
    pub generation: u64,
}

pub enum Action {
    Open,
    ReturnToSource(diagnostics::SourceLink),
    Repeat,
    RepeatReport,
    Settings(settings::Choice),
    Back,
    EditDraft,
    Processes(capture_process::Action),
    Edit(Field, String),
    Mode(usize),
    TargetMode(usize),
    KeepRaw(bool),
    Companion(Arc<()>, bool),
    Review,
    Record(Arc<()>),
}

#[derive(Clone, Copy)]
pub enum Field {
    Pid,
    Seconds,
    Frequency,
    Program,
    Arguments,
    Directory,
}

#[derive(Clone)]
pub struct Review {
    connection: Connection,
    plan: ReviewedTarget,
    ticket: Arc<()>,
    companion: bool,
}

impl Review {
    fn new(connection: Connection, plan: ReviewedTarget) -> Self {
        Self {
            connection,
            plan,
            ticket: Arc::new(()),
            companion: false,
        }
    }

    fn current(&self, ticket: &Arc<()>, active: Option<Connection>) -> bool {
        Arc::ptr_eq(&self.ticket, ticket) && Some(self.connection) == active
    }
}

pub struct Recording {
    target: TriageTarget,
    review: Review,
    path: PathBuf,
    keep_raw: bool,
    original: Option<ProfileSource>,
}

pub(super) struct Repeat {
    review: Review,
    keep_raw: bool,
}

#[derive(Clone)]
enum ReviewedTarget {
    Process(CpuProfilePlan),
    Command(CpuLaunchPlan),
}

enum Options {
    Process(CpuProfileOptions),
    Command(CpuLaunchOptions),
}

enum TargetInput {
    Process(String),
    Command {
        program: String,
        arguments: String,
        directory: String,
    },
}

#[derive(Clone, Copy)]
enum ProcessOrigin {
    Triage {
        start_ticks: Option<u64>,
    },
    Health {
        start_ticks: u64,
        thread: Option<(NonZeroU32, u64)>,
    },
}

pub(super) struct Form {
    target: TargetInput,
    seconds: String,
    frequency: String,
    mode: CpuCallGraph,
    keep_raw: bool,
    source: Option<(Connection, ProcessOrigin)>,
    expected_process: Option<(Connection, u64)>,
    original: Option<ProfileSource>,
    pub(super) picker: Option<capture_process::Picker>,
    review: Option<Review>,
    missing_perf: Option<Offer>,
    pub(super) scroll_revision: u64,
}

impl Form {
    fn new() -> Self {
        Self {
            target: TargetInput::Process(String::new()),
            seconds: CpuProfileOptions::DEFAULT_SECONDS.to_string(),
            frequency: CpuProfileOptions::DEFAULT_FREQUENCY.to_string(),
            mode: CpuCallGraph::Fp,
            keep_raw: false,
            source: None,
            expected_process: None,
            original: None,
            picker: None,
            review: None,
            missing_perf: None,
            scroll_revision: 0,
        }
    }

    fn from_process(source: Connection, pid: NonZeroU32, origin: ProcessOrigin) -> Self {
        Self {
            target: TargetInput::Process(pid.to_string()),
            source: Some((source, origin)),
            expected_process: match origin {
                ProcessOrigin::Triage { start_ticks } => start_ticks.map(|ticks| (source, ticks)),
                ProcessOrigin::Health { .. } => None,
            },
            ..Self::new()
        }
    }

    fn repeat(original: ProfileSource, settings: CpuCaptureSettings, keep_raw: bool) -> Self {
        let mut form = Self {
            keep_raw,
            original: Some(original),
            ..Self::new()
        };
        form.load_settings(settings);
        form
    }

    fn load_settings(&mut self, settings: CpuCaptureSettings) {
        let (target, seconds, frequency, mode) = match settings {
            CpuCaptureSettings::Process {
                seconds,
                frequency,
                call_graph,
            } => (
                TargetInput::Process(String::new()),
                seconds,
                frequency,
                call_graph,
            ),
            CpuCaptureSettings::Command(options) => (
                TargetInput::Command {
                    program: options.program,
                    arguments: serde_json::json!(options.arguments).to_string(),
                    directory: options.directory,
                },
                options.seconds,
                options.frequency,
                options.call_graph,
            ),
        };
        self.target = target;
        self.seconds = seconds.to_string();
        self.frequency = frequency.to_string();
        self.mode = mode;
        self.source = None;
        self.expected_process = None;
        self.picker = None;
        self.review = None;
        self.scroll_revision = self.scroll_revision.wrapping_add(1);
    }

    pub(super) fn back_action(&self) -> Action {
        if self.review.is_some() || self.picker.is_some() {
            Action::EditDraft
        } else {
            Action::Back
        }
    }

    pub(super) fn reviewed(&mut self, review: Review) {
        self.review = Some(review);
        self.scroll_revision = self.scroll_revision.wrapping_add(1);
    }

    pub(super) fn perf_unavailable(&mut self, connection: Connection, help: PerfUnavailable) {
        self.missing_perf = Some(Offer::capture(connection, help));
        self.scroll_revision = self.scroll_revision.wrapping_add(1);
    }

    fn from_report(report: &CpuProfileCaptureReport, original: ProfileSource) -> Self {
        Self::repeat(
            original,
            report.into(),
            report.reviewed.raw_perf_data_requested,
        )
    }

    fn launches(&self) -> bool {
        matches!(self.target, TargetInput::Command { .. })
    }

    fn sampling(&self) -> anyhow::Result<(u8, u8, CpuCallGraph)> {
        let seconds = self
            .seconds
            .trim()
            .parse()
            .context("Enter a duration from 1 to 30 seconds")?;
        let frequency = self
            .frequency
            .trim()
            .parse()
            .context("Enter a frequency from 1 to 199 Hz")?;
        Ok((seconds, frequency, self.mode))
    }

    fn command_options(
        &self,
        program: &str,
        arguments: &str,
        directory: &str,
    ) -> anyhow::Result<CpuLaunchOptions> {
        let (seconds, frequency, call_graph) = self.sampling()?;
        let arguments = if arguments.trim().is_empty() {
            Vec::new()
        } else {
            serde_json::from_str(arguments).context("Arguments must be a JSON array of strings")?
        };
        let options = CpuLaunchOptions {
            program: program.to_owned(),
            directory: directory.to_owned(),
            arguments,
            seconds,
            frequency,
            call_graph,
        };
        options.validate()?;
        Ok(options)
    }

    fn portable_settings(&self) -> anyhow::Result<CpuCaptureSettings> {
        match &self.target {
            TargetInput::Process(_) => {
                let (seconds, frequency, call_graph) = self.sampling()?;
                Ok(CpuCaptureSettings::Process {
                    seconds,
                    frequency,
                    call_graph,
                })
            }
            TargetInput::Command {
                program,
                arguments,
                directory,
            } => self
                .command_options(program, arguments, directory)
                .map(CpuCaptureSettings::Command),
        }
    }

    fn options(&self) -> anyhow::Result<Options> {
        match &self.target {
            TargetInput::Process(pid) => {
                let (seconds, frequency, call_graph) = self.sampling()?;
                Ok(Options::Process(
                    CpuProfileOptions {
                        target_pid: pid.trim().parse().context("Enter a positive Linux PID")?,
                        target_tid: self.health_thread().map(|(tid, _)| tid),
                        thread_start_ticks: None,
                        seconds,
                        frequency,
                        call_graph,
                    }
                    .validate()?,
                ))
            }
            TargetInput::Command {
                program,
                arguments,
                directory,
            } => self
                .command_options(program, arguments, directory)
                .map(Options::Command),
        }
    }

    fn health_start_ticks(&self) -> Option<u64> {
        match self.source {
            Some((_, ProcessOrigin::Health { start_ticks, .. })) => Some(start_ticks),
            _ => None,
        }
    }

    fn health_thread(&self) -> Option<(NonZeroU32, u64)> {
        match self.source {
            Some((_, ProcessOrigin::Health { thread, .. })) => thread,
            _ => None,
        }
    }

    fn process_source(&self) -> Option<Connection> {
        self.source
            .map(|(connection, _)| connection)
            .or(self.expected_process.map(|(connection, _)| connection))
    }

    fn available(&self, active: Option<Connection>) -> bool {
        active.is_some()
            && self
                .process_source()
                .is_none_or(|source| Some(source) == active)
    }

    fn return_source(&self, active: Option<Connection>) -> Option<Connection> {
        self.review
            .as_ref()
            .map(|review| review.connection)
            .or_else(|| self.process_source())
            .filter(|source| Some(*source) != active)
    }

    pub fn fields(
        &self,
        bar: &mut Vec<KeyedView>,
        app: &TerminalApp,
        idle: bool,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let active = app.profile_connection();
        let input = |key, field, label, value: &str| {
            KeyedView::new(
                key,
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text(label),
                    TextBox::new()
                        .automation_name(label)
                        .is_enabled(idle)
                        .text(value)
                        .on_text_changed(
                            ctx.callback(move |value| send(Action::Edit(field, value))),
                        ),
                )),
            )
        };
        let mut fields = Vec::new();
        if self.source.is_none() {
            fields.push(KeyedView::new(
                "target-mode",
                ComboBox::new()
                    .automation_name("CPU profile target")
                    .is_enabled(idle)
                    .items_source(["Attach to PID", "Launch command"])
                    .selected_index(usize::from(self.launches()))
                    .on_selection_changed(ctx.callback(|index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            send(Action::TargetMode(index))
                        })
                    })),
            ));
        }
        let has_target = match &self.target {
            TargetInput::Process(pid) => {
                fields.push(if self.health_start_ticks().is_some() {
                    text("pid", format!("Linux process ID: {pid}"))
                } else {
                    capture_process::editor(
                        pid,
                        TextBox::new().is_enabled(idle).on_text_changed(
                            ctx.callback(|value| send(Action::Edit(Field::Pid, value))),
                        ),
                        self.picker.as_ref().filter(|p| p.current(active)),
                        idle && self.available(active),
                        |action| send(Action::Processes(action)),
                        ctx,
                    )
                });
                if let Some((tid, _)) = self.health_thread() {
                    fields.push(text("thread", format!("Only thread ID {tid}")));
                }
                !pid.trim().is_empty()
            }
            TargetInput::Command {
                program,
                arguments,
                directory,
            } => {
                fields.extend([
                    input("program", Field::Program, "Linux executable", program),
                    input(
                        "args",
                        Field::Arguments,
                        "Arguments (JSON array)",
                        arguments,
                    ),
                    input(
                        "directory",
                        Field::Directory,
                        "Working directory (defaults to home)",
                        directory,
                    ),
                ]);
                !program.trim().is_empty()
            }
        };
        let sampling = [
            input(
                "seconds",
                Field::Seconds,
                if self.launches() {
                    "Time limit in seconds"
                } else {
                    "Duration in seconds"
                },
                &self.seconds,
            ),
            input(
                "frequency",
                Field::Frequency,
                "Sampling frequency in Hz",
                &self.frequency,
            ),
            KeyedView::new(
                "mode",
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text("Call stack unwinding"),
                    ComboBox::new()
                        .automation_name("Call stack unwinding")
                        .is_enabled(idle)
                        .items_source(["Frame pointers", "DWARF"])
                        .selected_index(usize::from(matches!(self.mode, CpuCallGraph::Dwarf)))
                        .on_selection_changed(ctx.callback(|index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| send(Action::Mode(index)))
                        })),
                )),
            ),
            settings::controls(idle, ctx),
        ];
        let mut controls = if width >= 760.0 {
            vec![KeyedView::new(
                "capture-options",
                Grid::new()
                    .columns([GridLength::Star(3.0), GridLength::Star(2.0)])
                    .column_spacing(18.0)
                    .children((
                        StackPanel::new().spacing(8.0).keyed_children(fields),
                        StackPanel::new()
                            .grid_column(1)
                            .spacing(8.0)
                            .keyed_children(sampling),
                    )),
            )]
        } else {
            fields.extend(sampling);
            fields
        };
        let mut fields = Vec::new();
        let available = self.available(active);
        if idle {
            let name = "Review CPU profile";
            let review = Button::new()
                .automation_name(name)
                .is_enabled(available && has_target)
                .on_click(ctx.callback(|_| send(Action::Review)))
                .content(if self.review.is_some() {
                    "Review"
                } else {
                    name
                });
            let mut actions = vec![KeyedView::new("profile-review", review)];
            if let Some(review) = &self.review {
                let ticket = review.ticket.clone();
                actions.push(KeyedView::new(
                    "record",
                    Button::new()
                        .is_enabled(Some(review.connection) == active)
                        .on_click(ctx.callback(move |_| send(Action::Record(ticket.clone()))))
                        .content("Record CPU profile"),
                ));
            }
            bar.push(KeyedView::new(
                "profile-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .keyed_children(actions),
            ));
            if available && !has_target {
                bar.push(text(
                    "needed",
                    if self.launches() {
                        "Enter the executable to review."
                    } else {
                        "Enter the process ID to review."
                    },
                ));
            }
        }
        if idle && let Some(source) = self.return_source(active) {
            if let Some(link) =
                diagnostics::SourceLink::view(app, source, "CPU profile", ctx, |link| {
                    send(Action::ReturnToSource(link))
                })
            {
                bar.push(link);
            } else {
                let hint = if self.source.is_some() {
                    "The original SSH session ended. Select a process from a new Health sample or triage report."
                } else if self.expected_process.is_some() {
                    "The original SSH session ended. Clear the PID to choose another process, or enter a new PID."
                } else {
                    "The original SSH session ended. Review the target on a connected SSH pane."
                };
                bar.push(text("source-ended", hint));
            }
        } else if idle && !available {
            bar.push(text(
                "connection-needed",
                "Select a connected Linux SSH pane.",
            ));
        }
        if idle
            && let Some(offer) = &self.missing_perf
            && Some(offer.source) == active
        {
            fields.push(KeyedView::new(
                "perf-install",
                offer.view(Location::Perf, app, ctx),
            ));
        }
        if let Some(review) = &self.review {
            let ready = Some(review.connection) == active;
            let ticket = review.ticket.clone();
            review.plan.describe(&mut fields);
            fields.push(KeyedView::new(
                "companion",
                diagnostics::companion_checkbox(
                    review.companion,
                    idle && ready,
                    ctx.callback(move |checked| send(Action::Companion(ticket.clone(), checked))),
                ),
            ));
            fields.push(text(
                "companion-details",
                if self.launches() {
                    "Includes the SSH endpoint, working directory, command and literal arguments. Arguments may contain secrets."
                } else if self.health_thread().is_some() {
                    "Includes the SSH endpoint, process name, PID, TID, both start times, sample counts and SHA-256."
                } else {
                    "Includes the SSH endpoint, process name and PID, sample counts and SHA-256."
                },
            ));
            fields.push(KeyedView::new(
                "keep-raw",
                CheckBox::new()
                    .is_enabled(idle)
                    .is_checked(self.keep_raw)
                    .on_is_checked_changed(ctx.callback(|checked| send(Action::KeepRaw(checked))))
                    .content("Keep raw perf recording"),
            ));
            if self.keep_raw {
                fields.push(text("raw-destination", format!(
                    "Saves a .perf.data file next to the folded profile. The transfer can take up to {} additional seconds.",
                    w11term::ssh::PERF_DATA_TRANSFER_SECONDS,
                )));
            }
        }
        fields.append(&mut controls);
        fields
    }
}

impl Repeat {
    pub(super) fn available(&self) -> bool {
        !matches!(&self.review.plan, ReviewedTarget::Process(plan) if plan.options.target_tid.is_some())
    }

    fn draft(&self, active: Option<Connection>, original: ProfileSource) -> Form {
        let settings = match &self.review.plan {
            ReviewedTarget::Process(plan) => plan.options.into(),
            ReviewedTarget::Command(plan) => CpuCaptureSettings::Command(plan.options.clone()),
        };
        let mut form = Form::repeat(original, settings, self.keep_raw);
        if active == Some(self.review.connection)
            && let ReviewedTarget::Process(plan) = &self.review.plan
        {
            form.target = TargetInput::Process(plan.options.target_pid.to_string());
            form.expected_process = Some((self.review.connection, plan.process_start_ticks));
        }
        form
    }
}

impl ReviewedTarget {
    fn describe(&self, fields: &mut Vec<KeyedView>) {
        let (host, user, port, key, seconds, frequency, graph, deadline, record_bytes, stack_bytes) =
            match self {
                Self::Process(plan) => {
                    let scope = plan
                        .options
                        .target_tid
                        .map_or_else(String::new, |tid| format!(" · TID {tid} only"));
                    fields.push(text(
                        "process",
                        approval_text(&format!(
                            "PID {}{scope} · {}",
                            plan.options.target_pid, plan.process_name
                        )),
                    ));
                    (
                        &plan.host,
                        &plan.user,
                        plan.port,
                        &plan.host_key_fingerprint,
                        plan.options.seconds,
                        plan.options.frequency,
                        plan.options.call_graph,
                        plan.deadline_seconds,
                        plan.max_recording_bytes,
                        plan.max_stack_output_bytes,
                    )
                }
                Self::Command(plan) => {
                    let [program, directory, arguments] =
                        launch_review(&plan.program, &plan.directory, &plan.options.arguments);
                    fields.extend([
                        text("command", program),
                        text("directory-reviewed", directory),
                        text("args-reviewed", arguments),
                    ]);
                    (
                        &plan.host,
                        &plan.user,
                        plan.port,
                        &plan.host_key_fingerprint,
                        plan.options.seconds,
                        plan.options.frequency,
                        plan.options.call_graph,
                        plan.deadline_seconds,
                        plan.max_recording_bytes,
                        plan.max_stack_output_bytes,
                    )
                }
            };
        fields.push(text(
            "endpoint",
            format!(
                "{}\nHost key {}",
                approval_text(&format!("{user}@{host}:{port}")),
                approval_text(key)
            ),
        ));
        let graph = match graph {
            CpuCallGraph::Fp => "Frame pointers",
            CpuCallGraph::Dwarf => "DWARF",
        };
        fields.push(text("sampling", format!(
            "{seconds} seconds · {frequency} Hz · {graph}\n{deadline}-second deadline · {} MiB recording · {} MiB stack output",
            record_bytes / (1024 * 1024),
            stack_bytes / (1024 * 1024),
        )));
    }
}

fn launch_review(program: &str, directory: &str, arguments: &[String]) -> [String; 3] {
    [
        approval_text(&format!("Executable {program:?}")),
        approval_text(&format!("Working directory {directory:?}")),
        approval_text(&format!("Arguments {}", serde_json::json!(arguments))),
    ]
}

impl Options {
    fn preview(self, target: TriageTarget) -> anyhow::Result<ReviewedTarget> {
        match self {
            Self::Process(options) => target
                .preview_cpu_profile_blocking(options)
                .map(ReviewedTarget::Process),
            Self::Command(options) => target
                .preview_cpu_launch_blocking(options)
                .map(ReviewedTarget::Command),
        }
    }
}

fn send(action: Action) -> Message {
    message(ViewerAction::Capture(action))
}

impl Panel {
    pub(in crate::app) fn triage_review_source(&self) -> Option<Connection> {
        let (connection, ProcessOrigin::Triage { .. }) = self.capture.as_ref()?.source? else {
            return None;
        };
        self.open.then_some(connection)
    }

    pub(in crate::app) fn health_review_source(&self) -> Option<Connection> {
        let (connection, ProcessOrigin::Health { .. }) = self.capture.as_ref()?.source? else {
            return None;
        };
        self.open.then_some(connection)
    }
}

impl TerminalApp {
    pub(in crate::app) fn perf_install_offer(&mut self) -> Option<&mut Offer> {
        let active = self.profile_connection()?;
        let panel = &mut self.flame_graph;
        if !panel.open || panel.pending.is_some() {
            return None;
        }
        let form = panel.capture.as_mut()?;
        if form.picker.is_some() {
            return None;
        }
        form.missing_perf
            .as_mut()
            .filter(|offer| offer.source == active)
    }

    pub(in crate::app) fn profile_connection(&self) -> Option<Connection> {
        let session = self.triage_session()?;
        Some(Connection {
            pane: session.pane_id,
            generation: session.ssh_connection_generation()?,
        })
    }

    pub(in crate::app) fn show_triage_process_profile(
        &mut self,
        connection: Connection,
        pid: NonZeroU32,
        start_ticks: Option<u64>,
    ) {
        self.show_process_profile(connection, pid, ProcessOrigin::Triage { start_ticks });
    }

    pub(in crate::app) fn show_health_process_profile(
        &mut self,
        connection: Connection,
        pid: NonZeroU32,
        start_ticks: u64,
    ) {
        self.show_process_profile(
            connection,
            pid,
            ProcessOrigin::Health {
                start_ticks,
                thread: None,
            },
        );
    }

    pub(in crate::app) fn show_health_thread_profile(
        &mut self,
        connection: Connection,
        pid: NonZeroU32,
        start_ticks: u64,
        thread: (NonZeroU32, u64),
    ) {
        self.show_process_profile(
            connection,
            pid,
            ProcessOrigin::Health {
                start_ticks,
                thread: Some(thread),
            },
        );
    }

    fn show_process_profile(
        &mut self,
        connection: Connection,
        pid: NonZeroU32,
        origin: ProcessOrigin,
    ) {
        if self.profile_connection() != Some(connection) || self.flame_graph.pending.is_some() {
            return;
        }
        if matches!(origin, ProcessOrigin::Health { .. }) {
            self.preserve_health_for_capture(health::Capture::Cpu);
        }
        self.command_reference.close();
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::FlameGraph));
        self.flame_graph.status = None;
        self.flame_graph.capture = Some(Form::from_process(connection, pid, origin));
    }

    pub(super) fn cpu_capture_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if self.flame_graph.pending.is_some() {
            return;
        }
        match action {
            Action::ReturnToSource(link) => {
                if self.flame_graph.open
                    && let Some(form) = &self.flame_graph.capture
                {
                    let current = form.return_source(self.profile_connection());
                    link.follow(self, current, ctx);
                }
            }
            Action::Open => {
                self.flame_graph.status = None;
                self.flame_graph.capture = Some(Form::new());
            }
            Action::Repeat => {
                let active = self.profile_connection();
                let panel = &mut self.flame_graph;
                if let Some(graph) = panel.visible_graph()
                    && let Some(capture) = &graph.capture
                    && capture.repeat.available()
                {
                    panel.capture = Some(capture.repeat.draft(active, graph.source()));
                    panel.status = None;
                }
            }
            Action::RepeatReport => {
                let panel = &mut self.flame_graph;
                if let Some(graph) = panel.visible_graph()
                    && let Some(verified) = graph.verified_report()
                    && !verified.report.thread_only()
                {
                    panel.capture = Some(Form::from_report(&verified.report, graph.source()));
                    panel.status = None;
                }
            }
            Action::Settings(choice) => self.choose_cpu_settings(choice, ctx),
            Action::Processes(action) => self.cpu_process_picker(action, ctx),
            Action::EditDraft => {
                if let Some(form) = &mut self.flame_graph.capture {
                    form.picker = None;
                    form.review = None;
                    form.scroll_revision = form.scroll_revision.wrapping_add(1);
                    self.flame_graph.status = None;
                }
            }
            Action::Back => {
                self.flame_graph.status = None;
                self.flame_graph.capture = None;
            }
            Action::Edit(field, value) => {
                if let Some(form) = &mut self.flame_graph.capture {
                    if matches!(field, Field::Pid) && form.health_start_ticks().is_some() {
                        return;
                    }
                    let current = match (field, &mut form.target) {
                        (Field::Seconds, _) => &mut form.seconds,
                        (Field::Frequency, _) => &mut form.frequency,
                        (Field::Pid, TargetInput::Process(pid)) => pid,
                        (Field::Program, TargetInput::Command { program, .. }) => program,
                        (Field::Arguments, TargetInput::Command { arguments, .. }) => arguments,
                        (Field::Directory, TargetInput::Command { directory, .. }) => directory,
                        _ => return,
                    };
                    if *current != value {
                        *current = value;
                        if matches!(field, Field::Pid) {
                            form.expected_process = None;
                            form.picker = None;
                        }
                        form.review = None;
                        self.flame_graph.status = None;
                    }
                }
            }
            Action::TargetMode(index) => {
                if let Some(form) = &mut self.flame_graph.capture
                    && form.source.is_none()
                    && index != usize::from(form.launches())
                {
                    form.target = if index == 1 {
                        TargetInput::Command {
                            program: String::new(),
                            arguments: "[]".into(),
                            directory: String::new(),
                        }
                    } else {
                        TargetInput::Process(String::new())
                    };
                    form.expected_process = None;
                    form.picker = None;
                    form.review = None;
                    self.flame_graph.status = None;
                }
            }
            Action::KeepRaw(checked) => {
                if let Some(form) = &mut self.flame_graph.capture {
                    form.keep_raw = checked;
                }
            }
            Action::Companion(ticket, checked) => {
                let active = self.profile_connection();
                if self.flame_graph.open
                    && let Some(form) = &mut self.flame_graph.capture
                    && let Some(review) = &mut form.review
                    && review.current(&ticket, active)
                {
                    review.companion = checked;
                }
            }
            Action::Mode(index) => {
                if let Some(form) = &mut self.flame_graph.capture
                    && index != usize::from(matches!(form.mode, CpuCallGraph::Dwarf))
                {
                    form.mode = if index == 1 {
                        CpuCallGraph::Dwarf
                    } else {
                        CpuCallGraph::Fp
                    };
                    form.review = None;
                    self.flame_graph.status = None;
                }
            }
            Action::Review => self.review_cpu_capture(ctx),
            Action::Record(ticket) => self.record_cpu_capture(&ticket, ctx),
        }
    }

    fn cpu_process_picker(
        &mut self,
        action: capture_process::Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(source) = self.profile_connection() else {
            return;
        };
        let Some(form) = &mut self.flame_graph.capture else {
            return;
        };
        if form.launches() || !form.available(Some(source)) || form.health_start_ticks().is_some() {
            return;
        }
        if !matches!(action, capture_process::Action::Toggle) {
            if let Some(picker) = &mut form.picker
                && let Some((pid, started)) = picker.apply(Some(source), action)
            {
                form.target = TargetInput::Process(pid.to_string());
                form.expected_process = Some((source, started));
                form.picker = None;
                form.review = None;
                self.flame_graph.status = None;
            }
            return;
        }
        if form
            .picker
            .take()
            .is_some_and(|picker| picker.current(Some(source)))
        {
            return;
        }
        form.review = None;
        let Some(session) = self.triage_session() else {
            return;
        };
        let target = match session.health_target(source.generation) {
            Ok(target) => target,
            Err(error) => {
                self.flame_graph.status = Some(error.to_string());
                return;
            }
        };
        let ticket = self.flame_graph.begin("Reading Linux processes…");
        let rejected = message(ViewerAction::Finished(
            ticket.clone(),
            Err("Process search worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = capture_process::Picker::load(source, target)
                    .map(|list| Some(Outcome::Processes(list)))
                    .map_err(|error| format!("{error:#}"));
                message(ViewerAction::Finished(ticket, result))
            },
            rejected,
        );
    }

    fn review_cpu_capture(&mut self, ctx: &ComponentContext<Self>) {
        let Some(form) = &self.flame_graph.capture else {
            return;
        };
        let connection = self.profile_connection();
        let Some(connection) = connection.filter(|_| form.available(connection)) else {
            return;
        };
        let health_start = form.health_start_ticks();
        let thread = form.health_thread();
        let expected_start = health_start.or(form.expected_process.map(|(_, ticks)| ticks));
        let result = form.options().and_then(|options| {
            let target = self
                .triage_session()
                .context("Select the SSH pane")?
                .triage_target()?;
            anyhow::ensure!(
                target.connection_generation() == connection.generation,
                "The SSH connection changed. Select the connection and review again."
            );
            Ok((options, target))
        });
        let (options, target) = match result {
            Ok(preview) => preview,
            Err(error) => {
                self.flame_graph.status = Some(format!("{error:#}"));
                return;
            }
        };
        if let Some(form) = &mut self.flame_graph.capture {
            form.review = None;
            form.missing_perf = None;
            form.picker = None;
        }
        let ticket = self
            .flame_graph
            .begin("Checking perf access and the CPU profile target…");
        let rejected = message(ViewerAction::Finished(
            ticket.clone(),
            Err("CPU profile worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = (|| -> anyhow::Result<_> {
                    let plan = match options.preview(target) {
                        Ok(plan) => plan,
                        Err(error) => return error.downcast::<PerfUnavailable>()
                            .map(|help| Some(Outcome::PerfUnavailable(connection, help))),
                    };
                    if let Some(expected) = expected_start {
                        anyhow::ensure!(
                            matches!(&plan, ReviewedTarget::Process(plan) if plan.process_start_ticks == expected),
                            "{}",
                            if health_start.is_some() {
                                "This PID now belongs to a different process. Select a current process in SSH Health."
                            } else {
                                "The original PID now belongs to a different process. Enter the PID you want to profile."
                            }
                        );
                    }
                    if let Some((tid, start)) = thread {
                        anyhow::ensure!(
                            matches!(&plan, ReviewedTarget::Process(plan) if plan.options.target_tid == Some(tid) && plan.options.thread_start_ticks == Some(start)),
                            "This TID now belongs to a different thread. Select a current thread in SSH Health."
                        );
                    }
                    Ok(Some(Outcome::Reviewed(Box::new(Review::new(connection, plan)))))
                })().map_err(|error| format!("{error:#}"));
                message(ViewerAction::Finished(ticket, result))
            },
            rejected,
        );
    }

    fn record_cpu_capture(&mut self, ticket: &Arc<()>, ctx: &ComponentContext<Self>) {
        let Some((review, keep_raw, original)) =
            self.flame_graph.capture.as_ref().and_then(|form| {
                form.review
                    .clone()
                    .map(|review| (review, form.keep_raw, form.original.clone()))
            })
        else {
            return;
        };
        if !self.flame_graph.open || !review.current(ticket, self.profile_connection()) {
            return;
        }
        let target = match self
            .triage_session()
            .context("Select the reviewed SSH pane")
            .and_then(Session::triage_target)
        {
            Ok(target) => target,
            Err(error) => {
                self.flame_graph.status = Some(format!("{error:#}"));
                return;
            }
        };
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let path = self
            .flame_graph
            .loaded
            .as_ref()
            .map_or_else(|| self.store.path().into(), |loaded| loaded.path.clone());
        let ticket = self.flame_graph.begin("Choosing a Windows file…");
        let rejected = message(ViewerAction::Finished(
            ticket.clone(),
            Err("CPU profile destination picker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    Ok(
                        file_picker::pick(owner, file_picker::Purpose::SaveCpuProfile(path))?.map(
                            |file| {
                                Outcome::Destination(Box::new(Recording {
                                    target,
                                    review,
                                    path: file.path,
                                    keep_raw,
                                    original,
                                }))
                            },
                        ),
                    )
                })()
                .map_err(|error: anyhow::Error| format!("{error:#}"));
                message(ViewerAction::Finished(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn start_cpu_capture(&mut self, recording: Recording, ctx: &ComponentContext<Self>) {
        let Recording {
            target,
            review,
            path,
            keep_raw,
            original,
        } = recording;
        let (user, host, port, limit) = match &review.plan {
            ReviewedTarget::Process(plan) => {
                (&plan.user, &plan.host, plan.port, plan.options.seconds)
            }
            ReviewedTarget::Command(plan) => {
                (&plan.user, &plan.host, plan.port, plan.options.seconds)
            }
        };
        let ticket = self.flame_graph.begin("Recording the CPU profile…");
        self.flame_graph.activity = Some(diagnostics::Activity::start(
            &ticket,
            user,
            host,
            port,
            Some(limit),
        ));
        let stop = CaptureStop::default();
        self.flame_graph.stop = Some(stop.clone());
        let rejected = message(ViewerAction::Finished(
            ticket.clone(),
            Err("CPU profile worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let raw_path = keep_raw.then(|| path.with_extension("perf.data"));
                    let summary = match &review.plan {
                        ReviewedTarget::Process(plan) => target
                            .save_cpu_profile_artifacts_with_stop_blocking(
                                plan,
                                &path,
                                raw_path.as_deref(),
                                Some(&stop),
                            )?,
                        ReviewedTarget::Command(plan) => target
                            .save_cpu_launch_artifacts_with_stop_blocking(
                                plan,
                                &path,
                                raw_path.as_deref(),
                                Some(&stop),
                            )?,
                    };
                    let profile = Profile::open(&path).with_context(|| {
                        format!(
                            "The profile was saved to {} but could not be opened",
                            path.display()
                        )
                    })?;
                    let report = review.companion.then(|| {
                        report::save_companion(&profile, &path, summary.capture_report.as_deref())
                    });
                    let source = ProfileSource {
                        profile: Arc::new(profile),
                        path,
                        report,
                    };
                    let capture = Box::new(CapturedProfile {
                        summary,
                        repeat: Repeat { review, keep_raw },
                        original,
                    });
                    Ok(Some(Outcome::Captured(source, capture)))
                })()
                .map_err(|error| format!("{error:#}"));
                message(ViewerAction::Finished(ticket, result))
            },
            rejected,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process_draft() -> (Form, Review) {
        let connection = Connection {
            pane: 8,
            generation: 2,
        };
        let form = Form::from_process(
            connection,
            NonZeroU32::new(42).unwrap(),
            ProcessOrigin::Triage {
                start_ticks: Some(77),
            },
        );
        assert!(form.expected_process == Some((connection, 77)));
        let Options::Process(options) = form.options().unwrap() else {
            unreachable!()
        };
        let review = Review::new(
            connection,
            ReviewedTarget::Process(CpuProfilePlan {
                connection_generation: 2,
                user: "test".into(),
                host: "example".into(),
                port: 22,
                host_key_fingerprint: String::new(),
                process_name: "worker".into(),
                process_start_ticks: 77,
                options,
                event: "cpu-clock",
                deadline_seconds: 10,
                max_recording_bytes: 1024,
                max_stack_output_bytes: 512,
            }),
        );
        (form, review)
    }

    #[test]
    fn process_drafts_keep_only_their_own_return_route_while_open() {
        let (form, review) = process_draft();
        let source = review.connection;
        let mut panel = Panel {
            open: true,
            capture: Some(form),
            ..Panel::default()
        };
        assert!(panel.health_review_source().is_none());
        assert!(panel.triage_review_source() == Some(source));
        panel.open = false;
        assert!(panel.triage_review_source().is_none());
        panel.open = true;
        panel.capture = Some(Form::from_process(
            source,
            NonZeroU32::new(42).unwrap(),
            ProcessOrigin::Health {
                start_ticks: 77,
                thread: None,
            },
        ));
        assert!(panel.health_review_source() == Some(source));
        assert!(panel.triage_review_source().is_none());
        panel.open = false;
        assert!(panel.health_review_source().is_none());
        panel.open = true;
        panel.capture = Some(Form::new());
        assert!(panel.health_review_source().is_none());
        assert!(panel.triage_review_source().is_none());
    }

    #[test]
    fn cpu_return_tracks_process_and_review_without_pinning_manual_input() {
        let (mut form, review) = process_draft();
        let source = review.connection;
        let other = Some(Connection {
            pane: source.pane + 1,
            ..source
        });
        assert!(form.return_source(None) == Some(source));
        assert!(form.return_source(Some(source)).is_none());
        assert!(!form.available(other));
        form.source = None;
        assert!(form.return_source(other) == Some(source));
        assert!(!form.available(other));
        form.expected_process = None;
        assert!(form.return_source(other).is_none());
        form.reviewed(review);
        assert!(form.return_source(other) == Some(source));
        assert!(form.available(other));
        let reconnected = Some(Connection {
            generation: source.generation + 1,
            ..source
        });
        assert!(form.return_source(reconnected) == Some(source));
        assert!(form.return_source(Some(source)).is_none());
    }

    #[test]
    fn toolbar_back_leaves_a_review_before_leaving_a_cpu_draft() {
        let (mut form, review) = process_draft();
        assert!(matches!(form.back_action(), Action::Back));
        form.reviewed(review);
        assert!(matches!(form.back_action(), Action::EditDraft));
    }

    #[test]
    fn companion_choice_belongs_to_one_review_and_is_independent_of_raw_perf() {
        let (mut form, mut review) = process_draft();
        let active = review.connection;
        let ticket = review.ticket.clone();
        assert!(review.current(&ticket, Some(active)));
        assert!(!review.current(&ticket, None));
        assert!(!review.current(
            &ticket,
            Some(Connection {
                generation: active.generation + 1,
                ..active
            })
        ));
        review.companion = true;
        form.reviewed(review.clone());
        assert!(!form.keep_raw);
        form.keep_raw = true;
        form.reviewed(Review::new(active, review.plan));
        let next = form.review.as_ref().unwrap();
        assert!(!next.current(&ticket, Some(active)));
        assert!(!next.companion);
        assert!(form.keep_raw);
    }

    #[test]
    fn approval_escapes_layout_controls_in_paths_and_argv_without_rewriting_the_launch() {
        let options = CpuLaunchOptions {
            program: "/jobs/a\u{2028}worker\u{200b}".into(),
            directory: "/work/a\u{2029}dir\u{2069}end\u{00ad}".into(),
            arguments: [
                "left\u{202e}right",
                r"left\u{202e}right",
                "one\u{2028}\u{2029}two",
                "tag\u{200b}\u{e0061}",
                r"tag\u{200b}\u{e0061}",
                "quote\" and\nnewline",
            ]
            .map(str::to_owned)
            .into(),
            seconds: 5,
            frequency: 99,
            call_graph: CpuCallGraph::Fp,
        };
        options.validate().unwrap();
        let raw = serde_json::to_vec(&options).unwrap();
        let [program, directory, arguments] =
            launch_review(&options.program, &options.directory, &options.arguments);
        assert_eq!(program, r#"Executable "/jobs/a\u{2028}worker\u{200b}""#);
        assert_eq!(
            directory,
            r#"Working directory "/work/a\u{2029}dir\u{2069}end\u{ad}""#
        );
        assert_eq!(
            arguments,
            r#"Arguments ["left\u{202e}right","left\\u{202e}right","one\u{2028}\u{2029}two","tag\u{200b}\u{e0061}","tag\\u{200b}\\u{e0061}","quote\" and\nnewline"]"#
        );
        assert_eq!(serde_json::to_vec(&options).unwrap(), raw);
    }
}
