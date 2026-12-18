use super::{report::RecordedHistory, resource_history::saved_view, *};
use std::num::NonZeroU32;
use w11term::ssh::health::{
    process_io::{StorageDirection, history::Report as StorageReport},
    process_memory::history::History as MemoryHistory,
    saved::docker_usage::{Recording as DockerRecording, Scope as DockerScope, Sort as DockerSort},
};

pub(super) const SAVE: &str = "Save SSH Health recording…";
pub(super) const PROCESS_SAVE: &str = "Save process storage recording…";
pub(super) const MEMORY_SAVE: &str = "Save process memory recording…";
pub(super) const DOCKER_SAVE: &str = "Save Docker usage recording…";

struct Labels {
    start: &'static str,
    cancel: &'static str,
    inspect: &'static str,
    save: &'static str,
    dismiss: &'static str,
    activity: &'static str,
    ready: &'static str,
    canceled: &'static str,
    progress: &'static str,
    final_sample: &'static str,
}

const HEALTH: Labels = Labels {
    start: "Record SSH Health history",
    cancel: "Cancel SSH Health recording",
    inspect: "Inspect SSH Health recording",
    save: SAVE,
    dismiss: "Dismiss SSH Health recording",
    activity: "SSH Health",
    ready: "SSH Health recording ready",
    canceled: "SSH Health recording canceled",
    progress: "SSH Health recording progress",
    final_sample: "Waiting for the final Health sample…",
};
const PROCESS: Labels = Labels {
    start: "Record process storage I/O",
    cancel: "Cancel process storage recording",
    inspect: "Inspect process storage recording",
    save: PROCESS_SAVE,
    dismiss: "Dismiss process storage recording",
    activity: "process storage I/O",
    ready: "Process storage recording ready",
    canceled: "Process storage recording canceled",
    progress: "Process storage recording progress",
    final_sample: "Waiting for the final storage sample…",
};
const MEMORY: Labels = Labels {
    start: "Record process memory",
    cancel: "Cancel process memory recording",
    inspect: "Inspect process memory recording",
    save: MEMORY_SAVE,
    dismiss: "Dismiss process memory recording",
    activity: "process memory",
    ready: "Process memory recording ready",
    canceled: "Process memory recording canceled",
    progress: "Process memory recording progress",
    final_sample: "Waiting for the final memory sample…",
};
const DOCKER: Labels = Labels {
    start: "Record Docker usage",
    cancel: "Cancel Docker usage recording",
    inspect: "Inspect Docker usage recording",
    save: DOCKER_SAVE,
    dismiss: "Dismiss Docker usage recording",
    activity: "Docker usage",
    ready: "Docker usage recording ready",
    canceled: "Docker usage recording canceled",
    progress: "Docker usage recording progress",
    final_sample: "Waiting for the final Docker usage sample…",
};

const DURATIONS: [(u64, &str); 5] = [
    (5, "Record for 5 seconds"),
    (15, "Record for 15 seconds"),
    (30, "Record for 30 seconds"),
    (60, "Record for 60 seconds"),
    (115, "Record for 115 seconds"),
];

#[derive(Clone)]
pub enum Selection {
    Health(flame_graph::Connection),
    Process(ProcessMetric, Arc<()>),
    Docker(Arc<()>),
}

impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Health(a), Self::Health(b)) => a == b,
            (Self::Process(a, visit_a), Self::Process(b, visit_b)) => {
                a == b && Arc::ptr_eq(visit_a, visit_b)
            }
            (Self::Docker(a), Self::Docker(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(super) enum Subject {
    Health,
    Process(ProcessMetric, NonZeroU32, u64),
    Docker(DockerScope, DockerSort),
}

impl Subject {
    fn labels(&self) -> &'static Labels {
        match self {
            Self::Health => &HEALTH,
            Self::Process(kind, ..) => kind.labels(),
            Self::Docker(..) => &DOCKER,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcessMetric {
    Storage,
    Memory,
}

impl ProcessMetric {
    fn labels(self) -> &'static Labels {
        match self {
            Self::Storage => &PROCESS,
            Self::Memory => &MEMORY,
        }
    }
}

#[derive(Clone)]
pub enum Completed {
    Health(Arc<RecordedHistory>),
    Storage(Arc<StorageReport>),
    Memory(Arc<MemoryHistory>),
    Docker(Arc<DockerRecording>),
}

pub enum Action {
    Start(Selection, u64),
    Cancel(Arc<()>),
    Finish(Arc<()>, Result<Completed, String>),
    Inspect(Arc<()>),
    ReturnFromInspection(Arc<()>),
    SaveInspection(Arc<()>),
    Save(Arc<()>),
    Dismiss(Arc<()>),
}

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Running {
        ticket: Arc<()>,
        cancel: Option<oneshot::Sender<()>>,
        endpoint: String,
        subject: Subject,
        started: Instant,
        seconds: u64,
    },
    Finished {
        ticket: Arc<()>,
        subject: Subject,
        result: Result<Completed, String>,
    },
}

impl State {
    fn can_start(&self) -> bool {
        matches!(self, Self::Idle | Self::Finished { result: Err(_), .. })
    }

    fn completed(&self, ticket: &Arc<()>) -> Option<Completed> {
        match self {
            Self::Finished {
                ticket: current,
                result: Ok(report),
                ..
            } if Arc::ptr_eq(current, ticket) => Some(report.clone()),
            _ => None,
        }
    }

    pub(super) fn button(
        &self,
        source: flame_graph::Connection,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        self.menu(Selection::Health(source), ctx)
    }

    pub(super) fn process_button(
        &self,
        kind: ProcessMetric,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        self.menu(Selection::Process(kind, visit.clone()), ctx)
    }

    pub(super) fn docker_button(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        self.menu(Selection::Docker(visit.clone()), ctx)
    }

    fn menu(&self, selection: Selection, ctx: &ViewContext<TerminalApp>) -> View {
        View::component::<DurationMenu>(MenuInput {
            selection,
            enabled: self.can_start(),
            sender: ctx.sender(),
        })
    }

    pub(super) fn status(
        &self,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let action = |label, glyph, enabled, ticket: &Arc<()>, action: fn(Arc<()>) -> Action| {
            let ticket = ticket.clone();
            saved::comparison_button(
                label,
                glyph,
                enabled,
                ctx.callback(move |_| message(action(ticket.clone()))),
            )
        };
        let content = match self {
            Self::Idle => return None,
            Self::Running {
                ticket,
                cancel,
                endpoint,
                subject,
                started,
                seconds,
            } => {
                let labels = subject.labels();
                let elapsed = started.elapsed().as_secs().min(*seconds);
                let status = if cancel.is_none() {
                    format!("Canceling {} recording…", labels.activity)
                } else if elapsed == *seconds {
                    labels.final_sample.into()
                } else {
                    format!(
                        "Recording {} · {} s left",
                        labels.activity,
                        seconds - elapsed
                    )
                };
                row(
                    StackPanel::new().spacing(3.0).children((
                        TextBlock::new()
                            .text(status)
                            .text_wrapping(TextWrapping::Wrap),
                        caption(endpoint),
                        ProgressBar::new()
                            .automation_name(labels.progress)
                            .maximum(*seconds as f64)
                            .value(elapsed as f64)
                            .is_indeterminate(cancel.is_none() || elapsed == *seconds),
                    )),
                    [action(
                        labels.cancel,
                        "\u{e71a}",
                        cancel.is_some(),
                        ticket,
                        Action::Cancel,
                    )],
                )
            }
            Self::Finished {
                ticket,
                subject,
                result: Ok(report),
            } => {
                let labels = subject.labels();
                let (endpoint, mut summary, termination) = match report {
                    Completed::Health(report) => (report.endpoint(), report.sample_summary(), None),
                    Completed::Storage(report) => {
                        let (host, user, port) = report.endpoint();
                        let pid = report.identity().0;
                        let endpoint = diagnostics::ssh_endpoint(user, host, port);
                        let [read, write] = [StorageDirection::Read, StorageDirection::Write]
                            .map(|direction| report.coverage(direction).measured_buckets);
                        (
                            format!("{endpoint} · PID {pid}"),
                            format!("Measured intervals · Read {read} · Write {write}"),
                            report.termination,
                        )
                    }
                    Completed::Memory(history) => {
                        let reading = history.first_reading();
                        let (host, user, port) = reading.endpoint();
                        let pid = reading.identity().0;
                        let endpoint = diagnostics::ssh_endpoint(user, host, port);
                        let buckets = history.buckets();
                        let measured = buckets.iter().flatten().count();
                        let mut summary = format!("{measured} of {} samples", buckets.len());
                        if let Some(peak) = history.summary().resident.peak_bytes() {
                            summary.push_str(&format!(" · Peak RSS {}", bytes(peak)));
                        }
                        (
                            format!("{endpoint} · PID {pid}"),
                            summary,
                            history.termination(),
                        )
                    }
                    Completed::Docker(recording) => {
                        let endpoint = recording.endpoint();
                        (
                            diagnostics::ssh_endpoint(
                                &endpoint.user,
                                &endpoint.host,
                                endpoint.port,
                            ),
                            format!(
                                "{} of {} Docker samples captured",
                                recording.captured_samples(),
                                recording.scheduled_samples()
                            ),
                            None,
                        )
                    }
                };
                if let Some(end) = termination {
                    summary.push_str(&format!(" · {}", end.label()));
                }
                row(
                    StackPanel::new().spacing(3.0).children((
                        TextBlock::new()
                            .text(labels.ready)
                            .text_wrapping(TextWrapping::Wrap),
                        caption(&endpoint),
                        caption(&summary),
                    )),
                    [
                        action(labels.inspect, "\u{e9d9}", true, ticket, Action::Inspect),
                        action(labels.save, "\u{e74e}", export_idle, ticket, Action::Save),
                        action(
                            labels.dismiss,
                            "\u{e8bb}",
                            export_idle,
                            ticket,
                            Action::Dismiss,
                        ),
                    ],
                )
            }
            Self::Finished {
                ticket,
                subject,
                result: Err(error),
            } => row(
                caption(&triage::display_output(error)),
                [action(
                    subject.labels().dismiss,
                    "\u{e8bb}",
                    true,
                    ticket,
                    Action::Dismiss,
                )],
            ),
        };
        Some(KeyedView::new("health-recording", content))
    }
}

fn row(text: impl Into<View>, actions: impl IntoIterator<Item = View>) -> View {
    Grid::new()
        .columns([GridLength::Star(1.0), GridLength::Auto])
        .column_spacing(5.0)
        .children((
            text.into(),
            StackPanel::new()
                .grid_column(1)
                .orientation(Orientation::Horizontal)
                .keyed_children(
                    actions
                        .into_iter()
                        .enumerate()
                        .map(|(index, action)| KeyedView::new(index.to_string(), action)),
                ),
        ))
}

#[derive(Clone)]
struct MenuInput {
    selection: Selection,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.selection == other.selection && self.enabled == other.enabled
    }
}

struct DurationMenu;

impl Component for DurationMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let selection = input.selection.clone();
        let label = match selection {
            Selection::Health(_) => HEALTH.start,
            Selection::Process(kind, _) => kind.labels().start,
            Selection::Docker(_) => DOCKER.start,
        };
        let menu = Menu::new(
            DURATIONS.map(|(seconds, name)| MenuItem::item(seconds, name)),
            input.sender.callback(move |label: String| {
                DURATIONS
                    .iter()
                    .find(|(_, name)| *name == label)
                    .map_or(Message::ControlIdle, |&(seconds, _)| {
                        message(Action::Start(selection.clone(), seconds))
                    })
            }),
        );
        title_tools::button(label)
            .width(32.0)
            .height(28.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e7c8}")
                    .tooltip_with(title_tools::below(label)),
            )
            .menu(menu)
    }
}

impl TerminalApp {
    pub(super) fn health_recording_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Start(selection, seconds) => {
                self.begin_health_recording(selection, seconds, ctx)
            }
            Action::Cancel(ticket) => {
                if let State::Running {
                    ticket: pending,
                    cancel,
                    ..
                } = &mut self.health.recording
                    && Arc::ptr_eq(pending, &ticket)
                    && let Some(cancel) = cancel.take()
                {
                    let _ = cancel.send(());
                }
            }
            Action::Finish(ticket, result) => {
                let State::Running {
                    ticket: pending,
                    cancel,
                    subject,
                    ..
                } = &self.health.recording
                else {
                    return;
                };
                if Arc::ptr_eq(pending, &ticket) {
                    let result = if cancel.is_none() {
                        Err(subject.labels().canceled.into())
                    } else {
                        result
                    };
                    self.health.recording = State::Finished {
                        ticket,
                        subject: subject.clone(),
                        result,
                    };
                }
            }
            Action::Inspect(ticket) => {
                if self.health.open
                    && self.health.saved.is_none()
                    && let Some(report) = self.health.recording.completed(&ticket)
                {
                    match report {
                        Completed::Health(report) => {
                            self.open_recorded_health_history(report, None, ctx)
                        }
                        Completed::Storage(report) => {
                            self.health.saved = Some(saved::ViewState::ProcessStorageHistory(
                                process_storage_history::State::recording(ticket, report),
                            ));
                        }
                        Completed::Memory(history) => {
                            self.health.saved = Some(saved::ViewState::ProcessMemory(
                                process_inspection::review::State::recording(ticket, history),
                            ));
                        }
                        Completed::Docker(recording) => {
                            self.health.saved = Some(saved::ViewState::DockerUsage(
                                saved_docker_usage::State::captured(recording),
                            ));
                        }
                    }
                }
            }
            Action::ReturnFromInspection(visit) => {
                let current = self
                    .health
                    .saved
                    .as_ref()
                    .and_then(saved::ViewState::inspection_visit);
                if current.is_some_and(|current| Arc::ptr_eq(current, &visit)) {
                    self.health.saved = None;
                    self.health.refresh_live_sample();
                }
            }
            Action::SaveInspection(visit) => {
                if !self.health.open {
                    return;
                }
                if let Some(saved::ViewState::History(saved_view::State::Ready {
                    visit: current,
                    loaded,
                    baseline_picker: None,
                    ..
                })) = &self.health.saved
                    && Arc::ptr_eq(current, &visit)
                    && let Some(report) = loaded.recording().cloned()
                {
                    self.save_recorded_health_history(report, ctx);
                } else if let Some(saved::ViewState::ProcessMemory(state)) = &self.health.saved
                    && let Some(history) = state.recording_for_save(&visit)
                {
                    self.save_recorded_process_memory(history, ctx);
                } else if let Some(saved::ViewState::ProcessStorageHistory(state)) =
                    &self.health.saved
                    && let Some(report) = state.watch_for_save(&visit)
                {
                    self.save_storage_report(report, ctx);
                }
            }
            Action::Save(ticket) => match self.health.recording.completed(&ticket) {
                Some(Completed::Health(report)) => self.save_recorded_health_history(report, ctx),
                Some(Completed::Storage(report)) => self.save_storage_report(report, ctx),
                Some(Completed::Memory(history)) => self.save_recorded_process_memory(history, ctx),
                Some(Completed::Docker(recording)) => {
                    self.save_docker_usage_recording(recording, ctx)
                }
                None => {}
            },
            Action::Dismiss(ticket) => {
                if matches!(&self.health.recording, State::Finished { ticket: current, .. } if Arc::ptr_eq(current, &ticket))
                {
                    self.health.recording = State::Idle;
                }
            }
        }
    }

    pub(super) fn save_storage_report(
        &mut self,
        report: Arc<StorageReport>,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_text_export(
            text_export::Subject::SshProcessStorageHistory(report.identity().0.get()),
            move |file| report.write(file),
            ctx,
        );
    }

    fn save_recorded_health_history(
        &mut self,
        report: Arc<RecordedHistory>,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_text_export(
            text_export::Subject::SshHealthHistory,
            move |file| report.write(file),
            ctx,
        );
    }

    fn save_recorded_process_memory(
        &mut self,
        history: Arc<MemoryHistory>,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_text_export(
            text_export::Subject::SshProcessMemoryHistory(
                history.first_reading().identity().0.get(),
            ),
            move |file| history.write(file),
            ctx,
        );
    }

    pub(super) fn save_docker_usage_recording(
        &mut self,
        recording: Arc<DockerRecording>,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_text_export(
            text_export::Subject::DockerUsageRecording,
            move |file| recording.write(file),
            ctx,
        );
    }

    fn begin_health_recording(
        &mut self,
        selection: Selection,
        seconds: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let health = &self.health;
        if !health.open || health.saved.is_some() || !health.recording.can_start() {
            return;
        }
        let (source, subject) = match selection {
            Selection::Health(source) => {
                let source = Connection {
                    pane: source.pane,
                    generation: source.generation,
                };
                if health.connection != Some(source) {
                    return;
                }
                (source, Subject::Health)
            }
            Selection::Process(kind, visit) => {
                let Some((source, pid, started)) = health
                    .process_inspection
                    .as_ref()
                    .and_then(|inspection| inspection.recording_target(kind, &visit, health))
                else {
                    return;
                };
                (source, Subject::Process(kind, pid, started))
            }
            Selection::Docker(visit) => {
                let Some(source) = health.connection else {
                    return;
                };
                let Some((scope, sort)) = health
                    .inventory
                    .as_ref()
                    .and_then(|inventory| inventory.docker_recording_scope(&visit))
                else {
                    return;
                };
                (source, Subject::Docker(scope, sort))
            }
        };
        let ticket = Arc::new(());
        let target = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .context("The selected SSH pane no longer exists")
            .and_then(|session| {
                let target = session.health_target(source.generation)?;
                let link = session
                    .ssh_connection_at(source.generation)
                    .context("The selected SSH connection changed")?;
                let (host, user, port, _) = link.verified_endpoint();
                Ok((target, diagnostics::ssh_endpoint(user, host, port)))
            });
        let (target, endpoint) = match target {
            Ok(target) => target,
            Err(error) => {
                self.health.recording = State::Finished {
                    ticket,
                    subject,
                    result: Err(format!("{error:#}")),
                };
                return;
            }
        };
        if let Subject::Process(ProcessMetric::Memory, ..) = &subject
            && let Some(inspection) = &mut self.health.process_inspection
        {
            // The recorder reads the same counters on its own five-second clock.
            inspection.pause_memory_watch();
        }
        let (cancel, canceled) = oneshot::channel();
        self.health.recording = State::Running {
            ticket: ticket.clone(),
            cancel: Some(cancel),
            endpoint: match &subject {
                Subject::Health => endpoint,
                Subject::Process(_, pid, _) => format!("{endpoint} · PID {pid}"),
                Subject::Docker(scope, _) => {
                    format!("{endpoint} · {}", diagnostics::safe_text(&scope.label()))
                }
            },
            subject: subject.clone(),
            started: Instant::now(),
            seconds,
        };
        let rejected = message(Action::Finish(
            ticket.clone(),
            Err(format!(
                "{} recording worker is unavailable",
                subject.labels().activity
            )),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = match subject {
                    Subject::Health => target
                        .record_blocking(seconds, canceled)
                        .and_then(RecordedHistory::new)
                        .map(|report| Completed::Health(Arc::new(report))),
                    Subject::Process(ProcessMetric::Storage, pid, started) => target
                        .record_process_storage_blocking(pid, started, seconds, canceled)
                        .map(|report| Completed::Storage(Arc::new(report))),
                    Subject::Process(ProcessMetric::Memory, pid, started) => target
                        .record_process_memory_blocking(pid, started, seconds, canceled)
                        .map(|history| Completed::Memory(Arc::new(history))),
                    Subject::Docker(scope, sort) => target
                        .record_docker_usage_blocking(scope, sort, seconds, canceled)
                        .map(|recording| Completed::Docker(Arc::new(recording))),
                }
                .map_err(|error| format!("{error:#}"));
                message(Action::Finish(ticket, result))
            },
            rejected,
        );
    }
}

pub(super) fn message(action: Action) -> Message {
    Message::Health(super::Action::Recording(action))
}
