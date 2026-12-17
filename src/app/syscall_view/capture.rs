use super::*;
use crate::app::diagnostics::install::{Location, Offer};
use crate::app::flame_graph::Connection;
use std::{num::NonZeroU32, path::PathBuf};
use w11term::{
    control::{SyscallFilter, SyscallOptions},
    ssh::{SyscallCapture, SyscallCapturePlan, SyscallCaptureStop, ToolUnavailable, TriageTarget},
};

pub(in crate::app) struct Candidate {
    source: Connection,
    label: String,
}

#[derive(Clone, Copy)]
pub enum Field {
    Pid,
    Program,
    Arguments,
    Directory,
    Seconds,
    Budget,
    StringSize,
}

#[derive(Clone, Copy)]
pub enum SettingsFile {
    Open,
    Save,
}

pub enum Action {
    Open(TabId),
    Back(TabId),
    EditDraft(TabId),
    Select(TabId, Connection),
    Attach(TabId, bool),
    Processes(TabId, capture_process::Action),
    Edit(TabId, Field, String),
    Preset(TabId, usize),
    SettingsFile(TabId, SettingsFile),
    Review(TabId),
    Companion(TabId, Connection, Arc<()>, bool),
    Choose(TabId, Arc<()>),
    Stop(TabId),
    Ready(TabId, Arc<()>, Result<Option<Outcome>, String>),
}

pub enum Outcome {
    Processes(capture_process::Picker),
    Reviewed(Review),
    Destination(PathBuf),
    Saved(Box<Saved>),
    SettingsLoaded(PathBuf, SyscallOptions),
    SettingsSaved(PathBuf),
}

pub enum Review {
    Ready {
        source: Connection,
        plan: Box<SyscallCapturePlan>,
        ticket: Arc<()>,
        companion: bool,
    },
    MissingStrace(Offer),
}

pub struct Saved {
    capture: SyscallCapture,
    trace: Result<Arc<Trace>, String>,
    companion: Option<Result<PathBuf, String>>,
}

#[derive(PartialEq, Eq)]
struct Inputs {
    attach: bool,
    pid: String,
    program: String,
    arguments: String,
    directory: String,
    seconds: String,
    budget: String,
    string_size: String,
    preset: usize,
}

impl Default for Inputs {
    fn default() -> Self {
        Self {
            attach: false,
            pid: String::new(),
            program: String::new(),
            arguments: "[]".into(),
            directory: String::new(),
            seconds: SyscallOptions::DEFAULT_SECONDS.to_string(),
            budget: SyscallOptions::DEFAULT_MAX_MIB.to_string(),
            string_size: SyscallOptions::DEFAULT_STRING_SIZE.to_string(),
            preset: 0,
        }
    }
}

impl Inputs {
    fn from_options(options: SyscallOptions) -> anyhow::Result<Self> {
        anyhow::ensure!(
            options.target_tid.is_none(),
            "Select a current thread in SSH Health before tracing it again."
        );
        Ok(Self {
            attach: options.target_pid.is_some(),
            pid: String::new(), // PIDs are local to one host and short-lived.
            program: options.program,
            arguments: serde_json::to_string(&options.arguments)?,
            directory: options.directory,
            seconds: options.seconds.to_string(),
            budget: options.max_mib.to_string(),
            string_size: options.string_size.to_string(),
            preset: SyscallFilter::CHOICES
                .iter()
                .position(|&filter| filter == options.filter)
                .context("Unsupported syscall capture preset")?,
        })
    }

    fn options(&self) -> anyhow::Result<SyscallOptions> {
        let arguments = if self.attach || self.arguments.trim().is_empty() {
            Vec::new()
        } else {
            serde_json::from_str(&self.arguments)
                .context("Arguments must be a JSON array of strings")?
        };
        SyscallOptions {
            target_tid: None,
            target_pid: if self.attach {
                Some(
                    self.pid
                        .trim()
                        .parse()
                        .context("Enter a Linux process ID")?,
                )
            } else {
                None
            },
            program: if self.attach {
                String::new()
            } else {
                self.program.clone()
            },
            arguments,
            directory: if self.attach {
                String::new()
            } else {
                self.directory.clone()
            },
            seconds: self
                .seconds
                .trim()
                .parse()
                .context("Enter a time limit in seconds")?,
            max_mib: self
                .budget
                .trim()
                .parse()
                .context("Enter a trace output limit in MiB")?,
            string_size: self
                .string_size
                .trim()
                .parse()
                .context("Enter a maximum string size in bytes")?,
            filter: SyscallFilter::CHOICES[self.preset],
        }
        .validate()
    }

    fn field(&mut self, field: Field) -> &mut String {
        match field {
            Field::Pid => &mut self.pid,
            Field::Program => &mut self.program,
            Field::Arguments => &mut self.arguments,
            Field::Directory => &mut self.directory,
            Field::Seconds => &mut self.seconds,
            Field::Budget => &mut self.budget,
            Field::StringSize => &mut self.string_size,
        }
    }
}

#[derive(Default)]
pub(super) struct ViewState {
    pub(super) open: bool,
    pub(super) activity: Option<diagnostics::Activity>,
    inputs: Inputs,
    source: Option<Connection>,
    health_process: Option<(NonZeroU32, u64)>,
    health_thread: Option<(NonZeroU32, u64)>,
    picked_process: Option<(NonZeroU32, u64)>,
    picker: Option<capture_process::Picker>,
    scroll_revision: u64,
    review: Option<Review>,
    stop: Option<SyscallCaptureStop>,
    settings_path: Option<PathBuf>,
    repeat_source: Option<Arc<Trace>>,
}

impl Drop for ViewState {
    fn drop(&mut self) {
        if let Some(stop) = &self.stop {
            stop.request();
        }
    }
}

fn message(action: Action) -> Message {
    send(super::Action::Capture(action))
}

// A draft uses the same validation and asynchronous jobs as the viewer.
// A distinct ID keeps callbacks from a closed draft out of a later one.
pub(in crate::app) struct ProcessDraft {
    id: TabId,
    page: Box<PageState>,
    initial_preset: usize,
}

impl ProcessDraft {
    pub(in crate::app) fn thread(
        source: Connection,
        (pid, started): (NonZeroU32, u64),
        thread: (NonZeroU32, u64),
    ) -> Self {
        let mut draft = Self::new(source, pid, started);
        draft.page.capture.health_thread = Some(thread);
        draft
    }

    pub(in crate::app) fn new(source: Connection, pid: NonZeroU32, started: u64) -> Self {
        let mut page = Box::<PageState>::default();
        page.capture.pin_process(source, pid, started);
        Self {
            id: w11term::tabs::next_id(),
            initial_preset: page.capture.inputs.preset,
            page,
        }
    }

    pub(in crate::app) fn files(source: Connection, pid: NonZeroU32, started: u64) -> Self {
        let mut draft = Self::new(source, pid, started);
        let preset = SyscallFilter::CHOICES
            .iter()
            .position(|&filter| filter == SyscallFilter::Files)
            .expect("Files is a supported syscall preset");
        draft.page.capture.inputs.preset = preset;
        draft.initial_preset = preset;
        draft
    }

    pub(in crate::app) fn back_message(&self) -> Option<Message> {
        self.page.back_message(self.id, None)
    }

    pub(in crate::app) fn is_pristine(&self) -> bool {
        let capture = &self.page.capture;
        let Some((pid, _)) = capture.health_process else {
            return false;
        };
        self.page.pending.is_none()
            && capture.review.is_none()
            && capture.settings_path.is_none()
            && capture.inputs
                == (Inputs {
                    attach: true,
                    pid: pid.to_string(),
                    preset: self.initial_preset,
                    ..Default::default()
                })
    }

    pub(in crate::app) fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let id = self.id;
        let idle = self.page.pending.is_none();
        let close = "Dismiss syscall draft";
        let mut header = vec![KeyedView::new(
            "title",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text("Syscall trace")
                        .font_size(18.0)
                        .vertical_alignment(VerticalAlignment::Center),
                    title_tools::button(close)
                        .grid_column(1)
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| message(Action::Back(id))))
                        .content(FontIcon::new().glyph("\u{e711}"))
                        .tooltip_with(title_tools::below(close)),
                )),
        )];
        if let Some(status) = &self.page.status {
            header.push(KeyedView::new(
                "status",
                ScrollViewer::new().max_height(74.0).content(
                    TextBlock::new()
                        .text(status)
                        .text_wrapping(TextWrapping::Wrap),
                ),
            ));
        }
        self.page.capture.view(id, app, header, idle, ctx)
    }
}

impl TerminalApp {
    // A promoted capture can outlive a tab switch. Keeping its parent
    // suspended is separate from offering Back on the active viewer.
    pub(in crate::app) fn live_trace_return(
        &self,
        viewer: TabId,
        pane: u64,
        generation: u64,
    ) -> bool {
        matches!(
            self.tabs.get(viewer).map(|tab| &tab.page),
            Some(Page::SyscallTrace(_))
        ) && self.history_log_session(pane, generation).is_some()
    }

    pub(in crate::app) fn syscall_capture_targets(&self) -> Vec<Candidate> {
        self.tabs
            .entries()
            .iter()
            .filter_map(|entry| {
                let Page::Terminal(live) = &entry.value.page else {
                    return None;
                };
                let Source::Ssh(options) = &live.source else {
                    return None;
                };
                let generation = live.session.triage_target().ok()?.connection_generation();
                let pane = live.session.pane_id;
                let label = format!(
                    "{}@{}:{} · Pane {pane}",
                    options.user, options.host, options.port
                );
                Some(Candidate {
                    source: Connection { pane, generation },
                    label: safe_text(&label),
                })
            })
            .collect()
    }

    fn syscall_source_session(&self, source: Connection) -> anyhow::Result<&Session> {
        self.tab_for_pane(source.pane)
            .and_then(|tab| self.tabs.get(tab))
            .and_then(|tab| match &tab.page {
                Page::Terminal(live) => Some(live.session.as_ref()),
                _ => None,
            })
            .context("The selected SSH pane is closed")
    }

    fn target_for_syscall_capture(&self, source: Connection) -> anyhow::Result<TriageTarget> {
        let target = self.syscall_source_session(source)?.triage_target()?;
        anyhow::ensure!(
            target.connection_generation() == source.generation,
            "The selected SSH connection changed. Select it and review again."
        );
        Ok(target)
    }

    pub(super) fn syscall_capture_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Open(tab) => {
                let targets = self.syscall_capture_targets();
                if let Some(page) = self.syscall_page(tab).filter(|page| page.pending.is_none()) {
                    page.capture.open(&targets);
                    page.status = None;
                }
            }
            Action::EditDraft(tab) => {
                if let Some(page) = self.syscall_capture_input(tab) {
                    let form = &mut page.capture;
                    form.picker = None;
                    form.review = None;
                    form.scroll_revision = form.scroll_revision.wrapping_add(1);
                    page.status = None;
                }
            }
            Action::Back(tab) => {
                if self
                    .triage
                    .trace
                    .draft
                    .take_if(|draft| draft.id == tab && draft.page.pending.is_none())
                    .is_some()
                {
                    return;
                }
                if self
                    .health
                    .trace_draft
                    .take_if(|draft| draft.id == tab && draft.page.pending.is_none())
                    .is_some()
                {
                    return;
                }
                if let Some(page) = self.syscall_capture_input(tab) {
                    page.capture.back();
                    page.status = None;
                }
            }
            Action::Select(tab, source) => {
                if let Some(page) = self.syscall_capture_input(tab)
                    && page.capture.health_process.is_none()
                    && page.capture.source != Some(source)
                {
                    page.capture.clear_pid();
                    page.capture.source = Some(source);
                    page.capture.review = None;
                    page.status = None;
                }
            }
            Action::Processes(tab, action) => self.syscall_process_picker(tab, action, ctx),
            Action::Attach(tab, attach) => {
                if let Some(page) = self.syscall_capture_input(tab)
                    && page.capture.health_process.is_none()
                    && page.capture.inputs.attach != attach
                {
                    page.capture.clear_pid();
                    page.capture.inputs.attach = attach;
                    page.capture.review = None;
                    page.status = None;
                }
            }
            Action::Edit(tab, field, value) => {
                if let Some(page) = self.syscall_capture_input(tab)
                    && (page.capture.health_process.is_none() || !matches!(field, Field::Pid))
                {
                    let current = page.capture.inputs.field(field);
                    if *current != value {
                        *current = value;
                        if matches!(field, Field::Pid) {
                            page.capture.picked_process = None;
                            page.capture.picker = None;
                        }
                        page.capture.review = None;
                        page.status = None;
                    }
                }
            }
            Action::Preset(tab, preset) => {
                if let Some(page) = self.syscall_capture_input(tab)
                    && preset < SyscallFilter::CHOICES.len()
                    && page.capture.inputs.preset != preset
                {
                    page.capture.inputs.preset = preset;
                    page.capture.review = None;
                    page.status = None;
                }
            }
            Action::Review(tab) => self.review_syscall_capture(tab, ctx),
            Action::SettingsFile(tab, choice) => self.syscall_settings_file(tab, choice, ctx),
            Action::Companion(tab, source, ticket, checked) => {
                if self.active_syscall_capture(tab)
                    && self.target_for_syscall_capture(source).is_ok()
                    && let Some(page) = self.syscall_capture_input(tab)
                    && page.capture.source == Some(source)
                    && let Some(Review::Ready {
                        ticket: current,
                        companion,
                        ..
                    }) = &mut page.capture.review
                    && Arc::ptr_eq(current, &ticket)
                {
                    *companion = checked;
                }
            }
            Action::Choose(tab, ticket) => self.choose_syscall_destination(tab, &ticket, ctx),
            Action::Stop(tab) => {
                if let Some(page) = self.syscall_page(tab)
                    && let Some(stop) = &page.capture.stop
                {
                    stop.request();
                    if let Some(activity) = &mut page.capture.activity {
                        activity.stopping();
                    }
                    page.status =
                        Some("Stop requested. Saving any collected trace records…".into());
                }
            }
            Action::Ready(tab, ticket, result) => {
                let Some(page) = self.syscall_capture_page(tab) else {
                    return;
                };
                if !page.finish(&ticket) {
                    return;
                }
                page.capture.stop = None;
                if let Some(activity) = &mut page.capture.activity {
                    activity.finish(&ticket, &result, |outcome| match outcome {
                        Outcome::Saved(saved) => Some(saved.summary()),
                        _ => None,
                    });
                }
                match result {
                    Ok(Some(Outcome::Processes(picker))) => {
                        page.capture.picker = Some(picker);
                    }
                    Ok(Some(Outcome::Reviewed(review))) => {
                        page.capture.scroll_revision = page.capture.scroll_revision.wrapping_add(1);
                        page.capture.review = Some(review);
                    }
                    Ok(Some(Outcome::Destination(path))) => {
                        self.start_syscall_capture(tab, path, ctx)
                    }
                    Ok(Some(Outcome::Saved(saved))) => {
                        page.capture.review = None;
                        let summary = saved.summary();
                        let Saved {
                            capture,
                            trace,
                            companion,
                        } = *saved;
                        let path = capture.path.clone();
                        if let Ok(trace) = trace {
                            let repeat_source = page.capture.repeat_source.take();
                            page.load(trace);
                            page.report.capture = Some(Arc::new(capture));
                            page.report.repeat_source = repeat_source;
                        }
                        page.status = Some(summary);
                        self.remember_diagnostic_capture(
                            w11term::diagnostic_history::Kind::SyscallTrace,
                            path,
                            companion.and_then(Result::ok),
                            ctx,
                        );
                    }
                    Ok(Some(Outcome::SettingsLoaded(path, options))) => {
                        match Inputs::from_options(options) {
                            Ok(inputs) => {
                                page.capture.inputs = inputs;
                                page.capture.review = None;
                                page.status = Some(format!(
                                    "Loaded syscall capture settings · {}",
                                    safe_text(&path.display().to_string())
                                ));
                                page.capture.settings_path = Some(path);
                            }
                            Err(error) => page.status = Some(format!("{error:#}")),
                        }
                    }
                    Ok(Some(Outcome::SettingsSaved(path))) => {
                        page.status = Some(format!(
                            "Saved syscall capture settings · {}",
                            safe_text(&path.display().to_string())
                        ));
                        page.capture.settings_path = Some(path);
                    }
                    Ok(None) => (),
                    Err(error) => page.status = Some(error),
                }
            }
        }
    }

    fn syscall_capture_page(&mut self, tab: TabId) -> Option<&mut PageState> {
        if let Some(draft) = self
            .health
            .trace_draft
            .as_ref()
            .filter(|draft| draft.id == tab)
        {
            if self.health.open && draft.page.capture.source == self.profile_connection() {
                return Some(&mut self.health.trace_draft.as_mut()?.page);
            }
            return None;
        }
        if let Some(draft) = self
            .triage
            .trace
            .draft
            .as_ref()
            .filter(|draft| draft.id == tab)
        {
            if self.triage.open && draft.page.capture.source == self.profile_connection() {
                return Some(&mut self.triage.trace.draft.as_mut()?.page);
            }
            return None;
        }
        self.syscall_page(tab)
    }

    pub(super) fn repeat_syscall_capture(
        &mut self,
        original: Arc<Trace>,
        options: SyscallOptions,
        ctx: &ComponentContext<Self>,
    ) -> anyhow::Result<()> {
        let mut page = Box::<PageState>::default();
        page.capture.inputs = Inputs::from_options(options)?;
        page.capture.repeat_source = Some(original);
        page.capture.open(&self.syscall_capture_targets());
        self.new_syscall_viewer(page, ctx);
        Ok(())
    }

    fn syscall_capture_input(&mut self, tab: TabId) -> Option<&mut PageState> {
        self.syscall_capture_page(tab)
            .filter(|page| page.capture.open && page.pending.is_none())
    }

    pub(in crate::app) fn strace_install_offer(
        &mut self,
        tab: TabId,
        source: Connection,
    ) -> Option<&mut Offer> {
        if !self.active_syscall_capture(tab) {
            return None;
        }
        self.target_for_syscall_capture(source).ok()?;
        let capture = &mut self.syscall_capture_input(tab)?.capture;
        match capture.review.as_mut()? {
            Review::MissingStrace(offer)
                if offer.source == source && capture.source == Some(source) =>
            {
                Some(offer)
            }
            _ => None,
        }
    }

    fn syscall_settings_file(
        &mut self,
        tab: TabId,
        choice: SettingsFile,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let profile_path = self.store.path().to_owned();
        let Some(page) = self.syscall_capture_input(tab) else {
            return;
        };
        if page.capture.inputs.attach {
            return;
        }
        let saved_json = if matches!(choice, SettingsFile::Save) {
            match page
                .capture
                .inputs
                .options()
                .and_then(SyscallOptions::settings_json)
            {
                Ok(json) => Some(json),
                Err(error) => {
                    page.status = Some(format!("{error:#}"));
                    return;
                }
            }
        } else {
            None
        };
        let purpose = file_picker::Purpose::CaptureSettings {
            current: page.capture.settings_path.clone().unwrap_or(profile_path),
            kind: file_picker::CaptureFileKind::Syscall,
            save: saved_json.is_some(),
        };
        let ticket = page.begin("Choosing a syscall capture settings file…");
        run(ctx, tab, ticket, move || {
            let Some(file) = file_picker::pick(owner, purpose)? else {
                return Ok(None);
            };
            Ok(Some(if let Some(json) = saved_json {
                w11term::transcript::save(&file.path, &json, false)
                    .context("Saving new syscall capture settings")?;
                Outcome::SettingsSaved(file.path)
            } else {
                let options = SyscallOptions::load_settings(&file.path)?;
                Outcome::SettingsLoaded(file.path, options)
            }))
        });
    }

    fn syscall_process_picker(
        &mut self,
        tab: TabId,
        action: capture_process::Action,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(page) = self.syscall_capture_input(tab) else {
            return;
        };
        let form = &mut page.capture;
        if !form.inputs.attach || form.health_process.is_some() {
            return;
        }
        let Some(source) = form.source else {
            return;
        };
        if !matches!(action, capture_process::Action::Toggle) {
            if let Some(picker) = &mut form.picker
                && let Some((pid, started)) = picker.apply(Some(source), action)
            {
                form.picked_process = Some((pid, started));
                form.inputs.pid = pid.to_string();
                form.picker = None;
                form.review = None;
                page.status = None;
            }
            return;
        }
        if form.picker.take().is_some() {
            return;
        }
        form.review = None;
        let target = self
            .syscall_source_session(source)
            .and_then(|session| session.health_target(source.generation));
        let Some(page) = self.syscall_capture_input(tab) else {
            return;
        };
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                page.status = Some(error.to_string());
                return;
            }
        };
        let ticket = page.begin("Reading Linux processes…");
        run(ctx, tab, ticket, move || {
            Ok(Some(Outcome::Processes(capture_process::Picker::load(
                source, target,
            )?)))
        });
    }

    fn review_syscall_capture(&mut self, tab: TabId, ctx: &ComponentContext<Self>) {
        let draft = self.syscall_capture_input(tab).and_then(|page| {
            page.capture.review = None;
            page.capture
                .source
                .map(|source| (source, page.capture.review_options()))
        });
        let Some((source, options)) = draft else {
            return;
        };
        let result =
            options.and_then(|options| Ok((self.target_for_syscall_capture(source)?, options)));
        let Some(page) = self.syscall_capture_input(tab) else {
            return;
        };
        let (target, options) = match result {
            Ok(value) => value,
            Err(error) => {
                page.status = Some(format!("{error:#}"));
                return;
            }
        };
        let from_health = page.capture.health_process.is_some();
        let expected = page.capture.health_process.or(page.capture.picked_process);
        let expected_thread = page.capture.health_thread;
        page.capture.picker = None;
        let ticket = page.begin("Reviewing the target and Linux tracing tools…");
        let review_ticket = ticket.clone();
        run(ctx, tab, ticket, move || {
            let plan = match target.preview_syscall_capture_blocking(options) {
                Ok(plan) => plan,
                Err(error) => {
                    let help = error.downcast::<ToolUnavailable>()?;
                    return Ok(Some(Outcome::Reviewed(Review::MissingStrace(
                        Offer::capture(source, help),
                    ))));
                }
            };
            if let Some((pid, started)) = expected {
                anyhow::ensure!(
                    plan.matches_process(pid.get(), started),
                    "{}",
                    if from_health {
                        "This PID now belongs to a different process. Select a current process in SSH Health."
                    } else {
                        "This PID now belongs to a different process. Find the process again before tracing."
                    }
                );
            }
            if let Some((tid, started)) = expected_thread {
                anyhow::ensure!(
                    plan.options.target_tid == Some(tid.get())
                        && plan.thread_start_ticks == Some(started),
                    "This TID now belongs to a different thread. Select a current thread in SSH Health."
                );
            }
            Ok(Some(Outcome::Reviewed(Review::Ready {
                source,
                plan: Box::new(plan),
                ticket: review_ticket,
                companion: false,
            })))
        });
    }

    fn active_syscall_capture(&self, tab: TabId) -> bool {
        self.tabs.active_id() == Some(tab)
            || self
                .triage
                .trace
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == tab)
            || self
                .health
                .trace_draft
                .as_ref()
                .is_some_and(|draft| draft.id == tab)
    }

    fn choose_syscall_destination(
        &mut self,
        tab: TabId,
        review_ticket: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.active_syscall_capture(tab) {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let profile_path = self.store.path().to_owned();
        let Some(page) = self.syscall_capture_input(tab) else {
            return;
        };
        let Some(Review::Ready { source, ticket, .. }) = &page.capture.review else {
            return;
        };
        if !Arc::ptr_eq(ticket, review_ticket) || page.capture.source != Some(*source) {
            return;
        }
        let source = *source;
        let initial = page
            .loaded
            .as_ref()
            .map_or(profile_path, |trace| trace.first_path().to_owned());
        if let Err(error) = self.target_for_syscall_capture(source) {
            if let Some(page) = self.syscall_capture_input(tab) {
                page.status = Some(format!("{error:#}"));
            }
            return;
        }
        let Some(page) = self.syscall_capture_input(tab) else {
            return;
        };
        let ticket = page.begin("Choosing a Windows destination…");
        run(ctx, tab, ticket, move || {
            Ok(
                file_picker::pick(owner, file_picker::Purpose::SaveSyscallTrace(initial))?
                    .map(|file| Outcome::Destination(file.path)),
            )
        });
    }

    fn start_syscall_capture(&mut self, tab: TabId, path: PathBuf, ctx: &ComponentContext<Self>) {
        let Some(Review::Ready {
            source,
            plan,
            companion,
            ..
        }) = self
            .syscall_capture_input(tab)
            .and_then(|page| page.capture.review.as_ref())
        else {
            return;
        };
        let (source, plan, companion) = (*source, plan.as_ref().clone(), *companion);
        let target = self.target_for_syscall_capture(source);
        let Some(page) = self.syscall_capture_input(tab) else {
            return;
        };
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                page.status = Some(format!("{error:#}"));
                return;
            }
        };
        // Only promote the reviewed draft after the save dialog succeeds.
        // The viewer now owns progress, stop, and the resulting trace.
        let tab = if let Some(draft) = self.health.trace_draft.take_if(|draft| draft.id == tab) {
            let viewer = self.new_syscall_viewer(draft.page, ctx);
            self.preserve_health_for_capture(health::Capture::Trace(viewer));
            viewer
        } else if let Some(draft) = self.triage.trace.draft.take_if(|draft| draft.id == tab) {
            let viewer = self.new_syscall_viewer(draft.page, ctx);
            self.triage.trace.viewer = Some(viewer);
            viewer
        } else {
            tab
        };
        let Some(page) = self.syscall_capture_input(tab) else {
            return;
        };
        let stop = SyscallCaptureStop::default();
        page.capture.stop = Some(stop.clone());
        let ticket =
            page.begin("Tracing system calls. The completed file will be saved and opened here.");
        page.capture.activity = Some(diagnostics::Activity::start(
            &ticket,
            &plan.user,
            &plan.host,
            plan.port,
            Some(plan.options.seconds),
        ));
        run(ctx, tab, ticket, move || {
            let capture = target.save_syscall_capture_blocking(source.pane, plan, path, stop)?;
            let mut trace = Trace::open_capture(&capture)
                .map(Arc::new)
                .map_err(|error| format!("{error:#}"));
            let companion =
                companion.then(|| report::save_companion(&capture, trace.as_mut().ok()));
            Ok(Some(Outcome::Saved(Box::new(Saved {
                capture,
                trace,
                companion,
            }))))
        });
    }
}

fn run(
    ctx: &ComponentContext<TerminalApp>,
    tab: TabId,
    ticket: Arc<()>,
    job: impl FnOnce() -> anyhow::Result<Option<Outcome>> + Send + 'static,
) {
    let rejected = message(Action::Ready(
        tab,
        ticket.clone(),
        Err("Syscall capture worker unavailable".into()),
    ));
    ctx.spawn_background_with_rejection(
        move |scope| {
            let result = if scope.is_cancelled() {
                Ok(None)
            } else {
                job()
            }
            .map_err(|error| format!("{error:#}"));
            message(Action::Ready(tab, ticket, result))
        },
        rejected,
    );
}

impl Saved {
    fn summary(&self) -> String {
        let capture = &self.capture;
        let reason = outcome_label(capture.stop_reason, capture.command_exit_status);
        let mut summary = String::from("Saved syscall trace");
        match &self.companion {
            Some(Ok(path)) => summary.push_str(&format!(
                "\nVerified report · {}",
                safe_text(&path.display().to_string())
            )),
            Some(Err(warning)) => summary.push_str(&format!("\n{}", safe_text(warning))),
            None => {}
        }
        summary.push_str(&format!(
            "\n{reason}\n{} bytes\n{}",
            capture.bytes,
            safe_text(&capture.path.display().to_string())
        ));
        if let Err(error) = &self.trace {
            summary.push_str(&format!("\nOpening the saved trace: {error}"));
        }
        summary
    }
}

pub(super) fn outcome_label(stop_reason: &str, exit_status: Option<u8>) -> String {
    match stop_reason {
        "detached" => "Tracer detached".into(),
        "stopped" => "Stopped by request".into(),
        "time-limit" => "Time limit reached".into(),
        "byte-budget" => "Byte budget reached. The final record may be incomplete.".into(),
        _ => exit_status.map_or_else(
            || "Command completed".into(),
            |code| format!("Command exit status {code}"),
        ),
    }
}

impl ViewState {
    fn pin_process(&mut self, source: Connection, pid: NonZeroU32, started: u64) {
        self.open = true;
        self.source = Some(source);
        self.health_process = Some((pid, started));
        self.health_thread = None;
        self.inputs.attach = true;
        self.inputs.pid = pid.to_string();
        self.review = None;
    }

    fn review_options(&self) -> anyhow::Result<SyscallOptions> {
        let mut options = self.inputs.options()?;
        if let Some((tid, _)) = self.health_thread {
            anyhow::ensure!(
                self.health_process
                    .is_some_and(|(pid, _)| Some(pid.get()) == options.target_pid),
                "Select a current process and thread in SSH Health."
            );
            options.target_tid = Some(tid.get());
            return options.validate();
        }
        Ok(options)
    }

    fn open(&mut self, targets: &[Candidate]) {
        self.open = true;
        if self.health_process.is_some() {
            return;
        }
        if !targets
            .iter()
            .any(|candidate| Some(candidate.source) == self.source)
        {
            self.source = match targets {
                [target] => Some(target.source),
                _ => None,
            };
            self.review = None;
        }
    }

    pub(super) fn offer(&mut self, source: Option<Connection>) {
        if !self.open && self.review.is_none() && source.is_some() {
            self.source = source;
        }
    }

    fn clear_pid(&mut self) {
        self.picker = None;
        self.picked_process = None;
        self.inputs.pid.clear();
    }

    pub(super) fn back_action(&self, tab: TabId) -> Action {
        if self.review.is_some() || self.picker.is_some() {
            Action::EditDraft(tab)
        } else {
            Action::Back(tab)
        }
    }

    fn back(&mut self) {
        self.health_process = None;
        self.health_thread = None;
        self.clear_pid();
        self.open = false;
        self.review = None;
        self.stop = None;
    }

    pub(super) fn reset_for_loaded_trace(&mut self) {
        self.back();
        self.repeat_source = None;
    }

    pub(super) fn view(
        &self,
        tab: TabId,
        app: &TerminalApp,
        mut header: Vec<KeyedView>,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let targets = app.syscall_capture_targets();
        let selected = targets
            .iter()
            .position(|target| Some(target.source) == self.source);
        if let Some(stop) = &self.stop {
            header.push(KeyedView::new(
                "stop-capture",
                Button::new()
                    .is_enabled(!stop.is_requested())
                    .on_click(ctx.callback(move |_| message(Action::Stop(tab))))
                    .content("Stop syscall capture"),
            ));
        }
        let attach = self.inputs.attach;
        let mut fields = Vec::new();
        if let Some((pid, _)) = self.health_process {
            fields.push(text("pid", format!("Linux process ID: {pid}")));
            if let Some((tid, _)) = self.health_thread {
                fields.push(text("tid", format!("Only thread ID {tid}")));
            }
            if let Some(index) = selected {
                fields.push(text("ssh-target", targets[index].label.clone()));
            } else {
                fields.push(text(
                    "stale-target",
                    "The SSH connection changed. Select a current process in SSH Health.",
                ));
            }
        } else {
            fields.push(KeyedView::new(
                "capture-target",
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text("Trace target"),
                    ComboBox::new()
                        .automation_name("Syscall capture target")
                        .items_source(["Launch program", "Attach to PID"])
                        .selected_index(usize::from(attach))
                        .is_enabled(idle)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                message(Action::Attach(tab, index == 1))
                            })
                        })),
                )),
            ));
            if !attach {
                fields.push(KeyedView::new(
                    "capture-settings-files",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| {
                                    message(Action::SettingsFile(tab, SettingsFile::Open))
                                }))
                                .content("Load settings…"),
                            Button::new()
                                .is_enabled(idle && !self.inputs.program.trim().is_empty())
                                .on_click(ctx.callback(move |_| {
                                    message(Action::SettingsFile(tab, SettingsFile::Save))
                                }))
                                .content("Save settings…"),
                        )),
                ));
            }
            if targets.is_empty() {
                fields.push(text(
                    "connect",
                    "Connect a Linux SSH pane to review a target.",
                ));
            } else {
                let labels = targets
                    .iter()
                    .map(|candidate| candidate.label.clone())
                    .collect::<Vec<_>>();
                let identities = targets
                    .into_iter()
                    .map(|candidate| candidate.source)
                    .collect::<Vec<_>>();
                fields.push(KeyedView::new(
                    "ssh-target",
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new().text("SSH pane"),
                        ComboBox::new()
                            .automation_name("Syscall capture SSH pane")
                            .items_source(labels)
                            .selected_index(selected)
                            .is_enabled(idle)
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index
                                    .and_then(|index| identities.get(index).copied())
                                    .map_or(Message::ControlIdle, |source| {
                                        message(Action::Select(tab, source))
                                    })
                            })),
                    )),
                ));
            }
        }
        let input = |key, label, field, value: &str| {
            KeyedView::new(
                key,
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new()
                        .text(label)
                        .text_wrapping(TextWrapping::Wrap),
                    TextBox::new()
                        .automation_name(label)
                        .is_enabled(idle)
                        .text(value)
                        .on_text_changed(
                            ctx.callback(move |value| message(Action::Edit(tab, field, value))),
                        ),
                )),
            )
        };
        if attach {
            if self.health_process.is_none() {
                fields.push(capture_process::editor(
                    &self.inputs.pid,
                    TextBox::new().is_enabled(idle).on_text_changed(
                        ctx.callback(move |value| message(Action::Edit(tab, Field::Pid, value))),
                    ),
                    self.picker
                        .as_ref()
                        .filter(|p| selected.is_some() && p.current(self.source)),
                    idle && selected.is_some(),
                    move |action| message(Action::Processes(tab, action)),
                    ctx,
                ));
            }
            fields.push(text("attach-note", "Tracing can slow the process and expose sensitive data. Stop or timeout detaches the tracer and leaves the process running. Linux must allow ptrace."));
        } else {
            fields.extend([
                input(
                    "program",
                    "Linux executable",
                    Field::Program,
                    &self.inputs.program,
                ),
                input(
                    "arguments",
                    "Arguments (JSON array)",
                    Field::Arguments,
                    &self.inputs.arguments,
                ),
                input(
                    "directory",
                    "Working directory (optional)",
                    Field::Directory,
                    &self.inputs.directory,
                ),
            ]);
        }
        fields.extend([
            input(
                "seconds",
                "Time limit (seconds)",
                Field::Seconds,
                &self.inputs.seconds,
            ),
            input(
                "budget",
                "Trace output limit (MiB)",
                Field::Budget,
                &self.inputs.budget,
            ),
            input(
                "string-size",
                "Maximum string bytes",
                Field::StringSize,
                &self.inputs.string_size,
            ),
            KeyedView::new(
                "preset",
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text("Syscall preset"),
                    ComboBox::new()
                        .automation_name("Syscall preset")
                        .items_source(SyscallFilter::CHOICES.map(SyscallFilter::label))
                        .selected_index(self.inputs.preset)
                        .is_enabled(idle)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                message(Action::Preset(tab, index))
                            })
                        })),
                )),
            ),
        ]);
        if !idle {
            header.push(KeyedView::new(
                "progress",
                diagnostics::capture_progress("Syscall capture progress", self.activity.as_ref()),
            ));
        }
        if self.stop.is_none() {
            let can_review = selected.is_some()
                && if attach {
                    !self.inputs.pid.trim().is_empty()
                } else {
                    !self.inputs.program.trim().is_empty()
                };
            let review = Button::new()
                .automation_name("Review syscall capture")
                .is_enabled(idle && can_review)
                .on_click(ctx.callback(move |_| message(Action::Review(tab))))
                .content(if self.health_process.is_some() && self.review.is_some() {
                    "Recheck"
                } else {
                    "Review syscall capture"
                });
            let mut actions = vec![KeyedView::new("review", review)];
            if let Some(Review::Ready { source, ticket, .. }) = &self.review {
                let valid = selected.is_some() && Some(*source) == self.source;
                let ticket = ticket.clone();
                actions.push(KeyedView::new(
                    "save",
                    Button::new()
                        .is_enabled(idle && valid)
                        .on_click(
                            ctx.callback(move |_| message(Action::Choose(tab, ticket.clone()))),
                        )
                        .content("Trace and save…"),
                ));
            }
            header.push(KeyedView::new(
                "actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .keyed_children(actions),
            ));
            if idle && self.review.is_none() && self.health_process.is_none() {
                let hint = if selected.is_none() {
                    "Select a connected Linux SSH pane."
                } else if !can_review && attach {
                    "Enter the process ID to review."
                } else if !can_review {
                    "Enter the executable to review."
                } else {
                    "Review checks the target and tools. Tracing starts after you choose a save location."
                };
                header.push(text("hint", hint));
            }
        }
        // Bring the reviewed target into view once. Editing any field must
        // invalidate the review without replacing the editor under the caret.
        let mut body = Vec::new();
        if idle
            && selected.is_some()
            && let Some(Review::MissingStrace(offer)) = &self.review
            && self.source == Some(offer.source)
        {
            body.push(KeyedView::new(
                "strace-install",
                offer.view(Location::Strace(tab), app, ctx),
            ));
        }
        if let Some(Review::Ready {
            source,
            plan,
            ticket,
            companion,
        }) = &self.review
        {
            let source = *source;
            let ticket = ticket.clone();
            body.extend([
                text(
                    "endpoint",
                    safe_text(&format!(
                        "{}@{}:{} · Pane {}",
                        plan.user, plan.host, plan.port, source.pane
                    )),
                ),
                text(
                    "host-key",
                    safe_text(&format!("Host key {}", plan.host_key_fingerprint)),
                ),
                text(
                    "program-reviewed",
                    safe_text(&match plan.options.target_pid {
                        Some(pid) => match plan.options.target_tid {
                            Some(tid) => format!("PID {pid} · TID {tid} only · {}", plan.program),
                            None => format!("PID {pid} · {}", plan.program),
                        },
                        None => format!("Executable {}", plan.program),
                    }),
                ),
                KeyedView::new(
                    "companion",
                    diagnostics::companion_checkbox(
                        *companion,
                        idle && selected.is_some() && self.source == Some(source),
                        ctx.callback(move |checked| {
                            message(Action::Companion(tab, source, ticket.clone(), checked))
                        }),
                    ),
                ),
                text(
                    "companion-details",
                    "Includes the SSH endpoint, process or thread details, working directory, command arguments and SHA-256. Arguments can contain secrets.",
                ),
                text(
                    "directory-reviewed",
                    safe_text(&format!("Working directory {}", plan.directory)),
                ),
                text(
                    "bounds",
                    format!(
                        "{} seconds · {} MiB · {} bytes per string",
                        plan.options.seconds, plan.options.max_mib, plan.options.string_size
                    ),
                ),
                text(
                    "arguments-reviewed",
                    safe_text(&format!(
                        "strace {}",
                        serde_json::json!(&plan.strace_arguments)
                    )),
                ),
            ]);
            if selected.is_none() && self.health_process.is_none() {
                header.push(text(
                    "stale",
                    "Select an active SSH connection and review again.",
                ));
            }
        }
        body.extend(fields);
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .row_spacing(12.0)
            .margin(12.0)
            .keyed_children([
                KeyedView::new(
                    "capture-header",
                    StackPanel::new().spacing(6.0).keyed_children(header),
                ),
                KeyedView::new(
                    format!("capture-body-{}", self.scroll_revision),
                    ScrollViewer::new().grid_row(1).content(
                        StackPanel::new()
                            .spacing(8.0)
                            .max_width(760.0)
                            .keyed_children(body),
                    ),
                ),
            ])
    }
}

pub(super) fn text(key: &str, value: impl Into<String>) -> KeyedView {
    KeyedView::new(
        key,
        TextBlock::new()
            .text(value.into())
            .text_wrapping(TextWrapping::Wrap),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_inspector_opens_a_process_wide_files_draft_without_approval() {
        let source = Connection {
            pane: 10,
            generation: 2,
        };
        let pid = NonZeroU32::new(42).unwrap();
        let mut draft = ProcessDraft::files(source, pid, 7);
        assert!(draft.is_pristine());
        let state = &draft.page.capture;
        assert!(state.source == Some(source));
        assert_eq!(state.health_process, Some((pid, 7)));
        let options = state.review_options().unwrap();
        assert_eq!((options.target_pid, options.target_tid), (Some(42), None));
        assert_eq!(options.filter, SyscallFilter::Files);
        draft.page.capture.inputs.preset = Inputs::default().preset;
        assert!(!draft.is_pristine());
        assert_eq!(
            ProcessDraft::new(source, pid, 7)
                .page
                .capture
                .review_options()
                .unwrap()
                .filter,
            SyscallFilter::All
        );
    }

    #[test]
    fn thread_draft_pins_both_identities_and_never_broadens_scope() {
        let source = Connection {
            pane: 10,
            generation: 2,
        };
        let pid = NonZeroU32::new(42).unwrap();
        let tid = NonZeroU32::new(43).unwrap();
        let mut draft = ProcessDraft::thread(source, (pid, 7), (tid, 8));
        assert!(draft.is_pristine());
        let state = &mut draft.page.capture;
        assert_eq!(state.health_process, Some((pid, 7)));
        assert_eq!(state.health_thread, Some((tid, 8)));
        let saved = state.review_options().unwrap();
        assert_eq!((saved.target_pid, saved.target_tid), (Some(42), Some(43)));
        state.inputs.pid = "77".into();
        assert!(state.review_options().is_err());
        state.back();
        assert!(state.health_thread.is_none());
        state.pin_process(source, pid, 11);
        assert!(state.review_options().unwrap().target_tid.is_none());
    }

    #[test]
    fn repeating_a_thread_report_cannot_create_a_process_wide_draft() {
        let inputs = Inputs {
            attach: true,
            pid: "42".into(),
            ..Inputs::default()
        };
        let mut options = inputs.options().unwrap();
        options.target_tid = Some(43);
        assert!(Inputs::from_options(options).is_err());
    }

    #[test]
    fn leaving_a_trace_draft_discards_the_selected_process_and_keeps_the_duration() {
        let mut state = ViewState::default();
        state.inputs.attach = true;
        state.inputs.pid = "42".into();
        state.inputs.seconds = "9".into();
        state.picked_process = Some((NonZeroU32::new(42).unwrap(), 77));
        state.back();
        assert!(state.inputs.pid.is_empty());
        assert!(state.picked_process.is_none());
        assert_eq!(state.inputs.seconds, "9");
    }

    #[test]
    fn successive_health_drafts_never_share_an_identity_or_a_review() {
        let source = Connection {
            pane: 22,
            generation: 8,
        };
        let pid = NonZeroU32::new(42).unwrap();
        let first = ProcessDraft::new(source, pid, 15);
        let mut second = ProcessDraft::new(source, pid, 16);
        assert_ne!(first.id, second.id);
        assert!(first.is_pristine());
        second.page.capture.inputs.seconds.push('0');
        assert!(!second.is_pristine());
        second.page.capture.inputs.seconds.pop();
        assert!(second.is_pristine());
        assert_eq!(second.page.capture.health_process, Some((pid, 16)));
        assert!(second.page.capture.review.is_none());
        assert!(
            matches!(second.back_message(), Some(Message::SyscallView(super::super::Action::Capture(Action::Back(id)))) if id == second.id)
        );
        second.page.pending = Some(Arc::new(()));
        assert!(!second.is_pristine());
        assert!(second.back_message().is_none());
    }

    #[test]
    fn health_draft_never_retargets_and_back_discards_the_pid() {
        let original = Connection {
            pane: 10,
            generation: 2,
        };
        let reconnected = Connection {
            generation: 3,
            ..original
        };
        let mut state = ViewState::default();
        let pid = NonZeroU32::new(42).unwrap();
        state.pin_process(original, pid, 7);
        let targets = [Candidate {
            source: reconnected,
            label: "reconnected".into(),
        }];
        state.open(&targets);
        state.offer(Some(reconnected));
        assert!(state.source == Some(original));
        assert_eq!(state.health_process, Some((pid, 7)));
        assert_eq!(state.inputs.options().unwrap().target_pid, Some(42));
        state.back();
        state.open(&targets);
        assert!(state.source == Some(reconnected));
        assert!(state.health_process.is_none());
        assert!(state.inputs.options().is_err());
    }
}
