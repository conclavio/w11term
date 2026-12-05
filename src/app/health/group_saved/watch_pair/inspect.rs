use super::{GroupAction, Watch, WatchComparison, *};
use w11term::ssh::health::group::watch::evidence::comparison::{ArchiveSide, HostRound, PeakLine};

pub enum Action {
    Open(Arc<()>, ArchiveSide, Option<HostRound>),
    Loaded(Arc<()>, Result<Box<Watch>, String>),
    Back(Arc<()>),
}

#[derive(Default)]
pub(super) enum Inspection {
    #[default]
    Closed,
    Loading {
        ticket: Arc<()>,
        side: ArchiveSide,
        dismissed: bool,
    },
    Ready {
        ticket: Arc<()>,
        side: ArchiveSide,
        watch: Box<Watch>,
    },
    Failed {
        ticket: Arc<()>,
        side: ArchiveSide,
        error: String,
    },
}

impl Inspection {
    pub(super) fn can_open(&self) -> bool {
        matches!(self, Self::Closed)
    }

    pub(super) fn watch_mut(&mut self, expected: &Arc<()>) -> Option<&mut Watch> {
        match self {
            Self::Ready { ticket, watch, .. } if Arc::ptr_eq(ticket, expected) => Some(watch),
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
            Self::Loading { ticket, side, .. } => (
                ticket,
                caption(&format!("Opening {} watch…", side.label())).into(),
            ),
            Self::Failed {
                ticket,
                side,
                error,
            } => (
                ticket,
                StackPanel::new().spacing(8.0).children((
                    caption(&format!("Could not open the {} watch", side.label())),
                    caption(&safe_text(error)),
                )),
            ),
            Self::Ready {
                ticket,
                side,
                watch,
            } => (
                ticket,
                watch.view(
                    &format!(
                        "{} watch · {}",
                        side.label(),
                        side.pick(comparison.source_labels())
                    ),
                    ticket,
                    export_idle,
                    ctx,
                ),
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
    ) {
        match action {
            Action::Open(expected, side, target)
                if Arc::ptr_eq(visit, &expected) && self.can_open() =>
            {
                let ticket = Arc::new(());
                *self = Self::Loading {
                    ticket: ticket.clone(),
                    side,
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
                            load(&comparison, side, target)
                                .map(Box::new)
                                .map_err(|error| format!("{error:#}"))
                        };
                        message(Action::Loaded(ticket, result))
                    },
                    rejected,
                );
            }
            Action::Loaded(done, result) => {
                let Self::Loading {
                    ticket,
                    side,
                    dismissed,
                } = self
                else {
                    return;
                };
                if !Arc::ptr_eq(ticket, &done) {
                    return;
                }
                *self = if *dismissed {
                    Self::Closed
                } else {
                    match result {
                        Ok(watch) => Self::Ready {
                            ticket: done,
                            side: *side,
                            watch,
                        },
                        Err(error) => Self::Failed {
                            ticket: done,
                            side: *side,
                            error,
                        },
                    }
                };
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
    }
}

fn load(
    comparison: &WatchComparison,
    side: ArchiveSide,
    target: Option<HostRound>,
) -> anyhow::Result<Watch> {
    let document = comparison.inspect_document(side)?;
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
        .on_click(sender.callback(move |_| message(Action::Open(visit.clone(), side, target))))
        .content(caption(text))
}
