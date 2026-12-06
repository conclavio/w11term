use super::{GroupAction, Pair, inspect, *};
use crate::app::health::{
    group_saved::{Loaded, State, watch::round_journal_connection},
    log_comparison::JournalOrigin,
    saved::ViewState,
    saved_logs::{self, JournalEdit, JournalSourceKind},
};
use w11term::ssh::health::{LogRange, log_snapshot::comparison::CaptureSource};

pub struct Request {
    rounds: [usize; 2],
    connection: Connection,
}

struct Round {
    index: usize,
    number: usize,
    range: LogRange,
}

fn selected(pair: &Pair, endpoint: &str) -> Option<[Round; 2]> {
    let [before, after] = pair.selected_rounds();
    let round = |side: ArchiveSide, index: usize| {
        let round = side.pick(pair.report.sides()).rounds.get(index)?;
        if !round.host.as_ref()?.matches_current_endpoint(endpoint) {
            return None;
        }
        let time = chrono::DateTime::parse_from_rfc3339(round.completed_at()).ok()?;
        Some(Round {
            index,
            number: round.number(),
            range: saved_logs::range_around(time)?,
        })
    };
    Some([
        round(ArchiveSide::Before, before?)?,
        round(ArchiveSide::After, after?)?,
    ])
}

pub(super) fn actions(
    pair: &Pair,
    visit: &Arc<()>,
    session: Option<&Session>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Some((connection, endpoint)) = session.and_then(round_journal_connection) else {
        return View::empty();
    };
    let Some([before, after]) = selected(pair, &endpoint) else {
        return View::empty();
    };
    let source_visit = Arc::clone(visit);
    let severity_visit = Arc::clone(visit);
    let unit_visit = Arc::clone(visit);
    let expected = Arc::clone(visit);
    let rounds = [before.index, after.index];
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
        caption(&format!(
            "Journal windows · Before round {} · After round {}",
            before.number, after.number,
        )),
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
                    GroupAction::WatchHistoryJournals(
                        Arc::clone(&expected),
                        Request { rounds, connection },
                    ),
                ))
            }))
            .content("Compare watch journals"),
    ))
}

impl TerminalApp {
    pub(in crate::app::health::group_saved) fn compare_selected_watch_journals(
        &mut self,
        visit: &Arc<()>,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.health.open || self.export.pending.is_some() {
            return;
        }
        let (
            Some(ViewState::GroupHealth(State::Ready {
                loaded: Loaded::WatchPair { pair, .. },
                ..
            })),
            Some(session),
        ) = (&self.health.saved, self.triage_session())
        else {
            return;
        };
        let Some((connection, endpoint)) = round_journal_connection(session) else {
            return;
        };
        let Some(history) = pair.inspection.history(visit) else {
            return;
        };
        let Some([before, after]) = selected(history, &endpoint) else {
            return;
        };
        if connection != request.connection || [before.index, after.index] != request.rounds {
            return;
        }
        let severity = history.journal.severity;
        let choice = history.journal.choice();
        if choice.options(severity, None, None).validate().is_err() {
            return;
        }
        let targets = (|| {
            Ok([
                session.health_target(connection.generation)?,
                session.health_target(connection.generation)?,
            ])
        })();
        let sources = [before, after].map(|round| CaptureSource::WatchRoundJournal {
            options: choice.options(severity, None, Some(round.range)),
            round: round.number,
        });
        self.compare_saved_health_journals(JournalOrigin::WatchRounds, targets, sources, ctx);
    }
}
