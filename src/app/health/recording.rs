use super::{report::RecordedHistory, resource_history::saved_view, *};

const START: &str = "Record SSH Health history";
const CANCEL: &str = "Cancel SSH Health recording";
const INSPECT: &str = "Inspect SSH Health recording";
pub(super) const SAVE: &str = "Save SSH Health recording…";
const DISMISS: &str = "Dismiss SSH Health recording";
const DURATIONS: [(u64, &str); 5] = [
    (5, "Record for 5 seconds"),
    (15, "Record for 15 seconds"),
    (30, "Record for 30 seconds"),
    (60, "Record for 60 seconds"),
    (115, "Record for 115 seconds"),
];

pub enum Action {
    Start(flame_graph::Connection, u64),
    Cancel(Arc<()>),
    Finish(Arc<()>, Result<Arc<RecordedHistory>, String>),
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
        started: Instant,
        seconds: u64,
    },
    Finished {
        ticket: Arc<()>,
        result: Result<Arc<RecordedHistory>, String>,
    },
}

impl State {
    fn can_start(&self) -> bool {
        matches!(self, Self::Idle | Self::Finished { result: Err(_), .. })
    }

    fn completed(&self, ticket: &Arc<()>) -> Option<Arc<RecordedHistory>> {
        match self {
            Self::Finished {
                ticket: current,
                result: Ok(report),
            } if Arc::ptr_eq(current, ticket) => Some(report.clone()),
            _ => None,
        }
    }

    pub(super) fn button(
        &self,
        source: flame_graph::Connection,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        View::component::<DurationMenu>(MenuInput {
            source,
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
                started,
                seconds,
            } => {
                let elapsed = started.elapsed().as_secs().min(*seconds);
                let status = if cancel.is_none() {
                    "Canceling SSH Health recording…".into()
                } else if elapsed == *seconds {
                    "Waiting for the final Health sample…".into()
                } else {
                    format!("Recording SSH Health · {} s left", seconds - elapsed)
                };
                row(
                    StackPanel::new().spacing(3.0).children((
                        TextBlock::new()
                            .text(status)
                            .text_wrapping(TextWrapping::Wrap),
                        caption(endpoint),
                        ProgressBar::new()
                            .automation_name("SSH Health recording progress")
                            .maximum(*seconds as f64)
                            .value(elapsed as f64)
                            .is_indeterminate(cancel.is_none() || elapsed == *seconds),
                    )),
                    [action(
                        CANCEL,
                        "\u{e71a}",
                        cancel.is_some(),
                        ticket,
                        Action::Cancel,
                    )],
                )
            }
            Self::Finished {
                ticket,
                result: Ok(report),
            } => row(
                StackPanel::new().spacing(3.0).children((
                    TextBlock::new()
                        .text("SSH Health recording ready")
                        .text_wrapping(TextWrapping::Wrap),
                    caption(&report.endpoint()),
                    caption(&report.sample_summary()),
                )),
                [
                    action(INSPECT, "\u{e9d9}", true, ticket, Action::Inspect),
                    action(SAVE, "\u{e74e}", export_idle, ticket, Action::Save),
                    action(DISMISS, "\u{e8bb}", export_idle, ticket, Action::Dismiss),
                ],
            ),
            Self::Finished {
                ticket,
                result: Err(error),
            } => row(
                caption(&triage::display_output(error)),
                [action(DISMISS, "\u{e8bb}", true, ticket, Action::Dismiss)],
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
    source: flame_graph::Connection,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.enabled == other.enabled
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
        let source = input.source;
        let menu = Menu::new(
            DURATIONS.map(|(seconds, name)| MenuItem::item(seconds, name)),
            input.sender.callback(move |label: String| {
                DURATIONS
                    .iter()
                    .find(|(_, name)| *name == label)
                    .map_or(Message::ControlIdle, |&(seconds, _)| {
                        message(Action::Start(source, seconds))
                    })
            }),
        );
        title_tools::button(START)
            .width(32.0)
            .height(28.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e7c8}")
                    .tooltip_with(title_tools::below(START)),
            )
            .menu(menu)
    }
}

impl TerminalApp {
    pub(super) fn health_recording_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::Start(source, seconds) => self.begin_health_recording(source, seconds, ctx),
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
                    ..
                } = &self.health.recording
                else {
                    return;
                };
                if Arc::ptr_eq(pending, &ticket) {
                    let result = if cancel.is_none() {
                        Err("SSH Health recording canceled".into())
                    } else {
                        result
                    };
                    self.health.recording = State::Finished { ticket, result };
                }
            }
            Action::Inspect(ticket) => {
                if self.health.open
                    && self.health.saved.is_none()
                    && let Some(report) = self.health.recording.completed(&ticket)
                {
                    self.open_recorded_health_history(report, ctx);
                }
            }
            Action::ReturnFromInspection(visit) => {
                if let Some(saved::ViewState::History(state)) = &self.health.saved
                    && state
                        .recording_visit()
                        .is_some_and(|current| Arc::ptr_eq(current, &visit))
                {
                    self.health.saved = None;
                    self.health.next_sample = None;
                }
            }
            Action::SaveInspection(visit) => {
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
                }
            }
            Action::Save(ticket) => {
                if let Some(report) = self.health.recording.completed(&ticket) {
                    self.save_recorded_health_history(report, ctx);
                }
            }
            Action::Dismiss(ticket) => {
                if matches!(&self.health.recording, State::Finished { ticket: current, .. } if Arc::ptr_eq(current, &ticket))
                {
                    self.health.recording = State::Idle;
                }
            }
        }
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

    fn begin_health_recording(
        &mut self,
        source: flame_graph::Connection,
        seconds: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let health = &self.health;
        if !health.open
            || health.saved.is_some()
            || !health.recording.can_start()
            || health.connection
                != Some(Connection {
                    pane: source.pane,
                    generation: source.generation,
                })
        {
            return;
        }
        let ticket = Arc::new(());
        let target = self
            .triage_session()
            .filter(|session| session.pane_id == source.pane)
            .context("The selected SSH pane no longer exists")
            .and_then(|session| session.health_target(source.generation));
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                self.health.recording = State::Finished {
                    ticket,
                    result: Err(format!("{error:#}")),
                };
                return;
            }
        };
        let (cancel, canceled) = oneshot::channel();
        self.health.recording = State::Running {
            ticket: ticket.clone(),
            cancel: Some(cancel),
            endpoint: health.endpoint.clone().unwrap_or_default(),
            started: Instant::now(),
            seconds,
        };
        let rejected = message(Action::Finish(
            ticket.clone(),
            Err("SSH Health recording worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target
                    .record_blocking(seconds, canceled)
                    .and_then(RecordedHistory::new)
                    .map(Arc::new)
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
