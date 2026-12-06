use super::{GroupAction, Pair, inspect, *};
use crate::app::health::{
    group_saved::{Loaded, State, journal_window, watch::round_journal_connection},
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

fn selected_pane(pair: &Pair, app: &TerminalApp) -> Option<Connection> {
    pair.journal_pane.or_else(|| {
        app.triage_session()
            .and_then(round_journal_connection)
            .map(|(connection, _)| connection)
    })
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
    let choices: Vec<_> = app
        .tabs
        .entries()
        .iter()
        .filter_map(|entry| {
            let Page::Terminal(tab) = &entry.value.page else {
                return None;
            };
            let (connection, endpoint) = round_journal_connection(&tab.session)?;
            if !matches_endpoint(&rounds, &endpoint) {
                return None;
            }
            let label = format!(
                "{} · pane {}",
                safe_text(&entry.value.label),
                connection.pane
            );
            Some((
                label,
                Request {
                    rounds: rounds.each_ref().map(|round| round.index),
                    connection,
                    window: pair.journal_window,
                },
            ))
        })
        .collect();
    let preferred = selected_pane(pair, app);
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
    let pane_picker = if choices.is_empty() {
        View::empty()
    } else {
        let (labels, requests): (Vec<_>, Vec<_>) = choices.into_iter().unzip();
        let expected = Arc::clone(visit);
        ComboBox::new()
            .automation_name("Watch journal SSH pane")
            .placeholder_text("Choose an SSH pane")
            .selected_index(selected)
            .items_source(labels)
            .is_enabled(enabled)
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .filter(|&index| Some(index) != selected)
                    .and_then(|index| requests.get(index))
                    .map_or(Message::ControlIdle, |&request| {
                        Message::Health(crate::app::health::Action::GroupSaved(
                            GroupAction::WatchHistorySelectJournalPane(
                                Arc::clone(&expected),
                                request,
                            ),
                        ))
                    })
            }))
            .into()
    };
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
    let source_visit = Arc::clone(visit);
    let severity_visit = Arc::clone(visit);
    let unit_visit = Arc::clone(visit);
    let window_visit = Arc::clone(visit);
    let expected = Arc::clone(visit);
    let draft = &pair.journal;
    let valid = draft
        .choice()
        .options(draft.severity, None, None)
        .validate()
        .is_ok();
    let service = if draft.source == JournalSourceKind::Service {
        StackPanel::new().spacing(2.0).children((
            TextBox::new()
                .automation_name("Watch journal service unit")
                .placeholder_text("Service unit, e.g. worker.service")
                .text(&draft.unit)
                .is_enabled(enabled)
                .on_text_changed(ctx.callback(move |unit| {
                    inspect::message(inspect::Action::HistoryJournal(
                        Arc::clone(&unit_visit),
                        JournalEdit::Unit(unit),
                    ))
                })),
            discovery_controls(pair, visit, request, enabled, ctx),
            if !valid && !draft.unit.trim().is_empty() {
                caption("Enter an exact systemd service instance.").into()
            } else {
                View::empty()
            },
        ))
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
        window_notice(before.range, after.range),
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
            .column_spacing(8.0)
            .children((
                ComboBox::new()
                    .automation_name("Watch journal source")
                    .items_source(JournalSourceKind::OPTIONS.map(JournalSourceKind::label))
                    .selected_index(
                        JournalSourceKind::OPTIONS
                            .iter()
                            .position(|source| *source == draft.source),
                    )
                    .is_enabled(enabled)
                    .on_selection_changed(ctx.callback(move |index| {
                        inspect::message(inspect::Action::HistoryJournal(
                            Arc::clone(&source_visit),
                            JournalEdit::Source(index),
                        ))
                    })),
                journal_severity_combo(draft.severity)
                    .grid_column(1)
                    .automation_name("Watch journal severity")
                    .is_enabled(enabled)
                    .on_selection_changed(ctx.callback(move |index| {
                        inspect::message(inspect::Action::HistoryJournal(
                            Arc::clone(&severity_visit),
                            JournalEdit::Severity(index),
                        ))
                    })),
            )),
        service,
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(enabled && valid)
            .on_click(ctx.callback(move |_| {
                Message::Health(crate::app::health::Action::GroupSaved(
                    GroupAction::WatchHistoryJournals(Arc::clone(&expected), request),
                ))
            }))
            .content("Compare watch journals"),
    ))
}

fn window_notice(before: LogRange, after: LogRange) -> View {
    if before == after {
        caption("Both rounds have the same journal window.").into()
    } else if before.overlaps(after) {
        caption("The journal windows overlap and may contain the same entries.").into()
    } else {
        View::empty()
    }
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
        let (_, endpoint) = round_journal_connection(session)?;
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
        (selected_pane(context.0, self) == Some(request.connection)).then_some(context)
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
