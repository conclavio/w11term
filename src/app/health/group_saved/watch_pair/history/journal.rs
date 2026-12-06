use super::{GroupAction, Pair, inspect, *};
use crate::app::health::{
    group_saved::{Loaded, State, journal_fields, journal_pane, journal_window},
    journal_services::{ViewState as ServiceView, Window},
    log_comparison::JournalOrigin,
    saved::ViewState,
    saved_logs::{JournalEdit, JournalSourceKind},
};
use w11term::ssh::health::{
    LogRange, Target, group::comparison::SavedHostReview, log_snapshot::comparison::CaptureSource,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Request {
    rounds: [usize; 2],
    connection: Connection,
    window: JournalWindow,
}

struct Round<'a> {
    index: usize,
    number: usize,
    range: LogRange,
    host: &'a SavedHostReview,
}

fn selected(pair: &Pair) -> Option<[Round<'_>; 2]> {
    let [before, after] = pair.selected_rounds();
    let round = |side: ArchiveSide, index: usize| {
        let round = side.pick(pair.report.sides()).rounds.get(index)?;
        let time = chrono::DateTime::parse_from_rfc3339(round.completed_at()).ok()?;
        Some(Round {
            index,
            number: round.number(),
            range: pair.journal_window.range(time)?,
            host: round.host.as_ref()?,
        })
    };
    Some([
        round(ArchiveSide::Before, before?)?,
        round(ArchiveSide::After, after?)?,
    ])
}

fn matches_endpoint(rounds: &[Round<'_>; 2], endpoint: &str) -> bool {
    rounds
        .iter()
        .all(|round| round.host.matches_current_endpoint(endpoint))
}

pub(super) fn actions(
    pair: &Pair,
    visit: &Arc<()>,
    app: &TerminalApp,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Some(rounds) = selected(pair) else {
        return View::empty();
    };
    let choices = journal_pane::choices(app, |connection, endpoint| {
        matches_endpoint(&rounds, endpoint).then_some(Request {
            rounds: rounds.each_ref().map(|round| round.index),
            connection,
            window: pair.journal_window,
        })
    });
    let preferred = journal_pane::preferred(pair.journal_pane, app);
    let selected = choices
        .iter()
        .position(|(_, request)| Some(request.connection) == preferred);
    let controls = selected.map_or_else(
        || {
            caption(if choices.is_empty() {
                "Open an SSH pane for this host to compare its journals."
            } else {
                "Choose a connected SSH pane to compare these journals."
            })
            .into()
        },
        |index| journal_controls(pair, visit, &rounds, choices[index].1, enabled, ctx),
    );
    let expected = Arc::clone(visit);
    let pane_picker = journal_pane::picker(
        "Watch journal SSH pane",
        choices,
        selected,
        enabled,
        move |request| {
            Message::Health(crate::app::health::Action::GroupSaved(
                GroupAction::WatchHistorySelectJournalPane(Arc::clone(&expected), request),
            ))
        },
        ctx,
    );
    let [before, after] = rounds;
    StackPanel::new().spacing(4.0).children((
        caption(&format!(
            "Journal windows · Before round {} · After round {}",
            before.number, after.number,
        )),
        pane_picker,
        controls,
    ))
}

fn journal_controls(
    pair: &Pair,
    visit: &Arc<()>,
    [before, after]: &[Round<'_>; 2],
    request: Request,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let edit_visit = Arc::clone(visit);
    let window_visit = Arc::clone(visit);
    let expected = Arc::clone(visit);
    let draft = &pair.journal;
    let service = if draft.source == JournalSourceKind::Service {
        discovery_controls(pair, visit, request, enabled, ctx)
    } else {
        View::empty()
    };
    StackPanel::new().spacing(4.0).children((
        journal_window::chooser(
            pair.journal_window,
            "Compared watch journal window",
            enabled,
            move |window| {
                inspect::message(inspect::Action::HistoryJournalWindow(
                    Arc::clone(&window_visit),
                    window,
                ))
            },
            ctx,
        ),
        journal_window::overlap_notice(before.range, after.range),
        journal_fields::controls(
            draft,
            journal_fields::Names {
                source: "Watch journal source",
                severity: "Watch journal severity",
                unit: "Watch journal service unit",
            },
            service,
            enabled,
            move |edit| {
                inspect::message(inspect::Action::HistoryJournal(
                    Arc::clone(&edit_visit),
                    edit,
                ))
            },
            ctx,
        ),
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(enabled && draft.valid())
            .on_click(ctx.callback(move |_| {
                Message::Health(crate::app::health::Action::GroupSaved(
                    GroupAction::WatchHistoryJournals(Arc::clone(&expected), request),
                ))
            }))
            .content("Compare watch journals"),
    ))
}

fn discovery_controls(
    pair: &Pair,
    visit: &Arc<()>,
    request: Request,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let expected = Arc::clone(visit);
    let state = pair.journal_services.view(&request);
    let searching = state == ServiceView::Loading;
    let scan = match state {
        ServiceView::Idle => View::empty(),
        ServiceView::Loading => caption("Reading services from both watch windows…").into(),
        ServiceView::Ready(scan) => {
            let (choices, more) = scan.suggestions(pair.journal.unit.trim());
            let picker: View = if choices.is_empty() {
                caption(if scan.is_empty() {
                    "No service names found in the available journal entries."
                } else {
                    "No discovered services match this text."
                })
                .into()
            } else {
                let labels: Vec<_> = choices
                    .iter()
                    .map(|(unit, side)| format!("{unit} · {side}"))
                    .collect();
                let units: Vec<_> = choices.into_iter().map(|(unit, _)| unit.clone()).collect();
                let expected = Arc::clone(visit);
                ComboBox::new()
                    .automation_name("Services found in watch windows")
                    .placeholder_text("Choose a discovered service")
                    .items_source(labels)
                    .is_enabled(enabled)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.and_then(|index| units.get(index)).map_or(
                            Message::ControlIdle,
                            |unit| {
                                Message::Health(crate::app::health::Action::GroupSaved(
                                    GroupAction::WatchHistoryChooseService(
                                        Arc::clone(&expected),
                                        request,
                                        unit.clone(),
                                    ),
                                ))
                            },
                        )
                    }))
                    .into()
            };
            StackPanel::new().spacing(2.0).keyed_children(
                std::iter::once(KeyedView::new("picker", picker))
                    .chain(more.then(|| {
                        KeyedView::new("limit", caption("Type to narrow the service list."))
                    }))
                    .chain(scan.notices.iter().enumerate().map(|(index, notice)| {
                        KeyedView::new(format!("notice-{index}"), caption(notice))
                    })),
            )
        }
    };
    StackPanel::new().spacing(3.0).children((
        Button::new()
            .horizontal_alignment(HorizontalAlignment::Left)
            .style(ButtonStyle::Subtle)
            .is_enabled(enabled && !searching)
            .on_click(ctx.callback(move |_| {
                Message::Health(crate::app::health::Action::GroupSaved(
                    GroupAction::WatchHistoryFindServices(Arc::clone(&expected), request),
                ))
            }))
            .content("Find services in watch windows"),
        scan,
    ))
}

impl TerminalApp {
    fn reviewed_watch_rounds(
        &self,
        visit: &Arc<()>,
        request: Request,
    ) -> Option<(&Pair, &Session, [Round<'_>; 2])> {
        if !self.health.open || self.export.pending.is_some() {
            return None;
        }
        let Some(ViewState::GroupHealth(State::Ready {
            loaded: Loaded::WatchPair { pair, .. },
            ..
        })) = &self.health.saved
        else {
            return None;
        };
        let session =
            self.history_log_session(request.connection.pane, request.connection.generation)?;
        let (_, endpoint) = journal_pane::live_source(session)?;
        let history = pair.inspection.history(visit)?;
        let rounds = selected(history)?;
        (rounds.each_ref().map(|round| round.index) == request.rounds
            && history.journal_window == request.window
            && matches_endpoint(&rounds, &endpoint))
        .then_some((history, session, rounds))
    }

    fn matching_watch_rounds(
        &self,
        visit: &Arc<()>,
        request: Request,
    ) -> Option<(&Pair, &Session, [Round<'_>; 2])> {
        let context = self.reviewed_watch_rounds(visit, request)?;
        (journal_pane::preferred(context.0.journal_pane, self) == Some(request.connection))
            .then_some(context)
    }

    fn watch_journal_history_mut(&mut self, visit: &Arc<()>) -> Option<&mut Pair> {
        match &mut self.health.saved {
            Some(ViewState::GroupHealth(State::Ready {
                loaded: Loaded::WatchPair { pair, .. },
                ..
            })) => pair.inspection.history_mut(visit),
            _ => None,
        }
    }

    pub(in crate::app::health::group_saved) fn select_watch_journal_pane(
        &mut self,
        visit: &Arc<()>,
        request: Request,
    ) {
        if self.reviewed_watch_rounds(visit, request).is_some()
            && let Some(history) = self.watch_journal_history_mut(visit)
            && history.journal_pane != Some(request.connection)
        {
            history.journal_pane = Some(request.connection);
            history.journal_services.cancel_pending();
        }
    }

    pub(in crate::app::health::group_saved) fn compare_selected_watch_journals(
        &mut self,
        visit: &Arc<()>,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((history, session, rounds)) = self.matching_watch_rounds(visit, request) else {
            return;
        };
        let severity = history.journal.severity;
        let choice = history.journal.choice();
        if choice.options(severity, None, None).validate().is_err() {
            return;
        }
        let targets = journal_targets(session, request.connection);
        let sources = rounds.map(|round| CaptureSource::WatchRoundJournal {
            options: choice.options(severity, None, Some(round.range)),
            round: round.number,
        });
        if let Some(history) = self.watch_journal_history_mut(visit) {
            history.journal_services.cancel_pending();
        }
        self.compare_saved_health_journals(JournalOrigin::WatchRounds, targets, sources, ctx);
    }

    pub(in crate::app::health::group_saved) fn find_selected_watch_journal_services(
        &mut self,
        visit: &Arc<()>,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((history, session, rounds)) = self.matching_watch_rounds(visit, request) else {
            return;
        };
        if history.journal.source != JournalSourceKind::Service {
            return;
        }
        let windows = rounds.map(|round| Window {
            range: round.range,
            boot: None,
        });
        let targets = journal_targets(session, request.connection);
        let Some(history) = self.watch_journal_history_mut(visit) else {
            return;
        };
        let expected = Arc::clone(visit);
        history.journal_services.start(
            request,
            targets,
            windows,
            move |ticket, scan| {
                inspect::message(inspect::Action::HistoryServicesFinished(
                    Arc::clone(&expected),
                    ticket,
                    scan,
                ))
            },
            ctx,
        );
    }

    pub(in crate::app::health::group_saved) fn choose_selected_watch_journal_service(
        &mut self,
        visit: &Arc<()>,
        request: Request,
        unit: String,
    ) {
        if let Some((history, _, _)) = self.matching_watch_rounds(visit, request)
            && history.journal.source == JournalSourceKind::Service
            && matches!(history.journal_services.view(&request), ServiceView::Ready(scan) if scan.contains(&unit))
            && let Some(history) = self.watch_journal_history_mut(visit)
        {
            history.edit_journal(JournalEdit::Unit(unit));
        }
    }
}

fn journal_targets(session: &Session, source: Connection) -> anyhow::Result<[Target; 2]> {
    Ok([
        session.health_target(source.generation)?,
        session.health_target(source.generation)?,
    ])
}
