use super::{GroupAction, Watch, WatchComparison, *};
use crate::app::health::group_saved::watch::history::plot::Metric;
use w11term::ssh::health::group::watch::evidence::comparison::{ArchiveSide, HostRound, PeakLine};

pub enum Action {
    Open(Arc<()>, Request),
    Loaded(Arc<()>, Result<Loaded, String>),
    HistoryMetric(Arc<()>, Metric),
    HistoryAlignment(Arc<()>, history::Alignment),
    HistoryRound(Arc<()>, history::Alignment, usize),
    Back(Arc<()>),
}

pub enum Request {
    Watch(ArchiveSide, Target),
    HostHistory(usize),
}

pub enum Loaded {
    Watch(ArchiveSide, Box<Watch>),
    HostHistory(Box<history::Pair>),
}

pub enum Target {
    Inspect(Option<HostRound>),
    Repeat,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Watch(ArchiveSide),
    Repeat(ArchiveSide),
    HostHistory,
}

impl Request {
    fn kind(&self) -> Kind {
        match self {
            Self::Watch(side, Target::Inspect(_)) => Kind::Watch(*side),
            Self::Watch(side, Target::Repeat) => Kind::Repeat(*side),
            Self::HostHistory(_) => Kind::HostHistory,
        }
    }
}

impl Kind {
    fn loading(self) -> String {
        match self {
            Self::Watch(side) => format!("Opening {} watch…", side.label()),
            Self::Repeat(side) => format!("Preparing {} watch repeat…", side.label()),
            Self::HostHistory => "Opening host histories…".into(),
        }
    }

    fn failure(self) -> String {
        match self {
            Self::Watch(side) | Self::Repeat(side) => {
                format!("Could not open the {} watch", side.label())
            }
            Self::HostHistory => "Could not open the host history comparison".into(),
        }
    }
}

#[derive(Default)]
pub(super) enum Inspection {
    #[default]
    Closed,
    Loading {
        ticket: Arc<()>,
        kind: Kind,
        dismissed: bool,
    },
    Ready {
        ticket: Arc<()>,
        loaded: Loaded,
    },
    Failed {
        ticket: Arc<()>,
        kind: Kind,
        error: String,
    },
}

impl Inspection {
    pub(super) fn can_open(&self) -> bool {
        matches!(self, Self::Closed)
    }

    pub(super) fn watch_mut(&mut self, expected: &Arc<()>) -> Option<&mut Watch> {
        match self {
            Self::Ready {
                ticket,
                loaded: Loaded::Watch(_, watch),
            } if Arc::ptr_eq(ticket, expected) => Some(watch),
            _ => None,
        }
    }

    fn history_mut(&mut self, expected: &Arc<()>) -> Option<&mut history::Pair> {
        match self {
            Self::Ready {
                ticket,
                loaded: Loaded::HostHistory(history),
            } if Arc::ptr_eq(ticket, expected) => Some(history),
            _ => None,
        }
    }

    pub(super) fn host_history_report(
        &self,
        expected: &Arc<()>,
    ) -> Option<Arc<HostHistoryComparison>> {
        match self {
            Self::Ready {
                ticket,
                loaded: Loaded::HostHistory(history),
            } if Arc::ptr_eq(ticket, expected) => Some(history.report()),
            _ => None,
        }
    }

    pub(super) fn view(
        &self,
        comparison: &WatchComparison,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(View, Callback<()>)> {
        let (ticket, content) = match self {
            Self::Closed
            | Self::Loading {
                dismissed: true, ..
            } => return None,
            Self::Loading { ticket, kind, .. } => (ticket, caption(&kind.loading()).into()),
            Self::Failed {
                ticket,
                kind,
                error,
            } => (
                ticket,
                StackPanel::new()
                    .spacing(8.0)
                    .children((caption(&kind.failure()), caption(&safe_text(error)))),
            ),
            Self::Ready { ticket, loaded } => (
                ticket,
                match loaded {
                    Loaded::Watch(side, watch) => watch.view(
                        &format!(
                            "{} watch · {}",
                            side.label(),
                            side.pick(comparison.source_labels())
                        ),
                        ticket,
                        export_idle,
                        ctx,
                    ),
                    Loaded::HostHistory(history) => history.view(ticket, export_idle, ctx),
                },
            ),
        };
        let ticket = ticket.clone();
        Some((
            content,
            ctx.callback(move |_| message(Action::Back(ticket.clone()))),
        ))
    }

    pub(super) fn update(
        &mut self,
        action: Action,
        visit: &Arc<()>,
        comparison: &Arc<WatchComparison>,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Option<Arc<()>> {
        match action {
            Action::Open(expected, request) if Arc::ptr_eq(visit, &expected) && self.can_open() => {
                let ticket = Arc::new(());
                *self = Self::Loading {
                    ticket: ticket.clone(),
                    kind: request.kind(),
                    dismissed: false,
                };
                let comparison = Arc::clone(comparison);
                let rejected = message(Action::Loaded(
                    ticket.clone(),
                    Err("Watch inspection worker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |scope| {
                        let result = if scope.is_cancelled() {
                            Err("Opening the watch was canceled".into())
                        } else {
                            load(&comparison, request).map_err(|error| format!("{error:#}"))
                        };
                        message(Action::Loaded(ticket, result))
                    },
                    rejected,
                );
            }
            Action::Loaded(done, result) => {
                let Self::Loading {
                    ticket,
                    kind,
                    dismissed,
                    ..
                } = self
                else {
                    return None;
                };
                if !Arc::ptr_eq(ticket, &done) {
                    return None;
                }
                let repeat = !*dismissed
                    && matches!(&result, Ok(Loaded::Watch(_, watch)) if watch.opens_repeat_review());
                let review = repeat.then(|| Arc::clone(&done));
                *self = if *dismissed {
                    Self::Closed
                } else {
                    match result {
                        Ok(loaded) => Self::Ready {
                            ticket: done,
                            loaded,
                        },
                        Err(error) => Self::Failed {
                            ticket: done,
                            kind: *kind,
                            error,
                        },
                    }
                };
                return review;
            }
            Action::HistoryMetric(expected, metric) => {
                if let Some(history) = self.history_mut(&expected) {
                    history.select_metric(metric);
                }
            }
            Action::HistoryAlignment(expected, alignment) => {
                if let Some(history) = self.history_mut(&expected) {
                    history.select_alignment(alignment);
                }
            }
            Action::HistoryRound(expected, alignment, round) => {
                if let Some(history) = self.history_mut(&expected) {
                    history.select_round(alignment, round);
                }
            }
            Action::Back(expected) => match self {
                Self::Loading {
                    ticket, dismissed, ..
                } if Arc::ptr_eq(ticket, &expected) => *dismissed = true,
                Self::Ready { ticket, .. } | Self::Failed { ticket, .. }
                    if Arc::ptr_eq(ticket, &expected) =>
                {
                    *self = Self::Closed
                }
                _ => {}
            },
            _ => {}
        }
        None
    }
}

fn load(comparison: &WatchComparison, request: Request) -> anyhow::Result<Loaded> {
    match request {
        Request::Watch(side, target) => Ok(Loaded::Watch(
            side,
            Box::new(load_watch(comparison, side, target)?),
        )),
        Request::HostHistory(index) => Ok(Loaded::HostHistory(Box::new(history::Pair::load(
            comparison, index,
        )?))),
    }
}

fn load_watch(
    comparison: &WatchComparison,
    side: ArchiveSide,
    target: Target,
) -> anyhow::Result<Watch> {
    let document = comparison.inspect_document(side)?;
    let Target::Inspect(target) = target else {
        return Ok(Watch::for_comparison_repeat(
            document,
            comparison.shared_policy().cloned(),
        ));
    };
    let mut watch = match target {
        Some(location) => Watch::at_host_round(document, location)?,
        None => Watch::new(document),
    };
    if let Some(policy) = comparison.shared_policy() {
        watch.apply_comparison_policy(policy.clone(), target)?;
    }
    Ok(watch)
}

pub(super) fn message(action: Action) -> Message {
    Message::Health(super::super::super::Action::GroupSaved(
        GroupAction::WatchInspect(action),
    ))
}

pub(super) fn button(
    side: ArchiveSide,
    breach: Option<(HostRound, &str)>,
    visit: &Arc<()>,
    enabled: bool,
    sender: &LocalSender<Message>,
) -> View {
    let (text, name) = if let Some((target, host)) = breach {
        let round = target.round_index + 1;
        (
            format!("{} breach · round {round}", side.label()),
            format!(
                "Inspect {} breach in round {round} for {host}",
                side.label()
            ),
        )
    } else {
        let label = format!("Inspect {} watch", side.label());
        (label.clone(), label)
    };
    let target = breach.map(|(target, _)| target);
    open_button(side, target, &text, name, visit, enabled, sender)
}

pub(super) fn peak_button(
    side: ArchiveSide,
    line: PeakLine,
    host: &str,
    visit: &Arc<()>,
    enabled: bool,
    sender: &LocalSender<Message>,
) -> View {
    let text = format!("{} peak · {}", side.label(), line.text);
    let Some(location) = line.location else {
        return caption(&text).into();
    };
    let name = format!(
        "Inspect {} {} peak in round {} for {host}",
        side.label(),
        line.metric,
        location.round_index + 1
    );
    open_button(side, Some(location), &text, name, visit, enabled, sender)
}

fn open_button(
    side: ArchiveSide,
    target: Option<HostRound>,
    text: &str,
    name: String,
    visit: &Arc<()>,
    enabled: bool,
    sender: &LocalSender<Message>,
) -> View {
    let visit = visit.clone();
    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .automation_name(name)
        .is_enabled(enabled)
        .on_click(sender.callback(move |_| {
            message(Action::Open(
                visit.clone(),
                Request::Watch(side, Target::Inspect(target)),
            ))
        }))
        .content(caption(text))
}

pub(super) fn repeat_menu(
    comparison: &WatchComparison,
    visit: &Arc<()>,
    enabled: bool,
    sender: &LocalSender<Message>,
) -> View {
    let available = [ArchiveSide::Before, ArchiveSide::After]
        .map(|side| comparison.has_embedded_baseline(side));
    if available == [false, false] {
        return View::empty();
    }
    View::component::<RepeatMenu>(MenuInput {
        visit: visit.clone(),
        available,
        enabled,
        sender: sender.clone(),
    })
}

#[derive(Clone)]
struct MenuInput {
    visit: Arc<()>,
    available: [bool; 2],
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.available == other.available
            && self.enabled == other.enabled
    }
}

struct RepeatMenu;

impl Component for RepeatMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        const BEFORE: &str = "Repeat Before watch…";
        const AFTER: &str = "Repeat After watch…";
        let [before, after] = input.available;
        let visit = input.visit.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .is_enabled(input.enabled)
            .content("Repeat watch")
            .menu(Menu::new(
                [
                    command_menu_item("before", BEFORE, before),
                    command_menu_item("after", AFTER, after),
                ],
                input.sender.callback(move |label: String| {
                    let side = match label.as_str() {
                        BEFORE => ArchiveSide::Before,
                        AFTER => ArchiveSide::After,
                        _ => return Message::ControlIdle,
                    };
                    message(Action::Open(
                        visit.clone(),
                        Request::Watch(side, Target::Repeat),
                    ))
                }),
            ))
    }
}
