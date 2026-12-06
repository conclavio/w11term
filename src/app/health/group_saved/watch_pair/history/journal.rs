use super::{GroupAction, Pair, *};
use crate::app::health::{
    group_saved::{Loaded, State, watch::round_journal_connection},
    log_comparison::JournalOrigin,
    saved::ViewState,
    saved_logs,
};
use w11term::ssh::health::{
    HostJournal, LogRange,
    log_snapshot::{
        capture::{Options, Source},
        comparison::CaptureSource,
    },
};

pub struct Request {
    rounds: [usize; 2],
    connection: Connection,
    scope: HostJournal,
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
    let buttons = HostJournal::OPTIONS.map(|scope| {
        let expected = Arc::clone(visit);
        let rounds = [before.index, after.index];
        let label = match scope {
            HostJournal::System => "Compare system journals",
            HostJournal::Kernel => "Compare kernel journals",
        };
        Button::new()
            .style(ButtonStyle::Subtle)
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| {
                Message::Health(crate::app::health::Action::GroupSaved(
                    GroupAction::WatchHistoryJournals(
                        Arc::clone(&expected),
                        Request {
                            rounds,
                            connection,
                            scope,
                        },
                    ),
                ))
            }))
            .content(label)
    });
    StackPanel::new().spacing(2.0).children((
        caption(&format!(
            "Journal windows · Before round {} · After round {}",
            before.number, after.number,
        )),
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children(buttons),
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
        let Some([before, after]) = pair
            .inspection
            .history(visit)
            .and_then(|history| selected(history, &endpoint))
        else {
            return;
        };
        if connection != request.connection || [before.index, after.index] != request.rounds {
            return;
        }
        let targets = (|| {
            Ok([
                session.health_target(connection.generation)?,
                session.health_target(connection.generation)?,
            ])
        })();
        let sources = [before, after].map(|round| CaptureSource::WatchRoundJournal {
            options: Options {
                source: match request.scope {
                    HostJournal::System => Source::Journal {
                        severity: JournalSeverity::All,
                        boot: None,
                    },
                    HostJournal::Kernel => Source::Kernel {
                        severity: JournalSeverity::All,
                        boot: None,
                    },
                },
                range: Some(round.range.into()),
                original_timestamps: false,
            },
            round: round.number,
        });
        self.compare_saved_health_journals(JournalOrigin::WatchRounds, targets, sources, ctx);
    }
}
